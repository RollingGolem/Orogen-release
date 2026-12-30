//! The ground of the Earth as the rules see it: patches of 2048² samples of 64 m, as satellites measured them and as the rules have left them so far.
use crate::worldgen::earth::{layers::{Layers, MORE, PATCH, Runs, SHARES, halved}, sheet::{self, Sheet}, wet::AS_IS};
use std::cell::UnsafeCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Once, OnceLock};

/// Samples to a side of a patch, the first of them on its edge, and patches to a side of the sheet. Rows run from the south.
pub const N: usize = 2048;
pub const GRID: usize = 256;
/// Metres of the sheet from sample to sample.
pub const CELL: f64 = 64.0;
/// A code is 1 + the quarter metres above `FLOOR`, and `ZERO` that of the level of the sea. Samples of the sea have 0 in a patch and `ZERO` in a window.
pub const UNIT: i32 = 4;
pub const FLOOR: i32 = -500;
pub const ZERO: u16 = (1 - FLOOR * UNIT) as u16;
/// What a sample is. The last is dry land below the sea that the sea does not reach.
pub const LAND: u8 = 0;
pub const SEA: u8 = 1;
pub const LAKE: u8 = 2;
pub const RIVER: u8 = 3;
pub const SUNKEN: u8 = 4;

pub fn metres(code: u16) -> f32 { (code as i32 - ZERO as i32) as f32 / UNIT as f32 }

/// Samples to a side of the tiles of a patch, and how many it has.
const T: usize = 256;
const TILES: usize = 64;
/// The tile of a patch in which a sample lies.
#[inline(always)] fn tile(a: usize) -> usize { a / N / T * 8 + a % N / T }
/// The first sample of one of its rows.
#[inline(always)] fn corner(t: usize, j: usize) -> usize { (t / 8 * T + j) * N + t % 8 * T }

/// A raster of plain numbers whose tiles are written one by one, each as a whole before anybody reads it.
struct Room<V>(Box<[UnsafeCell<V>]>);
unsafe impl<V: Send + Sync> Sync for Room<V> {}
impl<V: Copy> Room<V> {
    #[allow(clippy::uninit_vec)]
    fn new() -> Self { let mut all = Vec::with_capacity(N * N); unsafe { all.set_len(N * N) } Room(all.into_boxed_slice()) }
    #[inline(always)] fn cells(&self, a: usize, n: usize) -> &[V] { let c = &self.0[a..a + n]; unsafe { std::slice::from_raw_parts(c.as_ptr().cast(), n) } }
    /// The rows of a tile. Only who unpacks it may ask, once.
    #[allow(clippy::mut_from_ref)]
    fn rows(&self, t: usize) -> impl Iterator<Item = &mut [V]> { (0..T).map(move |j| { let c = &self.0[corner(t, j)..][..T]; unsafe { std::slice::from_raw_parts_mut(c[0].get(), T) } }) }
}

impl<V> From<Room<V>> for Vec<V> { fn from(r: Room<V>) -> Vec<V> { unsafe { std::mem::transmute::<Box<[UnsafeCell<V>]>, Box<[V]>>(r.0) }.into_vec() } }

/// What a patch is unpacked from: what satellites saw, what the last bake left, or another patch, or nothing but sea, with what the rules have changed so far.
enum Source { First(Arc<Layers>), Left(Arc<Layers>), Laid(Option<Arc<Patch>>, Arc<Change>) }
/// The kinds and the codes of a patch. A tile of it is unpacked when somebody first looks there: its kinds, and its heights only once one of them is asked for.
/// `seen` tells of a tile what all of it is, if it is all one.
pub struct Patch { key: usize, source: Source, above: OnceLock<Option<Vec<i32>>>, kind: Room<u8>, code: Room<u16>, seen: [OnceLock<Option<u8>>; TILES], known: [Once; TILES] }
/// A part of the lattice, by the number of its first column and row from the south-west corner of the sheet.
#[derive(Clone)] pub struct Window { pub x0: i32, pub y0: i32, pub w: usize, pub h: usize, pub code: Vec<u16>, pub kind: Vec<u8> }

/// What of a patch differs from what satellites saw.
#[derive(Clone, Default)] pub struct Change { pub at: Vec<u32>, pub code: Vec<u16>, pub kind: Vec<u8> }

/// How many patches are kept.
const KEPT: usize = 256;
type Held = (HashMap<(bool, usize), Option<Arc<Patch>>>, VecDeque<(bool, usize)>);

/// `laid` holds what the rules have made of patches so far, each against what satellites saw. Of patches that they do not go over `afresh` it is what the last bake left.
pub struct Earth { pub root: String, pub sheet: Sheet, pub layers: Arc<Layers>, pub laid: HashMap<usize, Arc<Change>>, afresh: Vec<bool>, held: Mutex<Held> }

/// The code of a height in 64ths of a metre.
#[inline(always)] fn height(z: i32) -> u16 { ((z + 8 >> 4) + ZERO as i32) as u16 }
impl Patch {
    fn new(key: usize, source: Source) -> Patch {
        Patch { key, source, above: OnceLock::new(), kind: Room::new(), code: Room::new(), seen: [const { OnceLock::new() }; TILES], known: [const { Once::new() }; TILES] }
    }
    /// Unpacks the kinds of a tile, and the codes that are told with them unless all of it is one. For heights 0 stands meanwhile. Tells what all of it is.
    fn look(&self, t: usize) -> Option<u8> { *self.seen[t].get_or_init(|| match &self.source {
        Source::First(l) => self.unpack(t, l, false, None),
        Source::Left(l) => self.unpack(t, l, true, None),
        Source::Laid(under, change) => {
            let plain = under.as_ref().map_or(Some(SEA), |p| p.look(t));
            let mut rows: Vec<_> = self.kind.rows(t).collect();
            for (j, row) in rows.iter_mut().enumerate() { match (plain, under) { (Some(k), _) => row.fill(k), (_, Some(p)) => row.copy_from_slice(p.kind.cells(corner(t, j), T)), _ => {} } }
            let mut any = false;
            change.within(t, |i, j, k| { any = true; rows[j][i] = change.kind[k] });
            plain.filter(|_| !any)
        }
    }) }
    /// Does so from the layers, and with the heights if the `land` is at hand.
    fn unpack(&self, t: usize, layers: &Layers, left: bool, land: Option<&[i32]>) -> Option<u8> {
        let mut rows = self.kind.rows(t).zip(self.code.rows(t));
        let mut heights = land.map(|z| z.chunks_exact(T));
        let mut measured = move |codes: &mut [u16]| if let Some(z) = &mut heights { for (c, &z) in codes.iter_mut().zip(z.next().unwrap()) { *c = height(z) } };
        let runs = match layers.runs(self.key, t, left) { Ok(runs) => runs, Err(k) => { for (kinds, codes) in rows { kinds.fill(k); measured(codes) } return Some(k) } };
        let (mut kinds, mut codes) = ([0u8; T + MORE], [0u16; T + MORE]);
        Runs::each(runs, |_, i, n, kind, level, laid| {
            if i == 0 { measured(&mut codes[..T]) }
            let k = [LAND, SEA, LAKE, RIVER, LAND, LAKE, SEA, SEA][(kind & 7) as usize];
            Runs::fill(&mut kinds, i, n, k);
            let code = if k > SEA { level as u16 } else if k == LAND && laid != AS_IS { laid as u16 } else { 0 };
            if land.is_none() { Runs::fill(&mut codes, i, n, code) } else if code != 0 || k == SEA { codes[i..i + n].fill(code) }
            if i + n == T { let (k, c) = rows.next().unwrap(); k.copy_from_slice(&kinds[..T]); c.copy_from_slice(&codes[..T]) }
        });
        None
    }
    /// Finds all codes of a tile: also the heights where it is dry and nothing was laid.
    fn measure(&self, t: usize) { self.known[t].call_once(|| {
        match &self.source {
            Source::First(l) | Source::Left(l) => {
                let left = matches!(self.source, Source::Left(_));
                let land = if matches!(l.runs(self.key, t, left), Err(SEA)) { None } else { self.above.get_or_init(|| l.land(self.key)).as_ref().and_then(|a| l.tile(self.key, t, 11, a)) };
                let Some(land) = land else { if self.look(t).is_some() { self.code.rows(t).for_each(|row| row.fill(0)) } return };
                let mut fresh = false;
                let plain = *self.seen[t].get_or_init(|| { fresh = true; self.unpack(t, l, left, Some(&land)) });
                if fresh { return }
                for (j, (codes, z)) in self.code.rows(t).zip(land.chunks_exact(T)).enumerate() {
                    if plain.is_some() { for (c, &z) in codes.iter_mut().zip(z) { *c = height(z) } continue }
                    for ((c, &z), &k) in codes.iter_mut().zip(z).zip(self.kind.cells(corner(t, j), T)) { *c = if *c == 0 && k != SEA { height(z) } else { *c } }
                }
            }
            Source::Laid(under, change) => {
                if let Some(p) = under { p.measure(t) }
                let mut rows: Vec<_> = self.code.rows(t).collect();
                for (j, row) in rows.iter_mut().enumerate() { if let Some(p) = under { row.copy_from_slice(p.code.cells(corner(t, j), T)) } else { row.fill(0) } }
                change.within(t, |i, j, k| rows[j][i] = change.code[k])
            }
        }
    }) }
    #[inline(always)] fn ready(&self, a: usize, n: usize, kinds: bool) {
        let all = if n > N { 0..TILES } else { tile(a)..tile(a + n - 1) + 1 };
        for t in all { if kinds { self.look(t); } else { self.measure(t) } }
    }
    /// The kinds of samples one after another in a row, or of all.
    #[inline(always)] pub fn kinds(&self, a: usize, n: usize) -> &[u8] { self.ready(a, n, true); self.kind.cells(a, n) }
    #[inline(always)] pub fn codes(&self, a: usize, n: usize) -> &[u16] { self.ready(a, n, false); self.code.cells(a, n) }
    pub fn all(&self) -> &[u8] { self.kinds(0, N * N) }
    #[inline(always)] pub fn kind(&self, a: usize) -> u8 { self.kinds(a, 1)[0] }
    #[inline(always)] pub fn code(&self, a: usize) -> u16 { self.codes(a, 1)[0] }
    /// Whether any of it is no sea.
    pub fn dry(&self) -> bool { (0..TILES).any(|t| self.look(t).map_or_else(|| (0..T).any(|j| self.kind.cells(corner(t, j), T).iter().fold(0, |o, k| o | k ^ SEA) != 0), |k| k != SEA)) }
}

impl Change {
    /// Calls for each sample in a tile, by its column and row there, with its place in the list.
    pub fn within(&self, t: usize, mut work: impl FnMut(usize, usize, usize)) {
        let [from, to] = [t / 8, t / 8 + 1].map(|row| self.at.partition_point(|&a| (a as usize) < row * T * N));
        for k in from..to { let a = self.at[k] as usize; if tile(a) == t { work(a % T, a / N % T, k) } }
    }
    pub fn add(&mut self, a: usize, code: u16, kind: u8) { self.at.push(a as u32); self.code.push(code); self.kind.push(kind) }
    fn fit(&mut self) { self.at.shrink_to_fit(); self.code.shrink_to_fit(); self.kind.shrink_to_fit() }
    /// All of some changes, the later ones over the earlier.
    pub fn merged(all: &[Change]) -> Change {
        let mut out = Change::default();
        joined(all.iter(), |a, code, kind| out.add(a, code, kind));
        out.fit();
        out
    }
}
/// Room that a hand keeps from one patch to the next, for to clear all of it takes longer than most work in it. Who takes it sets it back with what was written there cleared.
pub type Zeros<T> = std::cell::Cell<Vec<T>>;
pub fn zeros<T: Copy + Default>(kept: &'static std::thread::LocalKey<Zeros<T>>, n: usize) -> Vec<T> { let mut out = kept.take(); out.resize(n, T::default()); out }

/// Calls with each sample of which changes tell, by its number, and what the last of them has there.
fn joined<'a>(told: impl Iterator<Item = &'a Change>, mut each: impl FnMut(usize, u16, u8)) {
    thread_local! { static CODE: Zeros<u16> = const { Zeros::new(Vec::new()) }; static KIND: Zeros<u8> = const { Zeros::new(Vec::new()) } }
    // One more than each kind, for where there are zeros nothing is told. What codes are left there nobody sees.
    let (mut code, mut kind) = (zeros(&CODE, N * N), zeros(&KIND, N * N));
    for c in told { for ((&a, &c), &k) in c.at.iter().zip(&c.code).zip(&c.kind) { (code[a as usize], kind[a as usize]) = (c, k + 1) } }
    for (n, some) in kind.as_chunks_mut::<64>().0.iter_mut().enumerate().filter(|(_, some)| some.iter().fold(0, |o, k| o | k) != 0) {
        for (a, k) in some.iter().enumerate().filter(|(_, k)| **k != 0).map(|(i, k)| (64 * n + i, k - 1)) { each(a, code[a], k) }
        some.fill(0)
    }
    CODE.set(code);
    KIND.set(kind)
}

/// The number of a patch by its column and row.
pub fn key(x: i32, y: i32) -> usize { y as usize * GRID + x as usize }
pub fn place(key: usize) -> (i32, i32) { ((key % GRID) as i32, (key / GRID) as i32) }

/// The layers, whose waters are kept for the next step once they are read.
fn kept(root: &str, waters: [Arc<Runs>; 2]) -> std::io::Result<Arc<Layers>> {
    let mut layers = Layers::open(root)?;
    layers.kept = Some(waters);
    Ok(layers.into())
}

impl Earth {
    pub fn open(root: &str) -> std::io::Result<Earth> {
        Ok(Earth { root: root.into(), sheet: sheet::read(root)?, layers: kept(root, std::array::from_fn(|_| Runs::new().into()))?, laid: HashMap::new(), afresh: vec![false; GRID * GRID], held: Default::default() })
    }
    /// Takes these patches back to what satellites saw.
    pub fn begin(&mut self, keys: &[usize]) { for &k in keys { self.afresh[k] = true; self.laid.remove(&k); } self.held = Default::default() }
    pub fn fresh(&self, key: usize) -> bool { self.afresh[key] }
    /// Reads anew what the bake wrote. The waters are those that the rules `left`, if they did.
    pub fn settle(&mut self, left: Option<Runs>) -> std::io::Result<()> {
        let [seen, old] = self.layers.kept.clone().unwrap();
        self.layers = kept(&self.root, [seen, left.map_or(old, Arc::new)])?;
        self.laid = HashMap::new();
        self.afresh.fill(false);
        self.held = Default::default();
        Ok(())
    }

    /// The numbers of the patches with land, in their order.
    pub fn keys(&self) -> Vec<usize> { self.layers.keys() }

    /// All codes and kinds of a patch as the last bake left it, for whoever needs it once and as a whole, or nothing where all is sea. `see` looks at it before.
    pub fn whole(&self, x: i32, y: i32, see: impl FnOnce(&Patch)) -> Option<(Vec<u16>, Vec<u8>)> {
        let own = key(x, y);
        let p = self.layers.told(own).then(|| Patch::new(own, Source::Left(self.layers.clone()))).filter(Patch::dry)?;
        p.codes(0, N * N);
        see(&p);
        Some((p.code.into(), p.kind.into()))
    }
    /// A patch as the rules have left it so far, or as satellites saw it, or nothing where nobody saw land or a lake.
    pub fn patch(&self, x: i32, y: i32) -> Option<Arc<Patch>> { self.read(false, x, y) }
    pub fn first(&self, x: i32, y: i32) -> Option<Arc<Patch>> { self.read(true, x, y) }
    fn read(&self, first: bool, x: i32, y: i32) -> Option<Arc<Patch>> {
        if x < 0 || y < 0 || x >= GRID as i32 || y >= GRID as i32 { return None }
        let own = key(x, y);
        let change = self.laid.get(&own).filter(|_| !first);
        let k = (first || change.is_none() && self.afresh[own], own);
        if let Some(p) = self.held.lock().unwrap().0.get(&k) { return p.clone() }
        let under = change.map(|_| self.first(x, y));
        let mut held = self.held.lock().unwrap();
        if let Some(p) = held.0.get(&k) { return p.clone() }
        let source = match (under, change) {
            (Some(p), Some(c)) => Some(Source::Laid(p, c.clone())),
            _ => self.layers.told(own).then(|| (if k.0 { Source::First } else { Source::Left })(self.layers.clone())),
        };
        let p = source.map(|s| Arc::new(Patch::new(own, s)));
        held.0.insert(k, p.clone());
        held.1.push_back(k);
        if held.1.len() > KEPT { let out = held.1.pop_front().unwrap(); held.0.remove(&out); }
        p
    }

    /// What differs on a patch from what satellites saw once these changes are laid over what was laid there, the later ones over the earlier.
    pub fn change(&self, key: usize, told: &[Change]) -> (usize, Change) {
        assert!(self.afresh[key]);
        let ((x, y), mut out) = (place(key), Change::default());
        let first = self.first(x, y);
        joined(self.laid.get(&key).map(|c| &**c).into_iter().chain(told), |a, code, kind| {
            let code = if kind == SEA { 0 } else { code };
            let was = first.as_ref().map_or((0, SEA), |p| { let k = p.kind(a); (if k == SEA { 0 } else { p.code(a) }, k) });
            if was != (code, kind) { out.add(a, code, kind) }
        });
        out.fit();
        (key, out)
    }
    /// Lays what a rule has made of patches, once it is done with all of them.
    pub fn lay(&mut self, changes: Vec<(usize, Change)>) {
        let held = self.held.get_mut().unwrap();
        for (k, c) in changes { if held.0.remove(&(false, k)).is_some() { held.1.retain(|h| *h != (false, k)) } self.laid.insert(k, c.into()); }
    }

    /// The same for a part of the lattice, up to the columns and rows `x1` and `y1`. What lies beyond all patches is sea.
    pub fn seen(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Window { self.window(x0, y0, x1, y1, |x, y| self.patch(x, y)) }
    pub fn first_seen(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Window { self.window(x0, y0, x1, y1, |x, y| self.first(x, y)) }
    /// A part of the lattice from whatever gives patches.
    pub fn window(&self, x0: i32, y0: i32, x1: i32, y1: i32, read: impl Fn(i32, i32) -> Option<Arc<Patch>>) -> Window {
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut out = Window { x0, y0, w, h, code: vec![ZERO; w * h], kind: vec![SEA; w * h] };
        let n = N as i32;
        for y in y0.div_euclid(n)..=(y1 - 1).div_euclid(n) { for x in x0.div_euclid(n)..=(x1 - 1).div_euclid(n) {
            let Some(p) = read(x, y) else { continue };
            let (left, right) = (x0.max(x * n), x1.min((x + 1) * n));
            for j in y0.max(y * n)..y1.min((y + 1) * n) {
                let from = (j - y * n) as usize * N + (left - x * n) as usize;
                let to = (j - y0) as usize * w + (left - x0) as usize;
                let many = (right - left) as usize;
                out.kind[to..][..many].copy_from_slice(p.kinds(from, many));
                for ((o, &c), &k) in out.code[to..][..many].iter_mut().zip(p.codes(from, many)).zip(p.kinds(from, many)) { *o = if k == SEA { ZERO } else { c } }
            }
        } }
        out
    }

    /// In how many of a hundred pictures satellites saw water, told as 0, 40, 50, 75 or 95: at least so many.
    pub fn wet(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<u8> {
        let (w, n) = ((x1 - x0) as usize, 256);
        let mut out = vec![0; w * (y1 - y0) as usize];
        for y in y0.div_euclid(n).max(0)..=(y1 - 1).div_euclid(n).min(8 * GRID as i32 - 1) { for x in x0.div_euclid(n).max(0)..=(x1 - 1).div_euclid(n).min(8 * GRID as i32 - 1) {
            let Some(often) = self.layers.often(key(x / 8, y / 8), (y % 8 * 8 + x % 8) as usize) else { continue };
            for j in y0.max(y * n)..y1.min((y + 1) * n) {
                for i in x0.max(x * n)..x1.min((x + 1) * n) {
                    out[(j - y0) as usize * w + (i - x0) as usize] = SHARES[often[((j - y * n) * n + i - x * n) as usize] as usize]
                }
            }
        } }
        out
    }

    /// Finished ground and levels of water in millimetres over a part of a coarser level's lattice, down to level 11, as the last bake left them. The level is
    /// `DRY` where there is no inland water, and the ground beyond the sheet `layers::BEYOND` or lower.
    pub fn afar(&self, level: u8, x0: i32, y0: i32, w: usize, h: usize) -> (Vec<i32>, Vec<i32>) {
        if level >= PATCH { return self.layers.window(level, x0, y0, w, h) }
        // From samples four times as fine, block by block, so that the sea by a coast is as deep as its own floor and not as that under the land beside it.
        const BLOCK: usize = 64;
        let mut out = (vec![0; w * h], vec![0; w * h]);
        for (b, a) in (0..h).step_by(BLOCK).flat_map(|b| (0..w).step_by(BLOCK).map(move |a| (b, a))) {
            let (n, m, x, y) = (BLOCK.min(w - a), BLOCK.min(h - b), 4 * (x0 + a as i32) - 3, 4 * (y0 + b as i32) - 3);
            let (z, l) = self.layers.window(level + 2, x, y, 4 * n + 3, 4 * m + 3);
            let (z, l) = halved(&z, &l, 2 * n + 1);
            let (z, l) = halved(&z, &l, n);
            for j in 0..m {
                let to = (b + j) * w + a;
                out.0[to..to + n].copy_from_slice(&z[j * n..][..n]);
                out.1[to..to + n].copy_from_slice(&l[j * n..][..n])
            }
        }
        out
    }

    /// Metres on the sheet east and north of its middle of a place on the lattice, and back.
    pub fn metres(x: f64, y: f64) -> [f64; 2] { [x, y].map(|v| v * CELL - 0.5 * GRID as f64 * N as f64 * CELL) }
    /// Column and row on the lattice of a latitude and longitude.
    pub fn cell(&self, latitude: f64, longitude: f64) -> [f64; 2] { self.sheet.place(latitude, longitude).map(|v| v / CELL + 0.5 * (GRID * N) as f64) }
    /// Latitude and longitude of a place on the lattice.
    pub fn globe(&self, x: f64, y: f64) -> [f64; 2] { let [x, y] = Earth::metres(x, y); let p = self.sheet.at(x, y); [p.latitude(), p.longitude()] }
}

/// A sample by its column and row on the lattice.
pub type At = [i32; 2];
/// One that a search has reached: where, its code and kind, and by how many steps from the first ones.
#[derive(Clone, Copy, Debug)] pub struct Cell { pub at: At, pub code: i32, pub kind: u8, pub far: u32 }
/// The samples about one, up to so many away to all sides, itself among them.
pub fn about(at: At, r: i32) -> impl Iterator<Item = At> { (-r..=r).flat_map(move |y| (-r..=r).map(move |x| [at[0] + x, at[1] + y])) }

/// The ground single sample by single sample, for searches that see little of it: takes a patch when one is asked for, and marks where a search has been.
pub struct Sight<'a> { e: &'a Earth, first: bool, held: Vec<(At, Option<Arc<Patch>>, Vec<u64>)>, last: usize }
impl<'a> Sight<'a> {
    pub fn new(e: &'a Earth) -> Self { Sight { e, first: false, held: Vec::new(), last: 0 } }
    /// As satellites saw it.
    pub fn first(e: &'a Earth) -> Self { Sight { first: true, ..Sight::new(e) } }
    #[inline(always)]
    fn find(&mut self, at: At) -> usize {
        let own = at.map(|v| v >> N.trailing_zeros());
        if self.held.get(self.last).is_none_or(|h| h.0 != own) {
            self.last = self.held.iter().position(|h| h.0 == own).unwrap_or_else(|| {
                self.held.push((own, self.e.read(self.first, own[0], own[1]), Vec::new()));
                self.held.len() - 1
            });
        }
        (at[1] as usize % N) * N + at[0] as usize % N
    }
    /// The code and the kind of a sample.
    #[inline(always)]
    pub fn at(&mut self, at: At) -> (i32, u8) {
        let k = self.find(at);
        self.held[self.last].1.as_ref().map(|p| (p, p.kind(k))).filter(|p| p.1 != SEA).map_or((ZERO as i32, SEA), |(p, kind)| (p.code(k) as i32, kind))
    }
    /// Marks a sample and tells whether it was not marked before.
    #[inline(always)]
    pub fn mark(&mut self, at: At) -> bool {
        let k = self.find(at);
        let seen = &mut self.held[self.last].2;
        if seen.is_empty() { seen.resize(N * N / 64, 0) }
        let new = seen[k / 64] >> (k % 64) & 1 == 0;
        seen[k / 64] |= 1 << (k % 64);
        new
    }
    pub fn forget(&mut self, at: At) { let k = self.find(at); self.held[self.last].2[k / 64] = 0 }
    /// The first samples and all that a search goes on to from them, by corners too or by sides alone, nearest first, until it has so many. It ends at the first and last columns and rows of
    /// a box. `go` tells whether it goes from a sample to one with a code and a kind.
    pub fn spread(&mut self, first: impl Iterator<Item = Cell>, [x0, y0, x1, y1]: [i32; 4], most: usize, corners: bool, go: impl Fn(&Cell, i32, u8) -> bool) -> Vec<Cell> {
        let mut out: Vec<Cell> = Vec::new();
        for c in first { if self.mark(c.at) { out.push(Cell { far: 0, ..c }) } }
        let mut k = 0;
        while k < out.len() && out.len() < most {
            let c = out[k];
            k += 1;
            if c.at[0] <= x0 || c.at[0] >= x1 - 1 || c.at[1] <= y0 || c.at[1] >= y1 - 1 { continue }
            for at in about(c.at, 1) {
                if !corners && at[0] != c.at[0] && at[1] != c.at[1] { continue }
                let (code, kind) = self.at(at);
                if go(&c, code, kind) && self.mark(at) { out.push(Cell { at, code, kind, far: c.far + 1 }) }
            }
        }
        for c in &out { self.forget(c.at) }
        out
    }
}

use super::grid::Bits;
use crate::catalog::par;
use std::sync::atomic::{AtomicUsize, Ordering::*};
/// Works on patches on all threads, each with what `read` makes of the nine about it. Nobody waits: who reads the last of nine does the work. Goes from west to east in strips so
/// many rows tall, so that nearly all is read once, and lets go what nobody asks for any more.
pub fn sweep<T: Send + Sync, R: Send>(due: &[usize], read: impl Fn(i32, i32) -> T + Sync, work: impl Fn(usize, [&T; 9]) -> R + Sync) -> Vec<R> {
    const TALL: usize = 32;
    let strip = |k: usize| k / GRID / TALL;
    let mut order = due.to_vec();
    order.sort_unstable_by_key(|&k| (strip(k), k % GRID, k));
    let (mut numbers, mut asked) = (HashMap::new(), Vec::<(At, Vec<usize>)>::new());
    let nine: Vec<[usize; 9]> = order.iter().enumerate().map(|(n, &k)| {
        let (x, y) = place(k);
        std::array::from_fn(|q| {
            let at = [x + q as i32 % 3 - 1, y + q as i32 / 3 - 1];
            let own = *numbers.entry((strip(k), at)).or_insert_with(|| { asked.push((at, Vec::new())); asked.len() - 1 });
            asked[own].1.push(n);
            own
        })
    }).collect();
    let held: Vec<(AtomicUsize, Mutex<Option<Arc<T>>>)> = asked.iter().map(|a| (AtomicUsize::new(a.1.len()), Mutex::new(None))).collect();
    let (lacks, out): (Vec<_>, Vec<_>) = order.iter().map(|_| (AtomicUsize::new(9), Mutex::new(None))).unzip();
    par::each(asked.len(), |k| {
        let ([x, y], users) = &asked[k];
        let made = Arc::new(read(*x, *y));
        *held[k].1.lock().unwrap() = Some(made);
        let ready: Vec<usize> = users.iter().copied().filter(|&n| lacks[n].fetch_sub(1, AcqRel) == 1).collect();
        par::each(ready.len(), |r| {
            let n = ready[r];
            let all = nine[n].map(|s| held[s].1.lock().unwrap().clone().unwrap());
            *out[n].lock().unwrap() = Some(work(order[n], std::array::from_fn(|q| &*all[q])));
            for s in nine[n] { if held[s].0.fetch_sub(1, Relaxed) == 1 { *held[s].1.lock().unwrap() = None } }
        })
    });
    out.into_iter().map(|o| o.into_inner().unwrap().unwrap()).collect()
}
/// The mask of a patch and so many samples about it, in whole words, from those of the nine.
pub fn rimmed(nine: [&Bits; 9], rim: usize) -> Bits {
    let (words, side, mut out) = (N / 64, rim / 64, Bits::new(N + 2 * rim, N + 2 * rim));
    for (j, row) in out.a.chunks_exact_mut(words + 2 * side).enumerate() {
        let (y, from) = ((j + N - rim) / N, (j + N - rim) % N * words);
        row[..side].copy_from_slice(&nine[3 * y].a[from + words - side..][..side]);
        row[side..][..words].copy_from_slice(&nine[3 * y + 1].a[from..][..words]);
        row[side + words..].copy_from_slice(&nine[3 * y + 2].a[from..][..side]);
    }
    out
}

impl Earth {
    /// Lays what jobs have changed on the patches that are due, the later ones over the earlier, and tells which patches those are.
    pub fn put(&mut self, told: impl IntoIterator<Item = Vec<(usize, Change)>>, due: &std::collections::HashSet<usize>) -> Vec<usize> {
        let mut by = std::collections::BTreeMap::<usize, Vec<Change>>::new();
        for (k, c) in told.into_iter().flatten() { if due.contains(&k) { by.entry(k).or_default().push(c) } }
        let (keys, all): (Vec<usize>, Vec<Vec<Change>>) = by.into_iter().unzip();
        let laid = par::map(keys.len(), |n| self.change(keys[n], &all[n]));
        self.lay(laid);
        keys
    }
}

/// A patch, as satellites saw it too, and its kinds as masks. Where there is no patch all is sea. Dry land below the sea is land.
pub struct Masked { pub at: At, pub patch: Option<Arc<Patch>>, pub first: Option<Arc<Patch>>, pub kinds: [Bits; 4] }
impl Masked {
    pub fn new(e: &Earth, x: i32, y: i32) -> Masked {
        let patch = e.patch(x, y);
        Masked { at: [x, y], kinds: std::array::from_fn(|k| masked(patch.as_deref(), k as u8)), patch, first: e.first(x, y) }
    }
}
pub fn masked(p: Option<&Patch>, kind: u8) -> Bits {
    let Some(p) = p else { return Bits { w: N, h: N, a: vec![if kind == SEA { !0 } else { 0 }; N * N / 64] } };
    Bits::of(p.all(), N, |k| k == kind || kind == LAND && k == SUNKEN)
}
/// Puts in the codes of a patch and of what lies about it, in the words of a mask that hold something.
pub fn codes(nine: [Option<&Patch>; 9], need: &Bits, out: &mut [u16]) {
    let rim = (need.w - N) / 2;
    for (k, _) in need.a.iter().enumerate().filter(|(_, v)| **v != 0) {
        let (x, y) = (64 * k % need.w + N - rim, 64 * k / need.w + N - rim);
        let (from, to) = (y % N * N + x % N, &mut out[64 * k..][..64]);
        let Some(p) = nine[y / N * 3 + x / N] else { to.fill(ZERO); continue };
        for ((t, &c), &k) in to.iter_mut().zip(p.codes(from, 64)).zip(p.kinds(from, 64)) { *t = if k == SEA { ZERO } else { c } }
    }
}

/// The numbers of a patch and of those about it.
pub fn beside(k: usize) -> impl Iterator<Item = usize> {
    let (x, y) = place(k);
    about([x, y], 1).filter(|q| q.iter().all(|v| (0..GRID as i32).contains(v))).map(|q| key(q[0], q[1]))
}
/// Patches in an order in which those beside each other come soon after one another, so that what jobs on them share is still held.
pub fn nearby(keys: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut out: Vec<usize> = keys.into_iter().collect();
    out.sort_unstable_by_key(|k| (k / GRID / 8, k % GRID / 8, *k));
    out
}
