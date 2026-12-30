//! Loose stones, broken along joints and worn at the edges.
use super::{Body, DARK, MOSS, Rock, STONE, WEATHERING, Weathering};
use crate::assets::{curve::alternate, dice::Rng, mesh::{Asset, Fit}};
use crate::catalog::{math::m32, simd::*};

/// A rough cube without its corners.
fn fragment(r: &mut Rng, scale: V, rotation: V, wear: f32) -> Body {
    let mut planes: Vec<V> = [V::X, V::Y, V::Z, -V::X, -V::Y, -V::Z].into_iter().map(|n| (n + 0.28 * r.jitter()).normalize() / r.range(0.63, 0.94)).collect();
    planes.extend((0..8).map(|i| {
        let corner = v3(-alternate(i), -alternate(i >> 1), -alternate(i >> 2));
        (corner + 0.65 * r.jitter()).normalize() / r.range(0.68, 1.22)
    }));
    let mut body = cleave(r, &planes, wear);
    for p in &mut body.points { *p = rotation.turn(*p * scale) }
    body
}

fn middle(corners: &[V], face: &[u32]) -> V { face.iter().fold(V::ZERO, |sum, &i| sum + corners[i as usize]) / face.len().max(1) as f32 }

/// The solid within planes that each bound the half-space dot(n, point) <= 1, and the corners of
/// each face, anticlockwise from outside.
fn hull(planes: &[V]) -> (Vec<V>, Vec<Vec<u32>>) {
    let mut corners = Vec::new();
    let mut faces = vec![Vec::new(); planes.len()];
    for (i, &a) in planes.iter().enumerate() {
        for (j, &b) in planes[..i].iter().enumerate() {
            let ab = a.cross(b);
            for (k, &c) in planes[..j].iter().enumerate() {
                let bc = b.cross(c);
                let det = a.dot(bc);
                if det.abs() < 1e-5 { continue }
                let point = (bc + c.cross(a) + ab) / det;
                if planes.iter().any(|n| n.dot(point) > 1.00001) { continue }
                for face in [i, j, k] { faces[face].push(corners.len() as u32) }
                corners.push(point);
            }
        }
    }
    for (face, plane) in faces.iter_mut().zip(planes) {
        let centre = middle(&corners, face);
        let n = plane.normalize();
        let u = n.any_orthonormal_vector();
        let v = n.cross(u);
        let mut turns: Vec<(f32, u32)> = face.iter().map(|&i| { let p = corners[i as usize] - centre; (m32::atan2(p.dot(v), p.dot(u)), i) }).collect();
        turns.sort_by(|a, b| a.0.total_cmp(&b.0));
        *face = turns.into_iter().map(|(_, i)| i).collect();
    }
    (corners, faces)
}

fn cleave(r: &mut Rng, planes: &[V], wear: f32) -> Body {
    let (corners, faces) = hull(planes);
    // A shared chipped rim and a ring inset on each face form a continuous bevel.
    let mut points: Vec<V> = corners.iter().map(|&p| p * (1.0 - wear * r.range(0.12, 0.38))).collect();
    let mut triangles = Vec::new();
    for face in faces.iter().filter(|face| face.len() >= 3) {
        let centre = middle(&corners, face);
        let top = points.len() as u32;
        points.push(centre * (1.0 + 0.11 * wear));
        for (j, &corner) in face.iter().enumerate() {
            points.push(corners[corner as usize].lerp(centre, wear));
            let next = (j + 1) % face.len();
            let (inner, other) = (top + 1 + j as u32, top + 1 + next as u32);
            triangles.extend([[corner, face[next], inner], [inner, face[next], other], [inner, other, top]]);
        }
    }
    Body { points, triangles }
}

pub fn talus(mut r: Rng, variant: usize) -> Asset {
    let turn = V::rotation_z(r.angle());
    let pitch = V::rotation_y(0.41 * r.signed());
    let rotation = turn.after(pitch).after(V::rotation_x(0.26 * r.signed()));
    let scale = v3(1.0, r.range(0.43, 0.94), r.range(0.33, 0.65));
    Rock {
        fit: Fit::Buried(1.05), radius: 0.0, colours: [[0.19, 0.18, 0.17], [0.34, 0.33, 0.31], [0.23, 0.24, 0.25]],
        weathering: Weathering { base: [DARK, STONE, MOSS][variant % 3], ..WEATHERING },
    }.finish(vec![fragment(&mut r, scale, rotation, 0.105)])
}

pub fn river_cobbles(mut r: Rng, variant: usize) -> Asset {
    let scale = v3(r.range(0.85, 1.0), r.range(0.56, 0.86), r.range(0.38, 0.61));
    let roll = V::rotation_x(r.range(-0.25, 0.25));
    let pitch = V::rotation_y(r.range(-0.25, 0.25));
    let rotation = roll.after(pitch).after(V::rotation_z(r.angle()));
    Rock {
        fit: Fit::Buried(0.84), radius: 0.0, colours: [[0.36, 0.35, 0.33], [0.44, 0.42, 0.38], [0.20, 0.22, 0.12]],
        weathering: Weathering {
            base: if variant % 3 == 1 { STONE } else { DARK }, polished: true,
            moss: (variant % 4 == 2).then_some(0.85), underside: Some([-0.50, 0.80]),
        },
    }.finish(vec![fragment(&mut r, scale, rotation, 0.42)])
}
