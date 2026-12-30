//! Split connected surfaces, simplify them, and pack triangle clusters.
use super::{Builder, Slot, voxel::voxelize};
use crate::assets::{clod::{self, Lod}, mesh::{Vertex, places}, packing, seeds, uv};
use crate::catalog::{layout::*, records, simd::*};

fn root(parents: &mut [u32], mut vertex: u32) -> usize {
    while parents[vertex as usize] != vertex {
        parents[vertex as usize] = parents[parents[vertex as usize] as usize];
        vertex = parents[vertex as usize];
    }
    vertex as usize
}

/// A mesh's triangles by how they are drawn far away.
#[derive(Default)]
pub struct Parts {
    /// Connected surfaces above the triangle limit, which simplify.
    pub surface: Vec<u32>,
    /// Smaller pieces, which go straight to voxels.
    pub loose: Vec<u32>,
}

/// Solid faces that meet in a crease are one surface.
pub fn parts(vertices: &[Vertex], indices: &[u32], flags: u32) -> Parts {
    let mut parents = places(vertices, flags);
    let mut counts = vec![0; vertices.len()];
    let flat = |t: &[u32; 3]| { let [a, b, c] = t.map(|i| vertices[i as usize].at()); (b - a).cross(c - a) == V::ZERO };
    let solid: Vec<_> = indices.as_chunks::<3>().0.iter().filter(|t| !flat(t)).collect();
    for t in &solid {
        let whole = root(&mut parents, t[0]);
        for &corner in &t[1..] {
            let other = root(&mut parents, corner);
            if other != whole { parents[other] = whole as u32; counts[whole] += counts[other] }
        }
        counts[whole] += 1;
    }
    let mut out = Parts::default();
    for t in solid {
        // The seeds of twigs stand for the tufts that show near by alone.
        let first = &vertices[t[0] as usize];
        if flags & FLAG_NEEDLES != 0 && first.cutout(flags) && first.uv & CLUSTER_SPRIG != 0 { continue }
        if counts[root(&mut parents, t[0])] > MESH_TRIANGLES { &mut out.surface } else { &mut out.loose }.extend(t);
    }
    out
}

/// The vertices that a part of a mesh uses, in the order that it does.
fn compact(vertices: &[Vertex], indices: &[u32]) -> (Vec<Vertex>, Vec<u32>) {
    let mut local = vec![u32::MAX; vertices.len()];
    let mut used = Vec::new();
    let out = indices.iter().map(|&i| {
        let own = &mut local[i as usize];
        if *own == u32::MAX { *own = used.len() as u32; used.push(vertices[i as usize]) }
        *own
    }).collect();
    (used, out)
}

pub fn simplify(b: &mut Builder, all: &[Vertex], indices: &[u32]) {
    let (vertices, local) = compact(all, indices);
    let corners = b.pack(&vertices);
    let rock = b.flags & FLAG_ROCK != 0;
    // Thin limbs would collapse into shards. They end in bricks instead.
    let clod = clod::clusters(&vertices, &local, rock);
    // An error as wide as a limb flattens it, long before it is too thin to see.
    let strictness = if rock { 1.0 } else { 2.5 };
    let strict = |lod: Lod| Lod { error: strictness * lod.error, ..lod };
    // The last clusters turn to voxels once all the others are written.
    for last in [false, true] {
        let (mut cluster, mut start) = (0, 0);
        for g in &clod.groups {
            for c in &clod.clusters[cluster..g.end as usize] {
                let own = &clod.indices[start..c.end as usize];
                start = c.end as usize;
                if (g.lod.error == f32::MAX) != last { continue }
                let fine = (c.refined >= 0).then(|| strict(clod.groups[c.refined as usize].lod));
                if last { voxelize(b, &vertices, &corners, own, fine) } else { emit(b, &vertices, &corners, own, fine, strict(g.lod)) }
            }
            cluster = g.end as usize;
        }
    }
}

/// Cut triangles into clusters, in their order.
pub fn emit(b: &mut Builder, vertices: &[Vertex], packed: &[records::Corner], indices: &[u32], fine: Option<Lod>, coarse: Lod) {
    let (mut used, mut corners) = (Vec::with_capacity(MESH_VERTICES), Vec::with_capacity(3 * MESH_TRIANGLES));
    let mut triangles = indices.as_chunks::<3>().0.iter().peekable();
    while triangles.peek().is_some() {
        // Advancing the epoch clears the vertex map in constant time.
        b.epoch += 1;
        used.clear();
        corners.clear();
        while let Some(t) = triangles.next_if(|t| corners.len() < 3 * MESH_TRIANGLES
            && (used.len() + 3 <= MESH_VERTICES || used.len() + t.iter().filter(|&&i| b.slots[i as usize].epoch != b.epoch).count() <= MESH_VERTICES)) {
            for &i in t {
                let slot = &mut b.slots[i as usize];
                if slot.epoch != b.epoch { *slot = Slot { epoch: b.epoch, local: used.len() as u32 }; used.push(i) }
                corners.push(slot.local as u8);
            }
        }
        write(b, vertices, packed, &used, &corners, fine, coarse);
    }
}

fn write(b: &mut Builder, vertices: &[Vertex], packed: &[records::Corner], used: &[u32], corners: &[u8], fine: Option<Lod>, coarse: Lod) {
    let own = || used.iter().map(|&i| &vertices[i as usize]);
    let format = if b.flags & FLAG_SCAN != 0 || own().any(|v| v.uv != 0) { CLUSTER_UV } else { 0 };
    let counts = packing::counts(used.len(), corners.len() / 3, format | b.wood);
    push(b, own(), counts, fine, coarse);
    let model = &mut b.model;
    model.corners.extend(used.iter().map(|&i| packed[i as usize]));
    if format == CLUSTER_UV {
        let uv = |i: Option<&u32>| i.map_or(0, |&i| vertices[i as usize].uv);
        model.corners.extend(used.chunks(2).map(|pair| records::Corner { place: uv(pair.first()), shade: uv(pair.get(1)) }));
    }
    model.triangles.extend_from_slice(corners);
}

/// A cluster round these vertices, whose own corners and triangles come next.
fn push<'a>(b: &mut Builder, own: impl Iterator<Item = &'a Vertex> + Clone, counts: u32, fine: Option<Lod>, coarse: Lod) {
    let (low, high) = crate::assets::curve::span(own.clone().map(Vertex::at));
    let centre = (low + high) * 0.5;
    let bounds = centre.extend(own.fold(0.0, |most: f32, v| most.max(v.at().distance_squared(centre))).sqrt()).array();
    let near = fine.unwrap_or(Lod { sphere: bounds, error: 0.0 });
    let model = &mut b.model;
    model.clusters.push(records::Cluster {
        bounds, fine: near.sphere, coarse: coarse.sphere, error: [near.error, coarse.error], first: model.corners.len() as u32,
        triangles: model.triangles.len() as u32, counts,
    });
}

/// Cuts leaves or twigs into clusters of their seeds, by the first vertex of each.
pub fn sow(b: &mut Builder, vertices: &[Vertex], feet: &[u32], fine: Option<Lod>, coarse: Lod) {
    let (twig, cube) = (b.flags & FLAG_NEEDLES != 0, b.model.variant.cube);
    for own in feet.chunks(if twig { seeds::TWIGS } else { seeds::LEAVES }) {
        let sown: Vec<_> = own.iter().flat_map(|&foot| seeds::pack_seed(&vertices[foot as usize..][..4], cube)).collect();
        let grown: Vec<_> = sown.chunks(2).flat_map(|seed| seeds::kites(seed, twig, cube)).collect();
        let span = grown.iter().map(|k| if twig { k[1].at().distance(k[2].at()) } else { k[0].at().distance(k[3].at()) }).fold(0.0, f32::max);
        let upper = span.to_bits().div_ceil(1 << (CLUSTER_SPAN_SHIFT - 1)) << CLUSTER_SPAN_SHIFT;
        let counts = packing::counts(4 * grown.len(), 2 * grown.len(), upper | CLUSTER_LEAF | if twig { CLUSTER_SPRIG } else { 0 });
        push(b, grown.iter().flatten(), counts, fine, coarse);
        if twig {
            let snow = own.iter().rev().fold(0, |word, &i| word << 8 | vertices[i as usize].uv >> uv::SNOW_SHIFT);
            b.model.clusters.last_mut().unwrap().triangles = snow;
        }
        b.model.corners.extend(sown);
    }
}

pub fn stems(b: &mut Builder, vertices: &[Vertex], shoots: &[u32], fine: Option<Lod>, coarse: Lod) {
    for own in shoots.chunks(MESH_VERTICES / STEM_CORNERS) {
        let tubes = || own.iter().map(|&i| &vertices[i as usize..][..STEM_CORNERS]);
        let counts = packing::counts(STEM_CORNERS * own.len(), STEM_FACES * own.len(), CLUSTER_STEM);
        push(b, tubes().flatten(), counts, fine, coarse);
        let cube = b.model.variant.cube;
        b.model.corners.extend(tubes().flat_map(|tube| seeds::pack_stem(tube, cube)));
    }
}
