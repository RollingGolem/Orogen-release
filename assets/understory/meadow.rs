//! Grasses, reeds and flowers built from curved blades and stalks.
use super::ROOT;
use crate::assets::curve::{GOLDEN, along, bent, flat, path, ramp, smoothstep};
use crate::assets::{dice::Rng, mesh::{self, Asset, Bark, Blade, Flower, Flute, Leaf, Mesh, Part, Ring, Taper, Tone}, uv};
use crate::catalog::{layout::*, math::m32, simd::*};
use std::f32::consts::{FRAC_PI_2, TAU};

struct Stand {
    blades: usize,
    /// Hubs the blades gather around, or none to spread them from the centre.
    tufts: usize,
    spread: f32,
    height: [f32; 2],
    width: [f32; 2],
    droop: [f32; 2],
    segments: usize,
    split: [f32; 2],
}

impl Stand {
    fn grow(&self, r: &mut Rng) -> Mesh {
        let mut m = mesh::new();
        let mut hubs = [V::ZERO; 5];
        for hub in &mut hubs[..self.tufts] { *hub = flat(r.angle()) * r.range(0.0, 0.12) }
        let tone = Tone { parts: [Part::Bark, Part::Leaf, Part::Shoot], split: self.split, light: [0.35, 1.0], sway: 1.0 };
        for i in 0..self.blades {
            let radial = flat(r.angle());
            let hub = hubs[i % self.tufts.max(1)];
            let height = ramp(self.height, r.unit());
            let lean = r.unit();
            let breeze = flat(r.angle());
            let out = if self.tufts > 0 { breeze + hub * 2.0 } else { radial + breeze * 0.6 }.normalize_or(V::X);
            let root = hub + radial * r.range(0.0, self.spread) + V::Z * ROOT;
            let droop = r.range(self.droop[0], self.droop[1] * (0.6 + 0.6 * lean));
            let blade = Blade { height, reach: height * (0.25 + 0.65 * lean), droop, width: ramp(self.width, r.unit()) };
            m.blade(root, out, blade, self.segments, &tone);
        }
        m
    }
}

/// A stem that leans `lean` toward `out` at its top, bowing `bend` on the way.
struct Stalk { root: V, out: V, height: f32, lean: f32, bend: f32, radius: [f32; 2] }

impl Stalk {
    fn grow(&self, m: &mut Mesh) -> Vec<V> {
        let Stalk { root, out, height, lean, bend, radius } = *self;
        let path = bent(6, [root, root + out * bend + V::Z * (height * 0.6), root + out * lean + V::Z * height]);
        m.stem(&path, &Taper { radius, light: [0.35, 0.9], sway: [0.05, 0.95] }, 3, Part::Leaf, Bark::None);
        path
    }
}

pub fn bulrush(mut r: Rng, _variant: usize) -> Asset {
    let mut m = mesh::new();
    let stems = r.pick(9, 23);
    let lean = r.range(0.06, 0.29);
    let axis = flat(r.angle());
    let across = V::Z.cross(axis);
    let extent = r.range(0.34, 0.80);
    // Few stands flower, and those together.
    let flowering = if r.unit() < 0.4 { 0.35 } else { 0.03 };
    for i in 0..stems {
        // Side shoots follow a wandering rhizome. The youngest have no seed spike.
        let t = i as f32 / stems as f32;
        let out = flat(i as f32 * GOLDEN + r.range(-0.5, 0.5));
        let root = axis * (extent * (2.0 * t - 1.0)) + across * (0.16 * m32::sin(7.0 * t) + r.signed() * 0.18) - V::Z * 0.12;
        let height = (1.0 - t * t * 0.44) * r.range(0.55, 1.13);
        for j in 0..r.pick(5, 10) {
            let old = j < 2;
            let length = height * r.range(0.62, 1.10);
            let reach = length * if old { r.range(0.44, 0.88) } else { r.range(0.08, 0.43) };
            let droop = if old { r.range(0.33, 0.96) } else { r.range(0.01, 0.27) };
            let width = r.range(0.009, 0.020);
            let (dry, steps) = if old { (0.31 + 0.38 * (0.70 - droop), 31) } else { (0.92 - 0.35 * droop, 16) };
            let first = m.vertices.len();
            let tone = Tone { parts: [Part::Leaf, Part::Leaf, Part::Shoot], split: [0.1, dry], light: [0.20, 0.96], sway: 0.9 };
            m.blade(root, flat(r.angle()), Blade { height: length, reach, droop, width }, steps, &tone);
            // Each step adds a left and a right vertex, and the tip one in the middle.
            for (k, v) in m.vertices[first..].iter_mut().enumerate() {
                let edge = if k == steps * 2 { 128 } else { (k as u32 & 1) * 255 };
                v.uv = uv::ribbon(edge, (k / 2) as f32 / steps as f32, dry);
            }
        }
        if height > 0.62 && r.unit() < flowering {
            let lean = lean * r.range(0.1, 0.6);
            let cane = Stalk { root, out, height, lean, bend: 0.01, radius: [0.0058, 0.0008] }.grow(&mut m);
            seed_head(&mut m, &mut r, &cane);
        }
    }
    mesh::plant(m, [[0.098, 0.057, 0.032], [0.052, 0.104, 0.024], [0.205, 0.150, 0.056]], 0)
}

/// Rounded shoulders on a dense seed spike: how far up the cane each ring lies, which ties it to the flex of that, and its radius.
const SPIKE: [[f32; 2]; 12] = [
    [0.765, 0.0009], [0.768, 0.0034], [0.775, 0.0056], [0.79, 0.0072], [0.81, 0.0080], [0.835, 0.0084],
    [0.86, 0.0085], [0.885, 0.0082], [0.91, 0.0076], [0.932, 0.0064], [0.95, 0.0042], [0.96, 0.0009],
];

fn seed_head(m: &mut Mesh, r: &mut Rng, cane: &[V]) {
    // Young heads are slim and short; old ones swell, then burst from the top and shed their down.
    let ripe = r.unit();
    let top = r.range(0.82, 0.90);
    let length = ramp([0.34, 0.72], ripe) * r.range(0.8, 1.15);
    let girth = ramp([0.45, 1.0], ripe);
    let burst = smoothstep(0.62, 1.0, ripe);
    let mut k = 0.0;
    let (spike, rings): (Vec<V>, Vec<Ring>) = SPIKE.iter().map(|[node, radius]| {
        k += 1.0 / 12.0;
        let node = top - (0.96 - node) * length;
        let radius = radius * girth * (1.0 + burst * (0.9 * k * k + 0.12 * r.signed()));
        (along(cane, node).0, Ring { radius, light: 0.66 + 0.34 * ripe, sway: 0.05 + 0.9 * node })
    }).unzip();
    m.skin(&spike, &rings, 14, Part::Bark, Bark::None, Flute::default());
    // The male flowers wither to a thin spike above it.
    let withered = [0.03, 0.3, 0.8, 1.0].map(|t| along(cane, ramp([top, 1.0], t)).0);
    m.tube(&withered, 5, Part::Shoot, Bark::None, |j, _| Ring { radius: [0.0006, 0.0015, 0.0012, 0.0004][j], light: 0.9, sway: 0.95 });
}

pub fn lush_grass(mut r: Rng, _variant: usize) -> Asset {
    let stand = Stand {
        blades: r.pick(32, 44), tufts: r.pick(3, 5), spread: 0.025, height: [0.45, 1.0], width: [0.022, 0.034], droop: [0.05, 0.65],
        segments: 6, split: [0.15, 0.75],
    };
    mesh::plant(stand.grow(&mut r), [[0.05, 0.09, 0.025], [0.085, 0.155, 0.042], [0.17, 0.23, 0.068]], FLAG_REGIONAL_TINT)
}

pub fn tufted_sedge(r: Rng, _variant: usize) -> Asset {
    let colours = [[0.084, 0.064, 0.032], [0.063, 0.109, 0.029], [0.241, 0.173, 0.062]];
    tussock(r, 0.075, [0.010, 0.019], [0.16, 1.10], [0.12, 0.82], colours)
}
pub fn steppe_tussock(r: Rng, _variant: usize) -> Asset {
    let colours = [[0.096, 0.065, 0.032], [0.157, 0.143, 0.059], [0.315, 0.231, 0.108]];
    tussock(r, 0.14, [0.007, 0.015], [0.07, 0.81], [0.20, 0.48], colours)
}

fn tussock(mut r: Rng, spread: f32, width: [f32; 2], droop: [f32; 2], split: [f32; 2], colours: [[f32; 3]; 3]) -> Asset {
    let r = &mut r;
    let mut m = Stand { blades: r.pick(80, 120), tufts: 3, spread, height: [0.40, 0.92], width, droop, segments: 6, split }.grow(r);
    let breeze = flat(r.angle()) * r.range(0.05, 0.28);
    for _ in 0..r.pick(3, 9) {
        let out = flat(r.angle());
        let height = r.range(0.72, 1.15);
        let (root, lean) = (out * 0.09 + V::Z * ROOT, r.range(0.12, 0.43));
        let cane = Stalk { root, out: out + breeze, height, lean, bend: 0.025, radius: [0.005, 0.002] }.grow(&mut m);
        // Slim spikelets close under the tip.
        for k in 0..r.pick(2, 4) {
            let (foot, along) = along(&cane, 1.0 - 0.075 * k as f32);
            let axis = (along + breeze + r.jitter() * 0.45).normalize_or(along);
            let length = r.range(0.034, 0.066);
            let girth = r.range(0.0028, 0.0048);
            let ring = |i: usize, _| Ring { radius: girth * [0.25, 0.85, 1.0, 0.65, 0.05][i], light: 0.92, sway: 0.9 };
            m.tube(&path(5, |t| foot + axis * (length * t)), 5, Part::Bark, Bark::None, ring);
        }
    }
    mesh::plant(m, colours, 0)
}

pub fn wildflowers(mut r: Rng, variant: usize) -> Asset {
    let r = &mut r;
    let stand = Stand {
        blades: 18, tufts: 0, spread: 0.26, height: [0.28, 0.68], width: [0.024, 0.036], droop: [0.08, 0.55], segments: 5, split: [0.0, 1.1],
    };
    let mut m = stand.grow(r);
    for _ in 0..r.pick(8, 12) {
        let angle = r.angle();
        let height = r.range(0.48, 1.0);
        let lean = r.range(0.20, 0.52);
        let root = flat(angle) * r.range(0.0, 0.28) + V::Z * ROOT;
        let out = flat(r.angle());
        let path = Stalk { root, out, height, lean, bend: lean * 0.35, radius: [0.010, 0.006] }.grow(&mut m);
        let face = (along(&path, 1.0).1 + V::Z * 0.85 + out * 0.25).normalize();
        let flower = Flower { centre: path[5], face, petals: 11 + variant % 5, size: r.range(0.052, 0.078), cup: 0.20, light: 1.0 };
        rays(&mut m, r, &flower);
        disc(&mut m, &flower);
    }
    mesh::plant(m, [[0.52, 0.27, 0.018], [0.08, 0.16, 0.045], [0.78, 0.72, 0.85]], FLAG_REGIONAL_TINT)
}

pub fn poppy(mut r: Rng, _variant: usize) -> Asset {
    let count = r.pick(3, 6);
    blooms(r, count, cup, [[0.018, 0.008, 0.014], [0.055, 0.132, 0.039], [0.50, 0.007, 0.012]])
}
pub fn buttercup(mut r: Rng, _variant: usize) -> Asset {
    let count = r.pick(6, 9);
    blooms(r, count, rays, [[0.39, 0.14, 0.015], [0.092, 0.146, 0.042], [0.86, 0.585, 0.046]])
}

fn blooms(mut r: Rng, count: usize, corolla: fn(&mut Mesh, &mut Rng, &Flower), colours: [[f32; 3]; 3]) -> Asset {
    let r = &mut r;
    let mut m = mesh::new();
    let phase = r.angle();
    for i in 0..count {
        let out = flat(phase + i as f32 * GOLDEN);
        let root = out * r.range(0.015, 0.19) + V::Z * ROOT;
        let height = r.range(0.56, 1.03);
        let stem = Stalk { root, out, height, lean: r.range(0.07, 0.40), bend: 0.06, radius: [0.006, 0.003] }.grow(&mut m);
        for j in 0..6 {
            let dir = flat(phase + (i * 6 + j) as f32 * GOLDEN);
            let t = 0.11 + j as f32 * 0.091;
            m.leaf(&Leaf {
                foot: along(&stem, t).0, direction: (dir + V::Z * r.range(0.15, 1.48)).normalize(), side: V::Z.cross(dir),
                length: 0.24 - 0.23 * t, width: 0.049 - 0.048 * t, normal: V::Z * 0.7 - dir * 0.55,
                part: Part::Leaf, light: 0.46 + 0.65 * t, sway: t,
            }, 0.63);
        }
        let (centre, up) = along(&stem, 1.0);
        let face = (up + r.jitter() * 0.40).normalize_or(V::Z);
        let flower = Flower { centre, face, petals: 13, size: r.range(0.062, 0.093), cup: 0.24, light: 1.0 };
        corolla(&mut m, r, &flower);
        disc(&mut m, &flower);
    }
    mesh::plant(m, colours, 0)
}

/// Along and half across each corner of a ray, then its triangles.
const RAY: [[f32; 2]; 6] = [[0.0, 0.0], [0.55, -0.5], [0.55, 0.5], [0.93, -0.36], [0.93, 0.36], [1.0, 0.0]];
const RAY_FACES: [u32; 12] = [0, 1, 2, 2, 1, 3, 2, 3, 4, 4, 3, 5];

/// A ring of straps with blunt ends, no two alike, as on a daisy.
fn rays(m: &mut Mesh, r: &mut Rng, f: &Flower) {
    let axis = f.face.any_orthonormal_vector();
    let across = f.face.cross(axis);
    let width = f.size * 3.1 / f.petals as f32;
    for k in 0..f.petals {
        let (sin, cos) = m32::sin_cos((k as f32 + 0.35 * r.signed()) * TAU / f.petals as f32);
        let out = axis * cos + across * sin;
        let side = f.face.cross(out);
        let length = f.size * r.range(0.82, 1.05);
        let droop = r.range(0.0, 0.5);
        m.indices.extend(RAY_FACES.map(|i| m.vertices.len() as u32 + i));
        for [t, half] in RAY {
            let rise = f.face * (length * (f.cup * t - droop * f.cup * t * t * 1.6));
            // Each ray is creased along its middle, and shaded where the disc begins.
            let normal = f.face + out * (0.3 - f.cup * droop) + side * (0.7 * half);
            m.vertex(f.centre + out * (length * t) + rise + side * (half * width), normal, Part::Shoot, f.light * (0.62 + 0.38 * t), 0.9);
        }
    }
}

fn disc(m: &mut Mesh, f: &Flower) {
    let points = [f.centre, f.centre + f.face * (f.size * 0.22), f.centre + f.face * (f.size * 0.31)];
    m.tube(&points, 8, Part::Bark, Bark::None, |i, _| Ring { radius: [0.22, 0.26, 0.0][i] * f.size, light: 0.76, sway: 0.9 });
}

/// Two overlapping pairs of pleated petals cup the dark anthers of a poppy.
fn cup(m: &mut Mesh, r: &mut Rng, f: &Flower) {
    let axis = f.face.any_orthonormal_vector();
    let spin = r.angle();
    for i in 0..4 {
        let (sin, cos) = m32::sin_cos(spin + i as f32 * FRAC_PI_2);
        let out = cos * axis + sin * f.face.cross(axis);
        let side = f.face.cross(out);
        let cup = r.range(0.37, 0.76) + 0.19 * (i % 2) as f32;
        for (j, wide) in [0.047, 0.41, 0.68, 0.58].into_iter().enumerate() {
            let t = j as f32 / 3.0;
            for k in 0..5 {
                let w = (k as f32 * 0.5 - 1.0) * wide;
                let lip = (0.34 * w * w + r.signed() * 0.089) * t;
                let point = out * (t - w * w * 0.65) + side * w + f.face * (cup * t * (1.5 - t * 0.5) + lip);
                let normal = f.face - out * (cup * (1.5 - t)) - side * (w * 0.94);
                let b = m.vertex(f.centre + f.size * point, normal, Part::Shoot, 0.44 + t * 0.56, 0.9);
                if j > 0 && k > 0 { m.indices.extend([b - 6, b - 1, b, b - 6, b, b - 5]) }
            }
        }
    }
}
