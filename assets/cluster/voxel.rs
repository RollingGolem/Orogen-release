//! Switch terminal triangles to voxels, then combine adjacent cells up the octree.
use super::{Builder, surface::{emit, sow, stems}};
use crate::assets::{clod::Lod, curve::smoothstep, mesh::{Part, Vertex}, packing::{self, VoxelShade}, uv};
use crate::catalog::{layout::*, math::m32, records, simd::*};

pub const FINEST: u32 = 8;
/// 16 cells to a side of a brick.
const BRICK_BITS: u32 = 4;

/// What the surfaces in a cell of the octree add up to, each weighted by its area.
#[derive(Clone, Copy, Default)]
pub struct Cell {
    /// Position and weight.
    place: V,
    /// Normal and sway.
    face: V,
    /// Light, that from bark, that from shoots, and the weight of the snow on a conifer.
    tones: V,
    /// The loads at which that snow falls.
    turn: f32,
    opacity: f32,
    morton: u32,
}
impl Cell {
    #[inline(always)]
    fn merge(&mut self, other: &Cell) {
        self.place += other.place;
        self.face += other.face;
        self.tones += other.tones;
        self.turn += other.turn;
    }
    #[inline(always)] fn weight(&self) -> f32 { self.place.w() }
    #[inline(always)] fn light(&self) -> f32 { self.tones.x() }
    #[inline(always)] fn snow(&self) -> f32 { self.tones.w() }
    /// The weight of all but the snow, which takes its light from its own slope.
    #[inline(always)] fn lit(&self) -> f32 { self.weight() - self.snow() }
    #[inline(always)] fn wood(&self) -> bool { self.tones.y() > 0.5 * self.light() }
    #[inline(always)] fn brick(&self) -> u32 { self.morton >> 3 * BRICK_BITS }
    #[inline(always)] fn key(&self) -> u32 { let [x, y, z] = decode(self.morton); pack(x, y, z) }

    fn voxel(&self, origin: V, cell: f32, faintest: f32, needles: bool) -> Option<records::Voxel> {
        // Thin faint cells deterministically and preserve their expected coverage. A stem would fall to pieces.
        let stem = self.wood();
        let keep = if stem { 1.0 } else { (self.opacity / faintest).min(1.0) };
        let hash = (self.morton.wrapping_mul(0x9E37_79B1) ^ self.morton >> 16).wrapping_mul(0x27D4_EB2F);
        if (hash >> 8) as f32 * (1.0 / 16_777_216.0) >= keep { return None }
        let [all, bark, shoot, snow] = self.tones.array();
        let each = 1.0 / self.weight();
        let centre = ((self.place * each - origin) * (packing::VOXEL_STEPS / cell)).xyz().map(|x| x as u32);
        // Weight material shares by reflected light so shaded wood doesn't tint the crown.
        let reflected = 1.0 / all.max(1e-12);
        let light = m32::cbrt(all / self.lit().max(1e-3 * self.weight())).min(1.0);
        // A conifer's cell is wood or not, and keeps the load at which its snow falls below the last step.
        let steps = packing::steps(VOXEL_SHARE_BITS) as f32;
        Some(packing::voxel(centre, self.opacity / keep, (self.face * each).truncate(), VoxelShade {
            bark: if !needles { bark * reflected } else if stem { 1.0 } else { self.turn / snow.max(1e-12) * (1.0 - 1.0 / steps) },
            shoot: if needles { snow * each } else { shoot * reflected }, light: light * light, sway: self.face.w() * each,
        }))
    }
}

/// Finds the cells of a list by where they lie: `keys` holds the place of each, and `slots` guesses its number. No guess needs clearing,
/// since a wrong one leads to another key.
pub struct Places {
    /// The page of each brick, counted from one.
    pages: Box<[u32; 4096]>,
    slots: Vec<u32>,
    keys: Vec<u32>,
}
/// Four bits of each coordinate in a key, from this one on.
#[inline(always)]
fn nibbles(key: u32, from: u32) -> usize { (key >> from & 0xf | key >> from + 4 & 0xf0 | key >> from + 8 & 0xf00) as usize }
impl Places {
    pub fn new() -> Self { Self { pages: Box::new([0; 4096]), slots: Vec::new(), keys: Vec::new() } }

    /// The number of a cell, or that of the next one if it is new.
    #[inline(always)]
    fn enter(&mut self, key: u32) -> usize {
        let page = &mut self.pages[nibbles(key, 4)];
        if *page == 0 { self.slots.resize(self.slots.len() + 4096, 0); *page = (self.slots.len() / 4096) as u32 }
        let guess = &mut self.slots[(*page as usize - 1) * 4096 + nibbles(key, 0)];
        if self.keys.get(*guess as usize) != Some(&key) { *guess = self.keys.len() as u32; self.keys.push(key) }
        *guess as usize
    }
    #[inline(always)]
    fn find(&self, key: u32) -> Option<usize> {
        let page = self.pages[nibbles(key, 4)] as usize;
        if page == 0 { return None }
        let slot = self.slots[(page - 1) * 4096 + nibbles(key, 0)] as usize;
        (self.keys.get(slot) == Some(&key)).then_some(slot)
    }

    /// Adds to each of the entered cells its neighbours below and above, along one axis after the other.
    fn spread(&self, mut sums: Vec<[V; 2]>, axes: usize, passes: usize) -> Vec<[V; 2]> {
        let none = sums.len();
        let near: Vec<[u32; 6]> = self.keys.iter().map(|&key| std::array::from_fn(|side| {
            let (shift, up) = (side / 2 * 8, side % 2 == 1);
            if side / 2 >= axes || key >> shift & 255 == if up { 255 } else { 0 } { return none as u32 }
            self.find(if up { key + (1 << shift) } else { key - (1 << shift) }).unwrap_or(none) as u32
        })).collect();
        // What a missing cell adds.
        sums.push([V::ZERO; 2]);
        let mut last = sums.clone();
        for pass in 0..passes {
            std::mem::swap(&mut sums, &mut last);
            for ((out, own), near) in sums.iter_mut().zip(&last).zip(&near) {
                let (below, above) = (last[near[pass % axes * 2] as usize], last[near[pass % axes * 2 + 1] as usize]);
                *out = [below[0] + own[0] + above[0], below[1] + own[1] + above[1]];
            }
        }
        sums.truncate(none);
        sums
    }
}

#[inline(always)]
fn pack(x: u32, y: u32, z: u32) -> u32 { x | y << 8 | z << 16 }
// Interleaving the three coordinate bytes keeps siblings adjacent after sorting.
#[inline(always)]
fn encode(key: u32) -> u32 {
    let part = |shift: u32| [(8, 0xf00f), (4, 0xc_30c3), (2, 0x24_9249)].iter().fold(key >> shift & 0xff, |bits, &(by, mask)| (bits | bits << by) & mask);
    part(0) | part(8) << 1 | part(16) << 2
}
#[inline(always)]
fn decode(code: u32) -> [u32; 3] {
    [0, 1, 2].map(|axis| [(2, 0xc_30c3), (4, 0xf00f), (8, 0xff)].iter().fold(code >> axis & 0x24_9249, |bits, &(by, mask)| (bits | bits >> by) & mask))
}

/// The cells of a level of the octree.
#[derive(Clone, Copy)]
struct Grid { level: u32, origin: V, cell: f32, scale: f32 }
impl Grid {
    fn new(b: &Builder, level: u32) -> Self {
        let width = (1 << level) as f32;
        Self { level, origin: b.origin, cell: b.side / width, scale: width / b.side }
    }
    /// The packed cell that a point falls in.
    #[inline(always)]
    fn key(&self, position: V) -> u32 {
        let [x, y, z] = ((position - self.origin) * self.scale).xyz().map(|x| (x as u32).min((1 << self.level) - 1));
        pack(x, y, z)
    }
    /// The origin of the brick round a cell, and a sphere round it.
    fn brick(&self, at: [u32; 3]) -> (V, [f32; 4]) {
        let origin = self.origin + V::from(at.map(|x| (x >> BRICK_BITS << BRICK_BITS) as f32)) * self.cell;
        let half = self.cell * (1 << self.level.min(BRICK_BITS)) as f32 * 0.5;
        (origin, (origin + V::splat(half)).extend(half * 3f32.sqrt()).array())
    }
}

/// How many vertices some triangles use, their area, and their height over their longest edges, weighted by area.
fn measure(b: &mut Builder, vertices: &[Vertex], indices: &[u32]) -> (usize, f32, f32) {
    b.epoch += 1;
    let (mut unique, mut total, mut heights) = (0, 0.0, 0.0);
    for t in indices.as_chunks::<3>().0 {
        for &i in t {
            let slot = &mut b.slots[i as usize];
            if slot.epoch != b.epoch { slot.epoch = b.epoch; unique += 1 }
        }
        let [a, second, third] = t.map(|i| vertices[i as usize].at());
        let (ab, ac) = (second - a, third - a);
        let area = ab.cross(ac).length() * 0.5;
        let longest = ab.length_squared().max((ac - ab).length_squared()).max(ac.length_squared());
        total += area;
        heights += 2.0 * area * area / longest.sqrt().max(1e-12);
    }
    (unique, total, heights / total)
}

/// Start where the surface thickness and simplification error allow. Coarsen until drawing the occupied cells costs no more points than the
/// original vertices.
pub fn voxelize(b: &mut Builder, vertices: &[Vertex], corners: &[records::Corner], indices: &[u32], fine: Option<Lod>) {
    let (used, area, thickness) = measure(b, vertices, indices);
    if area == 0.0 { return }
    let smallest = thickness.max(fine.map_or(0.0, |lod| lod.error)).max(Grid::new(b, FINEST).cell);
    let mut level = (m32::log2(b.side / smallest) as u32).min(FINEST);
    let costly = |level| { let scale = Grid::new(b, level).scale; area * (scale * scale) > used as f32 * 1.4 };
    while level > 0 && costly(level) { level -= 1 }
    let mut cells = rasterize(b, vertices, indices, Grid::new(b, level));
    while cells.len() > used && level > 0 {
        cells = coarsen(&cells).collect();
        level -= 1;
    }
    b.levels[level as usize].append(&mut cells);
    cut(b, vertices, corners, indices, Grid::new(b, level), fine);
}

/// Pack the triangles of each brick into clusters of their own. A whole leaf or twig stays in one brick so its outline changes in one cut. Every
/// cutout is a `kite`, told by the one triangle that has its foot in the second slot, and a twig is told by its spine.
fn cut(b: &mut Builder, vertices: &[Vertex], corners: &[records::Corner], indices: &[u32], g: Grid, fine: Option<Lod>) {
    let triangles = indices.as_chunks::<3>().0;
    let foot = uv::STRIP_FOOT | if b.flags & FLAG_NEEDLES != 0 { uv::SPINE } else { 0 };
    let broad = b.flags & FLAG_BROADLEAF != 0;
    let stem = |v: &Vertex| broad && v.uv >= uv::STEM;
    let mut order: Vec<(u32, u32)> = (0..).zip(triangles).filter_map(|(k, t)| {
        let [first, second, third] = t.map(|i| &vertices[i as usize]);
        if second.cutout(b.flags) && second.uv & foot != foot { return None }
        if stem(first) && (first.uv != uv::STEM || second.uv != uv::STEM + 1) { return None }
        // Snow feeds the voxels and pictures. The mesh grows it from the twig itself.
        if b.flags & FLAG_NEEDLES != 0 && first.part() == Part::Rock { return None }
        Some((g.key((first.at() + second.at() + third.at()) / 3.0) & 0xf0f0f0, k))
    }).collect();
    order.sort_unstable();
    let (mut solid, mut leaves, mut shoots) = (Vec::new(), Vec::new(), Vec::new());
    for own in order.chunk_by(|a, b| a.0 == b.0) {
        solid.clear();
        leaves.clear();
        shoots.clear();
        for &(_, k) in own {
            let t = triangles[k as usize];
            if vertices[t[1] as usize].cutout(b.flags) { leaves.push(t[1]) }
            else if stem(&vertices[t[0] as usize]) { shoots.push(t[0]) }
            else { solid.extend(t) }
        }
        let far = Lod { sphere: g.brick([0, 8, 16].map(|shift| own[0].0 >> shift & 255)).1, error: g.cell };
        emit(b, vertices, corners, &solid, fine, far);
        stems(b, vertices, &shoots, fine, far);
        sow(b, vertices, &leaves, fine, far);
    }
}

/// Writes the bricks of all levels, from the finest, and leaves no cells.
pub fn bricks(b: &mut Builder) {
    for level in (0..=FINEST).rev() {
        let mut cells = merged(std::mem::take(&mut b.levels[level as usize]));
        if cells.is_empty() { continue }
        if b.flags & (FLAG_BROADLEAF | FLAG_NEEDLES) != 0 { blend(&mut b.places, &mut cells, 0.92, if level > 6 { 3 } else { 2 }) }
        // Far crowns are many, and two faint cells of theirs look like one. A near crown shows each.
        let faintest = if cells.len() <= BRICK_VOXELS { 1.0 / 63.0 } else if level + 1 < FINEST { 0.5 } else { 0.25 };
        if level > 0 { b.levels[level as usize - 1].extend(coarsen(&cells)) }
        if b.flags & FLAG_NEEDLES != 0 { drape(&mut b.places, &mut cells, level) }
        write(b, Grid::new(b, level), &cells, faintest);
    }
}

/// The cells in order, those at one place made one.
fn merged(mut cells: Vec<Cell>) -> Vec<Cell> {
    if cells.is_sorted_by(|a, b| a.morton < b.morton) { return cells }
    cells.sort_by_key(|c| c.morton);
    cells.dedup_by(|c, first| {
        let same = c.morton == first.morton;
        if same { first.opacity = either(first.opacity, c.opacity); first.merge(c) }
        same
    });
    cells
}

fn write(b: &mut Builder, g: Grid, cells: &[Cell], faintest: f32) {
    for own in cells.chunk_by(|a, b| a.brick() == b.brick()) {
        let base = decode(own[0].morton);
        let (origin, sphere) = g.brick(base);
        let first = b.model.voxels.len();
        b.model.voxels.extend(own.iter().filter_map(|c| c.voxel(origin, g.cell, faintest, b.flags & FLAG_NEEDLES != 0)));
        let coarse = if g.level == 0 { Lod { sphere, error: f32::INFINITY } }
            else { Lod { sphere: Grid::new(b, g.level - 1).brick(base.map(|x| x >> 1)).1, error: 2.0 * g.cell } };
        let end = b.model.voxels.len();
        b.model.clusters.extend((first..end).step_by(BRICK_VOXELS).map(|first| records::Cluster {
            bounds: origin.extend(g.cell).array(), fine: sphere, coarse: coarse.sphere, error: [g.cell, coarse.error], first: first as u32, triangles: 0,
            counts: packing::counts((end - first).min(BRICK_VOXELS), 0, b.wood),
        }));
    }
}

#[inline(always)]
fn either(front: f32, back: f32) -> f32 { 1.0 - (1.0 - front) * (1.0 - back) }

/// Distribute area-weighted triangle samples over the occupied cells of a grid.
fn rasterize(b: &mut Builder, vertices: &[Vertex], indices: &[u32], g: Grid) -> Vec<Cell> {
    let mut cells = Vec::with_capacity(indices.len() / 12 + 16);
    b.places.keys.clear();
    for t in indices.as_chunks::<3>().0 { sample(&mut b.places, &mut cells, g, t.map(|i| &vertices[i as usize]), b.flags) }
    for (c, &key) in cells.iter_mut().zip(&b.places.keys) {
        c.morton = encode(key);
        // A flat surface presents half its area on average. Samples can overlap.
        c.opacity = 1.0 - m32::exp(-c.weight() * 0.5 * g.scale * g.scale);
    }
    cells.sort_unstable_by_key(|c| c.morton);
    cells
}

fn sample(places: &mut Places, cells: &mut Vec<Cell>, g: Grid, corners: [&Vertex; 3], flags: u32) {
    let first = corners[0];
    let [a, second, third] = corners.map(Vertex::at);
    let (ab, ac) = (second - a, third - a);
    let cross = ab.cross(ac);
    let area = cross.length() * 0.5;
    let count = ((area * 2.5 * g.scale * g.scale).ceil() as usize).clamp(1, 512);
    let (part, needles, broadleaf) = (first.part(), flags & FLAG_NEEDLES != 0, flags & FLAG_BROADLEAF != 0);
    let bark = part == Part::Bark || part == Part::Rock && !needles;
    // The bough hides the underside of its load, which stores the load that it falls at in place of its light.
    let snow = part == Part::Rock && needles;
    if snow && cross.z() < 0.0 { return }
    // The wood under scanned leaves holds still, as its triangles are drawn.
    let still = broadleaf && part == Part::Bark;
    // A solid surface only exposes one side to an outside ray, and a scanned leaf fills part of its kite.
    let shown = if flags & FLAG_ROCK != 0 || bark { 0.5 } else if broadleaf && first.cutout(flags) { 0.73 } else { 1.0 };
    let weight = area * shown / count as f32;
    // Normals, then light, sway and whether the vertex is a shoot, as a corner and what the others add.
    let across = |[a, b, c]: [V; 3]| (a, b - a, c - a);
    let (normal, normal_ab, normal_ac) = across(corners.map(Vertex::normal));
    let (shade, shade_ab, shade_ac) = across(corners.map(|v| v3(v.light(), v.sway(), if v.part() == Part::Shoot { 1.0 } else { 0.0 })));
    // Use the centroid for one sample. Fold the R2 sequence into the triangle for more.
    let start = if count == 1 { 1.0 / 3.0 } else { 0.5 };
    for i in 0..count {
        let [u, v] = [0.754_877_7, 0.569_840_3].map(|step| (start + step * i as f32).fract());
        let (s, t) = if u + v > 1.0 { (1.0 - u, 1.0 - v) } else { (u, v) };
        let position = a + ab * s + ac * t;
        let [light, sway, shoot] = (shade + shade_ab * s + shade_ac * t).xyz();
        let light = light.max(0.0);
        let slot = places.enter(g.key(position));
        if slot == cells.len() { cells.push(Cell::default()) }
        let c = &mut cells[slot];
        c.place += position.extend(1.0) * weight;
        c.face += (normal + normal_ab * s + normal_ac * t).extend(if still { 0.0 } else { sway }) * weight;
        if snow {
            c.tones += v4(0.0, 0.0, 0.0, weight);
            c.turn += light * weight;
        } else {
            let reflected = light * light.sqrt();
            c.tones += v4(reflected, if bark { reflected } else { 0.0 }, reflected * shoot, 0.0) * weight;
        }
    }
}

/// The cells of the next level. Average the opacity along the four two-cell rays on each axis.
fn coarsen(cells: &[Cell]) -> impl Iterator<Item = Cell> {
    cells.chunk_by(|a, b| a.morton >> 3 == b.morton >> 3).map(|own| {
        let mut parent = Cell { morton: own[0].morton >> 3, ..Cell::default() };
        let mut o = [0.0; 8];
        for c in own { o[c.morton as usize & 7] = c.opacity; parent.merge(c) }
        const RAYS: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];
        parent.opacity = RAYS.iter().fold(0.0, |total, &(a, b)| total + either(o[a], o[b])) / 12.0;
        parent
    })
}

/// Give the leaves of each cell that `share` of the light, lean and colour of those around it. The boughs then part a crown into light and
/// shade, and not the few leaves of one cell against the next.
fn blend(places: &mut Places, cells: &mut [Cell], share: f32, rounds: usize) {
    places.keys.clear();
    let mut leafy: Vec<_> = cells.iter_mut().filter(|c| !c.wood() && c.snow() <= 0.5 * c.weight()).collect();
    // Light, that from bark, that from shoots, and weight. Then the normal.
    let sums = leafy.iter().map(|c| { places.enter(c.key()); [c.tones.extend(c.lit()), c.face.truncate()] }).collect();
    for (c, [sums, normal]) in leafy.iter_mut().zip(places.spread(sums, 3, 3 * rounds)) {
        let mean = c.lit() / sums.w();
        c.face = c.face.truncate().lerp(normal * mean, share).extend(c.face.w());
        c.tones = (c.tones + share * (sums * mean - c.tones)).extend(c.snow());
    }
}

/// Gather the snow of a conifer into one sheet along the top of each bough, and shade the needles beneath it. Cells that each took their own
/// share would mix white and green like salt and pepper.
fn drape(places: &mut Places, cells: &mut [Cell], level: u32) {
    let (weight, snow) = cells.iter().fold((0.0, 0.0), |(weight, snow), c| (weight + c.weight(), snow + c.snow()));
    places.keys.clear();
    let mut needles: Vec<_> = cells.iter_mut().filter(|c| !c.wood()).collect();
    // Weight, snow, its loads and the weight of the needles. Then their light.
    let sums = needles.iter().map(|c| { places.enter(c.key()); [v4(c.weight(), c.snow(), c.turn, c.lit()), V::all(c.light())] }).collect();
    // Boughs lie level, so their snow spreads sideways and never into the gap above or below.
    let sheet = places.spread(sums, 2, if level > 5 { 4 } else { 2 });
    let means: Vec<f32> = sheet.iter().map(|[s, _]| s.y() / s.x()).collect();
    // As much of the crown is white as before, so that no tree changes tone where its cells grow coarser. In a cell that holds whole boughs,
    // the needles above hide some of it.
    let white = snow / weight.max(1e-12);
    let resolved = level > 4;
    let mut order: Vec<usize> = (0..means.len()).collect();
    order.sort_by_key(|&i| !means[i].to_bits());
    let mut left = snow;
    let edge = order.iter().find(|&&i| { left -= needles[i].weight(); left <= 0.0 }).map_or(1.0, |&i| means[i]);
    let share = |&mean: &f32| if white == 0.0 { 0.0 } else if resolved { smoothstep(edge - 0.07, edge + 0.07, mean) } else { 0.42 * mean };
    let shares: Vec<f32> = means.iter().map(share).collect();
    let reach = if resolved { (6 >> (FINEST - level)).max(1) } else { 0 };
    for (i, (c, [own, light])) in needles.iter_mut().zip(sheet).enumerate() {
        let key = places.keys[i];
        let above = (1..=reach).take_while(|up| (key >> 16) + up <= 255).filter_map(|up| places.find(key + (up << 16))).fold(0.0, |sum, at| sum + shares[at]);
        // Where a cell holds whole boughs, the shade of the snow falls on most of its needles.
        let shade = if resolved { above.min(1.0) } else { (2.0 * white).min(1.0) };
        let mean = light.x() / own.w().max(1e-9) * (1.0 - 0.85 * shade);
        let shoots = c.tones.z() / c.light().max(1e-12);
        let covered = shares[i] * c.weight();
        c.turn = own.z() / own.y().max(1e-12) * covered;
        let light = mean * (c.weight() - covered);
        c.tones = v4(light, 0.0, shoots * light, covered);
    }
}
