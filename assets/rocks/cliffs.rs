//! Scanned cliffs and boulders. The original +Z face of each cliff points downhill, along local −X.
use super::{scan, settle};
use crate::assets::{mesh::{self, Asset, Fit, Mesh, Vertex}, uv};
use crate::catalog::{layout::*, simd::*, species::VARIANTS};

/// The first scans are faces of cliffs, and the others boulders.
const FACES: usize = 6;
/// In the order of assets/scans/manifest.toml, which is also the texture layer.
const SCANS: [&str; 12] = [
    "rock_face_01", "rock_face_02", "coastal_cliff_04", "namaqualand_cliff_02", "coastal_cliff_02", "mountainside",
    "boulder_01", "rock_07", "rock_09", "stone_01", "10017-15", "12019-0",
];

/// `radius` is a share of the fitted height.
fn scanned(root: &str, layer: usize, pose: &Affine, fit: Fit, radius: f32) -> Asset {
    let mut mesh = scan::load(root, SCANS[layer], pose);
    // A boulder stands close to the eye, with its outline against the sky.
    if layer >= FACES { round(&mut mesh) }
    mesh.fit(fit);
    settle(&mut mesh);
    let flags = FLAG_SCAN | (layer as u32) << SCAN_SHIFT;
    Asset { mesh, colours: [[0.16, 0.15, 0.14], [0.31, 0.29, 0.26], [0.12, 0.18, 0.07]], flags, radius }
}

/// Split each triangle in four and lift the new points onto the curve that their normals tell of.
fn round(m: &mut Mesh) {
    let own = m.vertices.len();
    let indices = Vec::with_capacity(4 * m.indices.len());
    let corners = std::mem::replace(&mut m.indices, indices);
    m.vertices.reserve(corners.len());
    // The new points on the edges from each vertex to higher ones: a chain of where such an edge ends and the next link.
    let mut first = vec![u32::MAX; own];
    let mut middles: Vec<(u32, u32)> = Vec::with_capacity(corners.len());
    for ends in corners.as_chunks::<3>().0 {
        let [a, b, c] = *ends;
        let [ab, bc, ca] = [(a, b), (b, c), (c, a)].map(|(p, q)| {
            let (from, to) = (p.min(q), p.max(q));
            let mut at = first[from as usize];
            while at != u32::MAX && middles[at as usize].0 != to { at = middles[at as usize].1 }
            if at == u32::MAX {
                at = middles.len() as u32;
                middles.push((to, first[from as usize]));
                first[from as usize] = at;
                m.vertices.push(between(&m.vertices[from as usize], &m.vertices[to as usize]));
            }
            own as u32 + at
        });
        m.indices.extend([a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
    }
}

fn between(from: &Vertex, to: &Vertex) -> Vertex {
    let (p, q) = (from.at(), to.at());
    let (n, m) = (from.normal(), to.normal());
    let middle = 0.5 * (p + q);
    let lift = 0.5 * (n * n.dot(p - middle) + m * m.dot(q - middle));
    let mut v = mesh::vertex(middle + 0.8 * lift, (n + m).normalize_or(n), from.part(), 0.5 * (from.light() + to.light()), 0.0);
    v.uv = uv::between(from.uv, to.uv);
    v
}

fn face(root: &str, layer: usize, variant: usize, width: f32) -> Asset {
    let flip = if variant >= VARIANTS / 2 { -width } else { width };
    // Dip the beds along the fitted hillside without pulling the rim away.
    let dip = [0.08, -0.14, 0.29, -0.10, 0.13, 0.05][layer];
    let shear = Affine { y: v3(0.78 * dip, 1.0, dip), ..Affine::NONE };
    scanned(root, layer, &shear.after(&Affine { x: V::Y * -flip, y: V::X, ..Affine::NONE }), Fit::Face, 0.24)
}

pub fn cliff_ledge(root: &str, variant: usize) -> Asset { face(root, [0, 1, 3, 5, 4, 2][variant], variant, 1.15) }
pub fn cliff_buttress(root: &str, variant: usize) -> Asset {
    let layer = [3, 5, 4, 5, 1, 3][variant];
    face(root, layer, variant, if layer == 5 { 1.26 } else { 0.93 })
}
pub fn large_outcrop(root: &str, variant: usize) -> Asset { scanned(root, FACES + variant, &Affine::NONE, Fit::Buried(0.32), 0.41) }
pub fn mossy_boulder(root: &str, variant: usize) -> Asset { scanned(root, FACES + variant, &Affine::NONE, Fit::Buried(0.24), 0.45) }
