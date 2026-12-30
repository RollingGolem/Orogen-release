//! Frames read back from the renderer, and PNG files of them.
use crate::{catalog::par, gpu};
use std::{array::from_fn, cmp::Reverse, collections::BinaryHeap, fs, io::Result, path::Path};

/// A presented frame, and the surface behind each of its pixels.
#[derive(Default)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<[u8; 4]>,
    /// Reversed depth and visibility ids. Empty unless asked for.
    pub depth: Vec<f32>,
    pub visible: Vec<[u32; 2]>,
}

/// Reads the frame just drawn.
pub fn capture(extent: [u32; 2], surfaces: bool) -> Picture {
    let [width, height] = extent.map(|side| side as usize);
    let behind = if surfaces { width * height } else { 0 };
    let mut p = Picture { width, height, rgba: vec![[0; 4]; width * height], depth: vec![0.0; behind], visible: vec![[0; 2]; behind] };
    gpu::capture(&mut p.rgba, &mut p.depth, &mut p.visible);
    p
}

impl Picture {
    /// The part of a picture `side` pixels a side around a pixel, and its corner.
    pub fn around(&self, at: [f64; 2], side: usize) -> (Picture, [usize; 2]) {
        let [left, top] = [(at[0], self.width), (at[1], self.height)].map(|(at, long)| (at as usize).saturating_sub(side / 2).min(long.saturating_sub(side)));
        (self.part(left, top, side, side), [left, top])
    }

    /// A part of a picture, as far as it reaches.
    pub fn part(&self, left: usize, top: usize, width: usize, height: usize) -> Picture {
        let (width, height) = (width.min(self.width.saturating_sub(left)), height.min(self.height.saturating_sub(top)));
        let rgba = (top..top + height).flat_map(|y| &self.rgba[y * self.width + left..][..width]).copied().collect();
        Picture { width, height, rgba, ..Default::default() }
    }

    /// Bands of rows are packed each for itself.
    pub fn save(&self, path: &str) -> Result<()> {
        let rows = (BAND / (3 * self.width).max(1)).max(1);
        let bands = par::map(self.height.div_ceil(rows), |k| {
            let data = self.filtered(k * rows..(k * rows + rows).min(self.height));
            (chunk(b"IDAT", &deflated(&data)), sums(&data), data.len() as u32)
        });
        let head = [&(self.width as u32).to_be_bytes()[..], &(self.height as u32).to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
        let mut out = [&b"\x89PNG\r\n\x1a\n"[..], &chunk(b"IHDR", &head), &chunk(b"IDAT", &[0x78, 1])].concat();
        let (mut a, mut b) = (1, 0);
        for (packed, (sum, sums), len) in bands {
            out.extend(packed);
            (a, b) = ((a + sum) % PRIME, ((b as u64 + a as u64 * len as u64 + sums as u64) % PRIME as u64) as u32);
        }
        // An empty last block, and the checksum of all data.
        out.extend(chunk(b"IDAT", &[&[3, 0], &(b << 16 | a).to_be_bytes()[..]].concat()));
        out.extend(chunk(b"IEND", &[]));
        if let Some(folder) = Path::new(path).parent() { fs::create_dir_all(folder)? }
        fs::write(path, out)
    }

    /// Rows as their differences from the pixel to the left, or from its mean with that above, whichever leaves less.
    fn filtered(&self, rows: std::ops::Range<usize>) -> Vec<u8> {
        // Every row comes after a black pixel, and the first of all below black ones.
        let row = |y: usize| -> Vec<u8> {
            let pixels = if y == 0 { &[] } else { &self.rgba[(y - 1) * self.width..y * self.width] };
            let mut row: Vec<u8> = [0; 3].into_iter().chain(pixels.iter().flat_map(|c| [c[0], c[1], c[2]])).collect();
            row.resize(3 + 3 * self.width, 0);
            row
        };
        let (mut above, mut out) = (row(rows.start), vec![]);
        for y in rows {
            let here = row(y + 1);
            let left = here[3..].iter().zip(&here).map(|(v, left)| v.wrapping_sub(*left));
            let mean = here[3..].iter().zip(&here).zip(&above[3..]).map(|((v, left), up)| v.wrapping_sub(((*left as u16 + *up as u16) / 2) as u8));
            let (left, mean): (Vec<u8>, Vec<u8>) = (left.collect(), mean.collect());
            let much = |row: &[u8]| row.iter().map(|v| (*v as i8).unsigned_abs() as u32).sum::<u32>();
            let (kind, row) = if much(&left) < much(&mean) { (1, left) } else { (3, mean) };
            out.push(kind);
            out.extend(row);
            above = here;
        }
        out
    }
}

/// Bytes of a picture to a block of codes.
const BAND: usize = 1 << 17;
const PRIME: u32 = 65521;

/// Adler's two sums over some bytes.
fn sums(data: &[u8]) -> (u32, u32) {
    data.chunks(4096).fold((0, 0), |(a, b), some| {
        let (a, b) = some.iter().fold((a, b), |(a, b), v| (a + *v as u32, b + a + *v as u32));
        (a % PRIME, b % PRIME)
    })
}

static CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut k = 0;
    while k < 256 * 8 {
        let v = if k % 8 == 0 { k as u32 / 8 } else { table[k / 8] };
        table[k / 8] = v >> 1 ^ (v & 1) * 0xEDB8_8320;
        k += 1;
    }
    table
};

/// A chunk of a PNG file.
fn chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = [&(body.len() as u32).to_be_bytes(), &name[..], body].concat();
    let crc = out[4..].iter().fold(!0u32, |crc, v| crc >> 8 ^ CRC[((crc ^ *v as u32) & 255) as usize]);
    out.extend((!crc).to_be_bytes());
    out
}

/// The end of a block among the symbols of deflate. Bytes come before it and lengths of repeats after it.
const END: usize = 256;
const SYMBOLS: usize = 286;

/// A block of deflate with codes of its own, then an empty one that ends on a whole byte. Only repeats of the last byte are looked for.
fn deflated(data: &[u8]) -> Vec<u8> {
    let (mut symbols, mut counts) = (Vec::with_capacity(data.len() + 1), [0; SYMBOLS]);
    let mut add = |s: usize| {
        symbols.push(s as u16);
        counts[s] += 1;
    };
    let mut at = 1;
    add(data[0] as usize);
    while at < data.len() {
        // Lengths that need no more bits.
        if at + 4 <= data.len() && data[at..at + 4] == data[at - 1..at + 3] {
            let run = data[at..].iter().take(258).take_while(|v| **v == data[at - 1]).count();
            let run = if run < 258 { run.min(10) } else { run };
            add(if run < 258 { 254 + run } else { 285 });
            at += run;
        } else {
            add(data[at] as usize);
            at += 1;
        }
    }
    add(END);

    let lengths = lengths(counts);
    let mut out = Bits { bytes: vec![0; 2 * data.len() + 1024], at: 0, held: 0, count: 0 };
    // Of the codes for lengths of codes, those for 0 to 15 have four bits each. The one distance has one bit.
    out.put(0b100 | 29 << 3 | 15 << 13, 17);
    for k in 0..19 { out.put(if k < 3 { 0 } else { 4 }, 3) }
    for len in lengths.iter().chain(&[1]) { out.put((len.reverse_bits() >> 4) as u64, 4) }
    let (mut codes, mut code) = ([(0, 0); SYMBOLS], 0u32);
    for len in 1..=15 {
        code <<= 1;
        for k in (0..SYMBOLS).filter(|k| lengths[*k] == len) {
            codes[k] = (code.reverse_bits() >> (32 - len), len as u32 + (k > END) as u32);
            code += 1;
        }
    }
    for some in symbols.chunks(3) {
        let (mut bits, mut count) = (0, 0);
        for s in some {
            let (code, len) = codes[*s as usize];
            bits |= (code as u64) << count;
            count += len;
        }
        out.put(bits, count);
    }
    out.put(0, 10);
    out.bytes.truncate(out.at);
    out.bytes.extend([0, 0, 255, 255]);
    out.bytes
}

/// How many bits the code of each symbol has: Huffman's, for shares ever more alike until none has more than 15.
fn lengths(mut counts: [u32; SYMBOLS]) -> [u8; SYMBOLS] {
    loop {
        let mut heap: BinaryHeap<_> = (0..SYMBOLS).filter(|k| counts[*k] > 0).map(|k| Reverse((counts[k], k))).collect();
        let (mut parents, mut next) = ([0; 2 * SYMBOLS], SYMBOLS);
        while let (Some(Reverse((a, i))), Some(Reverse((b, j)))) = (heap.pop(), heap.pop()) {
            heap.push(Reverse((a + b, next)));
            (parents[i], parents[j]) = (next, next);
            next += 1;
        }
        let mut depths = [0u8; 2 * SYMBOLS];
        for k in (0..next - 1).rev() { if parents[k] > 0 { depths[k] = depths[parents[k]] + 1 } }
        if depths.iter().all(|d| *d <= 15) { return from_fn(|k| depths[k]) }
        counts = counts.map(|n| n.div_ceil(2));
    }
}

/// Bits from the lowest up, of which whole bytes are written.
struct Bits { bytes: Vec<u8>, at: usize, held: u64, count: u32 }
impl Bits {
    /// Up to 56 of them.
    #[inline(always)]
    fn put(&mut self, bits: u64, count: u32) {
        self.held |= bits << self.count;
        self.count += count;
        self.bytes[self.at..][..8].copy_from_slice(&self.held.to_le_bytes());
        self.at += self.count as usize / 8;
        self.held >>= self.count & 56;
        self.count %= 8;
    }
}
