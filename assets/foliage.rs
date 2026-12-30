//! How the mass of a crown shades itself.
use super::{curve, mesh};
use crate::catalog::{math::m32, simd::*};

/// An ellipsoid of foliage that shades its interior and bends normals outward.
#[derive(Clone, Copy)]
pub struct Crown { pub centre: V, pub inverse_radii: V }

/// Enclose the points, padded on every side.
pub fn around(points: &[V], padding: f32) -> Crown {
    let (low, high) = curve::bounds(points);
    let sum = points.iter().fold(V::ZERO, |sum, &p| sum + p);
    let centre = (sum / points.len().max(1) as f32).with_z((low.z() + high.z()) * 0.5);
    let radius = points.iter().fold(0.0, |r: f32, &p| r.max((p - centre).xy().length())) + padding;
    Crown { centre, inverse_radii: v3(radius, radius, ((high.z() - low.z()) * 0.5).max(0.08) + padding).recip() }
}
impl Crown {
    #[inline(always)]
    fn local(&self, point: V) -> V { (point - self.centre) * self.inverse_radii }
    pub fn outward(&self, point: V) -> V { (self.local(point) * self.inverse_radii).normalize_or(V::Z) }
    /// Zero at the centre, one on the surface.
    pub fn depth(&self, point: V) -> f32 { self.local(point).length() }
    pub fn light(&self, point: V) -> f32 {
        let local = self.local(point);
        let open = curve::smoothstep(0.22, 1.0, local.length());
        0.08 + 0.92 * open * (0.68 + 0.32 * local.z().clamp(-1.0, 1.0))
    }
}

/// Samples a side of the grid that `shade` marches, and how far apart its rows and layers lie: five registers pass over a row's end.
const N: usize = 40;
const ROW: usize = N + 8;
const LAYER: usize = ROW * N;
/// The samples around a point on the grid, from the first of them.
const AROUND: [usize; 8] = [0, 1, ROW, ROW + 1, LAYER, LAYER + 1, LAYER + ROW, LAYER + ROW + 1];

/// The first of the eight samples around a point on the grid, and the share of each.
#[inline(always)]
fn corners(point: V, origin: V, cell: f32) -> (usize, W) {
    let p = (point - origin) / cell;
    let base = p.floor();
    let shares = [(V::ONE - (p - base)).xyz(), (p - base).xyz()];
    let along = |axis: usize| W::each(|k| shares[k >> axis & 1][axis]);
    let [i, j, k] = base.xyz().map(|x| x as usize);
    (i + j * ROW + k * LAYER, along(0) * along(1) * along(2))
}

/// Let skylight fall from all sides through the mass of the leaves, on a grid finer than a bough. Each leaf
/// takes the light that arrives and leans its normal towards it: bright tops, dim undersides, dark gaps. Every
/// leaf has four vertices and covers `area`.
pub fn shade(leaves: &mut [mesh::Vertex], area: f32) {
    let (low, high) = mesh::bounds(leaves);
    let cell = ((high - low).max_element() / (N - 6) as f32).max(1e-5);
    let origin = low - V::splat(3.0 * cell);
    // Each vertex of a kite stands for a quarter of its leaf, which hides half its area on average.
    let mut depth = vec![0.0; LAYER * N];
    for v in leaves.iter() {
        if v.part() == mesh::Part::Bark { continue }
        let (first, shares) = corners(v.at(), origin, cell);
        for (at, hidden) in AROUND.iter().zip((shares * area * 0.125 / (cell * cell)).array()) { depth[first + at] += hidden }
    }
    let mut open = vec![V::ZERO; LAYER * N];
    let mut clear = vec![1.0; LAYER * N];
    let mut total = 0.0;
    for k in (0..27).filter(|&k| k != 13) {
        let step = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
        let direction = V::from(step.map(|x| x as f32));
        // The sky lights from above and the ground a little from below.
        let weight = [0.10, 0.45, 1.0][k as usize / 9] / direction.length_squared().max(1.0);
        total += weight;
        let length = direction.length();
        let toward = (direction / length).extend(1.0);
        let offset = step[0] + step[1] * ROW as isize + step[2] * LAYER as isize;
        for (z, y) in (1..N - 1).flat_map(|z| (1..N - 1).map(move |y| (z, y))) {
            let first = 1 + if step[1] > 0 { N - 1 - y } else { y } * ROW + if step[2] > 0 { N - 1 - z } else { z } * LAYER;
            let beyond = first.wrapping_add_signed(offset);
            // The share of the light that passes from each cell of the row beyond to this one.
            let mut passed = [0.0; N];
            for i in (0..N).step_by(8) { (-0.5 * (W::load(&depth[first + i..]) + W::load(&depth[beyond + i..])) * length).exp().store(&mut passed[i..]) }
            if step[1] != 0 || step[2] != 0 {
                for i in (0..N).step_by(8) { (W::load(&clear[beyond + i..]) * W::load(&passed[i..])).store(&mut passed[i..]) }
            } else if step[0] < 0 {
                for i in 1..N - 2 { passed[i] *= passed[i - 1] }
            } else {
                for i in (0..N - 3).rev() { passed[i] *= passed[i + 1] }
            }
            clear[first..first + N - 2].copy_from_slice(&passed[..N - 2]);
            for (open, through) in open[first..first + N - 2].iter_mut().zip(passed) { *open += toward * (weight * through) }
        }
    }
    for v in leaves {
        let (first, shares) = corners(v.at(), origin, cell);
        let seen = AROUND.iter().zip(shares.array()).fold(V::ZERO, |seen, (at, share)| seen + open[first + at] * share) / total;
        v.set_light(0.04 + 1.8 * m32::pow(seen.w(), 1.2));
        if v.part() == mesh::Part::Bark { continue }
        let lit = seen.truncate().normalize_or(V::Z);
        v.set_normal((v.normal() * 0.7 + lit).normalize_or(lit));
    }
}
