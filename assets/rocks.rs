//! What rocks share: bodies, how exposure tones them, and where snow settles on them.
pub mod cliffs;
pub mod scan;
pub mod stacks;
pub mod stones;
use super::{curve, mesh::{self, Asset, Fit, Mesh, Part}};
use crate::catalog::{par, simd::*};

// Rock palettes reuse the plant parts: two stone tones, moss or a third, and shadowed dark stone.
pub const DARK: Part = Part::Bark;
pub const STONE: Part = Part::Leaf;
pub const MOSS: Part = Part::Shoot;
pub const SHADOW: Part = Part::Rock;

pub struct Body { pub points: Vec<V>, pub triangles: Vec<[u32; 3]> }

/// Lengths are shares of the height above ground.
pub struct Rock { pub fit: Fit, pub radius: f32, pub colours: [[f32; 3]; 3], pub weathering: Weathering }

/// How exposure tones the stone. The first matching rule wins: moss, underside, base.
pub struct Weathering {
    pub base: Part,
    /// Without the second, milder shade by height and hollows that rough stone takes.
    pub polished: bool,
    /// Moss grows on faces whose normal rises by more than this.
    pub moss: Option<f32>,
    /// Faces whose normal rises by less than the first lie in shadow, and have the second as their light.
    pub underside: Option<[f32; 2]>,
}
pub const WEATHERING: Weathering = Weathering { base: STONE, polished: false, moss: None, underside: None };

impl Weathering {
    /// The part and light of a surface point, by its normal and how deep it sits among its neighbours.
    fn shade(&self, point: V, normal: V, concavity: f32) -> (Part, f32) {
        if self.moss.is_some_and(|least| normal.z() > least) { return (MOSS, 0.96) }
        if let Some([below, light]) = self.underside && normal.z() < below { return (SHADOW, light) }
        let soft = 0.78 + 0.2 * point.z().clamp(0.0, 1.0) - 0.1 * concavity.clamp(0.0, 1.0);
        (self.base, if self.polished { 1.0 } else { soft })
    }
}

impl Rock {
    pub fn finish(self, mut bodies: Vec<Body>) -> Asset {
        let (low, high) = curve::span(bodies.iter().flat_map(|b| b.points.iter().copied()));
        let place = self.fit.placement(low, high);
        let mut m = mesh::new();
        for Body { points, triangles } in &mut bodies {
            for p in &mut *points { *p = place.place(*p) }
            // The summed normals of the faces around each point, and of their other corners.
            let mut around = vec![(V::ZERO, V::ZERO, 0.0); points.len()];
            let corners = |t: [u32; 3]| t.map(|i| points[i as usize]);
            // The signed volume determines outward winding for the entire body.
            let volume = triangles.iter().fold(0.0, |sum, &t| { let [a, b, c] = corners(t); sum + a.dot(b.cross(c)) });
            let first = m.vertices.len() as u32;
            for &[i, j, k] in &*triangles {
                let t = if volume < 0.0 { [i, k, j] } else { [i, j, k] };
                let [a, b, c] = corners(t);
                let normal = (b - a).cross(c - a);
                if normal.length_squared() <= 1e-18 { continue }
                for (i, others) in t.into_iter().zip([b + c, c + a, a + b]) {
                    let near = &mut around[i as usize];
                    *near = (near.0 + normal, near.1 + others, near.2 + 2.0);
                }
                m.indices.extend(t.map(|i| first + i));
            }
            for (&point, (normal, sum, count)) in points.iter().zip(around) {
                let normal = normal.normalize_or(V::Z);
                let offset = if count > 0.0 { sum / count - point } else { V::ZERO };
                let concavity = offset.dot(normal) / offset.length().max(1e-6);
                let (part, light) = self.weathering.shade(point, normal, concavity);
                let occlusion = (0.85 - 0.7 * concavity).clamp(0.3, 1.0);
                let ground = 0.55 + 0.45 * curve::smoothstep(-0.15, 0.12, point.z());
                m.vertex(point, normal, part, occlusion * ground * light, 0.0);
            }
        }
        settle(&mut m);
        Asset { mesh: m, colours: self.colours, flags: 0, radius: self.radius }
    }
}

/// Cells a side of the grid that `settle` sorts faces into: the 14 that a shape spans, and two past each end.
const N: usize = 18;
const CELLS: usize = N * N * N;

/// Store how level the broad shape of a rock is around each point, in place of its sway, and nothing under
/// an overhang. The shader lays the snow by that and by the ledges that it sees.
pub fn settle(m: &mut Mesh) {
    let (low, high) = m.bounds();
    let size = 0.075 * (high - low).max_element().max(1e-4);
    let cell = |point: V| { let [x, y, z] = ((point - low) / size).floor().xyz().map(|c| c as usize + 2); x + y * N + z * N * N };
    // Sums over the faces centred in each cell: the normal, then centre and area. Then the top of each column.
    let mut faces = vec![(V::ZERO, V::ZERO); CELLS];
    let mut tops = [f32::MIN; N * N];
    for &[a, b, c] in m.indices.as_chunks().0 {
        let [a, b, c] = [m.vertices[a as usize].at(), m.vertices[b as usize].at(), m.vertices[c as usize].at()];
        let facing = (b - a).cross(c - a) * 0.5;
        let centre = (a + b + c) / 3.0;
        let area = facing.length();
        let at = cell(centre);
        faces[at] = (faces[at].0 + facing, faces[at].1 + (centre * area).extend(area));
        tops[at % (N * N)] = tops[at % (N * N)].max(centre.z());
    }
    // The vertices in each cell see the same faces, so they go together.
    let mut members = vec![Vec::new(); CELLS];
    for (i, v) in m.vertices.iter().enumerate() { members[cell(v.at())].push(i as u32) }
    let sways = par::map(CELLS, |at| {
        let ids = &members[at];
        if ids.is_empty() { return Vec::new() }
        let (first, column) = (at.wrapping_sub(2 + 2 * N + 2 * N * N), at % (N * N) - 2 - 2 * N);
        let patches: Vec<_> = (0..125).filter_map(|k| {
            let (normal, centre) = faces[first + k % 5 + k / 5 % 5 * N + k / 25 * N * N];
            (centre.w() > 0.0).then(|| ((centre / centre.w().max(1e-12)).xyz(), normal.xyz()))
        }).collect();
        let columns: Vec<_> = (0..25).map(|k| column + k % 5 + k / 5 * N).filter(|&c| tops[c] > f32::MIN)
            .map(|c| [((c % N) as f32 - 1.5) * size + low.x(), ((c / N) as f32 - 1.5) * size + low.y(), tops[c]]).collect();
        ids.chunks(8).flat_map(|ids| {
            let mut p = [[0.0; 8]; 3];
            for (k, &i) in ids.iter().enumerate() { for (p, x) in p.iter_mut().zip(m.vertices[i as usize].position) { p[k] = x } }
            let [px, py, pz] = p.map(W::of);
            let [mut nx, mut ny, mut nz, mut covered, mut total] = [W::ZERO; 5];
            for (at, normal) in &patches {
                let (dx, dy, dz) = (at[0] - px, at[1] - py, at[2] - pz);
                let weight = (-(dx * dx + dy * dy + dz * dz) / (2.2 * size * size)).exp();
                nx += normal[0] * weight;
                ny += normal[1] * weight;
                nz += normal[2] * weight;
            }
            for [x, y, top] in &columns {
                let (dx, dy) = (*x - px, *y - py);
                let weight = (-(dx * dx + dy * dy) / (1.2 * size * size)).exp();
                covered += weight * ((*top - pz) / size * 0.4 - 0.6).unit();
                total += weight;
            }
            let turn = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();
            let rise = turn.lt(f32::INFINITY).pick(nz * turn, W::all(1.0));
            let sway = (0.5 + 1.35 * (rise - 0.66)) * (1.0 - covered / total.atleast(1e-12));
            sway.array().into_iter().take(ids.len())
        }).collect()
    });
    for (&i, sway) in members.iter().flatten().zip(sways.iter().flatten()) { m.vertices[i as usize].set_sway(*sway) }
}
