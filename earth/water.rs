//! Where the water of the Earth runs and how much of it, the ground, what that yields, the way of every sample, the streams,
//! and where they cross the edges of patches.
//!
//! A square of ground sums up as the basins that touch its edge, what each yields and the lowest passes between them, and four sums make that of the square
//! that they fill. Hollows that may keep their water go along up to the whole Earth, where it shows which of them fill. Down the same tree goes one answer for
//! each basin: by which step its water leaves, and what comes in and where. With these a patch is on its own.
use super::{grid::{Bits, each64}, ground::*, plains::Counts, store, streams::{self, Crossing, FLAT, OUT, STEPS, Traced, WATER}, sums::{self, BLOCK, Columns, Kind, Read, Sums, block}};
use crate::catalog::{coder::{signed, zigzag}, par, rng::{Quickly, mix}};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock, atomic::{AtomicUsize, Ordering::AcqRel}};

/// A kind besides those of a patch: ground under ice.
const ICE: u8 = 5;
/// Pixels of the maps to a side of the sheet and of a patch, and cells of eight samples to a side of a patch, by which yields are told.
const MAP: usize = 4096;
const AREA: usize = MAP * MAP;
const PIXELS: usize = MAP / GRID;
const CELLS: usize = N / 8;
/// °C from one code to the next, and seconds in a year.
const COOLER: f32 = 0.0065 / UNIT as f32;
const YEAR: f32 = 31_557_600.0;
/// Cubic metres a second from which on a stream is drawn, and what is left of one where it is lost.
const SOURCE: f32 = 0.03;
/// Water so many samples from the course of a known river is its own, and lies so many metres lower for whoever looks for its way.
const REACH: i32 = 64;
const TRENCH: f32 = 15.0;
/// The code of water at the level of the sea where it is widest.
const WIDE: u16 = ZERO - 6;
/// Samples beside a stream that are looked at for room to wind.
const ROOM: i32 = 8;
/// A lake without an outlet lies so many quarter metres below its brim at least, and loses so many cubic metres a second.
const DEEP: i32 = 12;
const LEAST: f32 = 0.05;

// The ground.

/// What water runs over, and what tells how much of it. `climate` holds the bytes of its map.
pub struct Land<'a> {
    /// Land below the sea that the sea does not reach: south, north, west, east.
    basins: &'a [[f64; 4]],
    climate: &'a [u8],
    /// The pieces of known rivers about each patch, by both ends in its samples and metres by which to lower the ground, and where those of each patch begin.
    courses: Vec<f32>,
    first: Vec<i64>,
    /// The floors of canyons too narrow for the ground of 64 m where streams run in them, as finer ground shows them: samples and codes by patch.
    canyons: HashMap<usize, Vec<(u32, u16)>>,
    /// Metres that a year could dry up at most, by eighths of a degree from -100 on.
    most: Vec<f32>,
    /// The share of the rain that does dry up, by the rain's part in the sum of both.
    dried: Vec<f32>,
    /// What the floods ask of each patch.
    counts: &'a Counts,
}

/// The ground of a patch: codes, 0 where the sea lies on it; kinds; metres between samples; and by cells of eight what a sample of land and one of open water
/// yields, in cubic metres a second, and metres a second that the bed of a stream loses.
struct Ground { z: Vec<u16>, kind: Vec<u8>, metres: f32, land: Vec<f32>, lake: Vec<f32>, sink: Vec<f32> }

/// The middle of a patch on the sheet, in metres.
fn middle(x: i32, y: i32) -> [f64; 2] { Earth::metres((x as f64 + 0.5) * N as f64, (y as f64 + 0.5) * N as f64) }

impl<'a> Land<'a> {
    pub fn open(e: &Earth, climate: &'a [u8], basins: &'a [[f64; 4]], counts: &'a Counts) -> Land<'a> {
        let (at, code) = (store::read::<u32>(&e.root, "water-canyons-at").unwrap(), store::read::<u16>(&e.root, "water-canyons-code").unwrap());
        let (some, mut of) = (store::read::<u32>(&e.root, "water-canyons").unwrap(), at.into_iter().zip(code));
        Land {
            basins, climate, counts,
            canyons: some.chunks(2).map(|c| (c[0] as usize, of.by_ref().take(c[1] as usize).collect())).collect(),
            courses: store::read(&e.root, "rivers-courses").unwrap(), first: store::read(&e.root, "rivers-first").unwrap(),
            most: (0..1600).map(|k| (0.46 * (0.0432 * (k as f32 / 8.0 - 100.0)).exp()).min(1.35)).collect(),
            dried: (0..=1024).map(|k| { let r = k as f32 / 1024.0; let r = r / (1.0 - r).max(1e-6); 0.99 * (1.0 + r.powf(3.28)).powf(-1.0 / 3.28) }).collect(),
        }
    }

    /// The ground of a patch, or nothing where all of it lies under the sea.
    fn lay(&self, e: &Earth, x: i32, y: i32) -> Option<Ground> {
        let (mut code, mut kind) = e.whole(x, y, |p| self.counts.see(key(x, y), p))?;
        for &(a, c) in self.canyons.get(&key(x, y)).into_iter().flatten() { if kind[a as usize] == LAND { code[a as usize] = code[a as usize].min(c) } }
        // Dry land lies over the sea, except in basins that the sea does not reach.
        let globe = |c: usize| e.globe((x as usize * N + c % CELLS * 8) as f64, (y as usize * N + c / CELLS * 8) as f64);
        let [south, north, west, east] = (0..81).map(|k| globe((k / 9 * 31) * CELLS + k % 9 * 31))
            .fold([90.0f64, -90.0, 180.0, -180.0], |s, [a, o]| [s[0].min(a - 0.2), s[1].max(a + 0.2), s[2].min(o - 0.2), s[3].max(o + 0.2)]);
        let near: Vec<&[f64; 4]> = self.basins.iter().filter(|b| b[0] < north && b[1] > south && b[2] < east && b[3] > west).collect();
        let shut: Vec<bool> = if near.is_empty() { Vec::new() } else {
            (0..CELLS * CELLS).map(|c| { let [a, o] = globe(c); near.iter().any(|b| b[0] < a && a < b[1] && b[2] < o && o < b[3]) }).collect()
        };
        let shut = |a: usize| !shut.is_empty() && shut[a / N / 8 * CELLS + a % N / 8];
        for (c, (codes, kinds)) in code.chunks_exact_mut(64).zip(kind.chunks_exact_mut(64)).enumerate() {
            if !codes.iter().zip(&*kinds).fold(false, |a, (&c, &k)| a | (c <= ZERO && k != SEA)) { continue }
            for (i, (z, k)) in codes.iter_mut().zip(kinds).enumerate() {
                if *z <= ZERO && *k != SEA && !shut(64 * c + i) { *z = ZERO + (*k == LAND) as u16 }
                if *k == SUNKEN { *k = LAND }
            }
        }
        for (c, &k) in code.iter_mut().zip(&kind) { *c = if k == SEA { 0 } else { (*c).max(1) } }
        let [east, north] = middle(x, y);
        let metres = (e.sheet.at(east, north).scale * CELL) as f32;
        let mut out = Ground { z: code, kind, metres, land: Vec::new(), lake: Vec::new(), sink: Vec::new() };
        self.weather(x, y, &mut out);
        Some(out)
    }

    /// What land and open water yield and stream beds lose. Where even the summer freezes, land turns to ice.
    fn weather(&self, x: i32, y: i32, g: &mut Ground) {
        let area = g.metres * g.metres / YEAR;
        let at = |v: i32, k: usize| (v * PIXELS as i32 + k as i32 - 1).clamp(0, MAP as i32 - 1) as usize;
        let highest = g.z.iter().copied().max().unwrap() as i32 - ZERO as i32;
        for v in [&mut g.land, &mut g.lake, &mut g.sink] { *v = Vec::with_capacity(CELLS * CELLS) }
        for j in 0..CELLS {
            let t = (j as f32 + 0.5) / 16.0 + 0.5;
            let (r, v) = (t as usize, t.fract());
            let line = |k: usize| -> [f32; PIXELS + 2] {
                let of = |r: usize, c: usize| self.climate[k * AREA + at(y, r) * MAP + at(x, c)] as f32;
                std::array::from_fn(|c| of(r, c) + v * (of(r + 1, c) - of(r, c)))
            };
            let (summer, winter, rain) = (line(4), line(5), line(1));
            for i in 0..CELLS {
                let t = (i as f32 + 0.5) / 16.0 + 0.5;
                let (c, u) = (t as usize, t.fract());
                let of = |l: &[f32]| l[c] + u * (l[c + 1] - l[c]);
                let (warm, cold, wet) = (of(&summer) / 3.0 - 40.0, of(&winter) / 3.0 - 40.0, 6.0 * (of(&rain) / 255.0).powi(2));
                if warm < COOLER * highest as f32 {
                    for a in (8 * j..8 * j + 8).map(|b| b * N + 8 * i) {
                        for (k, &z) in g.kind[a..a + 8].iter_mut().zip(&g.z[a..a + 8]) { *k = if *k == LAND && warm < COOLER * (z as i32 - ZERO as i32) as f32 { ICE } else { *k } }
                    }
                }
                // What a year could dry up at most, and does of the rain. Fitted to a hundred gauges, whose flows it gives within a factor of 1.4.
                let high = (g.z[(8 * j + 4) * N + 8 * i + 4] as i32 - ZERO as i32).max(0) as f32;
                let t = ((warm + cold) / 2.0 - COOLER * high + 100.0) * 8.0;
                let told = |all: &[f32], at: f32| { let (k, f) = (at as usize, at.fract()); all[k] + f * (all[(k + 1).min(all.len() - 1)] - all[k]) };
                let most = told(&self.most, t);
                let dried = wet * told(&self.dried, wet / (wet + most) * 1024.0);
                // Open water loses more in dry air and on high plateaus, as thirty lakes do.
                let taken = (most + 0.85 * (most - wet).max(0.0)) * (1.0 + (high / UNIT as f32 - 1500.0).max(0.0) / 3000.0);
                g.land.push((wet - dried) * area);
                g.lake.push((wet - taken) * area);
                g.sink.push(((taken - wet).max(0.0) + 18.0 * (1.0 - 2.5 * wet / most).max(0.0)) / YEAR);
            }
        }
    }

    /// Makes of the ground of a patch that which water runs over: deeper where deltas are wide, and lowered along what is known of its rivers. Tells what was there, in the
    /// order in which it went.
    fn led(&self, e: &Earth, x: i32, y: i32, g: &mut Ground) -> Vec<(u32, u16)> {
        let mut was = Vec::new();
        deepened(&mut g.z, &g.kind, &mut was);
        let own = key(x, y);
        let courses = &self.courses[5 * self.first[own] as usize..5 * self.first[own + 1] as usize];
        if !courses.is_empty() {
            // Narrow rivers as well, whose water the rules leave to the lines.
            let mut own = Bits::of(&g.kind, N, |k| k == LAKE || k == RIVER);
            if let Some(seen) = e.first(x, y) {
                let some = [&own, &Bits::of(&g.kind, N, |k| k == LAND), &Bits::of(seen.all(), N, |k| k == RIVER)];
                own = Bits::mix(some, |[own, land, river]| own | land & river);
            }
            guided(&mut g.z, &g.kind, &own, courses.as_chunks().0, e.globe((x * N as i32) as f64, (y * N as i32) as f64)[0] > 60.0, &mut was);
        }
        was
    }

    /// The samples of a patch where known rivers run and end, on the lowest ground about them.
    fn marked(&self, x: i32, y: i32, z: &[u16]) -> Vec<(u32, u8)> {
        let (own, n) = (key(x, y), N as i32);
        let mut out = Vec::new();
        for &[x, y, u, v, _] in self.courses[5 * self.first[own] as usize..5 * self.first[own + 1] as usize].as_chunks().0 {
            let parts = (u - x).hypot(v - y) as i32 + 1;
            for s in 0..parts {
                let (i, j) = ((x + (u - x) * s as f32 / parts as f32).round() as i32, (y + (v - y) * s as f32 / parts as f32).round() as i32);
                let (across, up) = ((i - 4).max(0)..(i + 5).min(n), (j - 4).max(0)..(j + 5).min(n));
                let lowest = up.flat_map(|r| across.clone().map(move |c| (r * n + c) as usize)).min_by_key(|&a| z[a]);
                if let Some(a) = lowest { out.push((a as u32, if x == u && y == v { ENDS } else { THROUGH })) }
            }
        }
        out
    }
}

/// Water as high as the sea lies deeper the further off its banks are, or nothing would tell the arms of a delta apart: so it takes the widest way out.
fn deepened(z: &mut [u16], kind: &[u8], was: &mut Vec<(u32, u16)>) {
    let level = Bits::of(z, N, |z| z == ZERO);
    if !level.any() { return }
    let mut banks = Bits::of(kind, N, |k| k == LAND || k == ICE);
    let water = Bits::mix([&level, &banks], |[level, banks]| level & !banks);
    for more in [1, 1, 2, 4, 8, 16] {
        banks = banks.grown(more);
        for a in Bits::mix([&water, &banks], |[water, banks]| water & !banks).each() { was.push((a as u32, z[a])); z[a] -= 1 }
    }
}
/// The square of how far a place lies from a line, both that and the end of the line as seen from where this begins.
#[inline(always)] fn apart(p: f32, q: f32, u: f32, v: f32) -> f32 {
    let t = ((p * u + q * v) / (u * u + v * v).max(1e-6)).clamp(0.0, 1.0);
    (p - t * u).powi(2) + (q - t * v).powi(2)
}
/// The columns or rows of a patch within so many samples of a way from one to another.
fn span(a: f32, b: f32, far: i32) -> std::ops::Range<i32> { (a.min(b) as i32 - far).max(0)..(a.max(b) as i32 + far + 2).min(N as i32) }
/// Tells how far to lower the water within `REACH` of a piece of a course: its `own` as a trench, and what lies between by half as much.
fn flooded(wet: &Bits, own: &Bits, low: &mut [u8], [x, y, u, v, down]: [f32; 5]) {
    let (trench, bridge) = ((UNIT as f32 * (down + TRENCH)) as u8, (UNIT as f32 * (down + 0.5 * TRENCH)) as u8);
    let (across, up) = (span(x, u, REACH), span(y, v, REACH));
    if across.is_empty() { return }
    for j in up { for w in across.start as usize / 64..=(across.end as usize - 1) / 64 {
        let mut some = wet.a[j as usize * N / 64 + w];
        while some != 0 {
            let a = j as usize * N + 64 * w + some.trailing_zeros() as usize;
            some &= some - 1;
            let much = if own.has(a) { trench } else { bridge };
            if low[a] >= much { continue }
            if apart((a % N) as f32 - x, j as f32 - y, u - x, v - y) < (REACH * REACH) as f32 { low[a] = much }
        }
    } }
}
/// Lowers the ground along the known courses of great rivers, so that they keep to them: their `own` water as a trench, narrows and bridges in it by half as
/// much, and the land next to them a little. Where the courses are `wild` only water counts.
fn guided(z: &mut [u16], kind: &[u8], own: &Bits, courses: &[[f32; 5]], wild: bool, was: &mut Vec<(u32, u16)>) {
    // What lies within two samples of such water, and by how many codes each sample goes down.
    let (wet, mut low) = (own.grown(2), vec![0u8; N * N]);
    if !wild {
        for &[x, y, u, v, down] in courses {
            let (across, up) = (span(x, u, REACH / 4), span(y, v, REACH / 4));
            if across.is_empty() { continue }
            for j in up { for (i, low) in across.clone().zip(&mut low[j as usize * N..][across.start as usize..]) {
                let far = apart(i as f32 - x, j as f32 - y, u - x, v - y).sqrt() / REACH as f32;
                *low = (*low).max(if far < 0.25 { (UNIT as f32 * down * (0.5 - 2.0 * far)) as u8 } else { 0 })
            } }
        }
        // That holds for dry land only.
        for a in wet.each() { low[a] = 0 }
    }
    let mut chord: Option<[f32; 5]> = None;
    for (k, &[x, y, u, v, down]) in courses.iter().enumerate() {
        // Water far from a course does not tell its pieces apart, so that several make one as long as they follow each other.
        let long = chord.map_or([x, y, u, v, down], |c| [c[0], c[1], u, v, down]);
        let on = courses.get(k + 1).is_some_and(|n| n[0] == u && n[1] == v && n[4] == down) && (u - long[0]).hypot(v - long[1]) < 24.0;
        chord = on.then_some(long);
        if !on { flooded(&wet, own, &mut low, long) }
    }
    // A trench lies deeper than the widest water of a delta, so that nothing leads a river out of it before its end. In basins below the sea there is none.
    for (c, some) in low.chunks_exact(64).enumerate() {
        if some.iter().fold(0, |a, b| a | b) == 0 { continue }
        for (i, &l) in some.iter().enumerate() {
            let a = 64 * c + i;
            if l == 0 || z[a] < WIDE || kind[a] == ICE || kind[a] == SEA { continue }
            was.push((a as u32, z[a]));
            z[a] = z[a].saturating_sub(l as u16).max(if own.has(a) { WIDE - 2 } else if wet.has(a) { WIDE - 1 } else { ZERO + 3 }).min(z[a]);
        }
    }
}

// Water.

/// Water is one number: in the high 42 bits cubic metres a second, in the low ones its share of the source of a stream, which takes `SOURCE` and 1 km², up to
/// one. In whole numbers, so that no order of adding matters.
const BITS: u32 = 22;
const FULL: u64 = (1 << BITS) - 1;
#[inline(always)] fn plus(a: u64, b: u64) -> u64 { (a & !FULL).wrapping_add(b & !FULL) | ((a & FULL) + (b & FULL)).min(FULL) }
/// Whether a stream is drawn from here on.
#[inline(always)] fn runs(w: u64) -> bool { w & FULL == FULL || w as i64 >= 1 << (2 * BITS) }
fn flow(w: u64) -> f32 { (w as i64 >> BITS) as f32 / (1u64 << BITS) as f32 }

/// What a sample of a cell yields as land and as open water, and its share of a source, in 64ths.
#[derive(Clone, Copy)] struct Yields { land: i64, lake: i64, share: i64 }
/// What some samples of a cell have of what is shared out among its 64: each a 64th, and those with the highest numbers what is left over.
#[inline(always)] fn part(all: i64, some: u64) -> i64 { (all >> 6) * some.count_ones() as i64 + (some & !1 << (63 - (all & 63))).count_ones() as i64 }
/// Which of eight are the same as one.
#[inline(always)] fn alike8(a: &[u32; 8], b: u32) -> u8 { let mut on = 0; for (q, a) in a.iter().enumerate() { on |= ((*a == b) as u8) << q } on }
impl Yields {
    /// What eight samples of a row of the cell yield. Its parts are shared out among all of its 64.
    #[inline(always)] fn eight(self, row: usize, kinds: &[u8; 8]) -> [u64; 8] {
        let part = |all: i64, u: usize| (all + (8 * row + u) as i64 >> 6) as u64;
        let land: [u64; 8] = std::array::from_fn(|u| part(self.land, u) << BITS | part(self.share, u));
        if *kinds == [LAND; 8] { return land }
        std::array::from_fn(|u| if kinds[u] == LAKE { part(self.lake, u) << BITS | land[u] & FULL } else if kinds[u] == ICE { land[u] & !FULL } else { land[u] })
    }
}
impl Ground {
    /// What the cells of a row yield, beginning with the one at a sample.
    fn yields(&self, x: usize, y: usize) -> impl Iterator<Item = Yields> + '_ {
        let (fine, least, first) = ((1u64 << (BITS + 6)) as f32, (self.metres * self.metres / 1e6).min(1.0), y / 8 * CELLS + x / 8);
        self.land[first..].iter().zip(&self.lake[first..]).map(move |(&land, &lake)| {
            Yields { land: (land * fine) as i64, lake: (lake * fine) as i64, share: ((land / SOURCE).min(least) * fine) as i64 }
        })
    }
    /// The kinds of eight samples of a row.
    #[inline(always)] fn eight(&self, x: usize, y: usize) -> &[u8; 8] { self.kind[y * N + x..].first_chunk().unwrap() }
}

// The tree.

const NEAR: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];  // In the order of the samples; 7 - d leads back.
/// The places of these among `STEPS`.
const AS: [u8; 8] = [4, 2, 5, 0, 1, 6, 3, 7];
const PIT: u8 = 8;
const NONE: u32 = u32::MAX;
const OCEAN: u32 = 0;
/// Samples to a side of the squares that a patch is parted into.
const LEAF: usize = 512;

/// Samples stand in one order all over the Earth: by height, then row, then column; and passes by the higher of their two samples, then the way to the lower
/// one. So no two are alike, and each question has one answer, whoever asks it.
#[inline(always)] fn order(z: u16, x: i32, y: i32, d: usize) -> u64 { (z as u64) << 43 | (y as u64) << 23 | (x as u64) << 3 | d as u64 }

/// A step from a sample to one beside it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)] struct Step { x: i32, y: i32, d: u8 }
impl Step {
    fn from(self) -> (i32, i32) { (self.x, self.y) }
    fn to(self) -> (i32, i32) { let d = NEAR[self.d as usize]; (self.x + d.0, self.y + d.1) }
    fn back(self) -> Step { let (x, y) = self.to(); Step { x, y, d: 7 - self.d } }
}
/// A pass and the basins of its higher and its lower sample.
#[derive(Clone, Copy)] struct Pass { key: u64, a: u32, b: u32 }
impl Pass { fn step(&self) -> Step { Step { x: (self.key >> 3 & 0xF_FFFF) as i32, y: (self.key >> 23 & 0xF_FFFF) as i32, d: self.key as u8 & 7 } } }
/// Two basins between which water can pass, and the step from the first to the second.
type Joint = (u32, u32, Step);

/// Marks of a basin: known rivers run through it, or end in it, and it touches no edge but may keep its water.
const THROUGH: u8 = 1;
const ENDS: u8 = 2;
const STAYS: u8 = 4;
/// What tells whether a basin runs over: its lowest sample, or `u16::MAX` where its way leads on; its marks; and the cubic metres a second that lakes in it lose which run over all the same.
#[derive(Clone, Copy)] struct Bowl { low: u16, marks: u8, spent: f32 }
const SEA_BOWL: Bowl = Bowl { low: 0, marks: 0, spent: 0.0 };

/// What basins lose: a height for each part, once water stands at which it is lost, and cubic metres a second as the first bits of a float. And where the parts
/// of each begin.
#[derive(Default)] struct Losses { begin: Vec<u32>, all: Vec<(u16, u16)> }
impl Losses {
    fn of(&self, k: usize) -> impl Iterator<Item = (u16, f32)> + '_ {
        let own = if self.all.is_empty() { 0..0 } else { self.begin[k] as usize..self.begin[k + 1] as usize };
        self.all[own].iter().map(|&(h, l)| (h, f32::from_bits((l as u32) << 15)))
    }
    /// Those of the basins that others became, by half octaves of the height over the lowest part.
    fn gathered(name: &[u32], count: usize, parts: impl Fn(usize, &mut dyn FnMut(u16, f32))) -> Losses {
        const BINS: usize = 34;
        // From how many a basin has some, the last of these, and the height of the lowest.
        let mut from = vec![(0u32, 0u32, u16::MAX); count];
        for (k, &n) in name.iter().enumerate() {
            if n == OCEAN { continue }
            let (f, mut any) = (&mut from[n as usize], false);
            parts(k, &mut |h, _| { any = true; f.2 = f.2.min(h) });
            if any { f.0 += 1; f.1 = k as u32 }
        }
        let mut slot = vec![NONE; count];
        let mut many = 0;
        for (s, f) in slot.iter_mut().zip(&from) { if f.0 > 1 { *s = many; many += 1 } }
        let mut bins = vec![[0f32; 2]; many as usize * BINS];
        for (k, &n) in name.iter().enumerate() {
            let s = slot[n as usize];
            if s == NONE { continue }
            parts(k, &mut |h, l| {
                let up = (h - from[n as usize].2) as f32;
                let b = &mut bins[s as usize * BINS + if up < 1.0 { 0 } else { 1 + (2.0 * up.log2()) as usize }];
                *b = [b[0] + l, b[1] + l * h as f32];
            });
        }
        let mut out = Losses { begin: vec![0], all: Vec::new() };
        for (s, f) in slot.iter().zip(&from) {
            let mut put = |h: u16, l: f32| out.all.push((h, (l.to_bits() + (1 << 14) >> 15) as u16));
            if *s != NONE {
                for b in &bins[*s as usize * BINS..][..BINS] { if b[0] > 0.0 { put((b[1] / b[0] + 0.5) as u16, b[0]) } }
            } else if f.0 == 1 { parts(f.1 as usize, &mut put) }
            out.begin.push(out.all.len() as u32);
        }
        out
    }
}

/// What a square is for all beyond it.
#[derive(Default)]
struct Part {
    x: i32, y: i32, side: i32,
    /// What each basin yields, whether it can keep that, and what it loses as it fills. The first one is the ocean.
    yields: Vec<u64>,
    bowls: Vec<Bowl>,
    losses: Losses,
    passes: Vec<Pass>,
    /// The steps by which ways lead out of the square, and the basin that ends there.
    doors: Vec<(Step, u32)>,
    /// Height and basin of the samples along the edges: south, north, west, east.
    edge: [Vec<(u16, u32)>; 4],
}
impl Part {
    /// Lets go of what nobody asks for once the square is part of a greater one.
    fn joined(&mut self) { (self.bowls, self.losses, self.passes, self.doors) = Default::default() }
    fn holds(&self, (x, y): (i32, i32)) -> bool { x >= self.x && y >= self.y && x < self.x + self.side && y < self.y + self.side }
    fn at(&self, (x, y): (i32, i32)) -> (u16, u32) {
        let (i, j) = ((x - self.x) as usize, (y - self.y) as usize);
        if j == 0 { self.edge[0][i] } else if j == self.side as usize - 1 { self.edge[1][i] } else if i == 0 { self.edge[2][j] } else { self.edge[3][j] }
    }
}

fn find(up: &mut [u32], mut k: u32) -> u32 { while up[k as usize] != k { let g = up[up[k as usize] as usize]; up[k as usize] = g; k = g } k }

/// The answers for a square: by which step the water of each of its basins leaves, `PIT` if it stays there, unless it reaches the ocean, and how much comes in
/// by which steps.
#[derive(Default, Clone)] struct Told { outs: Vec<Option<Step>>, gets: Vec<(Step, u64)> }
const STAY: Step = Step { x: 0, y: 0, d: PIT };

/// What a square was made of, in numbers of its own: the joints that water runs over, whichever way, the passes that wait for what lies outside, which of the
/// basins that are left each one became, and which of them has the lowest sample of each of those.
struct Merged { name: Vec<u32>, joints: Vec<Joint>, waiting: Vec<Pass>, pits: Vec<u32> }

/// What `settle` makes of basins: how they were merged, the passes between those left, what these yield and whether they can keep it, and up to which height
/// the losses of each basin are counted already.
struct Settled { merged: Merged, passes: Vec<Pass>, yields: Vec<u64>, bowls: Vec<Bowl>, over: Vec<u16> }

/// Goes through the passes from the lowest up. A basin that touches no edge spills over the first that it meets, whatever lies outside, unless it may keep its
/// water; two that do or may wait. `most` is what each basin loses at most, and `lost` what between two heights.
fn settle(
    mut open: Vec<bool>, mut yields: Vec<u64>, mut bowls: Vec<Bowl>, passes: &[Pass], mut joints: Vec<Joint>, mut most: Vec<f32>,
    lost: &dyn Fn(u32, u16, u16) -> f32,
) -> Settled {
    let count = open.len();
    let mut own: Vec<u32> = (0..count as u32).collect();
    let (mut pit, mut ring, mut over) = (own.clone(), own.clone(), vec![0u16; count]);
    // Makes one of two, whose lowest sample is that of `low`. Its members stand in a ring.
    let mut merge = |own: &mut [u32], ring: &mut [u32], open: &mut [bool], yields: &mut [u64], bowls: &mut [Bowl], most: &mut [f32], [a, b, low]: [u32; 3]| {
        let (keep, gone) = (a.min(b) as usize, a.max(b) as usize);
        let (p, q) = (bowls[keep], bowls[gone]);
        pit[keep] = pit[low as usize];
        bowls[keep] = Bowl { low: bowls[low as usize].low, marks: p.marks | q.marks, spent: p.spent + q.spent };
        own[gone] = keep as u32;
        ring.swap(keep, gone);
        open[keep] |= open[gone];
        yields[keep] = plus(yields[keep], yields[gone]);
        most[keep] += most[gone];
    };
    for &(a, b, _) in &joints {
        let (a, b) = (find(&mut own, a), find(&mut own, b));
        if a == b { continue }
        let low = if bowls[a as usize].low < bowls[b as usize].low { a } else { b };
        merge(&mut own, &mut ring, &mut open, &mut yields, &mut bowls, &mut most, [a, b, low]);
    }
    let mut all = own.clone();  // What hangs together by any pass, filled or waiting.
    let mut waiting = Vec::new();
    for p in passes {
        let (a, b) = (find(&mut all, p.a), find(&mut all, p.b));
        if a == b { continue }
        all[a.max(b) as usize] = a.min(b);
        let (a, b, h) = (find(&mut own, p.a), find(&mut own, p.b), (p.key >> 43) as u16);
        // Which of both loses much and runs over all the same: such lakes hand their water on. One that may keep it stays open.
        let lakes = [a, b].map(|k| {
            let bowl = bowls[k as usize];
            if open[k as usize] || (h as i32) < bowl.low as i32 + DEEP { return false }
            let gain = flow(yields[k as usize]) - bowl.spent;
            if bowl.marks & (THROUGH | ENDS) == THROUGH || most[k as usize] - gain.min(0.0) < LEAST { return false }
            let (mut much, mut q) = (0.0, k);
            loop { much += lost(q, over[q as usize], h); q = ring[q as usize]; if q == k { break } }
            let need = much - gain.min(0.0);
            if need < LEAST { return false }
            if bowl.marks & ENDS == 0 && gain >= need {
                loop { over[q as usize] = h; q = ring[q as usize]; if q == k { break } }
                bowls[k as usize].spent += much;
                most[k as usize] -= much;
                return true;
            }
            open[k as usize] = true;
            bowls[k as usize].marks |= STAYS;
            false
        });
        if open[a as usize] && open[b as usize] { waiting.push(*p); continue }
        let low = if lakes[0] != lakes[1] { if lakes[0] { b } else { a } } else if bowls[a as usize].low < bowls[b as usize].low { a } else { b };
        merge(&mut own, &mut ring, &mut open, &mut yields, &mut bowls, &mut most, [a, b, low]);
        joints.push((p.a, p.b, p.step()));
    }
    let left: Vec<usize> = (0..count).filter(|&k| own[k] == k as u32).collect();
    let mut name = vec![NONE; count];
    for (n, &k) in left.iter().enumerate() { name[k] = n as u32 }
    let name: Vec<u32> = (0..count).map(|k| name[find(&mut own, k as u32) as usize]).collect();
    let passes = waiting.iter().map(|p| Pass { key: p.key, a: name[p.a as usize], b: name[p.b as usize] }).collect();
    let merged = Merged { name, joints, waiting, pits: left.iter().map(|&k| pit[k]).collect() };
    Settled { merged, passes, yields: left.iter().map(|&k| yields[k]).collect(), bowls: left.iter().map(|&k| bowls[k]).collect(), over }
}

/// Carries the water of all basins to where it leaves, which is given for one of each group that hangs together. `water` is what each yields and gets.
fn spread(first: impl Iterator<Item = (u32, Option<Step>)>, joints: &[Joint], mut water: Vec<u64>) -> Told {
    let count = water.len();
    let mut begin = vec![0u32; count + 1];
    for &(a, b, _) in joints { begin[a as usize + 1] += 1; begin[b as usize + 1] += 1 }
    for k in 0..count { begin[k + 1] += begin[k] }
    // Beside each basin its neighbours, and the step by which they would run into it.
    let mut beside = vec![(0u32, Step { x: 0, y: 0, d: 0 }); begin[count] as usize];
    let mut at = begin.clone();
    for &(a, b, s) in joints { for (k, n, s) in [(a, b, s.back()), (b, a, s)] { let q = &mut at[k as usize]; beside[*q as usize] = (n, s); *q += 1 } }
    let (mut outs, mut seen) = (vec![None; count], vec![false; count]);
    let mut order: Vec<(u32, u32)> = first.map(|(k, o)| { outs[k as usize] = o; seen[k as usize] = true; (k, NONE) }).collect();
    let mut next = 0;
    while next < order.len() {
        let k = order[next].0;
        next += 1;
        for &(n, s) in &beside[begin[k as usize] as usize..begin[k as usize + 1] as usize] {
            if !std::mem::replace(&mut seen[n as usize], true) { outs[n as usize] = Some(s); order.push((n, k)) }
        }
    }
    let mut gets = Vec::with_capacity(joints.len());
    for &(k, to) in order.iter().rev() {
        if to == NONE { continue }
        water[to as usize] = plus(water[to as usize], water[k as usize]);
        gets.push((outs[k as usize].unwrap(), water[k as usize]));
    }
    Told { outs, gets }
}

/// How far apart in a square with `s` samples to a row, and a rim, those lie that the ways lead to.
fn offsets(s: usize) -> [isize; 16] { std::array::from_fn(|d| if d < 8 { NEAR[d].1 as isize * s as isize + NEAR[d].0 as isize } else { 0 }) }
/// Marks a sample of the sea or about a square beside its way, and one that is done.
const SHUT: u8 = 0xF0;
/// Finds the steepest way down from every sample of a square, in a raster with `w` samples to a row and one more about the square. `row` gives the rows of the ground
/// there from the one before the square on. The sea is 0.
fn steepest(way: &mut [u8], w: usize, side: usize, mut row: impl FnMut(usize, &mut [u16])) {
    let mut rows = [(); 3].map(|_| vec![0u16; side + 2]);
    for (j, rows) in rows[1..].iter_mut().enumerate() { row(j, rows) }
    way[..w].fill(SHUT | PIT);
    for (j, way) in way[w..].chunks_exact_mut(w).take(side + 1).enumerate() {
        if j == side { way.fill(SHUT | PIT); break }
        rows.rotate_left(1);
        row(j + 2, &mut rows[2]);
        way[0] = SHUT | PIT;
        way[side + 1..].fill(SHUT | PIT);
        for a in (0..side).step_by(MANY) {
            let near = std::array::from_fn(|d| rows[(NEAR[d].1 + 1) as usize][(a as i32 + 1 + NEAR[d].0) as usize..].first_chunk().unwrap());
            *way[a + 1..].first_chunk_mut().unwrap() = down(rows[1][a + 1..].first_chunk().unwrap(), near);
        }
    }
}
/// The steepest way from each of some samples to one of those beside it.
const MANY: usize = 32;
#[cfg(target_feature = "avx512bw")]
#[inline(always)] fn down(own: &[u16; MANY], near: [&[u16; MANY]; 8]) -> [u8; MANY] {
    use std::arch::x86_64::*;
    unsafe {
        let one = _mm512_set1_epi16(1);
        let load = |a: &[u16; MANY]| _mm512_loadu_si512(a.as_ptr().cast());
        let own = load(own);
        let more = _mm512_add_epi16(own, one);
        // One more than each falls to the sides, or to the corners, or 0 where it does not, and the way. Of two as high the one that comes first counts as the lower.
        let steep = |ways: [usize; 4]| {
            let (mut best, mut to) = (_mm512_setzero_si512(), _mm512_set1_epi16(PIT as i16));
            for d in ways {
                let fall = _mm512_subs_epu16(more, load(near[d]));
                let least = if d < 4 { best } else { _mm512_max_epu16(best, one) };
                let on = _mm512_cmpgt_epu16_mask(fall, least);
                (best, to) = (_mm512_mask_mov_epi16(best, on, fall), _mm512_mask_mov_epi16(to, on, _mm512_set1_epi16(d as i16)));
            }
            (best, to)
        };
        let ((side, straight), (corner, across)) = (steep([1, 3, 4, 6]), steep([0, 2, 5, 7]));
        // A corner lies farther off.
        let part = |side: __m256i, corner: __m256i| {
            let far = |v: __m256i, times: i32| _mm512_mullo_epi32(_mm512_sub_epi32(_mm512_cvtepu16_epi32(v), _mm512_set1_epi32(1)), _mm512_set1_epi32(times));
            let (side, corner) = (far(side, 181), far(corner, 128));
            (_mm512_cmpgt_epi32_mask(side, corner) as u32, _mm512_cmplt_epi32_mask(side, corner) as u32)
        };
        let (low, high) = (part(_mm512_castsi512_si256(side), _mm512_castsi512_si256(corner)), part(_mm512_extracti64x4_epi64::<1>(side), _mm512_extracti64x4_epi64::<1>(corner)));
        let way = _mm512_mask_mov_epi16(_mm512_mask_mov_epi16(_mm512_min_epu16(straight, across), low.0 | high.0 << 16, straight), low.1 | high.1 << 16, across);
        let way = _mm512_mask_mov_epi16(way, _mm512_testn_epi16_mask(own, own), _mm512_set1_epi16((SHUT | PIT) as i16));
        std::mem::transmute(_mm512_cvtepi16_epi8(way))
    }
}
#[cfg(not(target_feature = "avx512bw"))]
fn down(own: &[u16; MANY], near: [&[u16; MANY]; 8]) -> [u8; MANY] {
    std::array::from_fn(|q| {
        let (mut best, mut to) = (-1, PIT);
        for d in 0..8 {
            let fall = (own[q] as i32 - near[d][q] as i32) * if NEAR[d].0 * NEAR[d].1 == 0 { 181 } else { 128 };
            let fall = if fall == 0 && d >= 4 { -1 } else { fall };
            if fall > best { (best, to) = (fall, d as u8) }
        }
        if own[q] == 0 { SHUT | PIT } else { to }
    })
}
/// Adds to the way of each sample of land in some rows of a square how many run into it, times 16.
fn inflows(way: &mut [u8], w: usize, side: usize, rows: std::ops::Range<usize>) {
    let (off, mut into) = (offsets(w), vec![0u8; side]);
    for a in rows.map(|j| (j + 1) * w + 1) {
        into.fill(0);
        for d in 0..8 { for (i, w) in into.iter_mut().zip(&way[a.wrapping_add_signed(-off[d])..]) { *i += (w & 15 == d as u8) as u8 } }
        for (w, i) in way[a..].iter_mut().zip(&into) { *w = if *w < 16 { *w | i << 4 } else { *w } }
    }
}
/// Samples to a side of the squares in which these are gone over.
const FEW: usize = 64;
/// Goes down the ways of a square from all sources, in smaller ones so that most stays in the cache: `visit` is given each sample once all that runs into it
/// has been, and the one that it leads to, which is itself for a pit. `ready` is told before how many rows of the square will be asked for.
#[inline(always)] fn descended<T>(
    way: &mut [u8], w: usize, side: usize, list: &mut Vec<u32>, to: &mut T, mut ready: impl FnMut(&mut T, std::ops::Range<usize>), mut visit: impl FnMut(&mut T, usize, usize),
) {
    let (off, mut there) = (offsets(w), 0);
    list.resize(side * side + FEW, 0);
    for q in 0..(side / FEW).pow(2) {
        let (y, x) = (q / (side / FEW) * FEW, q % (side / FEW) * FEW);
        if x == 0 {
            // As far ahead as water may run from these, while they are in the cache.
            let from = std::mem::replace(&mut there, (y + 2 * FEW).min(side));
            inflows(way, w, side, from..there);
            ready(to, from..there)
        }
        let (mut len, mut next, end) = (0, 0, (y + FEW + 1) * w);
        for first in (y..y + FEW).map(|j| (j + 1) * w + x + 1) { len += zeros(way[first..].first_chunk().unwrap(), first as u32, &mut list[len..]) }
        while next < len {
            // All of these come from the lines above, and the rim keeps their neighbours inside.
            unsafe {
                let k = *list.get_unchecked(next) as usize;
                let own = way.get_unchecked_mut(k);
                let n = k.wrapping_add_signed(off[(*own & 15) as usize]);
                *own |= SHUT;
                visit(to, k, n);
                let left = way.get_unchecked_mut(n);
                *left = left.wrapping_sub(16);
                *list.get_unchecked_mut(len) = n as u32;
                // The next row of squares finds its own.
                len += (*left < 16 && n < end) as usize;
            }
            next += 1;
        }
    }
}
/// Puts down a pass for each bit: its sample, eight bits to each from the `first` on, and the way from bit 27 on.
#[cfg(target_feature = "avx512f")]
#[inline(always)] fn listed(some: u64, first: u32, out: &mut Vec<u32>) {
    use std::arch::x86_64::*;
    out.reserve(64 + 16);
    for k in 0..4 { unsafe {
        let on = (some >> (16 * k)) as u16;
        let ways = _mm512_setr_epi32(0, 1 << 27, 2 << 27, 3 << 27, 4 << 27, 5 << 27, 6 << 27, 7 << 27, 1, 1 | 1 << 27, 1 | 2 << 27, 1 | 3 << 27, 1 | 4 << 27, 1 | 5 << 27, 1 | 6 << 27, 1 | 7 << 27);
        _mm512_storeu_si512(out.as_mut_ptr().add(out.len()).cast(), _mm512_maskz_compress_epi32(on, _mm512_add_epi32(ways, _mm512_set1_epi32((first + 2 * k) as i32))));
        out.set_len(out.len() + on.count_ones() as usize);
    } }
}
#[cfg(not(target_feature = "avx512f"))]
fn listed(mut some: u64, first: u32, out: &mut Vec<u32>) { while some != 0 { let q = some.trailing_zeros(); out.push(first + q / 8 | (q % 8) << 27); some &= some - 1 } }
/// Puts down the numbers of those of 64 samples that nothing runs into, and tells how many. The first has the number `first`.
#[cfg(target_feature = "avx512f")]
fn zeros(way: &[u8; FEW], first: u32, out: &mut [u32]) -> usize {
    use std::arch::x86_64::*;
    let (mut len, out) = (0, &mut out[..FEW]);
    for (k, some) in way.as_chunks::<16>().0.iter().enumerate() { unsafe {
        let on = _mm512_cmplt_epu32_mask(_mm512_cvtepu8_epi32(_mm_loadu_si128(some.as_ptr().cast())), _mm512_set1_epi32(16));
        let all = _mm512_add_epi32(_mm512_set1_epi32((first + 16 * k as u32) as i32), _mm512_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15));
        // No more than 16 `k` are there yet.
        _mm512_storeu_si512(out.as_mut_ptr().add(len).cast(), _mm512_maskz_compress_epi32(on, all));
        len += on.count_ones() as usize;
    } }
    len
}
#[cfg(not(target_feature = "avx512f"))]
fn zeros(way: &[u8; FEW], first: u32, out: &mut [u32]) -> usize {
    let mut len = 0;
    for (k, w) in way.iter().enumerate() { out[len] = first + k as u32; len += (*w < 16) as usize }
    len
}

/// A square of ground and all that is known of it by itself: also the basin of each sample.
struct Leaf { part: Part, merged: Merged, basin: Vec<u32> }

/// What a square has for hollows that may stay dry: by cells of eight samples what one more of open water loses against land; samples with what known rivers do
/// there; and by row and cell which samples are lakes already.
struct Hollows<'a> { loss: Vec<f32>, marks: Vec<(u32, u8)>, lake: &'a dyn Fn(usize, usize) -> [bool; 8] }

/// Sums up a square of `ground`, which begins at a sample of that. `z` has a sample more on each side; the sea is 0.
fn leaf(z: &[u16], ground: &Ground, [i0, j0]: [usize; 2], x0: i32, y0: i32, side: usize, hollows: &Hollows) -> Leaf {
    let (s, all, off) = (side + 2, (side + 2) * (side + 2), offsets(side + 2));
    let place = |k: usize| (x0 + (k % s) as i32 - 1, y0 + (k / s) as i32 - 1);
    let mut way = vec![0; all];
    steepest(&mut way, s, side, |j, row| row.copy_from_slice(&z[j * s..][..s]));
    // Ways end in pits, over the edge and in the sea; from there up each sample is of the basin of the one that it leads to.
    let mut basin: Vec<u32> = z.iter().map(|&z| if z != 0 { NONE } else { OCEAN }).collect();
    let (mut bowls, mut base, mut doors) = (vec![SEA_BOWL], vec![0u16], Vec::new());
    let mut ends = |k: usize, low: u16| { basin[k] = bowls.len() as u32; bowls.push(Bowl { low, ..SEA_BOWL }); base.push(z[k]); basin[k] };
    for first in (1..=side).flat_map(|j| (j * s + 1..j * s + 1 + side).step_by(64)) {
        let mut some = each64(&way[first..], &[PIT; 64], |w, pit| w == pit);
        while some != 0 {
            let k = first + some.trailing_zeros() as usize;
            some &= some - 1;
            // What lies deeper than the sea only to lead water does not make a hollow deep.
            ends(k, if z[k] < WIDE - 2 { z[k] } else { z[k].max(ZERO + 1) });
        }
    }
    for q in 0..side { for (from, k) in [(0, s + 1 + q), (1, side * s + 1 + q), (2, (q + 1) * s + 1), (3, (q + 1) * s + side)] {
        // The corners come twice.
        let (n, d) = (k.wrapping_add_signed(off[(way[k] & 15) as usize]), way[k] & 15);
        let out = n / s == 0 || n / s == side + 1 || n % s == 0 || n % s == side + 1;
        if out && z[k] != 0 && z[n] != 0 && (from < 2 || q > 0 && q + 1 < side) { let (x, y) = place(k); doors.push((Step { x, y, d }, ends(k, u16::MAX))) }
    } }
    // The land from the sources down, and back up.
    let (mut down, mut len) = (vec![0u32; side * side], 0);
    descended(&mut way, s, side, &mut Vec::new(), &mut (), |_, _| (), |_, k, _| { down[len] = k as u32; len += 1 });
    for &k in down[..len].iter().rev() { unsafe {
        let k = k as usize;
        let (b, own) = (*basin.get_unchecked(k.wrapping_add_signed(off[(*way.get_unchecked(k) & 15) as usize])), basin.get_unchecked_mut(k));
        *own = if b == NONE { *own } else { b };
    } }
    let count = bowls.len();
    // For each its water and the shares in it, cell by cell: few basins lie in one.
    let mut sums = vec![[0i64; 2]; count];
    for (r, (c, y)) in (0..side).step_by(8).flat_map(|r| (0..side).step_by(8).zip(ground.yields(i0, j0 + r)).map(move |c| (r, c))) {
        let (first, mut left) = ((r + 1) * s + c + 1, !0u64);
        let mut kinds = [0u8; 64];
        for (j, row) in kinds.as_chunks_mut::<8>().0.iter_mut().enumerate() { *row = *ground.eight(i0 + c, j0 + r + j) }
        let (lake, ice) = (each64(&kinds, &[LAKE; 64], |a, b| a == b), each64(&kinds, &[ICE; 64], |a, b| a == b));
        while left != 0 {
            let q = left.trailing_zeros() as usize;
            let b = basin[first + q / 8 * s + q % 8];
            let mut own = 0;
            for j in 0..8 { own |= (alike8(basin[first + j * s..].first_chunk().unwrap(), b) as u64) << (8 * j) }
            let sum = &mut sums[b as usize];
            *sum = [sum[0] + part(y.land, own & !lake) + part(y.lake, own & lake), sum[1] + part(y.share, own & !ice)];
            left &= !own;
        }
    }
    let yields: Vec<u64> = sums.into_iter().map(|[flow, share]| (flow as u64) << BITS | (share as u64).min(FULL)).collect();
    for q in 0..s { for k in [q, all - s + q, q * s, q * s + s - 1] { basin[k] = NONE } }
    // A sample is a pass where a lower one of another basin lies beside it, unless a lower sample of its own basin touches that one too. In a ring about each a
    // side touches the two next to it on either hand, a corner one.
    const RING: [usize; 8] = [0, 1, 2, 4, 7, 6, 5, 3];
    let mut found = Vec::with_capacity(all / 2);
    for (j, c) in (1..=side).flat_map(|j| (0..side).step_by(64).map(move |c| (j, c))) {
        let at = j * s + 1 + c;
        let (mut same, mut lower, mut own, mut ways) = ([0u64; 8], [0u64; 8], [0u64; 8], [0u64; 8]);
        for (b, &d) in RING.iter().enumerate() {
            let (n, (i, up)) = (at.wrapping_add_signed(off[d]), NEAR[d]);
            // Nothing passes to the rim.
            let inside = if up < 0 && j == 1 || up > 0 && j == side { 0 } else { !((i < 0 && c == 0) as u64 | ((i > 0 && c + 64 == side) as u64) << 63) };
            lower[b] = inside & if d < 4 { each64(&z[at..], &z[n..], |a, b| b <= a) } else { each64(&z[at..], &z[n..], |a, b| b < a) };
            same[b] = each64(&basin[at..], &basin[n..], |a, b| a == b);
            own[b] = same[b] & lower[b];
        }
        for b in 0..8 {
            let touched = own[(b + 1) % 8] | own[(b + 7) % 8] | if b % 2 == 1 { own[(b + 2) % 8] | own[(b + 6) % 8] } else { 0 };
            ways[RING[b]] = lower[b] & !same[b] & !touched;
        }
        // From bits by way to bits by sample, eight samples to a number.
        let bytes = ways.map(u64::to_le_bytes);
        for q in 0..8 {
            let mut some = u64::from_le_bytes(std::array::from_fn(|d| bytes[d][q]));
            for (by, mask) in [(7, 0x00AA_00AA_00AA_00AA), (14, 0x0000_CCCC_0000_CCCC), (28, 0xF0F0_F0F0)] { let t = (some ^ some >> by) & mask; some ^= t ^ t << by }
            listed(some, (at + 8 * q) as u32, &mut found);
        }
    }
    // By height; they came in the order of the samples, and stay in it.
    let split = |f: u32| ((f & 0x7FF_FFFF) as usize, f as usize >> 27);
    let (low, high) = found.iter().map(|&f| z[split(f).0]).fold((u16::MAX, 0), |(low, high), z| (low.min(z), high.max(z)));
    let mut at = vec![0u32; high.saturating_sub(low) as usize + 2];
    for &f in &found { at[(z[split(f).0] - low) as usize + 1] += 1 }
    for v in 1..at.len() { at[v] += at[v - 1] }
    let mut passes = vec![Pass { key: 0, a: 0, b: 0 }; found.len()];
    for f in found {
        let (k, d) = split(f);
        let ((x, y), q) = (place(k), &mut at[(z[k] - low) as usize]);
        passes[*q as usize] = Pass { key: order(z[k], x, y, d), a: basin[k], b: basin[k.wrapping_add_signed(off[d])] };
        *q += 1;
    }
    let line = |first: usize, step: usize| -> Vec<(u16, u32)> { (0..side).map(|q| (z[first + q * step], basin[first + q * step])).collect() };
    let mut edge = [line(s + 1, 1), line(side * s + 1, 1), line(s + 1, s), line(s + side, s)];
    let mut open = vec![false; count];
    open[0] = true;
    for v in edge.iter().flatten() { open[v.1 as usize] = true }
    // What each basin loses, by octaves of the height over its lowest sample.
    const OCTAVES: usize = 13;
    let mut lost: Vec<f32> = Vec::new();
    for &(k, m) in &hollows.marks { bowls[basin[k as usize] as usize].marks |= m }
    bowls[0] = SEA_BOWL;
    if hollows.loss.iter().any(|&l| l > 0.0) {
        lost = vec![0.0; count * OCTAVES];
        for j in 0..side { for (c, &l) in hollows.loss[j / 8 * (side / 8)..][..side / 8].iter().enumerate() {
            if l == 0.0 { continue }
            let (first, wet) = ((j + 1) * s + 8 * c + 1, (hollows.lake)(j, c));
            for (k, wet) in (first..first + 8).zip(wet) {
                let b = basin[k] as usize;
                let up = z[k].saturating_sub(base[b]) as u32;
                lost[b * OCTAVES + (32 - up.leading_zeros() as usize).min(OCTAVES - 1)] += if wet { 0.0 } else { l };
            }
        } }
    }
    let octaves = |k: usize| if lost.is_empty() { &[][..] } else { &lost[k * OCTAVES..][..OCTAVES] };
    let upto = |k: u32, h: u16| -> f32 {
        let up = (h as i32 - base[k as usize] as i32 + 1) as f32;
        let share = |b: usize| { let from = if b == 0 { 0.0 } else { (1 << (b - 1)) as f32 }; ((up - from) / from.max(1.0)).clamp(0.0, 1.0) };
        octaves(k as usize).iter().enumerate().map(|(b, l)| l * share(b)).sum()
    };
    let between = |k: u32, above: u16, h: u16| upto(k, h) - if above > 0 { upto(k, above) } else { 0.0 };
    let done = settle(open, yields, bowls, &passes, Vec::new(), (0..count).map(|k| octaves(k).iter().sum()).collect(), &between);
    let (merged, over) = (done.merged, done.over);
    for v in edge.iter_mut().flatten() { v.1 = merged.name[v.1 as usize] }
    for d in &mut doors { d.1 = merged.name[d.1 as usize] }
    let losses = if lost.is_empty() { Losses::default() } else {
        Losses::gathered(&merged.name, done.yields.len(), |k, out| for (b, &l) in octaves(k).iter().enumerate() {
            let h = base[k].saturating_add(if b == 0 { 0 } else { 3 << (b - 1) >> 1 });
            if l > 0.0 && h > over[k] { out(h, l) }
        })
    };
    let part = Part { x: x0, y: y0, side: side as i32, yields: done.yields, bowls: done.bowls, losses, passes: done.passes, doors, edge };
    Leaf { part, merged, basin }
}

/// Four squares, some of which may be open sea, as one.
struct Node { part: Part, merged: Merged, base: [u32; 4] }
fn join(x: i32, y: i32, half: i32, four: [Option<&Part>; 4]) -> Option<Node> {
    if four.iter().all(|p| p.is_none()) { return None }
    let (mut base, mut yields, mut bowls) = ([0u32; 4], vec![0u64], vec![SEA_BOWL]);
    let mut losses = Losses { begin: vec![0, 0], all: Vec::new() };
    for (b, p) in base.iter_mut().zip(four) { if let Some(p) = p {
        *b = yields.len() as u32 - 1;
        yields[0] = plus(yields[0], p.yields[0]);
        yields.extend(&p.yields[1..]);
        bowls.extend(&p.bowls[1..]);
        let from = losses.all.len() as u32;
        losses.all.extend(&p.losses.all);
        losses.begin.extend((2..=p.yields.len()).map(|k| from + p.losses.begin.get(k).copied().unwrap_or(0)));
    } }
    let of = |q: usize, l: u32| if l == OCEAN { OCEAN } else { base[q] + l };
    let whole = Part { x, y, side: 2 * half, ..Default::default() };
    let look = |s: (i32, i32)| {
        let q = (s.0 >= x + half) as usize | ((s.1 >= y + half) as usize) << 1;
        four[q].map_or((0, OCEAN), |p| { let (z, l) = p.at(s); (z, of(q, l)) })
    };
    let (mut links, mut doors, mut passes) = (Vec::new(), Vec::new(), Vec::new());
    for (q, p) in four.iter().enumerate() { if let Some(p) = p {
        passes.extend(p.passes.iter().map(|e| Pass { key: e.key, a: of(q, e.a), b: of(q, e.b) }));
        for &(d, k) in &p.doors { if whole.holds(d.to()) { links.push((of(q, k), look(d.to()).1, d)) } else { doors.push((d, of(q, k))) } }
    } }
    let within = passes.len();
    // The passes across the two seams.
    let mut across = |a: (i32, i32), b: (i32, i32)| {
        if !whole.holds(b) { return }
        let (p, q) = (look(a), look(b));
        if p.1 == q.1 { return }
        let way = |a: (i32, i32), b: (i32, i32)| NEAR.iter().position(|&n| n == (b.0 - a.0, b.1 - a.1)).unwrap();
        let (up, down) = (order(p.0, a.0, a.1, way(a, b)), order(q.0, b.0, b.1, way(b, a)));
        passes.push(if up > down { Pass { key: up, a: p.1, b: q.1 } } else { Pass { key: down, a: q.1, b: p.1 } });
    };
    for k in 0..2 * half { for d in -1..=1 {
        across((x + half - 1, y + k), (x + half, y + k + d));
        // What crosses both seams at once was told with the upright one.
        if (k < half) == (k + d < half) { across((x + k, y + half - 1), (x + k + d, y + half)) }
    } }
    passes[within..].sort_unstable_by_key(|p| p.key);
    passes.sort_by_key(|p| p.key);  // Runs that are in order already.
    let line = |first: (i32, i32), step: (i32, i32)| -> Vec<(u16, u32)> { (0..2 * half).map(|k| look((first.0 + k * step.0, first.1 + k * step.1))).collect() };
    let mut edge = [line((x, y), (1, 0)), line((x, y + 2 * half - 1), (1, 0)), line((x, y), (0, 1)), line((x + 2 * half - 1, y), (0, 1))];
    let mut open: Vec<bool> = bowls.iter().map(|b| b.marks & STAYS != 0).collect();
    open[0] = true;
    for v in edge.iter().flatten() { open[v.1 as usize] = true }
    let between = |k: u32, above: u16, h: u16| losses.of(k as usize).filter(|l| l.0 > above && l.0 <= h).map(|l| l.1).sum::<f32>();
    let most = (0..yields.len()).map(|k| losses.of(k).map(|l| l.1).sum()).collect();
    let done = settle(open, yields, bowls, &passes, links, most, &between);
    let (merged, over) = (done.merged, done.over);
    for v in edge.iter_mut().flatten() { v.1 = merged.name[v.1 as usize] }
    for d in &mut doors { d.1 = merged.name[d.1 as usize] }
    let losses = if losses.all.is_empty() { losses } else {
        Losses::gathered(&merged.name, done.yields.len(), |k, out| for (h, l) in losses.of(k) { if h > over[k] { out(h, l) } })
    };
    Some(Node { part: Part { yields: done.yields, bowls: done.bowls, losses, passes: done.passes, doors, edge, ..whole }, merged, base })
}

impl Node {
    /// The answers for the four, from those for the whole.
    fn told(&self, above: &Told, four: [Option<&Part>; 4]) -> [Told; 4] {
        let (x, y, half) = (self.part.x, self.part.y, self.part.side / 2);
        let which = |s: (i32, i32)| (s.0 >= x + half) as usize | ((s.1 >= y + half) as usize) << 1;
        let of = |q: usize, l: u32| if l == OCEAN { OCEAN } else { self.base[q] + l };
        // The basin from which a step leaves. Only the passes that waited may lie away from the edges.
        let waits: HashMap<Step, u32, Quickly> = self.merged.waiting.iter().flat_map(|p| [(p.step(), p.a), (p.step().back(), p.b)]).collect();
        let at = |s: Step| waits.get(&s).copied().unwrap_or_else(|| { let q = which(s.from()); of(q, four[q].unwrap().at(s.from()).1) });
        let mut water = vec![0u64; self.merged.name.len()];
        for (q, p) in four.iter().enumerate() { for (l, &w) in p.map_or(&[][..], |p| &p.yields).iter().enumerate() {
            let k = of(q, l as u32) as usize;
            water[k] = plus(water[k], w);
        } }
        for &(s, w) in &above.gets { let k = at(s.back()) as usize; water[k] = plus(water[k], w) }
        let first = above.outs.iter().zip(&self.merged.pits).map(|(&o, &pit)| (match o { None => OCEAN, Some(STAY) => pit, Some(o) => at(o) }, o));
        let all = spread(first, &self.merged.joints, water);
        let mut out: [Told; 4] = std::array::from_fn(|q| {
            let count = four[q].map_or(0, |p| p.yields.len() as u32);
            Told { outs: (0..count).map(|l| all.outs[of(q, l) as usize]).collect(), gets: Vec::new() }
        });
        for &(s, w) in above.gets.iter().chain(&all.gets) { let q = which(s.to()); if four[q].is_some() { out[q].gets.push((s, w)) } }
        out
    }
}

// Blocks: squares whose sums are kept from one bake to the next.

/// A number to so many bits, told by a small one that grows with it; and back.
fn coarse(v: u64, bits: u32) -> u32 {
    let e = (64 - bits as i32 - v.leading_zeros() as i32).max(0) as u32;
    (e << (bits - 1)) + (v + (1 << e >> 1) >> e) as u32
}
fn fine(c: u32, bits: u32) -> u64 { let e = (c >> (bits - 1)).max(1) - 1; ((c - (e << (bits - 1))) as u64) << e }
/// Bits that are kept of water, and of heights over the first of a basin's losses.
const EXACT: u32 = 8;
const ROUGH: u32 = 4;

impl Node {
    /// Numbers the basins in the order in which they come along the edges, and then as they were.
    fn ordered(&mut self) {
        let p = &mut self.part;
        let (mut new, mut old) = (vec![NONE; p.yields.len()], vec![OCEAN]);
        new[0] = OCEAN;
        for k in p.edge.iter().flatten().map(|e| e.1).chain(0..p.yields.len() as u32) {
            if new[k as usize] == NONE { new[k as usize] = old.len() as u32; old.push(k) }
        }
        fn taken<T: Copy>(a: &mut Vec<T>, old: &[u32]) { *a = old.iter().map(|&k| a[k as usize]).collect() }
        taken(&mut p.yields, &old);
        taken(&mut p.bowls, &old);
        taken(&mut self.merged.pits, &old);
        if !p.losses.all.is_empty() {
            let mut own = Losses { begin: vec![0], all: Vec::with_capacity(p.losses.all.len()) };
            for k in old.iter().map(|&k| k as usize) {
                own.all.extend(&p.losses.all[p.losses.begin[k] as usize..p.losses.begin[k + 1] as usize]);
                own.begin.push(own.all.len() as u32);
            }
            p.losses = own;
        }
        for k in p.edge.iter_mut().flatten().map(|e| &mut e.1).chain(p.doors.iter_mut().map(|d| &mut d.1)).chain(&mut self.merged.name) { *k = new[*k as usize] }
        for e in &mut p.passes { (e.a, e.b) = (new[e.a as usize], new[e.b as usize]) }
    }
}
impl Part {
    /// The step out of a sample of an edge by the first, second or third of its ways.
    fn out(&self, q: usize, k: usize, way: i32) -> Step {
        let (k, far, way) = (k as i32, self.side - 1, way - 1);
        let (x, y, d) = [(k, 0, (way, -1)), (k, far, (way, 1)), (0, k, (-1, way)), (far, k, (1, way))][q];
        Step { x: self.x + x, y: self.y + y, d: NEAR.iter().position(|&n| n == d).unwrap() as u8 }
    }
    /// Where each basin first comes to an edge, and how high.
    fn firsts(&self) -> Vec<Option<[i32; 3]>> {
        let mut out = vec![None; self.yields.len()];
        for (q, line) in self.edge.iter().enumerate() { for (k, &(z, b)) in line.iter().enumerate() {
            if out[b as usize].is_none() { let s = self.out(q, k, 1); out[b as usize] = Some([s.x, s.y, z as i32]) }
        } }
        out
    }
    /// The record of a block whose basins are `ordered`. It keeps as much of the water and of what lakes lose as counts for others.
    fn packed(&self) -> Vec<u8> {
        let (mut c, side) = (Columns::default(), self.side as usize);
        // Along the edges: what is sea, the heights of the rest, their ways out, and of which basin they are: that of the sample before, a new one, the ocean, or
        // one that came earlier.
        let mut ways = vec![0u32; 4 * side];
        for (s, _) in &self.doors {
            let (x, y, d) = (s.x - self.x, s.y - self.y, NEAR[s.d as usize]);
            let (q, k, way) = if y == 0 && d.1 < 0 { (0, x, d.0) } else if y == self.side - 1 && d.1 > 0 { (1, x, d.0) } else { (2 + (d.0 > 0) as usize, y, d.1) };
            ways[q * side + k as usize] = (way + 2) as u32;
        }
        let (mut high, mut way, mut own, mut last, mut next) = (Vec::new(), Vec::new(), [Vec::new(), Vec::new()], ZERO as i32, 1);
        for (line, ways) in self.edge.iter().zip(ways.chunks(side)) {
            let mut before = NONE;
            for (&(z, b), &w) in line.iter().zip(ways) {
                if z > 0 {
                    high.push(zigzag(z as i32 - last));
                    way.push(w);
                    own[(w > 0) as usize].push(if b == before { 0 } else if b == next { next += 1; 1 } else if b == OCEAN { 2 } else { 2 + next - b });
                    last = z as i32;
                }
                before = b;
            }
        }
        c.add([self.yields.len() as u32]);
        c.add(self.edge.iter().flatten().map(|e| (e.0 == 0) as u32));
        for v in [high, way].into_iter().chain(own) { c.add(v) }
        // What each basin yields: its water, and its share of a source, which mostly follows from that as it did for the one before.
        let much: Vec<i64> = self.yields.iter().map(|&w| w as i64 >> BITS).collect();
        c.add(much.iter().map(|&v| (v < 0) as u32));
        c.add(much.iter().map(|&v| coarse(v.unsigned_abs(), EXACT)));
        let mut ratio = 1.0;
        c.add(self.yields.iter().zip(&much).map(|(&w, v)| {
            let (share, v) = (w & FULL, fine(coarse(v.unsigned_abs(), EXACT), EXACT) as f64);
            if share == FULL { 0 } else if share == 0 { 1 } else {
                let (own, like) = (coarse(share, EXACT), coarse((v * ratio) as u64 & u32::MAX as u64, EXACT));
                if v > 0.0 { ratio = fine(own, EXACT) as f64 / v }
                2 + zigzag(own as i32 - like as i32)
            }
        }).collect::<Vec<_>>());
        // Its bowl and its losses, by the height of its first sample at an edge, or by the bowl of the one before.
        let (firsts, mut like) = (self.firsts(), ZERO as i32);
        let by: Vec<i32> = firsts.iter().zip(&self.bowls).map(|(f, b)| { let own = f.map_or(like, |f| f[2]); if f.is_none() { like = b.low as i32 } own }).collect();
        c.add(self.bowls.iter().zip(&by).map(|(b, by)| if b.low == u16::MAX { 0 } else { 1 + zigzag(b.low as i32 - by) }));
        c.add(self.bowls.iter().map(|b| b.marks as u32 | (b.spent != 0.0) as u32 * 8));
        c.add(self.bowls.iter().filter(|b| b.spent != 0.0).map(|b| b.spent.to_bits() + (1 << 11) >> 12));
        let count = |k: usize| if self.losses.all.is_empty() { 0 } else { self.losses.begin[k + 1] - self.losses.begin[k] };
        c.add((0..self.yields.len()).map(count));
        let (mut high, mut much, mut at) = (Vec::new(), Vec::new(), 0);
        for k in 0..self.yields.len() {
            let own = &self.losses.all[at..at + count(k) as usize];
            at += own.len();
            let (mut far, mut last) = (0, 0);
            for (n, &(h, l)) in own.iter().enumerate() {
                if n == 0 { high.push(zigzag(h as i32 - by[k])) } else { let f = coarse((h - own[0].0) as u64, ROUGH); high.push(f - far); far = f }
                let l = l as i32 + 8 >> 4;
                much.push(zigzag(l - last));
                last = l;
            }
        }
        c.add(high);
        c.add(much);
        // The passes by their basins, each by where the later one of these first comes to an edge.
        let mut passes: Vec<(u32, u32, u64, bool)> = self.passes.iter().map(|p| (p.a.max(p.b), p.a.min(p.b), p.key, p.a > p.b)).collect();
        passes.sort_unstable();
        let mut out: [Vec<u32>; 7] = Default::default();
        let (mut last, mut before) = (0, [self.x, self.y, ZERO as i32]);
        for (a, b, key, higher) in passes {
            let (s, z) = (Pass { key, a, b }.step(), (key >> 43) as i32);
            let by = firsts[a as usize].unwrap_or(before);
            let like = if self.edging(s.from()) { self.at(s.from()).0 as i32 } else { by[2] };
            let far = [s.x - by[0], s.y - by[1], z - like].map(zigzag);
            for (o, v) in out.iter_mut().zip([a - last, if b == OCEAN { 0 } else { a - b }, higher as u32, s.d as u32].into_iter().chain(far)) { o.push(v) }
            (last, before) = (a, [s.x, s.y, z]);
        }
        for v in out { c.add(v) }
        c.packed()
    }
    fn edging(&self, (x, y): (i32, i32)) -> bool { x == self.x || y == self.y || x == self.x + self.side - 1 || y == self.y + self.side - 1 }
    fn unpacked(x: i32, y: i32, side: i32, record: &[u8]) -> Part {
        let mut c = Read::new(record);
        let count = c.next()[0] as usize;
        let mut out = Part { x, y, side, ..Default::default() };
        let (sea, high, way) = (c.next(), c.next(), c.next());
        let own = [c.next(), c.next()];
        let (mut n, mut at, mut last, mut next) = (0, [0; 2], ZERO as i32, 1);
        for q in 0..4 {
            let (mut line, mut before) = (Vec::with_capacity(side as usize), OCEAN);
            for (k, &sea) in sea[q * side as usize..][..side as usize].iter().enumerate() {
                if sea == 1 { before = OCEAN; line.push((0, OCEAN)); continue }
                let door = (way[n] > 0) as usize;
                before = match own[door][at[door]] { 0 => before, 1 => { next += 1; next - 1 } 2 => OCEAN, far => 2 + next - far };
                last += signed(high[n]);
                line.push((last as u16, before));
                if door == 1 { let s = out.out(q, k, way[n] as i32 - 1); out.doors.push((s, before)) }
                at[door] += 1;
                n += 1;
            }
            out.edge[q] = line;
        }
        let (less, much, share, mut ratio) = (c.next(), c.next(), c.next(), 1.0);
        out.yields = (0..count).map(|k| {
            let v = fine(much[k], EXACT);
            let share = match share[k] { 0 => FULL, 1 => 0, d => {
                let own = fine((coarse((v as f64 * ratio) as u64 & u32::MAX as u64, EXACT) as i32 + signed(d - 2)) as u32, EXACT);
                if v > 0 { ratio = own as f64 / v as f64 }
                own.min(FULL - 1)
            } };
            ((if less[k] == 1 { -(v as i64) } else { v as i64 }) << BITS) as u64 | share
        }).collect();
        let (firsts, mut like) = (out.firsts(), ZERO as i32);
        let (low, marks) = (c.next(), c.next());
        let mut spent = c.next().into_iter();
        let mut by = Vec::with_capacity(count);
        for k in 0..count {
            let own = firsts[k].map_or(like, |f| f[2]);
            let low = if low[k] == 0 { u16::MAX } else { (own + signed(low[k] - 1)) as u16 };
            if firsts[k].is_none() { like = low as i32 }
            out.bowls.push(Bowl { low, marks: marks[k] as u8 & 7, spent: if marks[k] & 8 > 0 { f32::from_bits(spent.next().unwrap() << 12) } else { 0.0 } });
            by.push(own);
        }
        let (counts, mut high, mut much) = (c.next(), c.next().into_iter(), c.next().into_iter());
        out.losses.begin.push(0);
        for k in 0..count {
            let (mut first, mut far, mut last) = (0, 0, 0);
            for n in 0..counts[k] {
                let (h, l) = (high.next().unwrap(), signed(much.next().unwrap()));
                let h = if n == 0 { first = by[k] + signed(h); first } else { far += h; (first + fine(far, ROUGH) as i32).min(u16::MAX as i32) };
                last += l;
                out.losses.all.push((h as u16, (last << 4) as u16));
            }
            out.losses.begin.push(out.losses.all.len() as u32);
        }
        let v: [Vec<u32>; 7] = std::array::from_fn(|_| c.next());
        let (mut a, mut before) = (0, [x, y, ZERO as i32]);
        for k in 0..v[0].len() {
            a += v[0][k];
            let (b, by) = (if v[1][k] == 0 { OCEAN } else { a - v[1][k] }, firsts[a as usize].unwrap_or(before));
            let (x, y) = (by[0] + signed(v[4][k]), by[1] + signed(v[5][k]));
            let z = signed(v[6][k]) + if out.edging((x, y)) { out.at((x, y)).0 as i32 } else { by[2] };
            let key = order(z as u16, x, y, v[3][k] as usize);
            out.passes.push(if v[2][k] == 1 { Pass { key, a, b } } else { Pass { key, a: b, b: a } });
            before = [x, y, z];
        }
        out.passes.sort_unstable_by_key(|p| p.key);
        out
    }
}

/// The samples along the edges of a patch, south, north, west and east: heights that water runs over, and whether ice lies on them.
type Rim = [Vec<(u16, bool)>; 4];
type Rims = HashMap<(i32, i32), OnceLock<Rim>>;
fn rim(z: &[u16], kind: &[u8]) -> Rim {
    let line = |first: usize, step: usize| (0..N).map(|k| (z[first + k * step], kind[first + k * step] == ICE)).collect();
    [line(0, 1), line((N - 1) * N, 1), line(0, N), line(N - 1, N)]
}
/// What lies at a sample beyond the edge of a patch, by its column and row there: the sea where there is no patch.
fn beyond(rims: &Rims, x: i32, y: i32, i: i32, j: i32) -> (u16, bool) {
    let n = N as i32;
    let (a, b) = (i.div_euclid(n), j.div_euclid(n));
    let (i, j) = ((i - a * n) as usize, (j - b * n) as usize);
    let Some(r) = rims.get(&(x + a, y + b)).and_then(|r| r.get()) else { return (0, false) };
    if b == -1 { r[1][i] } else if b == 1 { r[0][i] } else if a == -1 { r[3][j] } else { r[2][j] }
}

/// Leaves to a side of a patch.
const SIDE: usize = N / LEAF;
/// Samples to a row of a raster with one more about a patch: some to spare, or rows would share their place in the cache.
const W: usize = N + 32;
#[inline(always)] fn at(a: usize) -> usize { (a / N + 1) * W + a % N + 1 }

/// The steps by which water leaves the basins inside a patch, in the order of the samples: how many of these from one to the next, times 8, and the way.
type Turns = Vec<u16>;

/// Sums up a patch, by the ground that its water runs over.
fn square(land: &Land, ground: &Ground, rims: &Rims, x: i32, y: i32) -> (Part, Turns) {
    let z = &ground.z;
    let (x0, y0, s) = (x * N as i32, y * N as i32, LEAF + 2);
    let marks = land.marked(x, y, z);
    let leaves: Vec<Leaf> = par::map(SIDE * SIDE, |k| {
        let (i, j) = (k % SIDE * LEAF, k / SIDE * LEAF);
        let mut cut = vec![0u16; s * s];
        for r in 0..LEAF { cut[(r + 1) * s + 1..][..LEAF].copy_from_slice(&z[(j + r) * N + i..][..LEAF]) }
        for q in 0..s { for a in [q, (s - 1) * s + q, q * s, q * s + s - 1] {
            let (c, r) = ((i + a % s) as i32 - 1, (j + a / s) as i32 - 1);
            cut[a] = if c >= 0 && r >= 0 && c < N as i32 && r < N as i32 { z[r as usize * N + c as usize] } else { beyond(rims, x, y, c, r).0 };
        } }
        let loss = (0..(LEAF / 8).pow(2)).map(|c| {
            let c = (j / 8 + c / (LEAF / 8)) * CELLS + i / 8 + c % (LEAF / 8);
            if ground.lake[c] < 0.0 { (ground.land[c] - ground.lake[c]).max(0.0) } else { 0.0 }
        }).collect();
        let marks = marks.iter().filter_map(|&(a, m)| {
            let (c, r) = ((a as usize % N).wrapping_sub(i), (a as usize / N).wrapping_sub(j));
            (c < LEAF && r < LEAF).then(|| (((r + 1) * s + c + 1) as u32, m))
        }).collect();
        let lake = |r: usize, c: usize| -> [bool; 8] { ground.kind[(j + r) * N + i + 8 * c..].first_chunk::<8>().unwrap().map(|k| k == LAKE) };
        leaf(&cut, ground, [i, j], x0 + i as i32, y0 + j as i32, LEAF, &Hollows { loss, marks, lake: &lake })
    });
    let mut up = Vec::<Vec<Node>>::new();
    let fours = |k: usize, side: usize| -> [usize; 4] { let at = k / side * 4 * side + k % side * 2; [at, at + 1, at + 2 * side, at + 2 * side + 1] };
    let (mut side, mut half) = (SIDE / 2, LEAF);
    while side > 0 {
        let nodes = (0..side * side).map(|k| {
            let four = fours(k, side).map(|q| Some(up.last().map_or_else(|| &leaves[q].part, |n| &n[q].part)));
            join(x0 + (k % side * 2 * half) as i32, y0 + (k / side * 2 * half) as i32, half as i32, four).unwrap()
        }).collect();
        up.push(nodes);
        (side, half) = (side / 2, 2 * half);
    }
    // Until the rest of the Earth has its say all water of a basin runs to its lowest sample.
    let mut told = vec![Told { outs: (0..up.last().unwrap()[0].part.yields.len()).map(|k| (k > 0).then_some(STAY)).collect(), gets: Vec::new() }];
    for (q, nodes) in up.iter().enumerate().rev() {
        let side = nodes.len().isqrt();
        let mut next: Vec<Told> = vec![Told::default(); 4 * nodes.len()];
        for (k, n) in nodes.iter().enumerate() {
            let four = fours(k, side);
            let parts = four.map(|c| Some(if q == 0 { &leaves[c].part } else { &up[q - 1][c].part }));
            for (c, t) in four.into_iter().zip(n.told(&told[k], parts)) { next[c] = t }
        }
        told = next;
    }
    let mut steps: Vec<u32> = leaves.iter().zip(&told).flat_map(|(l, told)| {
        let place = |(x, y): (i32, i32)| (y - l.part.y + 1) as usize * s + (x - l.part.x + 1) as usize;
        let from = |o: Option<Step>, pit: u32| match o { None => OCEAN, Some(STAY) => pit, Some(o) => l.basin[place(o.from())] };
        let all = spread(told.outs.iter().zip(&l.merged.pits).map(|(&o, &pit)| (from(o, pit), o)), &l.merged.joints, vec![0; l.merged.name.len()]);
        all.outs.into_iter().flatten().filter(|&o| o != STAY).map(|o| (((o.y - y0) as usize * N + (o.x - x0) as usize) << 3) as u32 | o.d as u32)
    }).collect();
    steps.sort_unstable();
    let (mut turns, mut last) = (Vec::with_capacity(steps.len() + 16), 0);
    for t in steps {
        let mut far = (t >> 3) - last;
        last = t >> 3;
        while far >= 8191 { turns.push(!7); far -= 8191 }
        turns.push((far << 3) as u16 | t as u16 & 7);
    }
    (up.pop().unwrap().pop().unwrap().part, turns)
}

/// The way and the water of every sample of a patch, whose numbers `at` tells, and those of the samples with a stream.
struct Drained<'a> { way: &'a mut [u8], water: &'a [u64], some: &'a [u32] }
/// What `drained` works in, to be handed on, for to clear so much memory takes the system as long as the work itself.
type Room = (Vec<u8>, Vec<u64>, [Vec<u32>; 2]);

/// Turns the steepest ways so that all water comes out, and carries it down them. What gathers in a pit runs back up the way that led down from the sample by
/// which it leaves.
fn drained<'a>(ground: &Ground, rims: &Rims, x: i32, y: i32, turns: &Turns, told: &Told, room: &'a mut Room) -> Drained<'a> {
    let (x0, y0, n) = (x * N as i32, y * N as i32, N as i32);
    let (way, water, [list, some]) = room;
    way.resize(W * (N + 2), 0);
    steepest(way, W, N, |j, row| {
        let own = |i: i32| beyond(rims, x, y, i, j as i32 - 1).0;
        if j == 0 || j == N + 1 { for (i, z) in (-1..).zip(row) { *z = own(i) } return }
        (row[0], row[N + 1]) = (own(-1), own(n));
        row[1..=N].copy_from_slice(&ground.z[(j - 1) * N..][..N]);
    });
    // From a sample by which water leaves back along the way that led down from there, as far as its square of so many samples goes.
    let turn = |way: &mut [u8], (mut i, mut j): (i32, i32), mut d: u8, square: i32| {
        let (a, b) = (i, j);
        loop {
            let old = std::mem::replace(&mut way[(j + 1) as usize * W + (i + 1) as usize], d);
            if old == PIT || old == d { return }
            (i, j, d) = (i + NEAR[old as usize].0, j + NEAR[old as usize].1, 7 - old);
            if ((i ^ a | j ^ b) as u32) >= square as u32 { return }
        }
    };
    let mut a = 0;
    for &t in turns { a += t as i32 >> 3; if t != !7 { turn(way, (a % n, a / n), t as u8 & 7, LEAF as i32) } }
    for o in told.outs.iter().flatten() { if *o != STAY { turn(way, (o.x - x0, o.y - y0), o.d, n) } }
    water.resize(W * (N + 2), 0);
    some.resize(N * N, 0);
    // What comes in, from the first row to the last.
    let outside = |(i, j): (i32, i32)| ((i - x0) as u32).max((j - y0) as u32) >= N as u32;
    let mut gets: Vec<(usize, u64)> = told.gets.iter().filter(|g| outside(g.0.from())).map(|g| { let (i, j) = g.0.to(); ((j - y0 + 1) as usize * W + (i - x0 + 1) as usize, g.1) }).collect();
    gets.sort_unstable();
    let (mut gets, mut len) = (gets.into_iter().peekable(), 0);
    descended(way, W, N, list, &mut (&mut *water, &mut *some), |(water, _), rows| {
        for r in rows.clone().step_by(8) {
            for (c, cell) in (0..N).step_by(8).zip(ground.yields(0, r)) {
                for j in 0..8 { *water[(r + j + 1) * W + c + 1..].first_chunk_mut().unwrap() = cell.eight(j, ground.eight(c, r + j)) }
            }
        }
        while let Some((k, w)) = gets.next_if(|g| g.0 < (rows.end + 1) * W) { water[k] = plus(water[k], w) }
    }, |(water, some), k, n| unsafe {
        let own = *water.get_unchecked(k);
        *some.get_unchecked_mut(len) = k as u32;
        len += runs(own) as usize;
        let to = water.get_unchecked_mut(n);
        *to = plus(*to, if n == k { 0 } else { own });
    });
    Drained { way, water, some: &some[..len] }
}

// Streams.

/// The reaches of a patch; for each its flows before any losses, while `traced` has those after them once the water has run, and by how much the root of its flow
/// falls from one sample to the next; those that leave the patch and the steps by which they do; and the streams that come in, with the water of each.
struct Reaches { key: usize, traced: Traced, raw: Vec<[f32; 2]>, thirst: Vec<f32>, outs: Vec<(u32, Step)>, comes: Vec<(Step, u64)> }

/// The sample of its patch at which a place lies.
fn sample((x, y): (i32, i32)) -> usize { (y as usize % N) * N + x as usize % N }

fn traced(key: usize, g: &Ground, own: Drained, comes: Vec<(Step, u64)>, beyond: impl Fn(i32, i32) -> (u16, bool)) -> Reaches {
    let ((x, y), n) = (place(key), N as i32);
    // The sample that comes next, or how the stream ends.
    let after = |a: usize, way: u8| -> Result<usize, i32> {
        if way == PIT { return Err(streams::ENDS) }
        let d = NEAR[way as usize];
        let (i, j) = ((a % N) as i32 + d.0, (a / N) as i32 + d.1);
        let inside = i >= 0 && j >= 0 && i < n && j < n;
        let (z, ice) = if inside { let b = (j * n + i) as usize; (g.z[b], g.kind[b] == ICE) } else { beyond(i, j) };
        if z == 0 { return Err(streams::SEA) }
        if ice { return Err(streams::ICE) }
        if inside { Ok((j * n + i) as usize) } else { Err(OUT - AS[way as usize] as i32) }
    };
    // Beside the way of a sample of a stream stands how many run into it, up to two, and `ENTERS` where one comes into the patch. `SHUT` stands beside all others.
    const ENTERS: u8 = 4 << 4;
    let (way, mut some) = (own.way, Vec::new());
    for &k in own.some {
        let mut a = (k as usize / W - 1) * N + k as usize % W - 1;
        if way[at(a)] < 128 || g.kind[a] == ICE { continue }
        loop {
            way[at(a)] &= if way[at(a)] < 128 { !0 } else { 15 };
            some.push(a as u32);
            let Ok(b) = after(a, way[at(a)] & 15) else { break };
            let next = &mut way[at(b)];
            if *next < 128 { if *next >> 4 & 3 < 2 { *next += 16 } break }
            *next = *next & 15 | 16;
            a = b;
        }
    }
    for (s, _) in &comes { let way = &mut way[at(sample(s.to()))]; if *way < 128 { *way |= ENTERS } }
    let begins = |a: usize| way[at(a)] >> 4 != 1;
    let mut out = Traced { first: some.iter().copied().filter(|&a| begins(a as usize)).collect(), ..Default::default() };
    out.first.sort_unstable();
    for v in [&mut out.steps, &mut out.room] { v.reserve_exact(some.len()) }
    out.aside.reserve_exact(some.len());
    out.heights.reserve_exact(some.len());
    let (mut thirst, mut outs) = (Vec::with_capacity(out.first.len()), Vec::new());
    for (r, &f) in out.first.iter().enumerate() {
        let mut c = f as usize;
        out.start.push(out.steps.len() as u32);
        thirst.push(g.sink[c / N / 8 * CELLS + c % N / 8] * 3.6 * g.metres);
        let begin = flow(own.water[at(c)]);
        loop {
            let (k, z, way, much) = (g.kind[c], g.z[c] as i32, way[at(c)] & 15, flow(own.water[at(c)]));
            let d = if way == PIT { 0 } else { AS[way as usize] };
            out.steps.push(d | match k { LAKE => WATER | FLAT, RIVER => WATER, _ => 0 });
            // The ground so many samples to the left of the way, or 0 beyond the patch.
            let ((u, v), i, j) = (STEPS[d as usize], (c % N) as i32, (c / N) as i32);
            let free = i >= ROOM && j >= ROOM && i + ROOM < n && j + ROOM < n;
            let side = |k: i32| -> i32 {
                let (i, j) = (i - k * v, j + k * u);
                if free || i >= 0 && j >= 0 && i < n && j < n { g.z[(j * n + i) as usize] as i32 } else { 0 }
            };
            // A parabola through the ground on either side tells where between the samples the valley is deepest, but a floor beside a wall is flat.
            let (left, right) = (side(1), side(-1));
            let bend = (left + right - 2 * z) as f32;
            let off = if k == LAND && bend > 0.0 && left.min(right) > 0 { ((right - left) as f32 / (2.0 * bend)).clamp(-0.5, 0.5) } else { 0.0 };
            let under = (-off * ((left - right) as f32 + off * bend) / 2.0).max(0.0).min((left.min(right) - z).max(0) as f32 / 2.0);
            out.aside.push((100.0 * off) as i8);
            out.heights.push((z as f32 - under + 0.5) as u16);
            // Twice as high as the river is deep, and more.
            let root = much.max(0.0).sqrt().sqrt();
            let banks = z + (UNIT as f32 * (2.5 + 0.8 * root * root.sqrt()).min(6.0)) as i32;
            let mut room = ROOM;
            for across in [1, -1] {
                let mut high = 0;  // Levees and the dikes of people do not hold it.
                for q in 1..=room { high += (side(q * across) > banks) as i32; if 3 * high > q + 2 { room = q - 1; break } }
            }
            out.room.push(room as u8);
            match after(c, way) {
                Ok(b) if !begins(b) => c = b,
                Ok(b) => { out.link.push(out.first.binary_search(&(b as u32)).unwrap() as i32); break }
                Err(end) => {
                    if end <= OUT { outs.push((r as u32, Step { x: x * n + (c % N) as i32, y: y * n + (c / N) as i32, d: way })) }
                    out.link.push(end);
                    break
                }
            }
        }
        out.flow.push([begin, flow(own.water[at(c)])]);
    }
    out.start.push(out.steps.len() as u32);
    Reaches { key, raw: out.flow.clone(), traced: out, thirst, outs, comes }
}

// Rivers.

/// Where a stream crosses the edge of a patch: the water that the tree sends there, its flow after losses, and its level. Without a level nothing is drawn that leads there.
#[derive(Clone, Copy)] struct Gate { raw: u64, flow: f32, level: f32 }
/// Flows that differ by less than a percent count as the same, and levels that differ by less than a line tells.
fn alike(a: f32, b: f32) -> bool { (a - b).abs() <= 0.01 * b.abs() + 1e-3 }
/// A flow as lines are drawn by it, in steps of about a percent, for a hair more water would have them look for another bed.
fn about(flow: f32) -> f32 { f32::from_bits(flow.to_bits() + (1 << 16) >> 17 << 17) }
const STEADY: f32 = 0.05;

/// A crossing: its step; the patch and the reach from which it comes and those into which it leads, as far as they are at hand; and what it was, if it was there
/// before, and is.
struct Cross { step: Step, from: Option<(usize, usize)>, into: Option<(usize, usize)>, old: Option<Gate>, now: Gate }
impl Cross {
    /// What is given of it where nothing lies at hand to one side.
    fn given(&self) -> Option<Gate> { self.old.filter(|g| (self.from.is_none() || self.into.is_none()) && !g.level.is_nan()) }
}

/// All crossings from and into some patches.
fn crossed(all: &[Reaches], old: impl Fn(Step) -> Option<Gate> + Sync) -> Vec<Cross> {
    let new = |step, from, raw| {
        let old = old(step);
        Cross { step, from, into: None, old, now: old.unwrap_or(Gate { raw, flow: flow(raw), level: f32::NAN }) }
    };
    let mut out: Vec<Cross> = par::map(all.len(), |k| {
        let own = &all[k];
        let raw = |r: u32| ((own.raw[r as usize][1] * (1 << BITS) as f32) as i64 as u64) << BITS | FULL;
        own.outs.iter().map(|&(r, s)| new(s, Some((k, r as usize)), raw(r))).collect::<Vec<_>>()
    }).into_iter().flatten().collect();
    let at: HashMap<Step, usize, Quickly> = out.iter().enumerate().map(|(k, c)| (c.step, k)).collect();
    for (m, own) in all.iter().enumerate() { for &(s, raw) in &own.comes {
        let k = at.get(&s).copied().unwrap_or_else(|| { out.push(new(s, None, raw)); out.len() - 1 });
        let c = &mut out[k];
        (c.into, c.now.raw) = (own.traced.first.binary_search(&(sample(s.to()) as u32)).ok().map(|r| (m, r)), raw);
        // Under ice nothing is drawn, but what runs there counts below it.
        if c.from.is_none() && c.into.is_none() { c.now.flow = flow(raw) }
    } }
    out
}

/// Finds the flows of all reaches at both ends after what the ground and the air drink on the way.
fn run(all: &mut [Reaches], cross: &mut [Cross]) {
    // How many a reach still waits for, and what has come to it after losses and before.
    let mut state: Vec<(Vec<u8>, Vec<[f32; 2]>)> = par::map(all.len(), |k| {
        let t = &all[k].traced;
        let mut waits = vec![0u8; t.first.len()];
        for &l in &t.link { if l >= 0 { waits[l as usize] += 1 } }
        (waits, vec![[0.0; 2]; t.first.len()])
    });
    let come = |s: &mut (Vec<u8>, Vec<[f32; 2]>), r: usize, g: &Gate| { let much = &mut s.1[r]; *much = [much[0] + g.flow, much[1] + flow(g.raw)] };
    for c in cross.iter() { if let Some((m, r)) = c.into { if c.from.is_some() { state[m].0[r] += 1 } else { come(&mut state[m], r, &c.now) } } }
    // A reach runs, and with it all that waited for it alone.
    let go = |own: &mut Reaches, state: &mut (Vec<u8>, Vec<[f32; 2]>), mut r: usize, out: &mut dyn FnMut(usize, f32)| loop {
        let (t, [come, told], [begin, end]) = (&mut own.traced, state.1[r], own.raw[r]);
        let first = (come + begin - told).max(0.0);
        let last = ((first + end - begin).max(0.0).sqrt() - own.thirst[r] * (t.start[r + 1] - t.start[r]) as f32).max(0.0).powi(2);
        t.flow[r] = [first, last].map(about);
        state.0[r] = 255;
        if t.link[r] < 0 { if t.link[r] <= OUT { out(r, last) } return }
        r = t.link[r] as usize;
        state.1[r][0] += last;
        state.1[r][1] += end;
        state.0[r] -= 1;
        if state.0[r] != 0 { return }
    };
    // First what waits for nothing from other patches, then the rest from patch to patch.
    let cells: Vec<_> = all.iter_mut().zip(&mut state).map(Mutex::new).collect();
    let mut done: Vec<(usize, usize, f32)> = par::map(cells.len(), |k| {
        let (own, state) = &mut *cells[k].lock().unwrap();
        let mut left = Vec::new();
        for r in 0..own.traced.first.len() { if state.0[r] == 0 { go(own, state, r, &mut |r, much| left.push((k, r, much))) } }
        left
    }).into_iter().flatten().collect();
    drop(cells);
    let place: HashMap<(usize, usize), usize, Quickly> = cross.iter().enumerate().filter_map(|(k, c)| Some((c.from?, k))).collect();
    while let Some((k, r, much)) = done.pop() {
        let c = &mut cross[place[&(k, r)]];
        c.now.flow = c.old.map(|o| o.flow).filter(|&o| alike(much, o)).unwrap_or(much);
        let Some((m, r)) = c.into else { continue };
        let s = &mut state[m];
        come(s, r, &c.now);
        s.0[r] -= 1;
        if s.0[r] == 0 { go(&mut all[m], s, r, &mut |r, much| done.push((m, r, much))) }
    }
}

/// Levels, their weights and how many samples stand at each, from the source down: what is left of a line of heights once none lies over the one before.
type Pools = Vec<(f32, f32, u32)>;
fn pooled(all: impl Iterator<Item = (f32, f32, u32)>) -> Pools {
    let mut out: Vec<(f64, f64, u32)> = Vec::new();
    for (g, w, n) in all {
        let (g, w) = (g as f64, w as f64);
        let mut own = (g * w, w, n);
        while let Some(&up) = out.last() { if up.0 * own.1 >= own.0 * up.1 { break } own = (up.0 + own.0, up.1 + own.1, up.2 + own.2); out.pop(); }
        out.push(own);
    }
    out.into_iter().map(|(g, w, n)| ((g / w) as f32, w as f32, n)).collect()
}

/// How a stretch of a river ends: over the edge of the patch in one that carries it on, in another that by itself stands at some level there, or for good.
#[derive(Clone, Copy)] enum End { On(usize), In(usize, f32), At(f32) }
/// The part of a river in one patch: its pools, the crossing by which it came, and its end with the crossing by which it leaves; and how
/// long its last step is, in samples, and at what level it is there by itself.
struct Stretch { pools: Pools, came: Option<usize>, end: End, left: Option<usize>, last: (f32, f32) }

/// The greatest of the reaches that run into each: its number, or that of a crossing past `CAME`, or `NONE`.
const CAME: u32 = 1 << 31;

/// Finds the levels at which streams cross the edges of patches: a river evened out as a whole, and what runs into another no lower than that stands.
/// A part of a river between two given levels comes out as in the whole of it.
fn levels(all: &[Reaches], cross: &mut [Cross]) {
    let mut comes: Vec<Vec<u32>> = vec![Vec::new(); all.len()];
    let mut goes = comes.clone();
    for (k, c) in cross.iter().enumerate() { if let Some((m, _)) = c.from { goes[m].push(k as u32) } if let Some((m, _)) = c.into { comes[m].push(k as u32) } }
    let cross_ = &*cross;
    // In each patch the stretches that cross its edge or that such ones run into.
    let found = par::map(all.len(), |k| {
        let (own, t) = (&all[k], &all[k].traced);
        let count = t.first.len();
        let (mut main, mut best) = (vec![NONE; count], vec![[-1.0f32; 2]; count]);
        let mut meet = |r: usize, who: u32, much: [f32; 2]| if much > best[r] { (best[r], main[r]) = (much, who) };
        for r in 0..count { if t.link[r] >= 0 { meet(t.link[r] as usize, r as u32, [t.flow[r][1], own.raw[r][1]]) } }
        for &c in &comes[k] { let c_ = &cross_[c as usize]; meet(c_.into.unwrap().1, CAME | c, [c_.now.flow, flow(c_.now.raw)]) }
        // What waits for its level: from each entry on down, and what leaves.
        let mut asked = vec![false; count];
        for &c in &comes[k] {
            let mut r = cross_[c as usize].into.unwrap().1;
            while !std::mem::replace(&mut asked[r], true) && t.link[r] >= 0 { r = t.link[r] as usize }
        }
        let left: HashMap<usize, usize, Quickly> = goes[k].iter().map(|&c| (cross_[c as usize].from.unwrap().1, c as usize)).collect();
        for &r in left.keys() { asked[r] = true }
        // Of each reach its stretch and where in that it begins.
        let (mut stretches, mut of) = (Vec::new(), vec![(NONE, 0u32); count]);
        let mut chain = Vec::new();
        let mut alone: Vec<Vec<f32>> = Vec::new();
        for r in 0..count {
            // A stretch by its last reach, if any of it is asked for: then that is as well.
            if !asked[r] || t.link[r] >= 0 && main[t.link[r] as usize] == r as u32 { continue }
            chain.clear();
            let mut up = r as u32;
            while up < CAME { chain.push(up as usize); up = main[up as usize] }
            let (mut g, mut w) = (Vec::new(), Vec::new());
            for &q in chain.iter().rev() {
                of[q] = (stretches.len() as u32, g.len() as u32);
                for s in t.start[q] as usize..t.start[q + 1] as usize {
                    let m = t.steps[s];
                    g.push((t.heights[s] as i32 - ZERO as i32) as f32 / UNIT as f32 - if m & WATER == 0 { 0.3 } else { 0.0 });
                    w.push(if m & FLAT != 0 { 1000.0 } else if m & WATER != 0 { 100.0 } else { 1.0f32 });
                }
            }
            // Ground that stands over the water counts for less than ground that lies under it.
            let even = |w: &[f32]| pooled(g.iter().zip(w).map(|(&g, &w)| (g, w, 1)));
            let spread = |p: &Pools| -> Vec<f32> { p.iter().flat_map(|&(v, _, n)| std::iter::repeat_n(v, n as usize)).collect() };
            let (base, mut pools) = (w.clone(), even(&w));
            for _ in 0..3 {
                for ((w, (&b, &g)), o) in w.iter_mut().zip(base.iter().zip(&g)).zip(spread(&pools)) { *w = if b == 1.0 && g > o { 0.15 } else { b } }
                pools = even(&w);
            }
            let own = spread(&pools);
            let last = (if t.steps[t.start[r + 1] as usize - 1] & 7 < 4 { 1.0 } else { std::f32::consts::SQRT_2 }, own[own.len() - 1]);
            alone.push(own);
            let end = match t.link[r] { streams::SEA => End::At(0.0), l if l >= 0 => End::In(l as usize, 0.0), _ => End::At(f32::MIN) };
            stretches.push(Stretch { pools, came: (up != NONE).then(|| (up & !CAME) as usize), end, left: left.get(&r).copied(), last });
        }
        let level = |r: usize| (of[r].0 as usize, alone[of[r].0 as usize][of[r].1 as usize]);
        for s in &mut stretches { if let End::In(r, _) = s.end { let (q, z) = level(r); s.end = End::In(q, z) } }
        // And what the crossings into the patch find: a stretch that carries them on, or one that they end in.
        let finds: Vec<(usize, End)> = comes[k].iter().map(|&c| {
            let r = cross_[c as usize].into.unwrap().1;
            let (q, z) = level(r);
            (c as usize, if main[r] == CAME | c { End::On(q) } else { End::In(q, z) })
        }).collect();
        (stretches, finds)
    });
    let mut whole: Vec<Stretch> = Vec::new();
    let mut ends: Vec<Option<End>> = vec![None; cross.len()];
    let moved = |e: End, by: usize| match e { End::On(q) => End::On(q + by), End::In(q, z) => End::In(q + by, z), e => e };
    for (stretches, finds) in found {
        let by = whole.len();
        for (c, e) in finds { ends[c] = Some(moved(e, by)) }
        whole.extend(stretches.into_iter().map(|s| Stretch { end: moved(s.end, by), ..s }));
    }
    let mut leaves = vec![NONE; cross.len()];
    for (k, s) in whole.iter_mut().enumerate() { if let Some(c) = s.left {
        leaves[c] = k as u32;
        if let Some(e) = ends[c].or(cross[c].given().map(|g| End::At(g.level))) { s.end = e }
    } }
    // From the mouths up: a river once that which it runs into has its level.
    let mut joins: Vec<Vec<u32>> = vec![Vec::new(); whole.len()];
    let mut todo: Vec<(usize, f32)> = Vec::new();
    for (k, s) in whole.iter().enumerate() { match s.end { End::At(z) => todo.push((k, z)), End::In(q, _) => joins[q].push(k as u32), End::On(_) => {} } }
    while let Some((mouth, least)) = todo.pop() {
        let (mut line, mut came) = (vec![mouth], whole[mouth].came);
        while let Some(c) = came.filter(|&c| leaves[c] != NONE) { line.push(leaves[c] as usize); came = whole[leaves[c] as usize].came }
        line.reverse();
        // What is given of it where it comes in and where it goes out.
        let (top, foot) = (came.and_then(|c| cross[c].given()), whole[mouth].left.and_then(|c| cross[c].given()));
        let most = top.map_or(f32::MAX, |g| g.level);
        let pools = pooled(line.iter().flat_map(|&s| whole[s].pools.iter().map(|p| (p.0, p.1, 1))));
        // The first and the last level of each stretch.
        let (at, mut n): (Vec<f32>, usize) = (pools.iter().flat_map(|p| std::iter::repeat_n(p.0, p.2 as usize)).collect(), 0);
        let both: Vec<[f32; 2]> = line.iter().map(|&s| { let first = at[n]; n += whole[s].pools.len(); [first, at[n - 1]] }).collect();
        // The level at each crossing, and at that past which it runs into another at once.
        let mut edges: Vec<f32> = (1..line.len()).map(|k| (0.5 * (both[k - 1][1] + both[k][0])).min(most).max(least)).collect();
        if whole[mouth].left.is_some() && foot.is_none() {
            let (own, (step, z)) = (both[line.len() - 1][1].min(most).max(least), whole[mouth].last);
            let high = z.min(edges.last().copied().unwrap_or(most));
            edges.push(if least > f32::MIN { own.min(least + (high - least).max(0.0) / (1.0 + step)) } else { own });
        }
        for (k, &s) in line.iter().enumerate() {
            let (high, low) = (if k > 0 { edges[k - 1] } else { most }, edges.get(k).copied().unwrap_or(least));
            if let Some(c) = whole[s].left && k < edges.len() {
                let old = cross[c].old.filter(|o| (o.level - low).abs() <= STEADY);
                cross[c].now.level = old.map_or((low * 256.0).round() / 256.0, |o| o.level);
            }
            for &j in &joins[s] { let End::In(_, z) = whole[j as usize].end else { unreachable!() }; todo.push((j as usize, z.min(high).max(low))) }
        }
    }
}

/// Fills the lakes of all hollows that may keep their water with what the land yields. `whole` is the Earth: such hollows, the ocean, and the passes between
/// them. Where a known river runs through and does not end nothing is lost, and where one ends nothing leaves. Gives the way of the water of each.
fn poured(whole: &Part) -> Told {
    let (n, passes) = (whole.yields.len(), &whole.passes);
    let ends = |e: &Pass| (e.a as usize, e.b as usize, (e.key >> 43) as u16);
    // The sea runs in wherever it can.
    let (mut over, mut live) = ((0..n as u32).collect::<Vec<u32>>(), vec![false; passes.len()]);
    for (e, l) in passes.iter().zip(&mut live) {
        if ends(e).2 > ZERO { break }
        let (a, b) = (find(&mut over, e.a), find(&mut over, e.b));
        over[a.max(b) as usize] = a.min(b);
        *l = a != b;
    }
    let mut realm: Vec<u32> = (0..n as u32).map(|k| if find(&mut over, k) == 0 { 0 } else { k }).collect();
    let mut to: Vec<u32> = (0..2 * n as u32).map(|k| if (k as usize) < n { realm[k as usize] } else { k }).collect();
    for (e, l) in passes.iter().zip(&mut live) { *l &= realm[e.a as usize] == 0 }
    // What is lost once water stands at a height, from the lowest up.
    let mut at = vec![0u32; 65537];
    for k in 1..n { for (h, _) in whole.losses.of(k) { at[h as usize + 1] += 1 } }
    for h in 1..65537 { at[h] += at[h - 1] }
    let mut losses = vec![(0u16, 0u32, 0f32); at[65536] as usize];
    for k in 1..n { for (h, l) in whole.losses.of(k) { let a = &mut at[h as usize]; losses[*a as usize] = (h, k as u32, l); *a += 1 } }
    // As water rises, two lakes that meet at a pass become one. Those of single basins have the first numbers, and `lake` has that of each realm.
    #[derive(Clone, Copy, Default)]
    struct Lake { pit: u32, pass: u32, beyond: u32, mate: u32, above: u32, marks: u8, full: bool, lost: f64, spent: f64, room: f64, water: f64 }
    let gain: Vec<f64> = (0..n).map(|k| (flow(whole.yields[k]) - whole.bowls[k].spent) as f64).collect();
    let first = |k: usize| Lake { pit: k as u32, marks: whole.bowls[k].marks & (THROUGH | ENDS), lost: (-gain[k]).max(0.0), ..Default::default() };
    let mut lakes: Vec<Lake> = (0..n).map(first).collect();
    let mut lake: Vec<u32> = (0..n as u32).collect();
    let mut next = 0;
    for (e, p) in passes.iter().enumerate() {
        let (pa, pb, h) = ends(p);
        while next < losses.len() && losses[next].0 <= h {
            let (_, k, l) = losses[next];
            lakes[lake[find(&mut realm, k) as usize] as usize].lost += l as f64;
            next += 1;
        }
        let (a, b) = (find(&mut realm, pa as u32) as usize, find(&mut realm, pb as u32) as usize);
        if a == b { continue }
        let (x, y) = (lake[a], lake[b]);
        for (k, across) in [(x, pb), (y, pa)] {
            let low = whole.bowls[lakes[k as usize].pit as usize].low;
            let l = &mut lakes[k as usize];
            (l.pass, l.beyond) = (e as u32, across as u32);
            // How much more than its parts the lake can lose before it runs over.
            let most = if l.marks & ENDS == 0 { l.lost } else { f64::INFINITY };
            if l.lost >= LEAST as f64 && h as i32 - low as i32 >= DEEP && l.marks != THROUGH {
                (l.room, l.spent) = (if most == f64::INFINITY { most } else { most - l.spent }, most);
            }
        }
        if a == 0 || b == 0 { realm[a + b] = 0; continue }
        let (p, q, new) = (lakes[x as usize], lakes[y as usize], lakes.len() as u32);
        realm[b] = a as u32;
        lake[a] = new;
        (lakes[x as usize].mate, lakes[y as usize].mate, lakes[x as usize].above, lakes[y as usize].above) = (y, x, new, new);
        let pit = if whole.bowls[p.pit as usize].low <= whole.bowls[q.pit as usize].low { p.pit } else { q.pit };
        lakes.push(Lake { pit, lost: p.lost + q.lost, spent: p.spent + q.spent, marks: p.marks | q.marks, ..Default::default() });
    }
    // A full lake runs over into the one beyond its pass, and once that is full as well, both fill the one above them.
    for k in 1..n {
        let (mut x, mut more) = (find(&mut to, k as u32) as usize, gain[k].max(0.0));
        while x > 0 {
            lakes[x].water += more;
            let l = lakes[x];
            if l.water < l.room { break }
            lakes[x].full = true;
            more = l.water - l.room;
            live[l.pass as usize] = true;
            to[x] = if l.mate > 0 && lakes[l.mate as usize].full { l.above } else { l.beyond };
            x = find(&mut to, x as u32) as usize;
        }
    }
    let mut stays: Vec<u32> = (0..n as u32).map(|k| lakes[find(&mut to, k) as usize].pit).collect();
    stays.push(OCEAN);
    stays.sort_unstable();
    stays.dedup();
    let joints: Vec<Joint> = passes.iter().zip(&live).filter(|(_, l)| **l).map(|(p, _)| (p.a, p.b, p.step())).collect();
    spread(stays.into_iter().map(|k| (k, (k != OCEAN).then_some(STAY))), &joints, whole.yields.clone())
}

// All of it.

type Place = (i32, i32);
type Level = HashMap<Place, Node>;
/// The place of one of the four squares in another among those of their size, and all four.
fn kid((x, y): Place, q: usize) -> Place { (2 * x + (q as i32 & 1), 2 * y + (q as i32 >> 1)) }
fn kids<'a>(parts: &'a HashMap<Place, Part>, tree: &'a [Level], up: usize, at: Place) -> [Option<&'a Part>; 4] {
    std::array::from_fn(|q| if up == 1 { parts.get(&kid(at, q)) } else { tree[up - 2].get(&kid(at, q)).map(|n| &n.part) })
}
/// So many levels of squares over some with so many samples to a side.
fn grown(parts: &mut HashMap<Place, Part>, side: i32, levels: usize) -> Vec<Level> {
    let mut tree: Vec<Level> = Vec::new();
    for up in 1..=levels {
        let below: Vec<Place> = if up == 1 { parts.keys().copied().collect() } else { tree[up - 2].keys().copied().collect() };
        let mut cells: Vec<Place> = below.into_iter().map(|(x, y)| (x >> 1, y >> 1)).collect();
        cells.sort_unstable();
        cells.dedup();
        let half = side << (up - 1);
        let level = par::map(cells.len(), |k| {
            let (x, y) = cells[k];
            ((x, y), join(x * 2 * half, y * 2 * half, half, kids(parts, &tree, up, (x, y))).unwrap())
        });
        if up == 1 { parts.values_mut().for_each(Part::joined) } else { tree[up - 2].values_mut().for_each(|n| n.part.joined()) }
        tree.push(level.into_iter().collect());
    }
    tree
}
/// The answers for these squares, from those for the highest over them.
fn answers(parts: &HashMap<Place, Part>, tree: &[Level], mut told: HashMap<Place, Told>) -> HashMap<Place, Told> {
    for up in (1..=tree.len()).rev() {
        let cells: Vec<Place> = tree[up - 1].keys().copied().collect();
        let next = par::map(cells.len(), |k| tree[up - 1][&cells[k]].told(&told[&cells[k]], kids(parts, tree, up, cells[k])));
        let four = |(told, &cell): ([Told; 4], &Place)| told.into_iter().enumerate().map(move |(q, t)| (kid(cell, q), t));
        told = next.into_iter().zip(&cells).flat_map(four).filter(|t| !t.1.outs.is_empty()).collect();
    }
    told
}

/// Whether a square with so many samples to a side holds a place.
fn within((x, y): Place, side: i32) -> impl Fn((i32, i32)) -> bool { move |(i, j)| i.div_euclid(side) == x && j.div_euclid(side) == y }
/// A number for how water runs through a square, but for how much comes in by streams.
fn how(told: &Told, inside: impl Fn((i32, i32)) -> bool) -> u64 {
    let step = |s: Step| (s.x as u64) << 24 | (s.y as u64) << 4 | s.d as u64;
    let outs = told.outs.iter().fold(0, |h, &o| mix(h ^ o.map_or(!0, step)));
    let gets = told.gets.iter().filter(|g| !inside(g.0.from()));
    gets.fold(outs, |h, &(s, w)| h.wrapping_add(mix(step(s) ^ if runs(w) { 0 } else { mix(w) })))
}

/// What is known of the streams of a patch: how its water runs, and the crossings by which they leave it, by their samples and ways.
#[derive(Clone, Default)] struct Own { how: u64, gates: Vec<(u32, Gate)> }
/// The number of a crossing among those of its patch.
fn number(s: Step) -> u32 { (sample(s.from()) << 3) as u32 | s.d as u32 }
/// Bits of the parts in which a flow of the tree, one after losses less that before, and a level are told.
const FLOWS: [u32; 3] = [14; 3];
const LESS: [u32; 3] = [12, 12, 9];
const HEIGHTS: [u32; 2] = [12, 14];
/// The record of a block: how its water runs, and what is known of those of its patches that have ground.
fn kept(how: u64, own: &[Option<&Own>]) -> Vec<u8> {
    let (mut c, all): (Columns, Vec<&Own>) = (Columns::default(), own.iter().flatten().copied().collect());
    c.add(own.iter().map(|o| o.map_or(0, |o| 1 + o.gates.len() as u32)));
    c.long(&std::iter::once(how).chain(all.iter().map(|o| o.how)).collect::<Vec<_>>(), &[16; 4]);
    let gates: Vec<(u32, Gate)> = all.iter().flat_map(|o| &o.gates).copied().collect();
    // Row and column, for most lie on one of the first or the last.
    for shift in [14, 3] { c.add(gates.iter().map(|g| g.0 >> shift & 2047)) }
    let height = |v: f32| zigzag((v * 256.0).round() as i32) as u64;
    c.add(gates.iter().map(|(n, g)| n & 7 | (g.raw & FULL != FULL) as u32 * 8 | g.level.is_nan() as u32 * 16));
    c.long(&gates.iter().map(|g| (g.1.raw & FULL) ^ FULL).filter(|&s| s > 0).collect::<Vec<_>>(), &[11; 2]);
    c.long(&gates.iter().map(|g| g.1.raw >> BITS).collect::<Vec<_>>(), &FLOWS);
    c.long(&gates.iter().map(|g| { let d = g.1.flow.to_bits() as i64 - flow(g.1.raw).to_bits() as i64; (d << 1 ^ d >> 63) as u64 }).collect::<Vec<_>>(), &LESS);
    c.long(&gates.iter().filter(|g| !g.1.level.is_nan()).map(|g| height(g.1.level)).collect::<Vec<_>>(), &HEIGHTS);
    c.packed()
}
fn known(record: &[u8]) -> (u64, Vec<Option<Own>>) {
    let mut c = Read::new(record);
    let (counts, mut hows, rows, columns, marks) = (c.next(), c.long(&[16; 4]).into_iter(), c.next(), c.next(), c.next());
    let mut shares = c.long(&[11; 2]).into_iter();
    let (raws, less) = (c.long(&FLOWS), c.long(&LESS));
    let mut heights = c.long(&HEIGHTS).into_iter();
    let (first, mut at) = (hows.next().unwrap(), 0);
    let own = counts.iter().map(|&n| (n > 0).then(|| Own { how: hows.next().unwrap(), gates: (1..n).map(|_| {
        let (k, m) = (at, marks[at]);
        at += 1;
        let raw = raws[k] << BITS | if m & 8 > 0 { shares.next().unwrap() ^ FULL } else { FULL };
        let flow = f32::from_bits((flow(raw).to_bits() as i64 + ((less[k] >> 1) as i64 ^ -((less[k] & 1) as i64))) as u32);
        let level = if m & 16 > 0 { f32::NAN } else { signed(heights.next().unwrap() as u32) as f32 / 256.0 };
        (rows[k] << 14 | columns[k] << 3 | m & 7, Gate { raw, flow, level })
    }).collect() })).collect();
    (first, own)
}

/// Patches in blocks that are open: their sums, and the turns of their ways.
struct Opened { parts: HashMap<Place, Part>, low: Vec<Level>, turns: HashMap<Place, Turns> }

/// The streams, as far as they are at hand, and where all of them cross the edges of patches, by the patch that they leave.
pub struct Waters<'a> {
    e: &'a Earth, land: &'a Land<'a>, keys: Vec<usize>, rims: Rims,
    /// The answers for blocks, and once a block is open those for its patches, with the turns of their ways, until somebody traces them.
    closed: HashMap<Place, Told>, open: HashMap<Place, Mutex<(Turns, Told)>>,
    /// What is traced, and where each patch stands in that, if it has any ground.
    found: Vec<Reaches>, at: HashMap<usize, Option<usize>>,
    /// What is known of blocks and patches, from before or anew.
    hows: HashMap<usize, u64>, own: HashMap<usize, Own>,
    pub crossings: HashMap<usize, Vec<Crossing>>,
    /// The patches whose streams are not what they were.
    pub changed: BTreeSet<usize>,
}

/// Finds the streams where the ground of the patches that are `due` has changed since the last time, whose sums are in `sums`, or all if nothing is
/// known from then. `tell` hears what has been done.
pub fn all<'a>(e: &'a Earth, land: &'a Land<'a>, sums: &mut Sums, due: &BTreeSet<usize>, tell: impl Fn(&str)) -> Waters<'a> {
    let (keys, wide) = (e.keys(), (BLOCK * N) as i32);
    let mut w = Waters {
        e, land, keys, rims: HashMap::new(), closed: HashMap::new(), open: HashMap::new(), found: Vec::new(), at: HashMap::new(),
        hows: HashMap::new(), own: HashMap::new(), crossings: HashMap::new(), changed: due.clone(),
    };
    for (b, (how, own)) in par::map_of(&sums.blocks(Kind::Own), |&b| (b, known(sums.get(Kind::Own, b).unwrap()))) {
        w.hows.insert(b, how);
        w.own.extend(sums::patches(b).zip(own).filter_map(|(k, o)| Some((k, o?))));
    }
    // Sums of the blocks whose patches see other ground than before, in them or beside them. All others are as they were.
    let new: BTreeSet<usize> = if sums.bare() { w.keys.iter().map(|&k| block(k)).collect() } else { ring(due).into_iter().map(block).collect() };
    let mut opened = w.opened(&new);
    let unpacked = |b: usize, record: &[u8]| { let (x, y) = place(b); ((x, y), Part::unpacked(x * wide, y * wide, wide, record)) };
    let made: Vec<Mutex<(&Place, &mut Node)>> = opened.low[1].iter_mut().map(Mutex::new).collect();
    let made = par::map_of(&made, |n| {
        let mut held = n.lock().unwrap();
        let (&(x, y), n) = (held.0, &mut *held.1);
        let record = n.part.packed();
        n.part = Part { x: n.part.x, y: n.part.y, side: n.part.side, ..Default::default() };
        (key(x, y), unpacked(key(x, y), &record), record)
    });
    let old: Vec<usize> = sums.blocks(Kind::Part).into_iter().filter(|b| !new.contains(b)).collect();
    let mut tops: HashMap<Place, Part> = par::map_of(&old, |&b| unpacked(b, sums.get(Kind::Part, b).unwrap())).into_iter().collect();
    let mut gone = new.clone();
    for (b, (at, part), record) in made { gone.remove(&b); tops.insert(at, part); sums.put(Kind::Part, b, record) }
    for b in gone { sums.put(Kind::Part, b, Vec::new()) }
    tell("sums");
    // The rest of the tree, and down from its top what each block is told. It opens those that are told something else than before.
    let tree = grown(&mut tops, wide, (GRID / BLOCK).ilog2() as usize);
    let top = tree.last().unwrap().iter().map(|(&k, n)| (k, poured(&n.part))).collect();
    w.closed = answers(&tops, &tree, top);
    drop((tree, tops));
    let told: Vec<(&Place, &Told)> = w.closed.iter().collect();
    let hows = par::map_of(&told, |(at, told)| {
        let (b, inside) = (key(at.0, at.1), within(**at, wide));
        let how = how(told, &inside);
        (b, how, w.hows.get(&b) != Some(&how) || w.moved(told, &inside))
    });
    let mut other: BTreeSet<usize> = hows.iter().filter(|h| h.2).map(|h| h.0).collect();
    w.hows.extend(hows.iter().map(|h| (h.0, h.1)));
    w.settled(opened);
    let opened = w.opened(&other.difference(&new).copied().collect());
    w.settled(opened);
    tell("answers");
    // What has changed is traced with what lies about it. What comes out otherwise at crossings changes the patches beside these, until nothing does any more.
    loop {
        let many = w.changed.len();
        w.trace(&ring(&ring(&w.changed)));
        let moved = w.solved();
        w.changed.extend(moved);
        if w.changed.len() == many { break }
    }
    tell("streams");
    w.changed.iter().filter(|k| w.at.get(k).is_none_or(|a| a.is_none())).for_each(|k| { w.own.remove(k); });
    other.extend(w.changed.iter().map(|&k| block(k)).chain(new));
    for (b, record) in par::map_of(&other.into_iter().collect::<Vec<_>>(), |&b| {
        let own: Vec<Option<&Own>> = sums::patches(b).map(|k| w.own.get(&k)).collect();
        (b, if own.iter().all(|o| o.is_none()) { Vec::new() } else { kept(w.hows.get(&b).copied().unwrap_or(0), &own) })
    }) { sums.put(Kind::Own, b, record) }
    for (&k, own) in &w.own {
        let ((x, y), n) = (place(k), N as i32);
        let all = own.gates.iter().filter(|g| !g.1.level.is_nan()).map(|&(at, g)| {
            Crossing { x: x * n + (at >> 3) as i32 % n, y: y * n + (at >> 3) as i32 / n, step: AS[at as usize & 7], flow: about(g.flow), level: g.level }
        });
        w.crossings.insert(k, all.collect());
    }
    w
}
/// Some patches and those about them.
pub fn ring(some: &BTreeSet<usize>) -> BTreeSet<usize> { some.iter().flat_map(|&k| beside(k)).collect() }

impl Waters<'_> {
    /// The streams of a patch, if they are at hand.
    pub fn traced(&self, patch: usize) -> Option<&Traced> { self.at.get(&patch)?.map(|k| &self.found[k].traced) }
    /// Brings those of more patches, which have not changed.
    pub fn bring(&mut self, some: &BTreeSet<usize>) { if self.trace(some) { self.solved(); } }

    fn has(&self, patch: usize) -> bool { self.keys.binary_search(&patch).is_ok() }
    /// What was known of a crossing.
    fn gate(&self, s: Step) -> Option<Gate> {
        let gates = &self.own.get(&key(s.x >> 11, s.y >> 11))?.gates;
        gates.binary_search_by_key(&number(s), |g| g.0).ok().map(|k| gates[k].1)
    }
    /// Whether more or less water comes into a square by some stream than before.
    fn moved(&self, told: &Told, inside: impl Fn((i32, i32)) -> bool) -> bool {
        told.gets.iter().any(|&(s, w)| runs(w) && !inside(s.from()) && self.gate(s).is_none_or(|g| !alike(flow(w), flow(g.raw))))
    }

    /// Lays all patches of some blocks and those about them, sums them up, and joins them to blocks.
    fn opened(&mut self, blocks: &BTreeSet<usize>) -> Opened {
        let inner: BTreeSet<usize> = blocks.iter().flat_map(|&b| sums::patches(b)).filter(|&k| self.has(k)).collect();
        let laid: Vec<usize> = ring(&inner).into_iter().filter(|&k| self.has(k) && (inner.contains(&k) || !self.rims.contains_key(&place(k)))).collect();
        for &k in &laid { self.rims.entry(place(k)).or_default(); }
        // Each patch is laid, and summed up by whoever lays the last of those about it.
        let of: HashMap<usize, usize> = laid.iter().enumerate().map(|(n, &k)| (k, n)).collect();
        let waits: Vec<AtomicUsize> = laid.iter().map(|&k| AtomicUsize::new(beside(k).filter(|q| of.contains_key(q)).count())).collect();
        let held: Vec<Mutex<Option<Ground>>> = laid.iter().map(|_| Mutex::new(None)).collect();
        let sums: Vec<OnceLock<(Part, Turns)>> = laid.iter().map(|_| OnceLock::new()).collect();
        let (e, land, rims) = (self.e, self.land, &self.rims);
        par::each(laid.len(), |n| {
            let (x, y) = place(laid[n]);
            if let Some(mut g) = land.lay(e, x, y) {
                land.led(e, x, y, &mut g);
                let _ = rims[&(x, y)].set(rim(&g.z, &g.kind));
                if inner.contains(&laid[n]) { *held[n].lock().unwrap() = Some(g) }
            }
            for n in beside(laid[n]).filter_map(|q| of.get(&q).copied()) {
                if waits[n].fetch_sub(1, AcqRel) != 1 { continue }
                let ((x, y), own) = (place(laid[n]), held[n].lock().unwrap().take());
                if let Some(g) = own { let _ = sums[n].set(square(land, &g, rims, x, y)); }
            }
        });
        let (mut parts, mut turns) = (HashMap::new(), HashMap::new());
        for (&k, s) in laid.iter().zip(sums) { if let Some((p, t)) = s.into_inner() { parts.insert(place(k), p); turns.insert(place(k), t); } }
        // What a block is told goes by the order of its basins that its record has.
        let mut low = grown(&mut parts, N as i32, BLOCK.ilog2() as usize);
        let nodes: Vec<Mutex<&mut Node>> = low[1].values_mut().map(Mutex::new).collect();
        par::each(nodes.len(), |k| nodes[k].lock().unwrap().ordered());
        Opened { low, parts, turns }
    }
    /// Lets the answers for open blocks come down to their patches, and sees which of these are told something else than before.
    fn settled(&mut self, mut o: Opened) {
        let told = o.low.last().unwrap().keys().map(|&b| (b, self.closed.remove(&b).unwrap())).collect();
        let all: Vec<(Place, (Turns, Told))> = answers(&o.parts, &o.low, told).into_iter().map(|(k, t)| (k, (o.turns.remove(&k).unwrap(), t))).collect();
        let hows = par::map_of(&all, |((x, y), (turns, told))| {
            let (inside, n) = (within((*x, *y), N as i32), N as i32);
            // Of what lies about it counts whether it is sea or ice.
            let about = (-1..=n).flat_map(|k| [(k, -1), (k, n), (-1, k), (n, k)]).map(|(i, j)| beyond(&self.rims, *x, *y, i, j));
            let about = about.map(|(z, ice)| (z == 0) as u64 | (ice as u64) << 1);
            let how = turns.iter().map(|&t| t as u64).chain(about).fold(how(told, &inside), |h, v| mix(h ^ v));
            (how, self.moved(told, &inside))
        });
        for ((at, own), (how, moved)) in all.into_iter().zip(hows) {
            let k = key(at.0, at.1);
            let old = self.own.entry(k).or_default();
            if moved || old.how != how { old.how = how; self.changed.insert(k); }
            self.open.insert(at, Mutex::new(own));
        }
    }
    /// Traces the streams of some patches that are not at hand, and tells whether there were any.
    fn trace(&mut self, some: &BTreeSet<usize>) -> bool {
        let new: Vec<usize> = some.iter().copied().filter(|k| self.has(*k) && !self.at.contains_key(k)).collect();
        let shut = new.iter().map(|&k| block(k)).filter(|&b| self.closed.contains_key(&place(b))).collect();
        let opened = self.opened(&shut);
        self.settled(opened);
        let rooms: Mutex<Vec<Room>> = Mutex::default();
        let found = par::map_of(&new, |&k| {
            let (x, y) = place(k);
            let (turns, mut told) = std::mem::take(&mut *self.open.get(&(x, y))?.lock().unwrap());
            let (mut g, inside) = (self.land.lay(self.e, x, y)?, within((x, y), N as i32));
            let was = self.land.led(self.e, x, y, &mut g);
            // As much comes in as before unless it differs by more than counts.
            let streams = told.gets.iter_mut().filter(|g| runs(g.1) && !inside(g.0.from()));
            let comes = streams.map(|g| { if let Some(old) = self.gate(g.0).filter(|o| alike(flow(g.1), flow(o.raw))) { g.1 = old.raw } *g }).collect();
            let mut room = rooms.lock().unwrap().pop().unwrap_or_default();
            let own = drained(&g, &self.rims, x, y, &turns, &told, &mut room);
            for (a, z) in was.into_iter().rev() { g.z[a as usize] = z }
            let found = traced(k, &g, own, comes, |i, j| beyond(&self.rims, x, y, i, j));
            rooms.lock().unwrap().push(room);
            Some(found)
        });
        for (&k, r) in new.iter().zip(found) { self.at.insert(k, r.is_some().then_some(self.found.len())); self.found.extend(r) }
        !new.is_empty()
    }
    /// Lets the water of all that is at hand run and finds its levels, between what is known where it leads on. Gives the patches beside crossings that came out
    /// otherwise.
    fn solved(&mut self) -> BTreeSet<usize> {
        let mut cross = crossed(&self.found, |s| self.gate(s));
        run(&mut self.found, &mut cross);
        levels(&self.found, &mut cross);
        let mut new: HashMap<usize, Vec<(u32, Gate)>> = self.found.iter().map(|r| (r.key, Vec::new())).collect();
        let mut moved = BTreeSet::new();
        for c in &cross {
            let [from, to] = [c.step.from(), c.step.to()].map(|(x, y)| key(x >> 11, y >> 11));
            let Some(own) = new.get_mut(&from) else { continue };
            own.push((number(c.step), c.now));
            let told = |g: Gate| (g.raw, g.flow.to_bits(), g.level.to_bits());
            if c.old.map(told) != Some(told(c.now)) { moved.extend([from, to]) }
        }
        for (k, mut gates) in new { gates.sort_unstable_by_key(|g| g.0); self.own.get_mut(&k).unwrap().gates = gates }
        moved.retain(|k| self.at.get(k).is_some_and(|a| a.is_some()));
        moved
    }
}
