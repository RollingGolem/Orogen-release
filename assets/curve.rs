//! Directions, ramps and curves that growers share.
use crate::catalog::{math::m32::sin_cos, simd::*};
use std::f32::consts::FRAC_PI_2;

pub const GOLDEN: f32 = 2.399_963;

pub fn smoothstep(start: f32, end: f32, x: f32) -> f32 { let t = ((x - start) / (end - start)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }
#[inline(always)]
pub fn ramp(ends: [f32; 2], t: f32) -> f32 { ends[0] + (ends[1] - ends[0]) * t }
/// One at even indices, minus one at odd.
#[inline(always)]
pub fn alternate(index: usize) -> f32 { if index.is_multiple_of(2) { 1.0 } else { -1.0 } }
#[inline(always)]
pub fn flat(angle: f32) -> V { let (s, c) = sin_cos(angle); v3(c, s, 0.0) }
/// The horizontal direction `out` raised by `pitch`.
#[inline(always)]
pub fn heading(out: V, pitch: f32) -> V { let (s, c) = sin_cos(pitch); out * c + V::Z * s }
/// The horizontal direction `out` tipped `tilt` away from upright.
#[inline(always)]
pub fn leaning(out: V, tilt: f32) -> V { heading(out, FRAC_PI_2 - tilt) }
#[inline(always)]
pub fn facing(vector: V, toward: V) -> V { if vector.dot(toward) < 0.0 { -vector } else { vector } }

/// The least and the most of all points on each axis.
#[inline]
pub fn span(points: impl Iterator<Item = V>) -> (V, V) { points.fold((V::MAX, V::MIN), |(low, high), p| (low.min(p), high.max(p))) }
pub fn bounds(points: &[V]) -> (V, V) { span(points.iter().copied()) }

#[inline(always)]
pub fn bezier(control: [V; 3], t: f32) -> V { control[0].lerp(control[1], t).lerp(control[1].lerp(control[2], t), t) }
/// `count` points of a curve over the closed unit interval.
#[inline]
pub fn path(count: usize, mut point: impl FnMut(f32) -> V) -> Vec<V> { (0..count).map(|i| point(i as f32 / (count - 1) as f32)).collect() }
pub fn bent(count: usize, control: [V; 3]) -> Vec<V> { path(count, |t| bezier(control, t)) }

/// Unit tangent through a path point's neighbours.
#[inline]
pub fn tangent(points: &[V], i: usize) -> V { (points[(i + 1).min(points.len() - 1)] - points[i.saturating_sub(1)]).normalize_or(V::Z) }

/// Position and unit tangent along a uniformly sampled path.
pub fn along(points: &[V], t: f32) -> (V, V) {
    let index = t.clamp(0.0, 1.0) * (points.len() - 1) as f32;
    let i = (index as usize).min(points.len() - 2);
    let (a, b) = (points[i], points[i + 1]);
    (a.lerp(b, index - i as f32), (b - a).normalize_or(V::Z))
}

/// Insert Hermite midpoints, keeping each bend within the radius of its forks.
#[inline]
pub fn round_limb(path: &[V], radius: impl Fn(usize) -> f32) -> Vec<V> {
    let mut smooth = Vec::with_capacity(2 * path.len());
    smooth.push(path[0]);
    for i in 1..path.len() {
        let (a, b) = (path[i - 1], path[i]);
        let bow = (tangent(path, i - 1) - tangent(path, i)) * (a.distance(b) * 0.125);
        smooth.extend([a.lerp(b, 0.5) + bow.clamp_length_max(0.55 * radius(i)), b]);
    }
    smooth
}

/// A point of the uniform Catmull-Rom curve through a path, that far along the span from point `i`.
pub fn bend(points: &[V], i: usize, t: f32) -> V {
    let [a, b, c, d] = [i.saturating_sub(1), i, i + 1, i + 2].map(|k| points[k.min(points.len() - 1)]);
    b + 0.5 * t * ((c - a) + t * ((2.0 * a - 5.0 * b + 4.0 * c - d) + t * (3.0 * (b - c) + d - a)))
}
/// That curve, with `steps` samples to each span.
pub fn spline(points: &[V], steps: usize) -> Vec<V> {
    (0..=(points.len() - 1) * steps).map(|k| bend(points, k / steps, (k % steps) as f32 / steps as f32)).collect()
}
