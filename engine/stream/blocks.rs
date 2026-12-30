//! A tile's plants in Morton order, which makes each quadtree node one contiguous run in the GPU slab.
use super::{Draws, lod::{Ground, Lod}, stand::Stand};
use crate::assets::store::Model;
use crate::catalog::layout::{PITCH_STEP, PLANET};
use crate::catalog::{math::m32, passes::*, records::Plant, simd::*, species::*};
use crate::worldgen::{ecology::CLASSES, tile::{self, Id, Tile}};

const DEPTH: u32 = 5;
const SIDE: u32 = 1 << DEPTH;
const LEAVES: usize = 1024;
const FIRST_LEAF: usize = (LEAVES - 1) / 3;
/// Margin for wind, as a share of a plant's height.
const SWAY: f32 = 0.06;

/// Upright cylinders about the feet of plants of unit height, by species and pitch: how far each reaches sideways, below and above.
pub struct Extents(Vec<[V; 4]>);

pub fn extents(models: &[Model]) -> Extents {
    Extents(PROFILES.iter().zip(models.chunks_exact(VARIANTS)).map(|(p, models)| {
        let (bias, lift) = if p.form == Form::Cliff { (CLIFF_PITCH as f32, CLIFF_LIFT) } else { (0.0, 0.0) };
        let settle = if matches!(p.form, Form::Boulder | Form::Cliff | Form::Snag | Form::FallenLog) { ROCK_SETTLE } else { 0.0 };
        std::array::from_fn(|pitch| {
            let (s, c) = m32::sin_cos(((pitch as f32 - bias) * PITCH_STEP).abs());
            models.iter().fold(V::ZERO, |widest, m| {
                let [r, bottom, top] = m.variant.extent;
                widest.max(v3(r + s * bottom.abs().max(top.abs()), s * r - c * bottom - lift + settle, s * r + c * top + lift))
            }) + V::splat(SWAY)
        })
    }).collect())
}

fn spread(x: u32) -> u32 {
    let v = (x | x << 4) & 0x10F;
    let v = (v | v << 2) & 0x133;
    (v | v << 1) & 0x155
}
#[inline(always)]
fn morton(x: u32, y: u32) -> usize { (spread(x) | spread(y) << 1) as usize }

/// The five bits at the even places.
#[inline(always)]
fn gather(m: u32) -> f32 {
    let v = m & 0x155;
    let v = (v | v >> 1) & 0x133;
    let v = (v | v >> 2) & 0x10F;
    ((v | v >> 4) & 31) as f32
}

/// Up to eight planes around a view, a light volume or a shadow level, side by side.
#[derive(Clone, Copy)]
pub struct Planes([W; 4]);
impl Planes {
    pub const EMPTY: Planes = Planes::new(&[]);
    pub const fn new(planes: &[[f32; 4]]) -> Planes {
        let mut lanes = [[0.0; 8], [0.0; 8], [0.0; 8], [1.0; 8]];
        let mut k = 0;
        while k < 4 * planes.len() { lanes[k % 4][k / 4] = planes[k / 4][k % 4]; k += 1 }
        Planes([W::of(lanes[0]), W::of(lanes[1]), W::of(lanes[2]), W::of(lanes[3])])
    }

    /// Whether some of a box may lie before every plane, and whether all of it does.
    #[inline(always)]
    fn take(&self, low: V, high: V) -> (bool, bool) {
        let [x, y, z, w] = self.0;
        let ends = [(x * low.x(), x * high.x()), (y * low.y(), y * high.y()), (z * low.z(), z * high.z())];
        let [far, near] = [ends.map(|(a, b)| a.max(b)), ends.map(|(a, b)| a.min(b))].map(|[x, y, z]| (x + y + z + w).lt(0.0));
        (!far.any(), !near.any())
    }
}

/// How far the planet's surface falls away at a place on the level of the eye.
#[inline(always)]
fn drop(p: D) -> D { d3(0.0, 0.0, (p.x() * p.x() + p.y() * p.y()) / (2.0 * PLANET)) }

/// The plants of one tile that a view, a light volume or a shadow level takes in, and where their chunks go.
struct Cull<'a> {
    planes: &'a Planes,
    /// The tile's corner from the eye, its width in metres, and how far its plants stray from the square of those.
    origin: V,
    side: f32,
    stray: f32,
    slab: u32,
    /// The square of its greatest distance.
    range: f64,
    /// The planes follow the planet's curve.
    curved: bool,
    out: &'a mut Vec<Chunk>,
}

/// The order of a tile's plants.
#[derive(Default)]
pub struct Block {
    class: usize,
    /// First plant in each leaf, followed by the total plant count.
    starts: Vec<u32>,
    /// What the plants of each node reach, in breadth-first order, as in `Extents`.
    bounds: Vec<V>,
}

/// Sorts the plants of a tile, if it has any.
pub fn sort(t: &mut Tile, e: &Extents) -> Block {
    if t.plants.is_empty() { return Block::default() }
    let scale = SIDE as f32 / t.id.side() as f32;
    // A single chunk never descends beyond the root.
    let first_leaf = if t.plants.len() <= CHUNK as usize { 0 } else { FIRST_LEAF };
    let mut bounds = vec![V::splat(f32::MIN); if first_leaf == 0 { 1 } else { FIRST_LEAF + LEAVES }];
    let mut starts = vec![0; LEAVES + 1];
    let leaves: Vec<u16> = t.plants.iter().map(|p| {
        let [column, row] = [p.x, p.y].map(|v| ((v * scale) as u32).min(SIDE - 1));
        let leaf = morton(column, row);
        starts[leaf] += 1;
        let reach = e.0[tile::species_of(*p) as usize][tile::pitch_of(*p) as usize] * tile::height_of(*p) + v3(0.0, -p.z, p.z);
        let node = &mut bounds[if first_leaf == 0 { 0 } else { FIRST_LEAF + leaf }];
        *node = node.max(reach);
        leaf as u16
    }).collect();
    for k in 1..=LEAVES { starts[k] += starts[k - 1] }
    // Scatter backwards so each cell's end becomes its start, preserving placement order.
    let mut sorted = t.plants.clone();
    for (p, leaf) in t.plants.iter().zip(leaves).rev() {
        let start = &mut starts[leaf as usize];
        *start -= 1;
        sorted[*start as usize] = *p;
    }
    t.plants = sorted;
    for parent in (0..first_leaf).rev() { bounds[parent] = bounds[4 * parent + 1..][..4].iter().fold(V::splat(f32::MIN), |a, b| a.max(*b)) }
    Block { class: CLASSES.iter().position(|c| c.level == t.id.level).unwrap(), starts, bounds }
}

/// Room around the light probes: two metres of snap and one of voxel support.
const R: f32 = LIGHT_SIDE as f32 * 0.5 + 3.0;
const Z: f32 = LIGHT_SIDE as f32 * 0.25 + 3.0;
const AROUND: Planes = Planes::new(&[
    [1.0, 0.0, 0.0, R], [-1.0, 0.0, 0.0, R], [0.0, 1.0, 0.0, R], [0.0, -1.0, 0.0, R], [0.0, 0.0, 1.0, Z - LIGHT_LIFT], [0.0, 0.0, -1.0, Z + LIGHT_LIFT],
]);

impl Block {
    pub fn empty(&self) -> bool { self.starts.is_empty() }

    /// How far beyond its edge the plants of a tile reach, how far below the sea and how high over it.
    pub fn reach(&self) -> [f64; 3] { D::from(self.bounds[0]).xyz() }

    /// Places the slab and lists the chunks for the camera and its rays.
    pub fn list(&self, d: &mut Draws, l: &Lod, id: Id, s: &Stand, ground: Ground, slab: u32) {
        let (o, side, range) = (id.origin(), id.side(), l.plants[self.class] as f32);
        let placed = &mut d.slabs[slab as usize];
        *placed = Slab {
            terms: s.bend.footing(&l.eye.place, side), z: -l.eye.position.z() as f32, range,
            offset: [(o[0] - ground.origin[0]) as f32, (o[1] - ground.origin[1]) as f32], cell: ground.cell,
            place: ground.layer | (self.class as u32) << SLAB_LAYER_BITS,
        };
        self.node(&mut Cull { curved: true, ..cull(placed, slab, side as f32, &l.planes, &mut d.camera) }, 0, 0);
        let seen = RAY_RANGE[self.class];
        if d.rays && seen > 0.0 {
            let range = range.min(seen) as f64;
            self.node(&mut Cull { range: range * range, ..cull(placed, slab, side as f32, &Planes::EMPTY, &mut d.around) }, 0, 0);
        }
    }

    /// Shadow and probe views may change even while the camera holds still.
    pub fn light(&self, d: &mut Draws, side: f32, slab: u32) {
        let placed = &d.slabs[slab as usize];
        // Include crowns outside the camera frustum for diffuse light transport, but no ground cover.
        if d.plan.light != 0 && self.class < 5 { self.node(&mut cull(placed, slab, side, &AROUND, &mut d.nearby), 0, 0) }
        for (planes, out) in d.sun.iter().zip(&mut d.casts).take(d.plan.casts as usize) { self.node(&mut cull(placed, slab, side, planes, out), 0, 0) }
    }

    /// Appends the chunk runs of `node` and the nodes under it that `c` takes in.
    fn node(&self, c: &mut Cull, depth: u32, node: u32) {
        let shift = 2 * (DEPTH - depth);
        let (first, end) = (self.starts[(node << shift) as usize], self.starts[(node + 1 << shift) as usize]);
        if first == end { return }

        // Decode the node's Morton prefix. Crowns overhang the cell and roots extend below it.
        let size = c.side / (1 << depth) as f32;
        let [reach, below, above] = self.bounds[(((1 << 2 * depth) - 1) / 3 + node) as usize].xyz();
        let (reach, [x, y, z]) = (reach + c.stray, c.origin.xyz());
        let low = v3(x + gather(node) * size - reach, y + gather(node >> 1) * size - reach, z - below);
        let high = v3(low.x() + size + 2.0 * reach, low.y() + size + 2.0 * reach, z + above);
        let (mut low, mut high) = (D::from(low), D::from(high));
        let near = low.max(D::ZERO - high).max(D::ZERO);
        if near.length_squared() > c.range { return }
        // The top of the box sinks as its nearest point does and its bottom as its farthest does. Good for as far as plants show.
        if c.curved { (low, high) = (low - drop(low.abs().max(high.abs())), high - drop(near)) }
        let (some, all) = c.planes.take(low.single(), high.single());
        if !some { return }
        if depth == DEPTH || end - first <= CHUNK || all && low.abs().max(high.abs()).length_squared() <= c.range {
            c.out.extend((first..end).step_by(CHUNK as usize).map(|at| Chunk { first: c.slab << SLAB_BITS | at, count: (end - at).min(CHUNK) }));
        } else {
            for k in 0..4 { self.node(c, depth + 1, node * 4 + k) }
        }
    }

    /// Calls `each` for the plants of tile `t`, which this indexes, in the leaves within `radius` of a point in metres from its corner.
    pub fn near(&self, t: &Tile, x: f32, y: f32, radius: f32, each: &mut impl FnMut([f64; 2], Plant)) {
        let (corner, cell) = (t.id.origin(), t.id.side() as f32 / SIDE as f32);
        let leaves = |v: f32| { let [low, high] = [v - radius, v + radius].map(|v| (v / cell).floor().clamp(0.0, (SIDE - 1) as f32) as u32); low..=high };
        for row in leaves(y) {
            for column in leaves(x) {
                let at = morton(column, row);
                for p in &t.plants[self.starts[at] as usize..self.starts[at + 1] as usize] { each(corner, *p) }
            }
        }
    }
}

/// All plants of a slab `side` sheet metres wide, by the square that holds the foot of each.
fn cull<'a>(s: &Slab, slab: u32, side: f32, planes: &'a Planes, out: &'a mut Vec<Chunk>) -> Cull<'a> {
    let ([a, b, c], range) = (s.terms, s.range as f64);
    let stray = (b[1].abs() + (c[0].abs() + c[1].abs()) * side) * side;
    Cull { planes, origin: v3(a[0], a[1], s.z), side: b[0] * side, stray, slab, range: range * range, curved: false, out }
}
