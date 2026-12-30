//! Draws the streams of a patch as smooth lines whose water never rises, cut where they meet and at its edges. All hangs on the streams of the patch and of the
//! eight about it, and on the levels at which they cross edges, so that both sides of an edge draw the same.
use super::{ground::{CELL, Earth, GRID, N, UNIT, ZERO, beside, key, place}, streams::*, sums::{self, Columns, Kind, Read, Sums, block}, water::{Waters, ring}};
use crate::catalog::{coder::{BITS, Counts, KINDS, Tables, signed, zigzag}, par, rng::{Quickly, mix}};
use crate::worldgen::earth::{layers::{HEAD, RIM, STREAMS, W}, rivers::{self, CLASSES, DOUBLE, EXACT, LEAST, OVER, RISE, SIDE, Steps, WAYS, class, context, token}};
use crate::worldgen::tile::{Id, SUNK};
use std::{cmp::Reverse, collections::{BTreeSet, BinaryHeap, HashMap, VecDeque}, f64::consts::PI, ops::{Deref, Range}, rc::Rc, sync::{Arc, Mutex, OnceLock}};

/// Metres of width from which on rivers wind on level ground.
const WINDING: f64 = 12.0;
/// Cubic metres a second that are left of a stream where it is lost.
pub const FAINT: f32 = LEAST as f32;
/// Metres that a level steps at a fall: evening out goes no farther, so that a river keeps its height up to the brink, and a pool to its foot.
const SAG: f64 = 2.0;
/// Samples to a side of a pixel of the map of climates, and pixels to a side of that and of a patch.
const PIXEL: usize = 128;
const MAP: usize = GRID * N / PIXEL;
const PIXELS: usize = N / PIXEL;
const NONE: u32 = u32::MAX;

/// Metres across a river.
fn width(flow: f64) -> f64 { 6.0 * flow.sqrt() }

/// The nine patches about one, row by row from the south-west, and where streams leave each. `x` and `y` are the column and row of the one in the middle.
pub struct Near<'a> { pub x: i32, pub y: i32, pub traced: [Option<&'a Traced>; 9], pub crossings: [&'a [Crossing]; 9] }

/// Where the water of a line ends: in the sea or a lake, where it dries up at a level, or beyond the patch, past the crossing at a sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End { Water, Dry(f32), Out([i32; 2]) }

/// What a line does at its lower end: it runs into another at a vertex of that, goes on beyond the edge of the patch, comes to the coast, or none of these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Foot { Joins { line: u32, vertex: u32 }, Edge, Coast, Ends }

/// A line from its lower end up to its source, or to the edge of the patch if it comes over that: its first vertex, how many it has, and what it does there.
#[derive(Clone, Copy, Debug)]
pub struct Line { pub first: u32, pub count: u32, pub edge: bool, pub foot: Foot }

/// The way from a vertex up to the next: its length and by how much the water stands higher there, by their tables, and its direction in shares of a circle. All
/// are told by these alone but the last to the edge of a patch, whose length is `EXACT`. The flow is `UNSEEN` in wide water.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Step { pub long: u8, pub way: u8, pub rise: u8, pub flow: u8 }
pub const UNSEEN: u8 = 255;

/// The lines of a patch. Of the vertices the places in metres from the south-west corner of the sheet, the levels in units of `RISE`, and the
/// steps by which they are reached.
#[derive(Default)]
pub struct Lines { pub lines: Vec<Line>, pub places: Vec<[i32; 2]>, pub levels: Vec<i32>, pub steps: Vec<Step>, pub great: Vec<Great>, pub ends: Vec<([i32; 2], End)> }

/// The greatest river of a pixel of the climate: its flow, the sum of its levels and how many these are, its lowest level, and its end.
#[derive(Clone, Copy, Debug)]
pub struct Great { pub flow: f32, pub sum: f32, pub count: f32, pub low: f32, pub end: End }

/// The reaches of all nine patches in one list.
struct Web<'a> {
    near: &'a Near<'a>,
    /// Where the reaches of each patch begin, and which comes next, or how it ends.
    base: [u32; 10], to: Vec<i32>,
    /// The greatest reach that runs into each, the first of all that do, and the next that runs where one does.
    main: Vec<u32>, into: Vec<u32>, beside: Vec<u32>,
    /// The samples from which reaches leave their patches, but for those in wide water.
    outs: Vec<([i32; 2], u32)>,
}
impl<'a> Web<'a> {
    fn new(near: &'a Near<'a>) -> Self {
        let mut base = [0u32; 10];
        for s in 0..9 { base[s + 1] = base[s] + near.traced[s].map_or(0, |t| t.first.len() as u32) }
        let n = base[9] as usize;
        let mut w = Web { near, base, to: Vec::with_capacity(n), main: vec![NONE; n], into: vec![NONE; n], beside: vec![NONE; n], outs: Vec::new() };
        for (s, t) in near.traced.iter().enumerate().filter_map(|(s, t)| t.map(|t| (s, t))) {
            for (r, &link) in t.link.iter().enumerate() {
                let to = if link >= 0 { base[s] as i32 + link } else if link > OUT { link } else {
                    let (mut at, all) = (w.place(s, t.first[r]), t.start[r] as usize..t.start[r + 1] as usize);
                    let (mut last, all_last) = (at, all.end - 1);
                    for &way in &t.steps[all] { let d = STEPS[way as usize & 7]; last = at; at = (at.0 + d.0, at.1 + d.1) }
                    if t.steps[all_last] & WATER == 0 { w.outs.push(([last.0, last.1], w.to.len() as u32)) }
                    w.find(at).unwrap_or(ENDS)
                };
                w.to.push(to);
            }
        }
        for g in 0..n as u32 {
            let to = w.to[g as usize];
            if to < 0 { continue }
            let to = to as usize;
            (w.beside[g as usize], w.into[to]) = (w.into[to], g);
            // Of two as great the one farther north and east.
            let rank = |g: u32| (w.flow(g)[1], w.start(g));
            if w.main[to] == NONE || rank(g) > rank(w.main[to]) { w.main[to] = g }
        }
        w
    }
    /// The south-west corner of one of the nine on the lattice, and a sample of it.
    fn place(&self, s: usize, at: u32) -> (i32, i32) {
        ((self.near.x + s as i32 % 3 - 1) * N as i32 + (at as usize % N) as i32, (self.near.y + s as i32 / 3 - 1) * N as i32 + (at as usize / N) as i32)
    }
    /// The reach that begins at a sample.
    fn find(&self, (x, y): (i32, i32)) -> Option<i32> {
        let n = N as i32;
        let (a, b) = (x.div_euclid(n) - self.near.x + 1, y.div_euclid(n) - self.near.y + 1);
        if !(0..3).contains(&a) || !(0..3).contains(&b) { return None }
        let s = (3 * b + a) as usize;
        let k = self.near.traced[s]?.first.binary_search(&((y.rem_euclid(n) * n + x.rem_euclid(n)) as u32)).ok()?;
        Some((self.base[s] as usize + k) as i32)
    }
    fn of(&self, g: u32) -> (usize, &'a Traced, usize) {
        let s = self.base.partition_point(|&b| b <= g) - 1;
        (s, self.near.traced[s].unwrap(), (g - self.base[s]) as usize)
    }
    fn flow(&self, g: u32) -> [f32; 2] { let (_, t, r) = self.of(g); t.flow[r] }
    fn start(&self, g: u32) -> (i32, i32) { let (s, t, r) = self.of(g); let p = self.place(s, t.first[r]); (p.1, p.0) }
    fn count(&self, g: u32) -> usize { let (_, t, r) = self.of(g); (t.start[r + 1] - t.start[r]) as usize }
    fn own(&self, g: u32) -> bool { g >= self.base[4] && g < self.base[5] }
    /// What stands in the list for a stream that leaves its patch at a sample.
    fn crossing(&self, [x, y]: [i32; 2]) -> Option<&'a Crossing> {
        let n = N as i32;
        let s = 3 * (y.div_euclid(n) - self.near.y + 1) + x.div_euclid(n) - self.near.x + 1;
        self.near.crossings.get(s as usize)?.iter().find(|c| (c.x, c.y) == (x, y))
    }
    /// The level of the first wide water to which a stream comes in the patch into which it crosses, or that at which it leaves this; and the crossing by which it goes back
    /// where it came from, if it does so.
    fn next(&self, c: &Crossing) -> (f64, Option<&'a Crossing>) {
        let d = STEPS[c.step as usize & 7];
        let Some((s, t, mut r)) = self.find((c.x + d.0, c.y + d.1)).map(|g| self.of(g as u32)) else { return (f64::MIN, None) };
        loop {
            if let Some(i) = (t.start[r] as usize..t.start[r + 1] as usize).find(|&i| t.steps[i] & WATER != 0) {
                return ((t.heights[i] as i32 - ZERO as i32) as f64 / UNIT as f64, None)
            }
            if t.link[r] < 0 { break }
            r = t.link[r] as usize;
        }
        if t.link[r] == SEA { return (0.0, None) }
        let on = if t.link[r] > OUT { None } else { self.crossing(back_of(self, self.base[s] + r as u32)) };
        let back = |on: &&Crossing| {
            let (d, n) = (STEPS[on.step as usize & 7], N as i32);
            ((on.x + d.0).div_euclid(n), (on.y + d.1).div_euclid(n)) == (c.x.div_euclid(n), c.y.div_euclid(n))
        };
        (on.map_or(f64::MIN, |c| c.level as f64), on.filter(back))
    }
    /// The samples of a stream from some before it crosses an edge to as many after, in metres.
    fn around(&self, c: &Crossing) -> Vec<[f64; 2]> {
        const SOME: usize = 8;
        let samples = |g: u32| {
            let (s, t, r) = self.of(g);
            let mut at = self.place(s, t.first[r]);
            t.steps[t.start[r] as usize..t.start[r + 1] as usize].iter().map(move |&way| {
                let (own, d) = (at, STEPS[way as usize & 7]);
                at = (at.0 + d.0, at.1 + d.1);
                [own.0, own.1].map(|v| v as f64 * CELL)
            }).collect::<Vec<_>>()
        };
        let (mut out, mut g, d) = (Vec::new(), self.outs.iter().find(|o| o.0 == [c.x, c.y]).map_or(NONE, |o| o.1), STEPS[c.step as usize & 7]);
        while g != NONE && out.len() <= SOME { out.extend(samples(g).into_iter().rev()); g = self.main[g as usize] }
        out.truncate(SOME + 1);
        out.reverse();
        let (most, mut g) = (out.len() + SOME, self.find((c.x + d.0, c.y + d.1)).unwrap_or(ENDS));
        while g >= 0 && out.len() < most { out.extend(samples(g as u32)); g = self.to[g as usize] }
        out.truncate(most);
        out
    }
}

/// The samples of a line, from the source down.
#[derive(Default)]
struct Run { x: Vec<f64>, y: Vec<f64>, z: Vec<f64>, q: Vec<f64>, mark: Vec<u8>, room: Vec<u8> }
impl Run {
    fn clear(&mut self) { self.x.clear(); self.y.clear(); self.z.clear(); self.q.clear(); self.mark.clear(); self.room.clear() }
    /// Adds the samples of a reach from the `skip`th on, at most so many. Gives the lattice place to which its last step leads.
    fn add(&mut self, w: &Web, g: u32, skip: usize, most: usize) -> (i32, i32) {
        let (s, t, r) = w.of(g);
        let (all, mut at, [a, b]) = (t.start[r] as usize..t.start[r + 1] as usize, w.place(s, t.first[r]), t.flow[r].map(f64::from));
        let last = (all.len() - 1).max(1) as f64;
        for (k, i) in all.enumerate().take(skip.saturating_add(most)) {
            let way = t.steps[i];
            let (d, off) = (STEPS[way as usize & 7], t.aside[i] as f64 * 0.01);
            if k >= skip {
                self.x.push(at.0 as f64 - off * d.1 as f64);
                self.y.push(at.1 as f64 + off * d.0 as f64);
                // A little below the banks.
                self.z.push((t.heights[i] as i32 - ZERO as i32) as f64 / UNIT as f64 - if way & WATER != 0 { 0.0 } else { 0.3 });
                self.q.push(a + (b - a) * k as f64 / last);
                self.mark.push(way);
                self.room.push(t.room[i]);
            }
            at = (at.0 + d.0, at.1 + d.1);
        }
        at
    }
    /// One more place, in what the line runs into.
    fn end(&mut self, at: [f64; 2], mark: u8) { self.x.push(at[0]); self.y.push(at[1]); self.z.push(0.0); self.q.push(0.0); self.mark.push(mark); self.room.push(0) }
    /// A great river passes over islands that are smaller than it is wide.
    fn bridge(&mut self) {
        let mut wet = usize::MAX;
        for i in 0..self.mark.len() {
            if self.mark[i] & WATER == 0 { continue }
            if wet < i && (i - 1 - wet) as f64 <= (width(self.q[wet]) / CELL).max(3.0) {
                let m = self.mark[wet] & WATER;
                for k in &mut self.mark[wet + 1..i] { *k |= m }
            }
            wet = i;
        }
    }
}

/// Weights by which places so far to either side count, for the last width that was asked for.
struct Bell { wide: f64, share: Vec<f64> }
impl Bell {
    fn of(&mut self, wide: f64) -> &[f64] {
        // In eighths of a sample, so that a river that grows slowly does not ask for others at each.
        let wide = (8.0 * wide.max(2.0)).round() / 8.0;
        if self.wide != wide { self.wide = wide; self.share = (0..=(2.0 * wide) as usize).map(|k| (-0.5 * (k as f64 / wide).powi(2)).exp()).collect() }
        &self.share
    }
    /// A sample of a way as a smooth line between the same ends, the wider the river the wider its bends.
    fn eased(&mut self, r: &Run, i: usize) -> [f64; 2] {
        let share = self.of(width(r.q[i]) / CELL);
        let far = (share.len() - 1).min(i).min(r.x.len() - 1 - i);
        let (mut u, mut v, mut sum) = (r.x[i], r.y[i], 1.0);
        for k in 1..=far { let s = share[k]; u += s * (r.x[i - k] + r.x[i + k]); v += s * (r.y[i - k] + r.y[i + k]); sum += 2.0 * s }
        [u / sum, v / sum]
    }
}

/// Room for the levels of one line after the other.
#[derive(Default)]
struct Pools { pool: Vec<(f64, f64, u32)>, weight: Vec<f64>, out: Vec<f64> }
impl Pools {
    /// The falling line nearest to `g` by weighted squares.
    fn fall(&mut self, g: &[f64]) {
        self.pool.clear();
        for (&g, &w) in g.iter().zip(&self.weight) {
            let mut own = (g, w, 1);
            while let Some(&up) = self.pool.last() {
                if up.0 >= own.0 { break }
                let w = up.1 + own.1;
                own = ((up.0 * up.1 + own.0 * own.1) / w, w, up.2 + own.2);
                self.pool.pop();
            }
            self.pool.push(own);
        }
        self.out.clear();
        for p in &self.pool { self.out.extend(std::iter::repeat_n(p.0, p.2 as usize)) }
    }
    /// The level of the water along samples of a line from its source down, between that at which it comes in and that at which it goes out. It never rises, and
    /// keeps still in lakes. Without marks a survey has seen the water itself: then the greater part of a level reach tells it, so that neither a dam nor a pit counts.
    fn levelled(&mut self, z: &[f64], mark: &[u8], most: f64, least: f64, soft: &mut Vec<f64>) {
        let (n, seen) = (z.len(), mark.is_empty());
        let mark = |i: usize| if seen { 0 } else { mark[i] };
        let own = |i: usize| if mark(i) & WATER == 0 { 1.0 } else if mark(i) & FLAT != 0 { 1000.0 } else { 100.0 };
        self.weight.clear();
        self.weight.extend((0..n).map(own));
        let turns = if seen { 8 } else { 4 };
        for turn in 1..=turns {
            self.fall(z);
            if turn == turns { break }
            // Ground that stands over the water counts for less than ground that lies under it.
            for (i, (w, (z, out))) in self.weight.iter_mut().zip(z.iter().zip(&self.out)).enumerate() {
                *w = if seen { 1.0 / (0.2 + (z - out).abs()) } else if mark(i) & WATER == 0 && z > out { 0.15 } else { own(i) }
            }
        }
        for v in &mut self.out { *v = v.min(most).max(least) }
        let (out, mut last, mut begin, mut end) = (&self.out, f64::MAX, 0, 0);
        for i in 0..n {
            if i == end { begin = i; while end < n && out[end] == out[i] { end += 1 } }
            let far = if mark(i) & FLAT != 0 { 0 } else { 6.min(end - begin).min(i).min(n - 1 - i) };
            let (mut total, mut count) = (out[i], 1.0);
            for k in 1..=far { if out[i - k] - out[i + k] > SAG { break } total += out[i - k] + out[i + k]; count += 2.0 }
            last = (total / count).max(least).min(last);
            soft.push(last);
        }
    }
}

/// A number from -1 to 1 for each place of a lattice.
fn grain(x: i64, y: i64) -> f64 {
    let h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    let h = (h ^ h >> 29).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((h ^ h >> 32) >> 12) as f64 / (1u64 << 51) as f64 - 1.0
}
/// Smooth chance from -1 to 1 along a line, with a new number at each whole one.
fn between(at: f64, seed: i64) -> f64 {
    let (k, f) = (at.floor() as i64, at - at.floor());
    grain(k, seed) + (grain(k + 1, seed) - grain(k, seed)) * f * f * (3.0 - 2.0 * f)
}

/// Points of all lines of a patch, close enough to tell all that is known of them: places in samples, levels, the flow from the one before,
/// or 0 where nobody sees it, which must become vertices, and how many metres count as much as a bit beside them: less in the beds that finer ground shows.
#[derive(Default)]
struct Points { x: Vec<f64>, y: Vec<f64>, z: Vec<f64>, q: Vec<f64>, stop: Vec<bool>, near: Vec<f64> }
impl Points {
    fn push(&mut self, at: [f64; 2], z: f64, q: f64, stop: bool) {
        self.x.push(at[0]);
        self.y.push(at[1]);
        self.z.push(z);
        self.q.push(q);
        self.stop.push(stop);
        self.near.push(STRAY)
    }
    fn add(&mut self, p: &Points, r: Range<usize>) {
        for (own, all) in [(&mut self.x, &p.x), (&mut self.y, &p.y), (&mut self.z, &p.z), (&mut self.q, &p.q), (&mut self.near, &p.near)] {
            own.extend_from_slice(&all[r.clone()])
        }
        self.stop.extend_from_slice(&p.stop[r]);
    }
    /// How far along the line each of some points lies.
    fn along(&self, r: Range<usize>) -> Vec<f64> { lengths(&r.map(|i| [self.x[i], self.y[i]]).collect::<Vec<_>>()) }
}
/// A line while it is drawn: its points, and the one that it runs into, or none.
struct Draft { first: usize, last: usize, edge: bool, foot: Foot, into: usize }
impl Draft { fn main(&self, all: &[Draft]) -> Option<usize> { (self.into != usize::MAX).then(|| all.partition_point(|d| d.first <= self.into) - 1) } }
/// What a reach tells those that run into it, where it begins: the point there, the level of the water, how many samples farther on it has dried up, and its end.
#[derive(Clone, Copy)]
struct Told { point: u32, level: f64, left: f64, end: End }

/// Draws the streams of the patch in the middle. `fine` tells the ground where more is known of it.
pub fn patch(near: &Near, steps: &Steps, e: &Earth, fine: Fine) -> Lines {
    let base = Base::default();
    let (w, mut ground, mut pins) = (Web::new(near), Ground::new(e, fine, &base), HashMap::new());
    let mut pin = |c: &Crossing| *pins.entry([c.x, c.y]).or_insert_with(|| pinned(&mut ground, &w, c));
    let mut out = Lines { great: vec![Great { flow: 0.0, sum: 0.0, count: 0.0, low: f32::MAX, end: End::Water }; PIXELS * PIXELS], ..Default::default() };
    let (b0, own) = (w.base[4], (w.base[5] - w.base[4]) as usize);
    let (mut run, mut bell, mut pools, mut p) = (Run::default(), Bell { wide: 0.0, share: Vec::new() }, Pools::default(), Points::default());
    let mut told = vec![Told { point: 0, level: 0.0, left: f64::INFINITY, end: End::Water }; own];
    let mut drafts: Vec<Draft> = Vec::new();
    // No river stands higher than where another one that runs into it crossed the edge.
    let mut most = vec![f64::MAX; own];
    for c in w.near.crossings.iter().flat_map(|c| c.iter()) {
        let d = STEPS[c.step as usize & 7];
        let mut at = w.find((c.x + d.0, c.y + d.1)).unwrap_or(ENDS);
        if at < 0 || !w.own(at as u32) { continue }
        let level = pin(c).map_or(c.level as f64, |p| p.1);
        while at >= 0 && w.own(at as u32) && most[(at as u32 - b0) as usize] > level { most[(at as u32 - b0) as usize] = level; at = w.to[at as usize] }
    }
    // First the lines at the mouths and those that leave the patch, then what runs into them.
    let mut todo: Vec<u32> = (0..own as u32).rev().map(|r| b0 + r).filter(|&g| { let to = w.to[g as usize]; to < 0 || !w.own(to as u32) }).collect();
    let (mut chain, mut water, mut begins): (Vec<u32>, Vec<f64>, Vec<usize>) = Default::default();
    while let Some(foot) = todo.pop() {
        // Up the greatest stream to its source, or to the edge.
        let (to, mut top) = (w.to[foot as usize], foot);
        chain.clear();
        while top != NONE && w.own(top) { chain.push(top); top = w.main[top as usize] }
        let (edge, joins) = (top != NONE, to >= 0 && w.own(to as u32));
        let leaves = to >= 0 && !joins;
        run.clear();
        begins.clear();
        // Beyond the edges as many samples as its widest bends take in.
        let much = [foot, chain.last().copied().unwrap_or(foot), if to >= 0 { to as u32 } else { foot }].iter().flat_map(|&g| w.flow(g)).fold(0.0, f32::max);
        let more = (2.0 * width(much as f64) / CELL) as usize + 8;
        let mut at = (0, 0);
        if edge {
            let (mut up, mut left) = (vec![top], more as i32 - w.count(top) as i32);
            while left > 0 { let g = w.main[up[up.len() - 1] as usize]; if g == NONE { break } up.push(g); left -= w.count(g) as i32 }
            for (k, &g) in up.iter().rev().enumerate() { at = run.add(&w, g, if k == 0 { (-left).max(0) as usize } else { 0 }, usize::MAX) }
        }
        let back = |at: (i32, i32), way: u8| { let d = STEPS[way as usize & 7]; [at.0 - d.0, at.1 - d.1] };
        // The first point that is drawn is a source, or the sample from which it comes over the edge.
        let a = run.x.len() - edge as usize;
        let came = edge.then(|| w.crossing(back(at, run.mark[a]))).flatten().map(|c| (c.level as f64, pin(c)));
        let (came, begins_at) = (came.map(|c| c.1.map_or(c.0, |p| p.1)), came.and_then(|c| c.1));
        for &g in chain.iter().rev() { begins.push(run.x.len() - a); at = run.add(&w, g, 0, usize::MAX) }
        let last = run.mark[run.x.len() - 1];
        let gone = back(at, last);
        // The last is what it ends in, or the sample from which it leaves.
        let e = run.x.len() - leaves as usize;
        if leaves {
            let (mut g, mut from, mut left) = (to, foot, more);
            while left > 0 && g >= 0 && w.main[g as usize] == from {
                at = run.add(&w, g as u32, 0, left);
                left = left.saturating_sub(w.count(g as u32));
                (from, g) = (g as u32, w.to[g as usize])
            }
            if left > 0 { run.end([at.0 as f64, at.1 as f64], last) }
        } else {
            let d = if to == SEA { STEPS[last as usize & 7] } else { (0, 0) };  // A little out into the sea.
            let mark = if to >= 0 { let (_, t, r) = w.of(to as u32); t.steps[t.start[r] as usize] } else if to == SEA { WATER } else { last };
            run.end(if to == ENDS { [run.x[e - 1], run.y[e - 1]] } else { [(at.0 + d.0) as f64, (at.1 + d.1) as f64] }, mark);
        }
        run.bridge();
        let n = e - a;
        let (mark, room, into) = (&run.mark[a..=e], &run.room[a..=e], if joins { told[(to as u32 - b0) as usize] } else {
            Told { point: 0, level: 0.0, left: if to == ENDS { 0.0 } else { f64::INFINITY }, end: End::Water }
        });
        let mut place: Vec<[f64; 2]> = (a..=e).map(|i| bell.eased(&run, i)).collect();
        if joins { place[n] = [p.x[into.point as usize], p.y[into.point as usize]] }
        let goes = if leaves { w.crossing(gone).map(|c| (c.level as f64, pin(c))) } else { None };
        if let Some(p) = begins_at { place[0] = p.0 }
        if let Some(p) = goes.and_then(|c| c.1) { place[n] = p.0 }
        // Between the levels at which it comes in and goes out.
        let least = if leaves { goes.map(|c| c.1.map_or(c.0, |p| p.1)) } else if joins || to == SEA { Some(into.level) } else { None };
        water.clear();
        if edge { water.push(came.unwrap_or(f64::NAN)) }
        let part = edge as usize..n + leaves as usize;
        pools.levelled(&run.z[a..e + 1][part.clone()], &mark[part], came.unwrap_or(f64::MAX), least.unwrap_or(f64::MIN), &mut water);
        if came.is_none() && edge { water[0] = water.get(1).copied().or(least).unwrap_or(0.0) }
        if !leaves { let own = water[n - 1]; water.push(least.unwrap_or(own.min(run.z[e - 1]))) } else if let Some(least) = least { water[n] = least }
        for (&g, &i) in chain.iter().rev().zip(&begins) {
            let most = most[(g - b0) as usize];
            for z in water[i..n + joins as usize].iter_mut().take_while(|z| **z > most) { *z = most }
        }
        // What reaches neither sea nor lake seeps away and dries up on its last way, the longer the more it is, and with it what joins it there.
        let q = &mut run.q[a..=e];
        let (rest, mut dry) = (q[n.max(1) - 1], n);
        let span = (40_000.0 * (rest / 50.0).sqrt()).clamp(10_000.0, 200_000.0) / CELL;
        let span = if edge { span.min(into.left + n as f64) } else { span };
        while dry > 0 && mark[dry - 1] & FLAT == 0 { dry -= 1; let left = into.left + (n - dry) as f64; if left < span { q[dry] *= (left / span).powi(2) } }
        let q = &run.q[a..=e];
        let mut along = lengths(&place);
        if let Some(least) = least {
            // A river meets the sea half its width before its line does.
            let (mut i, half) = (n, if to == SEA { 0.5 * width(q[n - 1]) / CELL } else { 0.0 });
            while i > 0 && mark[i - 1] & FLAT == 0 && along[n] - along[i - 1] < 5.0 * half { i -= 1 }
            let (high, long) = (water[i], (along[n] - half - along[i]).max(1e-9));
            for k in i..n { water[k] = water[k].min(least + (high - least) * (along[n] - half - along[k]).max(0.0) / long) }
        }
        let end = if joins { into.end } else if leaves { End::Out(gone) } else if to == SEA || last & FLAT != 0 { End::Water } else { End::Dry(water[n] as f32) };
        let bends = if q.iter().any(|&q| width(q) >= WINDING) { swayed(&mut place, &mut along, &water, q, mark, room, gone[0] as i64 * 31 + gone[1] as i64) } else {
            Vec::new()
        };
        // Water of its own stands for a river.
        let full = |k: usize| mark[k.saturating_sub(SHORE)..=(k + SHORE).min(n)].iter().all(|m| m & WATER != 0);
        let first = p.x.len();
        let (mut from, mut was, mut next, mut bend) = (false, true, 0, 0);
        for k in 0..=n {
            let wet = full(k);
            let much = if k == 0 || q[k - 1] < FAINT as f64 || wet && was { 0.0 } else { q[k - 1] };
            was = wet;
            if k > 0 && !bends.is_empty() {
                // Points between the samples, where a bend asks for them.
                while bend + 1 < bends.len() && bends[bend + 1].from <= along[k - 1] { bend += 1 }
                let long = bends[bend..].iter().take_while(|b| b.from < along[k]).filter(|b| b.swing != 0.0).map(|b| b.long).fold(f64::MAX, f64::min);
                let parts = (8.0 * (along[k] - along[k - 1]) / long).ceil().max(1.0);
                for part in 1..parts as usize {
                    let f = part as f64 / parts;
                    let at = swung(&place, &along, &bends, k - 1, f, [edge, leaves]);
                    p.push(at, water[k - 1] + f * (water[k] - water[k - 1]), much, false)
                }
            }
            let at = if bends.is_empty() || k == 0 { place[k] } else { swung(&place, &along, &bends, k - 1, 1.0, [edge, leaves]) };
            // It is seen up to here, or from here on.
            if (much > 0.0) != from && k > 1 { let l = p.x.len() - 1; p.stop[l] = true }
            from = much > 0.0;
            let begins_here = next < begins.len() && begins[next] == k;
            p.push(at, water[k], much, k == 0 || k == n);
            if begins_here {
                let left = if k >= dry { into.left + (n - k) as f64 } else { f64::INFINITY };
                told[(chain[chain.len() - 1 - next] - b0) as usize] = Told { point: p.x.len() as u32 - 1, level: water[k], left, end };
                next += 1;
            }
            if k >= edge as usize && k < n + leaves as usize {
                greatest(&mut out.great, [run.x[a + k], run.y[a + k]], near, q[k], water[k], end)
            }
        }
        let l = p.x.len() - 1;
        let seen = p.q[l] > 0.0;
        if joins && seen { p.stop[into.point as usize] = true }
        if edge { out.ends.push((back_of(&w, top), end)) }
        let foot = if leaves { Foot::Edge } else if to == SEA { Foot::Coast } else { Foot::Ends };
        drafts.push(Draft { first, last: l, edge, foot, into: if joins && seen { into.point as usize } else { usize::MAX } });
        for &g in &chain { let mut i = w.into[g as usize]; while i != NONE { if i != w.main[g as usize] { todo.push(i) } i = w.beside[i as usize] } }
    }
    let p = beds(p, &mut drafts, &mut ground, &mut pools);
    strung(&p, &drafts, steps, &mut out);
    out
}

/// Samples of wide water into which a line is still seen, so that the raster of that does not end before it.
const SHORE: usize = 2;

/// The place from which a reach of another patch leaves that.
fn back_of(w: &Web, g: u32) -> [i32; 2] {
    let (s, t, r) = w.of(g);
    let mut at = w.place(s, t.first[r]);
    for &way in &t.steps[t.start[r] as usize..t.start[r + 1] as usize - 1] { let d = STEPS[way as usize & 7]; at = (at.0 + d.0, at.1 + d.1) }
    [at.0, at.1]
}

fn lengths(p: &[[f64; 2]]) -> Vec<f64> {
    let mut far = 0.0;
    let mut out = vec![0.0];
    out.extend(p.windows(2).map(|p| { far += (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]); far }));
    out
}

/// Notes a river of so much water in its pixel, unless a greater one runs there.
fn greatest(all: &mut [Great], [x, y]: [f64; 2], near: &Near, q: f64, level: f64, end: End) {
    let at = |v: f64, corner: i32| ((v - (corner as usize * N) as f64) / PIXEL as f64).clamp(0.0, PIXELS as f64 - 1.0) as usize;
    let (own, q) = (&mut all[at(y, near.y) * PIXELS + at(x, near.x)], q as f32);
    if q > 1.5 * own.flow { *own = Great { flow: 0.0, sum: 0.0, count: 0.0, low: f32::MAX, end } }
    if q > own.flow / 1.5 {
        if own.end != end && q > own.flow { (own.low, own.end) = (f32::MAX, end) }
        if own.end == end { own.low = own.low.min(level as f32) }
        (own.flow, own.sum, own.count) = (own.flow.max(q), own.sum + level as f32, own.count + 1.0);
    }
}

/// A bend: how far along the line it begins, how long it is, and how far it swings out, to the left above 0.
struct Bend { from: f64, long: f64, swing: f64 }

/// Lets a river wander to and fro over some fifty widths, as far as the ground beside it leaves it room, and gives the bends that the lattice and evening out have
/// left none. Neither near lakes and its ends, nor where water falls as steeply as in braided rivers (Leopold and Wolman 1957), nor where the line winds already.
fn swayed(p: &mut [[f64; 2]], along: &mut Vec<f64>, water: &[f64], q: &[f64], mark: &[u8], room: &[u8], seed: i64) -> Vec<Bend> {
    let n = p.len() - 1;
    let wide = |i: usize| width(q[i]) / CELL;
    let out: Vec<f64> = (0..n).map(|i| {
        if wide(i) * CELL < WINDING || mark[i.saturating_sub(3)..(i + 4).min(n)].iter().any(|m| m & WATER != 0) { return 0.0 }
        let (a, b) = (i.saturating_sub(12), (i + 12).min(n));
        let far = along[b] - along[a];
        let steep = (water[a] - water[b]) / (far * CELL + 1e-9) / (0.0125 * (3.0 * q[i]).powf(-0.44));
        let bent = far / (p[b][0] - p[a][0]).hypot(p[b][1] - p[a][1]).max(1e-9);
        let free = (room[i] as f64 - 0.5 * wide(i)).max(0.0) * ((1.0 - steep) / 0.6).clamp(0.0, 1.0) * ((1.35 - bent) / 0.25).clamp(0.0, 1.0);
        free.min(0.5 * (along[i] - along[0])).min(0.5 * (along[n] - along[i]))
    }).collect();
    if out.iter().all(|&f| f == 0.0) { return Vec::new() }
    // It swings no farther than on the ground before and behind.
    let about = |a: &[f64], i: usize| -> std::ops::Range<usize> { i.saturating_sub(3)..(i + 4).min(a.len()) };
    let tight: Vec<f64> = (0..n).map(|i| out[about(&out, i)].iter().copied().fold(f64::MAX, f64::min)).collect();
    let free: Vec<f64> = (0..n).map(|i| { let r = about(&tight, i); tight[r.clone()].iter().sum::<f64>() / r.len() as f64 }).collect();
    let (was, mut off) = (p.to_vec(), 0.0);
    for i in 1..n {
        off += (along[i] - along[i - 1]) / (20.0 * wide(i).max(0.5));
        let d = [was[i + 1][0] - was[i - 1][0], was[i + 1][1] - was[i - 1][1]];
        let far = (12.0 * wide(i)).min(0.7 * free[i]) * between(off, seed) / d[0].hypot(d[1]).max(1e-9);
        p[i] = [was[i][0] - far * d[1], was[i][1] + far * d[0]];
    }
    *along = lengths(p);
    // On level ground it winds on that way: a bend is some five and a half widths long and swings out over two.
    let (mut bends, mut from, mut side, mut i) = (Vec::new(), 0.0, 1.0, 0);
    while from < along[n] {
        let k = bends.len() as i64 + 1;
        let long = 5.5 * wide(i).max(0.5) * (1.1 + 0.4 * grain(seed + k, 7));
        while i < n - 1 && along[i + 1] < from + 0.5 * long { i += 1 }
        let swing = (wide(i) * (1.9 + 1.1 * grain(seed + k, 8))).min(0.5 * free[i]);
        bends.push(Bend { from, long, swing: if swing > 0.4 * wide(i) { side * swing } else { 0.0 } });
        (from, side) = (from + long, -side);
    }
    if bends.iter().all(|b| b.swing == 0.0) { bends.clear() }
    bends
}

/// The place on a line a share of the way past its sample i, with its bends, which leave the edges of a patch alone.
fn swung(p: &[[f64; 2]], along: &[f64], bends: &[Bend], i: usize, f: f64, edges: [bool; 2]) -> [f64; 2] {
    let (n, far) = (p.len() - 1, along[i] + f * (along[i + 1] - along[i]));
    let at: [f64; 2] = std::array::from_fn(|k| p[i][k] + f * (p[i + 1][k] - p[i][k]));
    let b = &bends[bends.partition_point(|b| b.from <= far).max(1) - 1];
    if b.swing == 0.0 { return at }
    let way: [f64; 2] = std::array::from_fn(|k| (1.0 - f) * (p[i + 1][k] - p[i.max(1) - 1][k]) + f * (p[(i + 2).min(n)][k] - p[i][k]));
    let (t, size) = (PI * (far - b.from) / b.long, way[0].hypot(way[1]).max(1e-9));
    let shy = |edge: bool, off: f64| if edge { (off / b.long).min(1.0).powi(2) } else { 1.0 };
    let swing = b.swing * shy(edges[0], far) * shy(edges[1], along[n] - far);
    // Its loops are rounder than a sine.
    let (out, back) = (swing * t.sin(), 0.2 * swing.abs() * (2.0 * t).sin());
    [at[0] - (out * way[1] + back * way[0]) / size, at[1] + (out * way[0] - back * way[1]) / size]
}

// Finer ground.

/// The ground of a tile of level 12 and on in millimetres, `W` samples to a side, or nothing where no more is known than at level 11.
pub type Fine<'a> = &'a (dyn Fn(Id) -> Option<Arc<Vec<i32>>> + Sync);

/// Metres to either side of a line in which the way of its water is looked for in cells of 32 m: sixteen times its width between these, and up to four times as
/// far while that climbs so many metres. Then its bed lies within so many of that way, and once found within so many where ground of 4 m and finer is known.
const NARROW: f64 = 384.0;
const FAR: f64 = 1024.0;
const CLIMB: f64 = 8.0;
const NEAR: f64 = 48.0;
const CLOSE: f64 = 24.0;
/// Metres of width up to which finer ground than that of `SEEN` tells more of a bed.
const SLIGHT: f64 = 40.0;
/// Metres of a pit along a line, or its width, that its water fills to the brim. What the radar saw before a brink is mostly such a pit.
const PIT: f64 = 96.0;
/// Metres to the ground of such a pit from which on its water reaches to the rim, and from the line to that at most, for from 200 on the engine takes it for
/// the pool of a fall. The banks of a line catch what joins it no farther away than the last.
const DEEPER: f64 = 3.0;
const WIDEST: f64 = 190.0;
const BANK: f64 = 147.0;
/// Cells to a side of a block of ground, and of a tile of level `SEEN` in those of `WAY`; how many cells a river may be wide, for all that tells its bed must
/// lie in the rim of a tile; and tiles held at a time.
const B: usize = 32;
const POOL: usize = 64;
const CELLS: f64 = 7.0;
const TILES: usize = 256;
/// The level in whose cells water finds its way, and the finest that they show.
const WAY: u8 = 12;
const SEEN: u8 = 14;

/// Metres to a cell of a level.
fn metres(level: u8) -> f64 { CELL / (1u32 << level - 11) as f64 }
/// The square of how far a place lies from a part of a line.
fn apart(p: [f64; 2], [a, b]: [[f64; 2]; 2]) -> f64 {
    let (v, w) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let t = ((w[0] * v[0] + w[1] * v[1]) / (v[0] * v[0] + v[1] * v[1]).max(1e-9)).clamp(0.0, 1.0);
    (w[0] - t * v[0]).powi(2) + (w[1] - t * v[1]).powi(2)
}
/// Two rasters of a square of `n` samples to a side, from those of blocks of `1 << side`.
fn gathered<P: Copy + Default, Q: Copy + Default, R>(from: [i32; 2], n: usize, side: u32, mut block: impl FnMut([i32; 2]) -> R) -> (Vec<P>, Vec<Q>)
where R: Deref<Target = (Vec<P>, Vec<Q>)> {
    let (mut a, mut b, to, own) = (vec![P::default(); n * n], vec![Q::default(); n * n], from.map(|v| v + n as i32), (1 << side) - 1);
    for y in from[1] >> side..=to[1] - 1 >> side { for x in from[0] >> side..=to[0] - 1 >> side {
        let (p, left, right) = (block([x, y]), (x << side).max(from[0]), ((x + 1) << side).min(to[0]));
        for j in (y << side).max(from[1])..((y + 1) << side).min(to[1]) {
            let (to, at, many) = ((j - from[1]) as usize * n + (left - from[0]) as usize, ((j & own) << side | left & own) as usize, (right - left) as usize);
            a[to..][..many].copy_from_slice(&p.0[at..][..many]);
            b[to..][..many].copy_from_slice(&p.1[at..][..many]);
        }
    } }
    (a, b)
}

/// Ground in metres, and which of it lies in the water of level 11; and tiles of that level, made once: their ground and their water in millimetres.
type Land = (Vec<f32>, Vec<bool>);
type Base = Mutex<HashMap<[i32; 2], Arc<OnceLock<Arc<(Vec<i32>, Vec<i32>)>>>>>;
/// The ground under the lines of a patch: samples of level 11 with their water, what is known finer, blocks of cells of `WAY` with the least of the finer
/// ground in each, and what `lows` makes of these for narrow streams.
struct Ground<'a> {
    e: &'a Earth, fine: Fine<'a>, base: &'a Base,
    there: HashMap<Id, bool>, tiles: HashMap<Id, Arc<Vec<i32>>>, order: VecDeque<Id>, last: (u8, [i32; 2], u8),
    pools: HashMap<[i32; 2], Rc<Land>>, lows: HashMap<[i32; 2], Rc<Lows>>,
}
impl<'a> Ground<'a> {
    fn new(e: &'a Earth, fine: Fine<'a>, base: &'a Base) -> Self {
        Ground { e, fine, base, there: HashMap::new(), tiles: HashMap::new(), order: VecDeque::new(), last: (0, [0; 2], 0), pools: HashMap::new(), lows: HashMap::new() }
    }
    fn tile(&mut self, id: Id) -> Option<Arc<Vec<i32>>> {
        if let Some(t) = self.tiles.get(&id) { return Some(t.clone()) }
        let t = (self.fine)(id)?;
        self.tiles.insert(id, t.clone());
        self.order.push_back(id);
        if self.order.len() > TILES { self.tiles.remove(&self.order.pop_front().unwrap()); }
        Some(t)
    }
    fn there(&mut self, level: u8, [x, y]: [i32; 2]) -> bool {
        if x.min(y) < 0 || x.max(y) >> level > 0 { return false }
        let id = Id { level, x: x as u32, y: y as u32 };
        if let Some(&t) = self.there.get(&id) { return t }
        let t = self.tile(id).is_some();
        self.there.insert(id, t);
        t
    }
    /// The finest level up to one that shows a cell of that, or 11.
    fn known(&mut self, level: u8, cell: [i32; 2]) -> u8 {
        let own = cell.map(|v| v >> 8);
        if (self.last.0, self.last.1) != (level, own) {
            let deep = (12..=level).take_while(|&l| self.there(l, own.map(|v| v >> level - l))).last().unwrap_or(11);
            self.last = (level, own, deep);
        }
        self.last.2
    }
    /// Samples of level 11 in a square: the ground and the water in millimetres.
    fn base(&mut self, from: [i32; 2], side: usize) -> (Vec<i32>, Vec<i32>) {
        gathered(from, side, 8, |[x, y]| {
            let own = self.base.lock().unwrap().entry([x, y]).or_default().clone();
            own.get_or_init(|| Arc::new(self.e.afar(11, x << 8, y << 8, 256, 256))).clone()
        })
    }
    /// Lifts the ground of a square of cells to just under the inland water of level 11, and tells what lies in that.
    fn under(&mut self, level: u8, from: [i32; 2], n: usize, mut z: Vec<f32>) -> Land {
        let (shift, mut wet) = (level - 11, vec![false; n * n]);
        let half = (1 << shift) >> 1;
        let (first, many) = (from.map(|v| v + half >> shift), (n - 1 >> shift) + 2);
        let water = self.base(first, many).1;
        if water.iter().any(|&w| w > SUNK) {
            let at = |k: usize, q: usize| ((from[q] + k as i32 + half >> shift) - first[q]) as usize;
            for (k, (z, wet)) in z.iter_mut().zip(&mut wet).enumerate() {
                let w = water[at(k / n, 1) * many + at(k % n, 0)];
                if w > SUNK { let w = w as f32 * 1e-3; *wet = *z < w + 0.3; *z = z.max(w - 0.2) }
            }
        }
        (z, wet)
    }
    /// The ground of a square of cells of a level with a rim, all in the rim of one tile.
    fn over(&mut self, level: u8, own: [i32; 2], side: usize, rim: usize) -> Land {
        let (n, from) = (side + 2 * rim, own.map(|v| v - rim as i32));
        if level == WAY { return gathered(from, n, 6, |own| self.pool(own)) }
        let shift = level - self.known(level, own);
        let (first, many) = (from.map(|v| v >> shift), if shift == 0 { n } else { (n - 1 >> shift) + 3 });
        let raster: Vec<f32> = if level - shift > 11 {
            let t = own.map(|v| v >> 8 + shift);
            let z = self.tile(Id { level: level - shift, x: t[0] as u32, y: t[1] as u32 }).unwrap();
            let [c, r] = [0, 1].map(|q| (first[q] - (t[q] << 8) + RIM as i32) as usize);
            (0..many).flat_map(|j| z[(r + j) * W + c..][..many].iter().map(|&z| z as f32 * 1e-3)).collect()
        } else { self.base(first, many).0.into_iter().map(|z| z as f32 * 1e-3).collect() };
        if shift == 0 { return self.under(level, from, n, raster) }
        let cells = 1 << shift;
        let share = |v: i32, first: i32| (((v >> shift) - first) as usize, (v & cells - 1) as f32 / cells as f32);
        let shares = |q: usize| -> Vec<(usize, f32)> { (0..n as i32).map(|i| share(from[q] + i, first[q])).collect() };
        let (across, mut row, mut z) = (shares(0), vec![0f32; many], Vec::with_capacity(n * n));
        for (r, v) in shares(1) {
            for (o, (a, b)) in row.iter_mut().zip(raster[r * many..].iter().zip(&raster[(r + 1) * many..])) { *o = a + (b - a) * v }
            z.extend(across.iter().map(|&(c, u)| row[c] + (row[c + 1] - row[c]) * u));
        }
        self.under(level, from, n, z)
    }
    /// The least ground in each cell of a block of level `WAY`, which is as large as a tile of level `SEEN`.
    fn pool(&mut self, own: [i32; 2]) -> Rc<Land> {
        if let Some(p) = self.pools.get(&own) { return p.clone() }
        let (deep, from) = (self.known(SEEN, own.map(|v| v << 8)), own.map(|v| v << 6));
        let z = if deep < WAY {
            let (first, many) = (from.map(|v| v >> 1), POOL / 2 + 1);
            let z = self.base(first, many).0;
            (0..POOL * POOL).map(|k| {
                let (a, b, c) = ((k / POOL >> 1) * many + (k % POOL >> 1), k & 1, (k / POOL & 1) * many);
                (z[a] + z[a + b] + z[a + c] + z[a + b + c]) as f32 * 0.25e-3
            }).collect()
        } else {
            let (up, s) = (SEEN - deep, 1usize << deep - WAY);
            let z = self.tile(Id { level: deep, x: own[0] as u32 >> up, y: own[1] as u32 >> up }).unwrap();
            let [c, r] = own.map(|v| (v & (1 << up) - 1) as usize * POOL * s + RIM - s / 2);
            let mut out = vec![i32::MAX; POOL * POOL];
            for j in 0..POOL * s {
                let row = z[(r + j) * W + c..].chunks_exact(s);
                for (o, z) in out[j / s * POOL..][..POOL].iter_mut().zip(row) { for z in z { *o = (*o).min(*z) } }
            }
            out.into_iter().map(|z| z as f32 * 1e-3).collect()
        };
        let p = Rc::new(self.under(WAY, from, POOL, z));
        self.pools.insert(own, p.clone());
        p
    }
}

/// A square within one of `n` cells to a side, from a column and row on.
fn part<T: Copy>(a: &[T], n: usize, from: usize, side: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(side * side);
    for j in from..from + side { out.extend_from_slice(&a[j * n + from..][..side]) }
    out
}
/// The least of all cells up to `r` away from each in a square of `n` to a side, but for so many at its edges; and their sum. What lies past the end of a row
/// is of no use to either.
fn least(a: &[f32], n: usize, r: usize) -> Vec<f32> {
    let (mut a, mut span) = (a.to_vec(), 1);
    while span < 2 * r + 1 {
        let by = span.min(2 * r + 1 - span);
        let low = |a: &f32, b: &f32| if a < b { *a } else { *b };
        a = a.iter().zip(&a[by..]).zip(a[by * n..].iter().zip(&a[by * n + by..])).map(|((a, b), (c, d))| low(&low(a, b), &low(c, d))).collect();
        span += by;
    }
    part(&a, n, 0, n - 2 * r)
}
fn sum(a: &[f32], n: usize, r: usize) -> Vec<f32> {
    let along = |a: &[f32], by: usize| {
        let mut out = a[..a.len() - 2 * r * by].to_vec();
        for k in 1..=2 * r { for (o, v) in out.iter_mut().zip(&a[k * by..]) { *o += v } }
        out
    };
    part(&along(&along(a, 1), n), n, 0, n - 2 * r)
}

/// A block of ground, and how low its cells are for water that looks for its bed, in tenths of a millimetre.
struct Lows { land: Land, low: Vec<i32> }
fn lows(g: &mut Ground, level: u8, own: [i32; 2], wide: f64) -> Rc<Lows> {
    let plain = level == WAY && wide < 1.0;
    if plain && let Some(l) = g.lows.get(&own) { return l.clone() }
    let size = metres(level);
    let (span, near, even) = ((8.0 / size) as usize, wide as usize + 1, [2.0, 6.0, 18.0].map(|k| (wide / k) as usize + 1));
    let rim = span.max(near + even[0]);
    let (n, m, (z, wet)) = (B + 2 * rim, B + 2 * (rim - near), g.over(level, own, B, rim));
    // No bridge or dam counts, and in level water it keeps away from the banks, which stand closer in a gorge than its flow asks for.
    let mut low = part(&least(&z, n, span), n - 2 * span, rim - span, B);
    let bank: Vec<f32> = part(&z, n, near, m).iter().zip(least(&z, n, near)).map(|(z, low)| (z - low).min(3.0)).collect();
    for (k, &r) in even.iter().enumerate() {
        if even[..k].contains(&r) { continue }
        let share = 0.15 * even.iter().filter(|&&e| e == r).count() as f32 / (2 * r + 1).pow(2) as f32;
        for (o, v) in low.iter_mut().zip(part(&sum(&bank, m, r), m - 2 * r, rim - near - r, B)) { *o += share * v }
    }
    if wide * size < WINDING && (13..15).contains(&level) {
        // Such cells do not show the bed of a brook, which winds as if between hillocks less steep than its valley falls, or than 5 mm in a metre.
        let (shift, side) = (level - WAY, B >> level - WAY);
        let (about, n, mut hills) = (g.over(WAY, own.map(|v| v >> shift), side, 2).0, side + 4, [0f32; B * B]);
        let steep: Vec<f32> = (0..(n - 2) * (n - 2)).map(|k| {
            let a = (k / (n - 2) + 1) * n + k % (n - 2) + 1;
            ((about[a + 1] - about[a - 1]).powi(2) + (about[a + n] - about[a - n]).powi(2)).sqrt() / 64.0
        }).collect();
        let steep: Vec<f32> = least(&steep, n - 2, 1).into_iter().map(|s| 0.2 * size as f32 * s.max(0.005)).collect();
        for k in [2, 4, 8, 16] {
            let soft: Vec<f32> = (0..k).map(|i| { let t = i as f32 / k as f32; t * t * (3.0 - 2.0 * t) }).collect();
            let node = |c: usize, r: usize| k as f32 * grain((own[0] as usize / k + c + k * 1_000_003) as i64, (own[1] as usize / k + r) as i64) as f32;
            let rows: Vec<[f32; B]> = (0..=B / k).map(|r| {
                let own: [f32; B / 2 + 1] = std::array::from_fn(|c| if c <= B / k { node(c, r) } else { 0.0 });
                std::array::from_fn(|i| own[i / k] + (own[i / k + 1] - own[i / k]) * soft[i % k])
            }).collect();
            for (j, out) in hills.chunks_exact_mut(B).enumerate() {
                for (o, (a, b)) in out.iter_mut().zip(rows[j / k].iter().zip(&rows[j / k + 1])) { *o += a + (b - a) * soft[j % k] }
            }
        }
        for (j, (out, hills)) in low.chunks_exact_mut(B).zip(hills.chunks_exact(B)).enumerate() {
            let steep: [f32; B] = std::array::from_fn(|i| steep[(j >> shift) * side + (i >> shift)]);
            for (o, (h, s)) in out.iter_mut().zip(hills.iter().zip(&steep)) { *o += s * h }
        }
    }
    let out = Rc::new(Lows { land: (part(&z, n, rim, B), part(&wet, n, rim, B)), low: low.iter().map(|v| (v * 1e4) as i32).collect() });
    if plain { g.lows.insert(own, out.clone()); }
    out
}

/// A line in its beds: its points, where those from before came to lie among them, and the line and the point into which it runs.
#[derive(Default)]
struct Made { p: Points, to: Vec<usize>, into: Option<(usize, usize)> }
/// A point of a bed: its place in metres, how far its banks lie, its level, its line and its number there.
struct Bed { at: [f64; 2], half: f64, level: f64, line: usize, point: usize }
/// Lines that are laid; the points of their beds, which of these lie in each square of 512 m, and the first of each line and the one after them. They are
/// numbered after those of the lines that were laid before.
#[derive(Default)]
struct Laid<'a> { before: Option<&'a Laid<'a>>, made: HashMap<usize, Made>, all: Vec<Bed>, by: HashMap<[i32; 2], Vec<u32>>, of: HashMap<usize, (u32, u32)> }
impl Laid<'_> {
    fn made(&self, line: usize) -> &Made { self.made.get(&line).unwrap_or_else(|| self.before.unwrap().made(line)) }
    /// A bed's point and those after it.
    fn on(&self, m: u32) -> &[Bed] {
        let (m, before) = (m as usize, self.before.map_or(&[][..], |b| &b.all));
        if m < before.len() { &before[m..] } else { &self.all[m - before.len()..] }
    }
    fn bed(&self, m: u32) -> &Bed { &self.on(m)[0] }
    /// The point of a line's beds that lies nearest to a place.
    fn nearest(&self, line: usize, at: [f64; 2]) -> u32 {
        let Some(&(a, b)) = self.of.get(&line) else { return self.before.unwrap().nearest(line, at) };
        let apart = |&m: &u32| { let to = self.bed(m).at; (to[0] - at[0]).powi(2) + (to[1] - at[1]).powi(2) };
        (a..b).min_by(|a, b| apart(a).total_cmp(&apart(b))).unwrap()
    }
    fn add(&mut self, line: usize, own: Made) {
        let before = self.before.map_or(0, |b| b.all.len()) as u32;
        let (p, first) = (&own.p, before + self.all.len() as u32);
        for i in 0..p.x.len() {
            if p.near[i] >= STRAY { continue }
            let at = [p.x[i], p.y[i]].map(|v| v * CELL);
            self.by.entry(at.map(|v| v as i32 >> 9)).or_default().push(before + self.all.len() as u32);
            self.all.push(Bed { at, half: (0.5 * width(p.q[i].max(p.q.get(i + 1).copied().unwrap_or(0.0)))).min(BANK), level: p.z[i], line, point: i });
        }
        self.of.insert(line, (first, before + self.all.len() as u32));
        self.made.insert(line, own);
    }
    /// For each cell of a block the point whose banks it lies within, or an empty list. Only what is about as wide as so many metres counts, and what lies in
    /// one line.
    fn banks(&self, corner: [i32; 2], size: f64, wide: f64, main: Option<usize>) -> Vec<u32> {
        let mut out: Vec<u32> = Vec::new();
        let mut best = Vec::new();
        let [low, high] = [-BANK, B as f64 * size + BANK].map(|by| corner.map(|v| (v as f64 * size + by) as i32 >> 9));
        let near = |own: [i32; 2]| [Some(self), self.before].into_iter().flatten().filter_map(move |l| l.by.get(&own)).flatten();
        for y in low[1]..=high[1] { for x in low[0]..=high[0] { for &k in near([x, y]) {
            let bed = self.bed(k);
            if 2.5 * bed.half < wide && main != Some(bed.line) { continue }
            let (at, r): ([f64; 2], f64) = (std::array::from_fn(|q| bed.at[q] / size - corner[q] as f64), (bed.half / size).max(1.5));
            let [across, up] = at.map(|v| ((v - r).ceil().max(0.0) as usize, (v + r).floor().min(B as f64 - 1.0)));
            if across.1 < 0.0 || up.1 < 0.0 { continue }
            for j in up.0..=up.1 as usize { for i in across.0..=across.1 as usize {
                let far = (i as f64 - at[0]).powi(2) + (j as f64 - at[1]).powi(2);
                if far > r * r { continue }
                if out.is_empty() { out = vec![NONE; B * B]; best = vec![f64::MAX; B * B] }
                if far < best[j * B + i] { best[j * B + i] = far; out[j * B + i] = k }
            } }
        } } }
        out
    }
}

/// Where water may go: into beds laid before, best into one of them that lies near; into the sea; or to wide water.
#[derive(Clone, Copy, Default)]
struct Goal { ends: bool, main: Option<u32>, sea: bool, pool: bool }
/// A block of the ground about a line: how low it is; how full, or `i32::MAX` too far from the line; by which flood each cell was reached and by which step;
/// the beds whose banks reach there; and the parts of the line that are near.
struct Block { lows: Rc<Lows>, full: Vec<i32>, flood: Vec<u32>, step: Vec<u8>, bank: Vec<u32>, near: Vec<u32> }
/// The ground about a line in cells of a level: the line, how much of it is left from each of its points on, where it leads at its end, and the blocks that
/// water has come to, by their place in a box about it.
struct Search<'a, 'b> {
    g: &'b mut Ground<'a>, laid: &'b Laid<'b>, goal: Goal, level: u8, size: f64, wide: f64, far: f64,
    way: Vec<[f64; 2]>, left: Vec<f64>, ahead: [f64; 2],
    corner: [i32; 2], across: i32, of: Vec<u32>, blocks: Vec<Block>, floods: u32,
}
impl<'a, 'b> Search<'a, 'b> {
    /// For a river so many metres wide within so many of a line that is told in metres.
    fn new(g: &'b mut Ground<'a>, laid: &'b Laid<'b>, goal: Goal, level: u8, wide: f64, far: f64, way: &[[f64; 2]]) -> Self {
        let size = metres(level);
        let mut way: Vec<[f64; 2]> = way.iter().map(|p| p.map(|v| v / size)).collect();
        let end = way[way.len() - 1];
        let before = way[way.iter().rposition(|p| (p[0] - end[0]).hypot(p[1] - end[1]) * size > 150.0).unwrap_or(0)];
        let ahead = [end[0] - before[0], end[1] - before[1]];
        let ahead = ahead.map(|v| v / ahead[0].hypot(ahead[1]).max(1e-9));
        // The coast may lie farther out than coarser ground has it.
        if goal.sea { way.push([end[0] + ahead[0] * 256.0 / size, end[1] + ahead[1] * 256.0 / size]) }
        let mut left = vec![0.0; way.len()];
        for k in (1..way.len()).rev() { left[k - 1] = left[k] + (way[k][0] - way[k - 1][0]).hypot(way[k][1] - way[k - 1][1]) }
        let far = (far / size).max(5.0);
        let rim = far + 500.0 / size;
        let bounds: [[i32; 2]; 2] = std::array::from_fn(|q| {
            let (low, high) = way.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[q]), b.max(p[q])));
            [low - rim, high + rim].map(|v| v as i32 / B as i32)
        });
        let [across, up] = bounds.map(|b| b[1] - b[0] + 1);
        let (wide, corner, of) = ((wide / size).min(CELLS), bounds.map(|b| b[0]), vec![NONE; (across * up) as usize]);
        Search { g, laid, goal, level, size, wide, far, way, left, ahead, corner, across, of, blocks: Vec::new(), floods: 0 }
    }
    /// The block of a cell, and its number there.
    #[inline(always)]
    fn at(&mut self, [x, y]: [i32; 2]) -> (usize, usize) {
        let (x, y) = (x as usize, y as usize);
        let k = (y / B - self.corner[1] as usize) * self.across as usize + x / B - self.corner[0] as usize;
        if self.of[k] == NONE { let b = self.block([x, y].map(|v| (v / B * B) as i32)); self.of[k] = self.blocks.len() as u32; self.blocks.push(b) }
        (self.of[k] as usize, y % B * B + x % B)
    }
    fn block(&mut self, corner: [i32; 2]) -> Block {
        let lows = lows(self.g, self.level, corner, self.wide);
        let (middle, way, far) = (corner.map(|v| v as f64 + 0.5 * (B - 1) as f64), &self.way, self.far);
        let near: Vec<u32> = way.array_windows().enumerate().filter(|(_, s)| apart(middle, **s) < (far + 0.71 * B as f64).powi(2)).map(|(k, _)| k as u32).collect();
        // It is cut off in squares of 4 cells to a side.
        let mut full = vec![i32::MAX; B * B];
        for &k in &near {
            let s = [way[k as usize], way[k as usize + 1]];
            // The first and the last of these that may lie near a part of the line.
            let [across, up] = std::array::from_fn(|q| {
                let v = [s[0][q], s[1][q]].map(|v| v - corner[q] as f64 - 1.5);
                ((v[0].min(v[1]) - far).max(0.0) as i32 / 4, (v[0].max(v[1]) + far).clamp(-4.0, B as f64 - 1.0) as i32 >> 2)
            });
            for j in (up.0..=up.1).map(|j| j as usize * 4) { for i in (across.0..=across.1).map(|i| i as usize * 4) {
                if full[j * B + i] < i32::MAX || apart([corner[0] as f64 + i as f64 + 1.5, corner[1] as f64 + j as f64 + 1.5], s) > far * far { continue }
                for r in j..j + 4 { full[r * B + i..][..4].copy_from_slice(&lows.low[r * B + i..][..4]) }
            } }
        }
        let main = self.goal.main.map(|m| self.laid.bed(m).line);
        let bank = if self.goal.ends { self.laid.banks(corner, self.size, self.wide * self.size, main) } else { Vec::new() };
        Block { lows, full, flood: vec![0; B * B], step: vec![0; B * B], bank, near }
    }
    fn z(&mut self, c: [i32; 2]) -> f32 { let (b, i) = self.at(c); self.blocks[b].lows.land.0[i] }
    fn wet(&mut self, c: [i32; 2]) -> bool { let (b, i) = self.at(c); self.blocks[b].lows.land.1[i] }
    fn low(&mut self, c: [i32; 2]) -> i32 { let (b, i) = self.at(c); self.blocks[b].lows.low[i] }
    fn met(&mut self, c: [i32; 2]) -> Option<u32> { let (b, i) = self.at(c); self.blocks[b].bank.get(i).copied().filter(|&m| m != NONE) }
    fn sea(&mut self, c: [i32; 2]) -> bool { self.goal.sea && self.z(c) < 0.0 && !self.wet(c) }

    /// Whether water has come to where it may go.
    fn there(&self, b: usize, i: usize, c: [i32; 2]) -> bool {
        let (b, goal) = (&self.blocks[b], &self.goal);
        if goal.ends && b.bank.get(i).is_some_and(|&m| m != NONE) || goal.sea && b.lows.land.0[i] < 0.0 && !b.lows.land.1[i] { return true }
        if goal.main.is_some() { return false }
        let c = c.map(f64::from);
        let end = self.way[self.way.len() - 1];
        let v = [c[0] - end[0], c[1] - end[1]];
        let beyond = v[0] * self.ahead[0] + v[1] * self.ahead[1] >= -1.0;
        if !beyond && !(goal.pool && b.lows.land.1[i]) { return false }
        let far = v[0].hypot(v[1]);
        if far > if beyond { self.far + 6.0 } else { 500.0 / self.size } { return false }
        // It has come past the end, and not past it beside an earlier bend.
        let apart = |k: u32| apart(c, [self.way[k as usize], self.way[k as usize + 1]]);
        let left = |k: u32| { let to = self.way[k as usize + 1]; self.left[k as usize + 1] + (c[0] - to[0]).hypot(c[1] - to[1]) };
        b.near.iter().copied().min_by(|&a, &b| apart(a).total_cmp(&apart(b))).is_some_and(|k| left(k) <= 1.5 * far + 200.0 / self.size)
    }

    /// The way that water takes from the beginning of the line, down where it is steepest and over the rim of each pit once that is full, until it is there;
    /// and whether it came there.
    fn poured(&mut self) -> (Vec<[i32; 2]>, bool) {
        const BESIDE: [i32; 8] = { let b = B as i32; [-1, 1, -b, b, -b - 1, 1 - b, b - 1, b + 1] };
        let inner = |c: [i32; 2]| c.iter().all(|&v| (1..B - 1).contains(&(v as usize % B)));
        // What floods come to next, in one number: how full it is, how low, when it was reached and where it lies.
        let corner = self.corner.map(|v| v * B as i32);
        let high = |v: i32| (v as i64 - i32::MIN as i64) as u128;
        let next = |full: i32, low: i32, count: u32, c: [i32; 2]| {
            Reverse(high(full) << 96 | high(low) << 64 | (count as u128) << 32 | ((c[1] - corner[1]) as u128) << 16 | (c[0] - corner[0]) as u128)
        };
        let (mut out, mut heap, mut filled) = (vec![self.way[0].map(|v| v.round() as i32)], BinaryHeap::new(), Vec::new());
        let came = loop {
            let c = out[out.len() - 1];
            let (b, i) = self.at(c);
            if self.there(b, i, c) { break true }
            let inside = inner(c);
            let (z, mut best, mut on) = (self.blocks[b].full[i], 0.0, c);
            for (k, d) in STEPS.iter().enumerate() {
                let n = [c[0] + d.0, c[1] + d.1];
                let (b, i) = if inside { (b, (i as i32 + BESIDE[k]) as usize) } else { self.at(n) };
                let fall = (z as f64 - self.blocks[b].full[i] as f64) * if k < 4 { 1.0 } else { 0.7071 };
                if fall > best { (best, on) = (fall, n) }
            }
            if best > 0.0 { out.push(on); continue }
            self.floods += 1;
            heap.clear();
            filled.clear();
            heap.push(next(z, 0, 0, c));
            self.blocks[b].flood[i] = self.floods;
            let (mut level, mut count) = (z, 0);
            let over = loop {
                let Some(Reverse(first)) = heap.pop() else { break None };
                let (h, c) = (((first >> 96) as i64 + i32::MIN as i64) as i32, [corner[0] + (first & 0xFFFF) as i32, corner[1] + (first >> 16 & 0xFFFF) as i32]);
                let (b, i) = self.at(c);
                if h < level || count > 0 && self.there(b, i, c) { break Some(c) }
                level = h;
                filled.push((b, i));
                let inside = inner(c);
                for (k, d) in STEPS.iter().enumerate() {
                    let n = [c[0] + d.0, c[1] + d.1];
                    let (b, i) = if inside { (b, (i as i32 + BESIDE[k]) as usize) } else { self.at(n) };
                    let b = &mut self.blocks[b];
                    if b.flood[i] == self.floods || b.full[i] == i32::MAX { continue }
                    (b.flood[i], b.step[i], count) = (self.floods, k as u8, count + 1);
                    // In what is full already it goes on along the bed.
                    heap.push(next(b.full[i], b.lows.low[i], count, n));
                }
            };
            for &(b, i) in &filled { self.blocks[b].full[i] = level }
            let Some(mut n) = over else { break false };
            let at = out.len();
            while n != c { out.push(n); let (b, i) = self.at(n); let d = STEPS[self.blocks[b].step[i] as usize]; n = [n[0] - d.0, n[1] - d.1] }
            out[at..].reverse();
        };
        // Pits that did not lead on are no part of it: from each of its cells it goes on with the last of those next to it.
        let first = self.floods + 1;
        for (k, &c) in out.iter().enumerate() { let (b, i) = self.at(c); self.blocks[b].flood[i] = first + k as u32 }
        let (mut way, mut k) = (vec![out[0]], 0);
        while k + 1 < out.len() {
            let c = out[k];
            let near = STEPS.iter().map(|d| [c[0] + d.0, c[1] + d.1]).chain([c]);
            let next = near.map(|n| { let (b, i) = self.at(n); self.blocks[b].flood[i].wrapping_sub(first) as usize }).filter(|&j| j < out.len()).max().unwrap().max(k + 1);
            if out[next] != c { way.push(out[next]) }
            k = next;
        }
        (way, came)
    }
    /// Metres that a way climbs in all from any of its cells.
    fn climb(&mut self, way: &[[i32; 2]]) -> f64 {
        let (mut low, mut most) = (i32::MAX, 0);
        for &c in way { let v = self.low(c); low = low.min(v); most = most.max(v - low) }
        most as f64 * 1e-4
    }
    /// The bed into which a way runs, and the place in cells to which it leads from its last. What came out beside the end of the line turns to that before.
    fn ended(&mut self, path: &mut Vec<[i32; 2]>) -> (Option<u32>, [f64; 2]) {
        let c = path[path.len() - 1];
        if let Some(m) = self.met(c).or(if self.sea(c) { None } else { self.goal.main }) { return (Some(m), self.laid.bed(m).at.map(|v| v / self.size)) }
        if self.sea(c) {
            let from = path[path.len().saturating_sub(8)];
            let v = [c[0] - from[0], c[1] - from[1]].map(f64::from);
            let far = v[0].hypot(v[1]).max(1.0) * self.size / CELL;
            return (None, [c[0] as f64 + v[0] / far, c[1] as f64 + v[1] / far])
        }
        let end = self.way[self.way.len() - 1 - self.goal.sea as usize];
        let gap = |c: [i32; 2]| (c[0] as f64 - end[0]).hypot(c[1] as f64 - end[1]);
        if self.goal.sea { let near = (0..path.len()).min_by(|&a, &b| gap(path[a]).total_cmp(&gap(path[b]))).unwrap(); path.truncate(near + 1) }
        let gap = gap(path[path.len() - 1]);
        if gap > 2.0 { path.truncate(path.len().saturating_sub((1.5 * gap) as usize).max(1)) }
        (None, end)
    }
}

/// The cells on the straight way from the last of some to another place.
fn straight(way: &mut Vec<[i32; 2]>, to: [f64; 2]) {
    let from = way[way.len() - 1].map(f64::from);
    let v = [to[0] - from[0], to[1] - from[1]];
    let n = v[0].abs().max(v[1].abs()).round() as i32;
    way.extend((1..=n).map(|k| std::array::from_fn(|q| (from[q] + v[q] * k as f64 / n as f64).round() as i32)));
}
/// The most, or the least, of the numbers up to `r` away from each.
fn spread(a: &[f64], r: usize, best: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    let (n, mut span) = (a.len(), 1);
    let mut all: Vec<f64> = (0..n + 2 * r).map(|i| a[i.saturating_sub(r).min(n - 1)]).collect();
    while span < 2 * r + 1 { let by = span.min(2 * r + 1 - span); for i in 0..all.len() - by { all[i] = best(all[i], all[i + by]) } span += by }
    all.truncate(n);
    all
}

/// Where water runs along a line, told in metres, of a river so many metres wide: in cells of a level its way, the bed into which that leads and the place
/// where it ends. But for what is `close` to its bed already it first finds its way in wide cells.
fn found<'a, 'b>(
    g: &'b mut Ground<'a>, laid: &'b Laid<'b>, mut goal: Goal, level: u8, broad: f64, close: bool, mut way: Vec<[f64; 2]>,
) -> (Search<'a, 'b>, Vec<[i32; 2]>, Option<u32>, [f64; 2]) {
    if !close {
        let mut best: Option<(f64, Vec<[f64; 2]>, Option<u32>)> = None;
        for turn in 0..3 {
            let mut s = Search::new(g, laid, goal, WAY, broad, (16.0 * broad).clamp(NARROW, FAR) * (1 << turn) as f64, &way);
            let (mut path, came) = s.poured();
            let climb = s.climb(&path) + if came { 0.0 } else { 1e4 };
            if best.as_ref().is_none_or(|b| climb < b.0 - 1.0) {
                let (met, last) = s.ended(&mut path);
                let mut to: Vec<[f64; 2]> = path.iter().map(|c| c.map(|v| v as f64 * s.size)).collect();
                to[0] = way[0];
                to.push(last.map(|v| v * s.size));
                best = Some((climb, to, met));
            }
            if climb < CLIMB { break }
        }
        (_, way, goal.main) = best.unwrap();
    }
    let mut s = Search::new(g, laid, goal, level, broad, if close { CLOSE } else { NEAR.max(broad) }, &way);
    let mut path = s.poured().0;
    let (met, last) = s.ended(&mut path);
    (s, path, met, last)
}

/// Lays the stretch of a line between two of its points into its bed, at the level of the water in that, which stands no higher than `cap`. Adds its points,
/// and gives the bed into which it runs.
fn bedded(
    g: &mut Ground, laid: &Laid, pools: &mut Pools, p: &Points, [a, b]: [usize; 2], level: u8, close: bool, goal: Goal, cap: f64, out: &mut Points,
) -> Option<u32> {
    let broad = width(p.q[a + 1..=b].iter().copied().fold(0.0, f64::max));
    let mut way: Vec<[f64; 2]> = (a..=b).map(|i| [p.x[i] * CELL, p.y[i] * CELL]).collect();
    if let Some(m) = goal.main { way.push(laid.bed(m).at) }
    let (mut s, mut path, mut met, mut last) = found(g, laid, goal, level, broad, close, way);
    // It joins no river where that stands higher than it does itself, but a little farther down.
    if let Some(m) = met {
        let (first, on) = (laid.bed(m), laid.on(m));
        let near = |b: &&Bed| b.line == first.line && (b.at[0] - first.at[0]).hypot(b.at[1] - first.at[1]) < 300.0;
        if let Some(b) = on.iter().take_while(near).position(|b| b.level <= cap) { met = Some(m + b as u32); last = on[b].at.map(|v| v / s.size) }
    }
    let (size, cells, wide) = (s.size, CELL / s.size, broad / s.size);
    // Through wide water it runs straight.
    if met.is_none() && let Some(k) = path.iter().rposition(|&c| !s.wet(c)) { path.truncate(k + 2) }
    straight(&mut path, last);
    if let Some(k) = path.iter().position(|&c| !s.wet(c)).filter(|&k| k > 2) {
        let mut from = vec![path[0]];
        straight(&mut from, path[k].map(f64::from));
        from.extend(&path[k + 1..]);
        path = from;
    }
    if path.len() < 2 { path.push(last.map(|v| v.round() as i32)) }
    let n = path.len();
    // It goes from pit to pit in what the radar saw of a river, whose level is that of the ground around it.
    let k = (wide / 6.0) as i32;
    let ground: Vec<f64> = path.iter().map(|&[x, y]| {
        let own = s.z([x, y]);
        if k == 0 { return own as f64 }
        let mut near: Vec<f32> = (-k..=k).flat_map(|j| (-k..=k).map(move |i| [x + i, y + j])).map(|c| s.z(c)).collect();
        let half = near.len() / 2;
        near.select_nth_unstable_by(half, f32::total_cmp).1.min(own + 1.0) as f64
    }).collect();
    let mut at: Vec<[f64; 2]> = path.iter().map(|c| c.map(f64::from)).collect();
    (at[0], at[n - 1]) = (s.way[0], last);
    let soft = (0.5 * wide).clamp(1.5, 12.0);
    let share: Vec<f64> = (0..=(2.0 * soft) as usize).map(|k| (-0.5 * (k as f64 / soft).powi(2)).exp()).collect();
    let at: Vec<[f64; 2]> = (0..n).map(|i| {
        let (mut sum, mut all) = (at[i], 1.0);
        for k in 1..share.len().min(i + 1).min(n - i) { for q in 0..2 { sum[q] += share[k] * (at[i - k][q] + at[i + k][q]) } all += 2.0 * share[k] }
        sum.map(|v| v / all)
    }).collect();
    let foot = met.map_or(p.z[b], |m| laid.bed(m).level);
    let r = (0.5 * wide.max(PIT / size)) as usize;
    let full = spread(&spread(&ground, r, f64::max), r, f64::min);
    let mut water = Vec::with_capacity(n);
    pools.levelled(&full[..n - 1], &[], cap.max(foot), foot, &mut water);
    water.push(foot);
    // Half the width of its water, or more where that fills a deep and wider pit up to the rim.
    let half: Vec<f64> = (0..n).map(|i| {
        let (a, b, mut half) = (i.saturating_sub(3), (i + 3).min(n - 1), 0.5 * wide);
        let v = [at[b][0] - at[a][0], at[b][1] - at[a][1]];
        let long = v[0].hypot(v[1]).max(1e-9);
        if 3.0 * half < 1.0 || water[a] - water[b] > 0.005 * long * size { return half }
        for side in [-1.0, 1.0] {
            let (mut deep, own) = (false, water[i]);
            for far in 0..=(1.5 * wide).min(WIDEST / size) as i32 {
                let z = s.z([(at[i][0] - side * far as f64 * v[1] / long).round() as i32, (at[i][1] + side * far as f64 * v[0] / long).round() as i32]) as f64;
                if z > own - 0.5 { if deep { half = half.max(far as f64) } break }
                deep |= own - z >= DEEPER;
            }
        }
        half
    }).collect();
    // Every few of the cells become points, and all where its water falls unevenly.
    let (was, now) = (p.along(a..b + 1), lengths(&at));
    let (mut i, mut k, few, first) = (0, 1, (wide / 3.0).max(4.0 / size).max(1.0) as usize, out.x.len());
    out.add(p, a..a + 1);
    if a == 0 && cap == f64::MAX { out.z[first] = water[0] }
    while i < n - 1 {
        let mut j = (i + few).min(n - 1);
        while j > i + 1 && (i + 1..j).any(|m| (water[m] - water[i] - (water[j] - water[i]) * (m - i) as f64 / (j - i) as f64).abs() > 0.3) { j -= 1 }
        while k < b - a && was[k] * now[n - 1] < now[j] * was[b - a] { k += 1 }
        let (q, brim) = (p.q[a + k], { let mut h = half[i..=j].to_vec(); h.sort_by(f64::total_cmp); h[h.len() / 2] });
        out.push(at[j].map(|v| v / cells), water[j], if brim > 0.5 * wide { q.max((brim * size / 3.0).powi(2)) } else { q }, j == n - 1);
        *out.near.last_mut().unwrap() = (0.15 * size).max(0.7);
        i = j;
    }
    met
}

/// Where a stream crosses the edge of a patch in the bed that finer ground shows, and the level of its water there, no lower than what it comes to next. For
/// that water runs along its samples before and after, which both patches know, and so they find the same.
fn pinned(g: &mut Ground, w: &Web, c: &Crossing) -> Option<([f64; 2], f64)> {
    let (broad, raw) = (width(c.flow as f64), [c.x as f64, c.y as f64]);
    if c.level < -1.0 || !w.outs.iter().any(|o| o.0 == [c.x, c.y]) { return None }
    let (mut at, mut level, mut way) = (raw.map(|v| v * CELL), f64::MAX, Vec::new());
    for close in [false, true] {
        let (least, most) = if close { (15, 16) } else { (12, SEEN) };
        let deep = g.known(most, at.map(|v| (v / metres(most)) as i32));
        let fit = (deep + 1).min(most);
        if deep < least || close && broad > SLIGHT { break }
        if !close { way = w.around(c) }
        let none = Laid::default();
        let (mut s, path, _, last) = found(g, &none, Goal::default(), fit, broad, close, way);
        let far = |c: [i32; 2]| (c[0] as f64 * s.size - at[0]).powi(2) + (c[1] as f64 * s.size - at[1]).powi(2);
        let k = (0..path.len()).min_by(|&a, &b| far(path[a]).total_cmp(&far(path[b]))).unwrap();
        // Its water stands as high as what it must pass next.
        level = path[k..].iter().take((PIT / s.size) as usize).map(|&c| s.z(c) as f64).fold(f64::MIN, f64::max);
        at = path[k].map(|v| v as f64 * s.size);
        way = path.iter().map(|c| c.map(|v| v as f64 * s.size)).chain([last.map(|v| v * s.size)]).collect();
    }
    let at = at.map(|v| v / CELL);
    let (low, back) = w.next(c);
    let low = back.and_then(|c| pinned(g, w, c)).map_or(low, |p| p.1.max(low));
    (level < f64::MAX).then(|| (at, level.max(low)))
}

impl Laid<'_> {
    /// Lays a line into the beds that finer ground shows, once that is laid into which it runs.
    fn lay(&mut self, k: usize, p: &Points, drafts: &[Draft], g: &mut Ground, pools: &mut Pools) {
        let d = &drafts[k];
        let mut own = Points::default();
        own.add(p, d.first..d.last + 1);
        let mut to: Vec<usize> = (0..own.x.len()).collect();
        let mut into = d.main(drafts).map(|m| (m, self.made(m).to[d.into - drafts[m].first]));
        for close in [false, true] {
            let (least, most, n) = (if close { 15 } else { 12 }, if close { 16 } else { SEEN }, own.x.len());
            // Under the sea nobody knows the ground as well.
            let deep: Vec<u8> = (0..n).map(|i| {
                if own.z[i] < -1.0 { 11 } else { g.known(most, [own.x[i], own.y[i]].map(|v| (v * CELL / metres(most)) as i32)) }
            }).collect();
            if deep.iter().all(|&l| l < least) { break }
            let (mut new, mut moved, mut i) = (Points::default(), Vec::with_capacity(n), 0);
            while i < n {
                let mut b = i;
                while b + 1 < n && own.q[b + 1] > 0.0 && deep[b].max(deep[b + 1]) >= least { b += 1 }
                let first = new.x.len();
                let much = own.q[(i + 1).min(b)..=b].iter().copied().fold(0.0, f64::max);
                if b == i || close && width(much) > SLIGHT { new.add(&own, i..b + 1); moved.extend(first..new.x.len()); i = b + 1; continue }
                let ends = b == n - 1 && d.foot != Foot::Edge;
                // The nearest place in the bed that it runs into, unless that does not lie on finer ground.
                let main = into.filter(|&(m, j)| ends && self.made(m).p.near[j] < STRAY).map(|(m, _)| self.nearest(m, [own.x[b] * CELL, own.y[b] * CELL]));
                let pool = into.is_none() && if ends { d.foot == Foot::Ends } else { own.q.get(b + 1) == Some(&0.0) };
                let goal = Goal { ends, main, sea: ends && d.foot == Foot::Coast, pool };
                // What stands fast before it: where it came over the edge, or the last wide water.
                let cap = (0..=i).rev().find(|&j| if j == 0 { d.edge } else { own.q[j] == 0.0 }).map_or(f64::MAX, |j| own.z[j]);
                let level = (deep[i..=b].iter().max().unwrap() + 1).min(most);
                if let Some(m) = bedded(g, self, pools, &own, [i, b], level, close, goal, cap, &mut new) { let m = self.bed(m); into = Some((m.line, m.point)) }
                let (was, now) = (own.along(i..b + 1), new.along(first..new.x.len()));
                moved.extend(was.iter().map(|v| first + now.partition_point(|w| w * was[b - i] < v * now[now.len() - 1]).min(now.len() - 1)));
                i = b + 1;
            }
            for t in &mut to { *t = moved[*t] }
            own = new;
        }
        // Nor does it stand lower before than after.
        for i in (1..own.x.len()).rev() { if own.z[i - 1] < own.z[i] && !(i == 1 && d.edge) { own.z[i - 1] = own.z[i] } }
        self.add(k, Made { p: own, to, into });
    }
}
/// Lays all lines that run over finer ground into their beds, near each other the greatest first, and none before what it runs into. Those longer than 12 km
/// come first, then side by side the others tile by tile of level 11, by where they end or what they run into does.
fn beds(p: Points, drafts: &mut [Draft], g: &mut Ground, pools: &mut Pools) -> Points {
    let mut last = [-1; 2];
    if !(0..p.x.len()).any(|i| { let own = [p.x[i], p.y[i]].map(|v| v as i32 >> 7); own != last && { last = own; g.there(12, own) } }) { return p }
    let (mains, mut place): (Vec<Option<usize>>, Vec<[i32; 2]>) = (drafts.iter().map(|d| d.main(drafts)).collect(), Vec::with_capacity(drafts.len()));
    let mut rank: Vec<(bool, f64)> = drafts.iter().map(|d| {
        (p.along(d.first..d.last + 1).last().unwrap() * CELL > 12_000.0, p.q[d.first..=d.last].iter().copied().fold(0.0, f64::max))
    }).collect();
    for (k, m) in mains.iter().enumerate().rev() { if let Some(m) = *m { rank[m] = (rank[m].0 | rank[k].0, rank[m].1.max(rank[k].1)) } }
    for (k, d) in drafts.iter().enumerate() {
        place.push(match mains[k] { _ if rank[k].0 => [-1; 2], Some(m) if !rank[m].0 => place[m], _ => [p.y[d.last], p.x[d.last]].map(|v| v as i32 >> 8) })
    }
    let mut order: Vec<usize> = (0..drafts.len()).collect();
    order.sort_by(|&a, &b| place[a].cmp(&place[b]).then(rank[b].1.total_cmp(&rank[a].1)));
    let (long, short) = order.split_at(order.partition_point(|&k| rank[k].0));
    let (mut first, tiles): (Laid, Vec<&[usize]>) = (Laid::default(), short.chunk_by(|&a, &b| place[a] == place[b]).collect());
    for &k in long { first.lay(k, &p, drafts, g, pools) }
    let (e, fine, base, all) = (g.e, g.fine, g.base, &*drafts);
    let rest = par::map(tiles.len(), |t| {
        let (mut own, mut g, mut pools) = (Laid { before: Some(&first), ..Laid::default() }, Ground::new(e, fine, base), Pools::default());
        for &k in tiles[t] { own.lay(k, &p, all, &mut g, &mut pools) }
        own.made
    });
    let mut made = first.made;
    made.extend(rest.into_iter().flatten());
    let mut out = Points::default();
    for (k, d) in drafts.iter_mut().enumerate() { let own = &made[&k].p; d.first = out.x.len(); out.add(own, 0..own.x.len()); d.last = out.x.len() - 1 }
    for k in 0..drafts.len() { drafts[k].into = made[&k].into.map_or(usize::MAX, |(m, i)| { out.stop[drafts[m].first + i] = true; drafts[m].first + i }) }
    out
}

/// Metres to a segment at most.
const LONG: f64 = 400.0;

/// Turns the points of all lines into as few vertices as tell them well: a curve through these strays little from what it stands for, across and up.
fn strung(p: &Points, drafts: &[Draft], t: &Steps, out: &mut Lines) {
    let (mut number, mut best) = (vec![(NONE, 0u32); p.x.len()], Best::default());
    for d in drafts {
        // Only what is seen counts, and what lies between.
        let Some(l) = (d.first + 1..=d.last).rev().find(|&i| p.q[i] > 0.0) else { continue };
        let f = (d.first + 1..=l).find(|&i| p.q[i] > 0.0).unwrap() - 1;
        let (first, line) = (out.places.len() as u32, out.lines.len() as u32);
        let place = |i: usize| [p.x[i], p.y[i]].map(|v| (v * CELL).round() as i32);
        // The level of the water beside a place, near one of its points.
        let level = |i: usize, at: [i32; 2]| {
            let to = at.map(|v| v as f64 / CELL);
            let beside = |a: usize, c: usize| {
                let v = [p.x[c] - p.x[a], p.y[c] - p.y[a]];
                let t = ((to[0] - p.x[a]) * v[0] + (to[1] - p.y[a]) * v[1]) / (v[0] * v[0] + v[1] * v[1]).max(1e-9);
                p.z[a] + (p.z[c] - p.z[a]) * t.clamp(0.0, 1.0)
            };
            let z = if i > d.first && i < d.last { beside(i - 1, i) + beside(i, i + 1) - p.z[i] } else { p.z[i] };
            z / RISE as f64
        };
        let (foot, mut at, mut z) = match d.foot {
            _ if l == d.last && d.into != usize::MAX && number[d.into].0 != NONE => {
                let (line, vertex) = number[d.into];
                let k = (out.lines[line as usize].first + vertex) as usize;
                (Foot::Joins { line, vertex }, out.places[k], out.levels[k])
            }
            foot => { let at = place(l); (if l == d.last && d.into == usize::MAX { foot } else { Foot::Ends }, at, level(l, at).round() as i32) }
        };
        let mut add = |i: usize, at: [i32; 2], z: i32, step: Step, out: &mut Lines| {
            number[i] = (line, out.places.len() as u32 - first);
            out.places.push(at);
            out.levels.push(z);
            out.steps.push(step)
        };
        add(l, at, z, Step::default(), out);
        best.choose(p, f, l);
        // Where it comes over an edge its level is given, and nothing below may stand higher.
        let most = if d.edge && f == d.first { level(f, place(f)).round() as i32 } else { i32::MAX };
        let mut c = l;
        while c > f {
            let (a, seen) = (best.from[c - f] as usize + f, p.q[c] > 0.0);
            let to = place(a);
            let flow = if seen { let q = p.q[a + 1..=c].iter().sum::<f64>() / (c - a) as f64; (DOUBLE * (q / LEAST).log2()).round().clamp(0.0, UNSEEN as f64 - 1.0) as u8 } else {
                UNSEEN
            };
            let v = [to[0] - at[0], to[1] - at[1]].map(f64::from);
            // The edge of a patch must be met as it is.
            let step = if a == f && d.edge && f == d.first || !seen || v[0].hypot(v[1]) > 1.1 * t.longs[t.longs.len() - 1] as f64 {
                let (step, from, low) = (Step { long: EXACT as u8, way: 0, rise: 0, flow }, at, z);
                (at, z) = (to, level(a, to).round() as i32);
                // Such a step holds two kilometres at most.
                let many = (to[0] - from[0]).abs().max((to[1] - from[1]).abs()) / 2000 + 1;
                for k in 1..many {
                    out.places.push(std::array::from_fn(|q| from[q] + (to[q] - from[q]) * k / many));
                    out.levels.push(low + (z - low) * k / many);
                    out.steps.push(step)
                }
                step
            } else {
                let (long, way) = (Steps::nearest(&t.longs, v[0].hypot(v[1])), (v[1].atan2(v[0]) / (2.0 * PI) * WAYS as f64).round().rem_euclid(WAYS as f64) as usize % WAYS);
                at = t.after(at, long, way);
                let mut rise = Steps::nearest(&t.rises, (level(a, at) - z as f64).max(0.0));
                // Nor may it where others join, wherever along the line that vertex came to lie.
                let most = if p.stop[a] { most.min(level(a, to).round() as i32) } else { most };
                while t.rises[rise] > 0 && z + t.rises[rise] > most { rise -= 1 }
                z += t.rises[rise];
                Step { long: long as u8, way: way as u8, rise: rise as u8, flow }
            };
            add(a, at, z, step, out);
            c = a;
        }
        // One that goes out just where it came in is a loop beside the river, which runs on without it.
        let edge = d.edge && f == d.first;
        let apart = edge && foot == Foot::Edge && out.places[first as usize] == out.places[out.places.len() - 1];
        out.lines.push(Line { first, count: out.places.len() as u32 - first, edge: edge && !apart, foot: if apart { Foot::Ends } else { foot } });
    }
}

/// Which points of a line become its vertices: those for which the bits of all segments, and how far the curves through them stray from the points between, cost the
/// least together.
#[derive(Default)]
struct Best { from: Vec<u32>, cost: Vec<f64>, far: Vec<f64>, way: [Vec<f64>; 2], wide: Vec<f64>, at: [Vec<f64>; 3] }
impl Best {
    fn choose(&mut self, p: &Points, f: usize, l: usize) {
        let n = l - f + 1;
        let (x, y, z, q, near) = (&p.x[f..=l], &p.y[f..=l], &p.z[f..=l], &p.q[f..=l], &p.near[f..=l]);
        self.far.clear();
        self.far.push(0.0);
        for i in 1..n { let d = ((x[i] - x[i - 1]).powi(2) + (y[i] - y[i - 1]).powi(2)).sqrt(); self.far.push(self.far[i - 1] + d) }
        for w in &mut self.way { w.clear() }
        for i in 0..n {
            let (a, c) = (i.max(1) - 1, (i + 1).min(n - 1));
            let v = [x[c] - x[a], y[c] - y[a]];
            let d = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-9);
            for (w, v) in self.way.iter_mut().zip(v) { w.push(v / d) }
        }
        self.wide.clear();
        self.wide.extend((0..n).map(|k| if k > 0 && k + 1 < n { self.far[k + 1] - self.far[k - 1] } else { 0.0 }));
        // Eight points are gone over at once, though some of them may not be asked for.
        for (own, a) in self.at.iter_mut().zip([x, y, z]) { own.clear(); own.extend_from_slice(a) }
        for a in self.at.iter_mut().chain(&mut self.way).chain([&mut self.far, &mut self.wide]) { a.resize(n + MOST.next_multiple_of(8), 0.0) }
        self.cost.clear();
        self.cost.resize(n, 0.0);
        self.from.clear();
        self.from.resize(n, 0);
        let mut stop = 0;
        for i in 1..n {
            let mut best = (f64::MAX, 0);
            let seen = q[i] > 0.0;
            for j in (stop.max(i.saturating_sub(if seen { MOST } else { n }))..i).rev() {
                let v = [x[i] - x[j], y[i] - y[j]];
                let chord = (v[0] * v[0] + v[1] * v[1]).sqrt();
                if seen && chord > LONG / CELL && j + 1 < i { break }
                let mut stray = 0.0;
                if seen {
                    let ([u, w], all) = ([j, i].map(|k| [self.way[0][k], self.way[1][k]]), self.far[i] - self.far[j]);
                    let wide = (CELL / (near[i] + BROAD * width(q[i]))).powi(2);
                    let steep = (z[j] - z[i]).abs() / (chord * CELL).max(1.0);
                    let even = 1.0 / (EVEN * (near[i] / STRAY).sqrt() + 2.0 * near[i] * steep).powi(2);
                    // All parts at once, and then their sum in the order of the points.
                    let mut parts = [0.0; MOST.next_multiple_of(8)];
                    let (from, [xj, yj, zj], [xi, yi, zi]) = (self.far[j], [x[j], y[j], z[j]], [x[i], y[i], z[i]]);
                    for (at, parts) in (j + 1..i).step_by(8).zip(parts.as_chunks_mut::<8>().0) {
                        let some = |a: &[f64]| -> [f64; 8] { *a[at..].first_chunk().unwrap() };
                        let (x, y, z, far, along, up, more) = (some(&self.at[0]), some(&self.at[1]), some(&self.at[2]), some(&self.far), some(&self.way[0]), some(&self.way[1]), some(&self.wide));
                        for k in 0..8 {
                            let t = (far[k] - from) / all;
                            let (t2, t3) = (t * t, t * t * t);
                            let h = [2.0 * t3 - 3.0 * t2 + 1.0, chord * (t3 - 2.0 * t2 + t), 3.0 * t2 - 2.0 * t3, chord * (t3 - t2)];
                            let off = [h[0] * xj + h[2] * xi + h[1] * u[0] + h[3] * w[0] - x[k], h[0] * yj + h[2] * yi + h[1] * u[1] + h[3] * w[1] - y[k]];
                            let side = off[0] * up[k] - off[1] * along[k];
                            let rise = zj + (zi - zj) * t - z[k];
                            parts[k] = (side * side * wide + rise * rise * even) * 0.5 * more[k]
                        }
                    }
                    for part in &parts[..i - j - 1] { stray += part }
                }
                let cost = self.cost[j] + SEGMENT + stray;
                if cost < best.0 { best = (cost, j as u32) }
                // Longer ones would stray even farther.
                if stray > HOPELESS { break }
            }
            (self.cost[i], self.from[i]) = best;
            // Where it must have a vertex nothing passes over.
            if p.stop[f + i] || i + 1 < n && (q[i + 1] > 0.0) != seen { stop = i }
        }
    }
}
/// Points to a segment at most.
const MOST: usize = 10;

/// What counts as much as a bit would: metres that a curve strays from its samples along one of them, besides a share of the width of the river, and that its water
/// stands off, more where it falls steeply, for there the radar errs by more; and what a segment costs.
const STRAY: f64 = 6.0;
const BROAD: f64 = 0.05;
const EVEN: f64 = 0.4;
const SEGMENT: f64 = 8.0;
/// So many bits astray are more than any longer segment saves.
const HOPELESS: f64 = 4.0 * SEGMENT;

// Records.

/// Metres from a tile within which a stream counts there: as far as anything looks beyond its edge, and as far as the banks of the stream reach.
fn reach(flow: f32) -> i32 { let half = 0.5 * width(flow as f64); (if half <= 0.5 * WINDING { 400.0 } else { 550.0 + 1.7 * half }) as i32 }
const TILE: i32 = (N as f64 * CELL) as i32 / SIDE as i32;
/// Metres from a coast within which it is told how far it is.
const COAST: f64 = 65_000.0;
impl Lines {
    /// Metres of the step up to a vertex.
    fn long(&self, i: usize, t: &Steps) -> f64 {
        if self.steps[i].long as usize == EXACT { let (a, b) = (self.places[i], self.places[i - 1]); ((a[0] - b[0]) as f64).hypot((a[1] - b[1]) as f64) } else {
            t.longs[self.steps[i].long as usize] as f64
        }
    }
}

/// What is told of a line that comes near a tile: the lines of which patch and which of them, and from which vertex up to which.
#[derive(Clone, Copy)]
struct Part { slot: u8, line: u32, from: u32, to: u32 }

/// A number and its context, or with `RAW` how many bits it has, and with `ASIDE` that they are those of a way.
type Symbol = (u16, u32);
const RAW: u16 = 1 << 15;
const ASIDE: u16 = 1 << 14;

/// What is told of those tiles of the patch in the middle of nine that are `due`, by a bit for each.
pub fn told(near: &[Option<&Lines>; 9], x: i32, y: i32, t: &Steps, due: u64) -> Vec<Vec<Symbol>> {
    let side = N as i32 * CELL as i32;
    let corner = [x * side, y * side];
    // Lines that come over an edge, by the place, and how far it is from the lower end of each to its coast.
    let mut tops: HashMap<[i32; 2], (u8, u32)> = HashMap::new();
    for (s, l) in near.iter().enumerate() {
        for (k, n) in l.iter().flat_map(|l| &l.lines).enumerate() {
            if n.edge { tops.insert(l.unwrap().places[(n.first + n.count - 1) as usize], (s as u8, k as u32)); }
        }
    }
    let shore = |mut s: usize, mut k: u32| -> Option<f64> {
        let mut far = 0.0;
        loop {
            let l = near[s].unwrap();
            let n = l.lines[k as usize];
            match n.foot { Foot::Coast => return Some(far), Foot::Edge if far < COAST => {} _ => return None }
            let &(next, line) = tops.get(&l.places[n.first as usize])?;
            let (l, n) = (near[next as usize].unwrap(), near[next as usize].unwrap().lines[line as usize]);
            far += (n.first + 1..n.first + n.count).map(|i| l.long(i as usize, t)).sum::<f64>();
            (s, k) = (next as usize, line);
        }
    };
    let mut parts: Vec<Vec<Part>> = vec![Vec::new(); SIDE * SIDE];
    let reach: Vec<i32> = t.flows.iter().map(|&q| reach(q)).collect();
    for (slot, l) in near.iter().enumerate() {
        let Some(l) = l else { continue };
        for (line, n) in l.lines.iter().enumerate() { for i in 1..n.count {
            let k = (n.first + i) as usize;
            if l.steps[k].flow == UNSEEN { continue }
            let (a, b, far) = (l.places[k - 1], l.places[k], reach[l.steps[k].flow as usize]);
            let [across, up]: [_; 2] = std::array::from_fn(|q| {
                let (low, high) = (a[q].min(b[q]) - far - corner[q], a[q].max(b[q]) + far - corner[q]);
                (low.div_euclid(TILE).max(0), high.div_euclid(TILE).min(SIDE as i32 - 1))
            });
            for r in up.0..=up.1 { for c in across.0..=across.1 {
                let p = &mut parts[r as usize * SIDE + c as usize];
                match p.last_mut() {
                    Some(p) if (p.slot, p.line, p.to) == (slot as u8, line as u32, i - 1) => p.to = i,
                    _ => p.push(Part { slot: slot as u8, line: line as u32, from: i - 1, to: i })
                }
            } }
        } }
    }
    parts.iter().enumerate().map(|(k, parts)| if parts.is_empty() || due >> k & 1 == 0 { Vec::new() } else {
        tile(near, parts, [corner[0] + (k % SIDE) as i32 * TILE, corner[1] + (k / SIDE) as i32 * TILE], &tops, &shore, t)
    }).collect()
}

fn tile(near: &[Option<&Lines>; 9], parts: &[Part], corner: [i32; 2], tops: &HashMap<[i32; 2], (u8, u32)>, shore: &impl Fn(usize, u32) -> Option<f64>, t: &Steps) -> Vec<Symbol> {
    let find = |slot: u8, line: u32, vertex: u32| {
        let k = parts.partition_point(|p| (p.slot, p.line, p.from) <= (slot, line, vertex));
        (1..=2.min(k)).map(|q| k - q).find(|&k| { let p = parts[k]; (p.slot, p.line) == (slot, line) && p.from <= vertex && p.to >= vertex })
    };
    let lines = |p: Part| { let l = near[p.slot as usize].unwrap(); (l, l.lines[p.line as usize]) };
    // What each runs into, at which vertex, or which it carries on.
    let mut into: Vec<Option<(usize, u32)>> = vec![None; parts.len()];
    let mut above: Vec<Option<usize>> = vec![None; parts.len()];
    let mut below = vec![false; parts.len()];
    for (k, &p) in parts.iter().enumerate() {
        let (l, n) = lines(p);
        if p.from > 0 { continue }
        match n.foot {
            Foot::Joins { line, vertex } => into[k] = find(p.slot, line, vertex).map(|m| (m, vertex)),
            Foot::Edge => if let Some(&(s, line)) = tops.get(&l.places[n.first as usize]) {
                let top = near[s as usize].unwrap().lines[line as usize].count - 1;
                if let Some(m) = find(s, line, top) { above[m] = Some(k); below[k] = true }
            },
            _ => {}
        }
    }
    // What joins another one where that ends itself joins what that runs into.
    for k in 0..parts.len() { while let Some((m, vertex)) = into[k] { match into[m] { Some(next) if vertex == parts[m].from => into[k] = Some(next), _ => break } } }
    let mut met: Vec<Vec<(u32, usize)>> = vec![Vec::new(); parts.len()];
    for (k, i) in into.iter().enumerate() { if let Some((m, vertex)) = *i { met[m].push((vertex, k)) } }
    let feet: Vec<usize> = (0..parts.len()).filter(|&k| into[k].is_none() && !below[k]).collect();
    // The most water in each with all that hangs on it.
    let mut order = feet.clone();
    let mut i = 0;
    while i < order.len() { let k = order[i]; order.extend(met[k].iter().map(|j| j.1)); order.extend(above[k]); i += 1 }
    let mut most = vec![0usize; parts.len()];
    for &k in order.iter().rev() {
        let (l, n) = lines(parts[k]);
        let own = (parts[k].from + 1..=parts[k].to).map(|i| class(l.steps[(n.first + i) as usize].flow as usize));
        most[k] = own.chain(met[k].iter().map(|j| most[j.1])).chain(above[k].map(|a| most[a])).max().unwrap()
    }

    let mut out: Vec<Symbol> = Vec::new();
    let mut waiting: [Vec<(usize, usize, usize)>; CLASSES] = Default::default();
    // Tells a line from its foot up, just as `climb` reads it.
    let climb = |k: usize, joined: Option<(usize, usize)>, waiting: &mut [Vec<(usize, usize, usize)>; CLASSES], out: &mut Vec<Symbol>| {
        use context::*;
        let mut k = k;
        let (l, n) = lines(parts[k]);
        let (mut flow, mut way) = joined.map_or((l.steps[(n.first + parts[k].from + 1) as usize].flow as usize, 0), |(flow, way)| (flow, way));
        let (mut last, mut slope, mut known, mut first, mut arrives) = (FIRST, -1.0f32, joined.is_some(), true, 0);
        let mut vertex = parts[k].from;
        loop {
            // All that joins here, also where a line goes on in the next patch.
            let mut here: Vec<usize> = if first && joined.is_some() { Vec::new() } else { met[k].iter().filter(|j| j.0 == vertex).map(|j| j.1).collect() };
            let next = if vertex < parts[k].to { Some((k, vertex + 1)) } else {
                above[k].map(|a| { here.extend(met[a].iter().filter(|j| j.0 == 0).map(|j| j.1)); (a, 1) })
            };
            // What happens where the last step ends was told with that.
            if first { if joined.is_none() { out.push((FOOT as u16, here.len() as u32)) } } else {
                let (many, ends) = (here.len() as u32, next.is_none() as u32);
                out[arrives].1 |= match (many, ends) { (0, 0) => 0, (0, 1) => rivers::ENDS, (1, 0) => rivers::JOINED, _ => rivers::MANY };
                if out[arrives].1 & 3 == rivers::MANY { out.insert(arrives + 2, (FOOT as u16, 2 * many + ends)) }
            }
            let mut left = flow;
            for &j in &here {
                let (l, n) = lines(parts[j]);
                let own = l.steps[(n.first + parts[j].from + 1) as usize].flow as usize;
                let less = (flow + OVER).saturating_sub(own);
                let own = flow + OVER - less;
                out.push((joins(flow) as u16, less as u32));
                out.push(((MORE + class(own)) as u16, most[j].saturating_sub(class(own)) as u32));
                waiting[most[j].max(class(own))].push((j, own, way));
                left = t.without(left, own);
            }
            let Some((on, up)) = next else { return };
            (k, vertex) = (on, up);
            let (l, n) = lines(parts[k]);
            let i = (n.first + vertex) as usize;
            let s = l.steps[i];
            // The longest come first.
            let short = if s.long as usize == EXACT { EXACT } else { t.longs.len() - 1 - s.long as usize };
            out.push((step(flow, !here.is_empty(), first) as u16, if first { 0 } else { 4 * zigzag(left as i32 - s.flow as i32) }));
            out.push((context::long(last, flow) as u16, short as u32));
            arrives = out.len() - 2;
            // On its first step a line has as much as was told where it joins.
            (flow, first) = (if first { flow } else { s.flow as usize }, false);
            if s.long as usize == EXACT {
                for q in 0..2 { out.push((RAW | rivers::FULL as u16, (l.places[i][q] - l.places[i - 1][q] + (1 << rivers::FULL - 1)) as u32)) }
                out.push((RAW | rivers::RISEN as u16, (l.levels[i] - l.levels[i - 1] + (1 << rivers::RISEN - 1)) as u32));
                (last, slope, known) = (FIRST, -1.0, false);
            } else {
                let long = s.long as usize;
                if known {
                    let half = WAYS as i32 / 2;
                    out.push((turn(long, last == FIRST) as u16, zigzag((s.way as i32 - way as i32 + 3 * half).rem_euclid(WAYS as i32) - half)))
                } else {
                    out.push((RAW | ASIDE | WAYS.trailing_zeros() as u16, s.way as u32))
                }
                out.push((context::rise(slope * t.longs[long] as f32, long) as u16, rivers::told_rise(s.rise as usize)));
                (way, last, slope, known) = (s.way as usize, long, t.rises[s.rise as usize].max(0) as f32 / t.longs[long] as f32, true);
            }
        }
    };
    for c in (0..CLASSES).rev() {
        let own: Vec<usize> = feet.iter().copied().filter(|&k| most[k] == c).collect();
        out.push(((context::ROOTS + c) as u16, own.len() as u32));
        for k in own {
            let p = parts[k];
            let (l, n) = lines(p);
            let i = (n.first + p.from) as usize;
            for q in 0..2 { out.push((RAW | rivers::PLACE as u16, (l.places[i][q] - corner[q] + rivers::BEFORE) as u32)) }
            out.push((RAW | rivers::HEIGHT as u16, (l.levels[i] + rivers::DEPTH) as u32));
            out.push((RAW | rivers::FLOW as u16, l.steps[i + 1].flow as u32));
            let sea = shore(p.slot as usize, p.line).map(|far| far + (n.first as usize + 1..=i).map(|i| l.long(i, t)).sum::<f64>()).filter(|&far| far < COAST);
            out.push((context::COAST as u16, match sea { None => 0, Some(0.0) => 1, _ => 2 }));
            if let Some(far) = sea.filter(|&f| f > 0.0) { out.push((RAW | rivers::SHORE as u16, far.round() as u32)) }
            climb(k, None, &mut waiting, &mut out);
        }
        let mut q = 0;
        while q < waiting[c].len() { let (k, flow, way) = waiting[c][q]; climb(k, Some((flow, way)), &mut waiting, &mut out); q += 1 }
    }
    out
}

/// How often each token stands in each context.
pub fn count(symbols: &[Symbol], counts: &mut Counts) {
    counts.resize(context::ALL, [0; KINDS]);
    for &(c, u) in symbols { if c & RAW == 0 { counts[c as usize][token(u).0 as usize] += 1 } }
}

/// The record of a patch from what is told of those of its tiles that are `due`, and from what it had before of the others.
pub fn record(told: &[Vec<Symbol>], tables: &Tables, due: u64, before: &[u8]) -> Vec<u8> {
    let start: Vec<Vec<u32>> = tables.freq.iter().map(|f| f.iter().scan(0, |at, &f| { let own = *at; *at += f as u32; Some(own) }).collect()).collect();
    let mut at = 2 * told.len();
    let parts: Vec<Vec<u8>> = told.iter().enumerate().map(|(k, symbols)| {
        let old = if before.is_empty() { 0 } else { u16::from_le_bytes([before[2 * k], before[2 * k + 1]]) as usize };
        at += old;
        if due >> k & 1 == 0 { return before[..at.min(before.len())][at.min(before.len()) - old..].to_vec() }
        if symbols.is_empty() { return Vec::new() }
        let (mut x, mut words) = ([1u32 << 16; rivers::LANES], Vec::<u16>::new());
        // The last number first, each by the state that will read it.
        let raw = |x: &mut u32, words: &mut Vec<u16>, v: u32, bits: u32| {
            let mut one = |v: u32, bits: u32| { if bits > 0 { if *x >> (32 - bits) != 0 { words.push(*x as u16); *x >>= 16 } *x = *x << bits | v } };
            if bits > 16 { one(v >> 16, bits - 16); one(v & 0xFFFF, 16) } else { one(v, bits) }
        };
        for &(c, u) in symbols.iter().rev() {
            if c & RAW != 0 { raw(&mut x[if c & ASIDE != 0 { rivers::WAY } else { 0 }], &mut words, u, (c & 63) as u32); continue }
            let (x, table) = (&mut x[context::lane(c as usize)], tables.map[c as usize] as usize);
            let (mut k, mut bits) = token(u);
            if tables.freq[table][k as usize] == 0 { (k, bits) = (KINDS as u32 - 1, rivers::WHOLE) }
            if bits > 0 { raw(x, &mut words, u & (1 << bits) - 1, bits) }
            let f = tables.freq[table][k as usize] as u32;
            if *x >= f << 32 - BITS { words.push(*x as u16); *x >>= 16 }
            *x = ((*x / f) << BITS) + *x % f + start[table][k as usize];
        }
        x.into_iter().flat_map(u32::to_le_bytes).chain(words.iter().rev().flat_map(|w| w.to_le_bytes())).collect()
    }).collect();
    if parts.iter().all(|p| p.is_empty()) { return Vec::new() }
    let mut out: Vec<u8> = parts.iter().flat_map(|p| u16::try_from(p.len()).expect("a tile with too many streams").to_le_bytes()).collect();
    for p in parts { out.extend(p) }
    out
}

// All of them.

/// What others need to know of the lines of a patch: a number that tells whether they are what they were, and whether one that comes over an edge ends at the
/// coast; its great rivers by pixels of the climate; and where the water of what comes over its edges ends, by the samples from which that comes.
#[derive(Clone, Default)] struct Drawn { all: u64, coast: bool, great: Vec<(u32, Great)>, ends: Vec<([i32; 2], End)> }

/// Levels of great rivers are told in so many parts of a metre, and their flows to so many bits less than they have.
const PARTS: f32 = 64.0;
const LESS: u32 = 11;
fn steps(level: f32) -> i32 { (level * PARTS).round() as i32 }
impl Drawn {
    fn of(k: usize, l: &mut Lines) -> Drawn {
        let pair = |a: i32, b: i32| (a as u64) << 32 | b as u32 as u64;
        let vertices = l.places.iter().zip(&l.levels).zip(&l.steps).fold(l.lines.len() as u64, |h, ((p, &z), s)| {
            mix(mix(h ^ pair(p[0], p[1])) ^ pair(z, i32::from_le_bytes([s.long, s.way, s.rise, s.flow])))
        });
        let all = l.lines.iter().fold(vertices, |h, n| {
            let foot = match n.foot { Foot::Joins { line, vertex } => pair(line as i32, vertex as i32), Foot::Edge => !0, Foot::Coast => !1, Foot::Ends => !2 };
            mix(mix(h ^ pair(n.first as i32, n.count as i32 * 2 + n.edge as i32)) ^ foot)
        });
        let ((x, y), n) = (place(k), N as i32);
        let told = |e: End| match e { End::Dry(z) => End::Dry(steps(z) as f32 / PARTS), e => e };
        // Those that no line of the patch meets are left out.
        let great = std::mem::take(&mut l.great).into_iter().enumerate().filter(|g| g.1.count > 0.0).map(|(p, g)| (p as u32, Great {
            flow: f32::from_bits(g.flow.to_bits() + (1 << LESS >> 1) >> LESS << LESS), sum: steps(g.sum / g.count) as f32 / PARTS * g.count, count: g.count,
            low: steps(g.low) as f32 / PARTS, end: told(g.end)
        })).collect();
        let mut ends: Vec<([i32; 2], End)> = std::mem::take(&mut l.ends).into_iter().map(|(at, e)| ([at[0] - x * n, at[1] - y * n], told(e))).collect();
        ends.sort_unstable_by_key(|e| e.0);
        for e in &mut ends { e.0 = [e.0[0] + x * n, e.0[1] + y * n] }
        Drawn { all: if l.lines.is_empty() { 0 } else { all }, coast: l.lines.iter().any(|n| n.edge && n.foot == Foot::Coast), great, ends }
    }
}
/// The bits in which levels are told, one less another.
const HEIGHTS: [u32; 2] = [12, 14];
/// The record of a block from what is known of its patches, and back.
fn kept(b: usize, own: &[Option<&Drawn>]) -> Vec<u8> {
    let (mut c, n) = (Columns::default(), N as i32);
    let corners: Vec<[i32; 2]> = sums::patches(b).map(|k| { let (x, y) = place(k); [x * n, y * n] }).collect();
    let some = || own.iter().zip(&corners).filter_map(|(o, c)| Some(((*o)?, c)));
    c.add(own.iter().map(|o| o.map_or(0, |o| 1 + o.great.len() as u32)));
    c.add(some().map(|o| 2 * o.0.ends.len() as u32 + o.0.coast as u32));
    c.long(&some().map(|o| o.0.all).collect::<Vec<_>>(), &[16; 4]);
    let great: Vec<(u32, Great)> = some().flat_map(|o| &o.0.great).copied().collect();
    c.add(great.iter().scan(0, |last, g| { let d = (g.0 + 256 - *last) % 256; *last = g.0; Some(d) }));
    c.long(&great.iter().map(|g| (g.1.flow.to_bits() >> LESS) as u64).collect::<Vec<_>>(), &[12, 9]);
    c.add(great.iter().map(|g| g.1.count as u32));
    let mean = |g: &Great| steps(g.sum / g.count);
    c.long(&great.iter().scan(0, |last, g| { let d = mean(&g.1) - *last; *last = mean(&g.1); Some(zigzag(d) as u64) }).collect::<Vec<_>>(), &HEIGHTS);
    c.long(&great.iter().map(|g| zigzag(steps(g.1.low) - mean(&g.1)) as u64).collect::<Vec<_>>(), &HEIGHTS);
    // Where water ends, of both one after the other.
    for q in 0..2 { c.add(some().flat_map(|(o, c)| o.ends.iter().map(move |e| (e.0[q] - c[q] + 1) as u32))) }
    let first = some().flat_map(|(o, c)| o.great.iter().map(move |g| (g.1.end, c)));
    let ends: Vec<(End, &[i32; 2])> = first.chain(some().flat_map(|(o, c)| o.ends.iter().map(move |e| (e.1, c)))).collect();
    c.add(ends.iter().map(|e| match e.0 { End::Water => 0, End::Dry(_) => 1, End::Out(_) => 2 }));
    c.long(&ends.iter().filter_map(|e| if let End::Dry(z) = e.0 { Some(zigzag(steps(z)) as u64) } else { None }).collect::<Vec<_>>(), &HEIGHTS);
    for q in 0..2 { c.add(ends.iter().filter_map(|e| if let End::Out(at) = e.0 { Some((at[q] - e.1[q]) as u32) } else { None })) }
    c.packed()
}
fn known(b: usize, record: &[u8]) -> Vec<(usize, Drawn)> {
    let (mut c, n) = (Read::new(record), N as i32);
    let (greats, many) = (c.next(), c.next());
    let (hashes, pixels, flows, counts) = (c.long(&[16; 4]), c.next(), c.long(&[12, 9]), c.next());
    let [means, lows] = [0; 2].map(|_| c.long(&HEIGHTS));
    let at = [c.next(), c.next()];
    let (mut kinds, mut dry) = (c.next().into_iter(), c.long(&HEIGHTS).into_iter());
    let mut outs = [c.next().into_iter(), c.next().into_iter()];
    let level = |u: u64| signed(u as u32);
    let mut end = |corner: [i32; 2]| match kinds.next().unwrap() {
        0 => End::Water,
        1 => End::Dry(level(dry.next().unwrap()) as f32 / PARTS),
        _ => End::Out(std::array::from_fn(|q| corner[q] + outs[q].next().unwrap() as i32))
    };
    let corners: Vec<(usize, [i32; 2])> = sums::patches(b).map(|k| { let (x, y) = place(k); (k, [x * n, y * n]) }).collect();
    let (mut g, mut m, mut pixel, mut mean) = (0, 0, 0, 0);
    let mut own: Vec<(usize, [i32; 2], Drawn)> = Vec::new();
    for (&(k, corner), &count) in corners.iter().zip(&greats).filter(|c| *c.1 > 0) {
        let great = (1..count).map(|_| {
            (pixel, mean) = ((pixel + pixels[g]) % 256, mean + level(means[g]));
            let much = counts[g] as f32;
            g += 1;
            let (flow, low) = (f32::from_bits((flows[g - 1] as u32) << LESS), (mean + level(lows[g - 1])) as f32 / PARTS);
            (pixel, Great { flow, sum: mean as f32 / PARTS * much, count: much, low, end: end(corner) })
        }).collect();
        own.push((k, corner, Drawn { all: hashes[own.len()], coast: many[own.len()] % 2 == 1, great, ends: Vec::new() }));
    }
    for (n, (_, corner, d)) in own.iter_mut().enumerate() {
        d.ends = (0..many[n] / 2).map(|_| { m += 1; (std::array::from_fn(|q| corner[q] + at[q][m - 1] as i32 - 1), end(*corner)) }).collect();
    }
    own.into_iter().map(|(k, _, d)| (k, d)).collect()
}

/// What is known of the lines of all patches, from before or anew, and those that are at hand. Patches whose lines are not what they were, those with a coast now or
/// before, and blocks in which something was drawn.
#[derive(Default)] struct All { known: HashMap<usize, Drawn>, held: HashMap<usize, Lines>, new: BTreeSet<usize>, coasts: BTreeSet<usize>, seen: BTreeSet<usize> }
impl All {
    fn keep(&mut self, drawn: Vec<(usize, Lines, Drawn)>) {
        for (k, l, now) in drawn {
            if self.known.get(&k).map_or(0, |o| o.all) != now.all { self.new.insert(k); }
            if now.coast { self.coasts.insert(k); }
            if now.great.is_empty() && now.all == 0 { self.known.remove(&k); } else { self.known.insert(k, now); }
            self.seen.insert(block(k));
            self.held.insert(k, l);
        }
    }
}

/// Rows of patches that are drawn at a time, patches whose lines tell the tables of the coder, and how many tables it has.
const ROWS: usize = 32;
const SOME: usize = 120;
const TABLES: usize = 32;

/// Draws the lines of the patches whose streams have changed and of those about them. Gives the records of patches on which or near which lines are not what they
/// were, by the low half of their numbers, and of new tables.
pub fn all(e: &Earth, found: &mut Waters, sums: &mut Sums, fine: Fine) -> Vec<(u64, Vec<u8>)> {
    let (t, bare) = (Steps::new(), sums.bare());
    let before = |k: u64| e.layers.tree.filter(|_| !bare).and_then(|t| t.get(STREAMS | k)).unwrap_or_default();
    let at = |x: i32, y: i32| (x >= 0 && y >= 0 && x < GRID as i32 && y < GRID as i32).then(|| key(x, y));
    let nine = |k: usize| -> [Option<usize>; 9] { let (x, y) = place(k); std::array::from_fn(|s| at(x + s as i32 % 3 - 1, y + s as i32 / 3 - 1)) };
    let empty = |found: &Waters, k: usize| found.traced(k).is_none_or(|t| t.first.is_empty());
    let draw = |found: &Waters, some: &[usize]| par::map_of(some, |&k| {
        if empty(found, k) { return (k, Lines::default(), Drawn::default()) }
        let ((x, y), nine) = (place(k), nine(k));
        let crossings = nine.map(|k| k.and_then(|k| found.crossings.get(&k)).map_or(&[][..], |c| c));
        let mut l = patch(&Near { x, y, traced: nine.map(|k| found.traced(k?)), crossings }, &t, e, fine);
        let own = Drawn::of(k, &mut l);
        (k, l, own)
    });
    let known = drawn(sums);
    let mut own = All { coasts: known.iter().filter(|o| o.1.coast).map(|o| *o.0).collect(), known, ..Default::default() };
    let due = ring(&found.changed);
    let mut out: Vec<(u64, Vec<u8>)> = Vec::new();
    let tables = if bare {
        let some: Vec<usize> = due.iter().copied().filter(|&k| !empty(found, k)).collect();
        let many = some.len().min(SOME);
        let drawn = draw(found, &(0..many).map(|q| some[q * some.len() / many]).collect::<Vec<_>>());
        // A context that these lack may still come up.
        let mut counts: Counts = vec![[0; KINDS]; context::ALL];
        for c in &mut counts { c[0] += 1 }
        for own in par::map_of(&drawn, |(k, l, _)| {
            let ((x, y), mut own) = (place(*k), Counts::new());
            for t in told(&std::array::from_fn(|s| (s == 4).then_some(l)), x, y, &t, !0) { count(&t, &mut own) }
            own
        }) { for (a, b) in counts.iter_mut().flatten().zip(own.iter().flatten()) { *a += b } }
        own.keep(drawn);
        let tables = Tables::sorted(&counts, TABLES);
        out.push((HEAD, tables.head()));
        tables
    } else { Tables::open(before(HEAD)).0 };
    // The tiles of a patch that lie at one of its neighbours.
    let near = |d: usize, k: usize| d == 1 || k == d / 2 * (SIDE - 1);
    let facing = |s: usize| (0..SIDE * SIDE).filter(|k| near(s % 3, k % SIDE) && near(s / 3, k / SIDE)).fold(0u64, |m, k| m | 1 << k);
    for row in (0..GRID).step_by(ROWS) {
        // The lines of the row after them as well, for they come near.
        let rows = |some: &BTreeSet<usize>, from: usize, to: usize| -> BTreeSet<usize> { some.range(from * GRID..to * GRID).copied().collect() };
        let mut some = rows(&due, row, row + ROWS + 1).into_iter().filter(|k| !own.held.contains_key(k)).collect::<Vec<_>>();
        // Those with most to draw first, so that none is waited for in the end.
        some.sort_by_key(|&k| Reverse(found.traced(k).map_or(0, |t| t.steps.len())));
        own.keep(draw(found, &some));
        let about = ring(&rows(&own.new, row.max(1) - 1, row + ROWS + 1));
        let near = rows(&about, row, row + ROWS);
        // Near a coast every tile tells how far that is, by the lines of all patches about it.
        let coastal: BTreeSet<usize> = near.iter().copied().filter(|&k| beside(k).any(|k| own.coasts.contains(&k))).collect();
        let lacks: BTreeSet<usize> = ring(&near).intersection(&about).copied().chain(ring(&coastal)).filter(|k| !own.held.contains_key(k)).collect();
        if !lacks.is_empty() {
            found.bring(&ring(&lacks));
            own.keep(draw(found, &lacks.into_iter().collect::<Vec<_>>()));
        }
        out.extend(par::map_of(&near.into_iter().collect::<Vec<_>>(), |&k| {
            let ((x, y), nine) = (place(k), nine(k));
            let changed = (0..9).filter(|&s| nine[s].is_some_and(|k| own.new.contains(&k)));
            let due = if own.new.contains(&k) || coastal.contains(&k) { !0 } else { changed.fold(0, |m, s| m | facing(s)) };
            (k as u64, record(&told(&nine.map(|k| own.held.get(&k?)), x, y, &t, due), &tables, due, before(k as u64)))
        }));
        own.held.retain(|k, _| k / GRID + 1 >= row + ROWS);
    }
    let known = own.known;
    for (b, record) in par::map_of(&own.seen.into_iter().collect::<Vec<_>>(), |&b| {
        let own: Vec<Option<&Drawn>> = sums::patches(b).map(|k| known.get(&k)).collect();
        (b, if own.iter().all(|o| o.is_none()) { Vec::new() } else { kept(b, &own) })
    }) { sums.put(Kind::Drawn, b, record) }
    out
}

/// What the sums tell of the lines of all patches.
fn drawn(sums: &Sums) -> HashMap<usize, Drawn> {
    par::map_of(&sums.blocks(Kind::Drawn), |&b| known(b, sums.get(Kind::Drawn, b).unwrap())).into_iter().flatten().collect()
}

/// Of each pixel of the climate the greatest river: its flow, the sum of its levels, how many these are, and the metres that it has left to
/// fall, a million more if it reaches the sea or a lake, one map after the other.
pub fn great(sums: &Sums) -> Vec<f32> {
    let known = drawn(sums);
    let ends: HashMap<[i32; 2], End, Quickly> = known.values().flat_map(|o| o.ends.iter().copied()).collect();
    let mut great = vec![0f32; 4 * MAP * MAP];
    for (k, own) in &known { for (p, g) in &own.great {
        let p = (k / GRID * MAP + k % GRID) * PIXELS + *p as usize / PIXELS * MAP + *p as usize % PIXELS;
        // Down from patch to patch.
        let (mut end, mut turns) = (g.end, 0);
        while let End::Out(at) = end { turns += 1; end = if turns < 1000 { ends.get(&at).copied().unwrap_or(End::Water) } else { End::Water } }
        let left = match end { End::Dry(z) => g.low - z, _ => g.low + 1e6 };
        for (k, v) in [g.flow, g.sum, g.count, left].into_iter().enumerate() { great[k * MAP * MAP + p] = v }
    } }
    great
}
