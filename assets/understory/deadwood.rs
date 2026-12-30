//! Windthrow, broken tops and branch litter.
use crate::assets::{curve::{GOLDEN, along, alternate, flat, path}, dice::{self, Rng}, mesh::{self, Asset, Bark, Part, Ring, Taper}};
use crate::catalog::{math::m32, simd::*};

const NONE: [f32; 3] = [0.0; 3];
const STILL: [f32; 2] = [0.0; 2];

/// The radius of a snag, which spreads at the butt, `t` of the way up.
fn girth(radius: f32, tip: f32, t: f32) -> f32 {
    let down = 1.0 - t;
    let square = down * down;
    let fourth = square * square;
    radius * (1.0 - t + 0.57 * (square * (fourth * fourth))) + tip * t
}

pub fn broken_snag(mut r: Rng, variant: usize) -> Asset {
    let mut m = mesh::new();
    let lean = flat(r.angle()) * r.range(0.02, 0.19);
    let bow = flat(r.angle()) * r.range(0.0, 0.033);
    let radius = r.range(0.016, 0.032);
    let tip = radius * r.range(0.26, 0.64);
    let shaft = path(14, |t| {
        let z = t * 1.04 - 0.085;
        V::Z * z + lean * z + bow * m32::sin(z * 4.0) + r.jitter() * (0.11 * radius)
    });
    m.tube(&shaft, 14, Part::Bark, Bark::Ridged, |_, t| Ring { radius: girth(radius, tip, t), light: 0.4 + t * 0.46, sway: 0.0 });
    let top = shaft[13];
    for i in 0..9 {
        let splinter = flat(i as f32 * GOLDEN) * tip;
        let peak = top + splinter * 1.1 + V::Z * r.range(0.014, 0.10);
        let wood = Taper { radius: [0.58 * tip, 0.0002], light: [0.76, 1.0], sway: STILL };
        m.stem(&[top + splinter * 0.39 - V::Z * 0.016, top + splinter * 0.74, peak], &wood, 5, Part::Bark, Bark::Mapped);
    }
    let phase = r.angle();
    for i in 0..r.pick(16, 28) {
        // Most boughs broke off short. The few that hang on are crooked, forked and longest low down.
        let t = r.range(0.24, 0.96);
        let out = flat(phase + i as f32 * GOLDEN);
        let whole = r.unit() < if variant % 2 == 0 { 0.60 } else { 0.40 };
        let length = if whole { r.range(0.14, 0.30) * (1.3 - 0.7 * t) } else { r.range(0.03, 0.09) };
        let rise = r.range(0.1, 0.8);
        let mut at = along(&shaft, t).0;
        let bough = path(6, |s| {
            if s > 0.0 { at += (out + V::Z * (rise - 0.9 * s) + r.jitter() * 0.9) * (0.2 * length) }
            at
        });
        let butt = girth(radius, tip, t) * if whole { 0.34 } else { 0.42 };
        let wood = Taper { radius: [butt, if whole { 0.0008 } else { 0.4 * butt }], light: [0.45, 0.82], sway: STILL };
        m.stem(&bough, &wood, 6, Part::Bark, Bark::Uneven);
        if !whole { continue }
        for k in 0..3 {
            let (foot, heading) = along(&bough, 0.35 + 0.2 * k as f32);
            let aside = heading.cross(V::Z).normalize_or(V::X) * alternate(k);
            let reach = length * r.range(0.18, 0.40);
            let end = foot + (heading + aside + r.jitter() * 0.5) * (0.7 * reach);
            let bend = foot.lerp(end, 0.5) + r.jitter() * (0.14 * reach);
            m.stem(&[foot, bend, end], &Taper { radius: [0.4 * butt, 0.0006], ..wood }, 4, Part::Bark, Bark::Mapped);
        }
    }
    Asset { mesh: m, colours: [[0.092, 0.077, 0.063], NONE, NONE], flags: 0, radius }.unit_height()
}

pub fn fallen_bough(mut r: Rng, _variant: usize) -> Asset {
    let mut m = mesh::new();
    let length = r.range(1.85, 2.54);
    let branch = path(7, |t| v3((t - 0.5) * length, r.signed() * 0.12, r.range(0.012, 0.092)));
    let wood = Taper { radius: [0.086, 0.023], light: [0.51, 0.75], sway: STILL };
    m.stem(&branch, &wood, 6, Part::Bark, Bark::Uneven);
    for i in 0..r.pick(2, 5) {
        let foot = along(&branch, r.range(0.25, 0.91)).0;
        let rise = if i == 0 { 0.37 } else { r.range(0.02, 0.26) };
        let tip = foot + v3(r.range(0.20, 0.64), r.signed() * 0.61, rise);
        m.stem(&[foot, foot.lerp(tip, 0.49) + r.jitter() * 0.09, tip], &Taper { radius: [0.043, 0.009], ..wood }, 4, Part::Bark, Bark::Mapped);
    }
    mesh::plant(m, [[0.093, 0.068, 0.045], NONE, NONE], 0)
}

pub fn fallen_log(mut r: Rng, _variant: usize) -> Asset {
    let mut m = mesh::new();
    let mut seeds = r.seeds();
    let [knots, bark] = [seeds.next(), seeds.next()];
    let girth = r.range(0.16, 0.23);
    let half = r.range(1.09, 1.48);
    let phase = r.angle();
    let axis = |x: f32| v3(x, 0.08 * m32::sin(x * 1.87 + phase), -0.05 + girth * (1.0 - x * 0.09));
    let radius = |x: f32| girth * (1.0 - 0.21 * x + 0.14 * dice::noise(knots, V::X * (x * 3.0), 2));
    // Its closed ends lie in the outermost rings.
    let points: Vec<V> = (0..23).map(|k: usize| axis(half * (k.clamp(1, 21) as f32 * 0.1 - 1.1))).collect();
    m.tube(&points, 16, Part::Bark, Bark::Ridged, |k, _| {
        Ring { radius: if k == 0 || k == 22 { 0.0 } else { radius(points[k].x()) }, light: 0.6, sway: 0.0 }
    });
    for v in &mut m.vertices {
        let (p, normal) = (v.at(), v.normal());
        let grain = dice::noise(bark, v3(p.x(), normal.y() * 3.0, normal.z() * 3.0), 3);
        let split = ((p.x().abs() / half - 0.78) / 0.22).max(0.0);
        let p = p.with_x(p.x() + split * girth * (1.24 * grain + 0.46 * normal.z()));
        v.position = (p + normal * (girth * 0.14 * grain)).xyz();
    }
    let dry = Taper { radius: STILL, light: [0.52, 0.89], sway: STILL };
    for end in [-half, half] {
        let wide = radius(end);
        let along = V::X * end.signum();
        for i in 0..r.pick(6, 13) {
            let (sin, cos) = m32::sin_cos(phase + i as f32 * GOLDEN);
            let out = v3(0.0, sin, cos) * wide;
            let heel = axis(end) + out * r.range(0.55, 0.84);
            let far = along * (wide * r.range(0.21, 1.72));
            let tip = heel + far + out * r.range(0.0, 0.35);
            m.stem(&[heel - along * wide, heel, tip], &Taper { radius: [wide * 0.27, 0.002], ..dry }, 5, Part::Bark, Bark::Mapped);
        }
    }
    for i in 0..r.pick(3, 7) {
        let x = r.signed() * half * 0.86;
        let (sin, cos) = m32::sin_cos(1.33 * alternate(i) + r.signed() * 0.66);
        let way = v3(r.range(-0.26, 0.95), sin, cos);
        let root = axis(x);
        let elbow = root + way * (radius(x) * 1.22);
        let tip = elbow + (way + r.jitter() * 0.47) * r.range(0.08, 0.42);
        let knee = elbow.lerp(tip, 0.55) + r.jitter() * 0.043;
        m.stem(&[root, elbow, knee, tip], &Taper { radius: [0.39 * girth, 0.06 * girth], ..dry }, 6, Part::Bark, Bark::Uneven);
    }
    for v in &mut m.vertices { v.set_light(0.48 + 0.28 * v.normal().z() + 0.22 * (v.at().z() / 0.4).clamp(0.0, 1.0)) }
    mesh::plant(m, [[0.104, 0.076, 0.049], NONE, NONE], 0)
}
