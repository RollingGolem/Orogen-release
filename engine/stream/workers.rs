//! Workers generate children, pack terrain and index plants before handing a tile to the render thread. They also pack the rasters of a tile again once
//! its terrain layer has been released.
use super::{Resident, blocks::{self, Block, Extents}, rasters::{self, Rasters}, stand::Stand, stock};
use crate::assets::store::Model;
use crate::catalog::{layout::*, par, passes::OCEAN_DEPTH};
use crate::synoptic::Climatology;
use crate::weather::{self, Drawn, Land, Painted, Scene};
use crate::worldgen::{ecology, map::Map, tile::{self, Id, Tile}, world};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

// Gives what has been freed back to the system, which the allocator does not do by itself.
unsafe extern "C" { pub safe fn malloc_trim(keep: usize) -> i32; }

/// A tile ready for the render thread.
pub struct Prepared {
    pub tile: Arc<Tile>,
    pub rasters: Rasters,
    pub plants: Block,
    /// The quarters with trees on them, by bit.
    pub wooded: u8,
    /// The lowest and the highest of what is drawn, ground or water.
    pub bottom: f32,
    pub top: f32,
    /// Its quarters, then the whole.
    pub stands: Box<[Stand; 5]>,
    pub ocean: Option<bool>,
}

/// Whether even the tile border lies under deep salt water, without a shelf of ice. Without its ground a deep tile is what its parent is.
fn ocean(t: &Tile) -> Option<bool> {
    // Salt lies in basins below the sea as well.
    if t.max > -OCEAN_DEPTH as f32 || t.water.iter().any(|w| *w != tile::DRY) { return Some(false) }
    if t.ground.is_empty() { return None }
    let snow = ((1 << MINERAL_BITS) - 1) << (2 * MINERAL_BITS) | 1 << ICE_SHIFT;
    let salt = ((1 << SALT_BITS) - 1) << SALT_SHIFT;
    Some(t.ground.iter().all(|word| word & (salt | snow) == salt))
}

/// Rasters are only packed if they will be `drawn`.
pub fn prepare(mut t: Tile, m: &Map, e: &Extents, drawn: bool) -> Prepared {
    let (mut rasters, ocean) = (if drawn { rasters::pack(&t) } else { Rasters::default() }, ocean(&t));
    // Once uploaded it would only take room.
    if drawn && t.spare { rasters.ground = std::mem::take(&mut t.ground) }
    let plants = blocks::sort(&mut t, e);
    const HALF: usize = N / 2;
    let quarters = [(0, 0), (1, 0), (0, 1), (1, 1)];
    let trees = |x, y| (y * HALF + HALO..=(y + 1) * HALF + HALO).any(|row| t.canopy[row * S + x * HALF + HALO..][..=HALF].iter().fold(0, |a, c| a | c) != 0);
    let wooded = if t.canopy.is_empty() { 0 } else { quarters.iter().enumerate().map(|(k, (x, y))| (trees(*x, *y) as u8) << k).sum() };
    let span = |(low, high): (i32, i32), z: i32| (low.min(z), high.max(z));
    let none = (i32::MAX, i32::MIN);
    let (low, high) = if t.water.is_empty() { t.height.iter().fold(none, |s, z| span(s, (*z).max(0))) }
        else { t.height.iter().zip(&t.water).fold(none, |s, (z, w)| span(s, (*z).max(tile::level(*w)))) };
    // By its middle and its breadth as shares of the tile's side.
    let (o, side) = (t.id.origin(), t.id.side());
    let part = |x: f64, y: f64, wide: f64| Stand::new(&m.sheet, o[0] + x * side, o[1] + y * side, wide * side);
    let stands = Box::new([part(0.25, 0.25, 0.5), part(0.75, 0.25, 0.5), part(0.25, 0.75, 0.5), part(0.75, 0.75, 0.5), part(0.5, 0.5, 1.0)]);
    Prepared { bottom: tile::metres(low), top: tile::metres(high), ocean, wooded, plants, rasters, stands, tile: Arc::new(t) }
}

pub enum Job {
    /// The child in a quarter, and whether its ground will be drawn. The last number comes back with it.
    Child(Arc<Tile>, u32, bool, u32),
    Repack(Arc<Tile>, u32),
    Sky(Scene),
    Fog(Land),
    /// The pictures of conifers under snow.
    Pictures,
    /// Frees what the render thread is done with, and may give the memory of evicted tiles back to the system.
    Drop((Vec<Resident>, Vec<Rasters>), bool),
}

pub enum Done { Child(Prepared, u32), Repacked(Id, Rasters, u32) }

/// What the workers are to do until the queue closes, and what they have done.
pub struct Queue { jobs: Mutex<Option<VecDeque<Job>>>, news: Condvar, done: Mutex<VecDeque<Done>>, skies: Mutex<VecDeque<Drawn>> }

pub fn queue() -> Queue { Queue { jobs: Mutex::new(Some(VecDeque::new())), news: Condvar::new(), done: Mutex::default(), skies: Mutex::default() } }

impl Queue {
    /// Serves jobs until the queue closes.
    pub fn serve(&self, m: &Map, ground: &[i16], past: &Climatology, e: &Extents, models: &[Model]) {
        let next = || self.news.wait_while(self.jobs.lock().unwrap(), |jobs| jobs.as_ref().is_some_and(VecDeque::is_empty)).unwrap().as_mut()?.pop_front();
        let give = |done| self.done.lock().unwrap().push_back(done);
        let show = |drawn| self.skies.lock().unwrap().push_back(drawn);
        while let Some(job) = next() {
            match job {
                Job::Child(parent, quarter, drawn, era) => {
                    let t = world::unclothed(m, parent.id.child(quarter), Some(&parent), drawn);
                    drop(parent);
                    give(Done::Child(prepare(t, m, e, drawn), era));
                }
                Job::Repack(t, era) => give(Done::Repacked(t.id, repack(m, &t), era)),
                Job::Sky(scene) => show(Drawn::Sky(Painted { pixels: scene.draw(m, ground, past), scene })),
                Job::Pictures => stock::fetch(models),
                Job::Fog(land) => show(Drawn::Fog(weather::relief(land))),
                Job::Drop(litter, trim) => { drop(litter); if trim { malloc_trim(0); } }
            }
        }
    }

    pub fn send(&self, job: Job) {
        if let Some(jobs) = self.jobs.lock().unwrap().as_mut() { jobs.push_back(job) }
        self.news.notify_one();
    }

    /// The next map of the weather or the fog that is drawn, if any.
    pub fn sky(&self) -> Option<Drawn> { self.skies.lock().unwrap().pop_front() }

    /// The next finished job, if any.
    pub fn take(&self) -> Option<Done> { self.done.lock().unwrap().pop_front() }

    /// Drops the jobs left and lets the workers leave.
    pub fn close(&self) {
        *self.jobs.lock().unwrap() = None;
        self.news.notify_all();
    }
}

pub fn repack(m: &Map, t: &Tile) -> Rasters {
    if !t.ground.is_empty() { return rasters::pack(t) }
    let (ground, packed) = par::join(|| ecology::clothe(t, m).ground, || rasters::pack(t));
    Rasters { ground, ..packed }
}
