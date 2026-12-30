//! Shrubs, bamboo, ferns and herbs of the forest floor.
pub mod cactus;
pub mod deadwood;
pub mod meadow;
use super::curve::{GOLDEN, along, alternate, bent, bezier, facing, flat, heading, path, ramp, spline};
use super::mesh::{self, Asset, Bark, Flower, Leaf, Mesh, Part, Ring, Taper};
use super::{dice::Rng, foliage::Crown};
use crate::catalog::{layout::*, math::m32, simd::*};
use std::f32::consts::TAU;

const ROOT: f32 = -0.05;

/// Leaves alternating to either side of a shoot, turning forward and shrinking toward its tip.
struct LeafRow {
    lateral: V,
    out: V,
    count: usize,
    length: [f32; 2],
    aspect: f32,
    light: f32,
    /// At the foot and at the tip.
    sway: [f32; 2],
    /// The chance that a leaf on the last quarter is new growth, where the shoot bears any.
    fresh: Option<f32>,
}

impl LeafRow {
    /// `shoot` is a point on the shoot and its tangent there, by the fraction of its length.
    fn grow(&self, m: &mut Mesh, r: &mut Rng, shoot: impl Fn(f32) -> (V, V)) {
        let out = self.out;
        for j in 0..self.count {
            let v = (j + 1) as f32 / self.count as f32;
            let (foot, forward) = shoot(v);
            let side = self.lateral * alternate(j);
            // Only the last leaves are new. They stand up small, and older ones grow uneven and hang.
            let fresh = v > 0.74 && self.fresh.is_some_and(|chance| r.unit() < chance);
            let full = ramp(self.length, r.unit()) * (1.16 - v * 0.32);
            let (length, hang) = if fresh { (full * 0.62, 0.0) } else { (full * r.range(0.62, 1.12), r.unit() * (1.35 - 0.7 * v)) };
            let direction = (side + forward * v + out * 0.3 + r.jitter() * 0.55 - V::Z * hang).normalize_or(out);
            let normal = (out * 0.50 + V::Z + r.jitter() * 0.60).normalize_or(out);
            m.lamina(&Leaf {
                foot, direction, side: direction.cross(normal).normalize_or(side), length, width: length * self.aspect, normal,
                part: if fresh { Part::Shoot } else { Part::Leaf }, light: self.light * (0.72 + 0.34 * v), sway: ramp(self.sway, v),
            });
        }
    }
}

/// Coppiced stems arch outwards, carrying alternating sprays of new growth.
pub fn hazel(mut r: Rng, _variant: usize) -> Asset {
    let r = &mut r;
    let mut m = mesh::new();
    let stems = r.pick(7, 12);
    let spread = r.range(0.48, 0.90);
    let phase = r.angle();
    for i in 0..stems {
        let t = (i as f32 / stems as f32).sqrt();
        let out = flat(phase + i as f32 * GOLDEN);
        let side = V::Z.cross(out);
        let rise = r.range(0.77, 1.00) * (1.0 - 0.48 * t * t);
        let root = out * (t * 0.10) + V::Z * ROOT;
        let stem = bent(8, [root, root + V::Z * (0.84 * rise) + r.jitter() * 0.10, out * (t * spread) + V::Z * rise]);
        m.stem(&stem, &Taper { radius: [0.010, 0.0014], light: [0.24, 0.74], sway: [0.0, 0.55] }, 5, Part::Bark, Bark::Mapped);
        for j in 0..13 {
            let u = 0.22 + 0.065 * j as f32;
            let (foot, tangent) = along(&stem, u);
            let axis = (side * alternate(j) + out * 0.43 + tangent * 0.52 + r.jitter() * 0.36).normalize();
            let length = r.range(0.21, 0.43) * (1.0 - 0.43 * u);
            let mut twig = bent(5, [foot, foot + (axis + tangent * 0.72) * (0.54 * length), foot + axis * length]);
            // It turns a little at every bud.
            for (k, bud) in twig[1..4].iter_mut().enumerate() { *bud += (V::Z * alternate(k) + r.jitter()) * (0.045 * length) }
            let light = 0.38 + 0.50 * u;
            m.stem(&twig, &Taper { radius: [0.0026, 0.0006], light: [light * 0.7, light], sway: [0.42, 0.78] }, 3, Part::Bark, Bark::None);
            LeafRow {
                lateral: V::Z.cross(axis).normalize_or(side), out, count: r.pick(15, 23), length: [0.031, 0.056], aspect: 0.77, light,
                sway: [0.0, 1.0], fresh: (u > 0.60).then_some(0.5),
            }.grow(&mut m, r, |v| along(&twig, v));
        }
    }
    mesh::plant(m, [[0.082, 0.070, 0.050], [0.049, 0.092, 0.033], [0.098, 0.143, 0.045]], FLAG_BROADLEAF)
}

pub fn river_bamboo(mut r: Rng, _variant: usize) -> Asset {
    let r = &mut r;
    let mut m = mesh::new();
    let phase = r.angle();
    for i in 0..r.pick(4, 8) {
        let out = flat(phase + GOLDEN * i as f32);
        let side = V::Z.cross(out);
        let foot = out * r.range(0.01, 0.07);
        let height = r.range(0.63, 1.0);
        let lean = out * r.range(0.045, 0.26);
        let stem = path(19, |t| foot + lean * t * t + V::Z * ramp([ROOT, height], t));
        m.tube(&stem, 6, Part::Bark, Bark::Mapped, |j, t| {
            Ring { radius: (0.007 - 0.005 * t) * if j % 2 == 0 { 1.17 } else { 1.0 }, light: 0.27 + 0.55 * t, sway: 0.55 * t }
        });
        for j in 3..=9 {
            let base = stem[2 * j];
            let axis = side * alternate(j) + out * r.signed();
            let length = r.range(0.064, 0.141);
            let tip = base + axis * length + V::Z * (0.41 * length);
            let twig = bent(5, [base, base.lerp(tip, 0.45) + V::Z * length, tip]);
            m.stem(&twig, &Taper { radius: [0.0023, 0.0004], light: [0.41, 0.96], sway: [0.42, 0.77] }, 3, Part::Bark, Bark::None);
            LeafRow {
                lateral: V::Z.cross(axis).normalize(), out, count: 13, length: [0.033, 0.060], aspect: 0.15, light: 0.32 + 0.65 * base.z(),
                sway: [0.48, 1.0], fresh: Some(0.37),
            }.grow(&mut m, r, |v| along(&twig, v));
        }
    }
    mesh::plant(m, [[0.103, 0.118, 0.042], [0.057, 0.122, 0.039], [0.178, 0.212, 0.064]], FLAG_BROADLEAF)
}

/// A dome of arching stems. `reach` is its horizontal radius and `centre` the height of its widest point.
struct Shrub {
    reach: [f32; 2],
    stems: [usize; 2],
    centre: f32,
    radius: f32,
    gnarl: f32,
    bend: [f32; 2],
    stem_pitch: [f32; 2],
    twig_pitch: [f32; 2],
    twigs: usize,
    leaves: usize,
    leaf_from: f32,
    length: [f32; 2],
    aspect: f32,
    shoot: f32,
    spray_length: f32,
    colours: [[f32; 3]; 3],
}

pub fn lush_shrub(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.75, 0.95], stems: [5, 8], centre: 0.35, radius: 0.018, gnarl: 0.05, bend: [0.20, 0.85],
        stem_pitch: [0.30, 0.90], twig_pitch: [-0.4, 1.45], twigs: 6,
        leaves: 105, leaf_from: 0.28, length: [0.026, 0.058], aspect: 0.44, shoot: 0.32, spray_length: 0.065,
        colours: [[0.088, 0.080, 0.056], [0.046, 0.093, 0.032], [0.083, 0.141, 0.042]],
    }.grow(r, false)
}

/// A thorn bush, dense to the ground, that the edges of woods are made of.
pub fn hawthorn(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.62, 0.86], stems: [8, 11], centre: 0.40, radius: 0.013, gnarl: 0.05, bend: [0.35, 0.72],
        stem_pitch: [-0.45, 1.35], twig_pitch: [-0.95, 1.5], twigs: 9,
        leaves: 190, leaf_from: 0.24, length: [0.019, 0.033], aspect: 0.74, shoot: 0.34, spray_length: 0.042,
        colours: [[0.090, 0.078, 0.060], [0.052, 0.090, 0.032], [0.094, 0.136, 0.043]],
    }.grow(r, false)
}

pub fn blossom_shrub(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.70, 0.90], stems: [5, 7], centre: 0.40, radius: 0.028, gnarl: 0.03, bend: [0.25, 0.80],
        stem_pitch: [0.30, 0.90], twig_pitch: [-0.3, 1.45], twigs: 6,
        leaves: 78, leaf_from: 0.32, length: [0.044, 0.072], aspect: 0.36, shoot: 0.00, spray_length: 0.060,
        colours: [[0.14, 0.10, 0.08], [0.04, 0.105, 0.038], [0.72, 0.24, 0.38]],
    }.grow(r, true)
}

pub fn tamarisk(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.79, 1.13], stems: [6, 11], centre: 0.21, radius: 0.019, gnarl: 0.072, bend: [0.42, 1.19],
        stem_pitch: [0.15, 1.27], twig_pitch: [0.02, 1.44], twigs: 5,
        leaves: 37, leaf_from: 0.34, length: [0.057, 0.112], aspect: 0.17, shoot: 0.42, spray_length: 0.131,
        colours: [[0.124, 0.071, 0.035], [0.084, 0.115, 0.060], [0.216, 0.195, 0.090]],
    }.grow(r, false)
}

pub fn bank_willow(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.62, 0.88], stems: [8, 13], centre: 0.26, radius: 0.015, gnarl: 0.038, bend: [0.16, 1.04],
        stem_pitch: [0.20, 1.25], twig_pitch: [0.05, 1.52], twigs: 5,
        leaves: 90, leaf_from: 0.27, length: [0.041, 0.074], aspect: 0.21, shoot: 0.39, spray_length: 0.074,
        colours: [[0.122, 0.078, 0.042], [0.073, 0.116, 0.048], [0.158, 0.204, 0.084]],
    }.grow(r, false)
}

pub fn mountain_juniper(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [1.08, 1.54], stems: [6, 9], centre: 0.06, radius: 0.045, gnarl: 0.14, bend: [0.66, 0.13],
        stem_pitch: [0.02, 0.49], twig_pitch: [0.09, 1.15], twigs: 6,
        leaves: 43, leaf_from: 0.26, length: [0.063, 0.123], aspect: 0.33, shoot: 0.25, spray_length: 0.071,
        colours: [[0.103, 0.068, 0.049], [0.050, 0.082, 0.041], [0.105, 0.143, 0.057]],
    }.grow(r, false)
}

pub fn alpine_heather(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [1.10, 1.30], stems: [7, 10], centre: 0.00, radius: 0.040, gnarl: 0.08, bend: [0.55, 0.30],
        stem_pitch: [0.05, 0.45], twig_pitch: [0.00, 1.45], twigs: 4,
        leaves: 34, leaf_from: 0.20, length: [0.060, 0.100], aspect: 0.30, shoot: 0.40, spray_length: 0.080,
        colours: [[0.16, 0.14, 0.12], [0.065, 0.095, 0.048], [0.22, 0.13, 0.14]],
    }.grow(r, false)
}

/// An open bush of small, resinous leaves on grey stems, as creosote is.
pub fn desert_scrub(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.55, 0.80], stems: [7, 11], centre: 0.34, radius: 0.015, gnarl: 0.055, bend: [0.30, 0.70],
        stem_pitch: [0.25, 1.15], twig_pitch: [-0.1, 1.45], twigs: 7,
        leaves: 58, leaf_from: 0.38, length: [0.024, 0.044], aspect: 0.44, shoot: 0.40, spray_length: 0.055,
        colours: [[0.190, 0.165, 0.130], [0.098, 0.120, 0.052], [0.205, 0.200, 0.080]],
    }.grow(r, false)
}

/// A dense cushion of narrow leaves, silver with down.
pub fn sagebrush(r: Rng, _variant: usize) -> Asset {
    Shrub {
        reach: [0.62, 0.88], stems: [8, 12], centre: 0.33, radius: 0.017, gnarl: 0.075, bend: [0.36, 0.70],
        stem_pitch: [0.02, 1.20], twig_pitch: [-0.50, 1.50], twigs: 9,
        leaves: 72, leaf_from: 0.30, length: [0.034, 0.060], aspect: 0.27, shoot: 0.34, spray_length: 0.052,
        colours: [[0.160, 0.130, 0.100], [0.186, 0.190, 0.132], [0.278, 0.270, 0.180]],
    }.grow(r, false)
}

impl Shrub {
    fn grow(&self, mut r: Rng, blossoms: bool) -> Asset {
        let r = &mut r;
        let reach = ramp(self.reach, r.unit());
        let stems = r.pick(self.stems[0], self.stems[1]);
        let radii = v3(reach, reach, 1.0 - self.centre);
        let crown = Crown { centre: V::Z * self.centre, inverse_radii: radii.recip() };
        // A point on the dome at `scale` times its radius.
        let skin = |angle: f32, pitch: f32, scale: f32| crown.centre + heading(flat(angle), pitch) * radii * scale;
        let mut m = mesh::new();
        for i in 0..stems {
            let angle = (i as f32 + r.signed() * 0.35) / stems as f32 * TAU;
            let end = skin(angle, ramp(self.stem_pitch, r.unit()), r.range(0.45, 0.7));
            let root = flat(angle) * r.range(0.0, 0.07) + V::Z * (3.0 * ROOT);
            let bend = end * v3(self.bend[0], self.bend[0], self.bend[1]);
            let stem = path(7, |t| bezier([root, bend, end], t) + r.jitter() * (self.gnarl * 4.0 * t * (1.0 - t)));
            // Its root goes down far enough for the steepest ground.
            let mut rooted = vec![root.with_z(12.0 * ROOT)];
            rooted.extend(spline(&stem, 2));
            let wood = Taper { radius: [self.radius, self.radius * 0.12], light: [0.15, 0.5], sway: [0.0, 0.3] };
            m.stem(&rooted, &wood, 6, Part::Bark, Bark::Mapped);
            for _ in 0..self.twigs {
                let from = along(&stem, r.range(0.35, 1.0)).0;
                let tip = skin(angle + r.signed() * 1.1, ramp(self.twig_pitch, r.unit()), r.range(0.64, 1.12));
                self.twig(&mut m, r, &crown, from, tip);
                if blossoms && r.unit() < 0.72 { blossom(&mut m, r, &crown, tip) }
            }
        }
        mesh::plant(m, self.colours, FLAG_BROADLEAF | if blossoms { FLAG_ACCENT_SHOOT | FLAG_REGIONAL_TINT } else { 0 })
    }

    fn twig(&self, m: &mut Mesh, r: &mut Rng, crown: &Crown, from: V, tip: V) {
        let bow = from.lerp(tip, 0.5) + V::Z * 0.04 + r.jitter() * self.gnarl;
        let twig = bent(5, [from, 2.0 * bow - from.midpoint(tip), tip]);
        let radius = [self.radius * 0.34, self.radius * 0.08];
        m.stem(&twig, &Taper { radius, light: [crown.light(from), crown.light(tip)], sway: [0.3, 0.7] }, 3, Part::Bark, Bark::None);
        let sprays = self.leaves.div_ceil(11);
        for i in 0..sprays {
            let u = (i as f32 + r.unit()) / sprays as f32;
            let (base, tangent) = along(&twig, ramp([self.leaf_from, 1.0], u));
            let out = crown.outward(base);
            let depth = crown.depth(base).min(1.0);
            let light = crown.light(base);
            let growth = (flat(i as f32 * GOLDEN) + tangent * 0.78 + V::Z * 0.34).normalize_or(out);
            let end = base + growth * (self.spray_length * r.range(1.0, 2.3));
            m.stem(&[base, end], &Taper { radius: [radius[1], 0.0006], light: [light * 0.78, light], sway: [0.50, 0.82] }, 3, Part::Bark, Bark::None);
            LeafRow {
                lateral: V::Z.cross(growth).normalize_or(V::X), out, count: r.pick(7, 12), length: self.length, aspect: self.aspect, light,
                sway: [0.4 + 0.6 * depth; 2], fresh: (depth > 0.68).then_some(self.shoot),
            }.grow(m, r, |v| (base.lerp(end, v), growth));
        }
    }
}

fn blossom(m: &mut Mesh, r: &mut Rng, crown: &Crown, tip: V) {
    let out = crown.outward(tip);
    for _ in 0..r.pick(5, 7) {
        let size = r.range(0.020, 0.032);
        let centre = tip + r.jitter() * 0.032 + out * 0.018;
        let face = (out + r.jitter() * 0.35 + V::Z * 0.4).normalize();
        m.flower(r, &Flower { centre, face, petals: 5, size, cup: 0.6, light: crown.light(centre) });
    }
}

/// A rosette of swords below a stalk of flowers.
pub fn yucca(mut r: Rng, _variant: usize) -> Asset {
    let mut m = mesh::new();
    let swords = r.pick(18, 26);
    for i in 0..swords {
        let t = i as f32 / swords as f32;
        let out = flat(i as f32 * GOLDEN + r.signed() * 0.2);
        let length = r.range(0.9, 1.05) * (0.62 - 0.22 * t);
        let root = out * 0.03 + V::Z * (ROOT + 0.02);
        let direction = heading(out, 0.35 + 0.85 * t);
        let tip = root + direction * length + out * (length * 0.1) - V::Z * (length * 0.25 * (1.0 - t));
        let points = bent(8, [root, root + direction * (length * 0.55), tip]);
        m.tube(&points, 4, Part::Leaf, Bark::None, |_, t| Ring {
            radius: length * 0.095 * m32::pow(1.0 - t, 0.8) * (0.55 + 2.0 * t).min(1.0) + 0.001, light: 0.35 + 0.65 * t, sway: 0.15 * t * t,
        });
        m.leaf(&Leaf {
            foot: points[6], direction: (points[7] - points[6]).normalize_or(direction), side: V::Z.cross(out),
            length: length * 0.15, width: length * 0.05, normal: out, part: Part::Shoot, light: 1.0, sway: 0.15,
        }, 0.1);
    }
    let stalk = bent(9, [V::Z * ROOT, V::Z * 0.5, r.jitter().with_z(0.0) * 0.05 + V::Z]);
    m.stem(&stalk, &Taper { radius: [0.035, 0.012], light: [0.35, 0.9], sway: [0.0, 0.3] }, 5, Part::Bark, Bark::Mapped);
    for _ in 0..r.pick(6, 8) {
        let at = along(&stalk, r.range(0.6, 0.95)).0;
        let tip = at + (flat(r.angle()) + V::Z * 0.7).normalize() * r.range(0.06, 0.12);
        let wood = Taper { radius: [0.008, 0.004], light: [0.8, 0.95], sway: [0.3, 0.5] };
        m.stem(&[at, at.lerp(tip, 0.5) + V::Z * 0.01, tip], &wood, 3, Part::Bark, Bark::None);
        m.flower(&mut r, &Flower { centre: tip, face: V::Z, petals: 4, size: 0.035, cup: 0.7, light: 1.0 });
    }
    mesh::plant(m, [[0.25, 0.21, 0.16], [0.14, 0.16, 0.085], [0.26, 0.23, 0.11]], 0)
}

pub fn jungle_fern(r: Rng, _variant: usize) -> Asset { fern(r, false, false) }
pub fn wood_fern(r: Rng, _variant: usize) -> Asset { fern(r, true, false) }
pub fn tree_fern(r: Rng, _variant: usize) -> Asset { fern(r, false, true) }

/// Leaflets a side of a wood fern's pinna.
const LEAFLETS: usize = 9;

fn fern(mut r: Rng, wood: bool, tree: bool) -> Asset {
    let mut m = mesh::new();
    let mut base = V::Z * ROOT;
    if tree {
        let height = r.range(0.94, 1.85);
        let end = flat(r.angle()) * r.range(0.03, 0.24) + V::Z * height;
        let trunk = bent(10, [base, end - V::Z * (height * 0.55), end]);
        m.stem(&trunk, &Taper { radius: [0.054, 0.041], light: [0.30, 0.60], sway: [0.0, 0.13] }, 10, Part::Bark, Bark::Uneven);
        base = end;
        for i in 0..17 {
            let out = flat(GOLDEN * i as f32);
            let start = end - V::Z * (0.012 * i as f32);
            let tip = start + out * r.range(0.06, 0.12) + V::Z * r.range(0.036, 0.14);
            let stub = Taper { radius: [0.031, 0.008], light: [0.27, 0.46], sway: [0.13, 0.36] };
            m.stem(&[start, start + out * 0.056, tip], &stub, 6, Part::Bark, Bark::Mapped);
        }
    }
    let fronds = if wood { r.pick(6, 10) } else { r.pick(9, 14) };
    for frond in 0..fronds {
        let out = flat((frond as f32 + r.signed() * 0.3) / fronds as f32 * TAU);
        let side = V::Z.cross(out);
        let up = r.unit();
        let length = r.range(0.85, 1.1);
        let root = base + out * r.range(0.0, 0.05);
        let tip = if tree { -0.21 + up } else if wood { 0.04 + 0.66 * up } else { 0.25 + 0.55 * up };
        let top = root + out * (length * (0.95 - 0.35 * up)) + V::Z * (length * tip);
        let rachis = bent(9, [root, root + out * (length * 0.24) + V::Z * (length * (0.9 + 0.4 * up)), top]);
        let pairs = if wood { r.pick(19, 27) } else { r.pick(14, 20) };
        m.stem(&rachis, &Taper { radius: [0.012, 0.003], light: [0.35, 1.0], sway: [0.0, 1.0] }, 3, Part::Bark, Bark::None);
        for k in 0..pairs {
            let t = 0.12 + 0.86 * (k as f32 + 0.5) / pairs as f32;
            let (at, tangent) = along(&rachis, t);
            let size = length * 0.2 * m32::pow(1.0 - t, 0.7) * ((t + 0.05) * 5.0).min(1.0);
            let plane = facing(side.cross(tangent).normalize_or(V::Z), V::Z);
            for hand in [-1.0, 1.0] {
                let (sin, cos) = m32::sin_cos(r.range(0.4, 0.55));
                let direction = (side * (hand * cos) + tangent * sin - plane * 0.15).normalize();
                let pinna = Leaf {
                    foot: at, direction, side: plane.cross(direction).normalize_or(tangent), length: size, width: size * 0.34,
                    normal: plane * 0.6 + V::Z * 0.5 + out * 0.3, part: if t > 0.8 { Part::Shoot } else { Part::Leaf },
                    light: 0.4 + 0.6 * t, sway: 0.3 + 0.7 * t,
                };
                if !wood {
                    m.lamina(&pinna);
                    continue;
                }
                // Leaflets shorten along a pinna that arches over and nods at its tip.
                let nod = tangent * 0.22 - plane * r.range(0.25, 0.75);
                for u in (0..LEAFLETS).map(|l| l as f32 / LEAFLETS as f32) {
                    let foot = at + (direction * u + nod * (0.7 * u * u)) * size;
                    let along = (direction + nod * (1.4 * u)).normalize();
                    let across = plane.cross(along).normalize_or(tangent);
                    let reach = 0.21 * size * m32::pow(1.0 - u, 0.6);
                    for hand in [-1.0, 1.0] {
                        let direction = (across * hand + along * (0.5 + u) - plane * 0.2).normalize();
                        let normal = pinna.normal + across * (0.35 * hand);
                        m.spike(&Leaf { foot, direction, side: along, length: reach * r.range(0.8, 1.15), width: 0.13 * size, normal, ..pinna });
                    }
                }
            }
        }
    }
    for _ in 0..r.pick(1, 3) {
        let out = flat(r.angle());
        let height = r.range(0.25, 0.4);
        let tip = base + V::Z * height + out * 0.035;
        let mut crozier = bent(5, [base, tip - V::Z * height * 0.5, tip]);
        for i in 1..=14 {
            let t = i as f32 / 14.0;
            let (s, c) = m32::sin_cos(1.4 * TAU * t);
            crozier.push(tip + out * 0.034 + (V::Z * s - out * c) * (0.034 - 0.026 * t));
        }
        let part = if wood { Part::Shoot } else { Part::Bark };
        m.stem(&crozier, &Taper { radius: [0.012, 0.005], light: [0.4, 1.0], sway: [0.0, 0.5] }, 3, part, Bark::None);
    }
    let (colours, flags) = if wood {
        ([[0.072, 0.084, 0.028], [0.056, 0.107, 0.027], [0.154, 0.197, 0.048]], 0)
    } else {
        ([[0.078, 0.060, 0.033], [0.036, 0.108, 0.042], [0.10, 0.191, 0.071]], FLAG_BROADLEAF)
    };
    Asset { mesh: m, colours, flags, radius: if tree { 0.054 } else { 0.0 } }.unit_height()
}

/// Low runners, each petiole carrying three folded, heart-shaped leaflets.
pub fn wood_sorrel(mut r: Rng, _variant: usize) -> Asset {
    let mut m = mesh::new();
    let phase = r.angle();
    let stems = r.pick(13, 22);
    for i in 0..stems {
        let angle = phase + i as f32 * GOLDEN;
        let out = flat(angle);
        let far = (i as f32 / stems as f32).sqrt();
        let foot = out * (far * 1.14) - V::Z * (0.09 + 0.28 * far);
        let height = r.range(0.52, 0.91) * (1.0 - 0.6 * far * far);
        let centre = foot.with_z(height) + out * r.range(0.08, 0.41);
        let petiole = Taper { radius: [0.012, 0.006], light: [0.28, 0.78], sway: [0.0, 0.35] };
        m.stem(&[foot, foot.lerp(centre, 0.63) - out * 0.10, centre], &petiole, 3, Part::Bark, Bark::None);
        let size = r.range(0.17, 0.32);
        let pitch = r.range(-0.44, 0.32);
        for j in 0..3 {
            let radial = flat(angle + j as f32 * (TAU / 3.0));
            let side = V::Z.cross(radial);
            let blade = heading(radial, pitch);
            let face = blade.cross(side);
            for hand in [-1.0, 1.0] {
                m.lamina(&Leaf {
                    foot: centre, direction: blade + side * (0.22 * hand), side: side + face * (0.39 * hand),
                    length: size, width: size * 0.70, normal: face - side * (0.34 * hand),
                    part: if height > 0.62 { Part::Shoot } else { Part::Leaf }, light: 0.54 + 0.45 * height, sway: 0.36,
                });
            }
        }
    }
    mesh::plant(m, [[0.075, 0.062, 0.026], [0.044, 0.084, 0.032], [0.088, 0.134, 0.044]], FLAG_BROADLEAF)
}

/// Fans of long, paired blades spreading from one rhizome.
pub fn wild_ginger(mut r: Rng, _variant: usize) -> Asset {
    let mut m = mesh::new();
    let phase = r.angle();
    for i in 0..r.pick(4, 7) {
        let out = flat(phase + i as f32 * GOLDEN);
        let foot = out * r.range(0.02, 0.31) + V::Z * ROOT;
        let length = r.range(0.38, 0.91);
        let tip = foot + (V::Z + out * r.range(0.18, 0.77)) * length;
        let axis = bent(5, [foot, foot + V::Z * (length * 0.69), tip]);
        m.stem(&axis, &Taper { radius: [0.012, 0.004], light: [0.28, 0.7], sway: [0.0, 0.6] }, 4, Part::Bark, Bark::None);
        LeafRow {
            lateral: V::Z.cross(out), out, count: r.pick(5, 9), length: [0.32, 0.61], aspect: 0.37, light: 0.87,
            sway: [0.53, 1.0], fresh: Some(0.33),
        }.grow(&mut m, &mut r, |v| along(&axis, 0.28 + 0.72 * v));
    }
    mesh::plant(m, [[0.117, 0.103, 0.033], [0.038, 0.114, 0.043], [0.129, 0.219, 0.065]], FLAG_BROADLEAF)
}
