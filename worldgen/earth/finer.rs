//! The ground of places that surveys know finer than 64 m, in tiles of level 12 and on. `earth/sights.rs` writes them to `source/earth/fine`.
//!
//! A tile holds what its parent does not foretell, by the wavelet of `pack.rs`: the ground of twice the cell, then the details of rows, of columns and of both.
//! Each block of 8 x 8 details is told how loud it is and how wide a step is there, as well as the place is known. A record begins with the blocks along the
//! edges of its tile, so that the tiles beside it, whose rims need these, can stop there. How a record is read never hangs on the ground of the parent: where
//! that has changed, the finer ground moves along.
use super::layers::{RIM, W};
use crate::catalog::{coder::{Lanes, Tables, signed}, file::typed, layout::{MAP, N, ROOT}, math::m64, shelf::Shelf};
use crate::worldgen::{noise::smoothstep64, tile::{Id, lift, midpoint}};
use std::array::from_fn;
use std::cell::RefCell;
use std::io::{Error, Result};

/// Records that are no tiles.
pub const TABLES: u64 = 0;
pub const PLACES: u64 = 1;
pub const NAMES: u64 = 2;
const GLACIERS: u64 = 3;
pub fn number(id: Id) -> u64 { (id.level as u64) << 40 | (id.x as u64) << 20 | id.y as u64 }
pub fn tile(number: u64) -> Option<Id> {
    (number >> 40 != 0).then_some(Id { level: (number >> 40) as u8, x: (number >> 20) as u32 & 0xF_FFFF, y: number as u32 & 0xF_FFFF })
}

/// Metres inside the outlines of mountain glaciers, on the 64 m lattice. Ice sheets keep their map of climate.
#[derive(Clone, Copy)]
pub struct Glaciers<'a>(&'a [u8]);

impl Glaciers<'_> {
    /// Whether a climate texel or a corner of it can touch ice.
    pub fn near(self, first: usize) -> bool {
        self.0.is_empty() || [first, first + 1, first + MAP, first + MAP + 1].into_iter().any(|p| {
            super::load::<u16>(self.0, 2 * ((p / MAP / 2) * 2048 + p % MAP / 2)) != 0
        })
    }

    pub fn inside(self, [x, y]: [f64; 2]) -> Option<f32> {
        if self.0.is_empty() { return None }
        let [u, v] = [x, y].map(|a| ((a + ROOT * 0.5) / 64.0).clamp(0.0, ROOT / 64.0 - 1.0));
        let (i, j) = (u as usize, v as usize);
        // A table per occupied L11 tile, an offset per L15 tile within it.
        let page: u16 = super::load(self.0, 2 * ((j >> 8) * 2048 + (i >> 8)));
        match page { 0 => return Some(-640.0), u16::MAX => return None, _ => () }
        let k = (page as usize - 1) * 256 + (j & 240) + (i >> 4 & 15);
        let block = super::load::<u32>(self.0, 2 * 2048 * 2048 + 4 * k) as usize;
        match block { 0 => return Some(-640.0), 1 => return Some(640.0), _ => () }
        // 17 by 17 signed distances, four bits each, closest together at the margin.
        let at = |d: usize| {
            let a = (j & 15) * 17 + (i & 15) + d;
            let n = (self.0[block + a / 2] >> (4 * (a & 1))) & 15;
            [-640., -392., -240., -144., -86., -48., -26., -9., 9., 26., 48., 86., 144., 240., 392., 640.][n as usize]
        };
        Some(crate::worldgen::noise::bilerp(at(0), at(1), at(17), at(18), (u - i as f64) as f32, (v - j as f64) as f32))
    }
}

/// Details to a side of a tile and of a block, and blocks to a side of a tile.
pub const T: usize = N / 2;
pub const B: usize = 8;
pub const BLOCKS: usize = T / B;
/// What the first level of a place differs by from its parent, then the details of rows, of columns and of both.
pub const BANDS: usize = 4;
/// Pieces of rows that a record tells together, by first column, first row and columns, and how many rows of them: the corners, the edges in the south and the
/// north, those in the west and the east, and the rest. The last two begin at two rows at once, for the coder takes 32 numbers at a time.
pub const FIELDS: [(&[[usize; 3]], usize); 4] = [
    (&[[0, 0, B], [T - B, 0, B], [0, T - B, B], [T - B, T - B, B]], B), (&[[B, 0, T - 2 * B], [B, T - B, T - 2 * B]], B),
    (&[[0, B, B], [T - B, B, B], [0, T / 2, B], [T - B, T / 2, B]], T / 2 - B), (&[[B, B, T - 2 * B], [B, T / 2, T - 2 * B]], T / 2 - B)];
/// Classes of how loud a block is and of how large the details around one are. A band has 256 contexts, and then come those of the blocks.
const LOUD: usize = 15;
const NEAR: usize = 17;
/// Millimetres to a step: half octaves from 12.5 on.
pub const STEP: [i32; 32] = [
    13, 18, 25, 35, 50, 71, 100, 141, 200, 283, 400, 566, 800, 1131, 1600, 2263, 3200, 4525, 6400, 9051, 12800, 18102, 25600, 36204, 51200, 72408, 102400, 144815,
    204800, 289631, 409600, 579262];

/// Half octaves of a whole number, by the bits of a float.
#[inline(always)] fn half(v: u32) -> u32 { (((v + 1) as f32).to_bits() >> 22) - 254 }
/// How loud a block is whose details measure so many steps together.
pub fn loudness(sum: u32) -> u8 { if sum == 0 { 0 } else { (half(sum) + 1 >> 1).clamp(1, LOUD as u32 - 1) as u8 } }

/// What a block is told: how loud its first band is and how loud the others are, and its step.
pub type Block = [u8; 3];
/// The place of each block in a record.
static ORDER: [u8; BLOCKS * BLOCKS] = {
    let (mut out, mut n, mut f) = ([0; BLOCKS * BLOCKS], 0, 0);
    while f < FIELDS.len() {
        let (mut row, mut p) = (0, 0);
        while row < FIELDS[f].1 / B {
            while p < FIELDS[f].0.len() {
                let ([x, y, wide], mut i) = (FIELDS[f].0[p], 0);
                while i < wide / B { out[(y / B + row) * BLOCKS + x / B + i] = n as u8; n += 1; i += 1 }
                p += 1;
            }
            (row, p) = (row + 1, 0);
        }
        f += 1;
    }
    out
};
/// What those told before a block, to the west and the south of it, let expect of it.
pub fn foretold(blocks: &[Block], b: usize, what: usize) -> i32 {
    let told = |there: bool, k: usize| (there && ORDER[k] < ORDER[b]).then(|| blocks[k][what] as i32);
    match (told(b % BLOCKS > 0, b.wrapping_sub(1) % (BLOCKS * BLOCKS)), told(b >= BLOCKS, b.wrapping_sub(BLOCKS) % (BLOCKS * BLOCKS))) {
        (Some(a), Some(b)) => a + b + 1 >> 1,
        (a, b) => a.or(b).unwrap_or([0, 0, 6][what]),
    }
}

/// The blocks of a field in the order of a record.
pub fn blocks_of(pieces: &[[usize; 3]], rows: usize) -> impl Iterator<Item = usize> + Clone {
    (0..rows / B).flat_map(move |row| pieces.iter().flat_map(move |&[x, y, wide]| (0..wide / B).map(move |i| (y / B + row) * BLOCKS + x / B + i)))
}

/// Columns to a row of the sizes that a reader keeps, cut off at a byte: a rim of zeros, of one to the sides, two to the south and one to the north.
const WIDE: usize = T + 2;
type Sizes = [[u8; WIDE * (T + 3)]; BANDS];
/// How large the known details around those of a piece of a row are: of their own band in the two rows before, and of the bands before on both sides.
#[inline(always)]
fn around(sizes: &Sizes, band: usize, at: usize, out: &mut [u16]) {
    let n = out.len();
    let row = |band: usize, at: usize| &sizes[band][at..][..n];
    let (a, b, c, d) = (row(band, at - WIDE - 1), row(band, at - WIDE), row(band, at - WIDE + 1), row(band, at - 2 * WIDE));
    for ((((o, a), b), c), d) in out.iter_mut().zip(a).zip(b).zip(c).zip(d) { *o = *a as u16 + 2 * *b as u16 + *c as u16 + *d as u16 }
    if band < 2 { return for o in out { *o *= 2 } }
    let (a, b, c, d) = if band == 2 { (row(1, at - 1), row(1, at), row(1, at + WIDE - 1), row(1, at + WIDE)) } else {
        (row(1, at), row(1, at + WIDE), row(2, at), row(2, at + 1))
    };
    let more = if band == 2 { 4 } else { 2 };
    for ((((o, a), b), c), d) in out.iter_mut().zip(a).zip(b).zip(c).zip(d) { *o += more * (*a as u16 + *b as u16 + *c as u16 + *d as u16) }
}

/// Goes over a tile in the order of its record, or only over so many of its fields. `ask` is given what it is about: a band, or `BANDS` and more for what blocks
/// are told, the pieces and the row of them, then the first context and that of each number, and puts these in. `put` gets the band, the place of the first
/// detail of a piece of a row, the details in steps, and the step of each.
#[inline(always)]
pub fn walk(first: bool, fields: usize, mut ask: impl FnMut(usize, &[[usize; 3]], usize, usize, &[u8], &mut [i32]), mut put: impl FnMut(usize, usize, usize, &[i32], &[i32])) {
    let mut sizes: Sizes = [[0; WIDE * (T + 3)]; BANDS];
    let mut blocks = [[0u8; 3]; BLOCKS * BLOCKS];
    let (mut near, mut base, mut shift, mut steps, mut contexts, mut told) = ([0u16; 256], [0u8; 256], [0u32; 256], [0i32; 256], [0u8; 256], [0i32; 256]);
    let from = first as usize ^ 1;
    for &(pieces, rows) in &FIELDS[..fields] {
        // The blocks of the field, each kind of number by itself.
        for what in from..3 {
            let count = blocks_of(pieces, rows).count().next_multiple_of(32);
            contexts[..count].fill(what as u8);
            ask(BANDS + what, pieces, rows, 256 * BANDS, &contexts[..count], &mut told[..count]);
            for (b, u) in blocks_of(pieces, rows).zip(&told) { blocks[b][what] = (foretold(&blocks, b, what) + signed(*u as u32)) as u8 & 31 }
        }
        let n = pieces.iter().map(|p| p[2]).sum();
        for band in from..BANDS { for row in 0..rows {
            if row % B == 0 {
                let all = pieces.iter().flat_map(|&[x, y, wide]| &blocks[(y + row) / B * BLOCKS + x / B..][..wide / B]);
                for (((b, base), shift), steps) in all.zip(base.as_chunks_mut::<B>().0).zip(shift.as_chunks_mut::<B>().0).zip(steps.as_chunks_mut::<B>().0) {
                    let loud = b[band.min(1)];
                    base.fill(loud * NEAR as u8);
                    shift.fill((loud as u32).saturating_sub(11));
                    steps.fill(STEP[b[2] as usize]);
                }
            }
            let mut rest = &mut near[..n];
            for &[x, y, wide] in pieces { let own; (own, rest) = rest.split_at_mut(wide); around(&sizes, band, (y + row + 2) * WIDE + x + 1, own) }
            for (((o, near), base), shift) in contexts[..n].iter_mut().zip(&near[..n]).zip(&base[..n]).zip(&shift[..n]) {
                *o = base + half((*near as u32 >> shift).min(255)) as u8
            }
            ask(band, pieces, row, 256 * band, &contexts[..n], &mut told[..n]);
            for u in &mut told[..n] { *u = signed(*u as u32) }
            let mut from = 0;
            for &[x, y, wide] in pieces {
                let (y, own) = (y + row, &told[from..][..wide]);
                for (s, v) in sizes[band][(y + 2) * WIDE + x + 1..][..wide].iter_mut().zip(own) { *s = v.unsigned_abs().min(255) as u8 }
                put(band, x, y, own, &steps[from..][..wide]);
                from += wide;
            }
        } }
    }
}

/// A place of which more is known: its corners on the sheet, against the clock, the metres over which it gives way to its surroundings, and its levels.
#[derive(Clone, Copy)]
pub struct Place { pub corners: [[f64; 2]; 4], pub fade: f64, pub first: u8, pub last: u8 }
impl Place {
    /// How far the place counts at points, from 0 on its edges to 1 past its rim.
    pub fn share(&self) -> impl Fn(f64, f64) -> f64 + use<> {
        let (c, fade) = (self.corners, self.fade);
        let edges: [_; 4] = from_fn(|k| {
            let (a, b) = (c[k], c[(k + 1) % 4]);
            let along = [b[0] - a[0], b[1] - a[1]];
            (a, along, m64::hypot(along[0], along[1]))
        });
        move |x, y| {
            let inside = edges.iter().map(|(a, along, length)| (along[0] * (y - a[1]) - along[1] * (x - a[0])) / length);
            smoothstep64(inside.fold(1.0, |share, inside| share.min((inside / fade).clamp(0.0, 1.0))))
        }
    }
    /// In a file.
    pub fn numbers(&self) -> [f64; 11] {
        let c = self.corners.as_flattened();
        from_fn(|k| match k { 0..8 => c[k], 8 => self.fade, 9 => self.first as f64, _ => self.last as f64 })
    }
}

/// What the map shows of such a place: its name, if it is not part of another, and its middle and width on the sheet.
#[derive(Clone)]
pub struct Sight { pub name: &'static str, pub at: [f64; 2], pub wide: f64 }

/// What the map calls a place. One within another of the same name ends in `near` and has no name.
fn title(name: &str) -> String {
    let small = ["of", "the", "de", "du", "da", "do", "dos", "del", "la", "e"];
    let great = |w: &str| { let mut c = w.chars(); c.next().into_iter().flat_map(char::to_uppercase).chain(c).collect::<String>() };
    name.split('-').enumerate().map(|(k, w)| if k > 0 && small.contains(&w) { w.into() } else { great(w) }).collect::<Vec<_>>().join(" ")
}

pub struct Finer { pub shelf: Shelf, pub tables: Tables, pub places: Vec<Place>, pub names: Vec<String> }

impl Finer {
    pub fn glaciers(&self) -> Glaciers<'_> { Glaciers(self.shelf.get(GLACIERS).unwrap_or_default()) }
    pub fn open(path: &str) -> Result<Finer> {
        let shelf = Shelf::open(path)?;
        let get = |k: u64| shelf.get(k).ok_or_else(|| Error::other(format!("{path} lacks a record of its head")));
        let place = |p: &[f64; 11]| Place { corners: from_fn(|k| [p[2 * k], p[2 * k + 1]]), fade: p[8], first: p[9] as u8, last: p[10] as u8 };
        let places = typed(get(PLACES)?).iter().map(place).collect();
        let names = str::from_utf8(get(NAMES)?).map_err(Error::other)?.split('\n').map(String::from).collect();
        Ok(Finer { tables: Tables::open(get(TABLES)?).0, places, names, shelf })
    }
    /// The places by their names on the map.
    pub fn sights(&self) -> Vec<Sight> {
        self.names.iter().zip(&self.places).filter(|(name, _)| !name.ends_with("-near")).map(|(name, p)| {
            let c = p.corners;
            let at = from_fn(|k| (c[0][k] + c[1][k] + c[2][k] + c[3][k]) / 4.0);
            Sight { name: title(name).leak(), at, wide: m64::hypot(c[1][0] - c[0][0], c[1][1] - c[0][1]) }
        }).collect()
    }

    /// The number of the place that a tile shows, and what it holds of it.
    pub fn get(&self, id: Id) -> Option<(usize, &[u8])> {
        let (place, record) = self.shelf.get(number(id))?.split_first_chunk().unwrap();
        Some((u16::from_le_bytes(*place) as usize, record))
    }

    /// The ground of a tile in millimetres, `W` samples to a side, from that of its parent, or nothing where no more is known. It must be blended into what grows there.
    pub fn finer(&self, id: Id, parent: &[i32]) -> Option<Vec<i32>> {
        let (place, own) = self.get(id)?;
        // Fresh memory would take as long as all the rest.
        thread_local!(static ROOM: RefCell<[Vec<i32>; 2]> = Default::default());
        Some(ROOM.with_borrow_mut(|room| self.read(id, parent, place, own, room)))
    }
    fn read(&self, id: Id, parent: &[i32], place: usize, own: &[u8], [details, rows]: &mut [Vec<i32>; 2]) -> Vec<i32> {
        let first = self.places[place].first == id.level;
        details.clear();
        details.resize(BANDS * SIDE * SIDE, 0);
        // The corners need no more than the first field of a tile, the south and the north two, the west and the east three.
        for (dy, dx) in (0..9).map(|k| (k / 3, k % 3)) {
            let record = if (dx, dy) == (1, 1) { own } else {
                let at = |n: u32, d: usize| (n + d as u32).checked_sub(1);
                let Some((x, y)) = at(id.x, dx).zip(at(id.y, dy)) else { continue };
                match self.get(Id { x, y, ..id }) { Some((p, record)) if p == place => record, _ => continue }
            };
            if record.is_empty() { continue }
            let mut lanes = Lanes::new(&self.tables, record);
            let fields = match (dx, dy) { (1, 1) => 4, (_, 1) => 3, (1, _) => 2, _ => 1 };
            // The tile's own details begin a block after those that it is made of.
            walk(first, fields, |_, _, _, page, contexts, out| lanes.read(page, contexts, out), |band, x, y, told, steps| {
                // A piece of a row lies in what is needed as a whole or not at all.
                let (Some(x), Some(y)) = ((x + dx * T + B).checked_sub(T), (y + dy * T + B).checked_sub(T)) else { return };
                if x >= SIDE || y >= SIDE { return }
                for ((o, v), step) in details[(band * SIDE + y) * SIDE + x..][..told.len()].iter_mut().zip(told).zip(steps) { *o = v * step }
            });
        }
        merged(parent, id, first, details, rows)
    }

    /// Gives way to the ground of a finer tile towards the middle of its place, in rasters with `margin` cells around the tile. Returns how far, out of 255.
    pub fn blend(&self, id: Id, margin: usize, ground: &[i32], height: &mut [i32]) -> Vec<u8> {
        let Some((place, _)) = self.get(id) else { return Vec::new() };
        let (share, side) = (self.places[place].share(), N + 1 + 2 * margin);
        let mut known = vec![0; side * side];
        for (j, ((known, height), ground)) in known.chunks_exact_mut(side).zip(height.chunks_exact_mut(side)).zip(ground.chunks_exact(side)).enumerate() {
            let ([left, y], cell) = (id.point(0, j, margin), id.cell());
            for (i, ((known, z), &ground)) in known.iter_mut().zip(height).zip(ground).enumerate() {
                let share = share(left + i as f64 * cell, y);
                *z += ((ground - *z) as f64 * share).round() as i32;
                *known = (255.0 * share) as u8;
            }
        }
        known
    }
}

/// Details to a side of what a tile is made of: its own and a block around them. The samples of the tile with its rim begin at the pair `FROM`.
const SIDE: usize = T + 2 * B;
const FROM: usize = B - RIM / 2;

/// A tile's ground from its parent and its details, rows first, then columns.
/// Millimetres that details of a level may lift the one above it: a sixteenth of their cell.
pub fn most(level: u8) -> i32 { (62.5 * ROOT / 256.0 / (1u64 << level) as f64) as i32 }
fn merged(parent: &[i32], id: Id, first: bool, details: &[i32], rows: &mut Vec<i32>) -> Vec<i32> {
    let most = most(id.level);
    let [left, bottom] = id.quadrant_offset(RIM).map(|o| o - FROM);
    let band = |b: usize, row: usize| -> &[i32; SIDE] { details[(b * SIDE + row) * SIDE..].first_chunk().unwrap() };
    rows.resize(2 * SIDE * W, 0);
    let (even, odd) = rows.split_at_mut(SIDE * W);
    for (row, (even, odd)) in even.chunks_exact_mut(W).zip(odd.chunks_exact_mut(W)).enumerate() {
        let mut means: [i32; SIDE] = *parent[(bottom + row) * W + left..].first_chunk().unwrap();
        if first { for (m, d) in means.iter_mut().zip(band(0, row)) { *m += d } }
        across(&means, band(1, row), most, even);
        across(band(2, row), band(3, row), most, odd);
    }
    for (even, odd) in even[W..].chunks_exact_mut(W).zip(odd.windows(2 * W).step_by(W)) {
        let (a, b) = odd.split_at(W);
        for ((e, a), b) in even.iter_mut().zip(a).zip(b) { *e -= lift(*a, *b, most) }
    }
    let mut out = Vec::with_capacity(W * W);
    for row in FROM..FROM + W / 2 {
        let [a, b, c, d] = from_fn(|k| &even[(row + k - 1) * W..][..W]);
        out.extend_from_slice(b);
        out.extend(odd[row * W..][..W].iter().zip(a).zip(b).zip(c).zip(d).map(|((((o, a), b), c), d)| o + midpoint(*a, *b, *c, *d)));
    }
    out.extend_from_slice(&even[(FROM + W / 2) * W..][..W]);
    out
}
/// A row of the tile from its means and its details.
#[inline(always)]
fn across(means: &[i32; SIDE], details: &[i32; SIDE], most: i32, out: &mut [i32]) {
    let mut even = [0; SIDE];
    for ((e, m), d) in even[1..].iter_mut().zip(&means[1..]).zip(details.windows(2)) { *e = m - lift(d[0], d[1], most) }
    for ((two, e), d) in out.chunks_exact_mut(2).zip(even[FROM - 1..].windows(4)).zip(&details[FROM..]) {
        two[0] = e[1];
        two[1] = d + midpoint(e[0], e[1], e[2], e[3])
    }
    out[W - 1] = even[FROM + W / 2];
}
