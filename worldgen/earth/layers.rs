//! The ground of the Earth and the water on it, tile by tile, from layers that are each held once: the land as satellites measured it and the floor of the sea in
//! `measured`, what the bake makes of the waters in `tree`. All levels down to 11 are put together and finished here.
use super::{finish::{self, Beds, Raw}, pack, wet::{self, AS_IS, LAKE, LAND, SEA, SOUNDED, Stand, ZERO, watery}};
use crate::catalog::{file::{bytes, typed}, layout::N, par, shelf::Shelf, squeeze};
use crate::worldgen::tile::{self, DRY, Id};
use std::collections::{HashMap, VecDeque};
use std::io::{Error, Result};
use std::sync::{Arc, Mutex, OnceLock};

/// Cells that a tile knows beyond its edge, so that its children never need a neighbour, and its samples to a side.
pub const RIM: usize = 12;
pub const W: usize = N + 1 + 2 * RIM;
/// Patches of the sheet to a side of it, each a tile of level `PATCH`, and the finest level that is measured everywhere.
pub const GRID: usize = 256;
pub const PATCH: u8 = 8;
pub const FINEST: u8 = 11;
/// The coarsest level of which patches tell: 8 samples to a side of each.
const COARSEST: u8 = 3;
/// Ground beyond the sheet is deeper than any sea.
pub const BEYOND: i32 = -11_500_000;
const VOID: i32 = -12_000_000;
/// Millimetres at which rivers and lagoons stand that were measured at the level of the sea, for zero is the sea alone.
pub const ABREAST: i32 = 20;

/// Kinds of records by the high half of their numbers; the low half is that of a patch. What tiles hold is told by patches, all 64 in one record: where each begins, and they.
pub const TABLES: u64 = 0;
pub const COARSE: u64 = 1 << 32;
pub const FLOOR: u64 = 2 << 32;
pub const TILES: u64 = 3 << 32;
/// The waters as satellites saw them, by tiles, and the beds of lakes that somebody sounded, at level 8. Only the bake reads these.
pub const SEEN: u64 = 4 << 32;
pub const DEEP: u64 = 5 << 32;
/// How often satellites saw water, by tiles, as the place in `SHARES` that stands for a kind.
pub const OFTEN: u64 = 6 << 32;
/// In how many of a hundred pictures at least.
pub const SHARES: [u8; 5] = [0, 40, 50, 75, 95];
/// The first 8² samples of the land and of the floor of each patch in half metres, from which its records go on, side by side as rasters of the whole sheet.
pub const FIRSTS: u64 = 1;
/// In `tree`: what stands on a patch at levels 3 to 8 and on its tiles at 9 to 11.
pub const STANDS: u64 = 1 << 32;
pub const STANDING: u64 = 2 << 32;
/// The streams of patches, and the number of the record with their tables.
pub const STREAMS: u64 = 6 << 32;
pub const HEAD: u64 = u32::MAX as u64;

pub fn many(records: &[Vec<u8>]) -> Vec<u8> {
    let mut at = 4 * (records.len() as u32 + 1);
    let mut out: Vec<u8> = Vec::new();
    for r in records { out.extend(at.to_le_bytes()); at += r.len() as u32 }
    out.extend(at.to_le_bytes());
    for r in records { out.extend(r) }
    out
}
pub fn one(records: &[u8], k: usize) -> &[u8] { let at = |k: usize| super::load::<u32>(records, 4 * k) as usize; &records[at(k)..at(k + 1)] }

fn with_room<T>(work: impl FnOnce(&mut pack::Room) -> T) -> T {
    thread_local!(static ROOM: std::cell::RefCell<pack::Room> = Default::default());
    ROOM.with_borrow_mut(work)
}
#[inline(always)] fn mm(units: i32) -> i32 { units * 125 + 4 >> 3 }
#[inline(always)] pub fn high(code: i32) -> i32 { (code - ZERO) * 250 }

/// A wavelet keeps waves two samples long at their full height, and so shows sharper mountains than there are. This gives a coarser level the mean of the ground about each sample.
fn even(z: &mut [i32], w: usize) {
    let mean = |a: i32, b: i32, c: i32| a + 6 * b + c + 4 >> 3;
    let mut held = vec![0; w];
    for row in z.chunks_exact_mut(w) { held.copy_from_slice(row); for (o, q) in row[1..].iter_mut().zip(held.windows(3)) { *o = mean(q[0], q[1], q[2]) } }
    // Then the columns, with the row below as it was.
    held.copy_from_slice(&z[..w]);
    for j in 1..z.len() / w - 1 {
        let (here, above) = z[j * w..].split_at_mut(w);
        for ((o, below), &c) in here.iter_mut().zip(&mut held).zip(&above[..w]) { let own = *o; *o = mean(*below, own, c); *below = own }
    }
}

/// The level of a sample that does not count.
const NOWHERE: i32 = i32::MAX;
/// Ground and levels of a level coarser, `w` samples to a row, from rasters with 2 `w` + 1 to a row, where a row lies about each. A sample is land, water or sea by what most of the
/// nine about it are, and as high as the mean of those.
pub fn halved(ground: &[i32], water: &[i32], w: usize) -> (Vec<i32>, Vec<i32>) {
    use std::arch::x86_64::*;
    // So many at once, and three rows with room for as many past their end.
    const MANY: usize = 8;
    let (m, r) = (2 * w + 1, 2 * (w + MANY) + 1);
    let h = (ground.len() / m - 1) / 2;
    let (mut out, mut held) = ((vec![0; w * h], vec![0; w * h]), [(); 2].map(|_| vec![0i32; 3 * r]));
    for (j, k) in (0..h).flat_map(|j| (0..w).step_by(MANY).map(move |k| (j, k))) { unsafe {
        if k == 0 { for (held, a) in held.iter_mut().zip([ground, water]) { for q in 0..3 { held[q * r..][..m].copy_from_slice(&a[(2 * j + q) * m..][..m]) } } }
        let (all, is, or, not) = (_mm256_set1_epi32, _mm256_cmpeq_epi32, _mm256_or_si256, _mm256_andnot_si256);
        // How many are land, water and sea, the sums of their ground, and that of the levels.
        let (mut share, mut total, mut level) = ([all(0); 3], [all(0); 3], all(0));
        for (q, near) in [(0, 1), (1, 2), (2, 1), (r, 2), (r + 1, 4), (r + 2, 2), (2 * r, 1), (2 * r + 1, 2), (2 * r + 2, 1)] {
            // Every second one.
            let read = |a: &[i32]| {
                let (a, b) = a[q + 2 * k..][..2 * MANY].split_at(MANY);
                let [a, b] = [a, b].map(|a| _mm256_loadu_ps(a.as_ptr().cast()));
                _mm256_permute4x64_epi64::<0xD8>(_mm256_castps_si256(_mm256_shuffle_ps::<0x88>(a, b)))
            };
            let (z, l, near) = (read(&held[0]), read(&held[1]), all(near));
            let (bare, none) = (is(l, all(DRY)), is(l, all(NOWHERE)));
            let (wet, sea) = (not(or(or(bare, none), is(l, all(tile::SUNK))), all(-1)), not(_mm256_cmpgt_epi32(z, all(0)), bare));
            for (kind, on) in [not(or(or(wet, sea), none), all(-1)), wet, sea].into_iter().enumerate() {
                let near = _mm256_and_si256(near, on);
                share[kind] = _mm256_add_epi32(share[kind], near);
                total[kind] = _mm256_add_epi32(total[kind], _mm256_mullo_epi32(z, near));
            }
            level = _mm256_add_epi32(level, _mm256_mullo_epi32(l, _mm256_and_si256(near, wet)));
        }
        let least = |a, b| not(_mm256_cmpgt_epi32(b, a), all(-1));
        let (sea, wet) = (_mm256_and_si256(least(share[2], share[1]), least(share[2], share[0])), least(share[1], share[0]));
        let pick = |[a, b, c]: [__m256i; 3]| _mm256_blendv_epi8(_mm256_blendv_epi8(a, b, wet), c, sea);
        let parts = pick(share);
        // So few parts that no rounding leads over a whole number.
        let mean = |sum: __m256i| {
            let half = |sum, parts| _mm256_cvttpd_epi32(_mm256_div_pd(_mm256_cvtepi32_pd(sum), _mm256_cvtepi32_pd(parts)));
            _mm256_set_m128i(half(_mm256_extracti128_si256::<1>(sum), _mm256_extracti128_si256::<1>(parts)), half(_mm256_castsi256_si128(sum), _mm256_castsi256_si128(parts)))
        };
        let z = mean(pick(total));
        let l = pick([_mm256_blendv_epi8(all(tile::SUNK), all(DRY), _mm256_cmpgt_epi32(z, all(0))), mean(level), all(DRY)]);
        let n = MANY.min(w - k);
        out.0[j * w + k..][..n].copy_from_slice(&std::mem::transmute::<__m256i, [i32; MANY]>(z)[..n]);
        out.1[j * w + k..][..n].copy_from_slice(&std::mem::transmute::<__m256i, [i32; MANY]>(l)[..n]);
    } }
    out
}

/// A patch at a level of its own or coarser, or a tile of level 11 at levels 9 to 11: the land and the floor in 64ths of a metre, and what stands there, or one kind
/// everywhere.
struct Piece { land: Vec<i32>, floor: Vec<i32>, stand: Option<Stand>, plain: u8 }
type Key = (u8, u32, u32);
#[derive(Default)] struct Held { all: HashMap<Key, Option<Arc<Piece>>>, order: VecDeque<(Key, usize)>, bytes: usize }
/// Bytes of pieces that one of the `SHARDS` parts of the store keeps.
const SHARDS: usize = 16;
const ROOM: usize = 10 << 20;

/// Tiles as runs of samples alike, by patches. They take little more room than their records and hardly any time to read, so whoever goes over the Earth many times keeps them.
/// A run is a number with its length less one, its kind from bit 8 on, and 1 << 11 and 1 << 12 if its level and its laid ground follow as codes. The first number of a tile tells
/// whether any ground on it was laid.
const T: usize = 256;
pub const MORE: usize = 32;
#[derive(Default)] pub struct Runs(Vec<OnceLock<Box<[OnceLock<Box<[u16]>>; 64]>>>);
impl Runs {
    pub fn new() -> Self { Runs((0..GRID * GRID).map(|_| OnceLock::new()).collect()) }
    /// Those of a tile, whose rows `each` gives as `Coder::rows` does, unless they are here already.
    fn tile(&self, key: usize, t: usize, each: impl FnOnce(&mut dyn FnMut(usize, &[u8], &[i32], &[i32]))) -> &[u16] {
        self.0[key].get_or_init(|| Box::new([const { OnceLock::new() }; 64]))[t].get_or_init(|| {
            let mut out = vec![0u16];
            each(&mut |_, kinds, levels, laid| {
                // Where a sample is another than the one before.
                let mut other = [0u8; T];
                other[0] = 1;
                for ((o, a), b) in other[1..].iter_mut().zip(kinds).zip(&kinds[1..]) { *o |= (a != b) as u8 }
                for ((o, a), b) in other[1..].iter_mut().zip(levels).zip(&levels[1..]) { *o |= (a != b) as u8 }
                if !laid.is_empty() { for ((o, a), b) in other[1..].iter_mut().zip(laid).zip(&laid[1..]) { *o |= (a != b) as u8 } }
                let mut head = 0;
                for (k, eight) in other.as_chunks::<8>().0.iter().enumerate() {
                    let mut some = u64::from_le_bytes(*eight);
                    while some != 0 {
                        let i = 8 * k + some.trailing_zeros() as usize / 8;
                        some &= some - 1;
                        if i > 0 { out[head] = out[head].wrapping_add(i as u16) }
                        let (level, z) = (levels[i], laid.get(i).copied().unwrap_or(AS_IS));
                        head = out.len();
                        // Its length is told once the next begins: that less one and where this one does.
                        out.push(((kinds[i] as u16) << 8 | ((level != 0) as u16) << 11 | ((z != AS_IS) as u16) << 12).wrapping_sub(i as u16 + 1));
                        if level != 0 { out.push(level.try_into().unwrap()) }
                        if z != AS_IS { out.push(z.try_into().unwrap()); out[0] = 1 }
                    }
                }
                out[head] = out[head].wrapping_add(T as u16);
            });
            out.extend([0; 2]);
            out.into()
        })
    }
    /// Keeps a tile before anybody reads its record.
    pub fn keep(&self, key: usize, t: usize, s: &Stand) {
        self.tile(key, t, |row| for j in 0..T { let own = j * T..(j + 1) * T; row(j, &s.kind[own.clone()], &s.level[own.clone()], &s.laid[own]) });
    }
    /// Calls with the row of each run of a tile, where it begins there, its length, its kind, its level or 0, and its laid ground or `AS_IS`.
    #[inline(always)]
    pub fn each(runs: &[u16], mut run: impl FnMut(usize, usize, usize, u8, i32, i32)) {
        let mut at = 1;
        for j in 0..T {
            let mut i = 0;
            while i < T {
                // Two numbers are there past the last run, so that no branch hangs on which follow.
                let [head, a, b]: [u16; 3] = *runs[at..].first_chunk().unwrap();
                let (n, level, laid) = ((head & 255) as usize + 1, head >> 11 & 1, head >> 12 & 1);
                run(j, i, n, (head >> 8 & 7) as u8, (a & level.wrapping_neg()) as i32, if laid == 1 { (if level == 1 { b } else { a }) as i32 } else { AS_IS });
                (i, at) = (i + n, at + 1 + (level + laid) as usize);
            }
        }
    }
    /// Samples of a row with room for whole vectors past its end, so that a short run takes one store.
    #[inline(always)] pub fn fill<V: Copy>(to: &mut [V; T + MORE], from: usize, n: usize, v: V) { for k in (from..from + n).step_by(MORE) { to[k..k + MORE].fill(v) } }
    /// Calls with each row of a tile, as `Coder::rows` does.
    fn rows(runs: &[u16], mut row: impl FnMut(usize, &[u8], &[i32], &[i32])) {
        let (mut kinds, mut levels, mut laid, any) = ([0u8; T + MORE], [0i32; T + MORE], [0i32; T + MORE], runs[0] != 0);
        Runs::each(runs, |j, i, n, kind, level, z| {
            Runs::fill(&mut kinds, i, n, kind);
            Runs::fill(&mut levels, i, n, level);
            if any { Runs::fill(&mut laid, i, n, z) }
            if i + n == T { row(j, &kinds[..T], &levels[..T], if any { &laid[..T] } else { &[] }) }
        })
    }
}

pub struct Layers {
    pub measured: Shelf,
    /// Nothing before the first bake.
    pub tree: Option<&'static Shelf>,
    firsts: Vec<u64>,
    land: pack::Coder,
    floor: pack::Coder,
    seen: wet::Coder,
    often: wet::Coder,
    stands: Option<wet::Coder>,
    held: [Mutex<Held>; SHARDS],
    /// Only for the bake: tiles as satellites saw them, and as the rules left them.
    pub kept: Option<[Arc<Runs>; 2]>,
    /// Of each patch whether the sheet has it, 1, whether land lies in it, 2, and whether in or beside it, 4.
    about: Vec<u8>,
    /// Levels 0 to 2.
    top: OnceLock<Vec<(Vec<i32>, Vec<i32>)>>,
}

impl Layers {
    pub fn open(root: &str) -> Result<Layers> {
        let measured = Shelf::open(&format!("{root}/source/earth/measured"))?;
        let tree = Shelf::open(&format!("{root}/source/earth/tree")).ok().map(|t| &*Box::leak(Box::new(t)));
        let (land, rest) = pack::Coder::open(measured.get(TABLES).ok_or_else(|| Error::other("source/earth/measured has no tables"))?);
        let (floor, rest) = pack::Coder::open(rest);
        let (seen, rest) = wet::Coder::open(rest);
        let (often, _) = wet::Coder::open(rest);
        let firsts = measured.get(FIRSTS).map(squeeze::unpacked).unwrap_or_default();
        let stands = tree.and_then(|t| t.get(TABLES)).map(|t| wet::Coder::open(t).0);
        let mut about = vec![0u8; GRID * GRID];
        for k in measured.numbers() { if k >> 32 == FLOOR >> 32 { about[k as u32 as usize] |= 1 } }
        let is = |k: u64, kind: u64| k >> 32 == kind >> 32;
        let stand = tree.iter().flat_map(|t| t.numbers()).filter(|&k| is(k, STANDS));
        for k in measured.numbers().filter(|&k| is(k, COARSE)).chain(stand) {
            about[k as u32 as usize] |= 2
        }
        for k in 0..GRID * GRID { if about[k] & 2 != 0 {
            let (x, y) = (k % GRID, k / GRID);
            for b in y.saturating_sub(1)..(y + 2).min(GRID) { for a in x.saturating_sub(1)..(x + 2).min(GRID) { about[b * GRID + a] |= 4 } }
        } }
        Ok(Layers { measured, tree, firsts, land, floor, seen, often, stands, held: Default::default(), kept: None, about, top: Default::default() })
    }

    fn piece(&self, level: u8, x: u32, y: u32) -> Option<Arc<Piece>> {
        let key = (level, x, y);
        let shard = &self.held[(x as usize * 7 + y as usize * 13 + level as usize * 5) % SHARDS];
        if let Some(p) = shard.lock().unwrap().all.get(&key) { return p.clone() }
        let made = if level <= PATCH { self.patch(level, x, y) } else { self.square(level, x, y) }.map(Arc::new);
        let bytes = made.as_ref().map_or(64, |p| 4 * (p.land.len() + p.floor.len()) + p.stand.as_ref().map_or(0, |s| 9 * s.kind.len()) + 128);
        let mut held = shard.lock().unwrap();
        if held.all.insert(key, made.clone()).is_none() { held.order.push_back((key, bytes)); held.bytes += bytes }
        while held.bytes > ROOM && held.order.len() > 1 { let (k, b) = held.order.pop_front().unwrap(); held.all.remove(&k); held.bytes -= b }
        made
    }
    /// The numbers of the patches in which satellites saw land.
    pub fn keys(&self) -> Vec<usize> { self.measured.numbers().filter(|k| k >> 32 == COARSE >> 32).map(|k| k as u32 as usize).collect() }

    /// Whether anything but the sea floor is told of a patch.
    pub fn told(&self, key: usize) -> bool { [TILES, SEEN].iter().any(|k| self.measured.get(k | key as u64).is_some()) || self.found(STANDING, key as u64).is_some() }
    /// What the bake found out of a patch or its tiles.
    fn found(&self, kind: u64, key: u64) -> Option<&[u8]> { self.tree?.get(kind | key) }
    /// The land or the floor of a patch at one of its levels in 64ths of a metre.
    fn coarse(&self, kind: u64, key: usize, level: u8) -> Option<Vec<i32>> {
        let (coder, side) = if kind == FLOOR { (&self.floor, GRID << COARSEST) } else { (&self.land, 0) };
        let record = self.measured.get(kind | key as u64)?;
        let all: &[i16] = typed(bytes(&self.firsts));
        let first = (0..64).map(|q| (all[(key / GRID * 8 + q / 8) * (2 * GRID << COARSEST) + side + key % GRID * 8 + q % 8] as i32) << 5).collect();
        Some(if level == COARSEST { first } else { with_room(|room| coder.square(record, first, 8, 1 << level, 3, room)) })
    }
    /// The measured land of a patch at level 8, if it has any, and that of one of its tiles, which starts from it.
    pub fn land(&self, key: usize) -> Option<Vec<i32>> { self.coarse(COARSE, key, PATCH) }
    pub fn tile(&self, key: usize, t: usize, level: u8, above: &[i32]) -> Option<Vec<i32>> {
        let record = one(self.measured.get(TILES | key as u64)?, t);
        if record.is_empty() { return None }
        let begin = (0..32).flat_map(|j| above[(t / 8 * 32 + j) * 256 + t % 8 * 32..][..32].iter().copied()).collect();
        Some(with_room(|room| self.land.square(record, begin, 32, 256 >> (FINEST - level), 0, room)))
    }
    /// The waters that satellites saw on a tile of a patch, or what all of it is.
    pub fn saw(&self, key: usize, t: usize) -> std::result::Result<Stand, u8> { self.stand(key, t, false) }
    /// What stands on a tile after the rules, or what all of it is as it was measured. Nothing before the first bake, or of a patch that has no record.
    pub fn stands(&self, key: usize, t: usize) -> Option<std::result::Result<Stand, u8>> { self.found(STANDING, key as u64)?; Some(self.stand(key, t, true)) }
    fn stand(&self, key: usize, t: usize, left: bool) -> std::result::Result<Stand, u8> {
        let runs = self.runs(key, t, left)?;
        let mut out = Stand { kind: Vec::with_capacity(T * T), level: Vec::with_capacity(T * T), laid: Vec::with_capacity(T * T) };
        Runs::rows(runs, |_, kinds, levels, laid| {
            out.kind.extend_from_slice(kinds);
            out.level.extend_from_slice(levels);
            if laid.is_empty() { out.laid.resize(out.kind.len(), AS_IS) } else { out.laid.extend_from_slice(laid) }
        });
        Ok(out)
    }
    /// What stands on a tile as the rules `left` it, or as satellites saw it, as runs, or what all of it is. Only for the bake.
    pub fn runs(&self, key: usize, t: usize, left: bool) -> std::result::Result<&[u16], u8> {
        let some = |kind: u64| self.measured.get(kind | key as u64).map(|r| one(r, t)).filter(|r| !r.is_empty());
        let own = self.found(STANDING, key as u64).filter(|_| left);
        let (record, coder, n, count) = match own {
            Some(r) => (Some(one(r, t)).filter(|r| !r.is_empty()), self.stands.as_ref(), 64, 3),
            None => (some(SEEN), Some(&self.seen), 256, 1),
        };
        match record {
            Some(r) => Ok(self.kept.as_ref().unwrap()[own.is_some() as usize].tile(key, t, |row| coder.unwrap().rows(r, n, count, row))),
            None => Err(if some(TILES).is_some() { LAND } else { SEA }),
        }
    }
    /// Whether satellites saw anything but sea on it.
    pub fn saw_any(&self, key: usize, t: usize) -> bool { [SEEN, TILES].iter().any(|kind| self.measured.get(kind | key as u64).is_some_and(|r| !one(r, t).is_empty())) }
    /// Which of `SHARES` holds for each sample of a tile, or nothing where hardly any picture shows water.
    pub fn often(&self, key: usize, t: usize) -> Option<Vec<u8>> {
        self.measured.get(OFTEN | key as u64).map(|r| one(r, t)).filter(|r| !r.is_empty()).map(|r| self.often.read(r, 256, 1).kind)
    }
    pub fn deep(&self, key: usize) -> Option<Stand> { self.measured.get(DEEP | key as u64).map(|r| self.seen.read(r, 256, 1)) }

    fn patch(&self, level: u8, x: u32, y: u32) -> Option<Piece> {
        if x >= GRID as u32 || y >= GRID as u32 { return None }
        let key = (y as usize * GRID + x as usize) as u64;
        let floor = self.coarse(FLOOR, key as usize, level)?;
        let land = self.coarse(COARSE, key as usize, level).unwrap_or_default();
        let stand = self.found(STANDS, key).map(|r| self.stands.as_ref().unwrap().read(r, 8, (level - COARSEST) as usize + 1));
        let plain = if land.is_empty() { SEA } else { LAND };
        Some(Piece { land, floor, stand, plain })
    }
    fn square(&self, level: u8, x: u32, y: u32) -> Option<Piece> {
        let (px, py) = (x / 8, y / 8);
        let key = py as usize * GRID + px as usize;
        if px >= GRID as u32 || py >= GRID as u32 || self.about[key] & 1 == 0 { return None }
        let t = (y % 8 * 8 + x % 8) as usize;
        let land = self.measured.get(TILES | key as u64).and_then(|_| self.tile(key, t, level, &self.piece(PATCH, px, py).unwrap().land)).unwrap_or_default();
        let stand = self.found(STANDING, key as u64).map(|r| one(r, t)).filter(|r| !r.is_empty());
        let stand = stand.map(|r| self.stands.as_ref().unwrap().read(r, 64, (level - PATCH) as usize));
        let plain = if land.is_empty() { SEA } else { LAND };
        Some(Piece { land, floor: Vec::new(), stand, plain })
    }

    /// Calls for every piece that a window of a level touches: the piece, or nothing beyond the sheet, its samples to a side, and the spans that both share: how many samples of
    /// a row, where they begin in the window and in the piece.
    fn each(&self, level: u8, x0: i32, y0: i32, w: usize, h: usize, mut row: impl FnMut(Option<&Piece>, usize, usize, usize)) {
        let n = if level <= PATCH { 1i32 << level } else { 256 >> (FINEST - level) };
        for y in y0.div_euclid(n)..=(y0 + h as i32 - 1).div_euclid(n) { for x in x0.div_euclid(n)..=(x0 + w as i32 - 1).div_euclid(n) {
            let p = if x < 0 || y < 0 { None } else { self.piece(level, x as u32, y as u32) };
            let (left, right) = (x0.max(x * n), (x0 + w as i32).min((x + 1) * n));
            for j in y0.max(y * n)..(y0 + h as i32).min((y + 1) * n) {
                row(p.as_deref(), (right - left) as usize, (j - y0) as usize * w + (left - x0) as usize, ((j - y * n) * n + left - x * n) as usize)
            }
        } }
    }
    /// The floor of the sea in millimetres over a window, from that of level 8 on as tiles foretell their children.
    fn floors(&self, level: u8, x0: i32, y0: i32, w: usize, h: usize) -> Vec<i32> {
        let mut out = vec![VOID; w * h];
        if level <= PATCH {
            self.each(level, x0, y0, w, h, |p, many, to, from| if let Some(p) = p {
                for (o, &z) in out[to..][..many].iter_mut().zip(&p.floor[from..]) { *o = mm(z).min(-500) }
            });
            if level < PATCH && !out.contains(&VOID) { even(&mut out, w) }
            return out;
        }
        let (px, py) = (x0.div_euclid(2) - 1, y0.div_euclid(2) - 1);
        let (pw, ph) = ((w + 1) / 2 + 4, (h + 1) / 2 + 4);
        let above = self.floors(level - 1, px, py, pw, ph);
        let (sx, sy) = ((x0 - 2 * (px + 1)) as usize, (y0 - 2 * (py + 1)) as usize);
        let mut across = vec![0; w * ph];
        for (row, out) in above.chunks_exact(pw).zip(across.chunks_exact_mut(w)) {
            for (i, o) in out.iter_mut().enumerate() {
                let q = i + sx;
                let k = 1 + q / 2;
                *o = if q & 1 == 0 { row[k] } else { tile::midpoint(row[k - 1], row[k], row[k + 1], row[k + 2]) }
            }
        }
        for (j, row) in out.chunks_exact_mut(w).enumerate() {
            let q = j + sy;
            let k = 1 + q / 2;
            if q & 1 == 0 { row.copy_from_slice(&across[k * w..][..w]); continue }
            let [a, b, c, d] = [k - 1, k, k + 1, k + 2].map(|k| &across[k * w..][..w]);
            for (i, o) in row.iter_mut().enumerate() { *o = tile::midpoint(a[i], b[i], c[i], d[i]) }
        }
        out
    }
    fn beds(&self, level: u8, x0: i32, y0: i32, w: usize, h: usize) -> Beds {
        // Coarser levels tell of the beds themselves.
        let (at, share) = if level <= PATCH { (level, 1.0) } else { (PATCH, 1.0 / (1 << (level - PATCH)) as f64) };
        let (x, y) = ((x0 as f64 * share).floor() as i32, (y0 as f64 * share).floor() as i32);
        let [bw, bh] = [w, h].map(|n| (n as f64 * share) as usize + 3);
        let (mut bed, mut sure) = (vec![0; bw * bh], vec![0f32; bw * bh]);
        self.each(at, x, y, bw, bh, |p, many, to, from| if let Some(p) = p { for k in 0..many {
            let (z, s) = match &p.stand {
                Some(s) if watery(s.kind[from + k]) => {
                    let laid = s.laid[from + k];
                    (high(if laid == AS_IS { s.level[from + k] } else { laid }), (s.kind[from + k] == SOUNDED) as u8 as f32)
                }
                _ => (p.land.get(from + k).map_or(0, |&z| mm(z)), 0.0),
            };
            (bed[to + k], sure[to + k]) = (z, s);
        } });
        Beds { w: bw, bed, sure, x: x0 as f64 * share - x as f64, y: y0 as f64 * share - y as f64, share }
    }

    /// Kinds, land and levels of a window before they are finished. The kind is `SEA` beyond all patches.
    fn raw(&self, level: u8, x0: i32, y0: i32, w: usize, h: usize) -> Raw {
        let mut r = Raw { w, kind: vec![SEA; w * h], ground: vec![0; w * h], level: vec![DRY; w * h], floor: Vec::new(), beds: Beds::default() };
        self.each(level, x0, y0, w, h, |p, many, to, from| {
            let Some(p) = p else { return };
            if !p.land.is_empty() { for (o, &z) in r.ground[to..][..many].iter_mut().zip(&p.land[from..]) { *o = mm(z) } }
            let Some(s) = &p.stand else { return r.kind[to..][..many].fill(p.plain) };
            r.kind[to..][..many].copy_from_slice(&s.kind[from..][..many]);
            for k in 0..many {
                if watery(s.kind[from + k]) { r.level[to + k] = high(s.level[from + k]) } else if s.laid[from + k] != AS_IS {
                    r.ground[to + k] = high(s.laid[from + k])
                }
            }
        });
        if level < FINEST { even(&mut r.ground, w) }
        let has = |k: u8| r.kind.contains(&k);
        if has(SEA) || r.level.iter().any(|&l| l != DRY && l < 3000) { r.floor = self.floors(level, x0, y0, w, h) }
        if has(LAKE) || has(SOUNDED) { r.beds = self.beds(level, x0, y0, w, h) }
        r
    }

    /// Finished ground and levels of water over a window of a level from `COARSEST` on.
    pub fn window(&self, level: u8, x0: i32, y0: i32, w: usize, h: usize) -> (Vec<i32>, Vec<i32>) {
        let cell = 64.0 * (1u32 << (FINEST - level)) as f64;
        let pad = finish::pad(cell);
        let r = self.raw(level, x0 - pad as i32, y0 - pad as i32, w + 2 * pad, h + 2 * pad);
        finish::finished(&r, cell)
    }

    /// Levels 2, 1 and 0, whole, from level 3.
    fn top(&self) -> &[(Vec<i32>, Vec<i32>)] {
        self.top.get_or_init(|| {
            let n = GRID << COARSEST;
            let rows = par::map(GRID, |y| self.window(COARSEST, 0, (y << COARSEST) as i32, n, 1 << COARSEST));
            let (mut ground, mut water) = (rows.iter().flat_map(|r| r.0.iter().copied()).collect::<Vec<_>>(), rows.iter().flat_map(|r| r.1.iter().copied()).collect::<Vec<_>>());
            let mut out = Vec::new();
            let mut n = n;
            while n > GRID {
                // Nothing lies to the west and the south of the sheet.
                let edged = |a: &[i32], none: i32| -> Vec<i32> { std::iter::repeat_n(none, n + 1).chain(a.chunks_exact(n).flat_map(|row| std::iter::once(none).chain(row.iter().copied()))).collect() };
                (ground, water) = halved(&edged(&ground, 0), &edged(&water, NOWHERE), n / 2);
                out.push((ground.clone(), water.clone()));
                n /= 2;
            }
            out
        })
    }

    /// A tile's ground in millimetres and the levels of its inland water, `W` samples to a side, from the ground of its parent, which is empty above the first tile. The water is
    /// empty where there is none.
    pub fn read(&self, id: Id, parent: &[i32]) -> (Vec<i32>, Vec<i32>) {
        let (x0, y0) = (id.x as i32 * 256 - RIM as i32, id.y as i32 * 256 - RIM as i32);
        let (ground, mut water) = if id.level < COARSEST {
            let (all, n) = (&self.top()[(COARSEST - 1 - id.level) as usize], GRID as i32 * (1 << id.level));
            let cut = |a: &[i32], none: i32| (0..W * W).map(|k| {
                let (x, y) = (x0 + (k % W) as i32, y0 + (k / W) as i32);
                if x < 0 || y < 0 || x >= n || y >= n { none } else { a[(y * n + x) as usize] }
            }).collect::<Vec<_>>();
            (cut(&all.0, VOID), cut(&all.1, DRY))
        } else {
            // Far from all land a tile is what its parent foretells.
            if id.level > PATCH && self.about[(id.y as usize >> (id.level - PATCH)) * GRID + (id.x as usize >> (id.level - PATCH))] & 4 == 0 {
                return (tile::subdivide(parent, id, W), Vec::new())
            }
            self.window(id.level, x0, y0, W, W)
        };
        if water.iter().all(|&l| l == DRY) { return (ground, Vec::new()) }
        for l in &mut water { if *l == 0 { *l = ABREAST } }
        (ground, water)
    }
}
