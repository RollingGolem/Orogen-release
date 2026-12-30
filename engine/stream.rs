//! Tile residency and GPU uploads. The render thread consumes completed jobs without waiting.
pub mod blocks;
pub mod lod;
pub mod rasters;
pub mod shading;
pub mod stand;
pub mod stock;
pub mod workers;

use crate::camera::Eye;
use crate::catalog::{layout::*, passes::*, records::*, simd::*, species::VARIANTS};
use crate::gpu;
use crate::worldgen::{ecology::GIANT, map::Map, relief::W as RIMMED, spatial::Bounds, tile::{self, Id, Tile}, world};
use blocks::{Block, Extents, Planes};
use lod::{Ground, Lod, Need, Quarter, Role};
use rasters::Rasters;
use shading::{EMPTY, NONE, Shaded, Shading, listing};
use stand::Stand;
use std::{cmp::Reverse, collections::BinaryHeap, mem::{replace, take}, sync::Arc};
use workers::{Done, Job, Prepared, Queue};

const BATCH: usize = UPLOADS as usize;
/// A wide view uses about a thousand. Each takes megabytes.
const RESIDENT_LIMIT: usize = 1536;
const QUEUE_LIMIT: usize = 2 * BATCH;
const FREE_RESERVE: usize = 2 * BATCH;
const EVICTION_BATCH: usize = LAYERS as usize / 4;
/// Terrain layers a view may use. The rest let new tiles load before old ones go.
const LAYER_BUDGET: f64 = (LAYERS as usize - 2 * FREE_RESERVE) as f64;
/// In place of a tile that is not there.
const NOWHERE: usize = usize::MAX;

/// What the stream selected for one frame.
pub struct Draws {
    pub tiles: Vec<TileInstance>,
    /// Quarters out of view, which rays still meet.
    pub beside: Vec<TileInstance>,
    /// The plant shadow levels to redraw, and whether to gather light.
    pub plan: Plan,
    /// The planes of each of those levels.
    sun: [Planes; 2],
    /// Plants in view, those around the light probes, and those that reach each shadow level.
    pub camera: Vec<Chunk>,
    pub nearby: Vec<Chunk>,
    pub casts: [Vec<Chunk>; 2],
    /// Plants that rays can meet, in every direction, while rays are traced.
    pub around: Vec<Chunk>,
    pub rays: bool,
    /// Whether crowns spread their light in a volume, for want of probes that trace rays.
    pub volume: bool,
    pub slabs: Vec<Slab>,
    pub directory: Vec<Listing>,
    /// Changes whenever `directory` does.
    pub directory_version: u64,
    /// Terrain layers to shade, sorted by level.
    pub shades: Vec<Shade>,
}

/// A node of the tile quadtree. Parents outlive their children.
pub struct Resident {
    pub id: Id,
    tile: Arc<Tile>,
    /// Rasters waiting for a terrain layer.
    packed: Rasters,
    pub layer: u32,
    parent: usize,
    children: [usize; 4],
    /// The quarters that workers are generating, by bit, and whether they are packing the rasters again.
    asked: u8,
    repacking: bool,
    /// Its ground has been shaped anew since. It is drawn until another takes its place.
    stale: bool,
    /// Ticks at which the walk last passed the tile and last drew or read its terrain layer.
    last_used: u64,
    last_terrain: u64,
    top: f32,
    bottom: f32,
    /// Its quarters, then the whole.
    stands: Box<[Stand; 5]>,
    wooded: u8,
    ocean_levels: u8,
    shaded: Shaded,
    /// The GPU slab that holds its plants.
    slab: u32,
    plants: Block,
}

pub struct Streamer<'a> {
    /// The thickest trunk of each species, as a share of its height.
    pub girth: Vec<f32>,
    pub draws: Draws,
    extents: &'a Extents,
    pub queue: &'a Queue,
    tiles: Vec<Resident>,
    /// A direct lookup for point queries, including tiles without a GPU layer.
    slots: Vec<usize>,
    /// Children and rasters that workers still owe, and how often ground was shaped. What was asked for before the last time is of no use.
    owed: usize,
    era: u32,
    spawn: Vec<Id>,
    /// Missing quarters by priority, then in the order of the walk: the parent, the quarter, and whether its ground will be drawn and not just its plants.
    wanted: BinaryHeap<Reverse<(u64, usize, usize, usize, bool)>>,
    free_layers: Vec<u32>,
    free_slabs: Vec<u32>,
    /// What a worker is to free, how many tiles went since their memory was last given back, and those that may go.
    litter: (Vec<Resident>, Vec<Rasters>),
    gone: usize,
    idle: Vec<(u64, usize, Id)>,
    /// Counts updates.
    tick: u64,
    pub lod: Lod,
    /// A complete camera cut can be reused with the same LOD and ray settings.
    cached_rays: Option<bool>,
    /// Slab holders in traversal order for this frame's shadow and probe views.
    listed: Vec<usize>,
    /// Tiles that wanted a terrain layer this tick, and the terrain range that keeps them in budget.
    layers_wanted: usize,
    terrain_limit: f64,
    /// Terrain and plant uploads left this tick, and the uploads that had to wait.
    layers_left: usize,
    slabs_left: usize,
    waiting: usize,
    shading: Shading,
    /// Recast terrain horizons once a new view has all its neighbours.
    settling: bool,
    /// The flow of a tile without any.
    still: Vec<[u16; 4]>,
    /// The last tile under foot, and its hash.
    trodden: (Id, u64),
    pictures: Pictures,
}

/// Those of conifers, which only snow calls for.
#[derive(PartialEq)]
enum Pictures { Away, Coming, /** Since this update none was called for. */ There(u64) }
/// Updates that they stay for after the last call.
const LINGER: u64 = 3600;

pub fn new<'a>(queue: &'a Queue, m: &Map, extents: &'a Extents, variants: Vec<Variant>, x: f64, y: f64) -> Streamer<'a> {
    // An eye that has not seen anything yet.
    let nowhere = Eye {
        position: d3(x, y, 0.0), place: m.sheet.at(x, y), lost: false, travelled: [0.0; 2], moved: [0.0; 12], surface: 0.0, rows: [[0.0; 4]; 4], pixel: 1.0,
        right: [0.0; 3], up: [0.0; 3], forward: [0.0; 3], extent: [1; 2], chart: false,
    };
    let mut s = Streamer {
        girth: variants.chunks(VARIANTS).map(|kind| kind.iter().fold(0.0, |girth: f32, v| girth.max(v.radius))).collect(),
        draws: Draws {
            tiles: vec![], beside: vec![], plan: Plan::default(), sun: [Planes::EMPTY; 2], camera: vec![], nearby: vec![], casts: Default::default(),
            around: vec![], rays: false, volume: false, slabs: vec![Slab::default(); SLABS as usize], directory: vec![EMPTY; LISTINGS], directory_version: 0, shades: vec![],
        },
        extents, queue, tiles: Vec::with_capacity(RESIDENT_LIMIT), slots: vec![NOWHERE; LISTINGS], owed: 0, era: 0, spawn: vec![], wanted: BinaryHeap::new(),
        free_layers: (0..LAYERS).rev().collect(), free_slabs: (0..SLABS).rev().collect(), litter: Default::default(), gone: 0, idle: vec![], tick: 0,
        lod: Lod::new(&nowhere, f64::INFINITY), cached_rays: None, listed: vec![], layers_wanted: 0, terrain_limit: f64::INFINITY, layers_left: 0,
        slabs_left: 0, waiting: 0, shading: Shading::default(), settling: false, still: vec![rasters::STILL; FLOW * FLOW],
        trodden: (Id { level: u8::MAX, ..tile::TOP }, 0), pictures: Pictures::Away,
    };
    s.jump(m, x, y);
    s
}

/// Floor before shifting the origin so a point just west of a boundary stays west of it.
#[inline(always)]
fn cell(level: u8, v: f64) -> u32 {
    let n = (1u64 << level) as f64;
    ((v * (n / ROOT)).floor() + n * 0.5).clamp(0.0, n - 1.0) as u32
}
#[inline(always)]
fn quarter_of(id: Id) -> usize { ((id.x & 1) | (id.y & 1) << 1) as usize }

impl Streamer<'_> {
    /// The tile that lies `level` levels down at a point, or the finest above it.
    pub fn under(&self, x: f64, y: f64, level: u8) -> &Arc<Tile> { &self.tiles[self.covering(Id { level, x: cell(level, x), y: cell(level, y) })].tile }

    /// Elevations of the ground and the water at a point, from the finest tile there.
    pub fn surface(&self, x: f64, y: f64) -> [f64; 2] { self.under(x, y, MAX_LEVEL).surface_at(x, y).map(f64::from) }

    /// Elevation of the ground or of the water over it.
    pub fn ground(&self, x: f64, y: f64) -> f64 { let [ground, water] = self.surface(x, y); ground.max(water) }

    /// Generates what lacks of the chain of tiles at a point, to know the exact ground at once.
    pub fn jump(&mut self, m: &Map, x: f64, y: f64) {
        self.settling = true;
        self.spawn.clear();
        let mut at = NOWHERE;
        for level in 0..=MAX_LEVEL {
            let id = self.spawn.last().map_or(tile::TOP, |up| up.child(up.quadrant(x, y)));
            self.spawn.push(id);
            let there = if level > 0 { self.tiles[at].children[quarter_of(id)] } else if self.tiles.is_empty() { NOWHERE } else { 0 };
            if there == NOWHERE || self.tiles[there].stale {
                let t = world::tile(m, id, self.tiles.get(at).map(|up| &*up.tile));
                at = self.insert(workers::prepare(t, m, self.extents, true), at);
                continue
            }
            at = there;
            let t = &mut self.tiles[at];
            (t.last_used, t.last_terrain) = (self.tick, self.tick);
            if t.layer == NONE && t.packed.heights.is_empty() { t.packed = workers::repack(m, &t.tile) }
        }
    }

    /// Adds a tile, or puts it in place of a stale one, whose children stay until others take theirs.
    fn insert(&mut self, p: Prepared, parent: usize) -> usize {
        let id = p.tile.id;
        // No younger than its parent, so that it is evicted first.
        let (last_used, above, there) = self.tiles.get(parent).map_or((self.tick, 0, NOWHERE), |up| (up.last_used, up.ocean_levels, up.children[quarter_of(id)]));
        let ocean_levels = if p.ocean.unwrap_or(above > 0) { above + 1 } else { 0 };
        let made = Resident {
            id, tile: p.tile, packed: p.rasters, layer: NONE, parent, children: [NOWHERE; 4], asked: 0, repacking: false, stale: false, last_used, last_terrain: 0,
            top: p.top, bottom: p.bottom, stands: p.stands, wooded: p.wooded, ocean_levels, shaded: Shaded::default(), slab: NONE, plants: p.plants,
        };
        if there != NOWHERE {
            let old = replace(&mut self.tiles[there], made);
            (self.tiles[there].children, self.tiles[there].asked, self.trodden.0.level) = (old.children, old.asked, u8::MAX);
            self.discard(old);
            return there
        }
        let at = self.tiles.len();
        if parent != NOWHERE { self.tiles[parent].children[quarter_of(id)] = at }
        self.slots[listing(id)] = at;
        self.tiles.push(made);
        at
    }

    /// Lets the tiles that ground shaped anew reaches grow again, from the coarsest on.
    pub fn reshape(&mut self, changed: &[Bounds]) {
        for t in self.tiles.iter_mut().filter(|t| t.id.level >= DRAINED) {
            // What a parent has changed reaches a little farther, for its samples lie farther apart.
            let near = t.id.bounds((RIMMED - N) as f64 * t.id.cell());
            t.stale |= changed.iter().any(|b| near.overlaps(b.low, b.high));
        }
        self.era += 1;
        (self.cached_rays, self.settling) = (None, true);
    }

    pub fn invalidate_shading(&mut self) { self.shading.invalidate() }

    fn loading(&self) -> usize { self.owed + self.wanted.len() + self.waiting }

    /// Work in flight: zero once the view has everything it asked for.
    pub fn backlog(&self) -> usize { self.loading() + self.shading.stale + self.draws.plan.behind as usize + (self.pictures == Pictures::Coming) as usize }

    fn tend_pictures(&mut self) {
        let laden = gpu::counts().laden > 0;
        match self.pictures {
            Pictures::Away if laden && gpu::pictures() == PICTURES_AWAY => { self.queue.send(Job::Pictures); self.pictures = Pictures::Coming }
            Pictures::Coming if gpu::pictures() == PICTURES_THERE => self.pictures = Pictures::There(self.tick),
            Pictures::There(_) if laden => self.pictures = Pictures::There(self.tick),
            Pictures::There(last) if self.tick - last > LINGER => { gpu::drop_pictures(); self.pictures = Pictures::Away }
            _ => {}
        }
    }

    /// Takes finished tiles, fills `draws` for `eye` and requests what it lacks.
    pub fn update(&mut self, eye: &Eye, sun: V, wind_dt: f64) {
        self.tick += 1;
        self.tend_pictures();
        self.fit_terrain();
        let (next, jump) = (Lod::new(eye, self.terrain_limit), !self.spawn.is_empty());
        let same = !jump && self.cached_rays == Some(self.draws.rays) && self.lod.same(&next);
        self.lod = next;
        (self.layers_left, self.slabs_left, self.waiting) = (BATCH.max(self.spawn.len()), BATCH, 0);
        let residents = self.tiles.len();
        self.evict();
        let mut at = 0;
        for k in 0..self.spawn.len() {
            if k > 0 { at = self.tiles[at].children[quarter_of(self.spawn[k])] }
            self.ensure_layer(at);
        }
        self.spawn.clear();
        self.receive();

        let (place, [x, y, z]) = (&eye.place, eye.position.xyz());
        let (seen, clearance) = ([eye.travelled[0], eye.travelled[1], z], z - self.ground(x, y));
        let d = &mut self.draws;
        d.nearby.clear();
        d.casts.iter_mut().for_each(Vec::clear);
        gpu::plan(eye.chart, &seen, &[x, y, place.scale], eye.surface, eye.pixel, clearance, &sun.xyz(), &eye.moved, wind_dt, d.volume, &mut d.plan);
        for (sun, planes) in d.sun.iter_mut().zip(d.plan.planes.chunks_exact(4)) { *sun = Planes::new(planes) }
        if same && residents == self.tiles.len() && !self.shading.directory_stale {
            // No eviction moved a slab holder. Keep the same residency and layer claims.
            for k in 0..residents {
                if self.tiles[k].last_used + 1 == self.tick { self.touch(k) }
                let t = &mut self.tiles[k];
                if t.last_terrain + 1 == self.tick { t.last_terrain = self.tick }
            }
        } else {
            self.layers_wanted = 0;
            self.wanted.clear();
            self.listed.clear();
            for chunks in [&mut d.camera, &mut d.around] { chunks.clear() }
            for quarters in [&mut d.tiles, &mut d.beside] { quarters.clear() }
            self.visit(0, Role::Terrain(self.tiles[0].layer));
            while self.owed < QUEUE_LIMIT && let Some(Reverse((.., parent, quarter, drawn))) = self.wanted.pop() {
                let t = &mut self.tiles[parent];
                t.asked |= 1 << quarter;
                self.owed += 1;
                self.queue.send(Job::Child(t.tile.clone(), quarter as u32, drawn, self.era));
            }
            let complete = !jump && self.owed == 0 && self.waiting == 0 && !self.free_slabs.is_empty();
            self.cached_rays = complete.then_some(self.draws.rays);
        }
        if self.draws.plan.light != 0 || self.draws.plan.casts != 0 {
            for t in self.listed.iter().map(|at| &self.tiles[*at]) { t.plants.light(&mut self.draws, t.id.side() as f32, t.slab) }
        }
        self.settling |= wind_dt == 0.0 && self.shading.directory_stale;
        if self.settling && self.loading() == 0 {
            self.shading.invalidate();
            gpu::forget_light();
            self.settling = false;
        }
        self.shade(place.right * sun.x() as f64 + place.ahead * sun.y() as f64 + place.up * sun.z() as f64);
        if !self.litter.0.is_empty() || !self.litter.1.is_empty() {
            let trim = self.gone >= EVICTION_BATCH;
            if trim { self.gone = 0 }
            self.queue.send(Job::Drop(take(&mut self.litter), trim));
        }
    }

    /// The slot of a resident tile.
    fn find(&self, id: Id) -> Option<usize> { Some(self.covering(id)).filter(|at| self.tiles[*at].id == id) }

    /// The slot of a tile, or of the finest above it. The grid wraps. On collisions walk the exact path as far as it exists.
    fn covering(&self, id: Id) -> usize {
        let slot = self.slots[listing(id)];
        if slot != NOWHERE && self.tiles[slot].id == id { return slot }
        let mut at = 0;
        for up in (0..id.level).rev() {
            let child = self.tiles[at].children[((id.x >> up & 1) | (id.y >> up & 1) << 1) as usize];
            if child == NOWHERE { break }
            at = child;
        }
        at
    }

    /// Takes what the workers have finished. A jump may have filled a tile in the meantime, and its parent may be gone.
    fn receive(&mut self) {
        for _ in 0..BATCH {
            let Some(done) = self.queue.take() else { return };
            self.owed -= 1;
            match done {
                Done::Child(p, era) => {
                    let (id, quarter) = (p.tile.id, quarter_of(p.tile.id));
                    let Some(above) = self.find(Id { level: id.level - 1, x: id.x / 2, y: id.y / 2 }) else { continue };
                    self.tiles[above].asked &= !(1 << quarter);
                    let there = self.tiles[above].children[quarter];
                    if era == self.era && (there == NOWHERE || self.tiles[there].stale) { self.insert(p, above); }
                }
                Done::Repacked(id, packed, era) => if let Some(at) = self.find(id) {
                    self.tiles[at].repacking = false;
                    if era == self.era { self.tiles[at].packed = packed }
                }
            }
        }
    }

    /// Pulls the terrain range in evenly when the view wants more layers than there are, so that the farthest detail goes first, and lets it back out once
    /// everything has loaded.
    fn fit_terrain(&mut self) {
        let load = self.layers_wanted as f64 / LAYER_BUDGET;
        if load > 1.0 { self.terrain_limit = self.lod.terrain / load.sqrt() } else if load < 0.95 && self.loading() == 0 { self.terrain_limit *= 1.01 }
    }

    /// Draws a resident tile in `role`, then descends into the quarters that need more detail.
    fn visit(&mut self, at: usize, role: Role) {
        self.ensure_slab(at);
        self.touch(at);
        let t = &mut self.tiles[at];
        let (id, layer, eye) = (t.id, t.layer, &self.lod.eye);
        let (bottom, top) = (t.bottom as f64, t.top as f64);
        let seen = lod::Seen {
            level: id.level, side: id.side(), bottom, top, horizon: self.lod.watcher.horizon(bottom, top), wooded: t.wooded, ocean: t.ocean_levels > 0,
        };
        // Coarser tiles may sharpen from children.
        let (draws, parent, ground) = match role {
            Role::Terrain(parent) => (true, parent, Ground { layer, cell: id.cell() as f32, origin: id.origin() }),
            Role::Under(ground) | Role::Sharper(ground) => (false, NONE, ground),
        };
        if draws { t.last_terrain = self.tick }
        if t.slab != NONE {
            self.listed.push(at);
            t.plants.list(&mut self.draws, &self.lod, id, &t.stands[4], ground, t.slab);
        }
        if !draws && id.level == MAX_LEVEL { return }

        let ocean = if t.ocean_levels >= 5 && id.level >= DRAINED { TILE_OCEAN } else { 0 };
        let place = (parent & 0xFFFF) << TILE_PARENT_SHIFT | ocean | (id.level as u32) << TILE_QUARTER_BITS;
        let z = -eye.position.z() as f32;
        for quarter in 0..4 {
            let t = &self.tiles[at];
            let child = t.children[quarter];
            let ready = child != NOWHERE && self.tiles[child].layer != NONE;
            let Some(needs) = self.lod.quarter(&seen, &t.stands[quarter], quarter, role, ready) else { continue };
            let covered = needs.loads() && self.descend(at, quarter, &needs, draws, ground);
            if draws && !covered && (needs.visible || self.draws.rays) {
                let part = &self.tiles[at].stands[quarter];
                let to = if needs.visible { &mut self.draws.tiles } else { &mut self.draws.beside };
                let (terms, cell) = (part.bend.seen(&self.lod.eye.place), (id.cell() * part.place.scale) as f32);
                to.push(TileInstance { terms, z, cell, layer, place: place | quarter as u32, tile: [id.x, id.y] });
            }
        }
    }

    /// Marks a tile as passed this tick.
    fn touch(&mut self, at: usize) {
        let t = &mut self.tiles[at];
        t.last_used = self.tick;
        if t.layer != NONE { self.shading.claim(t.id, self.tick, &self.draws.directory) }
    }

    /// Visits the child in a quarter of a tile that needs it, or requests it. True if the child draws the quarter in place of its parent, which draws
    /// terrain where `over`.
    fn descend(&mut self, at: usize, quarter: usize, needs: &Quarter, over: bool, ground: Ground) -> bool {
        let t = &self.tiles[at];
        let child = t.children[quarter];
        if (child == NOWHERE || self.tiles[child].stale) && !t.stale && t.asked >> quarter & 1 == 0 {
            if self.owed >= QUEUE_LIMIT { self.waiting += 1 } else {
                self.wanted.push(Reverse((needs.priority(t.id.side()).to_bits(), self.wanted.len(), at, quarter, needs.layered())))
            }
        }
        if child == NOWHERE { return false }
        let layered = needs.layered() && self.ensure_layer(child);
        let drawn = over && needs.terrain == Need::Draw && layered;
        if drawn { self.visit(child, Role::Terrain(ground.layer)) }
        else if layered && needs.sharper { self.visit(child, Role::Sharper(ground)) }
        else if needs.plants == Need::Draw { self.visit(child, Role::Under(ground)) }
        else { self.touch(child) }
        drawn
    }

    /// True when the tile has a terrain layer, uploading one if this tick's budget allows.
    fn ensure_layer(&mut self, at: usize) -> bool {
        self.layers_wanted += 1;
        let t = &mut self.tiles[at];
        t.last_terrain = self.tick;
        if t.layer != NONE { return true }
        // A tile that gave its layer back has its rasters packed again off this thread.
        if t.packed.heights.is_empty() {
            if !t.repacking {
                t.repacking = true;
                self.owed += 1;
                self.queue.send(Job::Repack(t.tile.clone(), self.era));
            }
            return false
        }
        if self.layers_left == 0 || self.free_layers.is_empty() {
            // Where the sheet is squeezed even the shortest sight wants more layers than there are, and the rest never come.
            if !self.free_layers.is_empty() || self.lod.terrain > lod::LEAST_TERRAIN { self.waiting += 1 }
            return false
        }
        t.layer = self.free_layers.pop().unwrap();
        let r = take(&mut t.packed);
        let (ground, flow) = (if r.ground.is_empty() { &t.tile.ground } else { &r.ground }, if r.flow.is_empty() { &self.still } else { &r.flow });
        gpu::upload_tile(t.layer, &r.heights, ground, &t.tile.canopy, flow);
        self.litter.1.push(r);
        self.layers_left -= 1;
        self.shading.directory_stale = true;
        // Finer ground can lower a rock cast from an ancestor tile.
        let margin = TALLEST as f64;
        let (bottom, top) = (t.bottom as f64, t.top as f64);
        if t.id.level > GIANT.level { self.disturb(at, margin, bottom - margin, top + margin) }
        true
    }

    /// Redraws the shadows from `low` to `high` over a tile and `reach` metres around it.
    fn disturb(&self, at: usize, reach: f64, low: f64, high: f64) {
        let (eye, whole) = (&self.lod.eye, &self.tiles[at].stands[4]);
        let middle = whole.bend.seen(&eye.place)[0];
        let (x, y) = (eye.travelled[0] + middle[0] as f64, eye.travelled[1] + middle[1] as f64);
        let half = 0.5 * self.tiles[at].id.side() * whole.place.scale + reach;
        gpu::disturb(&[x - half, y - half, low], &[x + half, y + half, high]);
    }

    /// Uploads the tile's plants to a slab if they lack one and this tick's budget allows.
    fn ensure_slab(&mut self, at: usize) {
        let t = &mut self.tiles[at];
        if t.slab != NONE || t.plants.empty() || self.free_slabs.is_empty() { return }
        if self.slabs_left == 0 { self.waiting += 1; return }
        t.slab = self.free_slabs.pop().unwrap();
        self.slabs_left -= 1;
        gpu::upload_plants(t.slab, &t.tile.plants);
        let [reach, below, above] = t.plants.reach();
        self.disturb(at, reach, -below, above);
    }

    fn evict(&mut self) {
        // Tiles kept for their plants can give back their terrain layers.
        if self.free_layers.len() < FREE_RESERVE {
            for t in self.tiles.iter_mut().filter(|t| t.layer != NONE && t.last_terrain + 1 < self.tick) {
                self.free_layers.push(t.layer);
                (t.layer, t.shaded, self.shading.directory_stale) = (NONE, Shaded::default(), true);
            }
        }
        if self.free_layers.len() >= FREE_RESERVE && self.free_slabs.len() >= FREE_RESERVE && self.tiles.len() < RESIDENT_LIMIT { return }

        // Evict oldest first, children before parents on a tie.
        let (idle, age) = (&mut self.idle, |i: &(u64, usize, Id)| (i.0, i.1));
        idle.clear();
        let old = self.tiles.iter().enumerate().filter(|(_, t)| t.last_used + 1 < self.tick);
        idle.extend(old.map(|(k, t)| (t.last_used << 5 | 31 - t.id.level as u64, k, t.id)));
        if idle.len() > EVICTION_BATCH { idle.select_nth_unstable_by_key(EVICTION_BATCH, age); }
        idle.truncate(EVICTION_BATCH);
        idle.sort_unstable_by_key(age);
        for k in 0..self.idle.len() { self.remove(self.find(self.idle[k].2).unwrap()) }
    }

    /// Takes a tile without children out of the tree. The last tile moves into its slot.
    fn remove(&mut self, at: usize) {
        let gone = self.tiles.swap_remove(at);
        self.slots[listing(gone.id)] = NOWHERE;
        let last = self.tiles.len();
        // Its parent may be the one that moved.
        let parent = if gone.parent == last { at } else { gone.parent };
        self.tiles[parent].children[quarter_of(gone.id)] = NOWHERE;
        if last != at {
            let Resident { id, parent, children, .. } = self.tiles[at];
            self.slots[listing(id)] = at;
            self.tiles[parent].children[quarter_of(id)] = at;
            for child in children { if child != NOWHERE { self.tiles[child].parent = at } }
        }
        self.discard(gone);
        self.gone += 1;
    }

    fn discard(&mut self, gone: Resident) {
        if gone.layer != NONE {
            self.free_layers.push(gone.layer);
            self.shading.directory_stale = true;
        }
        if gone.slab != NONE { self.free_slabs.push(gone.slab) }
        self.litter.0.push(gone);
    }

    /// Calls `each` with the corner of a tile and a plant for those of a size class in the leaves within `radius` of a point, across tile edges.
    pub fn nearby(&self, x: f64, y: f64, level: u8, radius: f64, mut each: impl FnMut([f64; 2], Plant)) {
        for row in cell(level, y - radius)..=cell(level, y + radius) {
            for column in cell(level, x - radius)..=cell(level, x + radius) {
                let Some(t) = self.find(Id { level, x: column, y: row }).map(|at| &self.tiles[at]).filter(|t| !t.plants.empty()) else { continue };
                let o = t.id.origin();
                t.plants.near(&t.tile, (x - o[0]) as f32, (y - o[1]) as f32, radius as f32, &mut each);
            }
        }
    }

    /// The plant that a visibility id's instance names, and its tile.
    pub fn planted(&self, instance: u32) -> Option<(Id, Plant)> {
        let t = self.tiles.iter().find(|t| t.slab == instance >> SLAB_BITS)?;
        Some((t.id, *t.tile.plants.get((instance & (1 << SLAB_BITS) - 1) as usize)?))
    }

    /// What is drawn and what is on its way.
    pub fn show(&self) -> String {
        format!("{} tile quarters, {} tiles' rasters, {} loading", self.draws.tiles.len(), LAYERS as usize - self.free_layers.len(), self.backlog())
    }

    /// The finest tile at a point, and its hash.
    pub fn under_foot(&mut self, m: &Map, x: f64, y: f64) -> String {
        let t = self.under(x, y, MAX_LEVEL);
        if self.trodden.0 != t.id { self.trodden = (t.id, t.hash(m)) }
        format!("L{} {:016x}", self.trodden.0.level, self.trodden.1)
    }
}
