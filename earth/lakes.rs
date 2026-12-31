//! Takes people out of the water. Reservoirs give back the valleys that they drowned, ponds, canals and polders go, lakes that were drained fill again, and
//! those that lay under ice when the radar flew get their water.
//!
//! The other rules use its book and its tools. Lakes go by their number `n` in HydroLAKES, from 1 on, with dams of GDW and ponds of GRD after them; 0 is none.
//!
//!     let book = Book::open(&e, &edits)?;            // `edits` with the lines of edits.txt
//!     book.fact(n)                                   // area, deep, flow, year, dam ...; and made(n), kept(n), natural(n), area[n], bounds[n]
//!     book.touching(x0, y0, x1, y1)                  // the lakes whose box touches a part of the lattice, in their order
//!     book.owner(x0, y0, w, h)                       // whose outline holds each sample of a part of the lattice
//!     book.runs(n, x0, y0, w, h, |row, from, to| ..) // the same for one lake
//!     book.share(at), book.ice(at)                   // how many of the ponds about a latitude and longitude are natural, and whether an ice sheet lay there
//!     book.carved(at, metres, under)                 // whether glaciers may have dug a lake there, no more than `under` metres below their snow line
//!     book.radar.at(x, y)                            // the radar's own height of a lake under ice, as a code, where it was asked for
//!     book.beds(x, y)                                // the depths of great lakes in a patch at level 8
//!
//! And a window with `owner`, what stands there (`code`, `kind`) and what becomes of it (`new`, `kinds`):
//!
//!     let mut v = View::new(&e, &book, e.seen(x0, y0, x1, y1));
//!     v.dry(&pieces(&cells, v.w, &mut v.taken), &fact, &[])  // takes water away as a dam's, by a `Fact` of your own; it lies `SHORE + 3` or more from the rim
//!     v.plain(&ponds, |k| here)                              // lays ponds and the dikes between them level
//!     v.changes()                                            // what of that differs, by patches
//!
//! Besides: `mend`, `grown` and `closed` by a disc, `within` a country, `pooled` and `stood` for the levels of ice.
use super::{edits::{self, Edit}, grid, ground::*, store};
use crate::catalog::par;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// What the books know of a lake.
#[derive(Clone, Copy, Debug)]
pub struct Fact {
    /// Whether it is one of the many small reservoirs, and whether it is known to be far larger than its outline.
    pub small: bool, pub part: bool,
    /// Square kilometres, metres of mean depth, cubic metres a second through it, metres that its dam is long, how much lower the foot of that lies at least
    /// and at most, and its year.
    pub area: f32, pub deep: f32, pub flow: f32, pub length: f32, pub high: [f32; 2], pub year: i32,
    /// By how much the shuttle saw the tops of trees over the ground about it, in codes.
    pub trees: f32,
    /// Where the dam stands or the lake runs over, on the lattice, or not a number.
    pub dam: [f32; 2],
}
/// A pond that no book knows.
pub const STRAY: Fact =
    Fact { small: true, part: false, area: 0.0, deep: 0.0, flow: 0.0, length: 0.0, high: [0.0, 30.0], year: 0, trees: 0.0, dam: [f32::NAN; 2] };

/// Heights on squares of 16 samples of the lattice, where a source was asked for them: codes, or 0.
pub struct Squares { at: HashMap<u32, u32>, code: Vec<u16> }
impl Squares {
    fn read(root: &str, name: &str) -> std::io::Result<Squares> {
        let at = store::read::<u32>(root, &format!("{name}-at"))?;
        Ok(Squares { at: at.into_iter().zip(0..).collect(), code: store::read(root, name)? })
    }
    pub fn at(&self, x: i32, y: i32) -> u16 {
        if x < 0 || y < 0 { return 0 }
        self.at.get(&((y as u32 >> 4) << 15 | x as u32 >> 4)).map_or(0, |&k| self.code[(k as usize) << 8 | ((y & 15) << 4 | x & 15) as usize])
    }
    /// Calls with each height in a part of the lattice and the number of its sample there.
    fn within(&self, x0: i32, y0: i32, w: usize, h: usize, mut each: impl FnMut(usize, u16)) {
        for b in y0.max(0) >> 4..=(y0 + h as i32 - 1) >> 4 { for a in x0.max(0) >> 4..=(x0 + w as i32 - 1) >> 4 {
            let Some(&k) = self.at.get(&((b as u32) << 15 | a as u32)) else { continue };
            for (i, &c) in self.code[(k as usize) << 8..][..256].iter().enumerate() {
                let (x, y) = ((a << 4) + (i & 15) as i32 - x0, (b << 4) + (i >> 4) as i32 - y0);
                if c > 0 && x >= 0 && y >= 0 && x < w as i32 && y < h as i32 { each(y as usize * w + x as usize, c) }
            }
        } }
    }
}

/// Steps of the outlines to a sample.
const PARTS: i32 = 4;
const MADE: u8 = 1;
const KEPT: u8 = 2;
const SMALL: u8 = 4;
const PART: u8 = 8;
const NATURAL: u8 = 16;
/// Square kilometres and cubic metres a second stand as logarithms, 2048 to a doubling.
fn power(v: u16, from: f32) -> f32 { if v == 0 { 0.0 } else { (v as f32 / 2048.0 - from).exp2() } }

pub struct Book {
    pub area: Vec<f32>,
    /// The samples about each outline: west, south, and the ones past the last to the east and north. Nothing where a lake has none.
    pub bounds: Vec<[i32; 4]>,
    /// The radar's own heights of lakes under ice; and the ground before dams, where the shuttle saw it lie lower than the radar, and what it saw of summits.
    pub radar: Squares,
    shuttle: Squares,
    /// What the list tells of lakes by their numbers: by how many metres a dam raised some, and how deep some are. Where drowned rivers stood, by columns, rows
    /// and codes. The mouths of lakes that reservoirs join; and canals: the samples beside them that go too, and their ways.
    raised: HashMap<u32, f32>, sounded: HashMap<u32, f32>, pub stood: HashMap<u32, Vec<[f32; 3]>>,
    mouths: BTreeMap<u32, [[f64; 2]; 2]>, canals: Vec<(f64, Vec<[f64; 2]>)>,
    flags: Vec<u8>, deep: Vec<u16>, flow: Vec<u16>, dam: Vec<i16>, walls: HashMap<u32, [i32; 4]>, foot: HashMap<u32, ([f32; 2], Option<f32>)>,
    /// Where each outline begins, the outlines, and the lakes that touch each patch; the same for squares of 256 samples in a patch, once somebody asks.
    begin: Vec<u32>, outlines: Vec<u8>, first: Vec<u32>, who: Vec<u32>, squares: Vec<OnceLock<Vec<Vec<u32>>>>,
    share: Vec<u8>, snow: Vec<i16>, crest_at: Vec<u16>, crest: Vec<u8>,
    /// The great lakes whose floor GEBCO knows, and the beds of others that were asked for last.
    floors: HashSet<u32>, beds: Mutex<VecDeque<(u32, Arc<Bed>)>>,
}

impl Book {
    pub fn open(e: &Earth, edits: &[Edit]) -> std::io::Result<Book> {
        let root = &e.root;
        fn all<T: store::Plain>(root: &str, name: &str) -> std::io::Result<Vec<T>> { store::read(root, name) }
        let none = |mut v: Vec<u16>| { v.insert(0, 0); v };
        let area = none(all(root, "lakes-area")?).into_iter().map(|v| power(v, 12.0)).collect::<Vec<_>>();
        let mut flags = all::<u8>(root, "lakes-flags")?;
        flags.insert(0, 0);
        let mut book = Book {
            bounds: Vec::new(), radar: Squares::read(root, "lakes-radar")?, shuttle: Squares::read(root, "lakes-shuttle")?, area, flags,
            raised: HashMap::new(), sounded: HashMap::new(), stood: HashMap::new(), mouths: BTreeMap::new(), foot: HashMap::new(),
            canals: edits::of(edits, "canal").map(|l| (l.number(0), places_of(e, l, 1))).collect(),
            deep: none(all(root, "lakes-deep")?), flow: none(all(root, "lakes-flow")?), dam: all(root, "lakes-dam")?,
            walls: all::<i32>(root, "lakes-walls")?.chunks(5).map(|w| (w[0] as u32, [w[1], w[2], w[3], w[4]])).collect(),
            begin: all(root, "lakes-rings-at")?, outlines: all(root, "lakes-rings")?, first: Vec::new(), who: Vec::new(),
            squares: (0..GRID * GRID).map(|_| OnceLock::new()).collect(), share: all(root, "lakes-share")?, snow: all(root, "lakes-snow")?,
            crest_at: all(root, "lakes-crests-at")?, crest: all(root, "lakes-crests")?,
            floors: all(root, "lakes-floors")?.into_iter().collect(), beds: Default::default(),
        };
        let here = |l: &Edit, k: usize| e.cell(l.number(k), l.number(k + 1)).map(|v| v as f32);
        let some = |verb| edits::of(edits, verb).map(|l| (l.number(0) as u32, l));
        for (n, _) in some("natural") { let f = &mut book.flags[n as usize]; *f = *f & !MADE | KEPT | NATURAL }
        for (n, _) in some("made") { let f = &mut book.flags[n as usize]; *f = *f & !KEPT | MADE }
        for f in &mut book.flags { if *f & MADE != 0 { *f &= !KEPT } }
        for (n, l) in some("foot") { book.foot.insert(n, (here(l, 1), (l.words.len() > 3).then(|| l.number(3) as f32))); }
        for (n, l) in some("tall") { book.walls.entry(n).or_default()[0] = l.number(1) as i32 }
        for (n, l) in some("raised") { book.raised.insert(n, l.number(1) as f32); }
        for (n, l) in some("sounded") { book.sounded.insert(n, l.number(1) as f32); }
        for (n, l) in some("stood") { let [x, y] = here(l, 1); book.stood.entry(n).or_default().push([x, y, code_of(l.number(3))]) }
        for (n, l) in some("mouth") { let p = places_of(e, l, 1); book.mouths.insert(n, [p[0], p[1]]); }
        // The boxes, and by them the lakes that touch each patch.
        const MANY: usize = 1 << 14;
        let count = book.area.len();
        book.bounds = par::map(count.div_ceil(MANY), |k| (k * MANY..((k + 1) * MANY).min(count)).map(|n| {
            let mut b = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
            book.points(n as u32, |_, [x, y]| b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]);
            if b[0] > b[2] { [0, 0, -1, -1] } else { [b[0] / PARTS, b[1] / PARTS, (b[2] + PARTS - 1) / PARTS, (b[3] + PARTS - 1) / PARTS] }
        }).collect::<Vec<_>>()).concat();
        let mut first = vec![0u32; GRID * GRID + 1];
        for b in &book.bounds { for key in patches(b) { first[key + 1] += 1 } }
        for k in 0..GRID * GRID { first[k + 1] += first[k] }
        let (mut at, mut who) = (first.clone(), vec![0; first[GRID * GRID] as usize]);
        for (n, b) in book.bounds.iter().enumerate() { for key in patches(b) { who[at[key] as usize] = n as u32; at[key] += 1 } }
        (book.first, book.who) = (first, who);
        Ok(book)
    }

    pub fn count(&self) -> usize { self.area.len() }
    pub fn made(&self, n: u32) -> bool { self.flags[n as usize] & MADE != 0 }
    pub fn kept(&self, n: u32) -> bool { self.flags[n as usize] & KEPT != 0 }
    /// Whether the list has it as natural, whatever the books say.
    pub fn natural(&self, n: u32) -> bool { self.flags[n as usize] & NATURAL != 0 }
    pub fn fact(&self, n: u32) -> Fact {
        let (k, f) = (n as usize, self.flags[n as usize]);
        let [tall, length, year, trees] = self.walls.get(&n).copied().unwrap_or_default();
        let (foot, area) = (self.foot.get(&n), self.area[k]);
        let known = n > 0 && 2 * k <= self.dam.len();
        let dam = [0, 1].map(|c| if known { self.bounds[k][c] as f32 + self.dam[2 * k - 2 + c] as f32 / 4.0 } else { f32::NAN });
        Fact {
            small: f & SMALL != 0, part: f & PART != 0, area, deep: self.deep.get(k).map_or(0.0, |&v| v as f32 / 10.0),
            flow: foot.and_then(|f| f.1).unwrap_or_else(|| self.flow.get(k).map_or(0.0, |&v| power(v, 11.0))), length: length as f32,
            high: if tall > 0 { [0.4 * tall as f32, tall as f32 + 10.0] } else { [0.0, 15.0 + 60.0 * area.powf(0.35)] },
            year, trees: trees as f32, dam: foot.map_or(dam, |f| f.0),
        }
    }

    /// About where a lake lies.
    pub fn latitude(&self, e: &Earth, n: u32) -> f64 { let b = self.bounds[n as usize]; e.globe((b[0] + b[2]) as f64 / 2.0, (b[1] + b[3]) as f64 / 2.0)[0] }

    /// Calls with each point of an outline, in quarter samples, and whether a ring begins with it. A byte below 225 is a step, two from there on a longer one,
    /// or tell that a place or a long step follows.
    fn points(&self, n: u32, mut each: impl FnMut(bool, [i32; 2])) {
        if n == 0 { return }
        let bytes = &self.outlines[self.begin[n as usize - 1] as usize..self.begin[n as usize] as usize];
        let (mut k, mut x, mut y) = (0, 0, 0);
        while k < bytes.len() {
            let b = bytes[k] as i32;
            k += 1;
            let mut begins = false;
            if b < 225 { x += b % 15 - 7; y += b / 15 - 7 } else {
                let v = (b - 225) << 8 | bytes[k] as i32;
                k += 1;
                match v {
                    7921 => {
                        let v = (0..6).fold(0u64, |v, c| v | (bytes[k + c] as u64) << (8 * c));
                        (x, y, begins) = ((v & 0x3FFFFF) as i32, (v >> 22) as i32, true);
                        k += 6;
                    }
                    7922 => { let s = |k: usize| i16::from_le_bytes([bytes[k], bytes[k + 1]]) as i32; x += s(k); y += s(k + 2); k += 4 }
                    _ => { x += v % 89 - 44; y += v / 89 - 44 }
                }
            }
            each(begins, [x, y]);
        }
    }
    /// Calls with the runs of samples that an outline holds in a part of the lattice: the row, the first column and the one past the last, counted from the
    /// corner of that part.
    pub fn runs(&self, n: u32, x0: i32, y0: i32, w: usize, h: usize, run: impl FnMut(usize, usize, usize)) {
        self.painted(n, Crossings::new(x0, y0, w, h, PARTS), run)
    }
    fn painted(&self, n: u32, mut across: Crossings, run: impl FnMut(usize, usize, usize)) {
        let (mut first, mut last) = ([0; 2], [0; 2]);
        self.points(n, |begins, p| { if begins { across.add(last, first); first = p } else { across.add(last, p) } last = p });
        across.add(last, first);
        across.runs(run);
    }
    pub fn owner(&self, x0: i32, y0: i32, w: usize, h: usize) -> Vec<u32> { self.among(&self.touching(x0, y0, x0 + w as i32, y0 + h as i32), x0, y0, w, h) }
    fn among(&self, some: &[u32], x0: i32, y0: i32, w: usize, h: usize) -> Vec<u32> {
        let mut out = vec![0; w * h];
        for &n in some.iter().rev() { self.runs(n, x0, y0, w, h, |j, a, b| out[j * w + a..j * w + b].fill(n)) }
        out
    }
    /// The lakes whose box touches a patch.
    pub fn about(&self, key: usize) -> &[u32] { &self.who[self.first[key] as usize..self.first[key + 1] as usize] }
    pub fn touching(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<u32> {
        const SIDE: i32 = N as i32 / 256;
        let mut out = Vec::new();
        for key in patches(&[x0, y0, x1 - 1, y1 - 1]) {
            let (x, y) = place(key);
            let within = |b: [i32; 4]| {
                let at = |v: i32, corner: i32| (v - corner * N as i32).clamp(0, N as i32 - 1) >> 8;
                let (across, up) = (at(b[0], x)..=at(b[2], x), at(b[1], y)..=at(b[3], y));
                up.flat_map(move |j| across.clone().map(move |i| (j * SIDE + i) as usize))
            };
            let squares = self.squares[key].get_or_init(|| {
                let mut all = vec![Vec::new(); (SIDE * SIDE) as usize];
                for &n in self.about(key) { for k in within(self.bounds[n as usize]) { all[k].push(n) } }
                all
            });
            let near = |n: &&u32| { let b = &self.bounds[**n as usize]; b[0] < x1 && b[1] < y1 && b[2] > x0 && b[3] > y0 };
            for k in within([x0, y0, x1 - 1, y1 - 1]) { out.extend(squares[k].iter().filter(near)) }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The share of natural ones among the ponds about a latitude and longitude.
    pub fn share(&self, at: [f64; 2]) -> f32 { match self.share[degree(at)] { 255 => 1.0, v => v as f32 / 200.0 } }
    /// Whether an ice sheet lay there within the last 25,000 years. It left ponds wherever it went.
    pub fn ice(&self, at: [f64; 2]) -> bool { self.share[degree(at)] == 255 }
    /// Whether glaciers may have dug a lake at a place so many metres high: a wall of 400 m stands within 6 km, within 35 km the ground rises to the snow line
    /// of the ice age, some 900 m under that of today's glaciers, and the place lies no more than so many metres `under` that line.
    pub fn carved(&self, at: [f64; 2], metres: f32, under: f32) -> bool {
        let block = self.crest_at[degree(at)] as usize;
        if block == 0 { return false }
        let part = |v: f64| ((v.rem_euclid(1.0) * 20.0) as usize).min(19);
        let crest = self.crest[(block - 1) * 400 + part(at[0]) * 20 + part(at[1])] as f32 * 40.0;
        if crest < metres.max(0.0) + 400.0 { return false }
        // The line lies between the middles of square degrees.
        let (y, x) = ((at[0] + 89.5).clamp(0.0, 179.0), at[1] + 179.5);
        let line = |j: f64, i: f64| self.snow[(j as usize).min(179) * 360 + i.rem_euclid(360.0) as usize] as f64;
        let (v, u) = (y.fract(), x.rem_euclid(1.0));
        let snow = (1.0 - v) * ((1.0 - u) * line(y, x) + u * line(y, x + 1.0)) + v * ((1.0 - u) * line(y + 1.0, x) + u * line(y + 1.0, x + 1.0));
        metres as f64 + under as f64 > snow
    }
}

/// Square kilometres from which on a lake has a bed of its own, told at level 8, and samples to one there.
const WIDE: f32 = 20.0;
const COARSE: i32 = 8;
/// Metres from the surface to the bed of a great lake: the first column and row, how wide, and the map.
struct Bed { x0: i32, y0: i32, w: usize, deep: Vec<f32> }
impl Book {
    /// The depths of the listed and great lakes in a patch at level 8. Leave the others to GEBCO and the slopes of their shores.
    pub fn beds(&self, x: i32, y: i32) -> Vec<f32> {
        let n = N / COARSE as usize;
        let (x0, y0, mut out) = (x * n as i32, y * n as i32, vec![0f32; n * n]);
        for &l in self.about(key(x, y)) {
            let deep = match self.sounded.get(&l) {
                Some(&d) => d,
                None if self.area[l as usize] < WIDE || self.floors.contains(&l) => continue,
                None => self.deep.get(l as usize).map_or(0.0, |&d| d as f32 / 10.0),
            };
            if self.made(l) || deep == 0.0 { continue }
            let held = self.beds.lock().unwrap().iter().find(|b| b.0 == l).map(|b| b.1.clone());
            let bed = held.unwrap_or_else(|| {
                let (new, mut all) = (Arc::new(self.bed(l, deep)), self.beds.lock().unwrap());
                all.push_back((l, new.clone()));
                if all.len() > 64 { all.pop_front(); }
                new
            });
            for (k, &d) in bed.deep.iter().enumerate() {
                let (i, j) = (bed.x0 + (k % bed.w) as i32 - x0, bed.y0 + (k / bed.w) as i32 - y0);
                if d > 0.0 && i >= 0 && j >= 0 && i < n as i32 && j < n as i32 { let o = &mut out[j as usize * n + i as usize]; *o = o.max(d) }
            }
        }
        if out.iter().all(|&d| d == 0.0) { return out }
        // Their outlines are not exact.
        let (far, at) = grid::nearest(|k| out[k] > 0.0, n, n);
        far.iter().zip(at).map(|(&d, k)| if d < 81 { out[k as usize] } else { 0.0 }).collect()
    }
    /// The bed of a lake that is so `deep` on average, with broad hills and hollows.
    fn bed(&self, l: u32, deep: f32) -> Bed {
        let b = self.bounds[l as usize].map(|v| v.div_euclid(COARSE));
        let (x0, y0, w, h) = (b[0] - 1, b[1] - 1, (b[2] - b[0] + 3) as usize, (b[3] - b[1] + 3) as usize);
        let mut own = vec![false; w * h];
        self.painted(l, Crossings::new(x0, y0, w, h, PARTS * COARSE), |j, from, to| own[j * w + from..j * w + to].fill(true));
        let size = own.iter().filter(|o| **o).count();
        if size == 0 { return Bed { x0, y0, w, deep: vec![0.0; w * h] } }
        // Small islands stand up out of the floor and do not shape it.
        let (holes, count) = grid::label(|k| !own[k], w, h, false);
        let sizes = grid::sizes(&holes, count);
        let far = grid::depth(|k| own[k], w, h);
        let broad = grid::depth(|k| own[k] || (sizes[holes[k] as usize] as usize) < size / 50, w, h);
        let mut rough = vec![0f32; w * h];
        for wide in [2.0, 4.0, 8.0, 16.0, 32.0] {
            let hills = grid::blurred(&chance(l as u64 * 5 + wide as u64, w * h), w, wide, [grid::Past::Mirror; 2]);
            for (r, v) in rough.iter_mut().zip(hills) { *r += wide as f32 * v }
        }
        let half = grid::median(&mut (0..w * h).filter(|&k| own[k]).map(|k| broad[k]).collect::<Vec<_>>());
        let shape: Vec<f32> = (0..w * h).map(|k| {
            if own[k] { (1.0 - (-broad[k] * (0.5 * rough[k]).exp() / half).exp()) * (1.0 - (-far[k] / 1.5).exp()) } else { 0.0 }
        }).collect();
        let deep = deep * size as f32 / shape.iter().map(|&v| v as f64).sum::<f64>() as f32;
        Bed { x0, y0, w, deep: shape.into_iter().map(|v| deep * v).collect() }
    }
}
/// Numbers by chance, spread as a bell of width 1.
fn chance(seed: u64, count: usize) -> Vec<f32> {
    let mut at = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        at = at.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let v = (at ^ at >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let v = (v ^ v >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((v ^ v >> 31) >> 40) as f32 / (1u32 << 24) as f32
    };
    (0..count).map(|_| (-2.0 * (1.0 - next()).ln()).sqrt() * (std::f32::consts::TAU * next()).cos()).collect()
}

/// The number of the square degree about a latitude and longitude, rows from the south, columns from 180° west.
fn degree(at: [f64; 2]) -> usize { ((at[0] + 90.0) as usize).min(179) * 360 + (at[1] + 180.0).floor().rem_euclid(360.0) as usize }
/// The patches that a box touches, its last samples included.
fn patches(b: &[i32; 4]) -> impl Iterator<Item = usize> + use<> {
    let (n, last) = (N as i32, GRID as i32 - 1);
    let none = b[2] < b[0];
    let [x0, y0, x1, y1] = b.map(|v| v.div_euclid(n).clamp(0, last));
    (y0..if none { y0 } else { y1 + 1 }).flat_map(move |y| (x0..=x1).map(move |x| key(x, y)))
}

/// Where the sides of an outline in quarter samples cross the rows of a part of the lattice, or of a coarser one with `parts` of those steps to a sample.
struct Crossings { x0: i32, y0: i32, w: usize, h: usize, parts: i32, all: Vec<(u32, f32)> }
impl Crossings {
    fn new(x0: i32, y0: i32, w: usize, h: usize, parts: i32) -> Crossings { Crossings { x0, y0, w, h, parts, all: Vec::new() } }
    fn add(&mut self, a: [i32; 2], b: [i32; 2]) {
        let ([x, y], [u, v]) = if a[1] <= b[1] { (a, b) } else { (b, a) };
        let (n, slope) = (self.parts, (u - x) as f32 / (v - y).max(1) as f32);
        let above = |y: i32| (y + n - 1).div_euclid(n);
        let rows = above(y).max(self.y0)..above(v).min(self.y0 + self.h as i32);
        self.all.extend(rows.map(|j| ((j - self.y0) as u32, ((x - n * self.x0) as f32 + (n * j - y) as f32 * slope) / n as f32)))
    }
    fn runs(mut self, mut run: impl FnMut(usize, usize, usize)) {
        self.all.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        for p in self.all.chunks_exact(2) {
            let [a, b] = [p[0].1, p[1].1].map(|x| x.ceil().clamp(0.0, self.w as f32) as usize);
            if a < b { run(p[0].0 as usize, a, b) }
        }
    }
}

/// Samples about a reservoir in which its dam and its streams are looked for, and to a side from which on a lake is treated by itself.
pub const SHORE: usize = 34;
const RIM: i32 = SHORE as i32 + 8;
const GREAT: i32 = 1000;
/// Degrees north from where on pictures tell of all water that the mask lacks.
const COLD: f64 = 50.0;
const INF: f32 = f32::INFINITY;
const NONE: u32 = u32::MAX;
const U: f32 = UNIT as f32;
const METRES: f32 = CELL as f32;

fn code_of(metres: f64) -> f32 { ((metres - FLOOR as f64) * UNIT as f64 + 1.0) as f32 }
/// Steps to the samples beside one in a window `w` wide: its sides first, then its corners. The outermost samples of a window are never part of anything.
fn beside(w: usize) -> [isize; 8] { let w = w as isize; [-1, 1, -w, w, -w - 1, -w + 1, w - 1, w + 1] }
#[inline(always)] fn go(k: u32, s: isize) -> usize { (k as isize + s) as usize }
/// Goes on from some samples, from one of them on, to all beside them that are to be taken, and from those.
fn spread(some: &mut Vec<u32>, from: usize, w: usize, mut take: impl FnMut(u32, usize) -> bool) {
    let (side, mut at) = (beside(w), from);
    while at < some.len() { let k = some[at]; at += 1; for q in side.map(|s| go(k, s)) { if take(k, q) { some.push(q as u32) } } }
}
/// The column and the row of a sample.
fn spot(k: usize, w: usize) -> [i32; 2] { [(k % w) as i32, (k / w) as i32] }
fn away(a: usize, b: [f32; 2], w: usize) -> f32 { ((a % w) as f32 - b[0]).hypot((a / w) as f32 - b[1]) }
fn least<T: Copy>(all: impl Iterator<Item = T>, by: impl Fn(T) -> f32) -> Option<T> {
    let mut best = None;
    for a in all { let v = by(a); if best.is_none_or(|(_, b)| v < b) { best = Some((a, v)) } }
    best.map(|b| b.0)
}
/// The number in the middle, or between the two there.
fn middle(all: &mut [i32]) -> i32 {
    let (n, m) = (all.len(), all.len() / 2);
    let v = *all.select_nth_unstable(m).1;
    if n % 2 == 1 { v } else { (all[..m].iter().max().unwrap() + v).div_euclid(2) }
}

/// The samples of a window about some lake, numbered along their runs in its rows, so that what is worked out for them takes no more room than they do. All
/// about a sample that is worked on are among them.
struct Field { at: Vec<[u16; 2]>, up: Vec<u32>, down: Vec<u32>, first: i32, rows: Vec<u32>, runs: Vec<[u32; 3]> }
impl Field {
    /// All within reach of some samples, which are told in rising order by their numbers in a window `w` wide and `h` high.
    fn about(cells: &[u32], w: usize, h: usize, reach: usize) -> Field {
        let mut own: Vec<[u32; 3]> = Vec::new();  // Row, first column and the one past the last.
        for &k in cells {
            let (x, y) = (k % w as u32, k / w as u32);
            match own.last_mut() { Some(r) if r[0] == y && r[2] == x => r[2] += 1, _ => own.push([y, x, x + 1]) }
        }
        let r = reach as i32;
        let (y0, y1) = ((own[0][0] as i32 - r).max(0), (own[own.len() - 1][0] as i32 + r + 1).min(h as i32));
        let wide: Vec<u32> = (-r..=r).map(|d| ((r * r - d * d) as f32).sqrt() as u32).collect();
        let mut f = Field { at: Vec::with_capacity(cells.len()), up: Vec::new(), down: Vec::new(), first: y0, rows: vec![0], runs: Vec::new() };
        let (mut bits, mut begin) = (vec![0u64; w / 64 + 1], 0);
        for y in y0..y1 {
            while (own[begin][0] as i32) < y - r { begin += 1 }
            let (mut low, mut high) = (bits.len(), 0);
            for s in own[begin..].iter().take_while(|s| s[0] as i32 <= y + r) {
                let c = wide[(s[0] as i32 - y + r) as usize];
                let (a, b) = (s[1].saturating_sub(c) as usize, (s[2] + c).min(w as u32) as usize - 1);
                let (i, j) = (a / 64, b / 64);
                (low, high) = (low.min(i), high.max(j));
                let (head, tail) = (!0u64 << (a % 64), !0u64 >> (63 - b % 64));
                if i == j { bits[i] |= head & tail } else { bits[i] |= head; bits[i + 1..j].fill(!0); bits[j] |= tail }
            }
            let begun = f.runs.len();
            for i in low..=high.min(bits.len() - 1) {
                let mut v = std::mem::take(&mut bits[i]);
                while v != 0 {
                    let a = v.trailing_zeros();
                    let n = (v >> a).trailing_ones();
                    let x = 64 * i as u32 + a;
                    match f.runs[begun..].last_mut() { Some(s) if s[1] == x => s[1] += n, _ => f.runs.push([x, x + n, 0]) }
                    v &= if a + n == 64 { 0 } else { !0 << (a + n) };
                }
            }
            for s in &mut f.runs[begun..] { s[2] = f.at.len() as u32; f.at.extend((s[0]..s[1]).map(|x| [x as u16, y as u16])) }
            f.rows.push(f.runs.len() as u32);
        }
        // The numbers of those above and below, or its own where the field ends.
        (f.up, f.down) = ((0..f.at.len() as u32).collect(), (0..f.at.len() as u32).collect());
        for j in 1..f.rows.len() - 1 {
            let (below, own) = (&f.runs[f.rows[j - 1] as usize..f.rows[j] as usize], &f.runs[f.rows[j] as usize..f.rows[j + 1] as usize]);
            let mut b = 0;
            for s in own {
                while b < below.len() && below[b][1] <= s[0] { b += 1 }
                for t in below[b..].iter().take_while(|t| t[0] < s[1]) { for x in s[0].max(t[0])..s[1].min(t[1]) {
                    let (p, q) = (s[2] + x - s[0], t[2] + x - t[0]);
                    (f.down[p as usize], f.up[q as usize]) = (q, p);
                } }
            }
        }
        f
    }
    fn len(&self) -> usize { self.at.len() }
    #[inline(always)] fn beside(&self, k: usize) -> [usize; 8] {
        let (u, d, last) = (self.up[k] as usize, self.down[k] as usize, self.at.len() - 1);
        [k.max(1) - 1, (k + 1).min(last), d, u, d.max(1) - 1, (d + 1).min(last), u.max(1) - 1, (u + 1).min(last)]
    }
    /// Whether all four samples beside one are here.
    fn whole(&self, k: usize) -> bool {
        let ([x, y], n) = (self.at[k], k as u32);
        k > 0 && k + 1 < self.len() && self.up[k] != n && self.down[k] != n && self.at[k - 1] == [x - 1, y] && self.at[k + 1] == [x + 1, y]
    }
    fn find(&self, x: i32, y: i32) -> Option<usize> {
        let j = y - self.first;
        if j < 0 || j as usize + 1 >= self.rows.len() || x < 0 { return None }
        let row = &self.runs[self.rows[j as usize] as usize..self.rows[j as usize + 1] as usize];
        row.get(row.partition_point(|r| r[1] as i32 <= x)).filter(|r| r[0] as i32 <= x).map(|r| (r[2] as i32 + x - r[0] as i32) as usize)
    }
    /// The numbers here of some samples of the window.
    fn those(&self, cells: &[u32], w: usize) -> Vec<u32> {
        cells.iter().map(|&k| { let [x, y] = spot(k as usize, w); self.find(x, y).unwrap() as u32 }).collect()
    }
    /// The samples up to so many away from a place, to the sides and up and down.
    fn box_of(&self, [x, y]: [i32; 2], r: i32) -> impl Iterator<Item = usize> + '_ {
        ((y - r).max(self.first)..(y + r + 1).min(self.first + self.rows.len() as i32 - 1)).flat_map(move |y| {
            let j = (y - self.first) as usize;
            let row = &self.runs[self.rows[j] as usize..self.rows[j + 1] as usize];
            row[row.partition_point(|s| s[1] as i32 <= x - r)..].iter().map(|s| s.map(|v| v as i32)).take_while(move |s| s[0] <= x + r)
                .flat_map(move |s| ((x - r).max(s[0])..(x + r + 1).min(s[1])).map(move |i| (s[2] + i - s[0]) as usize))
        })
    }
    /// The same about one of them.
    fn square(&self, k: usize, r: i32) -> impl Iterator<Item = usize> + '_ { self.box_of(self.at[k].map(|v| v as i32), r) }
    /// The samples less far than so much from a place.
    fn disc(&self, p: [f32; 2], r: f32) -> impl Iterator<Item = usize> + '_ {
        self.box_of(p.map(|v| v as i32), r as i32 + 1).filter(move |&k| self.away(k, p) < r)
    }
    fn away(&self, k: usize, b: [f32; 2]) -> f32 { let [x, y] = self.at[k]; (x as f32 - b[0]).hypot(y as f32 - b[1]) }
    fn apart(&self, a: usize, b: usize) -> f32 { let [x, y] = self.at[b]; self.away(a, [x as f32, y as f32]) }
    /// What a raster as wide as the window has for these samples.
    fn of<T: Copy>(&self, a: &[T], w: usize) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len());
        for (j, r) in self.rows.windows(2).enumerate() {
            let row = (self.first as usize + j) * w;
            for s in &self.runs[r[0] as usize..r[1] as usize] { out.extend_from_slice(&a[row + s[0] as usize..row + s[1] as usize]) }
        }
        out
    }
    fn number(&self, k: usize, w: usize) -> usize { let [x, y] = self.at[k]; y as usize * w + x as usize }

    /// Of each sample within `SHORE` of some the nearest of these, and how far it is; elsewhere `INF`.
    fn around(&self, some: &[bool]) -> (Vec<u32>, Vec<f32>) {
        const R: usize = SHORE;
        let n = self.len();
        // How far up or down the nearest one in the column is, and which.
        let (mut far, mut which) = (vec![255u8; n], vec![NONE; n]);
        for k in 0..n {
            let d = self.down[k] as usize;
            if some[k] { (far[k], which[k]) = (0, k as u32) } else if far[d] < 254 { (far[k], which[k]) = (far[d] + 1, which[d]) }
        }
        for k in (0..n).rev() { let u = self.up[k] as usize; if far[u] < 254 && far[u] + 1 < far[k] { (far[k], which[k]) = (far[u] + 1, which[u]) } }
        let (mut near, mut off) = (vec![NONE; n], vec![INF; n]);
        let (mut packed, mut best) = (Vec::new(), Vec::new());
        for s in &self.runs {
            let (a, w) = (s[2] as usize, (s[1] - s[0]) as usize);
            packed.clear();
            packed.resize(w + 2 * R, NONE >> 1);
            for (p, &d) in packed[R..].iter_mut().zip(&far[a..a + w]) { if d as usize <= R { *p = (d as u32 * d as u32) << 8 } }
            best.clear();
            best.resize(w, NONE);
            for d in 0..=2 * R {
                let by = ((d as i32 - R as i32).pow(2) as u32) << 8 | d as u32;
                for (b, p) in best.iter_mut().zip(&packed[d..]) { *b = (*b).min(p + by) }
            }
            for (k, b) in (a..).zip(&best) { if b >> 8 <= (R * R) as u32 { (off[k], near[k]) = (((b >> 8) as f32).sqrt(), which[k + (b & 255) as usize - R]) } }
        }
        (near, off)
    }
    /// The nearest of some samples to each of a region, going only through that, and how far it is.
    fn through(&self, from: &[u32], region: &[bool]) -> (Vec<u32>, Vec<f32>) {
        let (mut near, mut far) = (vec![NONE; self.len()], vec![NONE; self.len()]);
        for &k in from { near[k as usize] = k; far[k as usize] = 0 }
        // By the squares of the distances, one after the other.
        let (mut rings, mut d) = (vec![from.to_vec()], 0);
        while d < rings.len() {
            let mut at = 0;
            while at < rings[d].len() {
                let k = rings[d][at] as usize;
                at += 1;
                let s = near[k];
                let [x, y] = self.at[s as usize].map(|v| v as i32);
                for q in self.beside(k) { if region[q] {
                    let p = self.at[q].map(|v| v as i32);
                    let e = ((p[0] - x).pow(2) + (p[1] - y).pow(2)) as u32;
                    if e < far[q] {
                        (near[q], far[q]) = (s, e);
                        let ring = d.max(e as usize);
                        if ring >= rings.len() { rings.resize(ring + 1, Vec::new()) }
                        rings[ring].push(q as u32);
                    }
                } }
            }
            rings[d] = Vec::new();
            d += 1;
        }
        (near, far.into_iter().map(|d| if d == NONE { INF } else { (d as f32).sqrt() }).collect())
    }
    /// Those of some samples that hang together with one of them, in rising order.
    fn part(&self, with: usize, some: impl Fn(usize) -> bool) -> Vec<u32> {
        let (mut rows, mut all, mut first) = (vec![0], Vec::new(), Vec::new());
        for r in self.rows.windows(2) {
            for s in &self.runs[r[0] as usize..r[1] as usize] {
                let mut begun = false;
                for x in s[0]..s[1] {
                    let k = s[2] + x - s[0];
                    let is = some(k as usize);
                    if is && !begun { all.push([x, x, 0]); first.push(k) }
                    if is { all.last_mut().unwrap()[1] = x + 1 }
                    begun = is;
                }
            }
            rows.push(all.len() as u32);
        }
        let runs = grid::Runs::joined(rows, all, true);
        let own = runs.all[first.partition_point(|&k| k as usize <= with) - 1][2];
        runs.all.iter().zip(first).filter(|r| r.0[2] == own).flat_map(|(r, k)| k..k + r[1] - r[0]).collect()
    }
    /// Lets what lies on some samples run on to the ones that they lead `to`, all the way down.
    fn gathered(&self, cells: &[u32], to: &[u32], flow: &mut [f32]) {
        let mut left = vec![0u8; self.len()];
        for &k in cells { if to[k as usize] != NONE { left[to[k as usize] as usize] += 1 } }
        let first: Vec<u32> = cells.iter().copied().filter(|&k| left[k as usize] == 0).collect();
        for k in first {
            let mut k = k as usize;
            while to[k] != NONE {
                let t = to[k] as usize;
                flow[t] += flow[k];
                left[t] -= 1;
                if left[t] > 0 { break }
                k = t;
            }
        }
    }
    /// The cheapest way from a sample to all others with a cost, which are in the region or beside it: which sample comes before each, and how far each is.
    fn ways(&self, start: usize, cost: &[f32]) -> (Vec<u32>, Vec<f32>) {
        let n = self.len();
        let (mut come, mut long, mut spent) = (vec![NONE; n], vec![INF; n], vec![INF; n]);
        let mut todo = BinaryHeap::from([Reverse(start as u64)]);
        (spent[start], come[start], long[start]) = (0.0, start as u32, 0.0);
        while let Some(Reverse(v)) = todo.pop() {
            let (d, k) = (f32::from_bits((v >> 32) as u32), v as u32 as usize);
            if d > spent[k] { continue }
            for (i, q) in self.beside(k).into_iter().enumerate() {
                let step = if i < 4 { 1.0 } else { std::f32::consts::SQRT_2 };
                let e = d + step * (cost[k] + cost[q]) / 2.0;
                if e < spent[q] { (spent[q], come[q], long[q]) = (e, k as u32, long[k] + step); todo.push(Reverse((e.to_bits() as u64) << 32 | q as u64)) }
            }
        }
        (come, long)
    }
    /// The samples just outside a region.
    fn border(&self, cells: &[u32], region: &[bool]) -> Vec<u32> {
        let (mut seen, mut out) = (vec![false; self.len()], Vec::new());
        for &k in cells { for q in self.beside(k as usize) { if !region[q] && !seen[q] { seen[q] = true; out.push(q as u32) } } }
        out
    }
    /// Lets a field ease between its fixed samples, as a stretched skin does: by squares of 16 samples, each four times in a round, and those in and beside
    /// which nothing moves any more rest.
    fn settled(&self, field: &mut [f32], cells: &[u32], free: impl Fn(usize) -> bool, region: impl Fn(usize) -> bool, rounds: usize) {
        let most = self.runs.iter().map(|r| r[1]).max().unwrap_or(0) as usize;
        let wide = most / 16 + 1;
        let square = |k: u32| { let [x, y] = self.at[k as usize]; ((y as i32 - self.first) as usize >> 4) * wide + (x >> 4) as usize };
        let mut begin = vec![0u32; (self.rows.len() / 16 + 1) * wide + 1];
        // The four beside it, itself in place of any outside the region, and by how much it follows them.
        let some: Vec<([u32; 5], f32)> = cells.iter().filter(|&&k| free(k as usize)).filter_map(|&k| {
            let near: [usize; 4] = self.beside(k as usize)[..4].try_into().unwrap();
            let count = near.iter().filter(|&&q| region(q)).count();
            (count > 0).then(|| { let [a, b, c, d] = near.map(|q| if region(q) { q as u32 } else { k }); ([k, a, b, c, d], 1.7 / count as f32) })
        }).collect();
        for c in &some { begin[square(c.0[0]) + 1] += 1 }
        for b in 1..begin.len() { begin[b] += begin[b - 1] }
        let mut at = begin.clone();
        let mut sorted = vec![([0; 5], 0.0); some.len()];
        for c in &some { let b = &mut at[square(c.0[0])]; sorted[*b as usize] = *c; *b += 1 }
        drop(some);
        let full: Vec<u32> = (0..begin.len() as u32 - 1).filter(|&b| begin[b as usize] < begin[b as usize + 1]).collect();
        let mut awake = vec![1u8; begin.len()];
        for round in 1..=rounds as u8 {
            let mut any = false;
            for b in full.iter().map(|&b| b as usize) {
                if awake[b] < round { continue }
                let mut most = 0f32;
                for _ in 0..4 {
                    most = 0.0;
                    for &([k, p, q, r, s], share) in &sorted[begin[b] as usize..begin[b + 1] as usize] {
                        let v = field[k as usize];
                        let by = share * (field[p as usize] + field[q as usize] + field[r as usize] + field[s as usize] - 4.0 * v);
                        field[k as usize] = v + by;
                        most = most.max(by.abs());
                    }
                }
                if most <= 0.1 { continue }
                any = true;
                for q in [b, b.saturating_sub(1), b + 1, b.saturating_sub(wide), (b + wide).min(begin.len() - 1)] { awake[q] = round + 1 }
            }
            if !any { break }
        }
    }
    fn softened(&self, value: &mut [f32], cells: &[u32], region: impl Fn(usize) -> bool) {
        let new: Vec<f32> = cells.iter().map(|&k| {
            let (sum, count) = self.beside(k as usize)[..4].iter().filter(|&&q| region(q)).fold((0.0, 0), |(s, n), &q| (s + value[q], n + 1));
            if count > 0 { 0.6 * value[k as usize] + 0.4 * sum / count as f32 } else { value[k as usize] }
        }).collect();
        for (&k, v) in cells.iter().zip(new) { value[k as usize] = v }
    }
}
/// The places from one to another.
fn straight([x, y]: [i32; 2], [u, v]: [i32; 2]) -> impl Iterator<Item = [i32; 2]> {
    let steps = (u - x).abs().max((v - y).abs()).max(1);
    (0..=steps).map(move |s| { let at = |a: i32, b: i32| (a as f32 + ((b - a) * s) as f32 / steps as f32).round() as i32; [at(x, u), at(y, v)] })
}
/// Good to a thousandth, for many at once.
#[inline(always)] fn sine(x: f32) -> f32 {
    let t = x * std::f32::consts::FRAC_1_PI * 0.5;
    let t = t - (t + 0.5).floor();
    let y = 8.0 * t - 16.0 * t * t.abs();
    0.225 * (y * y.abs() - y) + y
}
/// Hills and hollows between -1.5 and 1.5, some fifteen samples apart.
#[inline(always)] fn waves(x: f32, y: f32) -> f32 {
    let broad = sine(0.21 * x + 1.7 * sine(0.13 * y)) * sine(0.19 * y + 1.3 * sine(0.11 * x));
    broad + 0.5 * sine(0.47 * x + 1.9 * sine(0.31 * y)) * sine(0.43 * y + 1.7 * sine(0.29 * x))
}

/// Samples piece after piece, and where each of these begins, with one more entry at the end.
#[derive(Clone, Debug)] pub struct Pieces { pub all: Vec<u32>, pub begin: Vec<usize> }
impl Pieces { pub fn each(&self) -> impl Iterator<Item = &[u32]> { self.begin.windows(2).map(|b| &self.all[b[0]..b[1]]) } }
/// Parts some samples into pieces that hang together, by their corners too, and marks them with 1 in `taken`.
pub fn pieces(cells: &[u32], w: usize, taken: &mut [u8]) -> Pieces {
    let (mut out, mut begin) = (Vec::with_capacity(cells.len()), vec![0]);
    for &k in cells { taken[k as usize] = 2 }
    for &k in cells {
        if taken[k as usize] != 2 { continue }
        taken[k as usize] = 1;
        out.push(k);
        spread(&mut out, begin[begin.len() - 1], w, |_, q| { let new = taken[q] == 2; if new { taken[q] = 1 } new });
        begin.push(out.len());
    }
    Pieces { all: out, begin }
}

/// Lays the ground of a pond or a canal, and of its dikes, evenly between what stands around: calls with each sample and its height. The samples come in rising
/// order.
fn mended(z: impl Fn(usize) -> f32, cells: &[u32], w: usize, h: usize, mut each: impl FnMut(usize, f32)) {
    let f = Field::about(cells, w, h, 5);
    let mut region = vec![false; f.len()];
    let own = f.those(cells, w);
    for &k in &own { region[k as usize] = true }
    for k in f.border(&own, &region) { region[k as usize] = true }
    let cells: Vec<u32> = (0..f.len() as u32).filter(|&k| region[k as usize]).collect();
    let rim = f.border(&cells, &region);
    let (shore, _) = f.through(&rim, &region);
    let (mut top, mut both) = (vec![0.0; f.len()], region.clone());
    for &k in &rim { top[k as usize] = z(f.number(k as usize, w)); both[k as usize] = true }
    for &k in &cells { let k = k as usize; top[k] = match shore[k] { NONE => z(f.number(k, w)), s => z(f.number(s as usize, w)) } }
    f.settled(&mut top, &cells, |_| true, |q| both[q], 10);
    for &k in &cells { each(f.number(k as usize, w), top[k as usize]) }
}
/// The same for a mask, as a raster that is `INF` elsewhere.
pub fn mend(z: &[f32], lake: &[bool], w: usize) -> Vec<f32> {
    let (mut out, h) = (vec![INF; z.len()], z.len() / w);
    let cells: Vec<u32> = (3 * w..(h.max(3) - 3) * w).filter(|&k| lake[k] && k % w > 2 && k % w + 3 < w).map(|k| k as u32).collect();
    if !cells.is_empty() { mended(|k| z[k], &cells, w, h, |k, v| out[k] = v) }
    out
}
/// Of a lake the share of some mean depth that lies under each of its samples, more the farther they are from the shore.
fn bowl(cells: &[u32], w: usize, h: usize) -> Vec<f32> {
    let f = Field::about(cells, w, h, 4);
    let mut lake = vec![false; f.len()];
    let own = f.those(cells, w);
    for &k in &own { lake[k as usize] = true }
    let (_, far) = f.through(&f.border(&own, &lake), &lake);
    let half = grid::median(&mut own.iter().map(|&k| far[k as usize]).collect::<Vec<_>>());
    let shape: Vec<f32> = own.iter().map(|&k| 1.0 - (-far[k as usize] / half).exp()).collect();
    let mean = shape.iter().map(|&v| v as f64).sum::<f64>() as f32 / own.len() as f32;
    shape.into_iter().map(|v| v / mean).collect()
}

/// A reservoir, or a piece of one, in its field: its height and kinds, the lake itself, and the window's height at any place, or `INF` beyond that.
struct Lake<'a> { f: &'a Field, z: Vec<f32>, kind: Vec<u8>, lake: Vec<bool>, cells: Vec<u32>, beyond: &'a dyn Fn(i32, i32) -> f32 }
/// What is told of its dam: where that stands in the window, whether the piece behind it is the main one, all that was the reservoir's, the places of other
/// dams of the river, the ground before it or nothing, the river at some places with its level, and where the window begins.
struct Dam<'a> { at: [f32; 2], fact: &'a Fact, main: bool, mine: Vec<bool>, others: &'a [[f32; 2]], before: Vec<f32>, known: &'a [[f32; 3]], corner: [i32; 2] }
#[derive(PartialEq)] enum State { Bare, Closed, Open }

impl Lake<'_> {
    fn water(&self, k: usize) -> bool { self.kind[k] != LAND }
    /// Whether a way leads from a sample off the land about the lake without climbing higher than so much, or `many` samples of water lie on such ways.
    fn leaves(&self, k: usize, off: &[f32], climb: f32, mut many: usize) -> bool {
        let (most, mut todo, mut seen) = (self.z[k] + climb, vec![k as u32], HashSet::from([k as u32]));
        while let Some(k) = todo.pop() {
            many -= self.water(k as usize) as usize;
            if off[k as usize] > SHORE as f32 - 1.5 || many == 0 { return true }
            for q in self.f.beside(k as usize) { if off[q] > 0.0 && off[q] < INF && self.z[q] <= most && seen.insert(q as u32) { todo.push(q as u32) } }
        }
        false
    }
    /// The water below a dam, or the lowest ground if that lies far lower than a little water, looked for the farther out the deeper it lies. A `great` river
    /// must show at the dam, or else it is looked for all around: it may have stood as high on both sides when the radar flew.
    fn foot(&self, band: &[u32], off: &[f32], level: f32, high: [f32; 2], dam: [f32; 2], great: bool) -> Option<usize> {
        struct Spot { k: usize, far: f32, deep: f32, off: f32, water: bool, below: bool, pond: bool }
        let z = &self.z;
        let spot = |k: usize| {
            let (far, deep, water) = (self.f.away(k, dam), (level - z[k]) / U, self.water(k));
            Spot { k, far, deep, off: off[k], water, below: deep > if water && great { 1.0 } else { 2.0 } && deep <= high[1], pond: false }
        };
        // Those about the dam. The others are looked at only if none of these will do.
        let dam = if dam[0].is_nan() { None } else { Some(dam) };
        let beside = dam.into_iter().flat_map(|d| self.f.disc(d, 40.0)).filter(|&k| off[k] < INF && !self.lake[k]);
        let mut close: Vec<Spot> = beside.map(spot).filter(|s| s.water || s.deep > 6.0 || !great).collect();
        // Small waters beside a great one are ponds.
        let mut wet: HashMap<usize, usize> = close.iter().filter(|s| s.water && s.below).map(|s| (s.k, 0)).collect();
        if wet.len() >= 30 {
            let mut sizes = vec![0];
            for first in wet.keys().copied().collect::<Vec<_>>() {
                if wet[&first] > 0 { continue }
                let (own, mut todo, mut size) = (sizes.len(), vec![first], 0);
                wet.insert(first, own);
                while let Some(k) = todo.pop() { size += 1; for q in self.f.beside(k) { if let Some(v @ 0) = wet.get_mut(&q) { *v = own; todo.push(q) } } }
                sizes.push(size);
            }
            if sizes.iter().any(|&s| s >= 30) { for s in &mut close { s.pond = wet.get(&s.k).is_some_and(|&p| sizes[p] < 30) } }
        }
        let mut all: Option<Vec<Spot>> = None;
        let mut reach = 5.0 + 3.0 * U * high[0] / METRES + least(close.iter(), |s| s.far).map_or(0.0, |s| s.off);
        let mut toe = None;
        for _ in 0..8 {
            let hinted = close.iter().any(|s| s.off <= reach && s.below);
            let some = if hinted { &close } else { all.get_or_insert_with(|| band.iter().map(|&k| spot(k as usize)).filter(|s| s.below).collect()) };
            let fit: Vec<&Spot> = some.iter().filter(|s| s.off <= reach && s.below).collect();
            if fit.is_empty() { return None }
            let way = |s: &Spot| if hinted { s.far } else { s.off };
            let lowest = |some: &mut dyn Iterator<Item = &&Spot>, by: f32| least(some, |s| z[s.k] + by * way(s)).map(|s| s.k);
            let deep = fit.iter().any(|s| s.deep >= high[0]);
            let mut on = lowest(&mut fit.iter().filter(|s| !deep || s.deep >= high[0]), 4.0).unwrap();
            let mut wet: Vec<&Spot> = fit.iter().copied().filter(|s| s.water && !s.pond).collect();
            if let Some(mut drop) = lowest(&mut wet.iter(), 1.0) {
                // Water that lies far lower than most of it is in a pit, and so is a little beside a great river, as they dig it where they build.
                if !self.leaves(drop, off, 0.3 * (level - z[drop]), usize::MAX) || great && !self.leaves(drop, off, 8.0, 30) {
                    let mean = grid::median(&mut wet.iter().map(|s| z[s.k]).collect::<Vec<_>>()) - 8.0;
                    wet.retain(|s| z[s.k] >= mean);
                    drop = lowest(&mut wet.iter(), 1.0).unwrap();
                }
                let (fall, most) = (level - z[drop], level - z[on]);
                // Much water is the river's, unless this is small and runs far lower, as such a dam asks for.
                let river = wet.len() > 30 && (great || fall >= U * high[0] || most < 2.0 * fall || !self.leaves(on, off, 0.3 * most, usize::MAX));
                if river || fall > (0.7 * most).max(U * high[0]) { on = drop }
            }
            toe = Some(on);
            let more = ((200.0 + 3.0 * (level - z[on])) / METRES).min(SHORE as f32);
            if more <= reach + 0.5 { break }
            reach = more;
        }
        toe
    }
    /// The ground under a dam: under what stands narrow and high between the emptied lake and the ground below it, by samples.
    fn ridge(&self, low: f32, top: f32, gate: usize, reach: i32, r: i32, least: f32) -> Vec<(usize, f32)> {
        let (side, [x, y]) = ((2 * (reach + r) + 1) as usize, self.f.at[gate].map(|v| v as i32 - reach - r));
        let mut own = vec![NONE; side * side];
        let mut a: Vec<f32> = (0..side * side).map(|k| {
            let (i, j) = (x + (k % side) as i32, y + (k / side) as i32);
            match self.f.find(i, j) { Some(q) => { own[k] = q as u32; if self.lake[q] { low } else { self.z[q] } } None => (self.beyond)(i, j) }
        }).collect();
        let first = a.clone();
        // The lowest within a disc and then the highest, row by row of it.
        let spans: Vec<(i32, usize)> = (-r..=r).map(|b| (b, (((r as f32 + 0.5).powi(2) - (b * b) as f32).sqrt()) as usize)).collect();
        for sign in [1.0, -1.0] {
            let mut out = vec![INF; a.len()];
            for v in &mut a { *v = if *v == INF { INF } else { *v * sign } }
            let (mut run, mut wide) = (a.clone(), 0);
            // From the widest rows of the disc's rim to its middle, each at least as wide as the last.
            let mut order = spans.clone();
            order.sort_by_key(|s| s.1);
            for (b, c) in order {
                let lower = |to: &mut [f32], from: &[f32]| for (o, v) in to.iter_mut().zip(from) { *o = o.min(*v) };
                while wide < c {
                    wide += 1;
                    for (to, from) in run.chunks_exact_mut(side).zip(a.chunks_exact(side)) { lower(to, &from[wide..]); lower(&mut to[wide..], from) }
                }
                for j in 0.max(-b)..side as i32 - b.max(0) { lower(&mut out[j as usize * side..][..side], &run[(j + b) as usize * side..][..side]) }
            }
            a = out.into_iter().map(|v| if v == INF { INF } else { v * sign }).collect();
        }
        let stands = |&k: &usize| own[k] != NONE && !self.lake[own[k] as usize] && first[k] - a[k] > least && first[k] < top;
        (0..a.len()).filter(stands).map(|k| (own[k] as usize, a[k])).filter(|t| self.f.apart(t.0, gate) <= reach as f32).collect()
    }
    /// The bed of the river and of each long arm: from its end it falls evenly to the first bed that it meets, by the places whose level is known, or as the
    /// ground of before lets it. And how wide water runs in each: as `wide` tells of the ends, and for the river `last` of its mouth.
    fn channels(&self, ends: &[u32], wide: &[f32], last: f32, toe: usize, region: &[bool], [long, half, before]: [&[f32]; 3], come: &[u32],
                known: &[[f32; 3]]) -> (Vec<f32>, HashMap<u32, f32>) {
        let (z, f) = (&self.z, self.f);
        let (mut tree, mut bed, mut broad) = (vec![f32::NAN; f.len()], vec![f32::NAN; f.len()], HashMap::new());
        tree[toe] = z[toe];
        bed[toe] = z[toe];
        for (number, &s) in ends.iter().enumerate() {
            let (mut way, mut k, s) = (vec![s as usize], s as usize, s as usize);
            while tree[k].is_nan() { k = come[k] as usize; way.push(k) }
            if number > 0 && wide[number] == 0.0 && (!before.is_empty() || long[s] - long[k] < 2.0 * half[k] + 6.0) { continue }
            way.reverse();
            // The radar smears dams and banks over the water beside them, so the river begins as high as the lower part of that about its source.
            let near = || f.square(s, 10).filter(|&q| self.lake[q]).map(|q| z[q]).collect::<Vec<_>>();
            let start = if number > 0 { z[s] } else { grid::percentile(&mut near(), 25.0) };
            let (n, low, mut top) = (way.len(), tree[k], start.max(tree[k]));
            let mut line = vec![(long[k], low)];
            if number == 0 { for p in known { line.push((long[least(way.iter().copied(), |q| f.away(q, [p[0], p[1]])).unwrap()], p[2])) } }
            line.push((long[s], top));
            for &q in &way[1..] {
                let p = line.partition_point(|p| p.0 < long[q]).clamp(1, line.len() - 1);
                let ((a, u), (b, v)) = (line[p - 1], line[p]);
                tree[q] = if b > a { u + (v - u) * ((long[q] - a) / (b - a)).clamp(0.0, 1.0) } else { v };
            }
            if !before.is_empty() {
                // Without a step at the end.
                let more = (top - before[s]).max(0.0);
                for &q in way[1..].iter().rev() { top = top.min(before[q]); tree[q] = top.max(low) + (more - (long[s] - long[q]) / 4.0).max(0.0) }
            }
            for i in 0..n {
                // Without the corners of the lattice.
                let r = i.min(n - 1 - i).min(4);
                let (x, y) = way[i - r..=i + r].iter().map(|&q| f.at[q]).fold((0, 0), |(x, y), q| (x + q[0] as u32, y + q[1] as u32));
                let mean = |v: u32| (v as f32 / (2 * r + 1) as f32).round() as i32;
                let q = f.find(mean(x), mean(y)).filter(|&q| region[q]).unwrap_or(way[i]);
                if !(bed[q] <= tree[way[i]]) { bed[q] = tree[way[i]] }
                let own = if number > 0 { wide[number] } else { last + (wide[0] - last) * long[way[i]] / long[s] };
                if own > 0.0 { let b = broad.entry(q as u32).or_insert(0f32); *b = b.max(own) }
            }
        }
        (bed, broad)
    }
    /// The farthest place at each end of a lake where water comes in, how many samples wide the rivers are that do and stand higher than the lake, and how wide
    /// the next piece of the same reservoir is, or 0.
    fn comings(&self, ends: &[u32], band: &[u32], near: &[u32], mine: &[bool], level: f32, long: &[f32]) -> (Vec<u32>, Vec<f32>, Vec<f32>) {
        let (mut count, mut tips, mut wide) = (BTreeMap::<u32, [u32; 2]>::new(), ends.to_vec(), [vec![0f32; ends.len()], vec![0f32; ends.len()]]);
        for k in band.iter().map(|&k| k as usize) {
            let river = self.kind[k] == RIVER && self.z[k] > level + 2.0;
            if river || mine[k] && self.kind[k] >= LAKE && (self.z[k] - level).abs() <= 4.0 { count.entry(near[k]).or_default()[!river as usize] += 1 }
        }
        for (k, c) in count {
            let i = least(0..ends.len(), |i| self.f.apart(ends[i] as usize, k as usize)).unwrap();
            if self.f.apart(ends[i] as usize, k as usize) < 20.0 && long[k as usize] < INF {
                for b in 0..2 { wide[b][i] += c[b] as f32 / SHORE as f32 }
                if c[0] + c[1] >= 5 && (tips[i] == ends[i] || long[k as usize] > long[tips[i] as usize]) { tips[i] = k }
            }
        }
        let [rivers, rest] = wide.map(|a| a.into_iter().map(|v| if v > 0.7 { v } else { 0.0 }).collect());
        (tips, rivers, rest)
    }
    /// Gives a reservoir its valley back, or a piece of one: the ground in `value` where it changes, and in `river` where water runs wide. `Closed` where no
    /// lower ground lies around, and `Open` where the water comes down to that without a step, as before the dam was closed.
    fn carve(&mut self, mut d: Dam, value: &mut [f32], river: &mut [bool]) -> State {
        let (f, n, fact) = (self.f, self.f.len(), d.fact);
        let level = grid::median(&mut self.cells.iter().map(|&k| self.z[k as usize]).collect::<Vec<_>>());
        let (near, off) = f.around(&self.lake);
        let band: Vec<u32> = (0..n).filter(|&k| off[k] < INF && !self.lake[k]).map(|k| k as u32).collect();
        let Some(toe) = self.foot(&band, &off, level, fact.high, d.at, 7.2 * fact.flow.sqrt() >= 100.0) else { return State::Closed };
        let (low, gate) = (self.z[toe], near[toe] as usize);
        let head = level - low;
        let even = self.cells.iter().filter(|&&k| (self.z[k as usize] - level).abs() <= 4.0).count() as f32 / self.cells.len() as f32;
        let by_gate = |r: f32| f.square(gate, r as i32).filter(move |&k| f.apart(k, gate) < r);
        if by_gate(12.0).filter(|&k| self.lake[k]).map(|k| self.z[k]).fold(0.0, f32::max) - low < head / 4.0 && even < 0.5 { return State::Open }
        if !d.before.is_empty() {
            let mut some: Vec<f32> = by_gate(20.0).filter(|&k| self.lake[k]).map(|k| d.before[k]).collect();
            let (floor, more) = (grid::percentile(&mut some, 10.0), grid::percentile(&mut some, 40.0));
            // The lake was there before, or a pool, level and high over the foot of the dam.
            if floor > level - 0.4 * head || more - floor < 3.5 * U && floor > low + (8.0 * U).max(0.15 * head) { d.before.clear() }
        }
        let mut before = d.before;
        // Lower ground beside the river that no way leads out of is a pit dug for the dam.
        let mut pit = Vec::new();
        if self.water(toe) {
            let mut seen = HashMap::<usize, bool>::new();
            for first in by_gate(SHORE as f32) {
                if self.z[first] >= low - 8.0 || seen.contains_key(&first) { continue }
                let (mut own, mut at, mut open) = (vec![first], 0, false);
                seen.insert(first, true);
                while at < own.len() && !open {
                    let k = own[at];
                    at += 1;
                    for q in f.beside(k) {
                        if self.z[q] >= low - 8.0 { continue }
                        match seen.get(&q) { Some(s) => open |= !s, None => { open |= f.apart(q, gate) >= SHORE as f32; seen.insert(q, true); own.push(q) } }
                    }
                }
                if open { for k in own { seen.insert(k, false); } } else { pit.extend(own) }
            }
            for &k in &pit { self.z[k] = low }
        }
        let reach = (0.6 * if fact.length > 0.0 { fact.length } else { 6.0 * head } / METRES).clamp(8.0, 80.0);
        let thick = ((1.5 * head + 200.0).min(1300.0) / 2.0 / METRES) as i32 + 1;  // Half of six times its height and what the radar smears.
        let crest = (level + 60.0 + head / 3.0).min((low + U * fact.high[1]).max(level + 40.0));
        let under = self.ridge(low, crest, gate, if self.cells.len() > 5000 { 80 } else { reach as i32 }, thick, (0.3 * head).max(8.0));
        let mut wall: HashSet<usize> = under.iter().map(|u| u.0).filter(|&k| off[k] < INF && self.z[k] > low).collect();
        if !before.is_empty() {
            // Pits and what stood of the dam are no ground.
            for k in 0..n { before[k] = before[k].max(low).min(self.z[k]) }
            for &(k, v) in &under { before[k] = before[k].min(v) }
            let built = |&k: &usize| off[k] < INF && !self.lake[k] && !self.water(k) && before[k] < self.z[k] - (head / 4.0).max(32.0) && self.z[k] < crest;
            wall.extend(by_gate(40.0).filter(built));
        }
        // The dam lies on the way down, and wherever high and low water are close, but no farther than it is long.
        let place = |k: usize| f.at[k].map(|v| v as i32);
        let mut todo: Vec<usize> = straight(place(gate), place(toe)).filter_map(|[x, y]| f.find(x, y)).collect();
        let far: Vec<usize> = wall.iter().copied().filter(|&k| {
            let (mut up, mut down) = (false, false);
            for q in f.square(k, 6) { if self.water(q) { if self.z[q] > level - head / 2.0 { up = true } else { down = true } } }
            if up && down { todo.push(k) }
            !(up && down) && f.apart(k, gate) > reach
        }).collect();
        for k in far { wall.remove(&k); }
        let mut region = self.lake.clone();
        let mut more = Vec::new();
        for k in todo.clone() { if wall.remove(&k) { region[k] = true; more.push(k as u32) } }
        while let Some(k) = todo.pop() {
            if off[k] < INF { for q in f.beside(k) { if wall.remove(&q) { region[q] = true; more.push(q as u32); todo.push(q) } } }
        }
        let mut cells = [&self.cells[..], &more].concat();
        if !more.is_empty() { cells.sort_unstable() }
        let rim = f.border(&cells, &region);
        let (shore, ds) = f.through(&rim, &region);

        // The river seeks the middle of the lake, or the lowest ground of before.
        let mut cost = vec![INF; n];
        let wavy = |by: f32| {
            let at: Vec<[f32; 2]> = cells.iter().map(|&k| [0, 1].map(|c| by * (f.at[k as usize][c] as i32 + d.corner[c]) as f32)).collect();
            at.iter().map(|p| waves(p[0], p[1])).collect::<Vec<f32>>()
        };
        if before.is_empty() {
            // About e to the power of 1.2 waves.
            let fourth = |v: f32| v * v * v * v;
            let some: Vec<f32> = wavy(1.0).iter().map(|w| fourth(fourth(fourth(1.0 + w * (1.2 / 64.0))))).collect();
            for (&k, v) in cells.iter().zip(some) { cost[k as usize] = v / (ds[k as usize] + 0.5).powi(2) }
        } else { for k in cells.iter().map(|&k| k as usize) { cost[k] = (1.0 + 12.0 * (before[k] - low).max(0.0) / head).powi(2) } }
        for k in f.square(toe, 40).filter(|&k| f.apart(k, toe) < 40.0) {
            let below = off[k] < INF && !region[k] && self.z[k] < crest && !(self.water(k) && self.z[k] > level - 8.0);
            if below || k == toe { cost[k] = 2.0 + 80.0 * ((self.z[k] - low) / head).max(0.0) }
        }
        let (come, long) = f.ways(toe, &cost);
        drop(cost);

        // The land around the lake, but no islands, and how much of it drains to each sample.
        let (mut land, mut rain) = (vec![false; n], vec![0f32; n]);
        let (around, mut to) = (f.part(toe, |k| off[k] < INF && !self.lake[k]), vec![NONE; n]);
        for &k in &around {
            let k = k as usize;
            land[k] = true;
            if region[k] { continue }
            let (mut best, mut on) = (self.z[k], NONE);
            for q in f.beside(k) { if self.z[q] < best || region[q] && self.z[q] <= best { best = self.z[q]; on = q as u32 } }
            (rain[k], to[k]) = (1.0, on);
        }
        f.gathered(&around, &to, &mut rain);
        drop((around, to));
        // The arms end where no way goes on.
        let ashore = |k: usize| ds[k] > 2.5 || shore[k] != NONE && land[shore[k] as usize];
        let mut ends: Vec<u32> = cells.iter().copied().filter(|&k| {
            let k = k as usize;
            let beyond = |q: usize| region[q] && long[q] < INF && (long[q] > long[k] || long[q] == long[k] && q > k) && ashore(q);
            self.lake[k] && long[k] < INF && ds[k] <= 2.5 && ashore(k) && !f.square(k, 5).any(beyond)
        }).collect();
        if ends.is_empty() { return State::Closed }
        ends.sort_by(|&a, &b| long[b as usize].total_cmp(&long[a as usize]));
        // The river itself comes from the farthest end where one does that is at least half as wide as its flow asks for, or from the farthest of all in the
        // main piece. But it comes through the next piece of the reservoir too.
        let (tips, rivers, rest) = self.comings(&ends, &band, &near, &d.mine, level, &long);
        drop(near);
        for (i, e) in ends.iter_mut().enumerate() { if rivers[i] + rest[i] > 0.0 { *e = tips[i] } }
        let usual = 7.2 * fact.flow.sqrt() / METRES;
        let greatest = |of: &dyn Fn(usize) -> f32| (1..ends.len()).fold(0, |b, i| if of(i) > of(b) { i } else { b });
        // One river may come in at several ends that lie close to each other.
        let coming: Vec<usize> = (0..ends.len()).filter(|&i| rivers[i] > 0.0).collect();
        let whole = |i: usize| coming.iter().filter(|&&j| f.apart(ends[i] as usize, ends[j] as usize) < 20.0).map(|&j| rivers[j]).sum::<f32>();
        let (mut best, i) = (greatest(&|i| if rivers[i] > 0.0 && whole(i) > usual / 2.0 { long[ends[i] as usize] } else { 0.0 }), greatest(&|i| rest[i]));
        let most = ends.iter().map(|&k| long[k as usize]).fold(0.0, f32::max);
        if long[ends[best] as usize] < 0.3 * most { best = greatest(&|i| long[ends[i] as usize]) }
        // Wide ones in the arms are flooded too where the level of the reservoir differs from place to place.
        let mut wide: Vec<f32> = rivers.iter().map(|&v| if v < usual * if even > 0.9 { 2.0 } else { 0.5 } { v } else { 0.0 }).collect();
        let (mut first, mut on) = (whole(best), rest[i] > rivers.iter().copied().fold(0.0, f32::max));
        if on { (best, first) = (i, usual) }
        // Or it comes from the foot of the next dam, if the lake does not go on past this.
        let mut source = toe;
        for &o in d.others {
            let some = |r: f32| f.disc(o, r).filter(|&k| self.lake[k] && long[k] < INF);
            let Some(k) = least(some(40.0), |k| f.away(k, o)) else { continue };
            if long[k] > (0.3 * most).max(long[source]) && some(60.0).all(|q| long[q] < long[k] + 30.0) { source = k }
        }
        if source != toe {
            (best, first, on) = (least(0..ends.len(), |i| f.apart(ends[i] as usize, source)).unwrap(), usual, true);
            ends[best] = source as u32;
        }
        ends.swap(0, best);
        wide[best] = wide[0];
        wide[0] = first;
        let mouths: Vec<usize> = (0..ends.len()).filter(|&i| wide[i] > 0.0).skip(on as usize).map(|i| ends[i] as usize).collect();
        let below = |&k: &usize| off[k] < INF && !self.lake[k] && self.kind[k] == RIVER && f.apart(k, toe) <= SHORE as f32;
        let last = f.square(toe, SHORE as i32).filter(below).count() as f32 / SHORE as f32;
        let main = d.main as u8 as f32;
        let fair = |v: f32| if v > 0.7 { v.max((usual / 2.0).max(usual.min(100.0 / METRES)) * main).min(3.0 * usual) } else { usual * main };
        wide[0] = fair(wide[0]);
        let last = if wide[0] > 0.0 { fair(last) } else { 0.0 };
        let (bed, broad) = self.channels(&ends, &wide, last, toe, &region, [&long, &ds, &before], &come, d.known);
        drop((come, long));

        let channel: Vec<u32> = (0..n as u32).filter(|&k| !bed[k as usize].is_nan()).collect();
        let (way, dt) = f.through(&channel, &region);
        let level_of = |k: usize| (way[k] != NONE).then(|| bed[way[k] as usize]);
        if !before.is_empty() {
            for k in cells.iter().map(|&k| k as usize) { value[k] = before[k].max(level_of(k).unwrap_or(0.0)) }
            f.softened(value, &cells, |q| region[q]);
        } else {
            // The walls rise from the beds to the shore, as high as the water beside it, whose level differs from arm to arm.
            let (mut base, mut top, mut share, mut both) = (vec![0f32; n], vec![0f32; n], vec![1f32; n], region.clone());
            for k in rim.iter().map(|&k| k as usize) {
                let most = f.beside(k).into_iter().filter(|&q| self.lake[q]).map(|q| self.z[q]).fold(0.0, f32::max);
                top[k] = self.z[k].min(if most > 0.0 { most } else { level });
                both[k] = true;
            }
            for k in cells.iter().map(|&k| k as usize) {
                top[k] = if shore[k] == NONE { self.z[k] } else { self.z[k].min(self.z[shore[k] as usize]) };
                base[k] = level_of(k).unwrap_or(self.z[k]);
                if way[k] != NONE { share[k] = dt[k] / (dt[k] + ds[k]) }
            }
            drop((way, dt));
            f.settled(&mut base, &cells, |k| bed[k].is_nan(), |q| region[q], 30);
            f.settled(&mut top, &cells, |_| true, |q| both[q], 15);
            drop(both);
            for k in cells.iter().map(|&k| k as usize) {
                base[k] = base[k].min(top[k]);
                let (s, t) = (share[k].powi(2), (1.0 - share[k]).powi(2));
                value[k] = base[k] + (top[k] - base[k]) * s / (s + t);
            }
            // Water that gathers wears gullies into the walls, and does not run straight.
            let bend = |k: usize| (4.0 * share[k] * (1.0 - share[k])).min(1.0);
            let wave: Vec<f32> = cells.iter().map(|&k| k as usize).zip(wavy(2.0)).map(|(k, w)| 0.05 * w * (top[k] - base[k]) * bend(k)).collect();
            let (mut flow, mut rough, mut to) = (vec![0f32; n], vec![0f32; n], vec![NONE; n]);
            for _ in 0..2 {
                for (&k, v) in cells.iter().zip(&wave) { let k = k as usize; flow[k] = 1.0 + rain[k]; rough[k] = value[k] + v }
                for k in cells.iter().map(|&k| k as usize) {
                    let (mut best, mut on) = (0.0, NONE);
                    for (i, q) in f.beside(k).into_iter().enumerate() {
                        let fall = (rough[k] - rough[q]) * if i < 4 { 1.0 } else { std::f32::consts::FRAC_1_SQRT_2 };
                        if region[q] && fall > best { (best, on) = (fall, q as u32) }
                    }
                    to[k] = on;
                }
                f.gathered(&cells, &to, &mut flow);
                for k in cells.iter().map(|&k| k as usize) {
                    value[k] = (value[k] - 0.35 * (top[k] - base[k]) * bend(k) * ((flow[k] / 3.0).log2() / 7.0).clamp(0.0, 1.0)).max(base[k])
                }
                f.softened(value, &cells, |q| region[q]);
            }
        }
        for k in cells.iter().map(|&k| k as usize) { value[k] = self.z[k].min(if bed[k].is_nan() { value[k].max(low) } else { bed[k] }) }
        for k in channel.iter().map(|&k| k as usize) { if !region[k] && bed[k] < self.z[k] { value[k] = bed[k] } }
        for k in band.iter().map(|&k| k as usize) { region[k] |= !self.water(k) && self.z[k] < level }
        for k in pit { if value[k] == INF { value[k] = low; river[k] = self.kind[k] == RIVER } }
        let mut close = HashMap::<usize, f32>::new();
        for &q in &channel {
            let (r, q) = (broad.get(&q).map_or(0.0, |b| b / 2.0), q as usize);
            if r * METRES < 50.0 { continue }
            for k in f.square(q, r as i32) {
                let far = f.apart(k, q);
                if far > r || !(region[k] || k == q) { continue }
                let c = close.entry(k).or_insert(INF);
                if far < *c { *c = far; value[k] = bed[q]; river[k] = true }
            }
        }
        for q in mouths {
            // Where a river comes in it stays as it is, so that no gap opens, unless the valley falls away from there.
            let there: Vec<usize> = f.square(q, 5).filter(|&k| self.lake[k]).collect();
            if there.iter().map(|&k| value[k]).fold(INF, f32::min) > self.z[q] - 12.0 { for k in there { if self.kind[k] == RIVER { value[k] = INF } } }
        }
        State::Bare
    }
}

/// A part of the lattice with the lakes in it, and what becomes of it.
pub struct View<'a> {
    pub e: &'a Earth, pub book: &'a Book, pub x0: i32, pub y0: i32, pub w: usize, pub h: usize,
    pub code: Vec<u16>, pub kind: Vec<u8>, pub owner: Vec<u32>, pub new: Vec<u16>, pub kinds: Vec<u8>,
    /// What is not 0 here belongs to a lake that had its turn, to a canal or to the rim.
    pub taken: Vec<u8>,
    /// Where the shuttle saw waters stand lower, and how high; of the rivers dammed about here their flow and the dams; and what was written over
    /// since the last call of `dry`, and by which pieces: how large each is, its first sample, whether it is the main one, and where its part of that begins.
    seen: HashMap<u32, u16>, dams: Vec<(f32, [f32; 2])>, undo: Vec<(u32, u16, u8)>, done: Vec<((usize, u32, bool), usize)>,
    /// Reservoirs beside the one at work that have a dam of their own.
    apart: HashSet<u32>,
}
fn cut<T: Copy>(a: &[T], w: usize, [x0, y0, x1, y1]: [usize; 4]) -> Vec<T> {
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for j in y0..y1 { out.extend_from_slice(&a[j * w + x0..j * w + x1]) }
    out
}
/// The box of some samples, grown by so many.
fn boxed(cells: &[u32], w: usize, more: i32) -> [i32; 4] {
    let b = cells.iter().map(|&k| spot(k as usize, w)).fold([i32::MAX, i32::MAX, 0, 0], |b, [x, y]| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]);
    [b[0] - more, b[1] - more, b[2] + more + 1, b[3] + more + 1]
}
/// A mask grown by a disc 7 wide: dikes between ponds are no wider.
pub fn grown(some: &[bool], w: usize) -> Vec<bool> {
    let (h, mut out) = (some.len() / w, vec![false; some.len()]);
    // Each row spread by one, two and three samples, for the rows about it.
    let mut wide = vec![false; w];
    for (j, row) in some.chunks_exact(w).enumerate() {
        if !row.contains(&true) { continue }
        wide.copy_from_slice(row);
        for (by, rows) in [(1, [-3, 3]), (2, [-2, 2]), (3, [-1, 1]), (3, [0, 0])] {
            for (o, v) in wide[by..].iter_mut().zip(row) { *o |= v }
            for (o, v) in wide.iter_mut().zip(&row[by.min(w)..]) { *o |= v }
            for b in rows { let y = j as isize + b; if y >= 0 && y < h as isize { for (o, v) in out[y as usize * w..][..w].iter_mut().zip(&wide) { *o |= v } } }
        }
    }
    out
}
/// Closes gaps in a mask by that disc.
pub fn closed(some: &[bool], w: usize) -> Vec<bool> {
    let (h, not) = (some.len() / w, |a: Vec<bool>| a.into_iter().map(|v| !v).collect::<Vec<_>>());
    let mut out = not(grown(&not(grown(some, w)), w));
    for (j, row) in out.chunks_exact_mut(w).enumerate() { if j < 3 || j + 3 >= h { row.fill(false) } else { row[..3].fill(false); row[w - 3..].fill(false) } }
    out
}
/// The part of a mask that is at least five samples wide: all discs in it 5 wide.
fn broad(some: &[bool], w: usize) -> Vec<bool> {
    let h = some.len() / w;
    // By a square of 3 and by a cross, twice. Past the edges nothing is in the mask.
    let mut a = some.to_vec();
    for (corners, all) in [(true, true), (false, true), (true, false), (false, false)] {
        let mut out = a.clone();
        let mut row = vec![false; w];
        for j in 0..h {
            row.copy_from_slice(&a[j * w..][..w]);
            let own = &a[j * w..][..w];
            for i in 0..w { let (l, r) = (i > 0 && own[i - 1], i + 1 < w && own[i + 1]); if all { row[i] &= l && r } else { row[i] |= l || r } }
            for b in [-1isize, 0, 1] {
                let y = j as isize + b;
                if y < 0 || y >= h as isize { if all { out[j * w..][..w].fill(false) } continue }
                let from = if b == 0 || corners { &row } else { own };
                for (o, v) in out[y as usize * w..][..w].iter_mut().zip(from) { if all { *o &= v } else { *o |= v } }
            }
        }
        a = out;
    }
    a
}

impl<'a> View<'a> {
    pub fn new(e: &'a Earth, book: &'a Book, part: Window) -> View<'a> {
        let near = book.touching(part.x0, part.y0, part.x0 + part.w as i32, part.y0 + part.h as i32);
        let owner = book.among(&near, part.x0, part.y0, part.w, part.h);
        let mut v = View::bare(e, book, part, owner);
        for (_, line) in &book.canals { for k in v.along(line, 20.0) { if v.owner[k as usize] == 0 { v.taken[k as usize] = 1 } } }
        let made = near.into_iter().filter(|&n| book.made(n)).map(|n| book.fact(n));
        v.dams = made.filter(|f| f.flow > 0.0 && !f.dam[0].is_nan()).map(|f| (f.flow, f.dam)).collect();
        v
    }
    /// One that nothing will be dammed in.
    fn bare(e: &'a Earth, book: &'a Book, part: Window, owner: Vec<u32>) -> View<'a> {
        let Window { x0, y0, w, h, code, kind } = part;
        let mut taken = vec![0; w * h];
        taken[..w].fill(1);
        taken[(h - 1) * w..].fill(1);
        for row in taken.chunks_exact_mut(w) { row[0] = 1; row[w - 1] = 1 }
        let (new, kinds) = (code.clone(), kind.clone());
        let (seen, dams, undo, done, apart) = Default::default();
        View { e, book, x0, y0, w, h, code, kind, owner, new, kinds, taken, seen, dams, undo, done, apart }
    }
    /// The part of the window about an outline.
    fn part(&self, n: u32) -> [usize; 4] {
        let (b, x, y) = (self.book.bounds[n as usize], self.w as i32 - 1, self.h as i32 - 1);
        [(b[0] - self.x0).max(1), (b[1] - self.y0).max(1), (b[2] - self.x0 + 1).clamp(1, x), (b[3] - self.y0 + 1).clamp(1, y)].map(|v| v as usize)
    }
    /// The samples that an outline holds.
    fn inside(&self, n: u32) -> Vec<u32> {
        let ([x0, y0, x1, y1], mut out) = (self.part(n), Vec::new());
        if x0 >= x1 || y0 >= y1 { return out }
        self.book.runs(n, self.x0 + x0 as i32, self.y0 + y0 as i32, x1 - x0, y1 - y0, |j, a, b| {
            let row = (y0 + j) * self.w + x0;
            out.extend((row + a..row + b).filter(|&k| self.owner[k] == n && self.kind[k] != SEA).map(|k| k as u32))
        });
        out
    }
    /// The samples within reach of a line of places.
    pub fn along(&self, line: &[[f64; 2]], reach: f64) -> Vec<u32> {
        let mut out = Vec::new();
        for p in line.windows(2) {
            let [a, b] = [p[0], p[1]].map(|p| [p[0] - self.x0 as f64, p[1] - self.y0 as f64]);
            let span = |c: usize, most: usize| ((a[c].min(b[c]) - reach).max(0.0) as usize, ((a[c].max(b[c]) + reach).max(0.0) as usize).min(most));
            let ((i0, i1), (j0, j1), way) = (span(0, self.w), span(1, self.h), [b[0] - a[0], b[1] - a[1]]);
            let long = way[0] * way[0] + way[1] * way[1];
            for j in j0..j1 { for i in i0..i1 {
                let (x, y) = (i as f64 - a[0], j as f64 - a[1]);
                let t = ((x * way[0] + y * way[1]) / long).clamp(0.0, 1.0);
                if (x - t * way[0]).hypot(y - t * way[1]) <= reach { out.push((j * self.w + i) as u32) }
            } }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
    /// Whose water stands at a sample, `n` before others. Outlines are not exact: what lies just outside of one is part of that lake too.
    fn whose(&self, k: usize, n: u32) -> u32 {
        let mut own = self.owner[k];
        if own != 0 { return own }
        for q in beside(self.w).map(|s| go(k as u32, s)) {
            if self.owner[q] != 0 && own != n && self.kind[q] >= LAKE && self.code[q].abs_diff(self.code[k]) <= 4 { own = self.owner[q] }
        }
        own
    }
    /// Whether water of the `other` lake that stands so much higher may be part of one beside it: its own, that of a lesser one, of a man-made one only at the
    /// same level and if that is not `apart`, or what no book knows, but no river for a pond. Of natural ones that would only `hang` over it less is asked, and
    /// man-made ones do not.
    fn joins(&self, k: usize, other: u32, rise: i32, n: u32, fact: &Fact, hang: bool) -> bool {
        if other == 0 { return self.kind[k] == LAKE || !fact.small }
        let area = self.book.area[other as usize];
        if other == n { return true }
        if self.book.made(other) { return !hang && rise.abs() <= 4 && area <= fact.area && !self.apart.contains(&other) }
        !self.book.kept(other) && if hang { area } else { area / 2.0 } <= fact.area
    }
    /// How high a lake stands where it runs over, and whether the ground falls away from there, as it does below a dam.
    fn outlet(&self, n: u32) -> Option<(i32, bool)> {
        const R: i32 = 12;
        let [x, y] = self.book.fact(n).dam;
        if x.is_nan() { return None }
        let b = [x as i32 - R, y as i32 - R, x as i32 + R + 1, y as i32 + R + 1];
        let c = [b[0] - self.x0, b[1] - self.y0, b[2] - self.x0, b[3] - self.y0];
        let (code, kind, owner) = if c[0].min(c[1]) >= 0 && c[2] <= self.w as i32 && c[3] <= self.h as i32 {
            let c = c.map(|v| v as usize);
            (cut(&self.code, self.w, c), cut(&self.kind, self.w, c), cut(&self.owner, self.w, c))
        } else {
            let p = self.e.first_seen(b[0], b[1], b[2], b[3]);
            (p.code, p.kind, self.book.owner(b[0], b[1], p.w, p.h))
        };
        let mut its: Vec<i32> = (0..code.len()).filter(|&k| owner[k] == n && kind[k] >= LAKE).map(|k| code[k] as i32).collect();
        if its.is_empty() { return None }
        // Some outlines reach past the dam.
        its.sort_unstable();
        let level = its[its.len() * 9 / 10];
        Some((level, code.iter().filter(|&&c| (c as i32) < level - 20).count() >= R as usize))
    }
    /// Tells whether a reservoir is only a part of another lake that its water joins at the same level at some sample: of a greater reservoir, but not at the
    /// foot of a low dam, or a pond of a greater natural lake. And two that have a dam each stay apart, such as those that a canal joins.
    fn belongs(&mut self, n: u32, fact: &Fact, other: u32, level: i32, at: usize) -> bool {
        let (its, made, kept) = (self.book.fact(other), self.book.made(other), self.book.kept(other));
        let from = [self.x0 as f32, self.y0 as f32];
        if its.high[0] < 10.0 && away(at, [its.dam[0] - from[0], its.dam[1] - from[1]], self.w) < 12.0 { return false }
        let far = (its.dam[0] - fact.dam[0]).hypot(its.dam[1] - fact.dam[1]) > 40.0;
        let Some((_, falls)) = self.outlet(other).filter(|o| (o.0 - level).abs() <= 4) else { return false };
        if made && far && falls && self.outlet(n).is_some_and(|o| o.1) { self.apart.insert(other); return false }
        if made { its.area > fact.area } else { fact.small && (kept || its.area > fact.area) }
    }

    /// The water behind a dam, piece after piece. That is what the outline holds and what joins this at nearly the same level, but not past the dam if told
    /// where this is, and far up the rivers if the lake is only known in part.
    fn drowned(&mut self, n: u32, fact: &Fact) -> Pieces {
        let (w, side, none) = (self.w, beside(self.w), Pieces { all: Vec::new(), begin: vec![0] });
        let mut inside = self.inside(n);
        inside.retain(|&k| self.taken[k as usize] == 0);
        if inside.is_empty() { return none }
        let code = |k: usize| self.code[k] as i32;
        let mut wet: Vec<i32> = inside.iter().map(|&k| k as usize).filter(|&k| self.kind[k] >= LAKE).map(code).collect();
        let (all, ice) = (inside.len() as f32, wet.len() * 20 < inside.len());
        let level = if ice { middle(&mut inside.iter().map(|&k| code(k as usize)).collect::<Vec<_>>()) } else { middle(&mut wet) };
        if ice && (inside.iter().filter(|&&k| (code(k as usize) - level).abs() <= 12).count() as f32) < 0.6 * all { return none }
        // Where a river falls through an outline that is mostly dry, the radar came before the water, or nobody has built that dam.
        let even = wet.iter().filter(|&&c| (c - level).abs() <= UNIT).count() as f32;
        if !ice && (wet.len() as f32) < 0.3 * all && even < 0.4 * wet.len() as f32 { return none }
        let mut todo: Vec<u32> = inside.into_iter().filter(|&k| self.kind[k as usize] >= LAKE && !ice || code(k as usize) - level <= 12).collect();
        let (number, mut known) = (todo.len(), HashSet::from([n, 0]));
        self.apart.clear();
        for &k in &todo { for q in side.map(|s| go(k, s)) {
            let other = self.owner[q];
            if self.kind[q] >= LAKE && (self.code[q] as i32 - level).abs() <= 4 && known.insert(other) && self.belongs(n, fact, other, level, q) { return none }
        } }
        for &k in &todo { self.taken[k as usize] = 2 }
        // As high as the sea, all water is the same.
        if (level - ZERO as i32).abs() > 3 * UNIT {
            // No water leads past a high dam.
            let dam = if fact.high[0] < 10.0 { [fact.dam[0] - self.x0 as f32, fact.dam[1] - self.y0 as f32] } else { [f32::NAN; 2] };
            let (mut count, mut at) = ([0usize; 49], 0);
            let mut enough = (number as f32).max(250.0 * fact.area) as usize * if fact.part { 7 } else { 2 } + 500;
            while at < todo.len() && todo.len() <= enough {
                let k = todo[at];
                at += 1;
                let own = self.code[k as usize] as i32;
                for q in side.map(|s| go(k, s)) {
                    if self.taken[q] != 0 { continue }
                    // The levels of arms jump by some metres where pictures meet, but a lower river is the one below the dam.
                    let (here, kind, held) = (self.code[q] as i32, self.kind[q], self.owner[q] != 0);
                    let (rise, least, most) = (here - level, if kind == LAKE { -40 } else { -4 }, if fact.part || held { 48 } else { 4 });
                    if kind < LAKE || rise < least || rise > most || here < level.min(own) - 4 { continue }
                    let other = self.whose(q, n);
                    if rise.abs() <= 4 && known.insert(other) && self.belongs(n, fact, other, level, q) {
                        for k in todo { self.taken[k as usize] = 0 }
                        return none;
                    }
                    if self.owner[q] != n && away(q, dam, w) < 12.0 || !self.joins(q, other, rise, n, fact, false) { continue }
                    self.taken[q] = 3;
                    todo.push(q as u32);
                    enough += (kind == LAKE && rise.abs() <= 1 && (!fact.small || fact.area > 2.0)) as usize;  // However far that goes, it is the same water.
                    if rise >= 0 && (rise <= 24 || held) { count[rise as usize] += 1 }
                }
            }
            // Rivers fall, great level stretches are the lake's.
            let most = (0..49).rev().find(|&r| count[r] >= 500.max(number / 50)).unwrap_or(0) as i32;
            let more = todo.split_off(number);
            let mut take = |_, q: usize| { let new = self.taken[q] == 3 && self.code[q] as i32 - level <= most + 4; if new { self.taken[q] = 2 } new };
            if number + more.len() <= enough { spread(&mut todo, 0, w, &mut take) }
            for k in more { let t = &mut self.taken[k as usize]; if *t == 3 { *t = 0 } }
        }
        // And what lies close by: outlines and levels are not exact at the shore.
        for i in 0..todo.len() {
            let k = todo[i] as isize;
            if side.iter().all(|&s| self.taken[(k + s) as usize] == 2) { continue }
            for b in -3..=3isize { let c = k + b * w as isize; for q in (c - 3).max(0)..(c + 4).min(self.taken.len() as isize) {
                let q = q as usize;
                let rise = self.code[q] as i32 - level;
                if self.taken[q] != 0 || self.kind[q] < LAKE || rise.abs() > 40 || !self.joins(q, self.whose(q, n), rise, n, fact, false) { continue }
                self.taken[q] = 2;
                todo.push(q as u32);
            } }
        }
        let p = pieces(&todo, w, &mut self.taken);
        // Rivers that come down to the lake over ground that it left bare are as they should be.
        let (great, mut out) = (p.each().map(|a| a.len()).max().unwrap_or(0), none);
        for a in p.each() {
            let falls = |k: usize| self.kind[k] == RIVER && self.code[k] as i32 > level + 8;
            if a.len() < great && 2 * a.iter().filter(|&&k| falls(k as usize)).count() > a.len() { for &k in a { self.taken[k as usize] = 0 } continue }
            out.all.extend(a);
            out.begin.push(out.all.len());
        }
        self.linked(out, level)
    }
    /// Joins the pieces of a lake that lie close to each other by the low ground between them, which is of bridges and roads.
    fn linked(&mut self, p: Pieces, level: i32) -> Pieces {
        if p.begin.len() < 3 { return p }
        let (w, side, mut own, mut more) = (self.w, beside(self.w), HashMap::new(), Vec::new());
        for (i, a) in p.each().enumerate() { for &k in a { if side.iter().any(|&s| self.taken[go(k, s)] == 0) { own.insert(k, i as u32); } } }
        // From all but the greatest, for of that most lies far from the others; from the first of two to the later one.
        let main = p.begin.windows(2).enumerate().max_by_key(|(_, b)| b[1] - b[0]).unwrap().0 as u32;
        for (&k, &i) in own.iter().filter(|(_, i)| **i != main) { for b in -4..=4isize { for c in -4..=4isize {
            let q = k as isize + b * w as isize + c;
            let Some(&j) = own.get(&(q as u32)).filter(|&&j| q >= 0 && (j > i || j == main)) else { continue };
            let (from, to) = if i < j { (k as usize, q as usize) } else { (q as usize, k as usize) };
            for [x, y] in straight(spot(from, w), spot(to, w)) {
                let q = y as usize * w + x as usize;
                if self.taken[q] == 0 && self.code[q] as i32 <= level + 60 { self.taken[q] = 1; more.push(q as u32) }
            }
        } } }
        if more.is_empty() { p } else { more.sort_unstable(); pieces(&[p.all, more].concat(), w, &mut self.taken) }
    }
    /// A lake's samples and the water beside it that would hang over the emptied valley, as far as this lies level or rises by so much. What the next dam holds
    /// stays.
    fn hanging(&mut self, n: u32, fact: &Fact, cells: &[u32], give: i32) -> Vec<u32> {
        let (mut out, side, mut held) = (cells.to_vec(), beside(self.w), HashSet::new());
        for &k in cells { for q in side.map(|s| go(k, s)) {
            if self.taken[q] != 0 || self.kind[q] < LAKE || self.new[k as usize] as i32 + 12 >= self.code[q] as i32 || held.contains(&(q as u32)) { continue }
            // A natural lake that stood lower before the dam was drowned too.
            let (own, whose) = (self.code[q], self.owner[q]);
            let sunk = whose > 0 && !self.book.made(whose) && self.seen.get(&(q as u32)).is_some_and(|&s| s + 12 < own);
            if !sunk && !self.joins(q, self.whose(q, n), 0, n, fact, true) { continue }
            self.taken[q] = 1;
            let (begin, mut others) = (out.len(), HashSet::from([n, 0]));
            let mut at = begin;
            out.push(q as u32);
            while at < out.len() && out.len() < 2 * cells.len() + 500 {
                for p in side.map(|s| go(out[at], s)) {
                    if self.taken[p] != 0 || self.kind[p] < LAKE || self.code[p] < own || self.code[p] as i32 > own as i32 + give { continue }
                    let other = self.whose(p, n);
                    if !(sunk && self.owner[p] == whose || self.joins(p, other, 0, n, fact, true)) { others.insert(other); continue }
                    self.taken[p] = 1;
                    out.push(p as u32);
                }
                at += 1;
            }
            if others.into_iter().any(|o| o != n && o != 0 && self.book.made(o) && self.outlet(o).is_some_and(|t| t.1 && (t.0 - own as i32).abs() <= 20)) {
                for k in out.drain(begin..) { self.taken[k as usize] = 0; held.insert(k); }
            }
        } }
        out
    }

    /// Takes a reservoir away. Tells whether it lies in the window as a whole. If not all stays, or the window grows if it may, which is then one of what
    /// satellites saw.
    fn drain(&mut self, n: u32, grows: bool) -> bool {
        let (fact, book) = (self.book.fact(n), self.book);
        let mouth = book.mouths.get(&n);
        let mut p = loop {
            if let Some(mouth) = mouth { for k in self.along(mouth, 2.0) { self.taken[k as usize] = 1 } }
            let mut p = self.drowned(n, &fact);
            if p.all.is_empty() { return true }
            if mouth.is_some() {
                let dam = [fact.dam[0] - self.x0 as f32, fact.dam[1] - self.y0 as f32];
                let far = |a: &[u32]| a.iter().map(|&k| away(k as usize, dam, self.w)).fold(INF, f32::min);
                let own = p.each().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap().to_vec();
                p = Pieces { begin: vec![0, own.len()], all: own };
            }
            if self.fits(&p.all) { break p }
            for &k in &p.all { self.taken[k as usize] = 0 }
            if !grows { return false }
            self.widen(&mut []);
        };
        (self.undo, self.done) = Default::default();
        for give in [4, 8, 16, 16, 0] {
            if !self.bared(&p, &fact, book.stood.get(&n).map_or(&[], |s| s)) { self.back(0); return true }
            if give == 0 { return true }
            let hung = loop {
                let hung = self.hanging(n, &fact, &p.all, give);
                if hung.len() == p.all.len() { return true }
                if self.fits(&hung) { break hung }
                for &k in &hung[if grows { p.all.len() } else { 0 }..] { self.taken[k as usize] = 0 }
                if !grows { self.back(0); return false }
                self.widen(&mut p.all);
            };
            // A few beside a large lake are not worth all of its work again.
            if hung.len() - p.all.len() <= 40.min(p.all.len() / 1000) {
                let mut few = hung[p.all.len()..].to_vec();
                few.sort_unstable();
                self.leveled(&few);
                return true;
            }
            p = pieces(&hung, self.w, &mut self.taken);
        }
        true
    }
    /// Whether some samples and all that is asked about them lie in the window.
    fn fits(&self, cells: &[u32]) -> bool {
        let b = boxed(cells, self.w, SHORE as i32 + 3);
        b[0] >= 0 && b[1] >= 0 && b[2] <= self.w as i32 && b[3] <= self.h as i32
    }
    /// Takes in more of what satellites saw on all sides, and renumbers its samples and some that the caller holds.
    fn widen(&mut self, held: &mut [u32]) {
        const MORE: usize = 800;
        let (w, h, m) = (self.w, self.h, MORE as i32);
        let mut v = at_first(self.e, self.book, [self.x0 - m, self.y0 - m, self.x0 + w as i32 + m, self.y0 + h as i32 + m]);
        let number = |k: u32| ((k as usize / w + MORE) * (w + 2 * MORE) + k as usize % w + MORE) as u32;
        for j in 1..h - 1 {
            let (from, to) = (j * w + 1..(j + 1) * w - 1, number((j * w + 1) as u32) as usize);
            v.new[to..to + w - 2].copy_from_slice(&self.new[from.clone()]);
            v.kinds[to..to + w - 2].copy_from_slice(&self.kinds[from.clone()]);
            v.taken[to..to + w - 2].copy_from_slice(&self.taken[from]);
        }
        for k in held { *k = number(*k) }
        v.seen = self.seen.drain().map(|(k, c)| (number(k), c)).collect();
        v.undo = self.undo.drain(..).map(|(k, c, kind)| (number(k), c, kind)).collect();
        v.done = self.done.drain(..).map(|((size, k, main), at)| ((size, number(k), main), at)).collect();
        *self = v;
    }
    /// Takes back what was written since some point.
    fn back(&mut self, to: usize) { for (k, new, kind) in self.undo.drain(to..).rev() { self.new[k as usize] = new; self.kinds[k as usize] = kind } }
    fn set(&mut self, k: usize, value: f32, kind: u8) {
        if self.kinds[k] == SEA { return }
        self.undo.push((k as u32, self.new[k], self.kinds[k]));
        self.new[k] = value.round().clamp(1.0, 65535.0) as u16;
        self.kinds[k] = kind;
    }
    /// Lays bare what lies under some waters, from the dam upwards. The river may be known at some places, by their column and row on the lattice and its code.
    /// Tells whether that was to be done.
    pub fn dry(&mut self, p: &Pieces, fact: &Fact, known: &[[f32; 3]]) -> bool { (self.undo, self.done) = Default::default(); self.bared(p, fact, known) }
    /// The same after some of the pieces have grown. What was made of the others up to the first of these stays.
    fn bared(&mut self, p: &Pieces, fact: &Fact, known: &[[f32; 3]]) -> bool {
        let (w, h, from) = (self.w, self.h, [self.x0 as f32, self.y0 as f32]);
        let here = |p: [f32; 2]| [p[0] - from[0], p[1] - from[1]];
        let dam = here(fact.dam);
        let others: Vec<[f32; 2]> = self.dams.iter().filter(|d| d.0 > fact.flow / 2.0 && d.1 != fact.dam).map(|d| here(d.1)).collect();
        let known: Vec<[f32; 3]> = known.iter().map(|k| { let [x, y] = here([k[0], k[1]]); [x, y, k[2]] }).collect();
        let mut order: Vec<(f32, &[u32])> = p.each().map(|a| (a.iter().map(|&k| away(k as usize, dam, w)).fold(INF, f32::min), a)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let most = order.iter().map(|o| o.1.len()).max().unwrap_or(0);
        for (i, (far, own)) in order.into_iter().enumerate() {
            let mut cells = own.to_vec();
            cells.sort_unstable();
            let name = (own.len(), cells[0], own.len() == most);
            if self.done.get(i).is_some_and(|d| d.0 == name) { continue }
            if let Some(&(_, from)) = self.done.get(i) { self.back(from); self.done.truncate(i) }
            self.done.push((name, self.undo.len()));
            let mut state = State::Closed;
            if own.len() >= 40 {
                let f = Field::about(&cells, w, h, SHORE + 3);
                let inner = f.those(&cells, w);
                let (mut lake, mut value, mut river) = (vec![false; f.len()], vec![INF; f.len()], vec![false; f.len()]);
                for &k in &inner { lake[k as usize] = true }
                let (z, kind) = (f.of(&self.new, w).into_iter().map(|v| v as f32).collect::<Vec<_>>(), f.of(&self.kinds, w));
                // A piece far from the dam drains towards it.
                let nearest = || f.at[least(inner.iter().map(|&k| k as usize), |k| f.away(k, dam)).unwrap()].map(|v| v as f32);
                let at = if far > 40.0 && far < INF { nearest() } else { dam };
                let before = self.before(fact, &f, &z, &kind, &inner);
                let mine = f.of(&self.taken, w).into_iter().map(|t| t > 0).collect();
                let new = &self.new;
                let beyond = |x: i32, y: i32| if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { INF } else { new[y as usize * w + x as usize] as f32 };
                let told = Dam { at, fact, main: own.len() == most, mine, others: &others, before, known: &known, corner: [self.x0, self.y0] };
                state = Lake { f: &f, z, kind, lake, cells: inner, beyond: &beyond }.carve(told, &mut value, &mut river);
                if state == State::Bare {
                    for (k, v) in value.into_iter().enumerate() { if v < INF { self.set(f.number(k, w), v, if river[k] { RIVER } else { LAND }) } }
                    continue;
                }
            }
            if state == State::Open || 2 * cells.iter().filter(|&&k| self.kinds[k as usize] == RIVER).count() > cells.len() {
                // A river without a step stays, and so does all of the lake if most of it is one.
                if fact.area > 0.0 && 2 * own.len() > p.all.len() { return false }
            } else if own.len() >= GREAT as usize && fact.deep > 0.0 {
                let deep = U * fact.deep.min(0.4 * fact.high[1]);
                for (&k, share) in cells.iter().zip(bowl(&cells, w, h)) { let k = k as usize; self.set(k, self.new[k] as f32 - deep * share, LAND) }
            } else { self.leveled(&cells) }
        }
        true
    }
    /// Lays small waters and what holds them evenly between what stands around, but nothing higher than it was.
    fn leveled(&mut self, cells: &[u32]) {
        let (mut out, new) = (Vec::new(), &self.new);
        mended(|k| new[k] as f32, cells, self.w, self.h, |k, v| out.push((k, v.min(new[k] as f32))));
        for (k, v) in out { self.set(k, v, LAND) }
    }
    /// The ground before the dam, if the shuttle flew before it and saw another ground, or nothing. Notes how high it saw the waters.
    fn before(&mut self, fact: &Fact, f: &Field, z: &[f32], kind: &[u8], cells: &[u32]) -> Vec<f32> {
        if !(1999..=2015).contains(&fact.year) || cells.len() < 400 { return Vec::new() }
        let mut any = false;
        let seen: Vec<f32> = f.at.iter().zip(z).map(|(&[x, y], &z)| {
            let c = self.book.shuttle.at(self.x0 + x as i32, self.y0 + y as i32) as f32;
            if c > 0.0 && c < z { any = true; c } else { z }
        }).collect();
        if !any { return Vec::new() }
        let mut water: Vec<f32> = seen.iter().zip(z).map(|(s, z)| (s + fact.trees).min(*z)).collect();
        let wet: Vec<u32> = (0..f.len()).filter(|&k| kind[k] >= LAKE && f.whole(k)).map(|k| k as u32).collect();
        for _ in 0..12 { f.softened(&mut water, &wet, |q| kind[q] >= LAKE) }
        for k in wet { let k = k as usize; if water[k] < z[k] - 12.0 { self.seen.insert(f.number(k, self.w) as u32, water[k] as u16); } }
        if cells.iter().map(|&k| z[k as usize] - seen[k as usize]).sum::<f32>() > 12.0 * cells.len() as f32 { seen } else { Vec::new() }
    }
    /// The ponds in a part of the window that no book knows, piece after piece. Those beside rivers and lakes stay.
    fn strays(&mut self, b: [usize; 4]) -> Pieces {
        let (w, h, mut out) = (self.w, self.h as i32, Pieces { all: Vec::new(), begin: vec![0] });
        let far = |k: usize| { let ([x, y], more) = (spot(k, w), SHORE as i32 + 3); x.min(y) >= more && x + more < w as i32 && y + more < h };
        for j in b[1]..b[3] { for k in j * w + b[0]..j * w + b[2] {
            if self.kind[k] != LAKE || self.taken[k] != 0 || self.owner[k] != 0 { continue }
            self.taken[k] = 1;
            let (begin, mut alone) = (out.all.len(), self.code[k] as i32 > 1 + UNIT * (3 - FLOOR) && far(k));
            out.all.push(k as u32);
            spread(&mut out.all, begin, w, |_, q| {
                let stray = self.kind[q] == LAKE && self.owner[q] == 0;
                alone &= self.kind[q] == LAND || stray;
                let new = stray && self.taken[q] == 0;
                if new { self.taken[q] = 1; alone &= far(q) }
                new
            });
            if alone && out.all.len() - begin < GREAT as usize { out.begin.push(out.all.len()) } else { out.all.truncate(begin) }
        } }
        out
    }

    /// Fills a lake that froze in winter: in the cold and on the heights of Asia. `wet` tells how often satellites saw water in a part of the lattice.
    fn freeze(&mut self, n: u32, wet: &dyn Fn([i32; 4]) -> Vec<u8>) {
        if let Some(&by) = self.book.raised.get(&n) {
            // Pictures show it as the dam has it.
            let cells: Vec<u32> = self.inside(n).into_iter().filter(|&k| self.kind[k as usize] >= LAKE).collect();
            if cells.is_empty() { return }
            let deep = self.book.fact(n).deep;
            for (&k, share) in cells.iter().zip(bowl(&cells, self.w, self.h)) {
                let k = k as usize;
                self.new[k] = (self.code[k] as f32 - U * (deep * share).min(by)).round() as u16;
                self.kinds[k] = if deep * share < by { LAND } else { LAKE };
            }
            return;
        }
        let north = self.book.latitude(self.e, n);
        self.iced(n, if north.abs() >= 43.0 { 0 } else if north > 27.0 { (3000 - FLOOR) * UNIT } else { 65536 });
        self.fill(n, north, wet);
    }
    /// Gives a natural lake its water if the radar saw ice there, level ground without water, in one pool or in a chain of them, and if it lies higher than
    /// `lowest`.
    fn iced(&mut self, n: u32, lowest: i32) {
        let (inside, side) = (self.inside(n), beside(self.w));
        let code = |k: usize| self.code[k] as i32;
        if inside.is_empty() || 10 * inside.iter().filter(|&&k| self.kind[k as usize] >= LAKE).count() > inside.len() { return }
        let levels = pooled(&inside.iter().map(|&k| code(k as usize)).collect::<Vec<_>>(), false);
        if levels.is_empty() || *levels.iter().min().unwrap() < lowest { return }
        let mut pool = HashMap::<u32, usize>::new();
        if levels.len() > 1 {
            // What lies between the pools belongs to the nearest.
            let next = |k: u32| (0..levels.len()).min_by_key(|&i| (levels[i] - code(k as usize)).abs()).unwrap();
            let mut todo: Vec<u32> = inside.iter().copied().filter(|&k| (levels[next(k)] - code(k as usize)).abs() <= UNIT).collect();
            for &k in &todo { pool.insert(k, next(k)); }
            spread(&mut todo, 0, self.w, |k, q| {
                let new = self.owner[q] == n && self.kind[q] != SEA && self.inner(q) && !pool.contains_key(&(q as u32));
                if new { pool.insert(q as u32, pool[&k]); }
                new
            });
        }
        for (number, &level) in levels.iter().enumerate() {
            let own: Vec<u32> = inside.iter().copied().filter(|k| levels.len() == 1 || pool.get(k) == Some(&number)).collect();
            let land: Vec<usize> = own.iter().flat_map(|&k| side.map(|s| go(k, s))).filter(|&q| self.owner[q] != n && self.kind[q] == LAND).collect();
            let shore: Vec<usize> = land.iter().copied().filter(|&q| (level - 40..level).contains(&code(q))).collect();
            let mut level = level;
            if !shore.is_empty() {
                // As low as most of the shore asks for, but no lower than the ice may have stood too high.
                let mut all: Vec<i32> = shore.iter().map(|&q| code(q)).collect();
                let m = all.len() / 4;
                level = (level - 8).max(level.min(*all.select_nth_unstable(m).1));
            }
            // The top of a hill beside the lake that the book means.
            if !land.is_empty() && 2 * land.iter().filter(|&&q| code(q) < level - 2 * UNIT).count() > land.len() { continue }
            for k in own.into_iter().map(|k| k as usize) {
                if (level - 40..=level + 24).contains(&(self.code[k] as i32)) { (self.new[k], self.kinds[k]) = (level as u16, LAKE) }
            }
            for k in shore { if self.kinds[k] == LAND { self.new[k] = self.new[k].max(level as u16) } }
        }
    }
    fn inner(&self, k: usize) -> bool { let (x, y) = (k % self.w, k / self.w); x > 0 && y > 0 && x + 1 < self.w && y + 1 < self.h }
    /// Fills a natural lake of which the radar took much for ground, such as ice on several levels or the pens of fishers, if satellites see water there.
    fn fill(&mut self, n: u32, north: f64, pictures: &dyn Fn([i32; 4]) -> Vec<u8>) {
        if self.book.area[n as usize] < 8.0 { return }
        let [x0, y0, x1, y1] = self.part(n);
        if x0 >= x1 || y0 >= y1 { return }
        let b = [x0 - 1, y0 - 1, x1 + 1, y1 + 1];
        let (w, h, wide) = (b[2] - b[0], b[3] - b[1], self.w);
        let (mut code, kind) = (cut(&self.new, wide, b).into_iter().map(|v| v as i32).collect::<Vec<_>>(), cut(&self.kinds, wide, b));
        let mine: Vec<bool> = cut(&self.owner, wide, b).into_iter().map(|o| o == n).collect();
        let mut dry: Vec<bool> = mine.iter().zip(&kind).map(|(&m, &k)| m && k == LAND).collect();
        let count = |some: &[bool]| some.iter().filter(|s| **s).count();
        let (all, many) = (count(&mine), count(&dry));
        if many as f32 <= 0.3 * all as f32 { return }
        let (x, y) = (self.x0 + b[0] as i32, self.y0 + b[1] as i32);
        let often = pictures([x, y, x + w as i32, y + h as i32]);
        let share = (0..w * h).filter(|&k| dry[k] && often[k] >= 50).count() as f32 / many as f32;
        let north = north > COLD;
        if share < 0.37 { return }
        // It stands where it was seen as water, or as its ice tells.
        let lake: Vec<bool> = mine.iter().zip(&kind).map(|(&m, &k)| m && k == LAKE).collect();
        let near = grown(&mine, w);
        let mut rim: Vec<bool> = (0..w * h).map(|k| near[k] && !mine[k] && kind[k] == LAND).collect();
        let codes = |some: &dyn Fn(usize) -> bool| (0..w * h).filter(|&k| some(k)).map(|k| code[k]).collect::<Vec<i32>>();
        let watery = count(&lake) as f32 > 0.05 * all as f32;
        let (level, more) = if watery { (middle(&mut codes(&|k| lake[k])), 6) } else { standing(&codes(&|k| dry[k]), &codes(&|k| rim[k])) };
        let mut height = vec![level; w * h];
        if north && (more > 6 || share < 0.5) {
            let seen = grid::grown(&often.iter().map(|&o| o >= 50).collect::<Vec<_>>(), w, 1, true);
            for (d, s) in dry.iter_mut().zip(grid::shrunk(&seen, w, 1, true)) { *d &= s }
        }
        if more == 6 {
            let left = codes(&|k| dry[k] && (code[k] <= level - 10 * UNIT || code[k] >= level + more * UNIT));
            let mut levels = if left.len() as f32 > 0.05 * all as f32 { pooled(&left, false) } else { Vec::new() };
            // Level ice that this does not reach is that of other pools, each as far as it is the nearest.
            let even = left.iter().filter(|&&c| levels.iter().any(|l| (l - c).abs() <= UNIT)).count() as f32;
            if even > 0.6 * left.len() as f32 { levels.insert(0, level); height = stood(&code, w, |k| mine[k], &levels) }
        } else if north {
            // Pictures tell its waters, and the radar's own heights, which have ice more level than the bare ground, how high each lies. One that slopes is a
            // river.
            for k in 0..w * h { if dry[k] { let c = self.book.radar.at(x + (k % w) as i32, y + (k / w) as i32); if c > 0 { code[k] = c as i32 } } }
            for (part, [i0, j0, i1, j1]) in parts(&dry, w, h) {
                let own: HashSet<u32> = part.iter().copied().collect();
                let levels = pooled(&part.iter().map(|&k| code[k as usize]).collect::<Vec<_>>(), true);
                if part.len() < 12 || levels.is_empty() { for k in part { height[k as usize] = 0 } continue }
                let (wide, at) = (i1 - i0, |k: usize| (j0 + k / (i1 - i0)) * w + i0 + k % (i1 - i0));
                let stand = stood(&cut(&code, w, [i0, j0, i1, j1]), wide, |k| own.contains(&(at(k) as u32)), &levels);
                for (k, s) in stand.into_iter().enumerate() { if own.contains(&(at(k) as u32)) { height[at(k)] = s } }
            }
        }
        let wet: Vec<bool> = (0..w * h).map(|k| (dry[k] || lake[k]) && code[k] > height[k] - 10 * UNIT && code[k] < height[k] + more * UNIT).collect();
        // Ice that would hang over most of its own shore is that of another pool.
        for (part, _) in parts(&(0..w * h).map(|k| wet[k] && dry[k]).collect::<Vec<_>>(), w, h) {
            let mut near = HashSet::new();
            for &k in &part { for y in -3..=3i32 { for x in -3..=3i32 { if x * x + y * y <= 12 {
                let (i, j) = ((k as usize % w) as i32 + x, (k as usize / w) as i32 + y);
                if i >= 0 && j >= 0 && i < w as i32 && j < h as i32 && rim[j as usize * w + i as usize] { near.insert(j as usize * w + i as usize); }
            } } } }
            if near.is_empty() { continue }
            let shore: Vec<i32> = near.into_iter().map(|k| code[k]).collect();
            if middle(&mut shore.clone()) < part.iter().map(|&k| height[k as usize]).min().unwrap() - 2 * UNIT {
                let stand = standing(&part.iter().map(|&k| code[k as usize]).collect::<Vec<_>>(), &shore).0;
                for k in part { height[k as usize] = stand }
            }
        }
        if !wet.contains(&true) { return }
        let next = grid::nearest(|k| wet[k], w, h);
        let height: Vec<i32> = next.1.iter().map(|&k| height[k as usize]).collect();
        let fresh = grown(&(0..w * h).map(|k| wet[k] && dry[k]).collect::<Vec<_>>(), w);
        for k in 0..w * h { rim[k] &= fresh[k] && code[k] < height[k] && code[k] > height[k] - 10 * UNIT }
        // Other water beside it at another level tells that this one is wrong.
        if (0..w * h).filter(|&k| next.0[k] <= 12 && !mine[k] && kind[k] >= LAKE && (code[k] - height[k]).abs() > 6 * UNIT).count() > 12 { return }
        for k in (0..w * h).filter(|&k| wet[k] || rim[k]) {
            let q = (b[1] + k / w) * wide + b[0] + k % w;
            self.new[q] = height[k] as u16;
            if wet[k] { self.kinds[q] = LAKE }
        }
    }

    /// Lays the ground at some samples evenly between what stands around.
    fn evened(&mut self, dug: &[bool]) {
        let value = mend(&self.code.iter().map(|&c| c as f32).collect::<Vec<_>>(), dug, self.w);
        for (k, v) in value.into_iter().enumerate() {
            if v < INF && self.kind[k] != SEA && (self.owner[k] == 0 || dug[k]) { (self.new[k], self.kinds[k]) = (v.round() as u16, LAND) }
        }
    }
    /// Lays level ground where ponds lie side by side, over the dikes between them, in some part: as high as their water stands, and at the rim as the land
    /// beside it.
    pub fn plain(&mut self, ponds: &[bool], here: impl Fn(usize) -> bool) {
        let (w, h, n) = (self.w, self.h, ponds.len());
        let level: Vec<f32> = (0..n).map(|k| if ponds[k] { self.code[k] as f32 } else { 0.0 }).collect();
        let mean = |some: &dyn Fn(usize) -> bool, other: &[f32], wide: f64| {
            let blur = |of: &dyn Fn(usize) -> f32| grid::blurred(&(0..n).map(of).collect::<Vec<_>>(), w, wide, [grid::Past::Mirror; 2]);
            let (share, sum) = (blur(&|k| some(k) as u8 as f32), blur(&|k| if some(k) { level[k] } else { 0.0 }));
            (0..n).map(|k| if share[k] > 1e-3 { sum[k] / share[k] } else { other[k] }).collect::<Vec<f32>>()
        };
        let first = mean(&|k| ponds[k], &level, 6.0);
        let mut z = mean(&|k| ponds[k] && (level[k] - first[k]).abs() < 1.5 * U, &first, 6.0);  // Pits do not count,
        let own = mean(&|k| ponds[k], &level, 1.5);
        for k in 0..n { if ponds[k] && (own[k] - z[k]).abs() > 3.0 * U { z[k] = own[k] } }  // but a pond at another height keeps its own.
        let near = grown(&closed(ponds, w), w);
        let fields: Vec<bool> = (0..n).map(|k| ponds[k] || near[k] && self.kind[k] == LAND && (self.code[k] as f32 - z[k]).abs() < 3.0 * U).collect();
        let (far, next) = grid::nearest(|k| !fields[k], w, h);
        for k in 0..n { if fields[k] && here(k) {
            let next = next[k] as usize;
            let rim = if next < n && self.kind[next] == LAND { self.code[next] as f32 } else { z[k] + 1.0 }.clamp(z[k], z[k] + 3.0 * U);
            self.new[k] = (z[k] + (rim - z[k]) * (1.0 - (far[k] as f32).sqrt() / 6.0).max(0.0).powi(2)).round() as u16;
            self.kinds[k] = LAND;
        } }
    }
    /// What has changed, by patches.
    pub fn changes(&self) -> Told {
        let (w, h, n) = (self.w as i32, self.h as i32, N as i32);
        let mut out = Vec::new();
        for key in patches(&[self.x0, self.y0, self.x0 + w - 1, self.y0 + h - 1]) {
            let (x, y) = place(key);
            let (mut c, i0, i1) = (Change::default(), self.x0.max(x * n), (self.x0 + w).min((x + 1) * n));
            for j in self.y0.max(y * n)..(self.y0 + h).min((y + 1) * n) {
                let row = (j - self.y0) as usize * self.w + (i0 - self.x0) as usize;
                let span = row..row + (i1 - i0) as usize;
                if self.new[span.clone()] == self.code[span.clone()] && self.kinds[span.clone()] == self.kind[span.clone()] { continue }
                for k in span.filter(|&k| self.new[k] != self.code[k] || self.kinds[k] != self.kind[k]) {
                    c.at.push(((j - y * n) * n + i0 - x * n) as u32 + (k - row) as u32);
                    c.code.push(if self.kinds[k] == SEA { 0 } else { self.new[k] });
                    c.kind.push(self.kinds[k]);
                }
            }
            c.at.shrink_to_fit();
            c.code.shrink_to_fit();
            c.kind.shrink_to_fit();
            if !c.at.is_empty() { out.push((key, c)) }
        }
        out
    }
}
/// The parts of a mask, each with its box.
fn parts(some: &[bool], w: usize, h: usize) -> Vec<(Vec<u32>, [usize; 4])> {
    let mut taken: Vec<u8> = some.iter().map(|&s| if s { 0 } else { 1 }).collect();
    let mut out = Vec::new();
    for first in 0..w * h {
        if taken[first] != 0 { continue }
        let (mut own, mut at, mut b) = (vec![first as u32], 0, [w, h, 0, 0]);
        taken[first] = 1;
        while at < own.len() {
            let k = own[at] as usize;
            at += 1;
            b = [b[0].min(k % w), b[1].min(k / w), b[2].max(k % w + 1), b[3].max(k / w + 1)];
            for q in grid::around(k, w, h) { if taken[q] == 0 { taken[q] = 1; own.push(q as u32) } }
        }
        out.push((own, b));
    }
    out
}

/// The heights at which the ice of a lake lies: the middle one if most of it lies within 4 m of that, unless it is known to be `clear`, and those of the pools
/// in what this does not reach, more than 4 m from each other, if most of that lies level too.
pub fn pooled(codes: &[i32], clear: bool) -> Vec<i32> {
    let (mut all, mut out) = (codes.to_vec(), Vec::new());
    if all.is_empty() { return out }
    let level = middle(&mut all);
    if !clear && all.iter().filter(|&&c| (c - level).abs() <= 4 * UNIT).count() as f32 >= 0.6 * all.len() as f32 {
        out.push(level);
        all.retain(|&c| c < level - 10 * UNIT || c > level + 6 * UNIT);
    }
    let (one, mut few) = (out.len(), 100.max(all.len() / 100));
    if clear { few = few.min(20.max(all.len() / 20)) }
    all.sort_unstable();
    let mut left = all.clone();
    while !left.is_empty() {
        let (mut end, mut best) = (0, (0, 0));
        for i in 0..left.len() { while end < left.len() && left[end] <= left[i] + 2 * UNIT { end += 1 } if end - i > best.0 { best = (end - i, i) } }
        if !out.is_empty() && best.0 < few { break }
        let level = left[best.1 + best.0 / 2];
        out.push(level);
        left.retain(|&c| (c - level).abs() > 4 * UNIT);
    }
    if (all.iter().filter(|&&c| out[one..].iter().any(|l| (l - c).abs() <= UNIT)).count() as f32) < 0.6 * all.len() as f32 { out.truncate(one) }
    out
}
/// How high the pools of a lake stand all over a window: each as far as it is the nearest that some sample lies level with.
pub fn stood(code: &[i32], w: usize, some: impl Fn(usize) -> bool, levels: &[i32]) -> Vec<i32> {
    let of = |k: usize| levels.iter().rposition(|l| (l - code[k]).abs() <= UNIT).map_or(0, |i| i as u8 + 1);
    let pool: Vec<u8> = (0..code.len()).map(|k| if some(k) { of(k) } else { 0 }).collect();
    grid::nearest(|k| pool[k] > 0, w, code.len() / w).1.into_iter().map(|k| levels[if k == NONE { 0 } else { pool[k as usize] as usize - 1 }]).collect()
}
/// How high a lake stands by the codes of its ice and of the land at its shore, and by how many metres its ice may lie higher: as much of the ice if that is
/// level and reaches the shore, but not over most of it, or as the lowest shore, but no lower than its bed, if this lies under the shore.
fn standing(ice: &[i32], shore: &[i32]) -> (i32, i32) {
    let mut count = BTreeMap::<i32, usize>::new();
    for &c in ice { *count.entry(c).or_default() += 1 }
    let top = count.iter().rev().max_by_key(|c| c.1).map_or(0, |c| *c.0);
    let share = |of: &[i32], p: f64, none: f32| if of.is_empty() { none } else { grid::percentile(&mut of.iter().map(|&c| c as f32).collect::<Vec<_>>(), p) };
    let (bed, low, mean) = (share(ice, 10.0, 0.0), share(shore, 10.0, 0.0), share(shore, 50.0, 65535.0));
    let level = ice.iter().filter(|&&c| (c - top).abs() <= UNIT).count() as f32 > 0.3 * ice.len() as f32;
    if level && low <= top as f32 + 2.0 * U && mean >= top as f32 - 2.0 * U { return (top, 6) }
    (if mean >= bed { low.max(bed) } else { low } as i32, 25)
}

/// What has become of patches.
type Told = Vec<(usize, Change)>;
/// A part of the lattice as satellites saw it.
fn at_first<'a>(e: &'a Earth, book: &'a Book, b: [i32; 4]) -> View<'a> { View::new(e, book, e.first_seen(b[0], b[1], b[2], b[3])) }
/// The box of some places, grown by so many samples.
fn about_all(places: &[[f64; 2]], more: i32) -> [i32; 4] {
    let of = |c: usize| places.iter().map(move |p| p[c]);
    let ([x0, y0], [x1, y1]) = ([0, 1].map(|c| of(c).fold(f64::MAX, f64::min) as i32 - more), [0, 1].map(|c| of(c).fold(f64::MIN, f64::max) as i32 + more));
    [x0, y0, x1, y1]
}
/// How many samples of an outline are no sea, how many water and how many land, as `kinds` gives those of patches.
fn tally<'k>(book: &Book, n: u32, b: [i32; 4], patch: impl Fn(i32, i32) -> &'k Option<Arc<Patch>>) -> [usize; 3] {
    let mut out = [0; 3];
    if b[0] >= b[2] || b[1] >= b[3] { return out }
    book.runs(n, b[0], b[1], (b[2] - b[0]) as usize, (b[3] - b[1]) as usize, |j, from, to| {
        let (y, mut x, end) = (b[1] + j as i32, b[0] + from as i32, b[0] + to as i32);
        while x < end {
            let (px, stop) = (x.div_euclid(N as i32), end.min((x.div_euclid(N as i32) + 1) * N as i32));
            if let Some(p) = patch(px, y.div_euclid(N as i32)) {
                let row = y.rem_euclid(N as i32) as usize * N + (x - px * N as i32) as usize;
                for &k in p.kinds(row, (stop - x) as usize) { for (o, is) in out.iter_mut().zip([k != SEA, k >= LAKE, k == LAND]) { *o += is as usize } }
            }
            x = stop;
        }
    });
    out
}
/// Whether a natural lake asks for water, by the tally of its samples.
fn dull(book: &Book, n: u32, [all, wet, dry]: [usize; 3]) -> bool {
    book.raised.contains_key(&n) || all > 0 && (10 * wet <= all || book.area[n as usize] >= 8.0 && dry as f32 > 0.3 * all as f32)
}

/// Treats the lakes whose middle lies in a patch, and the ponds there that no book knows where most are people's. Gives what changes, and the reservoirs that
/// go on too far.
fn common<'k>(e: &Earth, book: &Book, key: usize, patch: &(dyn Fn(i32, i32) -> &'k Option<Arc<Patch>> + 'k), lakes: &[u32]) -> (Told, Vec<u32>) {
    let ((px, py), n) = (place(key), N as i32);
    let window = |b: [i32; 4], more: i32| e.window(b[0] - more, b[1] - more, b[2] + more, b[3] + more, |x, y| patch(x, y).clone());
    let (mut told, mut far, pictures) = (Vec::new(), Vec::new(), RefCell::new(HashMap::new()));
    let wet = |b: [i32; 4]| {
        let mut held = pictures.borrow_mut();
        let read = |x: i32, y: i32| e.wet(x * n, y * n, (x + 1) * n, (y + 1) * n);
        let (w, mut out) = ((b[2] - b[0]) as usize, vec![0; ((b[2] - b[0]) * (b[3] - b[1])) as usize]);
        for y in b[1]..b[3] { for x in b[0].div_euclid(n)..=(b[2] - 1).div_euclid(n) {
            let p = held.entry((x, y.div_euclid(n))).or_insert_with(|| read(x, y.div_euclid(n)));
            let (from, to) = (b[0].max(x * n), b[2].min((x + 1) * n));
            let (at, count) = (y.rem_euclid(n) as usize * N + (from - x * n) as usize, (to - from) as usize);
            out[(y - b[1]) as usize * w + (from - b[0]) as usize..][..count].copy_from_slice(&p[at..at + count]);
        } }
        out
    };
    // Frozen ones each in a window of its own, for which many share a raster of all owners; the others together.
    let [x, y] = [px * n, py * n];
    let frozen: Vec<u32> = lakes.iter().copied().filter(|&l| !book.made(l) && dull(book, l, tally(book, l, book.bounds[l as usize], patch))).collect();
    let owners = if frozen.len() > 8 { book.owner(x - 64, y - 64, N + 128, N + 128) } else { Vec::new() };
    for l in frozen {
        let w = window(book.bounds[l as usize], 4);
        let (i, j) = (w.x0 - x + 64, w.y0 - y + 64);
        let b = [i, j, i + w.w as i32, j + w.h as i32];
        let alone = owners.is_empty() || i.min(j) < 0 || b[2].max(b[3]) > n + 128;
        let own = if alone { book.owner(w.x0, w.y0, w.w, w.h) } else { cut(&owners, N + 128, b.map(|v| v as usize)) };
        let mut v = View::bare(e, book, w, own);
        v.freeze(l, &wet);
        told.extend(v.changes());
    }
    drop(owners);
    let made: Vec<u32> = lakes.iter().copied().filter(|&l| book.made(l)).collect();
    let ponds = book.share(e.globe(x as f64 + N as f64 / 2.0, y as f64 + N as f64 / 2.0)) < 0.5 && patch(px, py).as_ref().is_some_and(|p| p.dry());
    if made.is_empty() && !ponds { return (told, far) }
    let first = if ponds { [x, y, x + n, y + n] } else { [i32::MAX, i32::MAX, i32::MIN, i32::MIN] };
    let all = made.iter().map(|&l| book.bounds[l as usize]).fold(first, |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    let mut v = View::new(e, book, window(all, RIM));
    for l in made { if !v.drain(l, false) { far.push(l) } }
    if ponds {
        let [i, j] = [(x - v.x0) as usize, (y - v.y0) as usize];
        let p = v.strays([i, j, i + N, j + N]);
        let mut out = Pieces { all: Vec::new(), begin: vec![0] };
        for a in p.each() {
            let [i, j] = spot(a[0] as usize, v.w);
            let dug = book.carved(e.globe((v.x0 + i) as f64, (v.y0 + j) as f64), metres(v.code[a[0] as usize]), INF);
            if !dug { out.all.extend(a); out.begin.push(out.all.len()) }
        }
        if !out.all.is_empty() { v.dry(&out, &STRAY, &[]); }
    }
    told.extend(v.changes());
    (told, far)
}
/// Treats one great lake.
fn single(e: &Earth, book: &Book, n: u32) -> Told {
    let b = book.bounds[n as usize];
    let mut v = at_first(e, book, [b[0] - RIM, b[1] - RIM, b[2] + RIM, b[3] + RIM]);
    if book.made(n) { v.drain(n, true); } else { v.freeze(n, &|b| e.wet(b[0], b[1], b[2], b[3])) }
    v.changes()
}
/// A basin or a district cut up into fish ponds.
pub fn ponded(l: &Edit) -> bool { l.words.get(4).is_some_and(|word| word == "ponds") }
/// Fills a hollow that people drained, by a place in it, the metres at which it stood, and how high the dikes in it are that drown.
pub fn full(e: &Earth, l: &Edit) -> Told {
    let ([x, y], level) = (e.cell(l.number(0), l.number(1)).map(|v| v as i32), code_of(l.number(2)));
    let (dike, mut more) = (level - 1.0 + l.number(3) as f32 * U, 500);
    let read = if ponded(l) { Earth::seen } else { Earth::first_seen };
    loop {
        let p = read(e, x - more, y - more, x + more, y + more);
        let (w, h) = (p.w, p.h);
        let mut low: Vec<bool> = p.code.iter().zip(&p.kind).map(|(&c, &k)| (c as f32) < level && k != SEA).collect();
        if l.number(3) > 0.0 {
            let solid = broad(&low.iter().map(|l| !l).collect::<Vec<_>>(), w);
            for k in 0..w * h { low[k] |= !solid[k] && (p.code[k] as f32) < dike }
        }
        if ponded(l) {
            // Keep to the basin, for narrow channels lead out onto the delta.
            for k in 0..w * h { low[k] &= p.kind[k] == LAND || p.kind[k] == LAKE }
            low = broad(&low, w);
        }
        for k in 0..w { (low[k], low[(h - 1) * w + k]) = (false, false) }
        for row in low.chunks_exact_mut(w) { (row[0], row[w - 1]) = (false, false) }
        let mut todo = vec![(more as usize * w + more as usize) as u32];
        low[todo[0] as usize] = false;
        spread(&mut todo, 0, w, |_, q| std::mem::take(&mut low[q]));
        let b = boxed(&todo, w, 0);
        if b[0].min(b[1]) <= 1 || b[2].max(b[3]) >= w as i32 - 1 { more *= 2; continue }
        let mut out = BTreeMap::<usize, Vec<u32>>::new();
        for k in todo {
            let ([i, j], n) = (spot(k as usize, w), N as i32);
            let (i, j) = (x - more + i, y - more + j);
            out.entry(key(i / n, j / n)).or_default().push((j % n * n + i % n) as u32)
        }
        return out.into_iter().map(|(k, mut at)| {
            at.sort_unstable();
            (k, Change { code: vec![level as u16; at.len()], kind: vec![LAKE; at.len()], at })
        }).collect();
    }
}
/// Closes a canal.
fn closed_canal(e: &Earth, book: &Book, (reach, line): &(f64, Vec<[f64; 2]>)) -> Told {
    let mut v = at_first(e, book, about_all(line, 40));
    let mut dug = vec![false; v.code.len()];
    let told = *reach > 0.0;
    for k in v.along(line, if told { *reach } else { 20.0 }).into_iter().map(|k| k as usize) {
        dug[k] = if told { v.kind[k] != SEA } else { v.owner[k] == 0 && v.kind[k] >= LAKE }
    }
    v.evened(&dug);
    v.changes()
}
/// A window about an outline of places, with so many samples beside it, and what of it lies within and is no sea.
fn outlined<'a>(e: &'a Earth, book: &'a Book, l: &Edit, more: i32) -> (View<'a>, Vec<bool>) {
    let line = places_of(e, l, 0);
    let b = about_all(&line, more);
    let v = at_first(e, book, [b[0], b[1], b[2] + 1, b[3] + 1]);
    let (mut across, mut out) = (Crossings::new(v.x0, v.y0, v.w, v.h, PARTS), vec![false; v.code.len()]);
    let at: Vec<[i32; 2]> = line.iter().map(|p| p.map(|v| (v * PARTS as f64).round() as i32)).collect();
    for k in 0..at.len() { across.add(at[k], at[(k + 1) % at.len()]) }
    across.runs(|j, a, b| for k in j * v.w + a..j * v.w + b { out[k] = v.kind[k] != SEA });
    (v, out)
}
/// The places of a line of the list from a word on.
fn places_of(e: &Earth, l: &Edit, from: usize) -> Vec<[f64; 2]> { l.numbers()[from..].chunks_exact(2).map(|p| e.cell(p[0], p[1])).collect() }
/// The box of a country that is told by its south, north, west and east, with so many samples beside it.
fn country(e: &Earth, b: &[f64], more: i32) -> [i32; 4] {
    about_all(&(0..81).map(|k| e.cell(b[0] + (b[1] - b[0]) * (k / 9) as f64 / 8.0, b[2] + (b[3] - b[2]) * (k % 9) as f64 / 8.0)).collect::<Vec<_>>(), more)
}
/// The same, and what of it lies in the country, asked at every few samples.
pub fn within(e: &Earth, b: &[f64], more: i32) -> ([i32; 4], Vec<bool>) {
    let [x0, y0, x1, y1] = country(e, b, more);
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let here = |p: [f64; 2]| p[0] > b[0] && p[0] < b[1] && p[1] > b[2] && p[1] < b[3];
    let rows = par::map(h.div_ceil(4), |j| {
        let row: Vec<bool> = (0..w.div_ceil(4)).map(|i| here(e.globe((x0 + 4 * i as i32) as f64, (y0 + 4 * j as i32) as f64))).collect();
        (0..w).map(|i| row[i / 4]).collect::<Vec<_>>()
    });
    ([x0, y0, x1, y1], (0..h).flat_map(|j| rows[j / 4].iter().copied()).collect())
}
/// Leaves flat ground where ponds were, or what the radar saw there if a map drew them.
fn dried(e: &Earth, book: &Book, l: &Edit) -> Told {
    const SIDE: i32 = 1024;
    let (b, more) = (l.numbers(), 64);
    let (part, here) = within(e, &b, 0);
    let (wide, least) = ((part[2] - part[0]) as usize, b.get(4).map_or(0.0, |&m| code_of(m)));
    let across = (part[2] - part[0] + SIDE - 1) / SIDE;
    par::map((across * ((part[3] - part[1] + SIDE - 1) / SIDE)) as usize, |t| {
        let (x, y) = (part[0] + t as i32 % across * SIDE, part[1] + t as i32 / across * SIDE);
        let of = |i: i32, j: i32| i >= part[0] && j >= part[1] && i < part[2] && j < part[3] && here[(j - part[1]) as usize * wide + (i - part[0]) as usize];
        let now = e.seen(x - more, y - more, x + SIDE + more, y + SIDE + more);
        let of = |k: usize| { let [i, j] = spot(k, now.w); of(now.x0 + i, now.y0 + j) };
        let ponds: Vec<bool> = (0..now.kind.len()).map(|k| now.kind[k] >= LAKE && now.code[k] as f32 > least && of(k)).collect();
        if !ponds.contains(&true) { return Vec::new() }
        let first = e.first_seen(x - more, y - more, x + SIDE + more, y + SIDE + more);
        let (mut v, m) = (View::new(e, book, now), more as usize);
        let own = |k: usize, w: usize| (m..m + SIDE as usize).contains(&(k % w)) && (m..m + SIDE as usize).contains(&(k / w));
        let w = v.w;
        v.plain(&(0..ponds.len()).map(|k| ponds[k] && first.kind[k] != LAND).collect::<Vec<_>>(), |k| own(k, w));
        for k in 0..ponds.len() { if ponds[k] && first.kind[k] == LAND && own(k, w) { v.new[k] = first.code[k]; v.kinds[k] = LAND } }
        v.changes()
    }).concat()
}
/// Lets the sea into a country that lies below it, over its dikes.
fn tide(e: &Earth, book: &Book, l: &Edit) -> Told {
    let (part, here) = within(e, &l.numbers(), 0);
    let (mut v, sea) = (at_first(e, book, part), ZERO as i32);
    let (w, h, n) = (v.w, v.h, here.len());
    let code = |k: usize| v.code[k] as i32;
    let mut low: Vec<bool> = (0..n).map(|k| here[k] && (v.kind[k] == SEA || code(k) < sea - 2)).collect();
    let solid = broad(&low.iter().map(|l| !l).collect::<Vec<_>>(), w);
    for k in 0..n { low[k] |= here[k] && !solid[k] && code(k) < sea + 32 }  // A dike.
    let wet = |k: usize| here[k] && v.kind[k] >= LAKE && code(k) < sea + 4 && k % w > 0 && k % w < w - 1 && k / w > 0 && k / w < h - 1;
    let mut todo: Vec<u32> = (0..n).filter(|&k| low[k] && wet(k)).map(|k| k as u32).collect();
    spread(&mut todo, 0, w, |_, q| { let new = !low[q] && wet(q); low[q] |= new; new });
    for k in 0..n { if low[k] && v.kind[k] != SEA { v.new[k] = 0; v.kinds[k] = SEA } }
    v.changes()
}
/// Takes a summit from the shuttle, or a whole island where the source errs from the shore on, which GEBCO draws where the shuttle never flew.
fn top(e: &Earth, book: &Book, l: &Edit) -> Told {
    let (b, [x, y]) = (l.numbers(), e.cell(l.number(0), l.number(1)).map(|v| v as i32));
    let (reach, low, summit) = (b[2] as i32, b[3] as f32, b[4] as f32);
    let mut v = at_first(e, book, [x - reach, y - reach, x + reach, y + reach]);
    let (w, n) = (v.w, v.code.len());
    let high: Vec<f32> = (0..n).map(|k| if v.kind[k] == SEA { 0.0 } else { metres(v.code[k]) }).collect();
    let asked = |k: usize| high[k] > low || low == 0.0;
    let mut seen = high.clone();
    book.shuttle.within(v.x0, v.y0, w, v.h, |k, c| seen[k] = metres(c));
    let off = |k: usize| [((k % w) as i32 - reach) as f32, ((k / w) as i32 - reach) as f32];
    let far = |k: usize| off(k)[0].hypot(off(k)[1]);
    if low > 0.0 {
        // Where the shuttle saw nothing it tells of pits.
        let pit = grown(&(0..n).map(|k| asked(k) && seen[k] < high[k] - 400.0).collect::<Vec<_>>(), w);
        for k in 0..n { if pit[k] { seen[k] = high[k] } }
        // The faces and ridges of a summit that no radar saw, by the metres from it.
        if (0..n).filter(|&k| asked(k) && far(k) < 3.0).map(|k| seen[k]).fold(f32::MIN, f32::max) < summit - 1000.0 {
            for k in 0..n { let [x, y] = off(k); seen[k] = seen[k].max(summit - METRES * far(k) * (0.9 + 0.35 * (2.0 * y.atan2(x) + 0.6).sin().abs())) }
        }
    }
    if let Some(&flat) = b.get(5) { for k in 0..n { seen[k] = seen[k].max(summit - 3.5 * (METRES * far(k) - flat as f32).max(0.0)) } }
    let most = (0..n).filter(|&k| asked(k)).map(|k| seen[k]).fold(f32::MIN, f32::max);
    for k in 0..n { if asked(k) {
        let z = seen[k] + (summit - most) * ((seen[k] - low) / (most - low)).clamp(0.0, 1.0).powi(2);
        if v.kind[k] != LAND && !(low == 0.0 && z > 3.0) { continue }
        let new = high[k] + if low > 0.0 { ((high[k] - low) / 200.0).clamp(0.0, 1.0) } else { 1.0 } * (z - high[k]);
        v.new[k] = code_of(new.max(0.5) as f64).round() as u16;
        v.kinds[k] = LAND;
    } }
    v.changes()
}

/// Lays what jobs have changed on the patches that are due. As this is the first rule, nothing needs to be unpacked for it.
fn put(e: &mut Earth, told: Vec<Told>, due: &HashSet<usize>) {
    let mut by = BTreeMap::<usize, Vec<Change>>::new();
    for (key, c) in told.into_iter().flatten() { if due.contains(&key) { by.entry(key).or_default().push(c) } }
    for (key, all) in &mut by { if let Some(c) = e.laid.get(key) { all.insert(0, (**c).clone()) } }
    let by: Vec<(usize, Vec<Change>)> = by.into_iter().collect();
    e.lay(par::map_of(&by, |(k, all)| (*k, Change::merged(all))));
}
/// What the lists name, as far as it lies `near` what is due.
fn listed(e: &Earth, book: &Book, edits: &[Edit], near: impl Fn([i32; 4]) -> bool) -> Vec<Told> {
    let mut told: Vec<Told> = Vec::new();
    for (&l, m) in book.mouths.iter().filter(|m| !book.made(*m.0)) {
        // The reservoir that the book has as part of a natural lake, beyond the mouth of this.
        let b = about_all(&[m[0], m[1], book.fact(l).dam.map(|v| v as f64)], SHORE as i32 + 200);
        if !near(b) { continue }
        let mut v = View::new(e, book, e.seen(b[0], b[1], b[2], b[3]));
        v.drain(l, false);
        told.push(v.changes());
    }
    let canals: Vec<_> = book.canals.iter().filter(|c| near(about_all(&c.1, 40))).collect();
    told.extend(par::map(canals.len(), |k| closed_canal(e, book, canals[k])));
    let mut each = |verb: &str, place: &dyn Fn(&Edit) -> [i32; 4], make: &(dyn Fn(&Edit) -> Told + Sync)| {
        let some: Vec<&Edit> = edits::of(edits, verb).filter(|l| near(place(l))).collect();
        told.extend(par::map(some.len(), |k| make(some[k])));
    };
    let outline = |l: &Edit| about_all(&places_of(e, l, 0), 4);
    let land = |l: &Edit| country(e, &l.numbers(), 8);
    let spot = |l: &Edit, r: i32| { let [x, y] = e.cell(l.number(0), l.number(1)).map(|v| v as i32); [x - r, y - r, x + r, y + r] };
    each("level", &outline, &|l| { let (mut v, dug) = outlined(e, book, l, 4); v.evened(&dug); v.changes() });
    each("tide", &land, &|l| tide(e, book, l));
    each("still", &land, &|l| {
        let (part, here) = within(e, &l.numbers(), 8);
        let mut v = at_first(e, book, part);
        for k in 0..here.len() { if here[k] && v.kind[k] == RIVER { v.kinds[k] = LAKE } }
        v.changes()
    });
    each("fill", &|l| spot(l, 5000), &|l| if ponded(l) { Vec::new() } else { full(e, l) });
    each("dry", &land, &|l| dried(e, book, l));
    each("sea", &outline, &|l| {
        let (mut v, some) = outlined(e, book, l, 2);
        // The water about it is a lake's where there is no sea.
        let mut lake: Vec<u16> = (0..some.len()).filter(|&k| v.kind[k] == LAKE).map(|k| v.code[k]).collect();
        lake.sort_unstable();
        let water = if v.kind.contains(&SEA) || lake.is_empty() { (0, SEA) } else { (lake[lake.len() / 2], LAKE) };
        for k in 0..some.len() { if some[k] { (v.new[k], v.kinds[k]) = water } }
        v.changes()
    });
    each("top", &|l| spot(l, l.number(2) as i32), &|l| top(e, book, l));
    told
}
/// Samples of the windows of great lakes that are worked on at once.
const ROOM: usize = 100_000_000;
/// The first rule: what it finds is as satellites saw it.
pub fn run(e: &mut Earth, book: &Book, edits: &[Edit], due: &[usize]) {
    let (n, set) = (N as i32, due.iter().copied().collect::<HashSet<_>>());
    // By patches the lakes about those that are due whose middle they hold, and the great ones by themselves. Reservoirs of a patch go together, for one may
    // take water that lies between two, and a pond may reach over from beside. So a patch comes out the same whatever else is due.
    let (mut jobs, mut great) = (BTreeMap::<usize, Vec<u32>>::new(), BTreeMap::<u32, [usize; 3]>::new());
    for &k in due { let (x, y) = place(k); for b in patches(&[x * n - 1, y * n - 1, (x + 1) * n, (y + 1) * n]) { jobs.entry(b).or_default(); } }
    let home = |l: u32| {
        let b = book.bounds[l as usize];
        ((b[2] - b[0]).max(b[3] - b[1]) <= GREAT).then(|| key((b[0] + b[2]) / 2 / n, (b[1] + b[3]) / 2 / n))
    };
    let mut some = par::map(due.len(), |k| { let (x, y) = place(due[k]); book.touching(x * n - 64, y * n - 64, (x + 1) * n + 64, (y + 1) * n + 64) }).concat();
    some.sort_unstable();
    some.dedup();
    let mut dammed = HashSet::new();
    for l in some { match home(l) {
        Some(k) if book.made(l) => { dammed.insert(k); }
        Some(k) => jobs.entry(k).or_default().push(l),
        None => { if !book.made(l) { for k in patches(&book.bounds[l as usize]) { jobs.entry(k).or_default(); } } great.insert(l, [0; 3]); }
    } }
    for k in dammed { jobs.entry(k).or_default().extend(book.about(k).iter().filter(|&&l| book.made(l) && home(l) == Some(k))) }
    let (keys, wide): (Vec<usize>, Vec<u32>) = (jobs.keys().copied().collect(), great.keys().copied().filter(|&l| !book.made(l)).collect());
    let earth = &*e;
    let done = sweep(&keys, |_, _| OnceLock::new(), |key, nine| {
        let (x, y) = place(key);
        let patch = |i: i32, j: i32| nine[((j - y + 1) * 3 + i - x + 1) as usize].get_or_init(|| earth.first(i, j));
        let (told, far) = common(earth, book, key, &patch, &jobs[&key]);
        let told: Told = told.into_iter().filter(|t| set.contains(&t.0)).collect();
        let part = |b: [i32; 4]| [b[0].max(x * n), b[1].max(y * n), b[2].min((x + 1) * n), b[3].min((y + 1) * n)];
        (told, far, wide.iter().map(|&l| (l, tally(book, l, part(book.bounds[l as usize]), patch))).filter(|t| t.1[0] > 0).collect::<Vec<_>>())
    });
    let (mut all, mut later) = (Vec::with_capacity(done.len()), Vec::new());
    for (told, far, parts) in done {
        all.push(told);
        later.extend(far);
        for (l, t) in parts { for (g, t) in great.get_mut(&l).unwrap().iter_mut().zip(t) { *g += t } }
    }
    later.extend(great.into_iter().filter(|&(l, t)| book.made(l) || dull(book, l, t)).map(|g| g.0));
    // The largest first, and no more at once than there is memory for. Where two take the same water the larger has the last word.
    let size = |l: u32| { let b = book.bounds[l as usize]; ((b[2] - b[0] + 2 * RIM) as usize * (b[3] - b[1] + 2 * RIM) as usize).min(ROOM) };
    later.sort_by_key(|&l| Reverse(size(l)));
    let (held, freed) = (Mutex::new(0), Condvar::new());
    let told = par::map(later.len(), |k| {
        let own = size(later[k]);
        *freed.wait_while(held.lock().unwrap(), |h| *h + own > ROOM).unwrap() += own;
        let told: Told = single(earth, book, later[k]).into_iter().filter(|t| set.contains(&t.0)).collect();
        *held.lock().unwrap() -= own;
        freed.notify_all();
        told
    });
    all.extend(told.into_iter().rev());
    put(e, all, &set);
    let told = listed(e, book, edits, |b| patches(&b).any(|k| set.contains(&k)));
    put(e, told, &set);
}
