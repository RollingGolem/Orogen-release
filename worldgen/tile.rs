//! Tile coordinates, output rasters, and geometry shared between levels.
use super::spatial::{Bounds, Points};
use super::{ecology, falls::Fall, map::Map, noise, relief::dunes, stream::Stream, walls};
use crate::catalog::layout::{self, HALO, N, ROOT, S};
use crate::catalog::simd::{I, W};
use crate::catalog::{records::Plant, rng};
use std::array::from_fn;

/// The level of a sample without inland water. The sea covers what lies below zero there.
pub const DRY: i32 = i32::MIN;
/// The level of dry ground in a basin that the sea does not reach, below any such ground.
pub const SUNK: i32 = -1_000_000;
/// Compass steps of a plant's uphill aspect.
pub const ASPECTS: u8 = 1 << layout::ASPECT_BITS;

/// Rasters hold millimetres.
#[inline(always)]
pub fn mm(metres: f32) -> i32 { (metres * 1e3).round() as i32 }
#[inline(always)]
pub fn metres(mm: i32) -> f32 { mm as f32 * 1e-3 }

/// Eight samples of a raster from one on. Those past its end are zero.
#[inline(always)]
pub fn window<T: Copy + Default>(raster: &[T], first: usize) -> [T; 8] {
    if let Some(all) = raster.get(first..first + 8) { return *all.as_array().unwrap() }
    let mut out = [T::default(); 8];
    if first < raster.len() { out[..raster.len() - first].copy_from_slice(&raster[first..]) }
    out
}
/// Eight samples of a raster from one on, in metres.
#[inline(always)]
pub fn eight(raster: &[i32], first: usize) -> W { I::of(window(raster, first)).float() * 1e-3 }
/// Eight levels of a raster of water from one on, in metres: the sea's where it holds no inland water.
#[inline(always)]
pub fn levels(raster: &[i32], first: usize) -> W { let z = I::of(window(raster, first)); z.is(I::all(DRY)).choose(I::ZERO, z).float() * 1e-3 }
/// The level of the water at a sample, or of the sea.
#[inline(always)]
pub fn level(mm: i32) -> i32 { if mm == DRY { 0 } else { mm } }

/// Metres in eight lanes as millimetres.
#[inline(always)]
pub fn mms(metres: W) -> [i32; 8] { (metres * 1e3).array().map(|z| noise::whole(z.round() as f64) as i32) }

/// Metres from the sheet's south-west corner, the frame of the fine noise fields.
#[inline(always)]
pub fn from_corner(x: f64, y: f64) -> [f64; 2] { [x + ROOT * 0.5, y + ROOT * 0.5] }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Id { pub level: u8, pub x: u32, pub y: u32 }

pub const TOP: Id = Id { level: 0, x: 0, y: 0 };

impl Id {
    #[inline(always)]
    pub fn side(self) -> f64 { ROOT / (1u64 << self.level) as f64 }
    #[inline(always)]
    pub fn cell(self) -> f64 { self.side() / N as f64 }
    /// South-west corner in metres of the sheet.
    #[inline(always)]
    pub fn origin(self) -> [f64; 2] { [self.x, self.y].map(|n| n as f64 * self.side() - ROOT * 0.5) }
    pub fn child(self, quadrant: u32) -> Id { Id { level: self.level + 1, x: self.x * 2 + (quadrant & 1), y: self.y * 2 + (quadrant >> 1) } }
    pub fn quadrant(self, x: f64, y: f64) -> u32 {
        let (o, half) = (self.origin(), self.side() * 0.5);
        (x >= o[0] + half) as u32 | ((y >= o[1] + half) as u32) << 1
    }

    /// Place on the sheet of a lattice sample in a raster with `margin` cells around the tile.
    #[inline(always)]
    pub fn point(self, column: usize, row: usize, margin: usize) -> [f64; 2] {
        let (o, cell) = (self.origin(), self.cell());
        [o[0] + (column as f64 - margin as f64) * cell, o[1] + (row as f64 - margin as f64) * cell]
    }
    /// The lattice samples of a row from a column on.
    #[inline(always)]
    pub fn points(self, column: usize, row: usize, margin: usize) -> Points {
        let (p, cell) = (self.point(column, row, margin), self.cell());
        Points { x: from_fn(|k| p[0] + k as f64 * cell), y: [p[1]; 8] }
    }
    pub fn halo_origin(self) -> [f64; 2] { self.point(0, 0, HALO) }

    /// Opposite corners of the tile, grown by `padding` metres.
    pub fn bounds(self, padding: f64) -> Bounds {
        let (o, side) = (self.origin(), self.side());
        Bounds { low: o.map(|z| z - padding), high: o.map(|z| z + side + padding) }
    }
    /// Whether a segment passes within `reach` metres of the tile's halo.
    pub fn touches(self, a: [f64; 2], b: [f64; 2], reach: f32) -> bool { self.bounds(HALO as f64 * self.cell() + reach as f64).overlaps(a, b) }

    /// Parent lattice point under the child's first halo sample.
    pub fn parent_offset(self) -> [usize; 2] { self.quadrant_offset(HALO) }
    #[inline(always)]
    pub fn quadrant_offset(self, padding: usize) -> [usize; 2] { [self.x, self.y].map(|n| (n as usize & 1) * (N / 2) + padding / 2) }
    /// The parent's samples around that of a child, in its column and row, in rasters with so many around either tile: south-west, south-east, north-west
    /// and north-east.
    #[inline(always)]
    pub fn between(self, column: usize, row: usize, margin: usize) -> [usize; 4] {
        let (from, stride) = (self.quadrant_offset(margin), N + 1 + 2 * margin);
        let (at, east, north) = ((from[1] + row / 2) * stride + from[0] + column / 2, column & 1, (row & 1) * stride);
        [at, at + east, at + north, at + east + north]
    }
}

#[derive(Default)]
pub struct Tile {
    pub id: Id,
    /// Millimetres above sea level, S × S, rows south to north.
    pub height: Vec<i32>,
    pub min: f32,
    pub max: f32,
    /// Levels of inland water in millimetres, `SUNK` in dry basins below the sea and `DRY` elsewhere. Empty where all of it is `DRY`.
    pub water: Vec<i32>,
    pub ground: Vec<u32>,
    /// Relief carried from one cut of a shape to the next, in millimetres.
    pub etch: Vec<i32>,
    /// Exposed caprock on shaped ground. Empty elsewhere.
    pub cap: Vec<u8>,
    /// Whether `ecology::clothe` makes the same ground again and no other tile reads it.
    pub spare: bool,
    pub plants: Vec<Plant>,
    /// The measured ground before channels are carved, with the rim that children read. From `DRAINED` on only some places have it.
    pub uncut: Vec<i32>,
    /// The levels of lakes and wide rivers alone, with that rim, where children may be measured, whose streams lie on their own ground.
    pub still: Vec<i32>,
    /// How far each sample's ground was measured at a finer place, out of 255. Empty where all of it grew.
    pub known: Vec<u8>,
    /// Which of those samples lie below the sea but not under it: 1, or 0. Only the parents of `DRAINED` tell, and those without any do not.
    pub low: Vec<u8>,
    /// How far spray and salt reach each sample, out of 255. Empty away from the sea.
    pub salt: Vec<u8>,
    /// How far waves have worn the shore near each sample to the rock, out of 255. Empty with the salt.
    pub rocky: Vec<u8>,
    pub shade: Vec<Crown>,
    pub canopy: Vec<u16>,
    pub streams: Vec<Stream>,
    pub falls: Vec<Fall>,
}

impl Tile {
    /// Ground and water elevations in metres, including the sea.
    pub fn surface_at(&self, x: f64, y: f64) -> [f32; 2] {
        let (o, cell) = (self.id.origin(), self.id.cell());
        let (column, row) = ((x - o[0]) / cell, (y - o[1]) / cell);
        [bilinear(&self.height, column, row), water_at(&self.water, column, row)]
    }

    /// Of all that the GPU gets of it, with the cover that it may lack.
    pub fn hash(&self, world: &Map) -> u64 {
        let clothed = self.ground.is_empty().then(|| ecology::clothe(self, world).ground);
        let ground = clothed.as_ref().unwrap_or(&self.ground);
        let mut hash = rng::mix((self.id.level as u64) << 56 ^ (self.id.x as u64) << 28 ^ self.id.y as u64);
        let mut add = |high: u32, low: u32| hash = rng::mix(hash ^ (high as u64) << 32 ^ low as u64);
        for (k, (&z, &g)) in self.height.iter().zip(ground).enumerate() {
            add(z as u32, self.water.get(k).map_or(DRY, |&w| w) as u32);
            add(g, self.canopy.get(k).map_or(0, |&c| c as u32));
        }
        for p in &self.plants { add(p.x.to_bits(), p.y.to_bits()); add(p.z.to_bits(), p.packed) }
        let mut line = |ends: [[f64; 2]; 2], shape: &[[f32; 2]]| {
            for end in ends.as_flattened() { let bits = end.to_bits(); add((bits >> 32) as u32, bits as u32) }
            for [a, b] in shape { add(a.to_bits(), b.to_bits()) }
        };
        // Named one by one, so that no field is left out.
        for &Stream { a, b, level, flow, dir, sea } in &self.streams { line([a, b], &[level, dir[0], dir[1], sea, [flow, 0.0]]) }
        for &Fall { a, b, level, share } in &self.falls { line([a, b], &[level, share]) }
        hash
    }
}

/// A plant's shade over smaller plants, in metres from the tile's south-west corner.
#[derive(Clone, Copy)]
pub struct Crown { pub x: f32, pub y: f32, pub radius: f32, pub shade: f32 }

/// A plant before it is packed.
#[derive(Clone, Copy)]
pub struct Planted {
    pub x: f32,
    pub y: f32,
    /// Elevation of the foot.
    pub z: f32,
    pub height: f32,
    pub species: u8,
    pub tint: u8,
    /// Compass step that faces uphill, and steps of `PITCH_STEP` that the plant leans.
    pub aspect: u8,
    pub pitch: u8,
}

const TALL: f32 = ((1u32 << layout::HEIGHT_BITS) - 1) as f32;

impl Planted {
    pub fn pack(&self) -> Plant {
        let units = ((self.height / layout::TALLEST).clamp(0.0, 1.0).sqrt() * TALL).round().clamp(1.0, TALL) as u32;
        let packed = units | (self.species as u32) << layout::SPECIES_SHIFT | (self.pitch as u32) << layout::PITCH_SHIFT
            | (self.tint as u32) << layout::TINT_SHIFT | (self.aspect as u32) << layout::ASPECT_SHIFT;
        Plant { x: self.x, y: self.y, z: self.z, packed }
    }
}

#[inline(always)]
pub fn species_of(p: Plant) -> u8 { layout::field(p.packed, layout::SPECIES_SHIFT, layout::SPECIES_BITS) as u8 }
/// Metres that the unit model is scaled by.
#[inline(always)]
pub fn height_of(p: Plant) -> f32 {
    let scale = layout::field(p.packed, 0, layout::HEIGHT_BITS) as f32 / TALL;
    scale * scale * layout::TALLEST
}
#[inline(always)]
pub fn pitch_of(p: Plant) -> u8 { layout::field(p.packed, layout::PITCH_SHIFT, layout::PITCH_BITS) as u8 }
#[inline(always)]
pub fn tint_of(p: Plant) -> u8 { layout::field(p.packed, layout::TINT_SHIFT, layout::TINT_BITS) as u8 }

/// A parent's raster of bytes on the lattice of its child.
pub fn halved(parent: &[u8], id: Id) -> Vec<u8> {
    let (offset, mut out) = (id.parent_offset(), Vec::with_capacity(S * S));
    for j in 0..S {
        let from = |row: usize| &parent[(offset[1] + row) * S + offset[0]..][..S / 2 + 1];
        let (south, north) = (from(j / 2), from(j.div_ceil(2)));
        out.extend((0..S).map(|i| {
            let (w, e) = (i / 2, i.div_ceil(2));
            (south[w] as u32 + south[e] as u32 + north[w] as u32 + north[e] as u32 + 2 >> 2) as u8
        }));
    }
    out
}

/// Between the samples around a point. Coordinates stay exact, so that it falls between the same ones to the last bit in every tile that holds it.
#[inline(always)]
fn sampled(raster: &[i32], column: f64, row: f64, of: impl Fn(i32) -> i32) -> f32 {
    let (u, v) = (column + HALO as f64, row + HALO as f64);
    let (i, j) = ((u as usize).min(S - 2), (v as usize).min(S - 2));
    let k = j * S + i;
    let z = |k: usize| of(raster[k]) as f32;
    noise::bilerp(z(k), z(k + 1), z(k + S), z(k + S + 1), (u - i as f64) as f32, (v - j as f64) as f32) * 1e-3
}
#[inline]
pub fn bilinear(height: &[i32], column: f64, row: f64) -> f32 { sampled(height, column, row, |z| z) }
/// As `bilinear`, for a raster of water.
#[inline]
pub fn water_at(water: &[i32], column: f64, row: f64) -> f32 { if water.is_empty() { 0.0 } else { sampled(water, column, row, level) } }

/// Metres climbed eastwards and northwards across `2 * span` cells centred on a point.
#[inline]
pub fn climb(height: &[i32], u: f32, v: f32, span: f32) -> [f32; 2] {
    let at = |u: f32, v: f32| bilinear(height, u as f64, v as f64);
    [at(u + span, v) - at(u - span, v), at(u, v + span) - at(u, v - span)]
}

/// What lies between `b` and `c`, whose own neighbours are `a` and `d`, as the files foretell it.
#[inline(always)]
pub fn midpoint(a: i32, b: i32, c: i32, d: i32) -> i32 { 9 * (b + c) - a - d + 8 >> 4 }

/// What two samples on both sides of one, less what is foretold of them, add to it a level coarser, so that this keeps the mean of the ground. Beside a cliff they would
/// raise its brink far above any ground, so no more than `most`.
#[inline(always)]
pub fn lift(a: i32, b: i32, most: i32) -> i32 { (a + b + 2 >> 2).clamp(-most, most) }

/// As `midpoint`, for samples `span` apart. Between two cliffs a cubic would swing up into a spire.
#[inline(always)]
fn smooth(a: i32, b: i32, c: i32, d: i32, span: i32) -> i32 { ((b + c >> 1) - (d - c - b + a >> 4)).max(b.min(c) - span / 4).min(b.max(c) + span / 4) }

/// As `smooth`, but where gentle ground breaks into steep, at a brink or the foot of a wall, the slopes on both sides run on until they meet.
#[inline(always)]
fn eased(a: i32, b: i32, c: i32, d: i32, span: i32) -> i32 {
    let (before, middle, after) = (b - a, c - b, d - c);
    let (first, second) = (b + (before >> 1), c - (after >> 1));
    let broken = if before > middle && middle > after { first.min(second) } else if before < middle && middle < after { first.max(second) } else { b + c >> 1 };
    // Doubles divide whole numbers exactly, and eight at a time.
    let share = |x: i32, by: i32| (((x * by) as f64 / span as f64) as i32).clamp(0, 16);
    let share = share((after - before).abs() - span, 16).min(share(3 * span / 2 - before.abs().min(after.abs()), 32));
    let smooth = smooth(a, b, c, d, span);
    smooth + ((broken - smooth) * share >> 4)
}

/// What the ground of a parent foretells of its child. The files of what is measured hold the difference to it.
/// Input and output are `width` samples a side, leaving the same padding for neighbourhood operations.
pub fn subdivide(parent: &[i32], id: Id, width: usize) -> Vec<i32> { halve(parent, width, id.quadrant_offset((width - 1 - N) / 2), width, midpoint) }

/// The ground of a parent as its child refines it. While cells are broader than a wall `walls` draws it from both sides. Then there is an edge where
/// `eased` finds a brink or the foot of a wall. The samples of the parent, which its cells have rounded off, take their share of what lifts the ones
/// between them, or an edge aslant to the lattice would grow teeth.
pub fn refine(parent: &[i32], id: Id, world: &Map) -> Vec<i32> {
    const RIM: usize = walls::RIM;
    const W: usize = S + 2 * RIM;
    let (span, from) = (mm(2.0 * id.cell() as f32), id.parent_offset().map(|o| o - RIM / 2));
    let mut ground = halve(parent, S, from, W, |a, b, c, d| smooth(a, b, c, d, span));
    let mut height = Vec::with_capacity(S * S);
    if id.cell() >= walls::FINEST {
        let sand = dunes::sand(id, world, W, HALO + RIM, |k| ground[k]);
        walls::stand(&mut ground, W, id.cell() as f32, &sand);
        for row in ground.chunks_exact(W).skip(RIM).take(S) { height.extend_from_slice(&row[RIM..RIM + S]) }
        return height;
    }
    let mut lift = halve(parent, S, from, W, |a, b, c, d| eased(a, b, c, d, span));
    for (l, g) in lift.iter_mut().zip(&ground) { *l -= g }
    for j in RIM..RIM + S {
        let row = |j: usize| -> &[i32; S + 2] { lift[j * W + RIM - 1..].first_chunk().unwrap() };
        let (below, here, above, ground) = (row(j - 1), row(j), row(j + 1), &ground[j * W + RIM..][..S]);
        height.extend((0..S).map(|i| {
            let ends = |i: usize| below[i] + above[i] + 2 * here[i];
            // Eight fifths of the mean leave an edge as sharp.
            ground[i] + ((ends(i) + 2 * ends(i + 1) + ends(i + 2)) * 102 + 512 >> 10)
        }));
    }
    height
}

/// Interpolation in two passes: `width` samples a side from the parent's sample `from` on. Even samples retain the parent's exact millimetres.
#[inline(always)]
fn halve(parent: &[i32], stride: usize, from: [usize; 2], width: usize, between: impl Fn(i32, i32, i32, i32) -> i32) -> Vec<i32> {
    let half = width / 2;
    let mut height = Vec::with_capacity(width * width);
    // The four rows that bracket the next vertical midpoint.
    let mut across = [(); 4].map(|_| vec![0; width]);
    for row in 0..half + 3 {
        across.rotate_left(1);
        let [a, b, c, d] = &mut across;
        let source = &parent[(from[1] - 1 + row) * stride + from[0] - 1..][..half + 3];
        for (two, s) in d.chunks_exact_mut(2).zip(source.windows(4)) { two[0] = s[1]; two[1] = between(s[0], s[1], s[2], s[3]) }
        d[width - 1] = source[half + 1];
        if row > 2 { height.extend(a.iter().zip(&*b).zip(c.iter().zip(&*d)).map(|((&a, &b), (&c, &d))| between(a, b, c, d))) }
        if row > 1 { height.extend_from_slice(c) }
    }
    height
}
