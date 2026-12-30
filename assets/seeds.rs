//! Leaves and twigs as a model stores them, in 16 bytes each. A twig is the seed of its spine and seven tufts: `kites` works out what the growers
//! meshed, as `kiteOf` in seeds.slang does.
use super::curve::{GOLDEN, alternate};
use super::mesh::{Leaf, Part, Vertex, vertex};
use super::{packing::{self, pack, share}, store::Model, uv};
use crate::catalog::{layout::*, math::m32, records::{self, Corner}, simd::*};
use std::f32::consts::TAU;

/// Kites to a twig, of which only the first few show from afar.
const TWIG: usize = 8;
const KEPT: usize = 4;
/// Seeds to a cluster.
pub const LEAVES: usize = 16;
pub const TWIGS: usize = 4;
/// How far a tuft leans its light out from the twig, once the crown has shaded it.
const LEAN: f32 = 0.25;

/// One of the tufts along a twig, and how far it bows aside. Those of a `comb` droop in two ranks, others spiral around the shoot.
pub fn tuft(twig: &Leaf, i: usize, turn: u32, comb: bool, lean: f32) -> (Leaf, f32) {
    let Leaf { foot, direction, side, length, width, .. } = *twig;
    let face = direction.cross(side);
    let t = 0.065 + i as f32 * 0.115;
    let (sin, cos) = m32::sin_cos(turn as f32 * (TAU / 256.0) + GOLDEN * i as f32);
    let radial = if comb { side * alternate(i) + face * (0.4 + 0.45 * sin) } else { side * cos + face * sin };
    (Leaf {
        foot: foot + direction * (t * length),
        direction: (direction * (0.81 + 0.9 * t) + radial).normalize_or(direction),
        side: (side + radial * 0.33 + face * (0.7 * cos)).normalize_or(side),
        length: length * (0.42 - 0.17 * t) * (0.91 + 0.17 * sin),
        width: width * (0.39 - 0.15 * t),
        normal: twig.normal + radial * lean,
        part: if t > 0.48 { twig.part } else { Part::Leaf },
        ..*twig
    }, 0.055 * sin)
}

/// The foot, the left, the right and the tip of a sprig that bows aside by `bend`.
pub fn sprig(l: &Leaf, bend: f32) -> [V; 4] {
    let side = (l.side - l.direction * l.side.dot(l.direction)).normalize_or(V::X);
    let waist = l.foot + l.length * (0.36 * l.direction + bend * side.cross(l.direction));
    let half = side * (l.width * 0.5);
    [l.foot, waist - half, waist + half, l.foot + l.direction * l.length]
}

/// The way across a twig, and of a leaf that has not turned about its own axis.
pub fn level(direction: V) -> V { direction.cross(V::Z).normalize_or(V::X) }

const WAIST: f32 = LEAF_WAIST as f32 / 15.0;
const HALVINGS: f32 = 24.0; // Steps of a length to one half as long.
const SAG: [f32; 2] = [-0.15, 0.50]; // The least that a leaf bulges at its waist, as a share of its length, and the span.

/// The seed of a leaf or a twig, from the foot, the left, the right and the tip of its kite or its spine.
pub fn pack_seed(own: &[Vertex], cube: [f32; 4]) -> [Corner; 2] {
    let [foot, left, right, tip] = [0, 1, 2, 3].map(|k| own[k].at());
    let (way, across) = (tip - foot, right - left);
    let length = way.length().max(1e-9);
    let code = packing::octahedral(way / length, SEED_WAY_BITS);
    let direction = packing::decode_normal(code, SEED_WAY_BITS);
    let normal = own[..4].iter().fold(V::ZERO, |sum, v| sum + v.normal()).normalize_or(V::Z);
    let flat = across - direction * across.dot(direction);
    let (side, start) = (flat.normalize_or(level(direction)), level(direction));
    let twig = own[0].uv & uv::SPINE != 0;
    let (turn, mark, sag) = if twig { (own[0].uv >> uv::TURN_SHIFT & 255, own[0].uv & uv::COMB != 0, 0.0) } else {
        let turn = m32::atan2(side.dot(start.cross(direction)), side.dot(start)) * (256.0 / TAU);
        (turn.round() as i32 as u32 & 255, own[0].uv & 2 != 0, ((left + right) * 0.5 - foot - way * WAIST).dot(side.cross(direction)) / length)
    };
    let [x, y, z] = grid(foot, cube);
    let long = (-m32::log2(length / cube[3]) * HALVINGS).round().clamp(0.0, 255.0) as u32;
    [Corner {
        place: x | y << CORNER_GRID_BITS | (if twig && own[0].uv & uv::YOUNG != 0 { Part::Shoot } else { own[0].part() } as u32) << SEED_PART_SHIFT | (mark as u32) << SEED_MARK_SHIFT,
        shade: z | packing::octahedral(normal, CORNER_NORMAL_BITS) << CORNER_NORMAL_SHIFT | pack(own[0].light(), SEED_LIGHT_SHIFT, SEED_LIGHT_BITS),
    }, Corner {
        place: code | long << SEED_LENGTH_SHIFT | pack(own[0].sway(), SEED_SWAY_SHIFT, CORNER_SWAY_BITS),
        shade: turn | pack((flat.length() / length * 0.5).sqrt(), SEED_WIDTH_SHIFT, SEED_WIDTH_BITS)
            | pack((sag - SAG[0]) / SAG[1], SEED_SAG_SHIFT, SEED_SAG_BITS) | pack(own[3].light(), SEED_TIP_SHIFT, SEED_LIGHT_BITS),
    }]
}

/// The kites of a seed in the space of the model, those that show from afar first. Each has the corners of `pack_seed`.
pub fn kites(seed: &[Corner], twig: bool, cube: [f32; 4]) -> Vec<[Vertex; 4]> {
    let [a, b] = [seed[0], seed[1]];
    let foot = packing::corner_position(a, cube);
    let direction = packing::decode_normal(b.place, SEED_WAY_BITS);
    let length = cube[3] * m32::exp(-std::f32::consts::LN_2 / HALVINGS * field(b.place, SEED_LENGTH_SHIFT, 8) as f32);
    let wide = share(b.shade, SEED_WIDTH_SHIFT, SEED_WIDTH_BITS);
    let part = [Part::Bark, Part::Leaf, Part::Shoot, Part::Rock][field(a.place, SEED_PART_SHIFT, 2) as usize];
    let (mark, turn, sway) = (a.place >> SEED_MARK_SHIFT & 1 != 0, b.shade & 255, share(b.place, SEED_SWAY_SHIFT, CORNER_SWAY_BITS));
    let light = [share(a.shade, SEED_LIGHT_SHIFT, SEED_LIGHT_BITS), share(b.shade, SEED_TIP_SHIFT, SEED_LIGHT_BITS)];
    let (start, normal) = (level(direction), packing::decode_normal(a.shade >> CORNER_NORMAL_SHIFT, CORNER_NORMAL_BITS));
    let base = Leaf { foot, direction, side: start, length, width: 2.0 * wide * wide * length, normal, part, light: 0.0, sway };
    let lit = |at: V| light[0] + (light[1] - light[0]) * ((at - foot).dot(direction) / length).clamp(0.0, 1.0);
    if twig {
        // The spine keeps a third of the width.
        let whole = Leaf { width: base.width / SPINE_WIDTH, ..base };
        let kite = |l: Leaf, bend| sprig(&l, bend).map(|at| vertex(at, l.normal, l.part, lit(at), sway));
        return std::iter::once(kite(Leaf { part: Part::Leaf, ..base }, 0.0)).chain([1, 3, 5, 0, 2, 4, 6].map(|i| {
            let (l, bend) = tuft(&whole, i, turn, mark, LEAN);
            kite(l, bend)
        })).collect();
    }
    let (sin, cos) = m32::sin_cos(turn as f32 * (TAU / 256.0));
    let side = start * cos + start.cross(direction) * sin;
    let sag = SAG[0] + SAG[1] * share(b.shade, SEED_SAG_SHIFT, SEED_SAG_BITS);
    let (waist, half) = (foot + direction * (WAIST * length) + side.cross(direction) * (sag * length), side * (0.5 * base.width));
    let corner = |at: V, row: u32, reach: f32| {
        let t = row as f32 / 15.0;
        let lean = direction * (sag / (WAIST * (1.0 - WAIST)) * (1.0 - 2.0 * t)) + side * (0.34 * reach);
        vertex(at, normal - lean * ROUND, part, lit(at), t)
    };
    vec![[corner(foot, 0, 0.0), corner(waist - half, LEAF_WAIST, -1.0), corner(waist + half, LEAF_WAIST, 1.0), corner(foot + direction * length, 15, 0.0)]]
}
/// How far the normals of a leaf follow its shape, once the crown has shaded it.
const ROUND: f32 = 0.42;
/// The width of a spine, as a share of its twig's.
pub const SPINE_WIDTH: f32 = 0.33;

/// The radius in sixteenths of a lattice step and the bow in whole steps.
pub fn pack_stem(tube: &[Vertex], cube: [f32; 4]) -> [Corner; 2] {
    let centre = |ring: usize| tube[3 * ring..][..3].iter().fold(V::ZERO, |p, v| p + v.at()) / 3.0;
    let (foot, tip) = (centre(0), centre(STEM_RINGS - 1));
    let scale = CORNER_MAX as f32 / cube[3];
    let radius = (tube[0].at().distance(foot) * (16.0 * scale)).round() as u32;
    let bow = (centre(STEM_RINGS / 2) - (foot + tip) * 0.5) * scale;
    let [x, y, z] = bow.xyz().map(|s| (s.round() as i32 + (1 << (STEM_BITS - 1))) as u32);
    assert!(x | y | z | radius < 1 << STEM_BITS);
    let end = |at, light, a, b| {
        let [x, y, z] = grid(at, cube);
        Corner { place: x | y << CORNER_GRID_BITS | pack(light, CORNER_LIGHT_SHIFT, CORNER_LIGHT_BITS),
                 shade: z | (a | b << STEM_BITS) << CORNER_GRID_BITS }
    };
    [end(foot, tube[0].light(), radius, x), end(tip, tube[STEM_CORNERS - 1].light(), y, z)]
}

fn stem(seed: &[Corner], cube: [f32; 4]) -> [Vertex; STEM_CORNERS] {
    let [a, b] = [seed[0], seed[1]];
    let (foot, tip) = (packing::corner_position(a, cube), packing::corner_position(b, cube));
    let (lo, hi) = (CORNER_GRID_BITS, CORNER_GRID_BITS + STEM_BITS);
    let step = cube[3] / CORNER_MAX as f32;
    let radius = field(a.shade, lo, STEM_BITS) as f32 * (step / 16.0);
    let bow = V::from([(a, hi), (b, lo), (b, hi)].map(|(c, s)| field(c.shade, s, STEM_BITS) as f32 - (1 << (STEM_BITS - 1)) as f32)) * step;
    let way = tip - foot;
    let up = if way.z().abs() > 0.7 * way.length() { V::X } else { V::Z };
    let light = [a, b].map(packing::corner_light);
    std::array::from_fn(|i| {
        let t = (i / 3) as f32 / (STEM_RINGS - 1) as f32;
        let point = foot + way * t + bow * (4.0 * t * (1.0 - t));
        let tangent = (way + bow * (4.0 - 8.0 * t)).normalize_or(V::Z);
        let axis = tangent.cross(up).normalize_or(V::X);
        let n = if i % 3 == 0 { axis } else { axis * -0.5 + tangent.cross(axis) * (0.8660254 * if i % 3 == 1 { 1.0 } else { -1.0 }) };
        vertex(point + n * (radius * (1.0 + t * (STEM_TAPER - 1.0))), n, Part::Bark, super::curve::ramp(light, t), 0.0)
    })
}

/// What a model holds with its seeds grown into the kites that show from afar.
#[derive(Default)]
pub struct Grown { clusters: Vec<records::Cluster>, corners: Vec<Corner>, triangles: Vec<[u8; 3]> }
impl Grown {
    pub fn model<'a>(&'a self, of: &Model<'a>) -> Model<'a> {
        Model { variant: of.variant, clusters: &self.clusters, corners: &self.corners, triangles: &self.triangles, voxels: of.voxels, views: of.views }
    }
}

pub fn grow(m: &Model) -> Grown {
    let mut out = Grown { clusters: Vec::with_capacity(m.clusters.len()), ..Default::default() };
    let cube = m.variant.cube;
    for c in m.clusters {
        let (first, faces) = (c.first as usize, packing::triangle_count(c));
        let mut own = *c;
        if faces > 0 { (own.first, own.triangles) = (out.corners.len() as u32, 3 * out.triangles.len() as u32) }
        if faces > 0 && c.counts & CLUSTER_LEAF != 0 {
            let twig = c.counts & CLUSTER_SPRIG != 0;
            for seed in m.corners[first..first + 2 * seeds(c)].chunks_exact(2) {
                for kite in kites(seed, twig, cube).iter().take(KEPT) {
                    let base = out.corners.len() as u32 - own.first;
                    out.corners.extend(kite.iter().map(|v| packing::corner(grid(v.at(), cube), v)));
                    out.triangles.extend([[1, 0, 2], [1, 2, 3]].map(|t| t.map(|k| (base + k) as u8)));
                }
            }
            own.counts = packing::counts(out.corners.len() - own.first as usize, out.triangles.len() - own.triangles as usize / 3, 0);
        } else if c.counts & CLUSTER_STEM != 0 {
            for seed in m.corners[first..][..2 * (faces / STEM_FACES)].chunks_exact(2) {
                let base = (out.corners.len() as u32 - own.first) as u8;
                out.corners.extend(stem(seed, cube).map(|v| packing::corner(grid(v.at(), cube), &v)));
                for i in 0..(STEM_CORNERS as u8 - 3) {
                    let (a, b) = (base + i, base + i / 3 * 3 + (i + 1) % 3);
                    out.triangles.extend([[a, b, a + 3], [b, b + 3, a + 3]]);
                }
            }
            own.counts &= !CLUSTER_STEM;
        } else if faces > 0 {
            out.corners.extend_from_slice(&m.corners[first..first + packing::element_count(c)]);
            out.triangles.extend_from_slice(&m.triangles[c.triangles as usize / 3..][..faces]);
        }
        out.clusters.push(own);
    }
    out
}

/// The place of a point on the lattice of a model.
pub fn grid(at: V, cube: [f32; 4]) -> [u32; 3] { ((at - v3(cube[0], cube[1], cube[2])) * (CORNER_MAX as f32 / cube[3])).round().xyz().map(|x| x as u32) }

/// How many seeds a cluster of leaves or twigs holds.
fn seeds(c: &records::Cluster) -> usize { packing::element_count(c) / if c.counts & CLUSTER_SPRIG != 0 { 4 * TWIG } else { 4 } }
