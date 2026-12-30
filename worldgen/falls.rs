//! Where wide water falls. Samples of 64 m tell only that it stands high on one side and low on the other. A smooth line is drawn once between them, the lip,
//! from which every finer level lets the water leap as sharply as its cells can.
use super::earth::layers::{RIM, W};
use super::noise::{each, smoothstep64};
use super::spatial::{Bounds, Points, around, dist2, heading};
use super::stream::BANK_GRADE;
use super::tile::{Id, SUNK, Tile, metres, mm};
use crate::catalog::layout::N;
use std::array::from_fn;
use std::cmp::Reverse;

/// A piece of the lip in metres of the sheet, the levels above it, which is on its left, and below, and how much of a leap it is at either end.
#[derive(Clone, Copy)]
pub struct Fall { pub a: [f64; 2], pub b: [f64; 2], pub level: [f32; 2], pub share: [f32; 2] }

/// Metres from sample to sample in which water leaps. No gentle river drops as much.
const STEP: f32 = 6.0;
/// So many of the samples within `AROUND` of a drop lie level with either side of it. Where fewer do, the survey laid a small lake aslant.
const AROUND: usize = 4;
const LEVEL: usize = 8;
/// Samples about a drop whose side of it is told, and the parts of a cell in which the lip is traced.
const SIDES: usize = 3;
const PARTS: usize = 4;
/// The share of water around the lip where it ends in a bank.
const BANK: f32 = 0.2;
/// Metres past its end in which a lip passes into a rapid, for finer cells may find the bank under water.
const FADES: f64 = 128.0;
/// Metres from the lip within which anything is told of it.
const REACH: f32 = 260.0;
/// Millimetres that water is deep there.
const LEDGE: i32 = 1_500;
const POOL: i32 = 4_000;
/// Metres that water flies out by the root of those that it falls, at some 3 m a second.
const THROW: f32 = 1.35;
const LIP: u64 = 0x4641_4C4C;

/// The samples of a square of `side` from one on.
fn square(first: usize, side: usize) -> impl Iterator<Item = usize> { (0..side).flat_map(move |j| first + j * W..first + j * W + side) }

/// The samples at least so many from every edge of the raster.
fn inner(margin: usize) -> impl Iterator<Item = usize> { square(margin * (W + 1), W - 2 * margin) }

/// Whether water leaps between two samples.
#[inline(always)]
fn apart(water: &[i32], a: usize, b: usize) -> bool { water[a] > SUNK && water[b] > SUNK && (water[a] - water[b]).abs() >= mm(STEP) }

/// Sharpens the levels of `rivers::LEVEL`, whose rasters have the rim that a child needs, moves the bed with them, and tells where water leaps.
pub fn find(id: Id, water: &mut [i32], ground: &mut [i32]) -> Vec<Fall> {
    let was: Vec<i32> = water.iter().zip(&*ground).map(|(&w, &g)| if w > g { w } else { SUNK }).collect();
    if was.is_empty() || !(0..W * W - W).any(|k| apart(&was, k, k + 1) || apart(&was, k, k + W)) { return Vec::new() }
    // What the survey smeared between two levels goes to the nearer one: to the lowest of the upper water close by, or the highest of the lower.
    let mut sharp = was.clone();
    let mut ends = vec![None; W * W];
    for k in inner(2).filter(|&k| was[k] > SUNK) {
        let levels = || square(k - 2 * W - 2, 5).map(|i| was[i]).filter(|&z| z > SUNK);
        let (low, high) = (levels().min().unwrap(), levels().max().unwrap());
        if high - low >= mm(STEP) && was[k] - low > (high - low) / 16 && high - was[k] > (high - low) / 16 { ends[k] = Some((low, high)) }
    }
    for k in inner(4) {
        let Some((low, high)) = ends[k] else { continue };
        let upper = |z: i32| z - low > high - z;
        let up = upper(was[k]);
        let close = square(k - 2 * W - 2, 5).filter(|&i| was[i] > SUNK && ends[i].is_none()).map(|i| was[i]).filter(|&z| upper(z) == up);
        sharp[k] = if up { close.fold(high, i32::min) } else { close.fold(low, i32::max) };
    }
    let mut drops = Vec::new();
    for k in square(AROUND * (W + 1), W - 2 * AROUND - 1) {
        for to in [k + 1, k + W] {
            if !apart(&sharp, k, to) { continue }
            let (high, low) = if sharp[k] > sharp[to] { (k, to) } else { (to, k) };
            let near = (sharp[high] - sharp[low]) / 8;
            let level = |with: usize| square(k - AROUND * (W + 1), 2 * AROUND + 1).filter(|&i| (was[i] - sharp[with]).abs() <= near).count() >= LEVEL;
            if level(high) && level(low) { drops.push((Reverse(sharp[high] - sharp[low]), high, low)) }
        }
    }
    // Beside a great drop a small one is only a wave in its pool.
    drops.sort();
    let mut side = vec![0.0f32; W * W];
    let mut near = vec![false; W * W];
    for (Reverse(drop), high, low) in drops {
        for k in square(high - SIDES * (W + 1), 2 * SIDES + 1) {
            if was[k] <= SUNK || side[k] != 0.0 { continue }
            side[k] = if sharp[k] > sharp[low] + drop / 2 { 1.0 } else { -1.0 };
            ground[k] += sharp[k] - water[k];
            water[k] = sharp[k];
        }
        for k in square(high - 2 * W - 2, 4) { near[k] = true }
    }
    let mut falls = Vec::new();
    for k in inner(SIDES).filter(|&k| near[k]) { trace(id, &side, &sharp, k, &mut falls) }
    for k in 0..falls.len() {
        let f: Fall = falls[k];
        let past = heading(f.a, f.b).map(|x| FADES * x as f64);
        if !falls.iter().any(|g| dist2(g.b, f.a) < 1e-4) { falls.push(Fall { a: from_fn(|i| f.a[i] - past[i]), b: f.a, share: [0.0, 1.0], ..f }) }
        if !falls.iter().any(|g| dist2(g.a, f.b) < 1e-4) { falls.push(Fall { a: f.b, b: from_fn(|i| f.b[i] + past[i]), share: [1.0, 0.0], ..f }) }
    }
    falls
}

/// The weights of the four samples around a fraction of a cell in a cubic spline that only comes near them, and so rounds the corners of their cells off.
#[inline(always)]
fn spline(t: f32) -> [f32; 4] {
    let s = 1.0 - t;
    [s * s * s / 6.0, 2.0 / 3.0 - t * t * (1.0 - 0.5 * t), 2.0 / 3.0 - s * s * (1.0 - 0.5 * s), t * t * t / 6.0]
}

/// At a place in the cell of a sample: how much of what lies around is water, how far that is above the drop rather than below, and both levels in metres.
fn mixed(side: &[f32], water: &[i32], k: usize, [u, v]: [f32; 2]) -> (f32, f32, [f32; 2]) {
    let (across, up) = (spline(u), spline(v));
    let (mut share, mut level) = ([0.0f32; 2], [0.0f32; 2]);
    for (n, at) in square(k - W - 1, 4).enumerate().filter(|&(_, at)| side[at] != 0.0) {
        let (below, weight) = ((side[at] < 0.0) as usize, across[n % 4] * up[n / 4]);
        share[below] += weight;
        level[below] += weight * metres(water[at]);
    }
    (share[0] + share[1], share[0] - share[1], from_fn(|i| level[i] / share[i].max(1e-6)))
}

/// Adds the pieces of the lip that cross the cell of a sample, where it runs halfway between the two sides.
fn trace(id: Id, side: &[f32], water: &[i32], k: usize, falls: &mut Vec<Fall>) {
    const ROW: usize = PARTS + 1;
    let part = 1.0 / PARTS as f32;
    let place = |p: usize| [(p % ROW) as f32, (p / ROW) as f32];
    let nodes: [_; ROW * ROW] = from_fn(|p| mixed(side, water, k, place(p).map(|x| x * part)));
    let (corner, cell) = (id.point(k % W, k / W, RIM), id.cell());
    for first in (0..PARTS * ROW).filter(|p| p % ROW < PARTS) {
        // Its corners, anticlockwise.
        let ring = [first, first + 1, first + ROW + 1, first + ROW];
        if ring.iter().any(|&p| nodes[p].0 < BANK) { continue }
        let (mut begins, mut ends) = (Vec::new(), Vec::new());
        for c in 0..4 {
            let (p, q) = (ring[c], ring[(c + 1) % 4]);
            let (above, beyond) = (nodes[p].1, nodes[q].1);
            if (above > 0.0) == (beyond > 0.0) { continue }
            let (t, from, to) = (above / (above - beyond), place(p), place(q));
            let at: [f32; 2] = from_fn(|i| (from[i] + (to[i] - from[i]) * t) * part);
            if above > 0.0 { begins.push(at) } else { ends.push(at) }
        }
        for (a, b) in begins.into_iter().zip(ends) {
            let level = mixed(side, water, k, from_fn(|i| 0.5 * (a[i] + b[i]))).2;
            // Where the sides of two drops meet, water of one level lies on both.
            if level[0] - level[1] < 0.7 * STEP { continue }
            let [a, b] = [a, b].map(|p| from_fn(|i| corner[i] + p[i] as f64 * cell));
            falls.push(Fall { a, b, level, share: [1.0; 2] });
        }
    }
}

/// Waves in the lip: how long they are, and how far they move it.
const WAVES: [(f64, f64); 4] = [(75.0, 11.0), (25.0, 4.0), (8.0, 1.4), (2.6, 0.5)];

/// How the lip strays from its line at eight places, in waves that cells of so many metres can hold.
fn strayed(at: &Points, cell: f64) -> Points {
    let mut out = *at;
    for (salt, (length, high)) in (LIP..).step_by(2).zip(WAVES).take_while(|(_, (length, _))| *length >= 3.0 * cell) {
        for (salt, out) in [(salt, &mut out.x), (salt + 1, &mut out.y)] {
            let wave = each(salt, |k| [at.x[k] / length, at.y[k] / length]).array();
            for k in 0..8 { out[k] += high * (2.0 * wave[k] as f64 - 1.0) }
        }
    }
    out
}

/// The piece of the lip nearest to a place in a tile of such cells, the metres from there to it, below zero down the river, and how much of a leap it is.
pub fn nearest(falls: &[Fall], at: [f64; 2], cell: f64) -> (usize, f64, f32) {
    let p = strayed(&Points { x: [at[0]; 8], y: [at[1]; 8] }, cell);
    closest(falls, [p.x[0], p.y[0]])
}

fn closest(falls: &[Fall], p: [f64; 2]) -> (usize, f64, f32) {
    let (mut best, mut least, mut side, mut share) = (0, f64::MAX, 0.0f64, 0.0);
    for (k, f) in falls.iter().enumerate() {
        let (x, y, u, v) = (f.b[0] - f.a[0], f.b[1] - f.a[1], p[0] - f.a[0], p[1] - f.a[1]);
        let square = (x * x + y * y).max(1e-9);
        let t = ((u * x + v * y) / square).clamp(0.0, 1.0);
        let (dx, dy, across) = (u - t * x, v - t * y, (x * v - y * u) / square.sqrt());
        let far = dx * dx + dy * dy;
        // Where two pieces join, the one that sees the place more squarely tells its side.
        if far < least - 1e-6 || far < least + 1e-6 && across.abs() > side.abs() {
            (best, least, side) = (k, far, across);
            share = f.share[0] + (f.share[1] - f.share[0]) * smoothstep64(t) as f32;
        }
    }
    (best, if side < 0.0 { -least.sqrt() } else { least.sqrt() }, share)
}

/// The pieces of the lip of its parent's that come near a tile.
pub fn near(parent: &Tile, id: Id) -> Vec<Fall> { parent.falls.iter().filter(|f| id.touches(f.a, f.b, REACH)).copied().collect() }

/// Lets the water of a child leap off the lip in a curve, in a raster with so many samples around the tile, whose parent has the levels `above`. If the
/// ground under both is given, the bed comes to lie as close beneath the water.
pub fn part(falls: &[Fall], id: Id, margin: usize, above: &[i32], land: &[i32], water: &mut [i32], height: &mut [i32]) {
    if water.is_empty() || falls.is_empty() { return }
    let (cell, side) = (id.cell(), N + 1 + 2 * margin);
    let shore = mm(BANK_GRADE * cell as f32) / 2;
    // The parent's own curve spans two of its cells at least, and what lies between four of its samples is smeared again.
    let reach = 8.0 * cell + 20.0;
    // The waves move a place by no more than 25 m.
    let boxes: Vec<Bounds> = falls.iter().map(|f| around(f.a, f.b, reach + 25.0)).collect();
    let mut near = Vec::new();
    for first in (0..side * side).filter(|k| k % side % 8 == 0) {
        let block = first..first + 8.min(side - first % side);
        if water[block.clone()].iter().all(|&z| z <= SUNK) { continue }
        let at = id.points(first % side, first / side, margin);
        near.clear();
        near.extend(falls.iter().zip(&boxes).filter(|(_, b)| b.overlaps([at.x[0], at.y[0]], [at.x[7], at.y[7]])).map(|(f, _)| *f));
        if near.is_empty() { continue }
        let at = strayed(&at, cell);
        for k in block {
            if water[k] <= SUNK { continue }
            let (n, off, share) = closest(&near, [at.x[k - first], at.y[k - first]]);
            if off.abs() > reach || share == 0.0 { continue }
            let [top, foot] = near[n].level.map(mm);
            let drop = metres(top - foot);
            let down = (-off) as f32 / (THROW * drop.sqrt()).max(2.0 * cell as f32);
            let (mut dry, mut low, mut high) = (4, i32::MAX, i32::MIN);
            for i in id.between(k % side, k / side, margin) {
                if above[i] <= land.get(i).map_or(SUNK, |&z| z.max(SUNK)) { continue }
                dry -= 1;
                (low, high) = (low.min(above[i]), high.max(above[i]));
            }
            if dry == 4 { continue }
            let mut level = water[k];
            if down <= 0.0 { if low < top - (top - foot) / 64 { level = top - dry * shore } }
            else if down < 1.0 { level = top - mm(drop * down * down) }
            else if high > foot + (top - foot) / 64 { level = foot - dry * shore }
            // Every level lets it stray as far from there, so that none adds to what the last did.
            let free = mm(drop * (1.0 - share));
            water[k] = water[k].clamp(level - free, level + free);
            // The bed is smeared as well: too low above the lip, and too high below.
            if !height.is_empty() && dry == 0 {
                let bed = if down > 0.0 { height[k].min(water[k] - LEDGE) } else { height[k] }.max(water[k] - POOL);
                height[k] = height[k].clamp(bed - free, bed + free);
            }
        }
    }
}
