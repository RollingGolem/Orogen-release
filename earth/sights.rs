//! Places that surveys know finer than 64 m. `sights.txt` lists them, and their tiles lie in `source/earth/fine`, which `worldgen/earth/finer.rs` reads.
//!
//! A place is known at its finest level. All coarser ones and the details follow by the wavelet, and steps tell how much of it is kept: as much as the
//! source knows. `coded` does this for the ground of any place, whether a file has it (`settled`) or a survey just told it (`import`).
use super::{edits::{self, Edit}, grid, ground::{self, Earth}};
use crate::catalog::{coder::{Tables, zigzag}, file::bytes, layout::{HALO, ROOT}, par, shelf::{self, Writer}, simd::{D, d3}};
use crate::worldgen::earth::{finer::{self, B, BANDS, BLOCKS, FIELDS, Finer, Place, STEP, T, blocks_of, foretold, loudness, walk}, layers::{RIM, W}};
use crate::worldgen::tile::{self, DRY, Id, SUNK, lift, midpoint};
use std::collections::HashMap;
use std::io::{Error, Result};
use std::process::Command;
use std::sync::{Arc, Mutex};

/// Steps against the ground from sample to sample, and the widest against the cells, at the finest level of a place, and by how many half octaves those of each coarser
/// level are finer, for its samples lift many. Along shores steps are half as wide as the source allows, or water would run over the beach.
const STEEP: f64 = 0.125;
const WIDEST: f64 = 0.125;
const FINER: f64 = 1.4;
/// Millimetres that land stands above the sea at least, which is more than a detail strays there.
const ASHORE: i32 = 300;

/// A line of `sights.txt`: metres to a cell of its source, latitude and longitude of the middle, kilometres from west to east and from south to north, metres over which it fades.
pub struct Line { pub name: String, pub source: String, pub kept: bool, pub cell: f64, pub at: [f64; 2], pub size: [f64; 2], pub fade: f64, pub first: u8, pub last: u8 }
/// Millimetres that a source knows level ground to, twice over, and what `gdalwarp` reads of it, the best first.
pub struct Source { pub step: f64, pub addresses: Vec<String> }
pub fn list(root: &str) -> (HashMap<String, Source>, Vec<Line>) {
    let all = edits::parsed(&std::fs::read_to_string(format!("{root}/earth/sights.txt")).expect("earth/sights.txt"));
    let sources = edits::of(&all, "source").map(|e| (e.words[0].clone(), Source { step: e.number(1), addresses: e.words[2..].to_vec() })).collect();
    let line = |e: &Edit| {
        let ([name, source], v) = ([0, 1].map(|k| e.words[k].clone()), (2..10).map(|k| e.number(k)).collect::<Vec<_>>());
        Line { name, source, kept: e.verb == "kept", cell: v[0], at: [v[1], v[2]], size: [v[3], v[4]], fade: v[5], first: v[6] as u8, last: v[7] as u8 }
    };
    (sources, all.iter().filter(|e| e.verb != "source").map(line).collect())
}

/// Ground down to any tile: that of level 11 as `base` has it, and finer as `more` knows it from that of its parent. It keeps what it made.
struct Chain<'a> { base: Ground<'a>, more: More<'a>, held: Mutex<HashMap<Id, Arc<Vec<i32>>>> }
fn above(id: Id) -> Id { Id { level: id.level - 1, x: id.x / 2, y: id.y / 2 } }
impl<'a> Chain<'a> {
    fn new(base: Ground<'a>, more: More<'a>) -> Self { Chain { base, more, held: Mutex::default() } }
    fn get(&self, id: Id) -> Arc<Vec<i32>> {
        if let Some(z) = self.held.lock().unwrap().get(&id) { return z.clone() }
        let z = Arc::new(if id.level == 11 { (self.base)(id) } else {
            let p = self.get(above(id));
            (self.more)(id, &p).unwrap_or_else(|| tile::subdivide(&p, id, W))
        });
        self.held.lock().unwrap().insert(id, z.clone());
        z
    }
    /// Ground over an area of a level.
    fn window(&self, level: u8, Area { from: [x, y], size: [w, h] }: Area) -> Vec<i32> {
        let mut ids: Vec<Id> = (y / 256..=(y + h - 1) / 256).flat_map(|b| (x / 256..=(x + w - 1) / 256).map(move |a| Id { level, x: a as u32, y: b as u32 })).collect();
        // Level by level, so that no two hands make the same tile.
        for l in 11..level {
            let mut some: Vec<Id> = ids.iter().map(|i| Id { level: l, x: i.x >> level - l, y: i.y >> level - l }).collect();
            some.sort_by_key(|i| (i.x, i.y));
            some.dedup();
            par::each(some.len(), |k| { self.get(some[k]); });
        }
        let tiles = par::map(ids.len(), |k| self.get(ids[k]));
        let mut out = vec![0; w * h];
        for (id, z) in ids.drain(..).zip(tiles) {
            let [left, low] = [id.x, id.y].map(|v| v as usize * 256);
            let (a, b) = (x.max(left), (x + w).min(left + 256));
            for j in y.max(low)..(y + h).min(low + 256) { out[(j - y) * w + a - x..][..b - a].copy_from_slice(&z[(j - low + RIM) * W + a - left + RIM..][..b - a]) }
        }
        out
    }
}

type Ground<'a> = &'a (dyn Fn(Id) -> Vec<i32> + Sync);
type More<'a> = &'a (dyn Fn(Id, &[i32]) -> Option<Vec<i32>> + Sync);

/// What is known of a place: millimetres at its finest level, over whole tiles of it from a sample on, and what of the parent of its first level it leaves as it is.
struct Known { place: Place, step: f64, area: Area, z: Vec<i32>, left: Vec<Option<i32>> }
/// Samples on the lattice of a level: the first, and how many.
#[derive(Clone, Copy)] struct Area { from: [usize; 2], size: [usize; 2] }
impl Area {
    /// All tiles of a level in a list.
    fn of(tiles: &[Id], level: u8) -> Area {
        let own = || tiles.iter().filter(|i| i.level == level).map(|i| [i.x, i.y].map(|v| v as usize));
        let [x, y] = [0, 1].map(|k| own().fold((usize::MAX, 0), |(a, b), i| (a.min(i[k]), b.max(i[k] + 1))));
        Area { from: [x.0 * 256, y.0 * 256], size: [(x.1 - x.0) * 256, (y.1 - y.0) * 256] }
    }
    /// So many levels up. Every level down to the parents of a first one begins with a whole block.
    fn up(self, levels: u8) -> Area { Area { from: self.from.map(|v| v >> levels), size: self.size.map(|v| v >> levels) } }
}
impl Known {
    /// `parent` is the ground on which `z` was found.
    fn new(place: Place, step: f64, area: Area, z: Vec<i32>, parent: &[i32]) -> Known {
        // Water, and whatever a survey does not reach, is what the parent foretells down to the last sample.
        let (s, [w, h]) = (place.last - place.first + 1, area.size);
        let at = |x: isize, y: isize| z[mirrored(y, h) * w + mirrored(x, w)];
        let foretold = |x: usize, y: usize| (0..s).all(|l| {
            let (t, n) = (1isize << l, 1isize << s - l);
            (0..n * n).filter(|q| (q % n | q / n) & 1 == 1).all(|q| {
                let (x, y, dx, dy) = ((x << s) as isize + q % n * t, (y << s) as isize + q / n * t, t * (1 - (q / n & 1)), t * (q / n & 1));
                at(x, y) == midpoint(at(x - 3 * dx, y - 3 * dy), at(x - dx, y - dy), at(x + dx, y + dy), at(x + 3 * dx, y + 3 * dy))
            })
        });
        let wide = w >> s;
        let same = par::map(h >> s, |y| (0..wide).map(|x| parent[y * wide + x] == z[(y << s) * w + (x << s)] && foretold(x, y)).collect::<Vec<_>>()).concat();
        let left = grid::opened(&same, wide, 3).iter().zip(parent).map(|(&same, &p)| same.then_some(p)).collect();
        Known { place, step, area, z, left }
    }
}

/// A level of a place in steps: the means, or what of them the parent lacks, beside the details of rows, and the details of columns beside those of both. `wide` and `high` count
/// pairs of samples, `from` is the first pair on the lattice, and every block of 8 x 8 has the number of its step.
struct Layer { level: u8, first: bool, from: [usize; 2], wide: usize, high: usize, low: Vec<i32>, up: Vec<i32>, steps: Vec<u8> }
impl Layer {
    /// Eight details from a pair of samples on, none past the edges.
    fn eight(&self, band: usize, x: i64, y: i64) -> [i32; B] {
        if x < 0 || y < 0 || x >= self.wide as i64 || y >= self.high as i64 { return [0; B] }
        *[&self.low, &self.up][band / 2][(2 * y as usize + band % 2) * self.wide + x as usize..].first_chunk().unwrap()
    }
    /// What the record of a tile tells: contexts and numbers, or nothing where it is all silent.
    fn told(&self, id: Id) -> Vec<(u16, u32)> {
        let (x0, y0) = ((id.x as usize * T) as i64 - self.from[0] as i64, (id.y as usize * T) as i64 - self.from[1] as i64);
        let mut blocks = vec![[0u8; 3]; BLOCKS * BLOCKS];
        for b in FIELDS.iter().flat_map(|(pieces, rows)| blocks_of(pieces, *rows)) {
            let (x, y) = (x0 + (b % BLOCKS * B) as i64, y0 + (b / BLOCKS * B) as i64);
            let all = |band: usize| (0..B as i64).flat_map(move |j| self.eight(band, x, y + j));
            let sum = |bands: std::ops::Range<usize>| -> u32 { bands.flat_map(all).map(|v| v.unsigned_abs().min(1 << 20)).sum() };
            blocks[b] = [if self.first { loudness(3 * sum(0..1)) } else { 0 }, loudness(sum(1..BANDS)), 0];
            blocks[b][2] = if blocks[b][0] | blocks[b][1] == 0 { foretold(&blocks, b, 2) as u8 } else {
                self.steps[y as usize / B * (self.wide / B) + x as usize / B]
            };
        }
        if blocks.iter().all(|b| b[0] | b[1] == 0) { return Vec::new() }
        let mut symbols = Vec::with_capacity(50_000);
        walk(self.first, FIELDS.len(), |what, pieces, row, page, contexts, out| {
            if what < BANDS {
                let mut out = out.as_chunks_mut::<B>().0.iter_mut();
                for &[x, y, wide] in pieces {
                    for i in (0..wide).step_by(B) { *out.next().unwrap() = self.eight(what, x0 + (x + i) as i64, y0 + (y + row) as i64).map(|v| zigzag(v) as i32) }
                }
            } else {
                out.fill(0);
                for (o, b) in out.iter_mut().zip(blocks_of(pieces, row)) { *o = zigzag(blocks[b][what - BANDS] as i32 - foretold(&blocks, b, what - BANDS)) as i32 }
            }
            symbols.extend(contexts.iter().zip(&*out).map(|(&c, &u)| (page as u16 + c as u16, u as u32)));
        }, |_, _, _, _, _| {});
        symbols
    }
}

/// How many steps a detail measures. It counts from 0.62 of one on.
#[inline(always)] fn counted(v: i32, step: i32) -> i32 { let n = (v.unsigned_abs() as f32 / step as f32 + 0.38) as i32; if v < 0 { -n } else { n } }
#[inline(always)] fn mirrored(k: isize, n: usize) -> usize { (if k < 0 { -k } else if k >= n as isize { 2 * (n as isize - 1) - k } else { k }) as usize }

/// Parts ground into means beside the details of rows, and the details of columns beside those of both.
fn split(z: &[i32], w: usize, h: usize, most: i32) -> [Vec<i32>; 2] {
    let row = |k: isize| &z[mirrored(k, h) * w..][..w];
    let mut up = vec![0; w * h / 2];
    par::chunks(&mut up, w, |r, out| {
        let k = 2 * r as isize + 1;
        let [own, a, b, c, d] = [k, k - 3, k - 1, k + 1, k + 3].map(row);
        for (((((o, own), a), b), c), d) in out.iter_mut().zip(own).zip(a).zip(b).zip(c).zip(d) { *o = own - midpoint(*a, *b, *c, *d) }
    });
    let mut low = vec![0; w * h / 2];
    par::chunks(&mut low, w, |r, out| {
        let (before, own) = (&up[r.saturating_sub(1) * w..][..w], &up[r * w..][..w]);
        for (((o, z), a), b) in out.iter_mut().zip(row(2 * r as isize)).zip(before).zip(own) { *o = z + lift(*a, *b, most) }
    });
    for all in [&mut low, &mut up] {
        par::chunks(all, w, |_, row| {
            let z = row.to_vec();
            let (means, details) = row.split_at_mut(w / 2);
            for (i, d) in details.iter_mut().enumerate() {
                let k = 2 * i as isize + 1;
                let [a, b, c, e] = [k - 3, k - 1, k + 1, k + 3].map(|k| z[mirrored(k, w)]);
                *d = z[k as usize] - midpoint(a, b, c, e);
            }
            for (i, m) in means.iter_mut().enumerate() { *m = z[2 * i] + lift(details[i.saturating_sub(1)], details[i], most) }
        });
    }
    [low, up]
}

/// The levels of a place, from the finest.
fn coded(mut k: Known, now: &Chain) -> Vec<Layer> {
    let Place { first, last, .. } = k.place;
    let ([w, h], cell) = (k.area.size, ROOT / 256.0 / (1u64 << last) as f64);
    let share = k.place.share();
    for z in &mut k.z { if *z > 0 && *z < ASHORE { *z = ASHORE } }
    // Where what is known meets water that it leaves as it is.
    let s = last - first + 1;
    let [left, dry] = [true, false].map(|left| grid::grown(&k.left.iter().map(|l| l.is_some() == left).collect::<Vec<_>>(), w >> s, 1, true));
    let shore = |x: usize, y: usize| { let k = (y >> s) * (w >> s) + (x >> s); left[k] && dry[k] };
    // Of each block of 16 samples the half octaves of its step at the finest level.
    let (bw, bh) = (w / 16, h / 16);
    let mut logs: Vec<f32> = par::map(bh, |j| (0..bw).map(|i| {
        let (mut steep, mut wet, mut dry) = (0i64, false, false);
        for y in j * 16..j * 16 + 16 { for x in i * 16..i * 16 + 16 {
            let a = y.min(h - 2) * w + x.min(w - 2);
            let v = [k.z[a], k.z[a + 1], k.z[a + w], k.z[a + w + 1]];
            let (low, high) = (v[0].min(v[1]).min(v[2]).min(v[3]), v[0].max(v[1]).max(v[2]).max(v[3]));
            steep += (high - low) as i64;
            wet |= low <= 0;
            dry |= high > 0;
        } }
        let by = wet && dry || [0, 8, 15].iter().any(|a| [0, 8, 15].iter().any(|b| shore(i * 16 + a, j * 16 + b)));
        let step = if by { k.step / 2.0 } else { (STEEP * steep as f64 / 256.0).min(WIDEST * 1e3 * cell).max(k.step) };
        (2.0 * (step / 12.5).log2()) as f32
    }).collect::<Vec<_>>()).concat();
    logs = grid::evened(&logs, bw, 3, [grid::Past::Last; 2]);
    let (mut z, mut size, mut out) = (std::mem::take(&mut k.z), [w, h], Vec::new());
    for level in (first..=last).rev() {
        let [mut low, mut up] = split(&z, size[0], size[1], finer::most(level));
        let [x0, y0] = k.area.up(last - level).from;
        let (wide, high) = (size[0] / 2, size[1] / 2);
        let (bw, bh, side) = (wide / B, high / B, 16.0 * cell * (1 << last - level) as f64);
        let steps: Vec<u8> = par::map(bh, |j| (0..bw).map(|i| {
            // As much wider as the place counts less, there and where its details reach.
            let at = |k: usize, n: usize| (n as f64 / 16.0 + k as f64 - 0.35) * side - ROOT / 2.0;
            let most = (0..25).map(|q| share(at(i, x0) + (q % 5) as f64 * 0.425 * side, at(j, y0) + (q / 5) as f64 * 0.425 * side)).fold(1e-4, f64::max);
            (logs[j * bw + i] as f64 - FINER * (last - level) as f64 - 2.0 * most.log2()).round().clamp(0.0, 31.0) as u8
        }).collect::<Vec<_>>()).concat();
        let means: Vec<i32> = low.chunks_exact(size[0]).flat_map(|r| r[..wide].iter().copied()).collect();
        if level == first {
            // Ground that is left as it is moves with that of the parent.
            let parent: Vec<i32> = now.window(first - 1, k.area.up(s)).iter().zip(&k.left).map(|(p, l)| l.unwrap_or(*p)).collect();
            for (row, parent) in low.chunks_exact_mut(size[0]).zip(parent.chunks_exact(wide)) { for (m, p) in row.iter_mut().zip(parent) { *m -= p } }
        }
        let step = |i: usize, j: usize| STEP[steps[j / B * bw + i % wide / B] as usize];
        for all in [&mut low, &mut up] { par::chunks(all, size[0], |j, row| for (i, v) in row.iter_mut().enumerate() { *v = counted(*v, step(i, j)) }) }
        out.push(Layer { level, first: level == first, from: [x0 / 2, y0 / 2], wide, high, low, up, steps });
        // The next level is told by the mean of its four blocks.
        let (half, mean) = (bw / 2, |q: usize| (logs[q] + logs[q + 1] + logs[q + bw] + logs[q + bw + 1]) / 4.0);
        if level > first { logs = (0..half * (bh / 2)).map(|k| mean(k / half * 2 * bw + k % half * 2)).collect() }
        (z, size) = (means, [wide, high]);
    }
    out
}

/// Finer ground that a file has: the place of a tile, its ground from that of its parent, and all tiles of each place.
struct Had<'a> { place: &'a (dyn Fn(Id) -> Option<usize> + Sync), ground: More<'a>, tiles: &'a [Vec<Id>] }
struct To(*mut i32);
unsafe impl Sync for To {}
impl Had<'_> {
    /// What is known of a place, by the finest tiles of it.
    fn known(&self, number: usize, place: Place, step: f64, before: &Chain) -> Known {
        let area = Area::of(&self.tiles[number], place.last);
        let z = self.laid(number, place, area, before);
        Known::new(place, step, area, z, &before.window(place.first - 1, area.up(place.last - place.first + 1)))
    }
    /// Ground at the finest level of a place, by its own tiles and by what their parents foretell elsewhere.
    fn laid(&self, number: usize, place: Place, area: Area, chain: &Chain) -> Vec<i32> {
        let mut out = vec![0; area.size[0] * area.size[1]];
        let (up, to) = (place.last - place.first, To(out.as_mut_ptr()));
        let [x, y] = [0, 1].map(|k| (area.from[k] / 256 >> up, (area.from[k] + area.size[k] - 1) / 256 >> up));
        let tops: Vec<Id> = (y.0..=y.1).flat_map(|b| (x.0..=x.1).map(move |a| Id { level: place.first, x: a as u32, y: b as u32 })).collect();
        chain.window(place.first - 1, area.up(up + 1));
        par::each(tops.len(), |k| self.fill(tops[k], &chain.get(above(tops[k])), number, place.last, area, &to));
        out
    }
    fn fill(&self, id: Id, parent: &[i32], number: usize, last: u8, area: Area, to: &To) {
        let ([x, y], side) = ([id.x, id.y].map(|v| (v as usize) << last - id.level + 8), 256usize << last - id.level);
        let Area { from, size } = area;
        if x + side <= from[0] || y + side <= from[1] || x >= from[0] + size[0] || y >= from[1] + size[1] { return }
        let z = if (self.place)(id) == Some(number) { (self.ground)(id, parent).unwrap() } else { tile::subdivide(parent, id, W) };
        if id.level < last { return par::each(4, |q| self.fill(id.child(q as u32), &z, number, last, area, to)) }
        // No two tiles share a sample.
        for j in 0..256 {
            unsafe { std::slice::from_raw_parts_mut(to.0.add((y - from[1] + j) * size[0] + x - from[0]), 256) }.copy_from_slice(&z[(j + RIM) * W + RIM..][..256])
        }
    }
}

/// The records of a place.
fn records(layers: &[Layer], tiles: &[Id], number: usize, tables: &Tables) -> Vec<Vec<u8>> {
    par::map(tiles.len(), |k| {
        let told = layers.iter().find(|l| l.level == tiles[k].level).unwrap().told(tiles[k]);
        let mut out = (number as u16).to_le_bytes().to_vec();
        if !told.is_empty() { out.extend(tables.packed(&told)) }
        out
    })
}

/// Codes some places as a file had them, on `base`, in another file anew on `parent`, those within others after these.
fn settled(was: &Finer, base: Ground, parent: Ground, some: &[usize], (sources, lines): &(HashMap<String, Source>, Vec<Line>), to: &str) -> Result<()> {
    let (tiles, place, ground) = (tiles_of(was), |id: Id| was.get(id).map(|t| t.0), |id: Id, z: &[i32]| was.finer(id, z));
    let had = Had { place: &place, ground: &ground, tiles: &tiles };
    for first in 12..=16 {
        let f = Finer::open(to)?;
        if !some.iter().any(|&k| f.places[k].first == first) { continue }
        let more = |id: Id, z: &[i32]| f.finer(id, z);
        let mut w = Writer::more(to)?;
        for &k in some.iter().filter(|&&k| f.places[k].first == first) {
            let step = lines.iter().find(|l| l.name == f.names[k]).map_or(100.0, |l| sources[&l.source].step);
            let (before, now) = (Chain::new(base, &ground), Chain::new(parent, &more));
            let layers = coded(had.known(k, f.places[k], step, &before), &now);
            for (id, r) in tiles[k].iter().zip(records(&layers, &tiles[k], k, &f.tables)) { w.add(finer::number(*id), &r)? }
        }
        w.done()?;
    }
    Ok(())
}
/// The tiles of each place.
fn tiles_of(f: &Finer) -> Vec<Vec<Id>> {
    let mut out = vec![Vec::new(); f.names.len()];
    for id in f.shelf.numbers().filter_map(finer::tile) { out[f.get(id).unwrap().0].push(id) }
    out
}
fn fine(root: &str) -> String { format!("{root}/source/earth/fine") }
/// The finished ground of a tile of level 11 with its rim.
fn level11(e: &Earth, id: Id) -> Vec<i32> { e.afar(11, id.x as i32 * 256 - RIM as i32, id.y as i32 * 256 - RIM as i32, W, W).0 }

/// A flat map about a place, in metres east and north of its middle: Lambert's of equal areas. On this `gdalwarp` lays a survey. Its ball has as much ground up to each latitude as the
/// Earth, whose sines are those of the sheet.
struct Flat { up: D, east: D, north: D, scale: [f64; 2], told: String }
const EQUATOR: f64 = 6_378_137.0;
const FLATNESS: f64 = 0.006_694_379_990_141;
/// The sine of a latitude on that ball, by the share of the ground, and that of a latitude there on the Earth.
fn swelled(s: f64) -> f64 { area(s) / area(1.0) }
fn area(s: f64) -> f64 { let e = FLATNESS.sqrt(); (1.0 - FLATNESS) * (s / (1.0 - FLATNESS * s * s) + ((1.0 + e * s) / (1.0 - e * s)).ln() / (2.0 * e)) }
fn shrunk(b: f64) -> f64 { (0..5).fold(b, |s, _| s - (swelled(s) - b) * area(1.0) * (1.0 - FLATNESS * s * s).powi(2) / (2.0 * (1.0 - FLATNESS))) }
/// A way from the Earth's centre with another sine of its latitude.
fn tilted(up: D, to: f64) -> D { let [x, y, z] = up.xyz(); let c = ((1.0 - to * to) / (1.0 - z * z)).sqrt(); d3(x * c, y * c, to) }
impl Flat {
    fn new([lat, lon]: [f64; 2]) -> Flat {
        let ((sine, cosine), (sin, cos)) = (lat.to_radians().sin_cos(), lon.to_radians().sin_cos());
        let (s, ball) = (swelled(sine), EQUATOR * (area(1.0) / 2.0).sqrt());
        let c = (1.0 - s * s).sqrt();
        let wider = EQUATOR * cosine / ((1.0 - FLATNESS * sine * sine).sqrt() * ball * c);
        let told = format!("+proj=laea +lat_0={lat} +lon_0={lon} +datum=WGS84");
        Flat { up: d3(c * cos, c * sin, s), east: d3(-sin, cos, 0.0), north: d3(-s * cos, -s * sin, c), scale: [ball * wider, ball / wider], told }
    }
    fn to(&self, up: D) -> [f64; 2] {
        let v = tilted(up, swelled(up.z()));
        let k = (2.0 / (1.0 + v.dot(self.up))).sqrt();
        [self.scale[0] * k * v.dot(self.east), self.scale[1] * k * v.dot(self.north)]
    }
    fn from(&self, [x, y]: [f64; 2]) -> D {
        let (a, b) = (x / self.scale[0], y / self.scale[1]);
        let c = 1.0 - (a * a + b * b) / 2.0;
        let k = ((1.0 + c) / 2.0).sqrt();
        let v = self.up * c + self.east * (a * k) + self.north * (b * k);
        tilted(v, shrunk(v.z()))
    }
}

/// Metres above the sea that a source knows in the cells of a place, row by row from the north, and NaN where it knows none.
fn fetched(flat: &Flat, line: &Line, source: &Source) -> Result<Vec<f32>> {
    let words: Vec<&str> = source.addresses.iter().map(|w| w.as_str()).collect();
    match words[..] {
        [] => Err(Error::other(format!("{} has no address", line.source))),
        // Tiles of a map on the net, whose red, green and blue are the digits of a height. Not every level reaches everywhere.
        ["tiles", side, red, green, blue, more, address] => {
            let [side, red, green, blue, more] = [side, red, green, blue, more].map(|w| w.parse::<f64>().expect("sights.txt: digits"));
            let finest = ((40_075_016.68 / side * line.at[0].to_radians().cos() / line.cell).log2() - 0.25).ceil() as i32;
            let told = TILES.replace('\n', "").replace("ADDRESS", &address.replace('{', "${")).replace("SIDE", &side.to_string());
            let levels: Vec<String> = (finest - 3..=finest).rev().map(|level| told.replace("LEVEL", &level.to_string())).collect();
            let v = warped(flat, line, &levels, 3)?;
            let n = v.len() / 3;
            Ok((0..n).map(|k| (red * v[k] as f64 + green * v[k + n] as f64 + blue * v[k + 2 * n] as f64 + more) as f32).collect())
        }
        [ref all @ .., "less", other] => Ok(warped(flat, line, &squares(flat, line, all), 1)?.iter().zip(warped(flat, line, &[other.into()], 1)?).map(|(a, b)| a - b).collect()),
        ref all => warped(flat, line, &squares(flat, line, all), 1),
    }
}
const TILES: &str = r#"<GDAL_WMS><Service name="TMS"><ServerUrl>ADDRESS</ServerUrl></Service>
<DataWindow><UpperLeftX>-20037508.342789244</UpperLeftX><UpperLeftY>20037508.342789244</UpperLeftY><LowerRightX>20037508.342789244</LowerRightX>
<LowerRightY>-20037508.342789244</LowerRightY><TileLevel>LEVEL</TileLevel><TileCountX>1</TileCountX><TileCountY>1</TileCountY><YOrigin>top</YOrigin></DataWindow>
<Projection>EPSG:3857</Projection><BlockSizeX>SIDE</BlockSizeX><BlockSizeY>SIDE</BlockSizeY><BandsCount>3</BandsCount><MaxConnections>8</MaxConnections>
<ZeroBlockHttpCodes>204,404</ZeroBlockHttpCodes></GDAL_WMS>"#;
/// Addresses with the name of each square degree of a place, by its north-west corner, in place of `{nw}`.
fn squares(flat: &Flat, line: &Line, all: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = (0..81).map(|k| {
        let [x, y, z] = flat.from([((k % 9) as f64 / 8.0 - 0.5) * 1e3 * line.size[0], ((k / 9) as f64 / 8.0 - 0.5) * 1e3 * line.size[1]]).xyz();
        let (north, west) = (z.atan2(x.hypot(y)).to_degrees().ceil() as i32, (-y.atan2(x).to_degrees()).ceil() as i32);
        format!("{}{:02}{}{:03}", if north > 0 { 'n' } else { 's' }, north.abs(), if west > 0 { 'w' } else { 'e' }, west.abs())
    }).collect();
    names.sort();
    names.dedup();
    all.iter().flat_map(|a| if a.contains("{nw}") { names.iter().map(|n| a.replace("{nw}", n)).collect() } else { vec![a.to_string()] }).collect()
}
fn cells(line: &Line) -> [usize; 2] { line.size.map(|km| (1e3 * km / line.cell).round_ties_even() as usize) }
/// The edges of a place in the west, the south, the east and the north, in metres from its middle. Its cells begin at the north-west corner.
fn edges(line: &Line) -> [f64; 4] { let ([w, h], [x, y]) = (cells(line).map(|n| n as f64 * line.cell), line.size.map(|km| 500.0 * km)); [-x, y - h, w - x, y] }
fn warped(flat: &Flat, line: &Line, addresses: &[String], bands: usize) -> Result<Vec<f32>> {
    let ([w, h], out) = (cells(line), format!("/dev/shm/orogen-{}", line.name));
    let mut c = Command::new("gdalwarp");
    c.args(["-q", "-overwrite", "-t_srs", &flat.told, "-te"]).args(edges(line).map(|v| v.to_string())).arg("-ts").args([w, h].map(|v| v.to_string()));
    c.args(["-r", "cubic", "-ot", "Float32", "-dstnodata", "nan", "-of", "ENVI"]).args(if bands == 3 { &["-srcnodata", "0 0 0"][..] } else { &[] });
    // The later ones lie on top. It cannot write to a pipe.
    c.args(addresses.iter().rev()).arg(&out).envs([("GDAL_HTTP_USERAGENT", "earth-baker/1.0"), ("GDAL_HTTP_MAX_RETRY", "5"), ("AWS_NO_SIGN_REQUEST", "YES")]);
    // Nothing is asked for but what the addresses name.
    c.envs([("GDAL_DISABLE_READDIR_ON_OPEN", "TRUE"), ("CPL_VSIL_CURL_ALLOWED_EXTENSIONS", ".tif,.tiff,.vrt")]);
    let done = c.output().map_err(|e| Error::other(format!("gdalwarp: {e}")))?;
    let raw = std::fs::read(&out).unwrap_or_default();
    for end in ["", ".hdr", ".aux.xml"] { let _ = std::fs::remove_file(format!("{out}{end}")); }
    if !done.status.success() || raw.len() != 4 * w * h * bands {
        return Err(Error::other(format!("gdalwarp has nothing for {}: {}", line.name, String::from_utf8_lossy(&done.stderr))));
    }
    Ok(raw.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

/// Takes away the moles, groynes and training walls that people built into lakes and rivers, whose level a survey shows as flat: what is narrow and long there and has
/// the same water on all sides, also that of the basins which such walls part from a river.
fn unwalled(z: &mut [f32], w: usize, cell: f64) {
    let (h, r, step) = (z.len() / w, (MOLE / cell / 2.0) as usize, ((4.0 / cell) as usize).max(1));
    if r == 0 { return }
    let own: Vec<f32> = z.iter().map(|v| if v.is_nan() { 0.0 } else { *v }).collect();
    let most = |of: &dyn Fn(usize) -> f32, r: usize| grid::extreme(&(0..w * h).map(of).collect::<Vec<_>>(), w, r, f32::max);
    let (low, high) = (most(&|k| -own[k], 1), most(&|k| own[k], 1));
    let flat: Vec<bool> = (0..w * h).map(|k| own[k] > 0.0 && high[k] + low[k] < 0.06).collect();
    // Broad waters: flat parts that rise and fall by less than land does.
    let (parts, count) = grid::label(|k| flat[k], w, h, false);
    let mut told = vec![[0f64; 3]; count + 1];
    for (k, &p) in parts.iter().enumerate().filter(|(_, p)| **p > 0) {
        let (t, x, y) = (&mut told[p as usize], k % w, k / w);
        t[0] += cell * cell;
        if x % step == 0 && y % step == 0 && x.min(y) >= 2 * step {
            t[1] += 1.0;
            t[2] += ((own[k] - own[k - 2 * step]).abs() + (own[k] - own[k - 2 * step * w]).abs()) as f64
        }
    }
    let broad: Vec<bool> = told.iter().map(|t| t[0] > POND && t[2] < EVEN * 2.0 * step as f64 * cell * t[1]).collect();
    if !broad.contains(&true) { return }
    let beside = most(&|k| if broad[parts[k] as usize] { own[k] } else { f32::MIN }, (3.0 * MOLE / cell) as usize);
    let still: Vec<bool> = parts.iter().enumerate().map(|(k, &p)| broad[p as usize] || p > 0 && told[p as usize][0] > 100.0 && (own[k] - beside[k]).abs() < 0.5).collect();
    let (low, high) = (most(&|k| if still[k] { -own[k] } else { f32::MIN }, r), most(&|k| if still[k] { own[k] } else { f32::MIN }, r));
    let amid = most(&|k| -high[k], r);
    let (parts, count) = grid::label(|k| amid[k] < 0.0 && !still[k] && high[k] + low[k] < 0.5 && own[k] + low[k] < 6.0, w, h, true);
    let mut boxes = vec![[usize::MAX, 0, usize::MAX, 0, 0]; count + 1];
    let built = || parts.iter().enumerate().filter(|(_, p)| **p > 0).map(|(k, p)| (k, *p as usize));
    for (k, p) in built() { let ([a, b, c, d, n], x, y) = (boxes[p], k % w, k / w); boxes[p] = [a.min(x), b.max(x + 1), c.min(y), d.max(y + 1), n + 1] }
    for (k, p) in built() { let [a, b, c, d, n] = boxes[p]; if (b - a).pow(2) + (d - c).pow(2) > 4 * n { z[k] = -low[k] } }
}
/// Metres across the widest of such walls, and square metres of the least such water, whose surface leans by less than so many metres to a metre.
const MOLE: f64 = 40.0;
const POND: f64 = 30_000.0;
const EVEN: f64 = 0.0014;

/// Between four samples of a raster, NaN where one is missing or past its edge.
fn between(a: &[f32], w: usize, x: f64, y: f64) -> f32 { if within(x, w) && within(y, a.len() / w) { grid::between(a, w, x, y) } else { f32::NAN } }
fn within(x: f64, w: usize) -> bool { x >= 0.0 && x < (w - 1) as f64 }
/// Carries a raster on where it is NaN, smoothly, from coarse to fine.
fn carried(a: &mut [f32], w: usize, h: usize) {
    let gaps: Vec<u32> = (0..w * h).filter(|&k| a[k].is_nan()).map(|k| k as u32).collect();
    if gaps.is_empty() { return }
    let mean = |some: &mut dyn Iterator<Item = f32>| { let (s, n) = some.filter(|v| !v.is_nan()).fold((0.0, 0.0), |(s, n), v| (s + v, n + 1.0)); s / n };
    if w.min(h) < 3 { let all = mean(&mut a.iter().copied()); return for k in gaps { a[k as usize] = if all.is_nan() { 0.0 } else { all } } }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let four = |x: usize, y: usize| (2 * y..(2 * y + 2).min(h)).flat_map(move |j| (2 * x..(2 * x + 2).min(w)).map(move |i| j * w + i));
    let mut low = par::map(ch, |y| (0..cw).map(|x| mean(&mut four(x, y).map(|k| a[k]))).collect::<Vec<_>>()).concat();
    carried(&mut low, cw, ch);
    let mut new = vec![0.0; gaps.len()];
    for round in 0..5 {
        par::chunks(&mut new, 4096, |c, out| for (o, &k) in out.iter_mut().zip(&gaps[c * 4096..]) {
            let k = k as usize;
            let [x, y] = [k % w, k / w].map(|v| v as f64 / 2.0 - 0.25);
            *o = if round == 0 { grid::between(&low, cw, x, y) } else { mean(&mut grid::around(k, w, h).chain([k]).map(|b| a[b])) }
        });
        for (&k, &v) in gaps.iter().zip(&new) { a[k as usize] = v }
    }
}

/// What a survey tells of a place, down to millimetres. Our beds stay under water, and so does our ground where people changed that of the survey. Where it knows nothing
/// its difference to ours goes on from what lies around.
fn surveyed(e: &Earth, line: &Line, step: f64, flat: &Flat, mut z: Vec<f32>, place: Place, tiles: &[Id], now: &Chain) -> Known {
    let ([w, h], [west, _, _, north], last) = (cells(line), edges(line), place.last);
    // Where a sample of a level lies on the raster.
    let at = |level: u8, x: usize, y: usize| {
        let [x, y] = [x, y].map(|v| v as f64 * ROOT / 256.0 / (1u64 << level) as f64 - ROOT / 2.0);
        let [x, y] = flat.to(e.sheet.at(x, y).up);
        [(x - west) / line.cell - 0.5, (north - y) / line.cell - 0.5]
    };
    let area = Area::of(tiles, last);
    let ([w1, h1], from, s) = (area.size, area.from, last - 11);
    let ([x0, y0], [bw, bh]) = (from.map(|v| (v >> s) - 1), area.size.map(|v| (v >> s) + 3));
    let (ground, water) = e.afar(11, x0 as i32, y0 as i32, bw, bh);
    let (salt, lake) = (|k: usize| ground[k] <= 0 && water[k] == DRY, |k: usize| water[k] > SUNK);
    // The parts of a raster, and by how many samples more our sea lies in each than our land.
    let ours = |there: &dyn Fn(usize) -> bool| {
        let (parts, count) = grid::label(there, w, h, false);
        let mut more = vec![0i64; count + 1];
        for k in 0..bw * bh {
            let [x, y] = at(11, x0 + k % bw, y0 + k / bw);
            if within(x, w) && within(y, h) { more[parts[y.round() as usize * w + x.round() as usize] as usize] += if salt(k) { 1 } else { -1 } }
        }
        more[0] = 0;
        (parts, more)
    };
    // Up to its tides, and where a survey knows nothing, which some tell by a 0, is the sea, if ours lies in most of it. So are low islands that we do not know: waves and ships.
    for z in &mut z { if *z == 0.0 { *z = f32::NAN } }
    let mut sea: Vec<bool> = z.iter().map(|&z| !(z >= TIDE)).collect();
    if sea.contains(&true) {
        let (parts, more) = ours(&|k| sea[k]);
        for (sea, p) in sea.iter_mut().zip(parts) { *sea = more[p as usize] > 0 }
        let (parts, more) = ours(&|k| !sea[k]);
        let mut tops = vec![WAVES; more.len()];
        for (z, &p) in z.iter().zip(&parts) { tops[p as usize] = z.max(tops[p as usize]) }
        for (sea, &p) in sea.iter_mut().zip(&parts) { *sea |= more[p as usize] >= 0 && tops[p as usize] <= WAVES }
    }
    let salty = sea.contains(&true);
    // Its floor sinks from the shore on.
    if salty {
        for ((z, away), _) in z.iter_mut().zip(grid::depth(|k| sea[k], w, h)).zip(&sea).filter(|s| *s.1) { *z = -1.0 - 0.35 * (away * line.cell as f32).min(30.0) }
    }
    // The parent knows the zero of heights better, and we how high waters stood when satellites saw them, and what people have changed.
    let seen: Vec<f32> = par::map(bw * bh, |k| { let [x, y] = at(11, x0 + k % bw, y0 + k / bw); between(&z, w, x, y) });
    let (above, by) = (area.up(last - place.first + 1), place.first - 12);
    let parent = now.window(place.first - 1, above);
    let lift = if salty { 0.0 } else {
        let wide = above.size[0];
        let mut off: Vec<f32> = par::map(parent.len(), |k| {
            let (i, j) = (k % wide, k / wide);
            if lake(((j >> by) + 1) * bw + (i >> by) + 1) { return f32::NAN }
            let [x, y] = at(place.first - 1, above.from[0] + i, above.from[1] + j);
            parent[k] as f32 * 1e-3 - between(&z, w, x, y)
        });
        off.retain(|v| !v.is_nan());
        if off.is_empty() { 0.0 } else { grid::median(&mut off) }
    };
    let higher: Vec<f32> = (0..bw * bh).map(|k| {
        let level = water[k] as f32 * 1e-3;
        let v = seen[k] + lift - level;
        if lake(k) && level.abs() > SEASON && v.abs() < SEASON { v } else { f32::NAN }
    }).collect();
    // The lowest that the survey has on our lakes about each sample.
    let still = grid::extreme(&(0..bw * bh).map(|k| if lake(k) { seen[k] + lift } else { f32::MAX }).collect::<Vec<_>>(), bw, 2, f32::min);
    let mut over = vec![0.0; bw * bh];
    if higher.iter().any(|v| !v.is_nan()) {
        let (far, who) = grid::nearest(|k| !higher[k].is_nan(), bw, bh);
        let near: Vec<f32> = who.iter().map(|&k| higher[k as usize]).collect();
        over = grid::evened(&grid::evened(&near, bw, 9, [grid::Past::Mirror; 2]), bw, 9, [grid::Past::Mirror; 2]);
        for (o, d) in over.iter_mut().zip(far) { *o *= (1.5 - (d as f32).sqrt() / 5.0).clamp(0.0, 1.0) }
    }
    let [new, old] = [e.seen(x0 as i32, y0 as i32, (x0 + bw) as i32, (y0 + bh) as i32), e.first_seen(x0 as i32, y0 as i32, (x0 + bw) as i32, (y0 + bh) as i32)];
    // Our ground was changed, by more than the survey lies from what satellites saw. Summits that were raised are not meant: the survey knows them better.
    let tops: Vec<_> = edits::of(&edits::read(&e.root), "top").map(|t| (e.cell(t.number(0), t.number(1)), t.number(2))).collect();
    let summit = |k: usize| tops.iter().any(|(at, reach)| [x0 + k % bw, y0 + k / bw].iter().zip(at).all(|(&v, at)| (v as f64 - at).abs() < reach + 1.0));
    let changed = |k: usize| {
        let [was, by] = [ground::metres(old.code[k]), new.code[k].abs_diff(old.code[k]) as f32 / ground::UNIT as f32];
        by > 2.0 && (seen[k] + lift - was).abs() < by && !summit(k)
    };
    let changed = grid::grown(&(0..bw * bh).map(changed).collect::<Vec<_>>(), bw, 1, true);
    let kept: Vec<f32> = changed.iter().map(|c| *c as u8 as f32).collect();
    // No further than some 150 m from our land, and from our sea.
    let near = |is: &dyn Fn(usize) -> bool| grid::grown(&(0..bw * bh).map(is).collect::<Vec<_>>(), bw, 2, true);
    let (ashore, afloat) = (near(&|k| !salt(k) && !lake(k)), near(&salt));
    // The ground that the parents foretell, and what more the survey knows.
    let told = Had { place: &|_| None, ground: &|_, _| None, tiles: &[] }.laid(0, place, area, now);
    let mut more: Vec<f32> = par::map(h1, |j| (0..w1).map(|i| {
        let [x, y] = at(last, from[0] + i, from[1] + j);
        let v = between(&z, w, x, y);
        let [a, b] = [i, j].map(|v| v as f64 / (1u32 << s) as f64 + 1.0);
        let near = [b, b.ceil()].map(|b| [a, a.ceil()].map(|a| b as usize * bw + a as usize));
        let any = |is: &dyn Fn(usize) -> bool| near.as_flattened().iter().any(|&k| is(k));
        if v.is_nan() { return if !(within(x, w) && within(y, h)) || any(&salt) || any(&lake) { 0.0 } else { v } }
        let (own, cell) = (told[j * w1 + i] as f32 * 1e-3, y.round() as usize * w + x.round() as usize);
        let level = near.as_flattened().iter().filter(|k| lake(**k)).map(|&k| water[k] as f32 * 1e-3).fold(f32::MIN, f32::max);
        let (share, over) = (1.0 - grid::between(&kept, bw, a, b), grid::between(&over, bw, a, b));
        let (v, still) = (v + lift - over, still[near[0][0]]);
        // Where the survey has our lake too, or its waves, ground stays under it.
        let brim = if level > f32::MIN && still < f32::MAX { level.max(still - over) } else { level };
        let v = if v < brim + 0.3 { v.min(level - 1.0) } else { v };
        // What the survey has as the sea far from ours is low land. What is low far from our land are waves, and whatever stands far out in a lake is as passing. The shores
        // of our lakes rise from our beds to the survey.
        let rises = if v < own { if sea[cell] && own < FLAT && !any(&|k| afloat[k]) { 0.0 } else { 1.0 } }
            else if sea[cell] || !any(&|k| ashore[k]) && (z[cell] < WAVES || level > f32::MIN) { 0.0 }
            else { (v - brim - 0.3) / 0.5 };
        1e3 * (v - own) * smoothed(share) * smoothed(rises)
    }).collect::<Vec<_>>()).concat();
    carried(&mut more, w1, h1);
    Known::new(place, step, area, told.iter().zip(&more).map(|(z, m)| z + m.round() as i32).collect(), &parent)
}
fn smoothed(share: f32) -> f32 { let s = share.clamp(0.0, 1.0); s * s * (3.0 - 2.0 * s) }
/// Metres by which a survey may see water higher or lower than ours. Beyond that it shows a bed.
const SEASON: f32 = 4.0;
/// Metres above the sea that surveys have its tides at, that waves reach, and that the flats along it do.
const TIDE: f32 = 1.0;
const WAVES: f32 = 5.0;
const FLAT: f32 = 5.0;

/// The tiles of a level that see a place, if only in the cells beyond their edges.
fn touched(p: &Place, level: u8) -> Vec<Id> {
    let side = ROOT / (1u64 << level) as f64;
    let rim = side * HALO as f64 / 256.0;
    let [x, y] = [0, 1].map(|k| {
        let (low, high) = p.corners.iter().map(|c| c[k] + ROOT / 2.0).fold((f64::MAX, 0f64), |(a, b), v| (a.min(v), b.max(v)));
        (((low - rim) / side) as u32, ((high + rim) / side) as u32)
    });
    let sees = |id: &Id| (0..4).all(|k| {
        let (a, b) = (p.corners[k], p.corners[(k + 1) % 4]);
        let low = [id.x, id.y].map(|v| v as f64 * side - ROOT / 2.0 - rim);
        (0..4).any(|q| {
            let [x, y] = [low[0] + (q & 1) as f64 * (side + 2.0 * rim), low[1] + (q >> 1) as f64 * (side + 2.0 * rim)];
            (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]) > 0.0
        })
    });
    (y.0..=y.1).flat_map(|y| (x.0..=x.1).map(move |x| Id { level, x, y })).filter(sees).collect()
}

/// Fetches a place of `sights.txt` with `gdalwarp` and codes it in place of what the file has of it, and places within it anew on this ground. Gives the patches
/// that it lies or lay on.
pub fn import(e: &Earth, name: &str) -> Result<Vec<usize>> {
    let (file, all) = (&fine(&e.root), list(&e.root));
    let (sources, lines) = &all;
    let line = lines.iter().find(|l| l.name == name).ok_or_else(|| Error::other(format!("sights.txt has no {name}")))?;
    if line.kept { return Err(Error::other(format!("{name} is kept: gdalwarp alone cannot read it from {}", line.source))) }
    let (source, flat) = (&sources[&line.source], Flat::new(line.at));
    let mut z = fetched(&flat, line, source)?;
    unwalled(&mut z, cells(line)[0], line.cell);
    let [west, south, east, north] = edges(line);
    let corners = [[west, south], [east, south], [east, north], [west, north]].map(|at| e.sheet.under(flat.from(at)));
    let place = Place { corners, fade: line.fade, first: line.first, last: line.last };
    let f = Finer::open(file)?;
    let (k, has) = (f.names.iter().position(|n| n == name).unwrap_or(f.names.len()), |id: Id| f.get(id).map(|t| t.0));
    let mut tiles = tiles_of(&f);
    tiles.resize(tiles.len().max(k + 1), Vec::new());
    let own: Vec<Id> = (place.first..=place.last).flat_map(|level| touched(&place, level)).filter(|&id| has(id).is_none_or(|p| p == k)).collect();
    let base = |id: Id| level11(e, id);
    let layers = {
        let others = |id: Id, z: &[i32]| if has(id) == Some(k) { None } else { f.finer(id, z) };
        let now = Chain::new(&base, &others);
        coded(surveyed(e, line, source.step, &flat, z, place, &own, &now), &now)
    };
    let mut w = Writer::more(file)?;
    for id in tiles[k].iter().filter(|id| !own.contains(id)) { w.add(finer::number(*id), &[])? }
    for (id, r) in own.iter().zip(records(&layers, &own, k, &f.tables)) { w.add(finer::number(*id), &r)? }
    let (mut places, mut names) = (f.places.clone(), f.names.clone());
    places.resize(tiles.len(), place);
    names.resize(tiles.len(), name.into());
    places[k] = place;
    w.add(finer::PLACES, bytes(&places.iter().map(|p| p.numbers()).collect::<Vec<_>>()))?;
    w.add(finer::NAMES, names.join("\n").as_bytes())?;
    w.done()?;
    // Whatever lies on the place before or now.
    let on = |id: &Id| id.level > 12 && (has(above(*id)) == Some(k) || own.contains(&above(*id)));
    let within: Vec<usize> = (0..places.len()).filter(|&p| p != k && tiles[p].iter().any(|id| id.level == places[p].first && on(id))).collect();
    settled(&f, &base, &base, &within, &all, file)?;
    shelf::swept(file)?;
    Ok(own.iter().chain(&tiles[k]).map(|id| ground::key((id.x >> (id.level - 8)) as i32, (id.y >> (id.level - 8)) as i32)).collect())
}
