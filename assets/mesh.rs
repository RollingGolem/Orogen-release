//! The meshes that growers build: vertices, tubes, leaves and blades.
use super::{curve, dice, packing, seeds, uv};
use crate::catalog::math::m32::{cos, sin, sin_cos};
use crate::catalog::{layout::*, rng::{MIX_A, mix, unit}, simd::*};
use std::f32::consts::TAU;

#[derive(Clone, Copy, PartialEq, Debug)] #[repr(u32)]
pub enum Part { Bark = PART_BARK, Leaf = PART_LEAF, Shoot = PART_SHOOT, Rock = PART_ROCK }

#[derive(Clone, Copy)] #[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    /// Octahedral normal in bits 0–15, part in 16–17, light in 18–23 and sway in 24–31.
    packed: u32,
    /// One of the `uv` layouts, or zero when unmapped.
    pub uv: u32,
}
const LIGHT_MAX: f32 = 63.0;
const SWAY_MAX: f32 = 255.0;

#[inline]
pub fn vertex(position: V, normal: V, part: Part, light: f32, sway: f32) -> Vertex {
    let rest = (part as u32) << 16 | packing::quantize(light, LIGHT_MAX) << 18 | packing::quantize(sway, SWAY_MAX) << 24;
    Vertex { position: position.xyz(), packed: packing::octahedral(normal.normalize_or(V::Z), 8) | rest, uv: 0 }
}
impl Vertex {
    #[inline(always)] pub fn at(&self) -> V { self.position.into() }
    #[inline(always)] pub fn normal(&self) -> V { packing::decode_normal(self.packed, 8) }
    #[inline(always)] pub fn part(&self) -> Part { [Part::Bark, Part::Leaf, Part::Shoot, Part::Rock][(self.packed >> 16 & 3) as usize] }
    #[inline(always)] pub fn light(&self) -> f32 { (self.packed >> 18 & 63) as f32 / LIGHT_MAX }
    #[inline(always)] pub fn sway(&self) -> f32 { (self.packed >> 24) as f32 / SWAY_MAX }
    #[inline(always)] pub fn set_normal(&mut self, normal: V) { self.packed = self.packed & 0xffff_0000 | packing::octahedral(normal, 8) }
    #[inline(always)] pub fn set_sway(&mut self, sway: f32) { self.packed = self.packed & 0x00ff_ffff | packing::quantize(sway, SWAY_MAX) << 24 }
    #[inline(always)] pub fn set_light(&mut self, light: f32) { self.packed = self.packed & 0xff03_ffff | packing::quantize(light, LIGHT_MAX) << 18 }
    /// Whether the shader cuts this vertex's triangle to a leaf or needle outline.
    pub fn cutout(&self, flags: u32) -> bool {
        flags & (FLAG_BROADLEAF | FLAG_NEEDLES) != 0 && (self.part() == Part::Leaf || flags & FLAG_ACCENT_SHOOT == 0 && self.part() == Part::Shoot)
    }
}

/// The first of the vertices that share a place, for those that no cutout trims, and each other vertex itself.
pub fn places(vertices: &[Vertex], flags: u32) -> Vec<u32> {
    // Adding zero makes negative zeros positive.
    let bits = |v: &Vertex| v.position.map(|x| (x + 0.0).to_bits());
    let mut table = vec![u32::MAX; (vertices.len() * 3 / 2).next_power_of_two().max(16)];
    (0..).zip(vertices).map(|(i, v)| {
        if v.cutout(flags) { return i }
        let place = bits(v);
        let mut at = mix((place[0] as u64) << 32 ^ place[1] as u64 ^ (place[2] as u64).wrapping_mul(MIX_A)) as usize & table.len() - 1;
        while table[at] != u32::MAX && bits(&vertices[table[at] as usize]) != place { at = at + 1 & table.len() - 1 }
        table[at] = table[at].min(i);
        table[at]
    }).collect()
}

#[inline(always)]
pub fn tri(indices: &mut Vec<u32>, a: u32, b: u32, c: u32) { indices.extend([a, b, c]) }
/// The two triangles of a cutout, whose corners are its foot, left, right and tip. The first triangle
/// starts at the left and the foot, so that scanLeaf can tell the corners apart.
pub fn kite(indices: &mut Vec<u32>, foot: u32) { indices.extend([1, 0, 2, 1, 2, 3].map(|k| foot + k)) }

#[derive(Clone, Copy, Default)]
pub struct Ring { pub radius: f32, pub light: f32, pub sway: f32 }

/// A tube whose rings interpolate from its first point to its last.
#[derive(Clone, Copy)]
pub struct Taper { pub radius: [f32; 2], pub light: [f32; 2], pub sway: [f32; 2] }

/// Root flares that fade up a tube.
#[derive(Clone, Copy, Default)]
pub struct Flute { pub amplitude: f32, pub lobes: usize }

/// How much of the bark scan's detail a tube carries. Each level adds to the one before: the scan's mapping, a girth
/// that wanders off round, then ridges along the grain.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bark { None, Mapped, Uneven, Ridged }

/// Whether a needle spray stays once its cutout recedes. The spine of a twig does, and has marks of its own in `uv`.
#[derive(Clone, Copy, PartialEq)]
pub enum Sprig { Spine(u32), Kept, NearOnly }

#[derive(Clone, Copy)]
pub struct Flower {
    pub centre: V,
    pub face: V,
    pub petals: usize,
    pub size: f32,
    /// How far the petals tilt from flat toward `face`.
    pub cup: f32,
    pub light: f32,
}

#[derive(Clone, Copy)]
pub struct Leaf { pub foot: V, pub direction: V, pub side: V, pub length: f32, pub width: f32, pub normal: V, pub part: Part, pub light: f32, pub sway: f32 }
impl Leaf {
    #[inline(always)] fn vertex(&self, at: V, uv: u32) -> Vertex { Vertex { uv, ..vertex(at, self.normal, self.part, self.light, self.sway) } }
    #[inline(always)] fn tip(&self) -> V { self.foot + self.direction * self.length }
}

#[derive(Clone, Copy)]
pub struct Blade { pub height: f32, pub reach: f32, pub droop: f32, pub width: f32 }

/// Parts change at the two `split` fractions of a blade's length.
#[derive(Clone, Copy)]
pub struct Tone { pub parts: [Part; 3], pub split: [f32; 2], pub light: [f32; 2], pub sway: f32 }

/// A ring of mapped bark in the mesh's units. The fit packs it into its vertices.
struct BarkRing { first: usize, end: usize, sides: usize, arc: f32, girth: f32 }

#[derive(Default)]
pub struct Mesh { pub vertices: Vec<Vertex>, pub indices: Vec<u32>, bark: Vec<BarkRing> }

pub fn new() -> Mesh { Mesh::default() }
pub fn with_capacity(vertices: usize, indices: usize) -> Mesh { Mesh { vertices: Vec::with_capacity(vertices), indices: Vec::with_capacity(indices), bark: Vec::new() } }

impl Mesh {
    #[inline]
    pub fn vertex(&mut self, position: V, normal: V, part: Part, light: f32, sway: f32) -> u32 {
        self.vertices.push(vertex(position, normal, part, light, sway));
        self.vertices.len() as u32 - 1
    }

    #[inline]
    pub fn tube(&mut self, points: &[V], sides: usize, part: Part, bark: Bark, ring: impl FnMut(usize, f32) -> Ring) {
        self.fluted_tube(points, sides, part, bark, Flute::default(), ring)
    }
    #[inline]
    pub fn fluted_tube(&mut self, points: &[V], sides: usize, part: Part, bark: Bark, flute: Flute, mut ring: impl FnMut(usize, f32) -> Ring) {
        let rings: Vec<Ring> = (0..points.len()).map(|i| ring(i, i as f32 / (points.len() - 1) as f32)).collect();
        self.skin(points, &rings, sides, part, bark, flute)
    }

    /// A tube through `points` with a ring at each.
    pub fn skin(&mut self, points: &[V], rings: &[Ring], sides: usize, part: Part, bark: Bark, flute: Flute) {
        let (first, last) = (self.vertices.len(), points.len() - 1);
        let turns: Vec<_> = (0..sides).map(|j| { let a = j as f32 * TAU / sides as f32; (a, sin_cos(a), cos(a * flute.lobes as f32).max(0.0)) }).collect();
        // Bark tiles wrap the thickest ring a whole number of times. A closed end shares the mapping beside it.
        let girth = if bark == Bark::None { 0.0 } else { TAU * rings.iter().fold(0.0, |most: f32, r| most.max(r.radius)) };
        let mut open = None;
        let (mut axis, mut arc) = (V::ZERO, 0.0);
        self.vertices.reserve(points.len() * sides);
        for (i, (&centre, r)) in points.iter().zip(rings).enumerate() {
            let along = curve::tangent(points, i);
            // Transport the previous ring's axis to avoid twisting the seam.
            let reference = if along.z().abs() > 0.9 { V::X } else { V::Z };
            axis = (axis - along * along.dot(axis)).normalize_or(along.cross(reference).normalize_or(V::X));
            let side = along.cross(axis).normalize_or(V::Y);
            let t = i as f32 / last as f32;
            if open.is_none() && r.radius > 0.0 { open = Some(i) }
            let mapped = girth > 0.0 && open.is_some();
            if mapped && open != Some(i) { arc += centre.distance(points[i - 1]) }
            let fade = 1.0 - t;
            let flare = flute.amplitude * (fade * fade * fade);
            for &(angle, (sine, cosine), lobe) in &turns {
                let normal = axis * cosine + side * sine;
                let mut scale = 1.0 + flare * lobe;
                if mapped && bark >= Bark::Uneven {
                    // Follow the grain through a bend without making the cross section circular.
                    scale += 0.068 * cos(angle * 2.0 + t * 2.7) + 0.043 * sin(angle * 3.0 - t * 4.6);
                    if bark == Bark::Ridged {
                        let ridge = angle * 7.0 + 0.83 * sin(angle * 3.0 + t * 6.0);
                        scale += 0.038 * cos(ridge - 2.0 * t) + 0.022 * sin(angle * 5.0 + 9.0 * t);
                    }
                }
                self.vertices.push(vertex(centre + normal * (r.radius * scale), normal, part, r.light, r.sway));
            }
            if mapped {
                // Carry arc length through bends so the grain follows the growth axis.
                let end = self.vertices.len();
                self.bark.push(BarkRing { first: if open == Some(i) { first } else { end - sides }, end, sides, arc, girth });
            }
        }

        // Two triangles per side between successive rings, wrapping at the seam.
        let stride = sides as u32;
        for base in (0..last as u32).map(|ring| first as u32 + ring * stride) {
            for side in 0..stride {
                let (a, b) = (base + side, base + (side + 1) % stride);
                self.indices.extend([a, b, a + stride, b, b + stride, a + stride]);
            }
        }
        if girth == 0.0 { return }
        // Follow the changing radius at flares and forks.
        let tube = &mut self.vertices[first..];
        for i in 0..=last {
            let (row, next, previous) = (i * sides, (i + 1).min(last) * sides, i.saturating_sub(1) * sides);
            for j in 0..sides {
                let across = tube[row + (j + 1) % sides].at() - tube[row + (j + sides - 1) % sides].at();
                if let Some(normal) = across.cross(tube[next + j].at() - tube[previous + j].at()).try_normalize() { tube[row + j].set_normal(normal) }
            }
        }
    }

    pub fn stem(&mut self, points: &[V], taper: &Taper, sides: usize, part: Part, bark: Bark) {
        self.tube(points, sides, part, bark, |_, t| Ring { radius: curve::ramp(taper.radius, t), light: curve::ramp(taper.light, t), sway: curve::ramp(taper.sway, t) })
    }

    /// A flat kite, widest at the `widest_at` fraction of its length.
    pub fn leaf(&mut self, l: &Leaf, widest_at: f32) {
        let half = l.side * (l.width * 0.5);
        let waist = l.foot + l.direction * (l.length * widest_at);
        let base = self.vertices.len() as u32;
        self.vertices.extend([waist - half, waist + half, l.tip(), l.foot].map(|at| l.vertex(at, 0)));
        self.indices.extend([0, 1, 2, 3, 1, 0].map(|k| base + k));
    }
    /// A triangle narrowing from the foot to the tip.
    pub fn spike(&mut self, l: &Leaf) {
        let half = l.side * (l.width * 0.5);
        let base = self.vertices.len() as u32;
        self.vertices.extend([l.foot - half, l.foot + half, l.tip()].map(|at| l.vertex(at, 0)));
        tri(&mut self.indices, base, base + 1, base + 2);
    }
    /// A needle spray cut from its four corner codes, bowed sideways by `bend`.
    pub fn sprig(&mut self, l: &Leaf, bend: f32, sprig: Sprig) {
        let mark = match sprig { Sprig::Spine(own) => uv::SPINE | own, Sprig::Kept => 0, Sprig::NearOnly => CLUSTER_SPRIG };
        kite(&mut self.indices, self.vertices.len() as u32);
        for (at, code) in seeds::sprig(l, bend).into_iter().zip([uv::STRIP_FOOT, 1, 2, 3]) { self.vertices.push(l.vertex(at, code | mark)) }
    }

    /// A leaf cut to a scanned outline, which its kite encloses, and creased across its widest part. Each
    /// vertex's sway locates it along the scan.
    pub fn lamina(&mut self, l: &Leaf) {
        let own = mix((l.foot.x().to_bits() as u64) << 32 | l.foot.y().to_bits() as u64);
        let worn = if l.part == Part::Leaf && unit(own) < 0.21 { 2 } else { 0 };
        // No two are cupped or wrung alike.
        let [curl, wring] = [21, 42].map(|shift| unit(own << shift) - 0.5);
        let side = if l.side.cross(l.direction).dot(l.normal) < 0.0 { -l.side } else { l.side };
        let face = side.cross(l.direction);
        let bend = 0.32 + 0.30 * l.sway + 0.22 * side.z() + curl;
        kite(&mut self.indices, self.vertices.len() as u32);
        for (row, reach, code) in [(0, 0.0, uv::STRIP_FOOT), (LEAF_WAIST, -1.0, 0), (LEAF_WAIST, 1.0, 1), (15, 0.0, 0)] {
            let t = row as f32 / 15.0;
            let along = l.direction + face * (bend * (1.0 - t));
            let twist = ((l.direction.z() + side.z()) * 0.68 + 1.1 * wring) * (t - 0.5);
            let across = side + face * twist;
            let n = face - l.direction * (bend * (1.0 - 2.0 * t)) - side * (twist + 0.34 * reach);
            let at = l.foot + along * (t * l.length) + across * (0.5 * LEAF_REACH * l.width * reach);
            self.vertices.push(Vertex { uv: code | worn, ..vertex(at, n + l.normal * 0.22, l.part, l.light * (0.82 + 0.18 * t), t) });
        }
    }

    /// A grass blade leaning toward `out`, built from `segments` quads and a tip.
    pub fn blade(&mut self, root: V, out: V, shape: Blade, segments: usize, tone: &Tone) {
        let bow = root + out * (shape.reach * 0.25) + V::Z * (shape.height * (1.0 + 0.5 * shape.droop));
        let control = [root, bow, root + out * shape.reach + V::Z * (shape.height * (1.0 - shape.droop))];
        let side = V::Z.cross(out).normalize_or(V::Y);
        let twist = 0.92 * (out.x() - out.y());
        let (mut previous, mut centre) = (root, curve::bezier(control, 0.0));
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let tip = i == segments;
            let next = if tip { centre } else { curve::bezier(control, (i + 1) as f32 / segments as f32) };
            let along = (next - previous).normalize_or(V::Z);
            let across = (side + along.cross(side) * (twist * t)).normalize_or(side);
            let normal = along.cross(across) + V::Z * 0.45;
            let part = tone.parts[(t >= tone.split[0]) as usize + (t >= tone.split[1]) as usize];
            let (light, sway) = (curve::ramp(tone.light, t), tone.sway * t * t);
            let half = across * (0.5 * shape.width * (1.0 - 0.58 * t - 0.42 * t * t));
            let fold = across * (if tip { 0.0 } else { 0.42 });
            let base = self.vertex(centre - half, normal + fold, part, light, sway);
            if tip { tri(&mut self.indices, base - 2, base - 1, base) } else {
                self.vertex(centre + half, normal - fold, part, light, sway);
                if i > 0 { self.indices.extend([base - 2, base - 1, base + 1, base - 2, base + 1, base]) }
            }
            (previous, centre) = (centre, next);
        }
    }

    pub fn flower(&mut self, r: &mut dice::Rng, f: &Flower) {
        let axis = f.face.any_orthonormal_vector();
        let spin = r.angle();
        let side = f.face.cross(axis);
        for k in 0..f.petals {
            let (sine, cosine) = sin_cos(spin + k as f32 * TAU / f.petals as f32);
            let radial = axis * cosine + side * sine;
            let direction = (radial + f.face * f.cup).normalize();
            let normal = f.face + radial * 0.3;
            let side = direction.cross(normal).normalize();
            self.leaf(&Leaf { foot: f.centre, direction, side, length: f.size, width: f.size * 0.7, normal, part: Part::Shoot, light: f.light, sway: 0.9 }, 0.45);
        }
    }

    /// Spread the foot of a tube, vertices `first..end`, over the skin that it grows out of, in a fillet of this radius.
    pub fn collar(&mut self, first: usize, end: usize, parent: &Skin, radius: f32) {
        for v in &mut self.vertices[first..end] {
            let (at, normal) = (v.at(), v.normal());
            let (gap, up) = parent.clearance(at);
            let lean = 1.0 - (gap / radius).clamp(0.0, 1.0);
            let level = (1.0 - lean * lean).sqrt();
            v.position = (at + (normal - up * normal.dot(up)) * (radius * (1.0 - level))).xyz();
            v.set_normal((normal * level + up * lean).normalize_or(up));
        }
    }

    /// Retain the broad grain in vertices and coarse voxels after scan detail fades.
    #[inline]
    pub fn bark_light(&mut self, seed: u64, sky: impl Fn(V) -> f32) {
        for v in &mut self.vertices {
            if v.part() != Part::Bark { continue }
            let point = v.at();
            v.set_light(0.36 + 0.28 * sky(point) + 0.62 * dice::noise(seed, point * v3(125.0, 125.0, 26.0), 2));
        }
    }

    pub fn bounds(&self) -> (V, V) { bounds(&self.vertices) }

    /// Move into model space and return the scale. Bark mapping follows the positions.
    pub fn fit(&mut self, fit: Fit) -> f32 {
        let (low, high) = self.bounds();
        let p = fit.placement(low, high);
        for v in &mut self.vertices { v.position = p.place(v.at()).xyz() }
        for r in self.bark.drain(..) {
            for (i, v) in self.vertices[r.first..r.end].iter_mut().enumerate() {
                v.uv = uv::bark((i % r.sides) as f32 / r.sides as f32, r.arc * p.scale, r.girth * p.scale)
            }
        }
        p.scale
    }
}

/// The skin of a tube: the centre of each ring, then its radius.
#[derive(Default)]
pub struct Skin { pub rings: Vec<V> }
impl Skin {
    /// How far outside it a point lies, and the way out.
    fn clearance(&self, point: V) -> (f32, V) {
        let mut nearest = (f32::INFINITY, V::ZERO);
        for pair in self.rings.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (axis, from) = ((b - a).truncate(), point - a.truncate());
            let t = (from.dot(axis) / axis.length_squared().max(1e-12)).clamp(0.0, 1.0);
            let out = from - axis * t;
            let gap = out.length() - curve::ramp([a.w(), b.w()], t);
            if gap < nearest.0 { nearest = (gap, out) }
        }
        (nearest.0, nearest.1.normalize_or_zero())
    }
}

pub fn bounds(vertices: &[Vertex]) -> (V, V) { curve::span(vertices.iter().map(Vertex::at)) }

/// How a mesh sits in model space, where instances multiply a unit height.
#[derive(Clone, Copy)]
pub enum Fit {
    /// The top reaches one and the origin stays in place.
    Height,
    /// Centred on the origin, with this share of the height added below ground.
    Buried(f32),
    /// Centred vertically and along Y, keeping each point's distance along X.
    Face,
}
#[derive(Clone, Copy)]
pub struct Placement { pub scale: f32, origin: V, sunk: f32 }
impl Fit {
    /// Where a mesh with these bounds goes.
    pub fn placement(self, low: V, high: V) -> Placement {
        let centre = (low + high) * 0.5;
        let span = high.z() - low.z();
        match self {
            Fit::Height => Placement { scale: 1.0 / high.z().max(1e-3), origin: V::ZERO, sunk: 0.0 },
            Fit::Buried(depth) => Placement { scale: (1.0 + depth) / span.max(1e-6), origin: centre.with_z(low.z()), sunk: depth },
            Fit::Face => Placement { scale: 1.0 / span, origin: centre.with_x(0.0), sunk: 0.0 },
        }
    }
}
impl Placement {
    #[inline(always)] pub fn place(&self, point: V) -> V { (point - self.origin) * self.scale - V::Z * self.sunk }
}

/// A finished model before it is cut into clusters.
pub struct Asset {
    pub mesh: Mesh,
    pub colours: [[f32; 3]; 3],
    pub flags: u32,
    /// Collision radius of the trunk in the mesh's units, or zero to walk through.
    pub radius: f32,
}
impl Asset {
    /// Of all that its clusters are made from.
    pub fn hash(&self, seed: u64) -> u64 {
        let mut h = mix(seed ^ (self.flags as u64) << 32 ^ self.radius.to_bits() as u64);
        for x in self.colours.as_flattened() { h = mix(h ^ x.to_bits() as u64) }
        for v in &self.mesh.vertices {
            let [x, y, z] = v.position.map(|x| x.to_bits() as u64);
            h = mix(mix(mix(h ^ x << 32 ^ y) ^ z << 32 ^ v.packed as u64) ^ v.uv as u64);
        }
        self.mesh.indices.iter().fold(h, |h, &i| mix(h ^ i as u64))
    }
    /// Scale a plant to unit height, and its radius with it.
    pub fn unit_height(mut self) -> Asset { self.radius *= self.mesh.fit(Fit::Height); self }
}
/// A plant to walk through, at unit height.
pub fn plant(mesh: Mesh, colours: [[f32; 3]; 3], flags: u32) -> Asset { Asset { mesh, colours, flags, radius: 0.0 }.unit_height() }
