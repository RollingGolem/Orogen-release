//! Every stream of the Earth, as smooth lines. `earth/lines.rs` writes them, in a record for each patch with a part for each of its tiles of level 11.
//!
//! A part tells all lines on its tile and near it from their lower ends up: how many there are, those that carry the most first, then vertex by vertex how many others
//! join there, which follow once their turn comes, and the step to the next. So what joins needs neither place nor level of its own.
use super::{layers::{HEAD, Layers, STREAMS}, load};
use crate::catalog::{coder::{BITS, KINDS, Tables, signed}, layout::ROOT, math::m64};
use crate::worldgen::stream::{FAR, Stream};
use crate::worldgen::{spatial::Bounds, tile::Id};
use std::array::from_fn;
use std::io::{Error, Result};

/// The level that has a part for each tile, tiles of it to a side of a patch, and patches to a side of the sheet; and the coarsest level that shows the widest rivers.
pub const LEVEL: u8 = 11;
pub const SIDE: usize = 8;
const GRID: usize = 256;
pub const WIDEST: u8 = 7;
/// Metres to a unit of level.
pub const RISE: f32 = 0.05;
/// Shares of a circle in which directions are told, and flows to a doubling from the least.
pub const WAYS: usize = 128;
pub const DOUBLE: f64 = 8.0;
pub const LEAST: f64 = 0.02;
/// Stands for the length of a step that is told in full.
pub const EXACT: usize = 31;

/// By their numbers the lengths of steps in metres, how much higher the water stands after one, and the flows; and the ways east and north.
pub struct Steps { pub longs: Vec<i32>, pub rises: Vec<i32>, pub flows: Vec<f32>, pub ways: Vec<[f32; 2]>, by: Vec<[[i16; 2]; WAYS]> }
/// Rises are told from none on, and falls after the highest.
const FALLS: usize = 8;
#[inline(always)] fn risen(u: u32) -> usize { let k = u as usize + FALLS; if k < RISES { k } else { (k - RISES).min(FALLS - 1) } }
pub fn told_rise(k: usize) -> u32 { (if k >= FALLS { k - FALLS } else { k + RISES - FALLS }) as u32 }
const RISES: usize = 45;
impl Steps {
    pub fn new() -> Steps {
        let grown = |mut all: Vec<i32>, by: f64, most: f64| {
            while (all[all.len() - 1] as f64) < most { let last = all[all.len() - 1] as f64; all.push((last * by).round().max(last + 1.0) as i32) }
            all
        };
        let longs = grown(vec![2], 1.2, 380.0);
        let ways: Vec<[f64; 2]> = (0..WAYS).map(|k| { let (north, east) = m64::sin_cos(2.0 * std::f64::consts::PI * k as f64 / WAYS as f64); [east, north] }).collect();
        Steps {
            by: longs.iter().map(|&l| from_fn(|k| ways[k].map(|w| (l as f64 * w).round() as i16))).collect(),
            ways: ways.iter().map(|w| w.map(|w| w as f32)).collect(),
            rises: grown(vec![-64, -32, -16, -8, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8], 1.3, 12_000.0),
            flows: (0..256).map(|k| (LEAST * m64::exp2(k as f64 / DOUBLE)) as f32).collect(),
            longs,
        }
    }
    pub fn nearest(all: &[i32], v: f64) -> usize {
        let k = all.partition_point(|&a| (a as f64) < v).min(all.len() - 1);
        if k > 0 && v - all[k - 1] as f64 <= all[k] as f64 - v { k - 1 } else { k }
    }
    /// The place after a step.
    #[inline(always)]
    pub fn after(&self, at: [i32; 2], long: usize, way: usize) -> [i32; 2] { let d = self.by[long][way % WAYS]; [at[0] + d[0] as i32, at[1] + d[1] as i32] }
    /// What is left of a flow without another.
    pub fn without(&self, flow: usize, other: usize) -> usize {
        let q = (self.flows[flow] - self.flows[other]) as f64;
        if q <= LEAST { 0 } else { (DOUBLE * m64::log2(q / LEAST)).round() as usize }
    }
}

/// How coarse a tile still shows a stream with so much water: levels above `LEVEL`, none, or as many as there are.
#[inline(always)] pub fn class(flow: usize) -> usize { if flow < 84 { 0 } else { ((flow - 84) / 16 + 1).min(CLASSES - 1) } }
pub const CLASSES: usize = (LEVEL - WIDEST) as usize + 1;

/// The contexts of what is told, one kind after the other.
pub mod context {
    use super::*;
    /// How many lines are told by themselves, by their class; whether the coast of one is known; by how many classes one that joins has more water farther up; and how
    /// many others join at its foot.
    pub const ROOTS: usize = 0;
    pub const COAST: usize = ROOTS + CLASSES;
    pub const MORE: usize = COAST + 1;
    pub const FOOT: usize = MORE + CLASSES;
    /// How much less water one that joins has, by the flow of that which it joins.
    const JOINS: usize = FOOT + 1;
    /// How much less water comes from farther up, and what happens at the end of the step, by the flow and by whether anything joins at its beginning; and for the first.
    const STEP: usize = JOINS + 16;
    const LONG: usize = STEP + 3 * 32;
    const TURN: usize = LONG + 33 * 4;
    const RISE: usize = TURN + 33;
    pub const ALL: usize = RISE + 24 * 8;
    /// Stands for the step before the first.
    pub const FIRST: usize = 32;
    #[inline(always)] pub fn joins(flow: usize) -> usize { JOINS + (flow >> 4) }
    #[inline(always)] pub fn step(flow: usize, joint: bool, first: bool) -> usize { STEP + (flow >> 3) + if first { 64 } else { 32 * joint as usize } }
    #[inline(always)] pub fn long(last: usize, flow: usize) -> usize { LONG + 4 * last + (flow >> 5).min(3) }
    #[inline(always)] pub fn turn(long: usize, first: bool) -> usize { TURN + if first { 32 } else { long } }
    /// By how steeply the water stood on the last step, as so many units over the length of this one, in half octaves.
    #[inline(always)] pub fn rise(slope: f32, long: usize) -> usize {
        RISE + 8 * if slope < 0.0 { 0 } else { ((((slope + 1.0).to_bits() >> 22) as usize) - 253).min(23) } + (long.saturating_sub(9) >> 1).min(7)
    }
    /// Lengths, turns and rises each have a state of their own beside that of the rest, so that a processor reads the numbers of a step at once.
    #[inline(always)] pub fn lane(context: usize) -> usize { (context >= LONG) as usize + (context >= TURN) as usize + (context >= RISE) as usize }
}
pub const LANES: usize = 4;
/// The state that tells a way as it is.
pub const WAY: usize = 2;
/// What happens at the end of a step: nothing, the line ends, another one joins, or more than that. Then twice the number of those that join follows, and one more if
/// the line ends.
pub const ENDS: u32 = 1;
pub const JOINED: u32 = 2;
pub const MANY: u32 = 3;
/// Bits of the numbers that are told as they are: places from so many metres before the tile on, levels from that of the lowest ground on, flows, metres to the
/// coast, and both parts of a step that is told in full and its rise.
pub const PLACE: u32 = 15;
pub const BEFORE: i32 = 8192;
pub const HEIGHT: u32 = 18;
pub const DEPTH: i32 = 20_000;
pub const FLOW: u32 = 8;
pub const SHORE: u32 = 16;
pub const FULL: u32 = 12;
pub const RISEN: u32 = 16;

/// Numbers below this are tokens of their own. Two follow for each doubling, with plain bits, and the last one precedes any number.
const PLAIN: u32 = 32;
const ANY: u32 = KINDS as u32 - 1;
pub const WHOLE: u32 = 16;
/// The token of a number, and how many of its low bits follow.
pub fn token(u: u32) -> (u32, u32) {
    if u < PLAIN { return (u, 0) }
    let b = 31 - u.leading_zeros();
    let t = PLAIN + 2 * (b - 5) + (u >> (b - 1) & 1);
    if t < ANY { (t, b - 1) } else { (ANY, WHOLE) }
}
/// By how much more water than the line that it joins one may have, for the flow of a step is the mean along it.
pub const OVER: usize = 8;

/// The tables of the coder, small enough for the first cache: which one each context has, by slot its token, and of each token how many slots it has and, from bit 16
/// on, the first.
struct Slots { map: [u8; context::ALL], tokens: Vec<[u8; 1 << BITS]>, spans: Vec<[u32; 64]> }
impl Slots {
    fn new(t: &Tables) -> Slots {
        let mut out = Slots { map: [0; context::ALL], tokens: Vec::new(), spans: Vec::new() };
        out.map.copy_from_slice(&t.map);
        for f in &t.freq {
            let (mut tokens, mut spans, mut at) = ([0; 1 << BITS], [0; 64], 0);
            for (k, &f) in f.iter().enumerate() { tokens[at..at + f as usize].fill(k as u8); spans[k] = f as u32 | (at as u32) << 16; at += f as usize }
            out.tokens.push(tokens);
            out.spans.push(spans);
        }
        out
    }
}

/// Reads the numbers of a part, one after the other.
#[derive(Clone, Copy)]
struct Reader<'a> { slots: &'a Slots, raw: &'a [u8], at: usize, x: [u32; LANES] }
impl Reader<'_> {
    #[inline(always)]
    fn refill(&mut self, lane: usize, x: u32) {
        // Without a branch, for nobody could foretell it.
        let next = self.raw[self.at..].first_chunk().map_or(0, |b| u16::from_le_bytes(*b) as u32);
        let few = x < 65536;
        self.x[lane] = if few { x << 16 | next } else { x };
        self.at += 2 * few as usize;
    }
    #[inline(always)]
    fn told(&mut self, context: usize) -> u32 { self.beside(0, context) }
    /// One of a kind that the state `lane` tells.
    #[inline(always)]
    fn beside(&mut self, lane: usize, context: usize) -> u32 {
        let x = self.x[lane];
        let (table, slot) = (self.slots.map[context] as usize, x & (1 << BITS) - 1);
        let token = self.slots.tokens[table][slot as usize] as u32;
        let span = self.slots.spans[table][token as usize & 63];
        self.refill(lane, (span & 0xFFFF) * (x >> BITS) + slot - (span >> 16));
        if token < PLAIN { return token }
        let (v, after) = self.wide(lane, token);
        *self = after;
        v
    }
    #[cold]
    fn wide(mut self, lane: usize, token: u32) -> (u32, Self) {
        if token == ANY { return (self.bits(lane, WHOLE), self) }
        let bits = (token - PLAIN) / 2 + 4;
        (((2 | token & 1) << bits) + self.bits(lane, bits), self)
    }
    /// A number as it is.
    #[inline(always)]
    fn bits(&mut self, lane: usize, bits: u32) -> u32 {
        let v = self.x[lane] & (1 << bits) - 1;
        self.refill(lane, self.x[lane] >> bits);
        v
    }
    fn plain(&mut self, bits: u32) -> u32 { if bits > 16 { let low = self.bits(0, 16); self.bits(0, bits - 16) << 16 | low } else { self.bits(0, bits) } }
}

/// A line that waits for its turn: its lower end, the way of the line that it joins, if it does, and its flow.
struct Foot { place: [i32; 2], level: i32, way: usize, flow: usize, joins: bool }
/// A vertex, and the step up to it: its length in metres, its way and its flow.
#[derive(Clone, Copy)]
struct Vertex { place: [i32; 2], level: i32, long: f32, way: [f32; 2], flow: u8 }

/// The records of all patches, and what they are told by.
pub struct Rivers { steps: Steps, slots: Slots, patches: Vec<&'static [u8]> }

/// From the file `tree`.
pub fn open(layers: &Layers) -> Result<Rivers> {
    let tree = layers.tree;
    let head = tree.and_then(|t| t.get(STREAMS | HEAD)).ok_or_else(|| Error::other("source/earth/tree has no streams: target/orogen bake finds them"))?;
    let patches = (0..GRID * GRID).map(|k| tree.and_then(|t| t.get(STREAMS | k as u64)).unwrap_or(&[])).collect();
    Ok(Rivers { steps: Steps::new(), slots: Slots::new(&Tables::open(head).0), patches })
}

impl Rivers {
    /// The streams on a tile and those that come near it. Tiles coarser than `LEVEL` have those wider
    /// than a quarter of a cell.
    pub fn within(&self, id: Id) -> Vec<Stream> {
        let mut out = Vec::new();
        if id.level == LEVEL {
            self.add(id.x as usize, id.y as usize, 0, 0.0, &mut out);
            return out;
        }
        let deep = LEVEL - id.level;
        // What comes near it from beside it as well.
        let reach = 16.0 * id.cell();
        let span = |n: u32| (n << deep).max(1) as usize - 1..(((n + 1) << deep) as usize + 1).min(GRID * SIDE);
        for y in span(id.y) { for x in span(id.x) { self.add(x, y, deep as usize, 2.0 * id.cell() as f32, &mut out) } }
        let Bounds { low, high } = id.bounds(reach);
        out.retain(|s| { let half = 0.5 * s.width() as f64; (0..2).all(|k| s.a[k].max(s.b[k]) + half >= low[k] && s.a[k].min(s.b[k]) - half <= high[k]) });
        out
    }

    /// Adds the streams that are told of a tile, from a class on. With a length to run `straight` on they do so for as many metres at least, and only those that
    /// end on the tile count.
    fn add(&self, x: usize, y: usize, least: usize, straight: f32, out: &mut Vec<Stream>) {
        let patch = self.patches[y / SIDE * GRID + x / SIDE];
        if patch.is_empty() { return }
        let (own, size) = (y % SIDE * SIDE + x % SIDE, |k: usize| load::<u16>(patch, 2 * k) as usize);
        if size(own) == 0 { return }
        let at = 2 * SIDE * SIDE + (0..own).map(size).sum::<usize>();
        let mut r = Reader { slots: &self.slots, raw: patch, at: at + 4 * LANES, x: load(patch, at) };
        let corner = [x, y].map(|v| v as i32 * (ROOT as i32 / (GRID * SIDE) as i32));
        let mut waiting: [Vec<Foot>; CLASSES] = Default::default();
        let mut line: Vec<Vertex> = Vec::with_capacity(64);
        for c in (least..CLASSES).rev() {
            for _ in 0..r.told(context::ROOTS + c) {
                let place = from_fn(|k| corner[k] - BEFORE + r.plain(PLACE) as i32);
                let level = r.plain(HEIGHT) as i32 - DEPTH;
                let flow = r.plain(FLOW) as usize;
                let sea = match r.told(context::COAST) { 0 => FAR, 1 => 0.0, _ => r.plain(SHORE) as f32 };
                self.climb(&mut r, Foot { place, level, way: 0, flow, joins: false }, &mut waiting, &mut line);
                self.lay(&line, sea, least, straight, corner, out);
            }
            let mut k = 0;
            while k < waiting[c].len() {
                let foot = std::mem::replace(&mut waiting[c][k], Foot { place: [0; 2], level: 0, way: 0, flow: 0, joins: true });
                self.climb(&mut r, foot, &mut waiting, &mut line);
                self.lay(&line, FAR, least, straight, corner, out);
                k += 1;
            }
        }
    }

    /// Reads a line from its foot up.
    fn climb(&self, from: &mut Reader, foot: Foot, waiting: &mut [Vec<Foot>; CLASSES], line: &mut Vec<Vertex>) {
        use context::{FIRST, FOOT, MORE, joins};
        let (t, mut r) = (&self.steps, *from);
        line.clear();
        line.push(Vertex { place: foot.place, level: foot.level, long: 0.0, way: [0.0; 2], flow: 0 });
        let Foot { mut place, mut level, mut way, mut flow, .. } = foot;
        // The last step, how many units the water rose on a metre of it, and whether the way before is known.
        let (mut last, mut slope, mut known) = (FIRST, -1.0f32, foot.joins);
        let (mut many, mut ends) = (if foot.joins { 0 } else { r.told(FOOT) }, false);
        loop {
            let mut above = flow;
            for _ in 0..many {
                let own = (flow + OVER).saturating_sub(r.told(joins(flow)) as usize);
                let more = r.told(MORE + class(own)) as usize;
                waiting[(class(own) + more).min(CLASSES - 1)].push(Foot { place, level, way, flow: own, joins: true });
                above = t.without(above, own);
            }
            if ends { break }
            let first = line.len() == 1;
            let (step, short) = (r.told(context::step(flow, many > 0, first)), r.beside(1, context::long(last, flow)) as usize);
            if !first { flow = (above as i32 - signed(step >> 2)).clamp(0, 254) as usize }
            (many, ends) = match step & 3 { MANY => { let n = r.told(FOOT); (n >> 1, n & 1 == 1) } n => (n >> 1, n == ENDS) };
            if short == EXACT {
                let d: [i32; 2] = [r.plain(FULL), r.plain(FULL)].map(|d| d as i32 - (1 << FULL - 1));
                place = [place[0] + d[0], place[1] + d[1]];
                level += r.plain(RISEN) as i32 - (1 << RISEN - 1);
                let l = ((d[0] * d[0] + d[1] * d[1]) as f32).sqrt().max(1e-9);
                line.push(Vertex { place, level, long: l, way: d.map(|d| d as f32 / l), flow: flow as u8 });
                (last, slope, known) = (FIRST, -1.0, false);
            } else {
                let long = t.longs.len() - 1 - short;
                way = if known { (way as i32 + signed(r.beside(WAY, context::turn(long, last == FIRST)))) as usize % WAYS } else {
                    r.bits(WAY, WAYS.trailing_zeros()) as usize
                };
                let l = t.longs[long] as f32;
                let rise = t.rises[risen(r.beside(3, context::rise(slope * l, long)))];
                place = t.after(place, long, way);
                level += rise;
                line.push(Vertex { place, level, long: l, way: t.ways[way], flow: flow as u8 });
                (last, slope, known) = (long, rise.max(0) as f32 / l, true);
            }
        }
        *from = r;
    }

    /// Lays the pieces of a line out, from the source down.
    #[inline]
    fn lay(&self, line: &[Vertex], sea: f32, least: usize, straight: f32, corner: [i32; 2], out: &mut Vec<Stream>) {
        let n = line.len() - 1;
        let point = |v: &Vertex| v.place.map(|p| p as f64 - 0.5 * ROOT);
        // The way at a vertex lies between those of the steps on both sides, nearer to that of the shorter one.
        let way = |i: usize| -> [f32; 2] {
            let (a, b) = (&line[i.max(1)], &line[(i + 1).min(n)]);
            let v: [f32; 2] = from_fn(|k| a.way[k] * b.long + b.way[k] * a.long);
            let l = -1.0 / (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-9);
            v.map(|v| v * l)
        };
        let mut far = sea + if sea < FAR { line[1..].iter().map(|v| v.long).sum::<f32>() } else { 0.0 };
        let mut above = way(n);
        let (mut i, side) = (n, ROOT as i32 / (GRID * SIDE) as i32);
        while i > 0 {
            let (top, mut to, mut long) = (i, i - 1, line[i].long);
            if least > 0 {
                let on = |v: &Vertex| (0..2).all(|k| v.place[k] >= corner[k] && v.place[k] < corner[k] + side);
                if !on(&line[to]) || class(line[i].flow as usize) < least { (i, above) = (to, way(to)); far -= if sea < FAR { long } else { 0.0 }; continue }
                while to > 0 && long < straight && on(&line[to - 1]) && class(line[to].flow as usize) >= least { long += line[to].long; to -= 1 }
            }
            let below = way(to);
            let next = if sea < FAR { far - long } else { FAR };
            let (level, flow) = ([line[top].level, line[to].level].map(|z| z as f32 * RISE), self.steps.flows[line[to + 1].flow as usize]);
            out.push(Stream { a: point(&line[top]), b: point(&line[to]), level, flow, dir: [above, below], sea: [far, next] });
            (i, above, far) = (to, below, next);
        }
    }
}
