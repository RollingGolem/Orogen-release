//! Stream segments, the banks they wet and the channels they cut into a tile.
use super::earth::layers::{self, ABREAST, RIM};
use super::map::{Map, Survey};
use super::noise::ramp;
use super::shores;
use super::spatial::{BAND, Footprint, Segment, Stroke, Strokes, below, dist2, half_width, heading, segment, strokes};
use super::tile::{DRY, Id, SUNK, Tile, eight, metres, mm};
use crate::catalog::layout::{DRAINED, HALO, S};
use crate::catalog::par;
use crate::catalog::simd::{I, M, W};
use std::array::from_fn;

/// Fall of the water table per metre beyond a channel.
pub const BANK_GRADE: f32 = 0.05;
pub const TRICKLE: f32 = 0.02;
/// Deepest level that splits each stream in two.
pub const BENT: u8 = DRAINED + 3;

/// A stream segment in world metres with unit tangents at both ends.
#[derive(Clone, Copy)]
pub struct Stream {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub level: [f32; 2],
    /// Cubic metres per second.
    pub flow: f32,
    pub dir: [[f32; 2]; 2],
    /// Metres that are left to the coast on which the stream runs out.
    pub sea: [f32; 2],
}

/// Of a stream that runs out on none, or far from there.
pub const FAR: f32 = 1e9;

impl Stream {
    /// Split the Hermite curve.
    pub fn halves(&self) -> [Stream; 2] {
        let delta = [self.b[0] - self.a[0], self.b[1] - self.a[1]];
        let length = dist2(self.a, self.b).sqrt();
        let ends: [[f64; 2]; 2] = from_fn(|k| [self.dir[0][k] as f64 * length, self.dir[1][k] as f64 * length]);
        let middle = from_fn(|k| (self.a[k] + self.b[k]) * 0.5 + (ends[k][0] - ends[k][1]) * 0.125);
        let direction = heading([0.0; 2], from_fn(|k| 1.5 * delta[k] - 0.25 * (ends[k][0] + ends[k][1])));
        let (level, sea) = ((self.level[0] + self.level[1]) * 0.5, (self.sea[0] + self.sea[1]) * 0.5);
        [
            Stream { b: middle, level: [self.level[0], level], dir: [self.dir[0], direction], sea: [self.sea[0], sea], ..*self },
            Stream { a: middle, level: [level, self.level[1]], dir: [direction, self.dir[1]], sea: [sea, self.sea[1]], ..*self },
        ]
    }

    /// How far a stream has come from so many of its widths before the coast to so many past it, from 0 to 1.
    #[inline(always)]
    fn nearing(&self, before: f32, past: f32) -> f32 {
        let width = 6.0 * self.flow.sqrt();
        ramp(0.5 * (self.sea[0] + self.sea[1]), before * width, -past * width)
    }
    /// It opens towards the sea like a funnel.
    #[inline(always)]
    pub fn width(&self) -> f32 {
        let near = self.nearing(8.0, 0.0);
        6.0 * self.flow.sqrt() * (1.0 + 0.7 * near * near)
    }
    #[inline(always)]
    fn depth(&self) -> f32 {
        let root = self.flow.sqrt().sqrt();
        0.4 * root * root.sqrt()
    }
    /// The share of that depth which is left where its bed rises to a bar before the coast.
    #[inline(always)]
    fn bar(&self) -> f32 {
        let deep = 1.0 - self.nearing(6.0, 1.0);
        deep * deep.sqrt()
    }
    /// How strongly this stream cuts through uplift, independent of the grid.
    #[inline(always)]
    fn incision(&self) -> f32 { ramp(self.flow, 0.12, 0.36) }
    /// Metres from the centre line within which the channel is cut.
    #[inline(always)]
    fn reach(&self, cell: f32) -> f32 { half_width(self.width(), cell) + 3.0 * cell }
    /// How much water the banks draw from the stream, from 0 to 1.
    #[inline(always)]
    pub fn wetness(&self) -> f32 { ramp(self.flow.sqrt().sqrt(), 0.37, 1.2) }

    /// Metres from the edge of the water that its banks reach. They spread beyond desert rivers and over the outwash plains above the trees.
    pub fn bank_reach(&self, m: &Map) -> f32 {
        let width = self.width();
        let reach = (30.0 + 1.5 * width).min(100.0);
        if width <= 12.0 { return reach }
        let [x, y] = self.a;
        let dry = 1.45 * ramp(m.climate.rains(x, y), 0.28, 0.14) * ramp(width, 12.0, 46.0);
        let gravel = ramp(self.level[0] - m.climate.trees(x, y), -150.0, 240.0) * ramp(width, 12.0, 18.0);
        reach * (1.0 + dry.max(gravel))
    }
    /// Metres that it falls on each.
    fn slope(&self) -> f32 { ((self.level[0] - self.level[1]) / dist2(self.a, self.b).sqrt().max(1e-3) as f32).max(0.0) }

    /// Metres from the centre line within which the stream shapes the ground, `measured` or not, or what grows on it.
    pub fn influence(&self, cell: f32, m: &Map, measured: bool) -> f32 {
        let half = self.width() * 0.5;
        let banks = if self.wetness() > 0.0 { half + self.bank_reach(m) } else { 0.0 };
        self.reach(cell).max(banks).max(if measured || self.slope() > STEEP { half + LAID } else { 0.0 })
    }
}

/// Metres that rivers have cut into the land behind a coast while the sea stood low.
const GORGE: f32 = 80.0;
/// Metres to a cell of the ground in which `earth/lines.rs` lays the lines of streams: they stray no farther from their beds.
const LINED: f32 = 8.0;
/// Cells to either side of a stream in which its water looks for the lowest measured ground, those along it, and those in which it then lies.
/// With the halo they reach no farther than the rim of that ground.
const ACROSS: f32 = 2.75;
const ALONG: f32 = 0.75;
const SPREAD: f32 = 3.5;
/// Metres from its banks within which the coarsest of such cells have laid it.
const LAID: f32 = SPREAD * 32.0;
/// Fall per metre from which water no longer lies in its channel.
const STEEP: f32 = 0.4;
/// Metres that water stands at most over what was measured.
const BRIM: f32 = 0.3;
/// Metres that a bridge or a dam stands over the water at most, and that it spans along it.
const BRIDGE: f32 = 25.0;
const SPAN: f32 = 24.0;
/// Metres that the bed of a brook lies below its line at most, for that is laid on cells of `LINED`, which its banks raise.
const SUNKEN: f32 = 3.0;
/// Metres past its banks within which the water of a river lies on its line.
const MARGIN: f32 = 30.0;
/// Metres over a river, wide or narrow, below which what stands in it is noise and no bank.
const SHOAL: f32 = 1.0;
const HUMP: f32 = 3.0;

#[derive(Clone, Copy)]
struct Channel {
    stream: Stream,
    width: f32,
    half: f32,
    depth: f32,
    incision: f32,
    reach: f32,
    /// The level that its water comes from, up to which it covers the ground between its banks.
    head: f32,
    weight: f32,
    /// Whether no coarser tile has met it.
    fresh: bool,
    slope: f32,
    steep: bool,
    /// How high water stands over what was measured: surveys from the air see its surface and no bed.
    brim: f32,
    ahead: [f64; 2],
    length: f64,
}

impl Channel {
    /// The level of its line beside eight samples.
    #[inline(always)]
    fn line(&self, s: &Stroke) -> W { self.stream.level[0] + (self.stream.level[1] - self.stream.level[0]) * s.fraction }
    /// Metres from the line within which a river lies that was measured: it may be wider than its flow tells, and run beside its line.
    fn spread(&self, cell: f32) -> f32 { (1.4 * self.half + 2.0 * cell).max(SPREAD * cell) }
    /// And to where its water goes. Down a wall it keeps to its line.
    fn edge(&self, cell: f32) -> f32 { if self.steep { self.half + 0.7 * cell } else { self.spread(cell) } }
    /// Metres that one of eight samples lies ahead of its start.
    #[inline(always)]
    fn along(&self, s: &Stroke, k: usize) -> f64 { (s.at.x[k] - self.stream.a[0]) * self.ahead[0] + (s.at.y[k] - self.stream.a[1]) * self.ahead[1] }
    /// Whether each of eight samples lies beside it, or no farther past its ends than bends need.
    #[inline(always)]
    fn beside(&self, s: &Stroke, cell: f32) -> M {
        let length = self.length as f32;
        W::each(|k| { let along = self.along(s, k) as f32; (-along).max(along - length) }).lt(0.5 * length + 1.5 * cell)
    }
}

/// A tile in whose ground channels are cut.
struct Site<'a> {
    id: Id,
    cell: f32,
    parent: &'a Tile,
    known: &'a [u8],
    own: &'a [u8],
    /// What rivers run down to: measured ground, and so far under still water that none stands over it where they meet.
    ground: Vec<i32>,
    /// The lowest of each sample of it and those next to the east, the north and the north-east, where rivers look for that.
    lowest: Vec<i32>,
    /// The water of the parent there, where any was measured.
    above: Vec<i32>,
    /// What steep brooks run down to.
    rivers: Vec<(Segment, Channel)>,
}

/// Whether the ground about a sample lies deeper than a survey tells the surface of water.
fn sounded(ground: &[i32], at: usize, level: i32) -> bool {
    [0, 4, 4 * layers::W - 4, 4 * layers::W, 4 * layers::W + 4].iter().any(|step| ground[at - step].min(ground[at + step]) < level - 3_000)
}

/// Fill each stream with water up to the ground beside it, then cut its bed. Where cells are fine enough to have met it, what was measured holds the
/// river itself, which the line of the stream only finds. There it is laid anew at each level, beside water that is `still`.
pub fn carve_channels(parent: &Tile, id: Id, streams: &[Stream], survey: &Survey, still: &[i32], height: &mut [i32], water: &mut Vec<i32>) {
    let cell = id.cell() as f32;
    let (known, own) = (&survey.known[..], &survey.share[..]);
    let above = if own.is_empty() { Vec::new() } else { water.clone() };
    if !own.is_empty() && !water.is_empty() {
        for (k, water) in water.iter_mut().enumerate().filter(|&(k, _)| own[k] > 127) {
            let at = (k / S + RIM - HALO) * layers::W + k % S + RIM - HALO;
            // A lake at the level of the sea whose bed the survey shows, and not its water, is a part of that.
            let level = still.get(at).copied().unwrap_or(DRY);
            let sea = level > -4_000 && level < 3_000 && if level > 0 { sounded(&survey.ground, at, level) } else { survey.ground[at] < 0 };
            *water = if sea { DRY } else { level };
        }
    }
    let (mut ways, mut deposits, mut cuts) = (Vec::new(), Vec::new(), Vec::new());
    // The pieces of a stream come one after another, and down a wall all have the level of its brink above them.
    let (mut last, mut brink) = ([f64::MAX, 0.0], f32::MAX);
    for &s in streams {
        let (width, slope) = (s.width(), s.slope());
        let steep = slope > STEEP;
        if !steep { brink = s.level[0] } else if dist2(last, s.a) >= 1e-2 { brink = f32::MAX }
        last = s.b;
        let half = half_width(width, cell);
        let deep = s.depth() * width / (2.0 * half);
        let c = Channel {
            stream: s, width, half, slope, steep, depth: deep * s.bar(), reach: s.reach(cell), head: brink, weight: 1.0,
            incision: (2.0 * deep).max((if s.sea[1] < FAR { GORGE } else { width.min(cell) }) * s.incision()),
            fresh: id.level <= DRAINED || width < 2.0 * cell, brim: (0.25 * s.depth()).clamp(0.05, BRIM),
            ahead: heading(s.a, s.b).map(f64::from), length: dist2(s.a, s.b).sqrt(),
        };
        if s.flow >= TRICKLE && width >= cell {
            ways.push(c);
            // Once resolved, a river inherits its stage even as the banks gain relief.
            if c.fresh { deposits.push(c) }
        } else if id.level >= DRAINED && width < cell && s.flow > 0.06 {
            let weight = ramp(width, 0.24 * cell, 0.45 * cell);
            if weight > 0.0 { deposits.push(Channel { weight, ..c }) }
        }
        if c.depth >= 0.0025 { cuts.push(c) }
    }
    let surveyed = !own.is_empty() && !ways.is_empty();
    let mut site = Site { id, cell, parent, known, own, ground: Vec::new(), lowest: Vec::new(), above, rivers: Vec::new() };
    let steep = id.level > DRAINED && ways.iter().any(|c| c.steep);
    if steep { site.rivers = ways.iter().filter(|c| !c.steep).map(|c| (segment(c.stream.a, c.stream.b), *c)).collect() }
    if surveyed {
        site.ground = survey.ground.clone();
        for (g, &w) in site.ground.iter_mut().zip(still) { if w > SUNK { *g = (*g).max(w - mm(BRIM)) } }
        if cell < LINED {
            let (g, above) = (&site.ground, &site.ground[layers::W..]);
            site.lowest = g.iter().zip(&g[1..]).zip(above.iter().zip(&above[1..])).map(|((a, b), (c, d))| *a.min(b).min(c.min(d))).collect();
        }
    }
    let site = &site;

    // Deposit alluvium in shallow cuts before capping the river at the bank.
    draw(&site.lines(&deposits, |c| c.reach), &deposits, height, |c, s| site.deposit(c, s, water));
    if !ways.is_empty() { water.resize(S * S, DRY) }
    let wet: Vec<_> = ways.iter().filter(|c| c.fresh).copied().collect();
    draw(&site.lines(&wet, |c| c.half + cell), &wet, water, |c, s| site.flood(c, s, height));
    let nearest = |join: bool, reach: &dyn Fn(&Channel) -> f32| {
        let mut lines = site.lines(&ways, reach);
        (lines.widths, lines.join) = (ways.iter().map(|c| c.half).collect(), join);
        lines
    };
    if surveyed {
        let led = nearest(true, &|c| c.spread(cell));
        draw(&led, &ways, height, |c, s| site.smooth(c, s, water));
        draw(&led, &ways, water, |c, s| site.settle(c, s, height));
    }
    if ways.iter().any(|c| !c.fresh) { draw(&nearest(false, &|c| c.half + MARGIN), &ways, water, |c, s| site.stage(c, s)) }
    if steep {
        draw(&nearest(false, &|c| if c.steep { c.half + LAID } else { c.reach }), &ways, water, |c, s| site.cling(c, s, height));
    }
    draw(&site.lines(&cuts, |c| c.reach), &cuts, height, |c, s| site.cut(c, s, water));
    if surveyed { draw(&nearest(false, &|c| c.half + LAID), &ways, height, |c, s| site.sink(c, s, water)) }
    if water.iter().all(|&level| level == DRY) { water.clear() }
}

/// Wears away what a finer level has grown in the way of streams, for water runs over the `smooth` ground without climbing.
pub fn clear(id: Id, streams: &[Stream], smooth: &[i32], height: &mut [i32]) {
    let cell = id.cell() as f32;
    let prints: Vec<_> = streams.iter().filter(|s| s.flow >= TRICKLE).map(|s| Footprint { a: s.a, b: s.b, radius: half_width(s.width(), cell) + 2.7 * cell }).collect();
    if prints.is_empty() { return }
    let lines = strokes(id, prints.clone());
    par::chunks(height, BAND, |b, rows| lines.draw(b * BAND, rows, |k, s| {
        s.value + (eight(smooth, s.index) - s.value) * s.distance.ramp(prints[k].radius, prints[k].radius - 2.0 * cell)
    }));
}

fn draw(lines: &Strokes, channels: &[Channel], raster: &mut [i32], shape: impl Fn(&Channel, &Stroke) -> W + Sync) {
    if !channels.is_empty() { par::chunks(raster, BAND, |b, rows| lines.draw(b * BAND, rows, |k, s| shape(&channels[k], s))) }
}

/// The share of the ground at eight samples that was not measured.
#[inline(always)]
fn grown(known: &[u8], first: usize) -> W { 1.0 - shores::eight(known, first) / 255.0 }

/// Where the sea lies over eight samples of the ground. It keeps its level where a river runs into it.
#[inline(always)]
fn open(water: W, bed: W) -> M { bed.le(0.0) & water.lt(metres(SUNK)) }

/// The middle of five heights along a way without what is narrower than half of it.
#[inline(always)]
fn opened(z: [f32; 5]) -> f32 { z[0].min(z[1]).min(z[2]).max(z[1].min(z[2]).min(z[3])).max(z[2].min(z[3]).min(z[4])) }

impl Site<'_> {
    /// Channels to stroke so far to either side.
    fn lines(&self, channels: &[Channel], reach: impl Fn(&Channel) -> f32) -> Strokes {
        strokes(self.id, channels.iter().map(|c| Footprint { a: c.stream.a, b: c.stream.b, radius: reach(c) }).collect())
    }

    fn deposit(&self, c: &Channel, s: &Stroke, water: &[i32]) -> W {
        let (ground, share, cell) = (s.value, grown(self.known, s.index), self.cell);
        // Measured ground in coarse cells has pits beside a river, before a brink above all, in which nothing holds its water.
        let (supplied, limit) = if cell >= LINED { (W::all(1.0), 0.5 * cell + share * (cell.min(6.0) - 0.5 * cell)) } else { (share, W::all(cell.min(6.0))) };
        let bank = (s.distance - c.half).atleast(0.0);
        let gap = c.line(s) + BANK_GRADE * bank - ground;
        let laid = ground + bank.ramp(3.0 * cell, 1.8 * cell) * c.weight * supplied * gap.atleast(0.0) * gap.ramp(limit * 3.0, limit);
        // Past its end the ground may fall away, as at a brink.
        (ground.le(0.0) | eight(water, s.index).gt(ground) | s.fraction.is(1.0)).pick(ground, laid)
    }

    fn flood(&self, c: &Channel, s: &Stroke, height: &[i32]) -> W {
        let bank = (s.distance - c.half).atleast(0.0);
        let (bed, line) = (eight(height, s.index), c.line(s));
        let full = s.value.max(line.min(bed - BANK_GRADE * bank));
        // A river that has come down to the level of the sea is the sea.
        let over = s.value.ge(metres(SUNK)) | (bed.gt(0.0) & line.ge(metres(ABREAST)));
        (bank.le(self.cell) & grown(self.own, s.index).ge(0.5) & over).pick(full, s.value)
    }

    /// Brings water that coarser cells smeared about a rapid down to the line of its river. What lies level is a lake beside it.
    fn stage(&self, c: &Channel, s: &Stroke) -> W {
        let over = grown(self.own, s.index).ge(0.5) & s.value.gt(c.line(s));
        if c.fresh || c.steep || !over.any() { return s.value }
        let (water, height) = (&self.parent.water, &self.parent.height);
        let level = M::of(from_fn(|k| water.is_empty() || {
            let first = self.id.between((s.index + k) % S, (s.index + k) / S, HALO)[0] - S - 1;
            let mut wet = (0..16).map(|i| first + i / 4 * S + i % 4).filter(|&i| water[i] > height[i]).map(|i| water[i]);
            let one = wet.next();
            wet.all(|z| Some(z) == one)
        }));
        (over & !level).pick(c.line(s), s.value)
    }

    /// Makes the ground within a measured river as even as its line, without pits and humps, unless it is a brook that fine cells tell well. Still
    /// water and the sea that it runs into keep their beds.
    fn smooth(&self, c: &Channel, s: &Stroke, water: &[i32]) -> W {
        let (width, line, cell, coarse) = (c.width, c.line(s), self.cell, self.cell >= LINED);
        if !coarse && width < 3.0 * LINED { return s.value }
        let broad = !coarse || width > 6.0 * cell;
        let mut within = s.distance.lt((0.5 * width).max(0.75 * cell)) & s.value.lt(line + if broad { SHOAL } else { HUMP });
        if coarse {
            // The radar puts ground across gorges. In a wide river it lies on the line then, and not beside it as a bank or an island.
            let middle = s.distance.lt((0.25 * width).min(10.0 * cell).max(0.75 * cell));
            within = within | if broad && middle.any() { middle & self.trodden(c, s).gt(line + HUMP) } else { middle };
        }
        within = within & c.beside(s, cell) & s.value.gt(0.0) & s.value.gt(eight(water, s.index));
        if !within.any() { s.value } else { within.pick(s.value + (1.0 - grown(self.own, s.index)) * (line - s.value), s.value) }
    }

    /// Metres of the measured ground nearest to a place so far from the corner of the tile.
    #[inline(always)]
    fn measured(&self, x: f64, y: f64) -> f32 {
        let [column, row] = [x, y].map(|x| (x / self.cell as f64 + RIM as f64).round().clamp(0.0, (layers::W - 1) as f64) as usize);
        metres(self.ground[row * layers::W + column])
    }

    /// Metres of the measured ground on the line beside each of eight samples.
    fn trodden(&self, c: &Channel, s: &Stroke) -> W {
        let (o, Stream { a, b, .. }, share) = (self.id.origin(), c.stream, s.fraction.array());
        W::each(|k| {
            let [x, y] = from_fn(|i| a[i] + (b[i] - a[i]) * share[k] as f64 - o[i]);
            self.measured(x, y)
        })
    }

    /// Lays rivers on their measured beds, close to the level of their lines, and as a film where the ground falls away. They go under at the edge of
    /// what is their own.
    fn settle(&self, c: &Channel, s: &Stroke, height: &[i32]) -> W {
        let measured = grown(self.own, s.index).lt(0.5);
        if !measured.any() { return s.value }
        let (bed, line, cell, edge) = (eight(height, s.index), c.line(s), self.cell, c.edge(self.cell));
        // Between its banks it runs over ground that is higher than its line, but not than where it comes from.
        let over = bed.min(W::all(c.head));
        let floor = if c.steep { over.min(line + c.slope * (LINED + c.half + 2.0 * cell)) } else {
            let low = if cell >= LINED { line } else if c.half > 1.6 * cell { eight(&self.above, s.index) - c.brim } else { self.lowest(c, s).max(line - SUNKEN).min(line + 0.5) };
            s.distance.lt(c.half).pick(low.max(over), low)
        };
        // Still water tells its surface already.
        let brim = s.value.gt(metres(SUNK)).pick(W::ZERO, W::all(c.brim));
        let stood = floor + brim - s.distance.ramp(0.8 * edge, edge) * (1.0 + 0.2 * c.depth);
        let mut film = bed + c.brim + 0.25 + 0.15 * cell;
        // A pit that finer cells show in the water of the parent is full.
        if film.lt(stood).any() { film = self.rim(s.index).gt(stood - 0.02 * cell).pick(W::all(f32::MAX), film) }
        let near = if c.steep { s.distance.lt(edge) } else { s.distance.lt(c.half + 0.7 * cell) | stood.lt(film) };
        // Past its end it only fills what is dry.
        let laid = measured & near & !open(s.value, bed) & bed.lt(stood + 1.5 + 0.5 * cell) & (s.fraction.lt(1.0) | s.value.lt(metres(SUNK)));
        laid.pick(s.value.max(stood.min(film)), s.value)
    }

    /// Down a steep way water keeps between its banks, and on ground that a coarser level measured it is a film, whatever level its line has there.
    /// Only still water stays: a lake, or a pool on a ledge. The bed has the depth of the stream already.
    fn cling(&self, c: &Channel, s: &Stroke, height: &[i32]) -> W {
        if !c.steep { return s.value }
        let (ground, bank) = (eight(height, s.index), c.half + 0.7 * self.cell);
        let free = grown(self.own, s.index).gt(0.5) & !open(s.value, ground);
        if !free.any() { return s.value }
        // Above the brink its edge as well stays, up to the ground that holds it, and so does the river below.
        let mut held = self.rim(s.index).gt(s.value - 0.24 * self.cell) | s.value.gt(c.head - 1.0);
        if (free & !held).any() {
            for (way, r) in &self.rivers {
                let (squared, fraction) = way.projections(&s.at);
                let line = r.stream.level[0] + (r.stream.level[1] - r.stream.level[0]) * W::each(|k| fraction[k] as f32);
                held = held | below(squared, ((r.half + MARGIN) as f64).powi(2)) & s.value.lt(line + BRIM);
            }
        }
        let bare = ground - 0.3;
        let film = bare + (c.brim + c.depth + 0.3) * s.distance.ramp(bank, c.half);
        let measured = grown(self.known, s.index).lt(0.5);
        let laid = (s.distance.gt(bank) | (measured & bare.gt(c.head))).pick(s.value.min(bare), measured.pick(film, s.value));
        (free & !held).pick(laid, s.value)
    }

    /// Metres of the lowest measured ground on the way across a stream through each of eight samples near it. Of three such ways side by side the
    /// highest counts, so that no step in the floor holds the water up.
    fn lowest(&self, c: &Channel, s: &Stroke) -> W {
        let (o, Stream { a, b, .. }, cell, ahead) = (self.id.origin(), c.stream, self.cell, c.ahead.map(|x| x as f32));
        let at: [[f64; 2]; 8] = from_fn(|k| {
            let share = (c.along(s, k) / c.length.max(1e-6)).clamp(0.0, 1.0);
            from_fn(|i| (a[i] + (b[i] - a[i]) * share - o[i]) / cell as f64)
        });
        let side = |i: usize, off: f32| -> [usize; 8] { from_fn(|k| (at[k][i] + off as f64).floor().clamp(0.0, (layers::W - 2) as f64) as usize) };
        [-ALONG, 0.0, ALONG].iter().fold(W::all(f32::MIN), |most, u| {
            most.max((0..13).fold(W::all(f32::MAX), |low, step| {
                let t = (step as f32 - 6.0) * (ACROSS / 6.0);
                let (column, row) = (side(0, RIM as f32 + u * ahead[0] - t * ahead[1]), side(1, RIM as f32 + u * ahead[1] + t * ahead[0]));
                low.min(I::of(from_fn(|k| self.lowest[row[k] * layers::W + column[k]])).float() * 1e-3 + BANK_GRADE * t.abs() * cell)
            }))
        })
    }

    /// Metres of the lowest that a parent stands around eight samples, be it water or ground, where any of it is under water: what lies below cannot
    /// run away.
    fn rim(&self, first: usize) -> W {
        let (water, height) = (&self.parent.water, &self.parent.height);
        if water.is_empty() { return W::all(f32::MIN) }
        let (offset, across, up) = (self.id.parent_offset(), first % S, first / S);
        let (mut low, mut wet) = (I::all(i32::MAX), I::ZERO);
        for row in up / 2 + up % 2..up / 2 + 3 {
            let at = (offset[1] + row - 1) * S + offset[0] + across / 2 - 1;
            let (w, h) = (I::load(&water[at..]), I::load(&height[at..]));
            low = low.min(w.max(h));
            wet = w.gt(h).choose(I::all(1), wet);
        }
        let (low, wet) = (low.array(), wet.array());
        W::each(|k| {
            let around = k / 2 + k % 2..k / 2 + 3;
            if around.clone().any(|i| wet[i] != 0) { metres(around.fold(i32::MAX, |z, i| z.min(low[i]))) } else { f32::MIN }
        })
    }

    /// Metres of a parent's bed at eight samples between four that are under water.
    fn submerged(&self, first: usize) -> W {
        let (water, height) = (&self.parent.water, &self.parent.height);
        W::each(|k| {
            let around = self.id.between((first + k) % S, (first + k) / S, HALO);
            if water.is_empty() || !around.iter().all(|&i| water[i] > height[i]) { return f32::MAX }
            let z = around.map(|i| height[i]);
            metres((z[0] + z[1]) / 4 + (z[2] + z[3]) / 4)
        })
    }

    /// Metres of the ground at eight samples without what spans the stream.
    fn under(&self, c: &Channel, s: &Stroke) -> W {
        let (o, stride) = (self.id.origin(), (0.5 * SPAN as f64).max(self.cell as f64));
        W::each(|k| opened(from_fn(|j| {
            let along = (j as f64 - 2.0) * stride;
            self.measured(s.at.x[k] - o[0] + along * c.ahead[0], s.at.y[k] - o[1] + along * c.ahead[1])
        })))
    }

    /// Gives the water of a measured river its depth, and holds a way open for it where cells are too coarse to have met its bed, or a bridge spans it.
    fn sink(&self, c: &Channel, s: &Stroke, water: &[i32]) -> W {
        let share = 1.0 - grown(self.own, s.index);
        if !share.gt(0.0).any() { return s.value }
        let (level, depth, cell) = (eight(water, s.index), c.stream.depth(), self.cell);
        let mut bed = s.value - depth * (level - s.value).step(0.0, 1.2 * c.brim);
        let beside = c.beside(s, cell) & level.gt(metres(SUNK)) & s.distance.lt(c.edge(cell));
        if 2.0 * cell > c.width { bed = (beside & s.distance.lt(0.75 * cell)).pick(bed.min(level - 0.7 * depth), bed) }
        // Finer cells know from coarser ones where a bridge was. What stands lower in the water may be a rock.
        let coarse = cell >= SPAN / 6.0;
        let spanned = beside & s.distance.lt(0.4 * c.width) & s.value.gt(level + if coarse { 0.4 } else { 2.5 }) & s.value.lt(level + BRIDGE);
        if spanned.any() {
            let under = if coarse { self.under(c, s) - depth } else { self.submerged(s.index) };
            bed = (spanned & under.lt(level)).pick(bed.min(under), bed);
        }
        s.value + share * (bed - s.value)
    }

    /// Cuts the beds of streams that no survey shows: those in grown ground, and those that the cells of a survey were too wide to meet. There their
    /// lines tell how deep.
    fn cut(&self, c: &Channel, s: &Stroke, water: &[i32]) -> W {
        // Measure depth from the surface, even when the parent already cut this bed. No raster tells that of the sea.
        let (surface, dry, sunk) = (eight(water, s.index), s.value.atleast(0.0), metres(SUNK));
        let top = if water.is_empty() { dry } else { surface.gt(sunk).pick(surface, surface.lt(sunk).pick(dry, s.value)) };
        let level = c.line(s).min(top);
        let bed = s.distance.lt(c.half).pick(level - c.depth * (1.0 - s.distance * s.distance / (c.half * c.half)), level + (s.distance - c.half) * 0.5);
        let known = grown(self.known, s.index);
        let deepest = c.incision * (1.0 + 1e3 * (1.0 - known)) * s.distance.ramp(c.reach, c.half);
        s.value - if c.fresh { grown(self.own, s.index) } else { known } * (s.value - bed).atleast(0.0).min(deepest)
    }
}
