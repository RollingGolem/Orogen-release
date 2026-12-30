//! A tile samples the same habitat for ground cover, distant canopy and individual plants.
pub mod cover;
pub mod habitat;
pub mod palette;
pub mod planting;

use super::{map::Map, spatial::{self, Bounds, Segment}, tile::{self, Tile}};
use crate::catalog::{layout::{LAPSE, N, PLANT_STEP, S}, par, simd::W};

pub const SIDE: usize = N / PLANT_STEP;
pub const MAX_PLANTS: usize = SIDE * SIDE;

// Hash streams. Their values shape the world. Noise fields take theirs from the `Field` and `Clump` constants beside their use, and must avoid the
// offsets here: 0 and 7 past each multiple of 16 below 96, and 97.
pub const SALT: u64 = 0x504C_414E;
/// Add a class's `salt`.
pub const LATTICE: u64 = SALT;
pub const VARIATION: u64 = SALT + 7;
pub const SCATTER: u64 = SALT + 97;

/// Metres of water that the hardiest reeds and stones stand in.
pub const WADE: f32 = 0.32;

#[derive(Clone, Copy, PartialEq)]
pub enum Size { Giant, Overstory, Canopy, Midstory, Understory, Ground }

/// Plants are placed one size class per level, largest first.
#[derive(Clone, Copy)]
pub struct Class {
    pub size: Size,
    pub salt: u64,
    pub level: u8,
    /// Crown radius per metre of height, and the light it takes from smaller plants.
    pub crown: f32,
    pub shade: f32,
    /// Share of lattice cells planted in a perfect habitat.
    pub density: f32,
    /// Salt tolerance, in metres above the sea on exposed coasts.
    pub shore: [f32; 2],
    /// Metres kept clear beyond stream banks.
    pub clearance: f32,
}

pub const GIANT: Class = Class { size: Size::Giant, salt: 0, level: 13, crown: 0.30, shade: 0.58, density: 0.30, shore: [3.0, 12.0], clearance: 16.0 };
pub const OVERSTORY: Class = Class { size: Size::Overstory, salt: 16, level: 15, crown: 0.29, shade: 0.76, density: 0.92, shore: [1.0, 3.2], ..GROUND };
pub const CANOPY: Class = Class { size: Size::Canopy, salt: 32, level: 16, crown: 0.20, shade: 0.60, density: 0.92, shore: [0.9, 3.2], ..GROUND };
pub const MIDSTORY: Class = Class { size: Size::Midstory, salt: 48, level: 17, crown: 0.24, shade: 0.42, density: 0.52, shore: [0.7, 2.3], ..GROUND };
pub const UNDERSTORY: Class = Class { size: Size::Understory, salt: 64, level: 18, crown: 0.62, shade: 0.54, density: 0.36, shore: [0.45, 1.8], ..GROUND };
pub const GROUND: Class = Class { size: Size::Ground, salt: 80, level: 19, crown: 0.0, shade: 0.0, density: 0.65, shore: [0.25, 1.25], clearance: 0.0 };

/// Coarsest first.
pub static CLASSES: [Class; 6] = [GIANT, OVERSTORY, CANOPY, MIDSTORY, UNDERSTORY, GROUND];

pub fn placed_at(level: u8) -> Option<&'static Class> { CLASSES.iter().find(|c| c.level == level) }

/// A stream's cross section, shared by the cover raster and candidate plants.
pub struct Bank { a: [f64; 2], b: [f64; 2], pub segment: Segment, pub width: f32, reach: f32, pub wetness: f32 }

impl Bank {
    pub fn bounds(&self, clearance: f32) -> Bounds {
        let fringe = if self.wetness > 0.0 { self.reach } else { 0.0 };
        spatial::around(self.a, self.b, (self.width * 0.5 + fringe).max(self.width * 0.6 + clearance) as f64)
    }

    /// How wet the stream keeps the ground so far from its middle: soaked beside the water, and beyond by how much it carries.
    #[inline(always)]
    pub fn moisture(&self, distance: W) -> W {
        let beside = (distance - self.width * 0.5).atleast(0.0);
        (beside.ramp(self.reach, 0.0) * self.wetness).max(beside.ramp((0.5 * self.width).min(5.0), 0.0))
    }
}

/// The banks along a tile's streams, none too narrow for its cells to hold.
fn banks(t: &Tile, world: &Map) -> Vec<Bank> {
    let least = 0.7 * t.id.cell() as f32;
    t.streams.iter().map(|s| Bank {
        a: s.a, b: s.b, segment: spatial::segment(s.a, s.b), width: s.width(), reach: s.bank_reach(world).max(least), wetness: s.wetness(),
    }).collect()
}

/// The cover that `world::unclothed` left out, where no snow lies.
pub fn clothe(t: &Tile, world: &Map) -> cover::Cover { cover::cover(t, world, &banks(t, world), &[]) }

/// Whether other tiles depend on the cover of this one: finer ones for its snow, or the renderer for its trees.
fn matters(t: &Tile, world: &Map, snow: &[i32]) -> bool { !cover::settled(t.id) || !snow.is_empty() || t.max.max(0.0) > world.snows(t.id) - 1.8 / LAPSE }

pub fn populate(t: &mut Tile, inherited: &[i32], world: &Map, drawn: bool) {
    let snow = if inherited.is_empty() { Vec::new() } else { tile::subdivide(inherited, t.id, S) };
    let banks = banks(t, world);
    t.spare = !matters(t, world, &snow);
    let (covered, bare) = (drawn || !t.spare, &*t);
    let (plants, ground) = par::join(|| placed_at(bare.id.level).map_or_else(Vec::new, |class| planting::plants(bare, world, &banks, &snow, class)),
        || if covered { cover::cover(bare, world, &banks, &snow) } else { Default::default() });
    (t.plants, t.ground, t.canopy) = (plants, ground.ground, ground.canopy);
}
