//! Pack and read the words of the model records, as `layout` lays them out.
use super::mesh::Vertex;
use crate::catalog::{layout::*, records, simd::*};

/// The largest value of a field.
#[inline(always)]
pub fn steps(bits: u32) -> u32 { (1 << bits) - 1 }
#[inline(always)]
pub fn quantize(value: f32, max: f32) -> u32 { (value.clamp(0.0, 1.0) * max).round() as u32 }
/// A unit value as the field of `bits` at `shift`.
#[inline(always)]
pub fn pack(value: f32, shift: u32, bits: u32) -> u32 { quantize(value, steps(bits) as f32) << shift }
/// That field as a share of its largest value.
#[inline(always)]
pub fn share(word: u32, shift: u32, bits: u32) -> f32 { field(word, shift, bits) as f32 / steps(bits) as f32 }

#[inline]
pub fn octahedral(normal: V, bits: u32) -> u32 {
    let n = normal.abs().array();
    let [x, y, z] = (normal / (n[0] + n[1] + n[2]).max(1e-9)).xyz();
    let (x, y) = if z >= 0.0 { (x, y) } else { ((1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y)) };
    pack(x * 0.5 + 0.5, 0, bits) | pack(y * 0.5 + 0.5, bits, bits)
}
#[inline]
pub fn decode_normal(code: u32, bits: u32) -> V {
    let scale = 2.0 / steps(bits) as f32;
    let [x, y] = [0, bits].map(|shift| field(code, shift, bits) as f32 * scale - 1.0);
    let z = 1.0 - x.abs() - y.abs();
    let fold = (-z).max(0.0);
    v3(x - x.signum() * fold, y - y.signum() * fold, z).normalize()
}

/// `format` is the `CLUSTER_*` surface flags. A brick has no triangles.
pub fn counts(elements: usize, triangles: usize, format: u32) -> u32 { elements as u32 | (triangles as u32) << CLUSTER_ELEMENT_BITS | format }
pub fn element_count(c: &records::Cluster) -> usize { field(c.counts, 0, CLUSTER_ELEMENT_BITS) as usize }
pub fn triangle_count(c: &records::Cluster) -> usize { field(c.counts, CLUSTER_ELEMENT_BITS, CLUSTER_TRIANGLE_BITS) as usize }

/// `grid` is the vertex's place on the variant's lattice.
pub fn corner(grid: [u32; 3], v: &Vertex) -> records::Corner {
    records::Corner {
        place: grid[0] | grid[1] << CORNER_GRID_BITS | pack(v.light(), CORNER_LIGHT_SHIFT, CORNER_LIGHT_BITS),
        shade: grid[2] | octahedral(v.normal(), CORNER_NORMAL_BITS) << CORNER_NORMAL_SHIFT | (v.part() as u32) << CORNER_PART_SHIFT
            | pack(v.sway(), CORNER_SWAY_SHIFT, CORNER_SWAY_BITS),
    }
}
pub fn corner_position(c: records::Corner, cube: [f32; 4]) -> V {
    let [x, y, z] = [c.place, c.place >> CORNER_GRID_BITS, c.shade].map(|word| (word & CORNER_MAX) as f32);
    v3(cube[0], cube[1], cube[2]) + v3(x, y, z) * cube[3] / CORNER_MAX as f32
}
pub fn corner_normal(c: records::Corner) -> V { decode_normal(c.shade >> CORNER_NORMAL_SHIFT, CORNER_NORMAL_BITS) }
pub fn corner_part(c: records::Corner) -> u32 { field(c.shade, CORNER_PART_SHIFT, CORNER_PART_BITS) }
pub fn corner_light(c: records::Corner) -> f32 { share(c.place, CORNER_LIGHT_SHIFT, CORNER_LIGHT_BITS) }

/// What a voxel's surfaces average to: the shares of bark and of shoot in its reflected light, then light and sway.
/// A conifer's holds the share of snow in place of its shoots, and unless it is wood, the load at which that falls
/// in place of its bark.
#[derive(Clone, Copy)]
pub struct VoxelShade { pub bark: f32, pub shoot: f32, pub light: f32, pub sway: f32 }

/// Steps of a voxel's centre across one cell.
pub const VOXEL_STEPS: f32 = 8.0;

/// `centre` is in steps from the brick's origin.
pub fn voxel(centre: [u32; 3], coverage: f32, normal: V, s: VoxelShade) -> records::Voxel {
    let [x, y, z] = centre.map(|c| c.min(steps(VOXEL_CENTRE_BITS)));
    records::Voxel {
        place: x | y << VOXEL_CENTRE_BITS | z << 2 * VOXEL_CENTRE_BITS
            | pack(coverage, VOXEL_COVER_SHIFT, VOXEL_COVER_BITS) | pack(normal.length(), VOXEL_LENGTH_SHIFT, VOXEL_LENGTH_BITS),
        shade: octahedral(normal, VOXEL_NORMAL_BITS)
            | pack(s.bark, VOXEL_BARK_SHIFT, VOXEL_SHARE_BITS) | pack(s.shoot, VOXEL_SHOOT_SHIFT, VOXEL_SHARE_BITS)
            | pack(s.light, VOXEL_LIGHT_SHIFT, VOXEL_LIGHT_BITS) | pack(s.sway, VOXEL_SWAY_SHIFT, VOXEL_SWAY_BITS),
    }
}
/// In cells from the brick's origin.
pub fn voxel_centre(v: records::Voxel) -> V {
    let [x, y, z] = [0, 1, 2].map(|axis| field(v.place, axis * VOXEL_CENTRE_BITS, VOXEL_CENTRE_BITS) as f32);
    v3(x, y, z) / VOXEL_STEPS
}
pub fn voxel_coverage(v: records::Voxel) -> f32 { share(v.place, VOXEL_COVER_SHIFT, VOXEL_COVER_BITS) }
/// The mean normal gets shorter as surface normals diverge.
pub fn voxel_normal(v: records::Voxel) -> V { decode_normal(v.shade, VOXEL_NORMAL_BITS) * share(v.place, VOXEL_LENGTH_SHIFT, VOXEL_LENGTH_BITS) }
pub fn voxel_shade(v: records::Voxel) -> VoxelShade {
    VoxelShade {
        bark: share(v.shade, VOXEL_BARK_SHIFT, VOXEL_SHARE_BITS), shoot: share(v.shade, VOXEL_SHOOT_SHIFT, VOXEL_SHARE_BITS),
        light: share(v.shade, VOXEL_LIGHT_SHIFT, VOXEL_LIGHT_BITS), sway: share(v.shade, VOXEL_SWAY_SHIFT, VOXEL_SWAY_BITS),
    }
}
