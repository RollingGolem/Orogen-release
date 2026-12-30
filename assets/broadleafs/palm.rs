//! A leaning unbranched trunk crowned with arching and dead hanging fronds.
use super::growth::{Course, Reach, Roots};
use crate::assets::{curve::{GOLDEN, along, facing, flat, heading, leaning}, dice::Rng, foliage::Crown, mesh::{self, Asset, Bark, Leaf, Mesh, Part, Ring}};
use crate::catalog::{math::m32, simd::*, species::YOUNG};
use std::f32::consts::PI;

const SEGMENTS: usize = 14;
const LEAFLETS: usize = 34;

pub fn tropical_palm(mut r: Rng, variant: usize) -> Asset {
    let r = &mut r;
    let young = variant < YOUNG;
    let mut m = mesh::new();
    let length = if young { 0.55 } else { 0.8 } * r.range(0.92, 1.08);
    let tilt = r.range(0.15, 0.4);
    let direction = leaning(flat(r.angle()), tilt);
    let mut trunk = vec![V::ZERO];
    Course { bend: 0.035, twist: 0.0, ceiling: f32::INFINITY }.trace(r, &mut trunk, &Reach { direction, length, gnarl: 0.01, flatten: 0.0 }, 24);
    let top = trunk[24];
    let crown = Crown { centre: top + V::Z * 0.03, inverse_radii: V::splat(1.0 / 0.35) };
    let phase = r.angle();
    // Ringed with the scars of old fronds.
    let grain: Vec<_> = (0..25).map(|i| {
        let t = i as f32 / 24.0;
        Ring { radius: (0.02 - 0.007 * t) * if i % 2 == 1 { 0.9 } else { 1.0 }, light: 0.5, sway: 0.15 * t }
    }).collect();
    let roots = Roots { depth: 0.08, radius: 0.018, flute: 0.45, lobes: 8, bark: Bark::Ridged };
    roots.flared_trunk(&mut m, &trunk, &grain);
    for v in &mut m.vertices { v.set_light(crown.light(v.at())) }

    let live = r.pick(11, 15);
    let dead = r.pick(2, 3);
    for i in 0..live {
        let out = flat(phase + i as f32 * GOLDEN);
        let pitch = 1.0 - 1.15 * i as f32 / live as f32 + r.signed() * 0.12;
        let length = r.range(0.34, 0.44) * if young { 0.85 } else { 1.0 };
        frond(&mut m, r, &crown, &Frond { foot: top, out, pitch, length, dead: false });
    }
    for _ in 0..dead {
        let hanging = Frond { foot: top - V::Z * 0.02, out: flat(r.angle()), pitch: -1.2, length: r.range(0.25, 0.32), dead: true };
        frond(&mut m, r, &crown, &hanging);
    }
    let colours = [[0.24, 0.19, 0.13], [0.055, 0.145, 0.038], [0.13, 0.21, 0.05]];
    Asset { mesh: m, colours, flags: 0, radius: roots.radius }.unit_height()
}

struct Frond { foot: V, out: V, pitch: f32, length: f32, dead: bool }

fn frond(m: &mut Mesh, r: &mut Rng, crown: &Crown, f: &Frond) {
    let (rib, drop) = if f.dead { (Part::Bark, 0.02) } else { (Part::Leaf, 0.07) };
    let mut spine = vec![f.foot];
    let mut direction = heading(f.out, f.pitch);
    for i in 0..SEGMENTS {
        direction = (direction - V::Z * drop).normalize();
        spine.push(spine[i] + direction * (f.length / SEGMENTS as f32));
    }
    m.tube(&spine, 3, rib, Bark::None, |i, t| Ring { radius: 0.0045 - 0.0033 * t, light: crown.light(spine[i]), sway: 0.3 + 0.7 * t });
    for i in 1..=LEAFLETS {
        let t = i as f32 / (LEAFLETS + 1) as f32;
        let (foot, tangent) = along(&spine, t);
        let length = f.length * 0.3 * m32::pow(m32::sin(t * PI * 0.95 + 0.05), 0.6) * (1.0 - 0.3 * t) * r.range(0.85, 1.1);
        let lateral = tangent.cross(V::Z).normalize_or(f.out.cross(V::Z));
        for side in [-1.0, 1.0] {
            let out = if f.dead { lateral * (side * 0.3) + tangent * 0.3 - V::Z } else { lateral * side + tangent * 0.45 + V::Z * 0.02 };
            let direction = out.normalize();
            let tip = foot + direction * (length * 0.6);
            let light = crown.light(tip);
            let part = if !f.dead && r.unit() < light * 0.4 { Part::Shoot } else { rib };
            let normal = crown.outward(tip) * 0.6 + facing(direction.cross(tangent), V::Z) * 0.4;
            m.leaf(&Leaf { foot, direction, side: tangent, length, width: length * 0.15, normal, part, light, sway: 0.6 + 0.4 * t }, 0.45);
        }
    }
}
