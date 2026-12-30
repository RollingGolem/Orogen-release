//! What to draw at what detail. Terrain quarters, finer rasters and plants are chosen independently; until a child can draw, its parent covers the
//! same quarter.
use super::{blocks::Planes, stand::{Stand, Watcher}};
use crate::camera::Eye;
use crate::catalog::layout::{DRAINED, MAX_LEVEL, N, TALLEST};
use crate::catalog::{passes::{GRAZING, SHARPER}, simd::V};
use crate::worldgen::ecology::CLASSES;

/// Detail loads this many times farther away than it draws.
const PREFETCH: f64 = 1.25;
const CELL_ERROR: f64 = 0.5;
/// Leaves room for the geomorph band.
pub const LEAST_TERRAIN: f64 = 2.0;
const MORPH_END: f64 = 0.95;
const MORPH_MARGIN: f64 = 0.8;
const MIN_PLANT_PIXELS: f64 = 3.0;
/// Pixels by which the bend of a quarter may stray before its children draw it.
const BEND_ERROR: f64 = 0.1;
/// How far the plants of each size class show in metres, and how tall they grow.
const FARTHEST: [f64; 6] = [16_000.0, 8_000.0, 1_580.0, 610.0, 270.0, 125.0];
const HEIGHTS: [f64; 6] = [76.0, 30.0, 22.0, 10.0, 2.7, 0.78];
pub const TREES: usize = 1;
pub const CANOPY: usize = 2;
const BARE_ROCK_RANGE: f64 = 3_500.0;
/// The first size class still below each non-leaf level.
const NEXT: [usize; MAX_LEVEL as usize] = {
    let (mut next, mut level) = ([0; MAX_LEVEL as usize], 0);
    while level < next.len() {
        while CLASSES[next[level]].level as usize <= level { next[level] += 1 }
        level += 1;
    }
    next
};

/// One frame's level of detail: the eye and how far each kind of detail is drawn from it.
pub struct Lod {
    pub eye: Eye,
    pub watcher: Watcher,
    pub planes: Planes,
    /// In tile widths on the sheet, so that tiles that meet agree on it.
    pub terrain: f64,
    /// In metres, by size class. Both its limits decrease from class to class.
    pub plants: [f64; 6],
}

impl Lod {
    /// Draws terrain detail no farther than `limit` tile widths.
    pub fn new(eye: &Eye, limit: f64) -> Lod {
        let pixel = eye.pixel as f64;
        Lod {
            eye: *eye, watcher: Watcher::new(eye), planes: Planes::new(&eye.planes().map(V::array)),
            terrain: (CELL_ERROR / (pixel * N as f64)).min(limit).max(LEAST_TERRAIN),
            plants: std::array::from_fn(|k| (HEIGHTS[k] / (pixel * MIN_PLANT_PIXELS)).min(FARTHEST[k])),
        }
    }

    /// Whether all is the same that a cut of the tiles depends on.
    pub fn same(&self, b: &Lod) -> bool {
        let (e, f) = (&self.eye, &b.eye);
        e.position.xyz() == f.position.xyz() && e.place.up.xyz() == f.place.up.xyz() && e.rows == f.rows && e.pixel == f.pixel && self.terrain == b.terrain
    }

    /// Where ground begins to morph into its parent, as a share of the range of its level, and one over how much of that it takes.
    pub fn morph(&self) -> [f32; 2] { let start = 0.5 + MORPH_MARGIN / self.terrain; [start as f32, (1.0 / (MORPH_END - start)) as f32] }

    /// What the quarter `k` of a tile needs, by its distance and visibility, or nothing where the globe hides it or the sheet does not reach it. `ready`
    /// tells that its child can draw.
    pub fn quarter(&self, t: &Seen, s: &Stand, k: usize, role: Role, ready: bool) -> Option<Quarter> {
        if s.bare { return None }
        let seen = self.watcher.sees(s, t.bottom, t.top, t.horizon)?;
        let (side, leaf, draws) = (t.side, t.level == MAX_LEVEL, matches!(role, Role::Terrain(_)));
        let sharpens = !matches!(role, Role::Under(_)) && t.level < DRAINED;
        let distance = if leaf { 0.0 } else { seen.distance };
        let range = self.terrain * side / 2.0;
        let strays = s.bend.error as f64 > BEND_ERROR * self.eye.pixel as f64 * distance;
        // The sky draws far sea without any ground.
        let skied = strays && t.ocean && distance > side;
        let terrain = if !draws || leaf { Need::No } else if strays && !skied { Need::Draw } else { within(distance, range) };
        // When its child can draw, this quarter contributes no instance of its own.
        if ready && terrain == Need::Draw { return Some(Quarter { terrain, ..Quarter::default() }) }

        // Allow for the coarser parent's shape below and above, and for trees.
        let margin = side / N as f64;
        let visible = (draws || sharpens) && !skied && self.watcher.shows(s, &seen, t.bottom - margin, t.top + margin + TALLEST as f64);
        if leaf { return Some(Quarter { visible, ..Quarter::default() }) }
        let class = NEXT[t.level as usize];
        let bare = class == TREES && t.wooded >> k & 1 == 0;
        let plant_range = if bare { self.plants[class].min(BARE_ROCK_RANGE) } else { self.plants[class] };
        // At grazing angles the shader reads less detail from finer terrain rasters.
        let sharper = sharpens && visible && terrain != Need::Draw && distance < range * (SHARPER * GRAZING * seen.steep).clamp(1.0, SHARPER);
        Some(Quarter { visible, terrain, sharper, plants: within(distance, plant_range), distance, plant_range })
    }
}

/// The terrain layer under a tile's plants, its cell and its corner on the sheet.
#[derive(Clone, Copy)]
pub struct Ground { pub layer: u32, pub cell: f32, pub origin: [f64; 2] }

/// How the walk came to a tile.
#[derive(Clone, Copy)]
pub enum Role {
    /// Draws its own quarters and morphs into this parent layer.
    Terrain(u32),
    /// Lies under terrain drawn by an ancestor, for its plants.
    Under(Ground),
    /// As `Under`, and for its sharper rasters.
    Sharper(Ground),
}

/// A tile as the walk passes it.
pub struct Seen {
    pub level: u8,
    pub side: f64,
    pub bottom: f64,
    pub top: f64,
    /// By `Watcher::horizon`.
    pub horizon: f64,
    /// The quarters with trees on them, by bit.
    pub wooded: u8,
    /// Deep sea covers all of it.
    pub ocean: bool,
}

/// How far a quarter's own detail is wanted.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Need { #[default] No, Load, Draw }

fn within(distance: f64, range: f64) -> Need { if distance < range { Need::Draw } else if distance < PREFETCH * range { Need::Load } else { Need::No } }

#[derive(Default)]
pub struct Quarter {
    pub visible: bool,
    /// Its own terrain, under a tile that draws terrain.
    pub terrain: Need,
    /// Its rasters would sharpen the terrain drawn over it.
    pub sharper: bool,
    /// Plants of it or its descendants.
    pub plants: Need,
    distance: f64,
    plant_range: f64,
}

impl Quarter {
    /// Only missing children need a rank. Terrain first, then plants, then rasters alone.
    pub fn priority(&self, side: f64) -> f64 {
        let order = if self.terrain != Need::No { 0.0 } else if self.plants != Need::No { 2.0 + self.distance / self.plant_range } else { 4.0 };
        order + self.distance / side
    }
    /// The quarter's tile should be resident.
    pub fn loads(&self) -> bool { self.layered() || self.plants != Need::No }
    /// The quarter's tile should hold a terrain layer.
    pub fn layered(&self) -> bool { self.terrain != Need::No || self.sharper }
}
