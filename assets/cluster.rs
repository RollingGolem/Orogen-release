//! Large connected surfaces simplify into triangle clusters. The remaining geometry switches to voxel bricks, which coarsen until a single
//! cell covers the asset.
pub mod surface;
pub mod voxel;

use super::{mesh, packing, seeds, views};
use crate::catalog::{layout::*, records, simd::*};

pub struct Model {
    pub variant: records::Variant,
    pub clusters: Vec<records::Cluster>,
    pub corners: Vec<records::Corner>,
    /// Three indices per triangle, relative to the cluster's first corner.
    pub triangles: Vec<u8>,
    pub voxels: Vec<records::Voxel>,
    /// Layers of block pairs that picture a tree, `VIEW_LAYERS` or none.
    pub views: Vec<u64>,
}

/// The number of a vertex in the cluster that `epoch` counts.
#[derive(Clone, Copy, Default)]
pub struct Slot { epoch: u32, local: u32 }

pub struct Builder {
    flags: u32,
    /// `CLUSTER_WOOD` while it builds the limbs of a broadleaf tree.
    wood: u32,
    origin: V,
    side: f32,
    model: Model,
    levels: [Vec<voxel::Cell>; voxel::FINEST as usize + 1],
    epoch: u32,
    slots: Vec<Slot>,
    places: voxel::Places,
}
impl Builder {
    /// The corners that vertices make on the variant's lattice.
    fn pack(&self, vertices: &[mesh::Vertex]) -> Vec<records::Corner> {
        vertices.iter().map(|v| packing::corner(seeds::grid(v.at(), self.model.variant.cube), v)).collect()
    }
}

/// A `pictured` tree is drawn from its views once they are fine enough, where limbs thinner than a cell would fall apart.
pub fn hierarchy(asset: &mesh::Asset, pictured: bool) -> Model {
    let (flags, vertices, indices) = (asset.flags, &asset.mesh.vertices[..], &asset.mesh.indices[..]);
    let (low, high) = mesh::bounds(vertices);
    let side = (high - low).max_element().max(1e-4);
    let origin = (low + high - V::splat(side)) * 0.5;
    let spread = vertices.iter().fold(0.0, |most: f32, v| most.max(v.at().xy().length_squared()));
    let extent = [spread.sqrt(), low.z(), high.z()];
    let mut b = Builder {
        flags, wood: 0, origin, side, levels: Default::default(), epoch: 0, slots: vec![Slot::default(); vertices.len()], places: voxel::Places::new(),
        model: Model {
            variant: records::Variant { cube: origin.extend(side).array(), colours: asset.colours, flags, radius: asset.radius, extent, ..Default::default() },
            clusters: Vec::with_capacity(indices.len() / 150 + 16), corners: Vec::with_capacity(vertices.len()), triangles: Vec::with_capacity(indices.len()),
            voxels: Vec::with_capacity(vertices.len() / 2), views: Vec::new(),
        },
    };
    if flags & FLAG_SCAN != 0 {
        // A small UV island can be part of a much larger connected rock.
        surface::simplify(&mut b, vertices, indices);
    } else {
        let parts = surface::parts(vertices, indices, flags);
        if !parts.surface.is_empty() {
            let broadleaf = flags & FLAG_BROADLEAF != 0;
            if broadleaf { b.wood = CLUSTER_WOOD }
            surface::simplify(&mut b, vertices, &parts.surface);
            // Its leaves can then coarsen without melting the limbs.
            if broadleaf { voxel::bricks(&mut b); b.wood = 0 }
        }
        let corners = b.pack(vertices);
        voxel::voxelize(&mut b, vertices, &corners, &parts.loose, None);
    }
    voxel::bricks(&mut b);

    let mut model = b.model;
    // The pictures take long, and much memory of their own.
    drop((b.levels, b.slots, b.places));
    let centre = origin + V::splat(side * 0.5);
    let reach = |[x, y, z, radius]: [f32; 4]| v3(x, y, z).distance(centre) + radius;
    let bound = model.clusters.iter().fold(0.0, |most: f32, c| most.max(reach(c.fine)).max(reach(c.coarse)));
    // The coarsest first.
    model.clusters.sort_by_key(|c| !c.error[1].to_bits());
    if pictured { (model.views, model.variant.texel) = views::bake(asset) }
    model.variant.sphere = centre.extend(bound).array();
    model.variant.count = model.clusters.len() as u32;
    assert!(model.variant.count < (1 << CLUSTER_BITS) - 1, "more clusters than an id can name");
    model
}
