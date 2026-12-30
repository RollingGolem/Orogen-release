//! Detail at the child's scale, aligned to the parent slope and the prevailing wind.
use crate::catalog::joints;
use crate::catalog::layout::{DRAINED, EARLY, HALO, LAPSE, N, ROOT, S};
use crate::catalog::math::m32;
use crate::catalog::simd::{I, W};
use crate::catalog::species::{Form, PROFILES};
use crate::catalog::par;
use crate::worldgen::climate::SNOWLINE;
use crate::worldgen::ecology::cover;
use crate::worldgen::map::{Map, patch::Patch};
use crate::worldgen::noise::{each, hash, over, ramp, smoothstep, unit2};
use crate::worldgen::spatial::Points;
use crate::worldgen::tile::{self, Crown, DRY, Id, Tile, eight, height_of, metres, mm, mms, species_of};
use crate::worldgen::{relief, shores, stream};
use std::array::from_fn;
use std::ops::Range;

// Noise streams. Their values shape the world. FROST and CRAGS add no level, GUSTS and SLUFFS are used with and without one, and the
// others add one from 13 to 19, so those that do sit at least seven apart and clear of the bare ones.
const DETAIL: u64 = 0x4755_4C4C;
const FROST: u64 = DETAIL + 7;
const DRIFTS: u64 = DETAIL + 15;
const HUMMOCKS: u64 = DETAIL + 40;
const DUNE_BEND: u64 = DETAIL + 50;
const HOLLOWS: u64 = DETAIL + 60;
const SAND_COVER: u64 = DETAIL + 70;
const CROSSWIND: u64 = DETAIL + 80;
const RIPPLES: u64 = DETAIL + 100;
const GUSTS: u64 = DETAIL + 110;
const SLUFFS: u64 = DETAIL + 120;
const CHUTES: u64 = DETAIL + 130;
const CRAGS: u64 = DETAIL + 150;

/// How wind and slope work the surface of a snowpack.
#[derive(Clone, Copy, PartialEq)]
enum Snow {
    /// Banks lying across the wind, their lee sides steeper, of this height in cells.
    Drifts(f32),
    /// Ridges cut along the wind out of a hard crust, and heaps where snow has slid.
    Sastrugi,
}

#[derive(Clone, Copy)]
enum Sand {
    None,
    /// Small dunes on open sand, for the survey shows the great ones: metres between crests, height over that, and the turn of the crests off the wind.
    Dunes { spacing: f64, aspect: f32, turn: f64 },
    Ripples,
}

/// The landforms that appear at one level.
struct Scale {
    /// Height of hummocks in metres.
    micro: f32,
    sand: Sand,
    strata: bool,
    snow: Snow,
    /// Depth in cells of the tracks that sliding snow leaves down a slope.
    runnels: f32,
    /// Paths of old slides with their debris, and drifts that end in a lip.
    slides: bool,
    /// Metres of snow piled against rock.
    banks: f32,
    frost: bool,
    /// Flatten gentle beaches at the sea.
    beach: bool,
}

const PLAIN: Scale = Scale { micro: 0.0, sand: Sand::None, strata: true, snow: Snow::Sastrugi, runnels: 0.0, slides: false, banks: 0.0, frost: false, beach: false };
/// From the first level past `DRAINED`.
static SCALES: [Scale; 7] = [
    Scale { micro: 2.45, snow: Snow::Drifts(1.0), ..PLAIN },
    Scale { micro: 1.40, snow: Snow::Drifts(1.8), beach: true, ..PLAIN },
    Scale { micro: 0.76, sand: Sand::Dunes { spacing: 103.0, aspect: 0.15, turn: -0.23 }, snow: Snow::Drifts(1.7), ..PLAIN },
    Scale {
        micro: 0.37, sand: Sand::Dunes { spacing: 38.0, aspect: 0.12, turn: 0.48 }, snow: Snow::Drifts(2.6),
        runnels: 0.24, slides: true, banks: 1.6, ..PLAIN
    },
    Scale { micro: 0.19, snow: Snow::Drifts(2.4), runnels: 0.16, ..PLAIN },
    Scale { micro: 0.10, sand: Sand::Ripples, runnels: 0.10, frost: true, ..PLAIN },
    Scale { micro: 0.05, sand: Sand::Ripples, strata: false, ..PLAIN },
];

/// The share of the bend of a hollow that snow fills.
const FILL: f32 = 0.35;
const THAW: f32 = SNOWLINE + 1.5;

/// Samples of a row in whole blocks of eight.
const ROW: usize = S.next_multiple_of(8);
/// Samples of a parent's row that a child reads.
const HALF: usize = S / 2 + 1;

/// A row of a raster, filled up to whole blocks.
fn padded(row: &[i32], fill: i32) -> [i32; ROW] {
    let mut out = [fill; ROW];
    out[..row.len()].copy_from_slice(row);
    out
}

/// A value on every sample of a row of the child.
struct Row([f32; ROW]);
impl Row { #[inline(always)] fn at(&self, column: usize) -> W { W::load(&self.0[column..]) } }

/// The parent's rows on either side of a row of the child, by their first samples in a raster of such a width. They are the same one for every other row.
#[derive(Clone, Copy)]
struct Weave { south: usize, north: usize, width: usize }

fn weave(offset: [usize; 2], line: usize, width: usize) -> Weave {
    Weave { south: (offset[1] + line / 2) * width + offset[0], north: (offset[1] + line.div_ceil(2)) * width + offset[0], width }
}

impl Weave {
    /// The mean of twice what the parent's samples from one on hold, taken from the corners of a cell, the ends of an edge or a sample.
    #[inline(always)]
    fn blend(&self, line: impl Fn(usize) -> [f32; HALF]) -> Row {
        let (mut out, below) = ([0.0; ROW], line(self.south));
        if self.south == self.north {
            for i in 0..HALF { out[2 * i] = below[i] + below[i] }
            for i in 0..HALF - 1 { out[2 * i + 1] = below[i] + below[i + 1] }
        } else {
            let above = line(self.north);
            for i in 0..HALF { out[2 * i] = below[i] + above[i] }
            for i in 0..HALF - 1 { out[2 * i + 1] = 0.5 * (below[i] + above[i + 1] + below[i + 1] + above[i]) }
        }
        Row(out)
    }
    fn copy(&self, raster: &[i32]) -> Row { self.blend(|first| from_fn(|i| raster[first..first + HALF][i] as f32)) }
    /// Rises across the samples on either side, eastwards and northwards.
    fn rise(&self, raster: &[i32]) -> [Row; 2] {
        [1, self.width].map(|stride| self.blend(|first| {
            let [a, b] = [first - stride, first + stride].map(|i| &raster[i..i + HALF]);
            from_fn(|i| (b[i] - a[i]) as f32)
        }))
    }
    /// How far the ground on either side stands above the samples between, twice over.
    fn bend(&self, raster: &[i32]) -> [Row; 2] {
        [1, self.width].map(|stride| self.blend(|first| {
            let [a, m, b] = [first - stride, first, first + stride].map(|i| &raster[i..i + HALF]);
            from_fn(|i| (b[i] - a[i]) as f32 - 2.0 * (m[i] - a[i]) as f32)
        }))
    }
    /// How much more the ground rises eastwards on the north side of a sample than on its south side, twice over.
    fn twist(&self, raster: &[i32]) -> Row {
        self.blend(|first| {
            let w = self.width;
            let [a, b, c, d] = [first + w + 1, first + w - 1, first - w + 1, first - w - 1].map(|i| &raster[i..i + HALF]);
            from_fn(|i| 0.25 * ((a[i] - b[i]) as f32 - (c[i] - d[i]) as f32))
        })
    }
    /// The parent's samples before and after each of eight columns.
    #[inline(always)]
    fn beside(&self, column: usize) -> [[usize; 8]; 2] { [from_fn(|k| self.south + (column + k) / 2), from_fn(|k| self.north + (column + k).div_ceil(2))] }
    /// The sum of those two in a raster of bytes that may be empty.
    fn sum(&self, bytes: &[u8], column: usize) -> W {
        if bytes.is_empty() { return W::ZERO }
        let [before, after] = self.beside(column);
        W::each(|k| bytes[before[k]] as f32 + bytes[after[k]] as f32)
    }
}

/// Calls `work` with the climate, the number and the content of every row of a tile's raster.
fn rows<T: Send>(id: Id, world: &Map, raster: &mut [T], work: impl Fn(&mut Patch, usize, &mut [T]) + Sync) {
    let band = par::band(S * S, S);
    par::chunks(raster, band, |b, rows| {
        let mut patch = world.patch(id);
        for (row, content) in rows.chunks_exact_mut(S).enumerate() { work(&mut patch, b * band / S + row, content) }
    });
}

/// Places in the frame of the noise.
#[inline(always)]
fn framed(at: &Points) -> Points { let [x, y] = [at.x, at.y].map(|a| a.map(|x| x + ROOT * 0.5)); Points { x, y } }

/// Noise in waves of so many metres.
fn grain(salt: u64, p: &Points, wave: f64) -> W { each(salt, |k| [p.x[k] / wave, p.y[k] / wave]) }

/// The same on a lattice that lies aslant.
fn aslant(salt: u64, p: &Points, wave: f64) -> W { each(salt, |k| [(p.x[k] * 0.8 + p.y[k] * 0.6) / wave, (p.y[k] * 0.8 - p.x[k] * 0.6) / wave]) }

/// Metres by which sand rises where the ground bends so much eastwards, northwards and across both from one sample to the next. A survey has rounded off
/// the crests of dunes, whose sides run up to an even edge.
fn crest(east: W, north: W, twist: W) -> W {
    let (mean, half) = (0.5 * (east + north), 0.5 * (east - north));
    let apart = (half * half + twist * twist).sqrt();
    let [along, across] = [mean.lt(0.0).pick(mean + apart, mean - apart), mean.lt(0.0).pick(mean - apart, mean + apart)];
    0.25 * along - 0.3 * across
}

/// Opposite edges of the parent lattice. Only the loose skin beyond a 33° slope can move.
#[inline(always)]
fn slump(grade: W, bend: W, span: f32) -> W {
    let (repose, skin) = (0.65 * span, 0.40 * span);
    let slide = |a: W| (a - a.clamp(-repose, repose)).clamp(-skin, skin);
    slide(0.5 * bend - span * grade) + slide(0.5 * bend + span * grade)
}

/// Thirds of a cell to the nearest low bank, at most two cells.
fn dry(parent: &Tile, bank: i32, i: usize) -> f32 {
    let land = &parent.height;
    let wet = |i: usize| parent.water[i] >= land[i] - bank;
    let any = |around: [usize; 4]| around.into_iter().any(wet);
    if wet(i) { 0.0 } else if any([i - S, i - 1, i + 1, i + S]) { 3.0 } else if any([i - S - 1, i - S + 1, i + S - 1, i + S + 1]) { 4.0 } else { 6.0 }
}

/// Adds detail to a tile.
pub fn apply(parent: &Tile, id: Id, world: &Map, snow: &[i32], water: &[i32], height: &mut [i32]) {
    rows(id, world, height, |patch, line, row| work(parent, id, patch, snow, water, line, row));
}

fn work(parent: &Tile, id: Id, patch: &mut Patch, snow: &[i32], water: &[i32], line: usize, height: &mut [i32]) {
    let (land, scale, level, cell) = (&parent.height, &SCALES[(id.level - DRAINED - 1) as usize], id.level as u64, id.cell() as f32);
    let span = cell as f64;
    // Keep dunes off the low bank as well as the channel.
    let bank = mm(stream::BANK_GRADE * parent.id.cell() as f32);
    let (settled, snowy) = (cover::settled(id), !snow.is_empty());
    let (one, slope_scale) = (W::all(1.0), 1.0 / (8e3 * cell));
    let weave = weave(id.parent_offset(), line, S);
    let ([rise_x, rise_y], [bend_x, bend_y]) = (weave.rise(land), weave.bend(land));
    let twist = patch.sandy.then(|| weave.twist(land));
    let packed = snowy.then(|| weave.copy(snow));
    let drift = (snowy && scale.banks > 0.0).then(|| weave.rise(snow));
    let mut heights = padded(height, 0);
    let wet = if water.is_empty() { [DRY; ROW] } else { padded(&water[line * S..][..S], DRY) };
    for column in (0..S).step_by(8) {
        let mut ground = I::load(&heights[column..]);
        // The parent's samples before and after each of the child's.
        let [before, after] = weave.beside(column);
        let (dx, dy) = (rise_x.at(column) * slope_scale, rise_y.at(column) * slope_scale);
        let slope = (dx * dx + dy * dy).sqrt();
        if scale.beach {
            let z = ground.float();
            let low = z.abs().lt(5000.0) & slope.lt(0.3);
            if low.any() {
                let salt = weave.sum(&parent.salt, column) / 510.0;
                ground = low.choose((z * (1.0 - 0.7 * salt * (1.0 - z.abs() / 5000.0))).int(), ground);
                ground.store(&mut heights[column..]);
            }
        }
        let above = ground.gt(I::ZERO) | !I::load(&wet[column..]).is(I::all(DRY));
        if !above.any() { continue }

        let at = id.points(column, line, HALO);
        patch.enter(&at);
        let p = framed(&at);
        let elevation = ground.float() * 1e-3;
        let (temperature, chill) = (patch.heights.temperature(elevation), patch.heights.chill(elevation));
        let loose = patch.sand;
        let sand = loose * slope.ramp(1.3, 0.55);
        let ice = chill.ramp(SNOWLINE, SNOWLINE - 3.0);
        let frozen = ice.gt(0.0).any();
        // A few metres of snow bury the roughness of the bed under them.
        let pack = if !settled { snowpack(chill, slope / patch.clings(chill)) } else { packed.as_ref().map_or(W::ZERO, |row| row.at(column) / 2e3) };
        let climbs = slope.gt(0.0);
        let direction = [climbs.pick(dx / slope, one).array(), climbs.pick(dy / slope, W::ZERO).array()];
        // How far the ground beside a point stands above it, in metres.
        let (bend_x, bend_y) = (bend_x.at(column) / 2e3, bend_y.at(column) / 2e3);
        let mut lift = W::ZERO;

        // Rock stands out of the snow in a few great systems, where a mountain steepens or breaks over. Finer
        // ground only carries on what its parent bares.
        let mut rocky = W::ZERO;
        if frozen && settled {
            // The outermost column of the parent does not know its own slope, so look no further than one cell.
            let least = if !snowy { W::ZERO } else {
                W::each(|k| { let (i, j) = (before[k], after[k]); snow[i].min(snow[i - 1]).min(snow[j + 1]).min(snow[i - S]).min(snow[j + S]) as f32 })
            };
            rocky = ice * (1.0 - least / 1e3) * slope.ramp(0.45, 0.75);
        } else if frozen {
            let system = grain(CRAGS, &p, 640.0) + 0.4 * each(CRAGS, |k| [p.x[k] / 190.0 + 5.3, p.y[k] / 190.0]);
            let convex = -(bend_x + bend_y) / cell;
            rocky = ice * (system + 0.5 * slope.ramp(0.40, 0.80) + 0.25 * convex.ramp(0.0, 0.4)).step(1.12, 1.30);
        }
        // Frost splits off whatever stands alone, so that no block ends in a point.
        if frozen && cell <= 8.0 {
            let peak = bend_x.max(bend_y);
            lift = slope.lt(3.0).pick(0.65 * ice * peak.atmost(0.0) * (-peak / cell).ramp(0.10, 0.30), W::ZERO);
        }
        let bare = 1.0 - 0.82 * pack * (1.0 - rocky) * ramp(cell, 8.0, 2.0);
        let mut warp = [W::ZERO; 2];
        let exposure = elevation.abs().ramp(0.5, 12.0) * (0.55 + 0.45 * patch.rain.ramp(0.23, 1.0).max(slope.ramp(0.08, 0.26))) * (1.0 - 0.83 * sand);
        if exposure.gt(0.0).any() {
            let (broad, fine) = (grain(HUMMOCKS + level, &p, 5.5 * span), aslant(HOLLOWS + level, &p, 0.62 * (5.5 * span)));
            if scale.frost { warp = [1.4 * (broad - 0.5) * exposure, 0.9 * (fine - 0.5) * exposure] }
            let bumps = (broad - 0.5) * 1.15 + (fine - 0.5) * 0.65;
            if cell <= 1.0 {
                let banks = if parent.water.is_empty() { one } else {
                    let ground = ground.array();
                    W::each(|k| metres(ground[k].saturating_sub(parent.water[before[k]]))).ramp(3.0, 9.0)
                };
                // Exchange across the unchanged parent edges, fading out under snow, sand and along the water.
                let scree = slump(dx, bend_x, 2.0 * cell) + slump(dy, bend_y, 2.0 * cell);
                lift += scree * (1.0 / 16.0) * bare * (1.0 - sand) * exposure * banks;
            }
            // Plains are smooth at every scale.
            lift += bumps * scale.micro * patch.traits.roughness * (0.22 + 2.89 * slope.ramp(0.0, 0.26)) * exposure * bare;
        }

        // Chutes down the fall line part a great wall into buttresses before its beds show. Desert rain and
        // avalanches cut broad, shallow ones into gentler ranges too.
        if cell >= 4.0 {
            let ranges = if cell < 16.0 { W::ZERO } else { loose * (0.35 * slope.ramp(0.16, 0.45)) + 0.60 * ice * slope.ramp(0.25, 0.55) };
            let cut = slope.ramp(0.62, 1.20).max(ranges).max(0.45 * rocky) * bare * (1.0 - sand);
            if cut.gt(0.0).any() { lift -= 1.5 * cell * cut * down_slope(CHUTES + level, &p, 7.0 * span, &direction).step(0.50, 0.68) }
        }

        // Sand buries the beds of all but the steepest desert walls.
        let clear = bare * (1.0 - loose * slope.ramp(2.0, 1.5));
        if cell <= 8.0 && patch.layered.any() {
            let (hold, share) = (held(patch, parent, &weave, column, elevation, temperature), clear * lasting(bend_x, bend_y, cell));
            lift += layers(patch, &at, elevation, slope, hold, share, land, &weave, column, 8.0 * cell, cell);
        }
        let threshold = 0.58 - 0.20 * rocky + 0.58 * loose - patch.traits.rock_bias;
        let massive = slope.gt(threshold) & !patch.layered;
        if scale.strata && massive.any() {
            let fade = massive.pick(slope.ramp(threshold, threshold + 0.25) * clear, W::ZERO);
            let shown = (above & !fade.is(0.0)).bits();
            if shown != 0 {
                lift = W::each(|k| {
                    if shown >> k & 1 == 0 { return lift.lane(k) }
                    let wall = Wall {
                        at: [at.x[k], at.y[k], elevation.lane(k) as f64], slope: slope.lane(k), grade: [dx.lane(k), dy.lane(k)],
                        ice: ice.lane(k), rocky: rocky.lane(k), fade: fade.lane(k),
                    };
                    wall.raise(cell, lift.lane(k))
                });
            }
        }

        if sand.gt(0.0).any() {
            let edge = if cell < 8.0 { W::ZERO } else { crest(bend_x, bend_y, twist.as_ref().map_or(W::ZERO, |row| row.at(column) / 2e3)) };
            lift += sand * (edge + 0.125 * (slump(dx, bend_x, 2.0 * cell) + slump(dy, bend_y, 2.0 * cell)));
        }
        if !matches!(scale.sand, Sand::None) && sand.gt(0.0).any() {
            let clearance = if parent.water.is_empty() { one } else { W::each(|k| (dry(parent, bank, before[k]) + dry(parent, bank, after[k])) / 12.0) };
            lift += drifted(level, scale.sand, &p, cell, slope) * sand * clearance;
        }
        if scale.banks > 0.0 && settled {
            // Rock stands proud of the pack. Snow banks up above it, and leaves a hollow in its lee.
            let [east, north] = drift.as_ref().map_or([W::ZERO; 2], |rows| [0, 1].map(|k| rows[k].at(column) / (8e3 * cell) * W::of(direction[k])));
            let clear = pack.step(0.30, 0.05) * temperature.ramp(0.0, -2.0);
            lift = climbs.pick(lift + scale.banks * (0.5 * clear + (9.0 * (east + north)).clamp(-0.6, 0.6)), lift);
        }
        if pack.gt(0.0).any() {
            // It settles into the hollows of what it falls on.
            lift += pack * FILL * (bend_x + bend_y).atleast(0.0);
            // Drifts need something to form behind. On level ground the wind lays them low, and cuts what it has laid.
            let sheltered = if scale.snow == Snow::Sastrugi { one } else { 0.05 + 0.95 * slope.ramp(0.03, 0.25) };
            lift += cell * pack * sheltered * blown(level, scale.snow, &p, cell, slope);
            if scale.runnels > 0.0 { lift -= cell * pack * scale.runnels * runnel(level, &p, cell, slope, &direction) }
            if scale.slides { lift += pack * (slide(level, &p, slope, &direction) + lip(&p, slope)) }
        }
        let cracked = temperature.lt(0.0) & slope.lt(0.1) & ice.lt(1.0);
        if scale.frost && cracked.any() {
            let corner = [id.x, id.y].map(|n| n as i64 * N as i64 - HALO as i64);
            let edge = W::each(|k| {
                if !cracked.lane(k) { return 0.0 }
                polygon_edge([corner[0] + (column + k) as i64, corner[1] + line as i64], [warp[0].lane(k), warp[1].lane(k)])
            });
            lift -= 0.22 * edge.ramp(1.5, 0.0) * temperature.ramp(0.0, -2.0) * slope.ramp(0.1, 0.04) * (1.0 - ice);
        }
        let z = ground + I::of(mms(lift));
        // Far from the sea nothing dips below it.
        let inland = ground.gt(I::ZERO) & weave.sum(&parent.salt, column).is(0.0);
        above.choose(inland.choose(z.max(I::all(1)), z), ground).store(&mut heights[column..]);
    }
    height.copy_from_slice(&heights[..S]);
}

/// Cut the shape as sharp as the new cells allow, carrying on the relief of its parent and what grew in these cells.
pub fn weather(parent: &Tile, id: Id, world: &Map, raw: &[i32], shaped: &[f32], height: &[i32], original: &[i32]) -> Vec<i32> {
    let cell = id.cell() as f32;
    let inset = relief::MARGIN - HALO;
    let mut etch = if parent.etch.is_empty() { vec![0; S * S] } else { tile::subdivide(&parent.etch, id, S) };
    rows(id, world, &mut etch, |patch, line, row| {
        for column in (0..S).step_by(8) {
            let i = (line + inset) * relief::W + column + inset;
            let j = line * S + column;
            let own = W::of(tile::window(shaped, j));
            if !own.gt(0.0).any() { row[column..(column + 8).min(S)].fill(0); continue }
            patch.enter(&id.points(column, line, HALO));
            let grade = |d| (eight(raw, i + d) - eight(raw, i - d)) / (2.0 * cell);
            let (dx, dy) = (grade(1), grade(relief::W));
            let steep = (dx * dx + dy * dy).sqrt();
            // A dune keeps its ripples. Coarser dunes would bury the crest.
            let rock = (1.0 - patch.sand * steep.ramp(1.8, 1.0)).atleast(if cell < 1.0 { 0.85 } else { 0.0 });
            let bare = 0.22 + 0.78 * steep.step(0.4, 1.15);
            let lift = (eight(height, j) - eight(original, j)).clamp(-1.4 * cell, 1.4 * cell);
            let bumps = own * (eight(row, column) + lift * rock * bare);
            for (a, b) in row[column..].iter_mut().zip(mms(bumps)) { *a = b }
        }
    });
    etch
}

/// Lays the beds of layered rock on ground that was measured, whose cells tell of none lower than `COARSEST`.
pub fn beds(parent: &Tile, id: Id, world: &Map, shaped: &[f32], height: &mut [i32]) {
    let cell = id.cell() as f32;
    if 8.0 * cell > COARSEST { return }
    let offset = id.parent_offset();
    rows(id, world, height, |patch, line, row| {
        let (weave, shore) = (weave(offset.map(|o| o + relief::MARGIN - HALO), line, relief::W), weave(offset, line, S));
        let ([rise_x, rise_y], [bend_x, bend_y]) = (weave.rise(&parent.uncut), weave.bend(&parent.uncut));
        for column in (0..S).step_by(8) {
            let at = id.points(column, line, HALO);
            patch.enter(&at);
            if !patch.layered.any() { continue }
            let elevation = eight(row, column);
            let (dx, dy) = (rise_x.at(column), rise_y.at(column));
            let slope = (dx * dx + dy * dy).sqrt() / (8e3 * cell);
            let hold = held(patch, parent, &shore, column, elevation, patch.heights.temperature(elevation));
            let mut share = lasting(bend_x.at(column) / 2e3, bend_y.at(column) / 2e3, cell);
            if !shaped.is_empty() { share = share * (1.0 - W::of(tile::window(shaped, line * S + column))) }
            raise(&mut row[column..], layers(patch, &at, elevation, slope, hold, share, &parent.uncut, &weave, column, COARSEST, cell));
        }
    });
}

/// Lifts the first eight samples of a row that lie above the sea.
#[inline(always)]
fn raise(height: &mut [i32], lift: W) { for (z, lift) in height.iter_mut().zip(mms(lift)) { if *z > 0 { *z += lift } } }

/// Whether the slope at eight points lasts from one of the parent's samples to the next, as it does not at a brink or the foot of a wall.
#[inline(always)]
fn lasting(bend_x: W, bend_y: W, cell: f32) -> W { ((bend_x.abs() + bend_y.abs()) / cell).ramp(1.5, 0.6) }

/// The steepest that soil lies at eight points. Waves leave none on a rocky shore.
fn held(patch: &Patch, parent: &Tile, weave: &Weave, column: usize, elevation: W, temperature: W) -> W {
    let hold = patch.hold(temperature, elevation);
    if parent.salt.is_empty() || !elevation.lt(13.0).any() { return hold }
    hold + (0.12 - hold) * shores::washed(weave.sum(&parent.salt, column) / 510.0, weave.sum(&parent.rocky, column) / 2.0, elevation)
}

/// Metres of the greatest beds that ground is not measured finely enough to show.
const COARSEST: f32 = 16.0;

/// Metres by which layered rock stands out at eight points, in beds and upright blocks from `coarsest` down to eight cells, of which a `share` shows.
/// Each point lies between the samples beside it of a `parent`'s raster.
#[allow(clippy::too_many_arguments)]
fn layers(patch: &Patch, at: &Points, elevation: W, slope: W, hold: W, share: W, parent: &[i32], weave: &Weave, column: usize, coarsest: f32, cell: f32) -> W {
    let steep = patch.layered & slope.gt(hold - EARLY) & share.gt(0.0);
    if !steep.any() { return W::ZERO }
    let [before, after] = weave.beside(column);
    share * W::each(|k| {
        if !steep.lane(k) { return 0.0 }
        let (first, hold, own) = (slope.lane(k), hold.lane(k), elevation.lane(k));
        let mut place = joints::stray([at.x[k], at.y[k], own as f64], true).at;
        let (mut out, mut aside, mut grade, mut size) = (0.0, 0.0, first, coarsest);
        while size >= 8.0 * cell {
            let b = joints::block(place, size as f64, true);
            // On a wall whose cells each drop past half a block, blocks would stand up as spikes.
            aside += 0.2 * size * (joints::roll(b.id, 4) - 0.5) * (2.0 - 4.0 * first * cell / size).clamp(0.0, 1.0);
            let (up, then) = b.step(grade, hold);
            place[2] += up as f64;
            out += up;
            grade = then;
            size *= 0.5;
        }
        // The blocks of a wall stand back or forth, but none higher than what lies around it.
        if first <= 1.0 { return out }
        let around = [before[k] - 1, before[k] - weave.width, after[k] + 1, after[k] + weave.width].map(|i| parent[i]);
        let [low, high] = [around.into_iter().min(), around.into_iter().max()].map(|z| metres(z.unwrap()) - own);
        let bare = hold.max(1.0);
        out + (first * aside * ramp(first, bare, bare + 1.0)).clamp(low.min(0.0), high.max(0.0))
    })
}

/// Rock steep enough to show its beds.
struct Wall {
    at: [f64; 3],
    slope: f32,
    grade: [f32; 2],
    ice: f32,
    rocky: f32,
    fade: f32,
}

impl Wall {
    /// The exposed part of a block and its joints.
    fn raise(&self, cell: f32, lift: f32) -> f32 {
        let &Wall { slope, ice, fade, grade, .. } = self;
        let wall = ramp(slope, 0.65, 1.30);
        let stray = joints::stray(self.at, false);
        let wandered = stray.at;
        // What stands as a wall already would grow into spires.
        let broken = self.rocky * if cell >= 8.0 { ramp(slope, 1.30, 0.85) } else { 0.55 };
        let mut out = lift;
        if wall > 0.0 && (2.0..=8.0).contains(&cell) {
            // Weather recesses a face into the joints that cross it. Below, their mouths feed the cones of scree.
            let normal = [-grade[0] / slope, -grade[1] / slope, 0.0];
            out -= 0.68 * cell * slope.min(2.6) * wall * fade * joints::gully(&joints::panel(wandered), normal);
        }
        // Slabs of four cells part along the joints that the shader cracks them at. Each stands
        // a little proud or recessed, and leans.
        let size = 4.0 * cell;
        let slab = joints::block(wandered, size as f64, false);
        out += fade * (0.28 + 0.52 * wall) * slab.sheet(grade, cell);
        // Frost has broken up all that stands out of the snow.
        let quiet = size < 16.0 && ice < 0.5 && stray.kinds()[0] < 0.5;
        let lean = [0, 1].map(|k| (joints::roll(slab.id, k as u32 + 1) - 0.5) * (wandered[k] - slab.centre[k]).clamp(-size as f64, size as f64) as f32);
        let shift = (joints::roll(slab.id, 4) - 0.5) * cell * (0.55 + 1.25 * wall) + (lean[0] + lean[1]) * (0.25 + 0.55 * wall);
        // The great blocks only hint at themselves, since a height field rounds them into lumps. A wall shows none that its cells step over.
        let share = (if quiet { 0.15 } else if cell >= 4.0 { 0.35 } else { 1.0 }) * (2.0 - slope).clamp(0.0, 1.0);
        let edge = slab.gap[0].abs().min(slab.gap[1].abs()).min(slab.gap[2].abs());
        let seam = 1.0 - smoothstep(ramp(edge, 0.0, 1.2 * cell));
        let whole = if cell > 1.0 { 1.0 - ice * seam } else { 1.0 - 0.30 * seam };
        if cell <= 1.0 { out -= 0.16 * cell * seam * wall * share * fade }
        out += shift * share * fade * whole;
        // The top of a block lies flatter than the slope that it breaks, and its shoulders are square.
        let tread = grade[0] * (slab.centre[0] - wandered[0]) as f32 + grade[1] * (slab.centre[1] - wandered[1]) as f32;
        out + 0.6 * broken * fade * whole * tread.clamp(-0.5 * size, 0.5 * size)
    }
}

/// The level whose cells first resolve the hollow around a trunk.
const WELLS: u8 = 18;
/// How far the drift behind a trunk runs, in radii of its hollow.
const TAIL: f32 = 2.6;

/// Radius of the hollow around the trunk of a crown.
#[inline(always)]
fn hollow(crown: f32) -> f32 { (0.62 * crown).min(3.4) }

/// How far around a trunk its crown changes the snow.
pub fn drift_reach(crown: f32) -> f32 { TAIL * hollow(crown) }

/// The samples of a tile's raster within `span` of a coordinate on it.
#[inline(always)]
fn cells(at: f32, span: f32) -> Range<usize> { (at - span).max(0.0) as usize..((at + span).max(-1.0) + 1.0).min(S as f32) as usize }

/// Boughs shed their snow in a ring and keep it off the foot of the trunk. Wind packs a tail behind it.
pub fn tree_wells(id: Id, world: &Map, crowns: &[Crown], height: &mut [i32]) {
    if id.level != WELLS || crowns.is_empty() { return }
    let lowest = mm(world.snows(id) - (THAW - SNOWLINE) / LAPSE - 1.0);
    if height.iter().all(|&z| z < lowest) { return }
    let (cell, side, halo) = (id.cell() as f32, id.side() as f32, HALO as f32);
    // How deep each sample sinks and how high it is heaped, and a bit per eight samples in each row.
    let mut lifts = vec![[0.0f32; 2]; S * S];
    let mut touched = [0u64; S];
    for crown in crowns.iter().filter(|c| c.shade > 0.0) {
        let reach = hollow(crown.radius);
        // Tiles beyond the parent's edge do not know its trees.
        let (east, north) = (crown.x + (id.x & 1) as f32 * side, crown.y + (id.y & 1) as f32 * side);
        if east.min(2.0 * side - east).min(north.min(2.0 * side - north)) <= TAIL * reach + halo * cell { continue }
        let (u, v, span) = (crown.x / cell + halo, crown.y / cell + halo, reach / cell);
        let columns = cells(u, TAIL * span);
        if columns.is_empty() { continue }
        for row in cells(v, TAIL * span) {
            touched[row] |= (1 << columns.end.div_ceil(8)) - (1 << (columns.start / 8));
            for (column, [deepest, highest]) in columns.clone().zip(&mut lifts[row * S + columns.start..]) {
                let (dx, dy) = (column as f32 - u, row as f32 - v);
                let t = (dx * dx + dy * dy).sqrt() / span;
                let along = (-0.97 * dx + 0.26 * dy) / span;
                let side = (0.26 * dx + 0.97 * dy) / span;
                let tail = ramp(along, 0.5, 1.0) * ramp(along, TAIL, 1.1) * ramp(side.abs(), 0.55, 0.0);
                *highest = highest.max(0.13 * reach * smoothstep(tail));
                if t < 1.0 {
                    *deepest = deepest.max(0.27 * reach * (1.0 - smoothstep(ramp(t, 0.12, 0.66))));
                    *highest = highest.max(0.10 * reach * (ramp(t, 0.42, 0.70) * ramp(t, 1.0, 0.70)));
                }
            }
        }
    }
    let mut patch = world.patch(id);
    for (row, mut blocks) in touched.into_iter().enumerate() {
        while blocks != 0 {
            let column = 8 * blocks.trailing_zeros() as usize;
            blocks &= blocks - 1;
            let lift = W::each(|k| if column + k < S { let [deepest, highest] = lifts[row * S + column + k]; highest - deepest } else { 0.0 });
            pile(id, &mut patch, row, column, height, lift, |_, chill| snowpack(chill, W::ZERO));
        }
    }
}

/// Lifts the ground of eight samples of a row by the share of `lift` that their climate and temperature allow.
fn pile(id: Id, patch: &mut Patch, row: usize, column: usize, height: &mut [i32], lift: W, share: impl Fn(&Patch, W) -> W) {
    if lift.is(0.0).every() { return }
    let line = &mut height[row * S..][column..S];
    patch.enter(&id.points(column, row, HALO));
    raise(line, lift * share(patch, patch.heights.chill(eight(line, 0))));
}

/// Wind scours a hollow round the front of a desert stone, and lays a tail behind it.
pub fn tails(parent: &Tile, id: Id, world: &Map, height: &mut [i32]) {
    let mut patch = world.patch(id);
    if !patch.sandy { return }
    // Shares of the height of a stone.
    let length = 6.0;
    let (cell, side, halo) = (id.cell() as f32, parent.id.side() as f32, HALO as f32);
    for &stone in parent.plants.iter().filter(|&&p| PROFILES[species_of(p) as usize].form == Form::Boulder) {
        let tall = height_of(stone);
        let reach = length * tall;
        // Tiles beyond the parent's edge do not know its stones.
        let edge = stone.x.min(side - stone.x).min(stone.y.min(side - stone.y));
        if tall < 1.2 * cell || edge <= reach + halo * cell { continue }
        let u = (stone.x - (id.x & 1) as f32 * id.side() as f32) / cell + halo;
        let v = (stone.y - (id.y & 1) as f32 * id.side() as f32) / cell + halo;
        let columns = cells(u, reach / cell);
        for row in cells(v, reach / cell) {
            let dy = (row as f32 - v) * cell / tall;
            for start in columns.clone().step_by(8) {
                let lift = W::each(|k| {
                    if start + k >= columns.end { return 0.0 }
                    let dx = ((start + k) as f32 - u) * cell / tall;
                    let along = dx * -0.968 + dy * 0.25;
                    let side = dx * 0.25 - dy * -0.968;
                    let t = (along / length).max(0.0);
                    let width = 1.15 * (1.0 - 0.8 * t);
                    let tail = ramp(along, -0.2, 0.8) * m32::pow((1.0 - t).max(0.0), 1.4) * ramp((side / width).abs(), 1.0, 0.1);
                    let far = m32::hypot(dx, dy);
                    let front = ramp(far, 0.4, 0.9) * ramp(far, 2.2, 1.1) * ramp(along / far.max(0.1), 0.35, -0.5);
                    0.42 * smoothstep(tail) - 0.17 * smoothstep(front)
                });
                pile(id, &mut patch, row, start, height, lift * tall, |patch, _| patch.sand);
            }
        }
    }
}

/// Noise drawn out along the fall line.
fn down_slope(salt: u64, p: &Points, wave: f64, direction: &[[f32; 8]; 2]) -> W {
    (-3..=3).fold(W::ZERO, |sum, step| {
        let along = 0.9 * wave * step as f64;
        sum + each(salt, |k| [(p.x[k] + direction[0][k] as f64 * along) / wave, (p.y[k] + direction[1][k] as f64 * along) / wave])
    }) / 7.0
}

/// How far lying snow covers the ground. It slides off slopes much over 45°.
#[inline(always)]
fn snowpack(chill: W, slope: W) -> W { chill.ramp(THAW, SNOWLINE - 1.0) * slope.ramp(1.15, 0.72) }

/// How deep a track runs here, from 0 to 1. Averaging noise along the fall line draws it out.
fn runnel(level: u64, p: &Points, cell: f32, slope: W, direction: &[[f32; 8]; 2]) -> W {
    let steep = slope.ramp(0.32, 0.62);
    if !steep.gt(0.0).any() { return W::ZERO }
    let loose = steep * grain(SLUFFS, p, 61.0).ramp(0.34, 0.60);
    if !loose.gt(0.0).any() { return W::ZERO }
    loose * down_slope(SLUFFS + level, p, 4.5 * cell as f64, direction).step(0.50, 0.64)
}

/// Metres that an old slide has cut out of a slope and banked up along its path, or dropped in blocks at its foot.
fn slide(level: u64, p: &Points, slope: W, direction: &[[f32; 8]; 2]) -> W {
    if slope.lt(0.16).every() { return W::ZERO }
    let slid = slope.lt(0.16).pick(W::ZERO, each(SLUFFS, |k| [p.x[k] / 170.0 + 9.3, p.y[k] / 170.0]).ramp(0.34, 0.48));
    if !slid.gt(0.0).any() { return W::ZERO }
    let path = down_slope(SLUFFS, &Points { x: p.x.map(|x| x + 511.0), y: p.y }, 21.0, direction);
    let floor = path.step(0.535, 0.575);
    let bank = path.ramp(0.495, 0.535) * path.ramp(0.575, 0.535);
    let steep = slope.ramp(0.34, 0.52);
    slid * (steep * (0.6 * bank - floor) + (1.0 - steep) * floor * (0.2 + 0.6 * grain(SLUFFS + level, p, 4.6).ramp(0.35, 0.80)))
}

/// Metres downwind and across the wind that moves the snow.
#[inline(always)]
fn windward(p: &Points) -> [[f64; 8]; 2] { [from_fn(|k| -0.97 * p.x[k] + 0.26 * p.y[k]), from_fn(|k| 0.26 * p.x[k] + 0.97 * p.y[k])] }

/// Metres of a drift that rises gently with the wind and breaks off in a lip. Each runs a few tens of
/// metres across the wind and dies out.
fn lip(p: &Points, slope: W) -> W {
    let [along, across] = windward(p);
    // The same ground is scoured or loose at every level.
    let height = each(GUSTS, |k| [along[k] / 58.0 + 3.7, across[k] / 74.0]).ramp(0.38, 0.58) * slope.ramp(0.9, 0.5);
    if !height.gt(0.0).any() { return W::ZERO }
    let bend = each(GUSTS, |k| [along[k] / 47.0, across[k] / 29.0 + 5.1]).array();
    let phase = W::each(|k| over(along[k] / 27.0 + 1.6 * bend[k] as f64) as f32);
    1.9 * height * phase.step(0.0, 0.84) * phase.ramp(1.0, 0.86) * slope.ramp(0.03, 0.2)
}

/// How far wind lifts the surface of the snow, in cells.
fn blown(level: u64, form: Snow, p: &Points, cell: f32, slope: W) -> W {
    let [along, across] = windward(p);
    match form {
        Snow::Drifts(height) => {
            let wave = 12.0 * cell as f64;
            let bend = each(GUSTS + level, |k| [along[k] / (3.1 * wave), across[k] / (1.7 * wave)]).array();
            let u: [f64; 8] = from_fn(|k| along[k] / wave + 1.3 * bend[k] as f64);
            let v: [f64; 8] = from_fn(|k| across[k] / (2.3 * wave) - 0.6 * bend[k] as f64);
            // Each crest leans downwind over a shorter lee side.
            let sheet = each(DRIFTS + level, |k| [u[k], v[k]]).array();
            let bank = each(DRIFTS + level, |k| [u[k] - 0.42 * sheet[k] as f64, v[k]]);
            height * (bank * bank - 0.3)
        }
        Snow::Sastrugi => {
            let wave = 5.2 * cell as f64;
            let bend = each(GUSTS + level, |k| [along[k] / (5.0 * wave), across[k] / (2.6 * wave)]).array();
            let u: [f64; 8] = from_fn(|k| along[k] / (1.7 * wave));
            let v: [f64; 8] = from_fn(|k| across[k] / wave + 1.9 * bend[k] as f64);
            let nose = each(DRIFTS + level, |k| [u[k], v[k]]).array();
            let ridge = each(DRIFTS + level, |k| [u[k] + 0.38 * nose[k] as f64, v[k]]).array();
            // Drifted over, no crest folds like a tent.
            let ridge = W::each(|k| 1.12 - m32::hypot(2.0 * ridge[k] - 1.0, 0.24));
            // Wind works every slope that holds its snow, and the bare crust hardest.
            let scoured = each(GUSTS, |k| [along[k] / 95.0, across[k] / 41.0]).step(0.32, 0.58);
            let hard = (0.38 + 0.62 * scoured) * slope.ramp(0.95, 0.55);
            let carved = 1.35 * hard * (ridge * ridge - 0.3);
            // Loose snow rolls into clods and heaps at the foot of the slope that it slid down.
            let run = grain(SLUFFS, p, 23.0);
            let loose = (slope.ramp(0.25, 0.40) * run.ramp(0.40, 0.68)).max(run.ramp(0.70, 0.86)) * slope.ramp(0.70, 0.45);
            if !loose.gt(0.0).any() { return carved }
            carved + 0.40 * loose * aslant(SLUFFS + level, p, 3.4 * cell as f64).step(0.38, 0.86)
        }
    }
}

/// Metres of sand piled on fully loose ground.
fn drifted(level: u64, form: Sand, p: &Points, cell: f32, slope: W) -> W {
    match form {
        Sand::None => W::ZERO,
        Sand::Dunes { spacing, aspect, turn } => {
            // The desert wind blows from the west, so that the lee lies in shade from noon on.
            let along: [f64; 8] = from_fn(|k| (p.x[k] - turn * p.y[k]) / spacing);
            let across: [f64; 8] = from_fn(|k| (turn * p.x[k] + p.y[k]) / spacing);
            let bend = each(DUNE_BEND + level, |k| [along[k] / 3.8, across[k] / 2.1]).array();
            let skew = each(CROSSWIND + level, |k| [along[k] * 0.69, across[k] * 1.1]).array();
            let u: [f64; 8] = from_fn(|k| along[k] + 1.45 * bend[k] as f64 + 0.43 * skew[k] as f64);
            let v: [f64; 8] = from_fn(|k| across[k] / 2.6 - 0.5 * bend[k] as f64);
            // They stand on open sand, but not on the level pans between great dunes. Only broad ramps keep them whole.
            let open = slope.ramp(0.008, 0.03) * slope.ramp(0.35, 0.09);
            let supply = each(SAND_COVER + level, |k| [along[k] / 4.0, across[k] / 4.3]).ramp(0.20, 0.55) * open;
            // Sand climbs to a sharp crest and slides down the lee, over two cells or more, and
            // eases out at both feet. Each crest rises, sinks and ends along its length, and its low ends run
            // on ahead.
            let crest = each(RIPPLES + level, |k| [0.55 * u[k], 0.8 * v[k]]).ramp(0.24, 0.72);
            let phase = W::each(|k| over(u[k] - 0.45 * crest.lane(k) as f64) as f32);
            let height = aspect * crest * supply;
            let lee = (height / 0.40).atleast(2.0 * cell / spacing as f32);
            let rise = (phase / (1.0 - lee)).min((1.0 - phase) / lee);
            spacing as f32 * height * rise * (0.35 + 0.65 * rise)
        }
        Sand::Ripples => {
            let wave = 8.0 * cell as f64;
            let bend = grain(RIPPLES + level, p, 4.0 * wave).array();
            let phase = W::each(|k| over((p.x[k] * -0.97 + p.y[k] * 0.26) / wave + 0.5 * bend[k] as f64) as f32);
            0.18 * cell * (2.0 * phase.min(1.0 - phase) - 0.5)
        }
    }
}

/// The two nearest frost polygons, warped by the hummocks. Subtract the lattice origin before narrowing.
fn polygon_edge(point: [i64; 2], warp: [f32; 2]) -> f32 {
    const BLOCK: i64 = 12;
    let [column, row] = from_fn(|k| ((point[k] as f64 + warp[k] as f64) / BLOCK as f64).floor() as i64);
    let (mut nearest, mut second) = (f32::MAX, f32::MAX);
    for j in row - 1..=row + 1 {
        for i in column - 1..=column + 1 {
            let seed = unit2(hash(FROST, i, j));
            let dx = (i * BLOCK - point[0]) as f32 + seed[0] * BLOCK as f32 - warp[0];
            let dy = (j * BLOCK - point[1]) as f32 + seed[1] * BLOCK as f32 - warp[1];
            let distance = dx * dx + dy * dy;
            (nearest, second) = (nearest.min(distance), second.min(distance.max(nearest)));
        }
    }
    (second.sqrt() - nearest.sqrt()) * 0.5
}
