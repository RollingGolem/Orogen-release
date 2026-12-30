//! Files of numbers in rows, packed without loss. Each block foretells its numbers in whichever way packs it best, and is read by itself.
use super::{coder::{Counts, KINDS, Lanes, Tables, shares, signed, zigzag}, par};

/// Bytes of a block.
const BLOCK: usize = 1 << 18;
/// Contexts: how much the numbers around stray, from none at all.
const CLASSES: usize = 16;
/// Bytes to a number, numbers to a row, and whether what a row lays on the one before is foretold from the west.
const WAYS: [(usize, usize, bool); 9] =
    [(1, 4096, false), (1, 4096, true), (1, 64, false), (2, 4096, false), (2, 4096, true), (2, 64, false), (2, 64, true), (2, 32, false), (4, 32, false)];

#[inline(always)] fn class(sum: i32) -> u8 { [0, 1, 2, 3, 5, 7, 10, 14, 20, 30, 45, 70, 120, 250, 800].iter().map(|&m| (sum > m) as u8).sum() }
/// The contexts of a row, from how far the one before strayed.
fn contexts(strayed: &[i32], out: &mut [u8]) {
    let n = strayed.len();
    for (o, w) in out[1..n - 1].iter_mut().zip(strayed.windows(3)) { *o = class(w[0] + 2 * w[1] + w[2]) }
    (out[0], out[n - 1]) = (class(3 * strayed[0] + strayed[1]), class(3 * strayed[n - 1] + strayed[n - 2]));
}
fn load(raw: &[u8], size: usize, out: &mut Vec<i32>) {
    out.clear();
    match size {
        1 => out.extend(raw.iter().map(|&b| b as i8 as i32)),
        2 => out.extend(raw.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b) as i32)),
        _ => out.extend(raw.as_chunks().0.iter().map(|b| i32::from_le_bytes(*b)))
    }
}
/// A difference as short as the numbers are, for these run in a circle.
#[inline(always)] fn wrapped(v: i32, size: usize) -> i32 { let more = 32 - 8 * size as u32; v << more >> more }

/// The symbols of a block in one of the ways.
fn told(v: &[i32], (size, wide, both): (usize, usize, bool)) -> Vec<(u16, u32)> {
    let (mut strayed, mut context, mut out) = (vec![0; wide], vec![0u8; wide], Vec::with_capacity(v.len()));
    let zero = vec![0; wide];
    for (j, row) in v.chunks_exact(wide).enumerate() {
        let before = if j == 0 { &zero[..] } else { &v[(j - 1) * wide..][..wide] };
        contexts(&strayed, &mut context);
        let mut west = 0;
        for i in 0..wide {
            let own = row[i].wrapping_sub(before[i]);
            let off = wrapped(own.wrapping_sub(if both { west } else { 0 }), size);
            west = own;
            strayed[i] = off.unsigned_abs().min(1 << 20) as i32;
            out.push((context[i] as u16, zigzag(off)));
        }
    }
    out
}
fn tally(symbols: &[(u16, u32)]) -> Counts { let mut c = vec![[0; KINDS]; CLASSES]; for &(q, u) in symbols { c[q as usize][super::coder::kind(u).0] += 1 } c }
/// Bits, near enough. No token tells a number of more than 24.
fn cost(c: &Counts, symbols: &[(u16, u32)]) -> f64 {
    if symbols.iter().any(|s| s.1 >> 24 != 0) { return f64::INFINITY }
    let bits = |c: &[u64; KINDS]| { let n = c.iter().sum::<u64>() as f64; c.iter().filter(|&&k| k > 0).map(|&k| k as f64 * (n / k as f64).log2()).sum::<f64>() };
    c.iter().map(bits).sum::<f64>() + symbols.iter().map(|&(_, u)| super::coder::kind(u).1 as f64).sum::<f64>()
}

fn block(raw: &[u8]) -> Vec<u8> {
    let mut full = raw.to_vec();
    full.resize(BLOCK, 0);
    let mut v = Vec::new();
    let tried = (0..WAYS.len()).map(|k| {
        load(&full, WAYS[k].0, &mut v);
        let s = told(&v, WAYS[k]);
        let c = tally(&s);
        (cost(&c, &s), k, s, c)
    });
    let (_, way, symbols, counts) = tried.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
    if symbols.iter().all(|s| s.1 == 0) { return vec![WAYS.len() as u8] }
    let tables = Tables::of((0..CLASSES as u8).chain([0; 256 - CLASSES]).collect(), counts.iter().map(shares).collect());
    // Each table as the tokens it has and how often.
    let mut out = vec![way as u8];
    for f in &tables.freq {
        out.push(f.iter().filter(|&&n| n > 0).count() as u8);
        for (k, &n) in f.iter().enumerate() { if n > 0 { out.push(k as u8); out.extend(n.to_le_bytes()) } }
    }
    out.extend(tables.packed(&symbols));
    out
}
pub fn packed(raw: &[u8]) -> Vec<u8> {
    let blocks = par::map(raw.len().div_ceil(BLOCK), |k| block(&raw[k * BLOCK..((k + 1) * BLOCK).min(raw.len())]));
    let mut at = 8 + 8 * (blocks.len() + 1);
    let mut out = (raw.len() as u64).to_le_bytes().to_vec();
    for b in &blocks { out.extend((at as u64).to_le_bytes()); at += b.len() }
    out.extend((at as u64).to_le_bytes());
    for b in blocks { out.extend(b) }
    out
}

fn unblock(raw: &[u8], out: &mut [u8]) {
    let Some(&(size, wide, both)) = WAYS.get(raw[0] as usize) else { return out.fill(0) };
    let (mut at, mut freq) = (1, vec![[0u16; KINDS]; CLASSES]);
    for f in &mut freq {
        let n = raw[at] as usize;
        at += 1;
        for e in raw[at..at + 3 * n].chunks_exact(3) { f[e[0] as usize] = u16::from_le_bytes([e[1], e[2]]) }
        at += 3 * n
    }
    let tables = Tables::of((0..CLASSES as u8).chain([0; 256 - CLASSES]).collect(), freq);
    let mut lanes = Lanes::new(&tables, &raw[at..]);
    let (mut strayed, mut context, mut own, mut row) = (vec![0i32; wide], vec![0u8; wide], vec![0i32; wide], vec![0i32; wide]);
    for out in out.chunks_mut(wide * size) {
        contexts(&strayed, &mut context);
        lanes.read(0, &context, &mut own);
        for (o, s) in own.iter_mut().zip(&mut strayed) { *o = signed(*o as u32); *s = (o.unsigned_abs()).min(1 << 20) as i32 }
        if both { let mut west = 0i32; for o in &mut own { west = west.wrapping_add(*o); *o = west } }
        for (r, &o) in row.iter_mut().zip(&own) { *r = r.wrapping_add(o) }
        match size {
            1 => for (o, &r) in out.iter_mut().zip(&row) { *o = r as u8 },
            2 => for (o, &r) in out.as_chunks_mut().0.iter_mut().zip(&row) { *o = (r as i16).to_le_bytes() },
            _ => for (o, &r) in out.as_chunks_mut().0.iter_mut().zip(&row) { *o = r.to_le_bytes() },
        }
    }
}
/// The bytes again, where the numbers among them may be read as they lie.
pub fn unpacked(record: &[u8]) -> Vec<u64> {
    let word = |k: usize| u64::from_le_bytes(record[8 * k..8 * k + 8].try_into().unwrap()) as usize;
    let mut out = vec![0u64; word(0).div_ceil(8)];
    let all = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr().cast::<u8>(), word(0)) };
    par::chunks(all, BLOCK, |k, to| unblock(&record[word(k + 1)..word(k + 2)], to));
    out
}
