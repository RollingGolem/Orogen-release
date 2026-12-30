//! Reads the rock scans that `assets/scans/pack.py` writes. Their binary chunk holds the corners of the triangles, then
//! the positions, colours, atlas coordinates and normals of the vertices.
use super::STONE;
use crate::assets::{mesh::{self, Mesh}, uv};
use crate::catalog::simd::*;

/// A scan placed by `pose`, in metres with +Z up. The alpha of its colours is baked occlusion.
pub fn load(root: &str, name: &str, pose: &Affine) -> Mesh {
    let bytes = std::fs::read(format!("{root}/assets/scans/{name}.glb")).unwrap();
    let word = |at: usize| u32::from_le_bytes(*bytes[at..].first_chunk().unwrap());
    let number = |at| f32::from_bits(word(at));
    let vector = |at| v3(number(at), number(at + 4), number(at + 8));
    let chunk = 20 + word(12) as usize;
    // The first count in the header is of the corners.
    let header = std::str::from_utf8(&bytes[20..chunk]).unwrap().split_once("\"count\":").unwrap().1;
    let count: usize = header.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
    let vertices = (word(chunk) as usize - 4 * count) / 36;
    let corners = chunk + 8;
    let positions = corners + 4 * count;
    let colours = positions + 12 * vertices;
    let coordinates = colours + 4 * vertices;
    let normals = coordinates + 8 * vertices;

    // The scans have +Y up.
    let world = pose.after(&Affine { y: V::Z, z: -V::Y, ..Affine::NONE });
    let det = world.determinant();
    let [x, y, z] = [(world.y, world.z), (world.z, world.x), (world.x, world.y)].map(|(a, b)| a.cross(b) * (1.0 / det));
    let slopes = Affine { x, y, z, ..Affine::NONE };
    let mut m = mesh::with_capacity(vertices, count);
    // A mirrored scan winds the other way.
    let (second, third) = if det < 0.0 { (8, 4) } else { (4, 8) };
    for at in (corners..positions).step_by(12) { mesh::tri(&mut m.indices, word(at), word(at + second), word(at + third)) }
    m.vertices.extend((0..vertices).map(|i| {
        let light = bytes[colours + 4 * i + 3] as f32 / 255.0;
        let mut v = mesh::vertex(world.point(vector(positions + 12 * i)), slopes.vector(vector(normals + 12 * i)), STONE, light, 0.0);
        let at = coordinates + 8 * i;
        v.uv = uv::atlas(number(at), number(at + 4));
        v
    }));
    m
}
