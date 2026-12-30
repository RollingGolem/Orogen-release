//! What models and plants are made of, as the shaders read it.
use super::wire::records;

records! { RECORDS:
    Plant {
        /// Metres from the tile's south-west corner, and the elevation of the foot.
        x: f32,
        y: f32,
        z: f32,
        /// Height, species, pitch, tint and uphill aspect, laid out by `catalog::layout`.
        packed: u32,
    }

    /// A group of triangles, or a voxel brick when the triangle count is zero.
    Cluster {
        /// Bounding sphere for triangles, origin and cell size for a brick.
        bounds: [f32; 4] as "float[]",
        /// Siblings share the same transition spheres and errors so they switch together.
        fine: [f32; 4] as "float[]",
        coarse: [f32; 4] as "float[]",
        error: [f32; 2] as "float[]",
        /// First corner or voxel.
        first: u32,
        /// Offset into the byte index buffer, or a snow threshold per twig.
        triangles: u32,
        /// Corners or voxels, triangles and surface flags, by `catalog::layout::CLUSTER_*`.
        counts: u32,
    }

    /// Corners use a common lattice across the variant so shared edges agree.
    Corner {
        place: u32,
        shade: u32,
    }

    Voxel {
        place: u32,
        shade: u32,
    }

    Variant {
        sphere: [f32; 4] as "float[]",
        cube: [f32; 4] as "float[]",
        colours: [[f32; 3]; 3] as "float[]",
        first: u32,
        count: u32,
        flags: u32,
        radius: f32,
        /// Horizontal reach and vertical limits of the source geometry, in model space.
        extent: [f32; 3] as "float[]",
        /// First layer of its views, and the width of their texels in model space, or zero without any.
        views: u32,
        texel: f32,
    }
}
