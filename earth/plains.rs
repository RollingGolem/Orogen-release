//! How high the floods of great rivers rise over the land beside them, and how high salt lies in basins that no river leaves, for the dry lands of
//! the Earth, 8 km to a pixel: two maps of numbers of 16 bits one after the other, rows from the south, in quarters of a metre above
//! the sea. Where the ground lies lower than the first it is a flood plain, and where it lies lower than the second a salt pan. Around both the levels
//! sink into the ground.
use super::{climate::{many, need}, grid, ground::{self, Earth, GRID, LAKE, LAND, N, Patch, RIVER, SEA}, lakes::Book, store};
use crate::catalog::{file, layout::{COLDEST, LAPSE, MAP, PIXEL, WARMEST, WETTEST}, par};
use crate::worldgen::map::AREA;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::OnceLock;

/// Pixels to a side of a patch, samples to a side of a pixel, and those between the places at which the rule of flats tells of them.
pub const SIDE: usize = MAP / GRID;
pub const CELLS: usize = N / SIDE;
const BLOCK: usize = 32;
/// Metres where there is nothing.
pub const NONE: f32 = -1e4;
/// Metres of rain a year up to which a cool land is green only beside its rivers.
const DRY: f32 = 0.45;
/// Cubic metres a second from which on a river floods a plain, unless it has no more metres than the second left to fall before it dries up.
const GREAT: f32 = 100.0;
const ENDS: f32 = 8.0;
/// Share of what plants could use up to which so little rain falls that salt stays where the water ends, but where the coldest month has no more °C.
const SALTY: f32 = 0.4;
const FROZEN: f32 = -25.0;
/// A stream of so many cubic metres a second that falls on by so many metres leaves no salt beside it.
const WASHED: [f32; 2] = [0.5, 12.0];
/// Metres that water rises in a basin at least before it runs out, and up to which over the lowest ground there, or over the sea, bare level ground is salt.
const DEEP: f32 = 3.0;
const BED: f32 = 25.0;
const SHORE: f32 = 15.0;
/// Shares of light that the ground about a crust of salt throws back at least, as satellites see it, and from which on it is nothing else.
const PALE: f32 = 0.145;
const WHITE: f32 = 0.2;
/// Lakes without an outlet that leave no crust: Chad, Issyk-Kul, Cardiel.
const FRESH: [[f64; 2]; 3] = [[13.2, 14.4], [42.4, 77.3], [-48.95, -71.25]];

/// What a patch holds in each of its pixels: how many samples are river and lake, and the mean levels of both; its lowest ground, which share of it at most lies
/// within 2.5 m of height, and the top of that; and how high flats of mud and salt lie there. Heights are metres, or `NONE`.
#[derive(Clone)]
pub struct Part {
    pub count: [[u16; SIDE * SIDE]; 2],
    pub level: [[f32; SIDE * SIDE]; 2],
    pub low: [f32; SIDE * SIDE],
    pub flat: [f32; SIDE * SIDE],
    pub top: [f32; SIDE * SIDE],
    pub crust: [f32; SIDE * SIDE],
}
/// What `plains` and `waters` count in finished patches. Whoever unpacks one for something else has it counted too, for that takes far less than to unpack it again.
pub struct Counts { flats: Vec<Vec<[usize; 2]>>, parts: Vec<OnceLock<Part>> }
impl Counts {
    /// `pans` tells where the rule of flats has laid some, by rows and columns of blocks.
    pub fn new(pans: &[[u16; 2]]) -> Counts {
        let mut flats = vec![Vec::new(); GRID * GRID];
        for &[r, c] in pans {
            flats[ground::key((c as usize * BLOCK / N) as i32, (r as usize * BLOCK / N) as i32)].push([r as usize * BLOCK % N, c as usize * BLOCK % N])
        }
        Counts { flats, parts: (0..GRID * GRID).map(|_| OnceLock::new()).collect() }
    }
    /// Counts a patch that is not all sea.
    pub fn see(&self, key: usize, p: &Patch) { self.parts[key].get_or_init(|| part(p, &self.flats[key])); }
    /// Those of all patches, by their numbers.
    pub fn all(&self, e: &Earth) -> Vec<(usize, &Part)> {
        let keys = e.keys();
        par::each(keys.len(), |n| if self.parts[keys[n]].get().is_none() {
            let (x, y) = ground::place(keys[n]);
            if let Some(p) = e.patch(x, y).filter(|p| p.dry()) { self.see(keys[n], &p) }
        });
        keys.into_iter().filter_map(|k| Some((k, self.parts[k].get()?))).collect()
    }
}

/// `flats` are the south-west corners of the blocks of flats, by row and column.
fn part(p: &Patch, flats: &[[usize; 2]]) -> Part {
    const ALL: usize = SIDE * SIDE;
    let mut out = Part { count: [[0; ALL]; 2], level: [[NONE; ALL]; 2], low: [NONE; ALL], flat: [0.0; ALL], top: [0.0; ALL], crust: [NONE; ALL] };
    for at in 0..ALL {
        let row = |j: usize| { let from = (at / SIDE * CELLS + j) * N + at % SIDE * CELLS; (p.codes(from, CELLS), p.kinds(from, CELLS)) };
        let (mut lows, mut count, mut sum) = ([u16::MAX; CELLS], [0u32; 2], [0u32; 2]);
        for (j, low) in lows.iter_mut().enumerate() {
            let (z, k) = row(j);
            // Most rows are all land, and few hold water.
            let most = k.iter().fold(0, |most, &k| most.max(k));
            *low = if most == LAND { z.iter().fold(u16::MAX, |low, &z| low.min(z)) } else {
                z.iter().zip(k).fold(u16::MAX, |low, (&z, &k)| low.min(if k == SEA { u16::MAX } else { z }))
            };
            if most < LAKE { continue }
            for (n, kind) in [RIVER, LAKE].into_iter().enumerate() {
                count[n] += k.iter().map(|&k| (k == kind) as u32).sum::<u32>();
                sum[n] += z.iter().zip(k).map(|(&z, &k)| if k == kind { z as u32 } else { 0 }).sum::<u32>();
            }
        }
        let low = lows.iter().copied().min().unwrap();
        for n in 0..2 {
            out.count[n][at] = count[n] as u16;
            if count[n] > 0 { out.level[n][at] = (sum[n] as f64 / count[n] as f64 - ground::ZERO as f64) as f32 / ground::UNIT as f32 }
        }
        if low == u16::MAX { continue }
        out.low[at] = ground::metres(low);
        // How many samples of land lie so many steps over the lowest, in four tables, for samples in a row often lie on one step, and the ten steps with the most.
        let (mut tables, mut steps) = ([[0u16; 256]; 4], [0u8; CELLS]);
        for j in (0..CELLS).filter(|&j| lows[j] - low < 160) {
            let (z, k) = row(j);
            for ((s, &z), &k) in steps.iter_mut().zip(z).zip(k) { *s = if k == LAND { z.wrapping_sub(low).min(255) as u8 } else { 255 } }
            for s in steps.as_chunks::<4>().0 { for (t, &s) in tables.iter_mut().zip(s) { t[s as usize] += 1 } }
        }
        let many: [u32; 160] = std::array::from_fn(|b| tables.iter().map(|t| t[b] as u32).sum());
        let (mut some, mut most) = (0, 0);
        for b in 0..160 {
            some += many[b] - if b >= 10 { many[b - 10] } else { 0 };
            if some > most { (most, out.top[at]) = (some, out.low[at] + b as f32 / ground::UNIT as f32) }
        }
        out.flat[at] = most as f32 / (CELLS * CELLS) as f32;
    }
    for &[r, c] in flats {
        let (a, at) = ((r + BLOCK / 2) * N + c + BLOCK / 2, r / CELLS * SIDE + c / CELLS);
        if p.kind(a) == LAND { out.crust[at] = out.crust[at].max(ground::metres(p.code(a))) }
    }
    out
}

/// The maps of a climate: bytes for each pixel, of which rain is one after the woods, bare sand the third after it, and the summer and the winter follow.
#[derive(Clone, Copy)]
pub struct Air<'a>(pub &'a [u8]);
impl Air<'_> {
    #[inline(always)] pub fn byte(self, map: usize, p: usize) -> u8 { self.0[map * AREA + p] }
    /// Metres of rain that the byte of a map stands for.
    #[inline(always)] pub fn wet(self, map: usize, p: usize) -> f32 { let share = self.byte(map, p) as f32 / 255.0; share * share * WETTEST }
    #[inline(always)] pub fn rain(self, p: usize) -> f32 { self.wet(1, p) }
    /// °C at the level of the sea: of the summer by map 4, and of the winter by map 5.
    #[inline(always)] pub fn warmth(self, map: usize, p: usize) -> f32 { COLDEST + self.byte(map, p) as f32 * ((WARMEST - COLDEST) / 255.0) }
}
/// A map of what `make` tells of each pixel.
pub fn map<T: Copy + Default + Send>(make: impl Fn(usize) -> T + Sync) -> Vec<T> { many(AREA, make) }
/// Bits that sort as the numbers do.
pub fn rank(v: f32) -> u32 { let b = v.to_bits(); b ^ ((b as i32 >> 31) as u32 | 1 << 31) }
/// The pixel of a place on the lattice.
fn pixel(at: [f64; 2]) -> [usize; 2] { at.map(|v| (v as usize / CELLS).min(MAP - 1)) }

/// The maps, from the climate and the greatest rivers (`lines::great`), the colours of the ground, where soils are salty and all lakes.
pub fn bake(e: &Earth, counted: &[(usize, &Part)], air: Air, great: &[f32], hues: &[u8], soil: &[u8], book: &Book) -> Vec<u8> {
    let light = map(|p| [0.2126, 0.7152, 0.0722].iter().enumerate().map(|(k, share)| { let v = hues[k * AREA + p] as f32 / 255.0; share * v * v }).sum::<f32>());
    let light = grid::extreme(&light, MAP, 1, f32::max);
    let dry = map(|p| air.rain(p) < DRY.max(SALTY * need(air.warmth(4, p), air.warmth(5, p))));
    // The land beside it tells whether a basin is closed.
    let mut wanted = vec![false; GRID * GRID];
    for p in (0..AREA).filter(|&p| dry[p]) { wanted[p / MAP / SIDE * GRID + p % MAP / SIDE] = true }
    let mut wanted = grid::grown(&wanted, GRID, 1, true);
    for (k, w) in wanted.iter_mut().enumerate() {
        let [x, y] = Earth::metres(((k % GRID) as f64 + 0.5) * N as f64, ((k / GRID) as f64 + 0.5) * N as f64);
        *w &= e.sheet.holds(x, y)
    }
    let mut parts = vec![None; GRID * GRID];
    for (k, p) in counted { if wanted[*k] { parts[*k] = Some(*p) } }
    let part = |p: usize| parts[p / MAP / SIDE * GRID + p % MAP / SIDE].map(|q| (q, p / MAP % SIDE * SIDE + p % MAP % SIDE));
    let low = map(|p| part(p).map_or(NONE, |(q, k)| q.low[k]));

    let [flow, sum, count, left] = [0, 1, 2, 3].map(|k| &great[k * AREA..][..AREA]);
    let level = map(|p| if count[p] > 0.0 { sum[p] / count[p] } else { NONE });
    // Where a valley is steep there is no plain.
    let mut plain = map(|p| if flow[p] >= GREAT && left[p] > ENDS && dry[p] { level[p] } else { NONE });
    let (high, deep) = (grid::extreme(&plain, MAP, 1, f32::max), grid::extreme(&map(|p| if plain[p] > NONE { plain[p] } else { 1e5 }), MAP, 1, f32::min));
    for (v, (h, d)) in plain.iter_mut().zip(high.iter().zip(&deep)) { if h - d > 30.0 { *v = NONE } }
    drop((high, deep));
    // Where a river has wide water it is as wide as that.
    let wide = map(|p| if plain[p] > NONE {
        let own = 6.0 * flow[p].sqrt();
        part(p).filter(|(q, k)| (level[p] - q.level[0][*k]).abs() < 5.0).map_or(own, |(q, k)| own.max(q.count[0][k] as f32 * (PIXEL / (CELLS * CELLS) as f64) as f32))
    } else { 0.0 });
    let mut flood = flooded(&plain, &grid::extreme(&wide, MAP, 1, f32::max), &low);
    drop((plain, wide));

    // Salt lies on bare level ground at the bottom of basins and by the sea, if no dunes have covered it, along lakes without an outlet, and where lakes have dried up.
    let year = |k: usize, p: usize| air.warmth(k, p) - LAPSE * low[p].max(0.0);
    let need = map(|p| need(year(4, p), year(5, p)));
    let stream = grid::extreme(&map(|p| if flow[p] > WASHED[0] && left[p] > WASHED[1] { level[p] } else { 1e5 }), MAP, 1, f32::min);
    drop(level);
    let washed = |p: usize| part(p).map_or(0.0, |(q, k)| q.top[k]) > stream[p] - 2.0;
    let (pale, hollow) = (|p: usize| light[p] > PALE, hollows(&low));
    let lost = salty(e, book, &need, air);
    let fresh = FRESH.map(|[latitude, longitude]| pixel(e.cell(latitude, longitude)));
    let fresh = |p: usize| fresh.iter().any(|&[x, y]| (p % MAP + 30).wrapping_sub(x) < 60 && (p / MAP + 30).wrapping_sub(y) < 60);
    let mut salt = map(|p| {
        let Some((q, k)) = part(p) else { return NONE };
        if lost[p] && !fresh(p) && q.count[1][k] > 100 && pale(p) { return q.level[1][k] - 1.2 }
        let bare = soil[p] > 40 && q.flat[k] > 0.1 && air.byte(3, p) < 80 && pale(p) && !washed(p) && q.top[k] < (hollow(p) + BED).max(SHORE);
        if bare { q.top[k] - 2.0 } else { NONE }
    });
    drop((hollow, lost));
    let wet = |p: usize| air.rain(p) > SALTY * need[p] || year(5, p) < FROZEN;
    for p in 0..AREA { if salt[p] > NONE && wet(p) { salt[p] = NONE } }
    poured(&mut salt, &low, 2);
    let crust = |p: usize| part(p).map_or(NONE, |(q, k)| q.crust[k]);
    let bright = |p: usize| crust(p) > NONE && light[p] > WHITE;
    let salt = map(|p| {
        if bright(p) || crust(p) > NONE && pale(p) && !washed(p) && !wet(p) { salt[p].max(crust(p) + 0.25) } else { salt[p] }
    });
    for p in 0..AREA { if bright(p) { flood[p] = NONE } }
    let salt = map(|p| if dry[p] && flood[p] > salt[p] - 0.5 { NONE } else { salt[p] });  // Floods wash it out.
    let around = grid::extreme(&salt, MAP, 1, f32::max);
    let code = |v: f32| if v > NONE { (4.0 * v).round_ties_even().clamp(-32767.0, 32767.0) as i16 } else { i16::MIN };
    let mut out = map(|p| code(if dry[p] { flood[p] } else { NONE }));
    out.extend(map(|p| code(if salt[p] == NONE && around[p] > NONE { around[p] - 6.0 } else { salt[p] })));
    file::bytes(&out).to_vec()
}

/// How high floods stand over the pixels about rivers of these levels and so many metres wide. They climb higher the greater the river, run on as
/// long as they find lower ground, ebb away far from it, and sink into the ground at their end.
fn flooded(level: &[f32], wide: &[f32], low: &[f32]) -> Vec<f32> {
    let (mut out, mut far) = (vec![NONE; AREA], vec![f32::INFINITY; AREA]);
    let mut heap: BinaryHeap<_> = (0..AREA).filter(|&p| level[p] > NONE).map(|p| { far[p] = 0.0; Reverse((0, p as u32, p as u32)) }).collect();
    while let Some(Reverse((d, p, from))) = heap.pop() {
        let (d, p, from) = (f32::from_bits(d), p as usize, from as usize);
        if d > far[p] { continue }
        let most = 2.0 + wide[from] / 140.0;
        out[p] = level[from] + (6.5 + wide[from] / 110.0).min(12.0) + 2.0 * (-d).exp() - 2.0 * (d - 1.0).max(0.0) - 12.0 * (2.0 * d / most - 1.0).max(0.0).powi(2);
        if d > most || out[p] <= low[p] { continue }
        for q in grid::around(p, MAP, MAP) {
            let next = d + if q % MAP == p % MAP || q / MAP == p / MAP { 1.0 } else { std::f32::consts::SQRT_2 };
            // Not into another valley.
            if next < far[q] && low[q] > out[p] - 25.0 { far[q] = next; heap.push(Reverse((next.to_bits(), q as u32, from as u32))) }
        }
    }
    out
}

/// The lowest ground of the basin that a pixel lies in, if water stands `DEEP` in it before it runs out, or `NONE`. Nothing is told of the open, which is lowest.
fn hollows(low: &[f32]) -> impl Fn(usize) -> f32 + use<> {
    const NEW: u32 = u32::MAX;
    let mut order: Vec<u64> = (0..AREA).filter(|&p| low[p] > NONE).map(|p| (rank(low[p]) as u64) << 32 | p as u64).collect();
    order.sort_unstable();
    let mut own: Vec<u32> = low.iter().map(|&z| if z > NONE { NEW } else { 0 }).collect();
    let (mut up, mut into, mut deepest, mut stays) = (vec![0u32], vec![0u32], vec![NONE], vec![false]);
    fn find(up: &mut [u32], mut k: u32) -> u32 { while up[k as usize] != k { up[k as usize] = up[up[k as usize] as usize]; k = up[k as usize] } k }
    for p in order {
        let (p, mut best) = (p as u32 as usize, NEW);
        for q in grid::around(p, MAP, MAP).filter(|&q| own[q] != NEW) {
            let a = find(&mut up, own[q]);
            if best == NEW { best = a } else if a != best {
                // Two basins meet. The deeper one goes on.
                let (end, on) = if deepest[a as usize] < deepest[best as usize] { (best as usize, a) } else { (a as usize, best) };
                (stays[end], up[end], into[end], best) = (low[p] - deepest[end] >= DEEP, on, on, on);
            }
        }
        if best == NEW { best = up.len() as u32; up.push(best); into.push(best); deepest.push(low[p]); stays.push(false) }
        own[p] = best;
    }
    move |p| { let mut a = own[p] as usize; while !stays[a] && into[a] as usize != a { a = into[a] as usize } if stays[a] { deepest[a] } else { NONE } }
}

/// The pixels about the lakes that lose to the air what rivers bring them.
fn salty(e: &Earth, book: &Book, need: &[f32], air: Air) -> Vec<bool> {
    let mut out = vec![false; AREA];
    // Lakes that dams only raised have no outline in the book, but it knows their water.
    let raised = store::read::<i32>(&e.root, "plains-raised").expect("the lakes that dams raised");
    let known = (1..book.count()).filter(|&n| book.bounds[n] != [0; 4]).map(|n| (n, book.bounds[n]));
    for (n, sides) in known.chain(raised.as_chunks::<5>().0.iter().map(|&[n, west, south, east, north]| (n as usize, [west, south, east, north]))) {
        if book.area[n] <= 2.0 || book.made(n as u32) { continue }
        let [west, south, east, north] = sides.map(|v| v.max(0) as usize);
        let p = ((south + north) / (2 * CELLS)).min(MAP - 1) * MAP + ((west + east) / (2 * CELLS)).min(MAP - 1);
        if book.fact(n as u32).flow >= 1.5 * (need[p] - air.rain(p)) * book.area[n] * 1e6 / 31_557_600.0 { continue }
        let [west, south, east, north] = [west, south, east, north].map(|v| (v / CELLS).min(MAP - 1));
        for r in south..=north { out[r * MAP + west..=r * MAP + east].fill(true) }
    }
    out
}

/// Lets each level run over the pixels beside it whose lowest ground lies about as high.
fn poured(level: &mut [f32], low: &[f32], reach: u8) {
    let mut far = vec![u8::MAX; AREA];
    let mut todo: VecDeque<usize> = (0..AREA).filter(|&p| level[p] > NONE).inspect(|&p| far[p] = 0).collect();
    while let Some(p) = todo.pop_front() {
        if far[p] == reach { continue }
        for q in grid::sides(p, MAP, MAP) {
            if far[q] == u8::MAX && (low[q] - level[p] + 1.5).abs() < 4.5 { (far[q], level[q]) = (far[p] + 1, level[p]); todo.push_back(q) }
        }
    }
}
