//! Whorled conifers. Lengths are in trunk heights, before the fit to unit height. Angles are in radians.
use super::curve::{GOLDEN, along, bent, facing, flat, heading, path, ramp, round_limb, smoothstep};
use super::dice::{self, Rng};
use super::mesh::{self, Asset, Bark, Flute, Leaf, Mesh, Part, Ring, Sprig, Taper};
use super::{foliage, seeds, uv};
use crate::catalog::{layout, math::m32, simd::*, species::YOUNG};
use std::f32::consts::{PI, TAU};

/// Heights spanned by the sampled trunk axis: from the buried root to just past the top.
const AXIS: [f32; 2] = [-0.08, 1.02];

#[derive(Clone, Copy, PartialEq)]
enum Spray { Comb, Puff, Fan }

/// Ranges are drawn once per tree.
#[derive(Clone, Copy)]
struct Habit {
    crown_base: [f32; 2],
    girth: [f32; 2],
    flare: [f32; 2],
    reach: [f32; 2],
    // Horizontal offsets at a random bearing: of the top, of mid-height, of the leader, and of windward limbs.
    lean: [f32; 2],
    bow: [f32; 2],
    apex: [f32; 2],
    wind: [f32; 2],
    trunk_gnarl: f32,
    trunk_sides: usize,
    snags: usize,
    span: f32,
    /// The crown's outline tapers with this exponent, or is `rounded`. Its skirt draws in to `fullness`.
    rounded: bool,
    exponent: f32,
    fullness: f32,
    flare_rate: f32,
    spacing: f32,
    per_whorl: [usize; 2],
    skip: f32,
    /// Where the whorls end. A storm has broken the leader of a tree whose crown stops short.
    crown_top: f32,
    /// A limb's angle above horizontal at the crown's base, and how much steeper it is at the top.
    pitch: f32,
    pitch_gain: f32,
    sag: f32,
    curl: f32,
    limb_gnarl: f32,
    limb_scale: f32,
    limb_sides: usize,
    limb_bark: Bark,
    laterals: usize,
    spray: Spray,
    leaf_from: f32,
    spray_length: f32,
    gap: f32,
    colours: [[f32; 3]; 3],
}

const FIR: Habit = Habit {
    crown_base: [0.03, 0.10], girth: [0.010, 0.015], flare: [0.24, 0.39], reach: [0.180, 0.235],
    lean: [0.008, 0.04], bow: [0.005, 0.018], apex: [0.0, 0.022], wind: [0.05, 0.16],
    trunk_gnarl: 0.007, trunk_sides: 14, snags: 13, span: 0.85,
    rounded: false, exponent: 0.90, fullness: 0.84, flare_rate: 4.0,
    spacing: 0.046, per_whorl: [6, 8], skip: 0.07, crown_top: 0.965,
    pitch: -0.38, pitch_gain: 0.68, sag: 0.60, curl: 0.36,
    limb_gnarl: 0.10, limb_scale: 0.85, limb_sides: 5, limb_bark: Bark::Mapped, laterals: 2,
    spray: Spray::Comb, leaf_from: 0.04, spray_length: 0.055, gap: 0.0175,
    colours: [[0.104, 0.089, 0.074], [0.056, 0.097, 0.050], [0.091, 0.147, 0.065]],
};

pub fn silver_fir(r: Rng, variant: usize) -> Asset {
    Habit { crown_top: if variant == 4 { 0.83 } else { FIR.crown_top }, ..FIR }.aged(variant).grow(r)
}

pub fn boreal_spruce(r: Rng, variant: usize) -> Asset {
    let old = Habit {
        girth: [0.014, 0.020], flare: [0.22, 0.36], reach: [0.185, 0.240],
        lean: [0.005, 0.025], bow: [0.004, 0.012], apex: [0.0, 0.008], wind: [0.03, 0.07],
        trunk_gnarl: 0.004, trunk_sides: 20, snags: 22, exponent: 1.02, fullness: 0.80, flare_rate: 5.0,
        spacing: 0.044, per_whorl: [7, 9], skip: 0.04, pitch: -0.48, pitch_gain: 0.80, sag: 0.72, curl: 0.48,
        limb_gnarl: 0.06, limb_scale: 1.0, limb_sides: 6, limb_bark: Bark::Uneven, laterals: 3, spray_length: 0.052, gap: 0.0155,
        colours: [[0.13, 0.095, 0.075], [0.062, 0.109, 0.048], [0.101, 0.182, 0.062]], ..FIR
    };
    let young = Habit { crown_base: [0.02, 0.04], girth: [0.013; 2], flare: [0.25; 2], reach: [0.24, 0.31], snags: 0, laterals: 2, ..old };
    if variant < YOUNG { young } else { old }.aged(variant).grow(r)
}

pub fn redwood(r: Rng, variant: usize) -> Asset {
    Habit {
        crown_base: [0.29, 0.52], girth: [0.022, 0.032], flare: [0.52, 0.80], reach: [0.16, 0.215], lean: [0.003, 0.023],
        trunk_gnarl: 0.004, trunk_sides: 32, snags: 0, exponent: 0.48, fullness: 0.82, flare_rate: 5.4,
        spacing: 0.027, per_whorl: [5, 7], skip: 0.12, pitch: -0.09, sag: 0.27, curl: 0.60, limb_scale: 1.12, limb_bark: Bark::Uneven,
        laterals: 3, spray: if variant == 5 { Spray::Fan } else { Spray::Comb }, spray_length: 0.059, gap: 0.019,
        colours: [[0.178, 0.081, 0.046], [0.049, 0.101, 0.053], [0.102, 0.185, 0.078]], ..FIR
    }.grow(r)
}

pub fn young_fir(r: Rng, variant: usize) -> Asset {
    Habit {
        crown_base: [0.02, 0.07], girth: [0.009, 0.013], lean: [0.018, 0.097], reach: [0.23, 0.33], trunk_sides: 10, snags: 2,
        spacing: if variant < YOUNG { 0.080 } else { 0.060 }, per_whorl: [4, 6], pitch: -0.24, curl: 0.71,
        laterals: 1, spray_length: 0.086, gap: 0.038,
        colours: [[0.087, 0.064, 0.046], [0.065, 0.112, 0.051], [0.115, 0.177, 0.066]], ..FIR
    }.grow(r)
}

pub fn alpine_pine(r: Rng, variant: usize) -> Asset {
    let old = Habit {
        crown_base: [0.34, 0.52], girth: [0.016, 0.022], flare: [0.45; 2], reach: [0.28, 0.32],
        lean: [0.02, 0.06], bow: [0.02, 0.05], apex: [0.01, 0.04], wind: [0.15, 0.30],
        trunk_gnarl: 0.03, trunk_sides: 22, snags: 14, span: 0.90, rounded: true, exponent: 0.80, fullness: 0.80,
        spacing: 0.045, per_whorl: [3, 5], skip: 0.24, pitch: 0.05, pitch_gain: 0.55, sag: 0.30, curl: 0.55,
        limb_gnarl: 0.30, limb_scale: 1.34, limb_sides: 7, limb_bark: Bark::Uneven, laterals: 5,
        spray: Spray::Puff, leaf_from: 0.48, spray_length: 0.050, gap: 0.015,
        colours: [[0.142, 0.112, 0.088], [0.071, 0.119, 0.051], [0.115, 0.180, 0.063]], ..FIR
    };
    let young = Habit {
        crown_base: [0.06, 0.12], girth: [0.014; 2], flare: [0.30; 2], reach: [0.24; 2],
        snags: 0, rounded: false, spacing: 0.051, skip: 0.08, laterals: 2, ..old
    };
    if variant < YOUNG { young } else { old }.grow(r)
}

pub fn cypress(r: Rng, variant: usize) -> Asset {
    let (crown_base, reach) = if variant < YOUNG { ([0.04, 0.19], [0.22, 0.31]) } else { ([0.12, 0.37], [0.15, 0.25]) };
    Habit {
        crown_base, girth: [0.013, 0.019], flare: [0.26, 0.46], reach, lean: [0.02, 0.13], bow: [0.0, 0.043], apex: [0.0, 0.06], wind: [0.09, 0.25],
        trunk_gnarl: 0.023, trunk_sides: 16, snags: 5, span: 0.78, exponent: 0.72, fullness: 0.76, flare_rate: 4.2,
        spacing: 0.044, skip: 0.13, pitch: 0.44, pitch_gain: 0.39, sag: 0.33, limb_gnarl: 0.16, limb_scale: 0.8, limb_sides: 4,
        spray: Spray::Fan, leaf_from: 0.16, spray_length: 0.073, gap: 0.026,
        colours: [[0.13, 0.093, 0.068], [0.059, 0.091, 0.043], [0.096, 0.143, 0.055]], ..FIR
    }.grow(r)
}

struct Conifer { habit: Habit, crown_base: f32, girth: f32, flare: f32, reach: f32, wind: V, trunk: Vec<V> }

struct Limb { foot: V, azimuth: f32, length: f32, pitch: f32, radius: f32, sway: f32 }

/// What sets a whorl's limbs apart from the laterals they carry.
struct Order {
    segments: usize,
    /// Limbs reaching past this share of the crown's reach are rounded.
    round_from: f32,
    /// Sides fewer than the habit's, and the most bark detail they hold.
    slimmer: usize,
    bark: Bark,
    laterals: bool,
    spray_scale: f32,
}

const WHORL: Order = Order { segments: 5, round_from: 0.35, slimmer: 0, bark: Bark::Ridged, laterals: true, spray_scale: 1.0 };
const LATERAL: Order = Order { segments: 3, round_from: f32::INFINITY, slimmer: 2, bark: Bark::Mapped, laterals: false, spray_scale: 0.85 };

/// A shoot: a spine that bears needle tufts.
#[derive(Clone, Copy)]
struct Twig { foot: V, direction: V, length: f32, width: f32, part: Part, sway: f32 }

/// The snow that a stretch of a bough bears: the load at which it falls, up to 0.4 of `held` later for each twig,
/// and the share of the twigs that bear one.
struct Load { turn: f32, held: f32, share: f32 }

impl Habit {
    fn shape(&mut self, reach: f32, exponent: f32, base: [f32; 2]) {
        self.reach = self.reach.map(|r| r * reach);
        self.exponent *= exponent;
        self.crown_base = base;
    }

    /// Give each grown variant a life of its own: open-grown with a skirt, a spire from a close stand,
    /// a gaunt old tree, and one that leans from the wind.
    fn aged(mut self, variant: usize) -> Habit {
        match variant {
            1 => self.reach = self.reach.map(|r| 1.25 * r),
            2 => self.shape(1.50, 1.12, [0.015, 0.05]),
            3 => self.shape(0.94, 0.95, [0.10, 0.22]),
            4 => { self.shape(1.20, 1.35, [0.08, 0.20]); self.skip += 0.14 }
            5 => {
                self.shape(1.08, 1.0, [0.03, 0.09]);
                self.lean = [0.05, 0.10];
                self.wind = [0.22, 0.34];
                self.skip += 0.08;
            }
            _ => {}
        }
        self
    }

    fn grow(self, mut r: Rng) -> Asset {
        let r = &mut r;
        let mut seeds = r.seeds();
        let gnarls = [seeds.next(), seeds.next()];
        let grain = seeds.next();
        let [crown_base, girth, flare, reach] = [self.crown_base, self.girth, self.flare, self.reach].map(|range| ramp(range, r.unit()));
        let [lean, bow, apex, wind] = [self.lean, self.bow, self.apex, self.wind].map(|range| flat(r.angle()) * ramp(range, r.unit()));
        // Sample the noisy axis once for the trunk, branches and every needle's lighting.
        let gnarl = |z: f32| { let [x, y] = gnarls.map(|seed| dice::noise(seed, V::X * (z * 6.0), 3)); v3(x, y, 0.0) };
        let origin = gnarl(0.0);
        let trunk = path(33, |t| {
            let z = ramp(AXIS, t);
            let rise = z.max(0.0) * z.max(0.0);
            V::Z * z + lean * z + bow * m32::sin(PI * z.clamp(0.0, 1.0)) + apex * (rise * rise) + (gnarl(z) - origin) * self.trunk_gnarl
        });
        let tree = Conifer { habit: self, crown_base, girth, flare, reach, wind, trunk };
        let mut m = mesh::new();
        tree.trunk_and_snags(&mut m, r);
        m.bark_light(grain, |point| tree.light(point));
        tree.whorls(&mut m, r);
        if self.crown_top > 0.9 {
            let leader = (tree.axis(1.0) - tree.axis(0.97)).normalize_or(V::Z);
            tree.twig(&mut m, &Twig { foot: tree.axis(0.94), direction: leader, length: 0.075, width: 0.007, part: Part::Shoot, sway: 0.6 });
            // Young shoots clothe it, shorter towards the tip.
            for i in 0..15 {
                let t = i as f32 / 15.0;
                let direction = leader * 0.7 + flat(i as f32 * GOLDEN + 0.4 * r.unit());
                let length = 0.034 - 0.018 * t;
                tree.twig(&mut m, &Twig { foot: tree.axis(0.94 + 0.06 * t), direction, length, width: 0.4 * length, part: Part::Leaf, sway: 0.5 });
            }
        }
        shade_needles(&mut m);
        Asset { mesh: m, colours: self.colours, flags: layout::FLAG_NEEDLES, radius: girth }.unit_height()
    }
}

/// Light the needles through the mass of the crown. The wood and the snow among them keep their own.
fn shade_needles(m: &mut Mesh) {
    let needle = |v: &mesh::Vertex| matches!(v.part(), Part::Leaf | Part::Shoot);
    let mut needles: Vec<_> = m.vertices.iter().copied().filter(needle).collect();
    let sprigs = needles.chunks_exact(4);
    // Near ones overlap the few that stand for them from afar, and a sprig fills about half of its kite.
    let count = sprigs.len().max(1) as f32;
    let sum = sprigs.fold(0.0, |sum, k| sum + 0.5 * (k[3].at() - k[0].at()).cross(k[2].at() - k[1].at()).length());
    foliage::shade(&mut needles, 0.35 * sum / count);
    for (v, shaded) in m.vertices.iter_mut().filter(|v| needle(v)).zip(needles) { *v = shaded }
}

impl Conifer {
    fn axis(&self, z: f32) -> V { along(&self.trunk, (z - AXIS[0]) / (AXIS[1] - AXIS[0])).0 }

    fn radius(&self, z: f32) -> f32 {
        let taper = m32::pow(1.0 - z.clamp(0.0, 1.0), 0.8);
        (self.girth * taper + 0.0006) * (1.0 + self.flare * m32::exp(-z.max(0.0) / 0.02))
    }

    /// Crown radius as a share of `reach`, from the crown's base (0) to the top (1).
    fn outline(&self, t: f32) -> f32 {
        let h = &self.habit;
        if h.rounded { return m32::pow(m32::sin(PI * (0.18 + 0.82 * t)).max(0.0), 0.6) }
        m32::pow(1.0 - t, h.exponent) * ramp([h.fullness, 1.0], (t * h.flare_rate).min(1.0))
    }

    /// Skylight by depth inside the crown's outline, with a lit trunk below it.
    fn light(&self, point: V) -> f32 {
        let z = point.z();
        let t = ((z - self.crown_base) / (1.0 - self.crown_base)).clamp(0.0, 1.0);
        let radius = (self.reach * self.habit.span * self.outline(t)).max(0.025);
        let depth = (point - self.axis(z)).xy().length() / radius;
        let sky = m32::pow(depth.min(1.0), 1.3) * 0.8 + t * t * 0.2 + (depth - 1.0).max(0.0) * 0.5;
        let light = 0.18 + 0.82 * sky.min(1.0);
        light + (0.55 - light).max(0.0) * ((self.crown_base - z) / 0.12).clamp(0.0, 1.0)
    }

    fn outward(&self, point: V) -> V { ((point - self.axis(point.z())).with_z(0.0).normalize_or_zero() + V::Z * 0.6).normalize() }

    fn trunk_and_snags(&self, m: &mut Mesh, r: &mut Rng) {
        let h = &self.habit;
        // A broken trunk ends in a stub just above its last boughs.
        let top = if h.crown_top > 0.9 { 1.0 } else { h.crown_top };
        let points = path(29, |t| self.axis(ramp([AXIS[0], top], m32::pow(t, 1.35))));
        m.fluted_tube(&points, h.trunk_sides, Part::Bark, Bark::Ridged, Flute { amplitude: self.flare, lobes: 5 }, |i, _| {
            let z = points[i].z();
            let above = z.max(0.0);
            Ring { radius: self.radius(z), light: 0.5, sway: 0.15 * (above * above * above) }
        });
        for _ in 0..h.snags {
            let z = r.range(0.05, (self.crown_base - 0.01).max(0.06));
            let radial = flat(r.angle());
            let pitch = r.range(-0.6, 0.15);
            let length = r.range(0.006, 0.05);
            let radius = h.limb_scale * r.range(0.0010, 0.0020);
            let foot = self.axis(z) + radial * (self.radius(z) * 0.6);
            let bend = foot + heading(radial, pitch) * (length * 0.6);
            let tip = bend + (radial * 0.5 - V::Z * 0.3 + flat(900.0 * z) * 0.3) * (length * 0.5);
            let snag = Taper { radius: [radius, radius * 0.12], light: [0.5; 2], sway: [0.0; 2] };
            m.stem(&bent(4, [foot, bend, tip]), &snag, 5, Part::Bark, Bark::Mapped);
        }
    }

    fn whorls(&self, m: &mut Mesh, r: &mut Rng) {
        let h = &self.habit;
        let wind_angle = m32::atan2(self.wind.y(), self.wind.x());
        let (mut z, mut whorl) = (self.crown_base, 0);
        while z < h.crown_top {
            let t = (z - self.crown_base) / (1.0 - self.crown_base);
            let count = r.pick(h.per_whorl[0], h.per_whorl[1]);
            let phase = whorl as f32 * GOLDEN + r.signed() * 0.3;
            let reach = self.reach * self.outline(t);
            for i in 0..count {
                if r.unit() < h.skip { continue }
                let angle = phase + i as f32 * TAU / count as f32 + r.signed() * 0.35;
                let azimuth = angle + self.wind.length() * 0.5 * m32::sin(wind_angle - angle);
                let radial = flat(azimuth);
                let height = z + r.signed() * h.spacing * 0.28;
                let length = (reach * r.range(0.48, 1.22) * (1.0 + self.wind.dot(radial))).max(0.012);
                let trunk = self.radius(height);
                let pitch = h.pitch + h.pitch_gain * t + r.signed() * 0.30;
                let radius = (h.limb_scale * (0.001 + 0.01 * length)).min(trunk * 0.8);
                self.limb(m, r, &Limb { foot: self.axis(height) + radial * (trunk * 0.7), azimuth, length, pitch, radius, sway: 0.05 }, &WHORL);
            }
            // Whorls crowd towards the top and hide the trunk there.
            z += h.spacing * r.range(0.80, 1.30) * (1.0 - 0.50 * t);
            whorl += 1;
        }
    }

    fn limb(&self, m: &mut Mesh, r: &mut Rng, l: &Limb, order: &Order) {
        let h = &self.habit;
        let segments = order.segments as f32;
        let mut points = vec![l.foot];
        let mut azimuth = l.azimuth;
        for i in 0..order.segments {
            let t = (i as f32 + 0.5) / segments;
            let pitch = l.pitch - h.sag * t + h.curl * smoothstep(0.5, 1.0, t) + r.signed() * h.limb_gnarl;
            azimuth += r.signed() * h.limb_gnarl * 0.7;
            let point = points[i] + heading(flat(azimuth), pitch) * (l.length / segments);
            points.push(point.with_z(point.z().max(0.006)));
        }
        let reach = l.length / self.reach;
        if reach > order.round_from { points = round_limb(&points, |i| l.radius_at(i as f32 / segments)) }
        m.tube(&points, (h.limb_sides - order.slimmer).max(3), Part::Bark, h.limb_bark.min(order.bark), |i, t| {
            Ring { radius: l.radius_at(t), light: self.light(points[i]) * 0.85, sway: l.sway_at(t, reach) }
        });

        if order.laterals {
            let mut side = if r.unit() < 0.5 { 1.0 } else { -1.0 };
            for _ in 0..h.laterals {
                let t = r.range(0.22, 0.7);
                let (foot, tangent) = along(&points, t);
                let length = l.length * (1.0 - t) * r.range(0.5, 0.8);
                let azimuth = m32::atan2(tangent.y(), tangent.x()) + side * r.range(0.6, 1.0);
                let pitch = m32::asin(tangent.z().clamp(-1.0, 1.0)) - 0.1;
                self.limb(m, r, &Limb { foot, length, azimuth, pitch, radius: l.radius_at(t) * 0.7, sway: l.sway_at(t, reach) }, &LATERAL);
                side = -side;
            }
        }
        // The youngest whorls bear short shoots, so that the crown runs out into its leader.
        let grown = 1.0 - 0.50 * smoothstep(0.80, 1.0, l.foot.z());
        let scale = order.spray_scale * (0.55 + 0.45 * reach.min(1.0)) * grown;
        let length = h.spray_length * scale;
        // A bough keeps or drops most of its load at once, and those of the top keep theirs longest.
        let held = 1.0 - 0.6 * smoothstep(0.80, 0.97, l.foot.z());
        let turn = 0.6 * r.unit() * held;
        let mut distance = h.leaf_from * l.length;
        while distance <= l.length {
            let t = distance / l.length;
            let (foot, direction) = along(&points, t);
            let size = length * (1.0 - 0.3 * t) * r.range(0.68, 1.22);
            let load = Load { turn, held, share: 0.25 + 0.50 * smoothstep(0.1, 0.6, t) };
            let base = Twig { foot, direction, length: size, width: size, part: Part::Leaf, sway: l.sway_at(t, reach) };
            self.spray(m, r, &base, if t > 0.82 { Part::Shoot } else { Part::Leaf }, &load);
            distance += h.gap * scale.max(0.7) * r.range(0.8, 1.2);
        }
        let (foot, tangent) = along(&points, 1.0);
        let direction = tangent + V::Z * 0.2;
        self.twig(m, &Twig { foot, direction, length: length * 0.55, width: length * 0.3, part: Part::Shoot, sway: l.sway_at(1.0, reach) });
    }

    fn twig(&self, m: &mut Mesh, twig: &Twig) {
        let Twig { foot, length, width, part, sway, .. } = *twig;
        let direction = twig.direction.normalize_or(V::Z);
        let side = seeds::level(direction);
        let (out, comb) = (self.outward(foot + direction * (length * 0.5)), self.habit.spray != Spray::Puff);
        let normal = out * 0.55 + facing(direction.cross(side), out) * 0.45;
        let whole = Leaf { foot, direction, side, length, width, normal, part, light: 0.0, sway };
        // A narrow central shoot with staggered tufts. Spruce needles form
        // two drooping ranks, pine fascicles spiral around the shoot.
        let turn = (foot.dot(v3(315.0, 571.0, 229.0)) * (256.0 / TAU)).round() as i32 as u32 & 255;
        let marks = turn << uv::TURN_SHIFT | if comb { uv::COMB } else { 0 } | if part == Part::Shoot { uv::YOUNG } else { 0 };
        m.sprig(&Leaf { width: seeds::SPINE_WIDTH * width, part: Part::Leaf, ..whole }, 0.0, Sprig::Spine(marks));
        for i in 0..7 {
            let (tuft, bend) = seeds::tuft(&whole, i, turn, comb, 0.47);
            // The spine and three tufts cover as much of the frond as all eight cutouts when they recede.
            m.sprig(&tuft, bend, if i % 2 == 1 { Sprig::Kept } else { Sprig::NearOnly });
        }
    }

    /// Twigs around a stretch of a bough. `base` runs along it and is as wide as it is long; the outer ones are of part `tip`.
    fn spray(&self, m: &mut Mesh, r: &mut Rng, base: &Twig, tip: Part, load: &Load) {
        let Twig { foot, direction: tangent, length, .. } = *base;
        let side = tangent.cross(V::Z).normalize_or(V::X);
        let laden = |m: &mut Mesh, r: &mut Rng, twig: Twig| {
            let spine = m.vertices.len();
            self.twig(m, &twig);
            lumps(m, r, &twig, load, spine);
        };
        match self.habit.spray {
            Spray::Comb => {
                for sign in [-1.0, 1.0] {
                    let direction = (side * sign + tangent * 0.65 - V::Z * 0.1 + r.jitter() * 0.15).normalize_or(tangent);
                    laden(m, r, Twig { direction, part: tip, width: length * 0.32, ..*base });
                    let hanging = direction * 0.6 + tangent * 0.2 - V::Z * 0.75;
                    self.twig(m, &Twig { foot: foot + direction * (length * 0.15), direction: hanging, length: length * 0.7, width: length * 0.26, ..*base });
                }
                let direction = tangent + V::Z * 0.12;
                laden(m, r, Twig { foot: foot - tangent * (length * 0.1), direction, length: length * 0.9, width: length * 0.32, ..*base });
            }
            Spray::Puff => {
                let up = side.cross(tangent);
                let phase = r.angle();
                for i in 0..6 {
                    let (sin, cos) = m32::sin_cos(phase + i as f32 * TAU / 6.0);
                    let direction = tangent * 0.55 + V::Z * 0.45 + (side * cos + up * sin) * 0.75 + r.jitter() * 0.15;
                    laden(m, r, Twig { direction, part: if i % 2 == 0 { tip } else { Part::Leaf }, width: length * 0.34, ..*base });
                }
            }
            Spray::Fan => {
                for sign in [-1.0, 0.0, 1.0] {
                    let direction = tangent + V::Z * 0.28 + side * (sign * 0.83) + r.jitter() * 0.33;
                    laden(m, r, Twig { direction, part: if sign == 0.0 { tip } else { Part::Leaf }, width: length * 0.55, ..*base });
                }
                self.twig(m, &Twig { direction: self.outward(foot) + tangent * 0.3, length: length * 0.8, width: length * 0.6, ..*base });
            }
        }
    }
}

impl Limb {
    fn radius_at(&self, t: f32) -> f32 {
        let u = 1.0 - t;
        let s = u * u;
        self.radius * (1.0 + 0.23 * (u * (s * s)) - 0.83 * t)
    }

    /// `reach` is its length as a share of the crown's.
    fn sway_at(&self, t: f32, reach: f32) -> f32 { self.sway + (1.0 - self.sway) * t * t.sqrt() * reach.clamp(0.25, 1.0) }
}

/// Across a lump of snow: the crest, a flank and the edge under it, then the other side.
const RIM: [[f32; 2]; 5] = [[0.0, 0.62], [-0.80, 0.22], [-0.92, -0.42], [0.92, -0.42], [0.80, 0.22]];
/// Along one: how far on each row lies and how wide it is there.
const ROWS: [[f32; 2]; 4] = [[0.0, 1e-3], [0.17, 0.85], [0.74, 1.0], [1.0, 1e-3]];

/// The snow on a twig: blunt lumps with gaps between, which sag over both of its sides. In place of light they store the load that a tree must
/// carry for them to lie there.
fn lumps(m: &mut Mesh, r: &mut Rng, twig: &Twig, load: &Load, spine: usize) {
    let direction = twig.direction.normalize_or(V::Z);
    if r.unit() > load.share * smoothstep(0.35, 0.85, direction.xy().length()) { return }
    let side = direction.cross(V::Z).normalize_or(V::X);
    let turn = load.turn + 0.4 * r.unit() * load.held;
    m.vertices[spine].uv |= super::packing::pack(1.0 - turn, uv::SNOW_SHIFT, 8);
    let mut from = r.range(-0.02, 0.14);
    while from < 0.8 {
        let to = (from + r.range(0.22, 0.42)).min(1.02);
        // The spray is widest about its middle.
        let middle = 0.5 * (from + to);
        let width = 0.135 * twig.length * (0.7 + 0.5 * load.share) * r.range(0.65, 1.15) * (4.0 * middle * (1.0 - middle)).max(0.15).sqrt();
        let aside = 0.35 * width * r.signed();
        let first = m.vertices.len() as u32;
        for [far, wide] in ROWS {
            let s = ramp([from, to], far);
            let half = width * wide * r.range(0.8, 1.2);
            let foot = twig.foot + direction * (twig.length * s) + side * aside + V::Z * (0.35 * width - 0.5 * width * s * s);
            let u = 2.0 * far - 1.0;
            for [across, up] in RIM {
                // Its edges hang down between the needles, some of them far.
                let hang = if up < 0.0 { r.range(0.5, 1.7) } else { r.range(0.85, 1.15) };
                let at = foot + side * (half * across * r.range(0.85, 1.15)) + V::Z * (half * up * hang);
                let normal = side * across + V::Z * (up + 0.45) + direction * (1.6 * (u * u * u)) + r.jitter() * 0.08;
                m.vertex(at, normal, Part::Rock, turn, twig.sway);
            }
        }
        for a in first..first + 15 {
            let b = if (a - first) % 5 == 4 { a - 4 } else { a + 1 };
            m.indices.extend([a, a + 5, b, b, a + 5, b + 5]);
        }
        from = to + r.range(-0.04, 0.09);
    }
}
