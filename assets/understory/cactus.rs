//! Ribbed columns that store the rain of a year.
use crate::assets::{curve::{GOLDEN, bezier, flat, path, ramp, tangent}, dice::Rng, mesh::{self, Asset, Mesh, Part}};
use crate::catalog::{math::m32::sin_cos, simd::*, species::YOUNG};
use std::f32::consts::TAU;

/// Two for each rib.
const SIDES: u32 = 28;

/// A column through `points` whose pleats run from its foot to its domed top.
fn column(m: &mut Mesh, points: &[V], radius: f32) {
    let first = m.vertices.len() as u32;
    let last = points.len() - 1;
    let top = tangent(points, last);
    let side = top.cross(V::Y).normalize_or(V::X);
    for i in 0..last + 5 {
        // Slim at the foot, and stoutest at two thirds.
        let t = (i as f32 / last as f32).min(1.0);
        let (rise, fall) = sin_cos(i.saturating_sub(last) as f32 * 0.39);
        let at = points[i.min(last)] + top * (radius * rise);
        let along = if i <= last { tangent(points, i) } else { top };
        let across = (side - along * along.dot(side)).normalize_or(side);
        let ahead = along.cross(across);
        for j in 0..SIDES {
            let (pleat, light) = if j % 2 == 0 { (1.0, 0.98) } else { (0.80, 0.36) };
            let (sin, cos) = sin_cos(j as f32 * TAU / SIDES as f32);
            let out = across * cos + ahead * sin;
            m.vertex(at + out * (radius * (0.80 + 0.55 * t * (1.36 - t)) * fall * pleat), out * fall + along * rise, Part::Bark, light, 0.05 * t);
        }
    }
    for a in first..first + (last as u32 + 4) * SIDES {
        let b = if (a - first) % SIDES == SIDES - 1 { a + 1 - SIDES } else { a + 1 };
        m.indices.extend([a, b, a + SIDES, b, b + SIDES, a + SIDES]);
    }
}

/// A saguaro: a spear while it is young, and with arms from some seventy years on.
pub fn saguaro(mut r: Rng, variant: usize) -> Asset {
    let (mut m, young) = (mesh::new(), variant < YOUNG);
    let radius = if young { r.range(0.052, 0.066) } else { r.range(0.029, 0.036) };
    let lean = r.jitter().with_z(0.0) * 0.02;
    column(&mut m, &path(15, |t| V::Z * (1.06 * t - 0.06) + lean * t * t), radius);
    let phase = r.angle();
    for k in 0..if young { 0 } else { r.pick(1, 6) } {
        let out = flat(phase + k as f32 * GOLDEN + 0.3 * r.signed());
        let (from, far) = (r.range(0.26, 0.52), r.range(0.075, 0.12));
        let top = from + r.range(0.14, 0.42).min(0.94 - from);
        // It leaves the trunk level, turns up at an elbow and climbs beside it.
        let (foot, elbow) = (V::Z * from + lean * (from * from), V::Z * (from + 0.015) + out * far);
        let bend = [foot, elbow - V::Z * 0.03, elbow + V::Z * 0.075];
        let mut points: Vec<V> = (0..5).map(|i| bezier(bend, i as f32 / 5.0)).collect();
        points.extend((0..8).map(|i| (elbow + out * (0.012 * i as f32 / 7.0)).with_z(ramp([from + 0.09, top], i as f32 / 7.0))));
        column(&mut m, &points, radius * r.range(0.66, 0.84));
    }
    Asset { mesh: m, colours: [[0.168, 0.200, 0.110]; 3], flags: 0, radius }.unit_height()
}
