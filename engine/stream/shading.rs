//! Keeps the terrain directory and parent-dependent shade in sync with resident GPU layers.
use super::{NOWHERE, Streamer};
use crate::catalog::{passes::*, simd::*};
use crate::worldgen::tile::Id;

const MOVING: usize = 32;
const STILL: usize = 2;
/// `layerOf` in terrain.slang reads the directory and returns this for a tile without a layer.
pub const NONE: u32 = u32::MAX;
pub const EMPTY: Listing = Listing { layer: NONE, key: 0 };
/// A rolling refresh covers every layer within a quarter of the sun's angular radius at normal speed. Only accelerate when scrubbing.
const DRIFT: f64 = 0.25 * SUN_ANGLE as f64 * STILL as f64 / LAYERS as f64;

/// The sun position and tick of a layer's shade. Suns count from one.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Shaded { sun: u64, tick: u64 }

pub struct Shading {
    /// A layer was assigned or released, or a listing's holder went idle, since the directory was built.
    pub directory_stale: bool,
    /// The tick at which the tile holding each listing was last used.
    claimed: Vec<u64>,
    occupied: Vec<usize>,
    /// In the Earth's axes.
    sun: D,
    sun_version: u64,
    due: Vec<u64>,
    order: Vec<usize>,
    /// Drawn layers whose shade predates the sun's position.
    pub stale: usize,
}
impl Default for Shading {
    fn default() -> Self {
        Shading { directory_stale: true, claimed: vec![0; LISTINGS], occupied: vec![], sun: D::ZERO, sun_version: 0, due: vec![], order: vec![], stale: 0 }
    }
}

/// Each level wraps onto a square grid of listings, so distant tiles can collide.
#[inline(always)]
pub fn listing(id: Id) -> usize {
    let [x, y] = [id.x, id.y].map(|v| v as usize & DIRECTORY_SIDE - 1);
    (id.level as usize * DIRECTORY_SIDE + y) * DIRECTORY_SIDE + x
}
#[inline(always)]
fn key(id: Id) -> u32 { id.x & 0xFFFF | id.y << 16 }

impl Shading {
    pub fn invalidate(&mut self) { self.sun_version += 1 }

    /// Keeps the listing of a layered tile used this tick, or takes it from a holder gone idle.
    pub fn claim(&mut self, id: Id, tick: u64, directory: &[Listing]) {
        let at = listing(id);
        if directory[at].layer != NONE && directory[at].key == key(id) { self.claimed[at] = tick }
        else if self.claimed[at] + 1 < tick { self.directory_stale = true }
    }
}

impl Streamer<'_> {
    fn list_layers(&mut self) {
        let (s, directory) = (&mut self.shading, &mut self.draws.directory);
        for k in s.occupied.drain(..) { (directory[k], s.claimed[k]) = (EMPTY, 0) }
        for t in self.tiles.iter().filter(|t| t.layer != NONE) {
            let at = listing(t.id);
            // The most recently used tile wins a collision.
            if t.last_used >= s.claimed[at] {
                if directory[at].layer == NONE { s.occupied.push(at) }
                s.claimed[at] = t.last_used;
                directory[at] = Listing { layer: t.layer, key: key(t.id) };
            }
        }
        self.draws.directory_version += 1;
        s.directory_stale = false;
    }

    /// Lists the layers to shade this frame in `draws.shades`, by a sun in the Earth's axes.
    pub(super) fn shade(&mut self, sun: D) {
        if self.shading.directory_stale { self.list_layers() }
        let s = &mut self.shading;
        if (sun - s.sun).length_squared() > DRIFT * DRIFT { s.sun_version += 1 }
        s.sun = sun;
        let current = Shaded { sun: s.sun_version, tick: self.tick };
        let mut top = 0f32;
        s.stale = 0;
        s.order.clear();
        s.due.clear();
        for (k, t) in self.tiles.iter().enumerate() {
            top = top.max(t.top);
            let old = t.shaded;
            if t.layer == NONE || t.last_terrain != self.tick || old == current { continue }
            if old.sun != current.sun { s.stale += 1 }
            let slot = (t.id.level as usize) << 12 | k;
            if old.sun == 0 { s.order.push(slot) } else { s.due.push(if old.sun == current.sun { 1 << 62 | old.tick << 17 } else { 0 } | slot as u64) }
        }

        // Always shade new layers. Spend the remaining budget on old suns, then old ticks.
        let budget = if s.stale == s.order.len() { STILL } else { MOVING };
        if s.due.len() > budget { s.due.select_nth_unstable(budget); }
        s.order.extend(s.due.iter().take(budget).map(|v| (v & 0x1FFFF) as usize));

        // Dispatch parents first. A child's shade can only be as current as its parent's.
        s.order.sort_unstable();
        self.draws.shades.clear();
        for k in s.order.iter().map(|slot| slot & 0xFFF) {
            let t = &self.tiles[k];
            // The sun does not stand alike over all of a tile that spans a continent, whose children look far enough themselves.
            let above = (t.parent != NOWHERE && t.id.level > 5).then(|| &self.tiles[t.parent]).filter(|p| p.layer != NONE);
            let (parent, shaded) = above.map_or((NONE, current.sun), |p| (p.layer, p.shaded.sun));
            if t.shaded.sun != current.sun && shaded == current.sun { s.stale -= 1 }
            let whole = &t.stands[4];
            self.draws.shades.push(Shade {
                layer: t.layer, level: t.id.level as u32, tile: [t.id.x as i32, t.id.y as i32], top, parent, fresh: (t.shaded.sun == 0) as u32,
                cell: (t.id.cell() * whole.place.scale) as f32, sun: whole.turned(sun).single().xyz(), pole: whole.turned(d3(0.0, 0.0, 1.0)).single().xyz(),
                ..Shade::default()
            });
            self.tiles[k].shaded = Shaded { sun: shaded, tick: self.tick };
        }
    }
}
