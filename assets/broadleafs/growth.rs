//! Trunks, branches and foliage that grow from a species' profile.
use crate::assets::curve::{GOLDEN, along, alternate, bend, bent, facing, flat, leaning, path, ramp, smoothstep, spline};
use crate::assets::{dice::Rng, foliage::{self, Crown}, mesh::{self, Asset, Bark, Flute, Leaf, Mesh, Part, Ring, Skin, Taper}};
use crate::catalog::{layout::*, math::m32, simd::*};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy)]
pub struct Roots { pub depth: f32, pub radius: f32, pub flute: f32, pub lobes: usize, pub bark: Bark }

/// How a shoot steers at each step: up by `bend`, around by `twist`, and level above the `ceiling`.
#[derive(Clone, Copy)]
pub struct Course { pub bend: f32, pub twist: f32, pub ceiling: f32 }

#[derive(Clone, Copy)]
pub struct Lianas { pub count: usize, pub drop: [f32; 2] }

#[derive(Clone, Copy)]
pub enum Foliage {
    Clusters { radius: f32, squash: f32 },
    /// Hanging shoots.
    Strands { length: f32 },
}

#[derive(Clone, Copy)]
pub struct Leaves { pub budget: usize, pub length: f32, pub aspect: f32, pub shoot: f32 }

#[derive(Clone, Copy, PartialEq)]
pub enum Stock { Flare, Buttress, Prop }

#[derive(Clone, Copy)]
pub struct Broadleaf {
    pub roots: Roots,
    pub stock: Stock,
    pub twin: bool,
    pub height: [f32; 2],
    /// The trunk's angle from upright.
    pub tilt: [f32; 2],
    pub trunk_radius: [f32; 2],
    pub trunk_gnarl: f32,
    pub limbs_from: f32,
    /// Space the limbs evenly around the trunk rather than along a spiral.
    pub whorled: bool,
    pub limbs: [usize; 2],
    pub reach: [f32; 2],
    /// A limb's angle from upright and its length, each from the lowest limb to the highest.
    pub limb_tilt: [f32; 2],
    pub limb_length: [f32; 2],
    /// A limb's girth against that of the trunk where it leaves.
    pub limb_girth: f32,
    pub levels: usize,
    pub forks: usize,
    pub spread: f32,
    pub shrink: f32,
    pub branch_gnarl: f32,
    pub flatten: f32,
    pub course: Course,
    /// How much its last shoots turn down at each step.
    pub droop: f32,
    pub lianas: Option<Lianas>,
    pub foliage: Foliage,
    pub leaves: Leaves,
    /// Whether its leaves stand in pairs.
    pub opposite: bool,
    /// Whether its leaves have lobes. Else they are ovate.
    pub lobed: bool,
    pub colours: [[f32; 3]; 3],
}

/// The tube of one branching level: steps along it, sides around it and its bark.
const SECTIONS: [(usize, usize, Bark); 4] = [(7, 14, Bark::Uneven), (5, 7, Bark::Uneven), (4, 6, Bark::Uneven), (3, 5, Bark::Mapped)];
/// Leaves along the shoot that a twig bears them on.
const LEAVES_PER_SPRAY: usize = 9;
/// A section narrows to this share of its radius where it forks.
const FORK_TAPER: f32 = 0.36;

/// A root that runs out along the ground from the stock, whose radius is `r`.
struct Root { angle: f32, reach: f32, r: f32 }

impl Root {
    /// Its course at a `share` of its reach, turned aside.
    fn run(&self, share: f32, turn: f32) -> V {
        let wander = 0.20 * share * m32::sin(4.1 * share + 2.0 * self.angle) + turn;
        let dive = (share - 0.30).max(0.0);
        let sunk = 0.30 * (1.0 - share / 0.6).max(0.0) - 0.17 - 1.2 * (dive * dive);
        flat(self.angle + wander) * (share * self.reach) + V::Z * (sunk * self.r)
    }
    fn thick(&self, t: f32) -> f32 { self.r * (0.50 * m32::pow(1.0 - t, 1.35) * (0.45 + 0.55 * smoothstep(0.0, 0.22, t)) + 0.015) }
    /// Swollen where it bent round a stone, thin between.
    fn knots(&self, t: f32) -> f32 { 1.0 + 0.17 * m32::sin(17.0 * t + 2.3 * self.angle) + 0.13 * m32::sin(31.0 * t + 5.1 * self.angle) }
}

impl Roots {
    fn props(&self, m: &mut Mesh, r: &mut Rng, trunk: &[V], phase: f32) {
        for i in 0..self.lobes {
            let out = flat(phase + i as f32 * GOLDEN);
            let crotch = along(trunk, r.range(0.22, 0.64)).0;
            let knee = crotch + out * r.range(0.11, 0.29) + r.jitter() * 0.047;
            let toe = (knee + out * r.range(0.01, 0.14)).with_z(-self.depth);
            let arch = bent(8, [crotch, knee, toe]);
            let taper = |radius| Taper { radius, light: [0.54, 0.23], sway: [0.0; 2] };
            m.stem(&arch, &taper([0.015, 0.005]), 7, Part::Bark, Bark::Uneven);
            let fork = along(&arch, 0.45).0;
            let side = out.cross(V::Z) * (0.09 * alternate(i));
            m.stem(&[fork, fork.lerp(toe, 0.4) + side, toe + side * 1.4], &taper([0.007, 0.003]), 5, Part::Bark, Bark::Mapped);
        }
    }

    /// Roots that carry on from the ribs of `flared_trunk`, wander out along the ground and sink into it.
    fn buttresses(&self, m: &mut Mesh, trunk: &[V], skin: &Skin) {
        let r = self.radius;
        let top = trunk[trunk.len() - 1].z();
        for i in 0..self.lobes {
            // An upright tube starts its ring, and so its first rib, on the Y axis.
            let angle = FRAC_PI_2 + i as f32 / self.lobes as f32 * TAU;
            let out = flat(angle);
            let root = Root { angle, reach: r * (5.2 + 1.7 * self.flute * m32::sin(3.0 * angle)), r };
            let mut run = vec![along(trunk, 2.6 * r / top).0 + out * (0.66 * r), along(trunk, 1.2 * r / top).0 + out * (0.94 * r)];
            run.extend((0..7).map(|k| root.run(0.30 + 0.15 * k as f32, 0.0)));
            let first = m.vertices.len();
            m.tube(&spline(&run, 4), 10, Part::Bark, Bark::Uneven, |_, t| Ring { radius: root.thick(t) * root.knots(t), light: 0.5, sway: 0.0 });
            m.collar(first, m.vertices.len(), skin, 0.4 * r);
            // It splits once on the way.
            let fork = path(5, |t| root.run(0.42 + 0.44 * t, alternate(i) * 0.42 * m32::pow(t, 0.8)));
            let ring = |_, t| Ring { radius: 0.62 * root.thick(0.40 + 0.58 * t) * root.knots(t + 0.4), light: 0.5, sway: 0.0 };
            m.tube(&spline(&fork, 3), 7, Part::Bark, Bark::Uneven, ring);
        }
    }

    /// A trunk with a ring at each point, whose root collar carries on into the leaning stem on a single skin.
    pub fn flared_trunk(&self, m: &mut Mesh, trunk: &[V], grain: &[Ring]) -> Skin {
        let mut points = vec![V::Z * -self.depth];
        points.extend(trunk);
        let rings: Vec<_> = (0..points.len()).map(|i| {
            let j = i.saturating_sub(1);
            let flare = (1.0 - trunk[j].z() / (self.radius * 10.0)).max(0.0);
            Ring { radius: grain[j].radius + 0.45 * self.radius * flare * flare, ..grain[j] }
        }).collect();
        m.skin(&points, &rings, 8 * self.lobes, Part::Bark, self.bark, Flute { amplitude: self.flute, lobes: self.lobes });
        skin(&points, &rings)
    }
}

fn skin(points: &[V], rings: &[Ring]) -> Skin { Skin { rings: points.iter().zip(rings).map(|(p, ring)| p.extend(ring.radius)).collect() } }

/// A length of a shoot, and how it wavers.
#[derive(Clone, Copy)]
pub struct Reach { pub direction: V, pub length: f32, pub gnarl: f32, pub flatten: f32 }

impl Course {
    /// Carry a path on from its last point in even steps.
    pub fn trace(&self, r: &mut Rng, path: &mut Vec<V>, reach: &Reach, steps: usize) {
        let mut point = path[path.len() - 1];
        let mut direction = reach.direction;
        let step = reach.length / steps as f32;
        let turn = V::rotation_z(self.twist);
        for _ in 0..steps {
            direction = turn.turn(direction + V::Z * self.bend + r.jitter() * (reach.gnarl * 0.75));
            let mut rise = direction.z() * (1.0 - reach.flatten);
            if point.z() < 0.06 { rise = rise.abs().max(0.3) }
            if point.z() > self.ceiling { rise = rise.min(0.0) * 0.5 }
            direction = direction.with_z(rise).normalize_or(V::Z);
            point += direction * step;
            path.push(point);
        }
    }
}

/// The vertices of a limb, the skin that it grows out of and the radius of its collar there.
struct Joint { first: usize, end: usize, parent: usize, collar: f32 }

/// A twig tip that carries foliage.
struct Site { point: V, tangent: V, sway: f32, sky: V }
impl Site { fn vigour(&self) -> f32 { 0.16 + self.sky.z() * self.sky.z() } }

/// A limb leaving the parent that owns `skin` at `foot`, where the parent runs along `parent`.
struct Fork { skin: usize, foot: V, parent: V, direction: V, length: f32, radius: f32 }

struct Bud { point: V, direction: V, out: V, light: f32, sway: f32, sun: f32 }

struct Tree<'a> {
    species: &'a Broadleaf,
    r: Rng,
    m: Mesh,
    sites: Vec<Site>,
    anchors: Vec<V>,
    /// The middle of the foliage of each bough.
    hearts: Vec<V>,
    /// Of every trunk and limb.
    skins: Vec<Skin>,
    joints: Vec<Joint>,
}

impl Broadleaf {
    fn trunks(&self) -> usize { 1 + self.twin as usize }

    pub fn grow(&self, mut r: Rng) -> Asset {
        let azimuth = r.angle();
        let mut tree = Tree { species: self, r, m: mesh::new(), sites: vec![], anchors: vec![], hearts: vec![], skins: vec![], joints: vec![] };
        for i in 0..self.trunks() { tree.trunk(azimuth + i as f32 * PI) }
        if let Some(vines) = &self.lianas { tree.lianas(vines) }
        for j in &tree.joints { tree.m.collar(j.first, j.end, &tree.skins[j.parent], j.collar) }
        tree.foliage();
        let flags = FLAG_BROADLEAF | if self.lobed { FLAG_LOBED } else { 0 };
        Asset { mesh: tree.m, colours: self.colours, flags, radius: self.roots.radius }.unit_height()
    }
}

fn sway(depth: usize, levels: usize) -> f32 { 0.05 + 0.75 * m32::pow(depth as f32 / (levels + 1) as f32, 1.5) }

impl Tree<'_> {
    fn trunk(&mut self, azimuth: f32) {
        let b = self.species;
        let tilt = if b.twin { 0.16 } else { ramp(b.tilt, self.r.unit()) };
        let length = ramp(b.height, self.r.unit());
        let mut path = vec![V::ZERO];
        b.course.trace(&mut self.r, &mut path, &Reach { direction: leaning(flat(azimuth), tilt), length, gnarl: b.trunk_gnarl, flatten: 0.0 }, 10);
        let trunk = spline(&path, 3);
        let last = trunk.len() - 1;
        let grain: Vec<_> = (0..=last).map(|i| {
            let t = i as f32 / last as f32;
            Ring { radius: ramp(b.trunk_radius, t) * if i == last { 0.55 } else { 1.0 }, light: 0.5, sway: 0.06 * t }
        }).collect();
        if b.stock == Stock::Prop { b.roots.props(&mut self.m, &mut self.r, &trunk, azimuth) }
        let buttressed = b.stock == Stock::Buttress;
        let roots = if buttressed { Roots { flute: 0.42, ..b.roots } } else { b.roots };
        let skin = roots.flared_trunk(&mut self.m, &trunk, &grain);
        if buttressed { b.roots.buttresses(&mut self.m, &trunk, &skin) }
        self.skins.push(skin);
        self.limbs(&trunk);
    }

    fn limbs(&mut self, trunk: &[V]) {
        let b = self.species;
        let skin = self.skins.len() - 1;
        let reach = ramp(b.reach, self.r.unit());
        let count = self.r.pick(b.limbs[0], b.limbs[1]) / b.trunks();
        let phase = self.r.angle();
        let step = if b.whorled { TAU / count as f32 } else { GOLDEN };
        for i in 0..count {
            let t = i as f32 / (count - 1) as f32;
            let attachment = ramp([b.limbs_from, 1.0], t);
            let (foot, parent) = along(trunk, attachment);
            let angle = phase + i as f32 * step + self.r.signed() * 0.3;
            let direction = leaning(flat(angle), ramp(b.limb_tilt, t) + self.r.signed() * 0.12);
            let length = reach * ramp(b.limb_length, t) * self.r.range(0.85, 1.15);
            self.branch(&Fork { skin, foot, parent, direction, length, radius: ramp(b.trunk_radius, attachment) * b.limb_girth }, 0);
        }
    }

    /// Follow the leader in one sweep. Only lateral forks start a new tube.
    fn branch(&mut self, limb: &Fork, level: usize) {
        let b = self.species;
        let levels = b.levels;
        let own = self.skins.len();
        self.skins.push(Skin::default());
        let (mut path, mut rings): (Vec<V>, Vec<Ring>) = (Vec::with_capacity(20), Vec::with_capacity(20));
        let mut leader;
        let mut at = limb;
        for depth in level..=levels {
            let steps = SECTIONS[depth].0;
            let last = depth == levels;
            let first = path.len().saturating_sub(1);
            path.truncate(first);
            path.push(at.foot);
            let flatten = if depth == 0 { b.flatten * 0.3 } else { b.flatten };
            let course = Course { bend: if last { b.course.bend - b.droop } else { b.course.bend }, ..b.course };
            course.trace(&mut self.r, &mut path, &Reach { direction: at.direction, length: at.length, gnarl: b.branch_gnarl, flatten }, steps);
            // A main limb leaves the trunk on a long slant, with no elbow under it.
            if first == 0 { path[0] -= limb.parent * (if level == 0 { 2.6 } else { 0.88 } * at.radius) }
            let (slim, taper) = if last { (0.6, [1.0, 0.12]) } else { (1.0, [1.0, FORK_TAPER]) };
            let flex = [sway(depth, levels), sway(depth + 1, levels)];
            for i in rings.len() - first..=steps {
                let t = i as f32 / steps as f32;
                let u = 1.0 - t;
                let s = u * u;
                let collar = if first == 0 { 0.19 * (u * s * (s * s)) } else { 0.0 };
                let swell = 0.055 * m32::sin(t * 13.0 - depth as f32);
                rings.push(Ring { radius: slim * at.radius * (ramp(taper, t) * (1.0 + swell) + collar), light: 0.5, sway: ramp(flex, t) });
            }
            let run = &path[first..];
            if depth <= 1 && b.lianas.is_some() { self.anchors.extend(&run[steps / 2..]) }
            if depth + 1 == levels { self.hearts.push(run[steps] + at.direction * (0.35 * at.length) - V::Z * (0.30 * at.length)) }
            // Short shoots clothe a limb before its end.
            let clothed = depth + 2 >= levels && matches!(b.foliage, Foliage::Clusters { .. });
            for i in if last { steps / 2..steps + 1 } else if clothed { 1..steps } else { 0..0 } {
                let tangent = if last { run[i] - run[i - 1] } else { run[i + 1] - run[i] }.normalize_or(V::Z);
                self.sites.push(Site { point: run[i], tangent, sway: ramp(flex, i as f32 / steps as f32), sky: V::Z });
            }
            if !last {
                leader = self.forks(own, run, depth, at.length, at.radius);
                at = &leader;
            }
        }
        let (_, sides, bark) = SECTIONS[level];
        if level == levels { return self.m.skin(&path, &rings, sides, Part::Bark, bark, Flute::default()) }
        if level == 0 {
            // Inside the trunk a limb is slender, so that it breaks the surface at an angle and not as a patch.
            let around = rings[0].radius / b.limb_girth;
            for (ring, &p) in rings.iter_mut().zip(&path) {
                ring.radius = ring.radius.min(0.38 * around + 0.8 * (p - limb.foot).reject_from_normalized(limb.parent).length());
            }
        }
        // It swells out of its parent from a closed foot, where an open rim would show.
        let base = rings[0];
        let mut points = vec![path[0] - limb.parent * (3.4 * base.radius), path[0] - limb.parent * (1.6 * base.radius), path[0]];
        let mut girths = vec![Ring { radius: 0.0, ..base }, Ring { radius: 0.6 * base.radius, ..base }, base];
        let close = [0.35, 0.7, f32::INFINITY][level.min(2)] * base.radius;
        for i in 0..path.len() - 1 {
            // Rings lie close where the collar bends them.
            let near = path[i].distance(path[0]) < 9.0 * base.radius;
            let steps = if near { (path[i].distance(path[i + 1]) / close) as usize } else { 0 }.max(2);
            let (a, b) = (rings[i], rings[i + 1]);
            for t in (1..=steps).map(|k| k as f32 / steps as f32) {
                let chord = path[i].lerp(path[i + 1], t);
                // Each bend stays within the radius of its forks.
                points.push(chord + (bend(&path, i, t) - chord).clamp_length_max(0.55 * b.radius));
                girths.push(Ring { radius: ramp([a.radius, b.radius], t), light: a.light, sway: ramp([a.sway, b.sway], t) });
            }
        }
        let first = self.m.vertices.len();
        self.m.skin(&points, &girths, sides, Part::Bark, bark, Flute::default());
        self.skins[own] = skin(&points, &girths);
        self.joints.push(Joint { first, end: self.m.vertices.len(), parent: limb.skin, collar: 0.9 * base.radius });
    }

    /// Grow the lateral forks of a section and return where its leader carries on.
    fn forks(&mut self, skin: usize, points: &[V], depth: usize, length: f32, radius: f32) -> Fork {
        let b = self.species;
        let count = b.forks + (self.r.unit() < 0.4) as usize;
        let phase = self.r.angle();
        let mut index = 0;
        loop {
            let terminal = index + 1 == count;
            let reach = if terminal { 1.0 } else { self.r.range(0.28, 0.90) };
            let t = 0.24 + 0.76 * (index as f32 + reach) / count as f32;
            let (foot, parent) = along(points, t);
            let angle = phase + index as f32 * GOLDEN + self.r.signed() * 0.36;
            let axis = V::axis_angle(parent, angle).turn(parent.any_orthonormal_vector());
            let spread = b.spread * if terminal { 0.4 } else { 1.0 } * self.r.range(0.7, 1.2);
            let fork = Fork {
                skin, foot, parent, direction: V::axis_angle(axis, spread).turn(parent),
                length: length * b.shrink * self.r.range(0.8, 1.15) * (1.15 - 0.3 * t),
                radius: radius * ramp([1.0, FORK_TAPER], t) * if terminal { 0.82 } else { 0.68 },
            };
            if terminal { return fork }
            self.branch(&fork, depth + 1);
            index += 1;
        }
    }

    fn lianas(&mut self, vines: &Lianas) {
        for _ in 0..vines.count {
            let anchor = self.anchors[self.r.pick(0, self.anchors.len() - 1)];
            let drop = ramp(vines.drop, self.r.unit()).min(anchor.z() - 0.05);
            let bow = v3(self.r.signed(), self.r.signed(), 0.0) * 0.03;
            if drop <= 0.04 { continue }
            let mut r = crate::assets::dice::new(bow.x().to_bits() as u64, bow.y().to_bits() as usize);
            let phase = r.angle();
            let winding = r.range(1.3, 3.0) * TAU;
            let vine = path(19, |t| {
                let twist = flat(phase + winding * t) * 0.004;
                anchor + (bow + twist) * m32::sin(t * PI) - V::Z * (drop * t)
            });
            let radius = r.range(0.00055, 0.0016);
            self.m.stem(&vine, &Taper { radius: [radius, 0.28 * radius], light: [0.5; 2], sway: [0.0; 2] }, 4, Part::Bark, Bark::Mapped);
            let mut t = r.range(0.0, 0.7);
            let mut angle = phase;
            while t < 1.0 {
                let out = flat(angle);
                let direction = (out - V::Z * r.range(-0.2, 1.4)).normalize();
                let length = r.range(0.005, 0.012);
                self.m.lamina(&Leaf {
                    foot: along(&vine, t).0, direction, side: V::Z.cross(out), normal: (out + V::Z).normalize(),
                    length, width: 0.67 * length, part: if t > 0.88 { Part::Shoot } else { Part::Leaf }, light: 0.55 + t * 0.25, sway: 0.0,
                });
                angle += GOLDEN;
                t += r.range(0.003, 0.009) / drop;
            }
        }
    }

    fn foliage(&mut self) {
        let b = self.species;
        let mut sites = std::mem::take(&mut self.sites);
        let leaves = &b.leaves;
        let points: Vec<V> = sites.iter().map(|s| s.point).collect();
        let crown = foliage::around(&points, if let Foliage::Clusters { radius, .. } = b.foliage { radius } else { 0.05 });
        let per_site = (leaves.budget as f32 / (sites.len() as f32).max(1.0)).max(3.0);
        // Of a leaf's kite, the part within its outline.
        let area = leaves.length * leaves.length * leaves.aspect * 0.63;
        self.m.bark_light(self.r.next(), |point| crown.light(point));
        openings(&crown, &mut sites, area * per_site);
        if let Foliage::Clusters { .. } = b.foliage { part_boughs(&mut sites, &self.hearts) }
        let per_site = leaves.budget as f32 / sites.iter().fold(0.0, |sum, s| sum + s.vigour()).max(1.0);
        // With the shoots that bear them.
        self.m.vertices.reserve(6 * leaves.budget);
        self.m.indices.reserve(14 * leaves.budget);
        let first = self.m.vertices.len();
        match b.foliage {
            Foliage::Strands { length } => for s in &sites { self.strand(&crown, s, per_site, length) },
            Foliage::Clusters { radius, squash } => {
                let mut carry = 0.5;
                for s in &sites {
                    carry += per_site * s.vigour();
                    self.cluster(&crown, s, carry as usize, radius, squash);
                    carry -= carry.trunc();
                }
                foliage::shade(&mut self.m.vertices[first..], area);
            }
        }
    }

    /// A few sprays on a twig, each with its own outward-facing leaves.
    fn cluster(&mut self, crown: &Crown, site: &Site, count: usize, radius: f32, squash: f32) {
        let sprays = (count / LEAVES_PER_SPRAY).clamp(1, 10);
        let phase = self.r.angle();
        let side = site.tangent.any_orthonormal_vector();
        let glow = crown.light(site.point);
        let sky = site.sky.z();
        let gap = site.sky * v3(1.15, 1.15, 0.38);
        for i in 0..sprays {
            let radial = V::axis_angle(site.tangent, phase + i as f32 * GOLDEN).turn(side);
            let axis = (radial + site.tangent * self.r.range(0.2, 1.2) + gap).normalize_or(radial);
            let rise = axis.z();
            let reach = radius * self.r.range(0.34, 1.05);
            let twig = axis.with_z(rise * squash) * reach;
            let lateral = V::Z.cross(twig).normalize_or(side);
            let arch = (V::Z * (0.12 - 0.08 * sky) + lateral * (0.08 * rise)) * reach;
            let shoot = bent(STEM_RINGS, [site.point, site.point + twig * 0.5 + 2.0 * arch, site.point + twig]);
            let bark = Taper { radius: [0.00028, 0.00028 * STEM_TAPER], light: [glow, glow + 0.10], sway: [site.sway; 2] };
            let first = self.m.vertices.len();
            self.m.stem(&shoot, &bark, 3, Part::Bark, Bark::None);
            for (k, v) in self.m.vertices[first..].iter_mut().enumerate() { v.uv = crate::assets::uv::STEM + k as u32 }
            // Opposite pairs share a node and turn a quarter turn at the next.
            let leaves = count.saturating_sub(i).div_ceil(sprays);
            let paired = self.species.opposite;
            for k in 0..leaves {
                let t = self.r.unit().sqrt();
                let node = if paired { ((k / 2) as f32 + 0.65) / leaves.div_ceil(2) as f32 } else { (k as f32 + 0.21 + 0.79 * t) / leaves as f32 };
                let (point, tangent) = along(&shoot, node * (1.37 - 0.37 * node));
                let across = if paired {
                    let up = tangent.cross(lateral).normalize_or(V::Z);
                    (up.cross(tangent) + up * alternate(k / 2)) * 0.84
                } else { lateral * 1.18 };
                let fan = across * alternate(k) - V::Z * (0.1 + 0.32 * t);
                let exposure = 0.42 * crown.light(point) + 0.58 * sky;
                let light = (exposure * 0.82 + 0.18 * t + 0.09 * rise).clamp(0.12, 1.0);
                let direction = (tangent + fan + self.r.jitter() * if paired { 0.28 } else { 0.68 }).normalize_or(axis);
                let out = (crown.outward(point) + axis * 0.72 + gap * 0.8).normalize_or(V::Z);
                self.leaf(&Bud { point, direction, out, light, sway: site.sway + 0.12, sun: (light * 1.4 * (light * 1.4)).min(1.6) });
            }
        }
    }

    /// A pliant shoot that leaves its twig, turns over and hangs, stirred a little from plumb.
    fn strand(&mut self, crown: &Crown, site: &Site, per_site: f32, length: f32) {
        // Tresses of different lengths part around the crown, and few reach the ground.
        let height = site.point.z();
        let around = m32::atan2(site.point.y(), site.point.x());
        let tress = 0.5 + 0.5 * m32::sin(4.0 * around + 9.0 * height);
        let clear = self.r.range(0.05, 0.10) + 0.20 * (1.0 - tress);
        let drop = (length * self.r.range(0.35, 1.0) * (0.45 + 0.85 * tress)).min(height - clear);
        let kick = site.tangent.with_z(0.0).normalize_or(V::X);
        let across = V::Z.cross(kick);
        let reach = self.r.range(0.03, 0.09);
        if drop < 0.03 { return }
        let drift = self.r.jitter().with_z(0.0) * (0.10 * drop);
        let wave = self.r.angle();
        let hang = path(9, |t| {
            let u = 1.0 - t;
            let out = kick * (reach * (1.0 - u * u * u));
            let stir = across * (0.022 * m32::sin(wave + 6.0 * t) * t) + drift * (t * t) + self.r.jitter() * (0.03 * drop * t);
            site.point + out + stir + V::Z * (0.35 * reach * m32::sin(PI * t) - drop * m32::pow(t, 1.25))
        });
        self.m.stem(&hang, &Taper { radius: [0.0005, 0.0002], light: [0.45, 0.8], sway: [site.sway, 1.0] }, 3, Part::Bark, Bark::None);
        let count = (per_site * drop / length).max(4.0) as usize;
        let turn = self.r.angle();
        for i in 0..count {
            let t = (i as f32 + 0.5) / count as f32;
            let (point, tangent) = along(&hang, t);
            let stirred = tangent + flat(turn + i as f32 * GOLDEN) * 0.55 + self.r.jitter() * 0.25;
            let direction = stirred.normalize_or(-V::Z);
            self.leaf(&Bud { point, direction, out: crown.outward(point), light: crown.light(point), sway: 0.6 + 0.4 * t, sun: t * t * 1.5 });
        }
    }

    fn leaf(&mut self, b: &Bud) {
        let leaves = &self.species.leaves;
        let side = b.direction.cross(self.r.jitter() + V::Z * 0.92).normalize_or(b.direction.any_orthonormal_vector());
        let part = if self.r.unit() < leaves.shoot * b.sun { Part::Shoot } else { Part::Leaf };
        let length = leaves.length * self.r.range(0.65, 1.35);
        let normal = b.out * 0.6 + facing(b.direction.cross(side), b.out) * 0.4;
        let width = length * leaves.aspect;
        self.m.lamina(&Leaf { foot: b.point, direction: b.direction, side, length, width, normal, part, light: b.light, sway: b.sway.min(1.0) });
    }
}

/// Leave the space between neighbouring boughs open, so that a crown is a few masses with dark gaps.
fn part_boughs(sites: &mut [Site], hearts: &[V]) {
    for s in sites {
        let (near, next) = hearts.iter().fold((f32::INFINITY, f32::INFINITY), |(near, next), h| {
            let d = h.distance_squared(s.point);
            if d < near { (d, near) } else { (near, next.min(d)) }
        });
        let (near, next) = (near.sqrt(), next.sqrt());
        let apart = smoothstep(0.03, 0.26, (next - near) / (next + near).max(1e-8));
        s.sky = s.sky.with_z(s.sky.z() * (0.45 + 0.55 * apart));
    }
}

/// Samples a side of the grid of `openings`, and in one of its planes.
const N: usize = 24;
const PLANE: usize = N * N;

/// Let diffuse skylight fall through the expected leaf area. Its horizontal gradient steers shoots toward gaps
/// before the mesh is built.
fn openings(crown: &Crown, sites: &mut [Site], area: f32) {
    let scale = crown.inverse_radii * 10.0;
    let cell = |point: V| { let [x, y, z] = ((point - crown.centre) * scale + V::splat(12.0)).xyz().map(|x| x as usize); x + N * y + PLANE * z };
    let mut sky = vec![1.0; PLANE * N];
    let depth = 0.75 * area * scale.x() * scale.y();
    let [centre, side] = [-0.40, -0.15].map(|share| m32::exp(share * depth));
    for s in &*sites {
        let i = cell(s.point);
        sky[i] *= centre;
        for j in [i - 1, i + 1, i - N, i + N] { sky[j] *= side }
    }
    for z in (1..N - 1).rev() {
        for y in 1..N - 1 {
            for i in z * PLANE + y * N + 1..z * PLANE + y * N + N - 1 {
                let j = i + PLANE;
                sky[i] *= 0.40 * sky[j] + 0.15 * (sky[j - 1] + sky[j + 1] + sky[j - N] + sky[j + N]);
            }
        }
    }
    for s in sites {
        let i = cell(s.point);
        s.sky = v3(sky[i + 1] - sky[i - 1], sky[i + N] - sky[i - N], (sky[i] * sky[i + PLANE]).sqrt());
    }
}
