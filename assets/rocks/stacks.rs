//! Sea stacks: walls lofted between three outlines, with ledges between their lavas and the relief of scanned cliffs, caves and arches worn
//! through, and turf on top. The three of Drangarnir stand on the survey's shoreline, and their brinks follow photographs. Data from the
//! Faroese Environment Agency, Umhvørvisstovan: Lendiskort, December 2026.
use super::{DARK, MOSS, STONE, scan, settle};
use crate::assets::curve::ramp;
use crate::assets::{dice::{self, Field, Rng}, mesh::{self, Asset}};
use crate::catalog::{math::m32, par, simd::*, species::STACK_HEIGHTS};
use std::f32::consts::TAU;
use std::sync::OnceLock;

/// Metres between the samples that a surface is drawn through, and from the lowest of them up to the sea.
const STEP: f32 = 0.25;
const ROOT: f32 = 10.0;

/// In metres east, north and up of a place at the level of the sea.
struct Stack {
    /// Corners of the wall, against the clock: where each stands at the sea, at `bench` and at the brink, whose height follows.
    corners: Vec<[f32; 7]>,
    /// The height to which the swell planes the wall, and how abruptly its foot flares out below.
    bench: f32,
    flare: f32,
    /// Turf grows as far this way as the third number.
    turf: [f32; 3],
    /// The middle, the half axes and the turn of each hollow, in radians, and how square it is.
    caves: Vec<[f32; 8]>,
    /// Heights where one packet of lavas lies on another.
    ledges: Vec<f32>,
    /// The height above which they mostly stand in columns, and how fast this falls to the east.
    columns: [f32; 2],
}

const STORI: [[f32; 7]; 32] = [
    [-5.9, -44.9, -5.5, -39.7, -3.0, -37.6, 74.4], [3.0, -43.9, 2.2, -37.2, 0.8, -35.6, 73.5], [8.7, -40.4, 8.5, -34.5, 6.4, -33.4, 69.6],
    [16.5, -37.0, 15.5, -31.8, 14.7, -31.1, 65.8], [20.3, -30.8, 20.8, -28.5, 21.8, -28.4, 62.1], [26.6, -26.1, 25.5, -24.6, 28.1, -25.5, 58.6],
    [29.2, -18.2, 28.0, -18.0, 30.3, -19.7, 54.1], [24.7, -8.9, 24.5, -9.3, 25.1, -10.1, 50.5], [18.0, -2.8, 18.2, -3.2, 18.3, -3.5, 49.8],
    [14.5, 3.5, 13.5, 3.5, 13.7, 3.0, 47.3], [13.5, 10.5, 13.0, 10.6, 14.5, 10.4, 43.1], [14.1, 19.0, 13.6, 18.5, 13.5, 18.5, 38.3],
    [17.5, 27.1, 16.5, 26.8, 16.7, 27.2, 32.9], [20.4, 31.9, 18.8, 32.0, 18.5, 32.3, 29.8], [18.4, 39.5, 18.0, 38.0, 15.6, 37.6, 26.9],
    [12.0, 43.3, 12.6, 43.3, 10.6, 41.7, 24.7], [7.0, 45.8, 8.3, 45.5, 6.4, 45.2, 23.2], [1.8, 42.3, 1.7, 44.4, 3.1, 44.0, 24.9],
    [-2.0, 37.0, -2.2, 37.6, 1.0, 39.3, 30.2], [-5.0, 31.5, -5.2, 31.6, -2.5, 32.2, 35.1], [-5.6, 27.0, -5.4, 27.0, -1.2, 26.9, 37.9],
    [-5.0, 21.0, -5.4, 21.0, -3.1, 21.0, 43.0], [-6.0, 14.5, -6.8, 14.5, -5.2, 14.6, 47.3], [-8.0, 8.5, -8.6, 8.5, -6.8, 8.6, 51.1],
    [-11.8, 1.9, -11.2, 1.9, -10.8, 1.8, 57.0], [-15.2, -3.0, -14.2, -3.0, -13.4, -3.2, 60.2], [-18.0, -10.4, -17.0, -9.8, -16.6, -9.8, 63.8],
    [-20.4, -15.5, -18.2, -16.1, -15.2, -16.0, 68.0], [-22.9, -22.5, -20.6, -22.7, -14.1, -22.4, 70.9], [-24.5, -29.8, -20.6, -28.5, -13.9, -28.2, 72.7],
    [-22.0, -37.3, -18.2, -33.4, -11.6, -32.3, 73.9], [-14.4, -42.7, -12.9, -38.2, -7.4, -36.5, 74.1],
];
const LITLI: [[f32; 7]; 12] = [
    [2.3, -10.0, 0.8, -4.0, 0.2, -3.6, 38.1], [7.0, -10.1, 4.1, -2.8, 3.8, -3.1, 37.4], [10.8, -6.0, 7.2, -0.7, 6.3, -1.5, 36.2],
    [10.2, 1.2, 7.7, 2.4, 6.2, 2.2, 32.6], [6.8, 6.4, 5.5, 6.2, 5.1, 7.4, 30.4], [2.6, 9.3, 2.0, 8.2, 1.5, 10.5, 28.8],
    [-3.2, 8.1, -2.9, 9.2, -3.4, 11.8, 28.8], [-6.5, 6.3, -5.7, 7.4, -5.4, 10.0, 31.3], [-9.0, 1.7, -7.1, 3.8, -6.4, 6.7, 35.2],
    [-8.1, -3.2, -6.6, 0.0, -5.8, 3.3, 38.2], [-4.1, -6.2, -4.4, -2.4, -4.0, -0.3, 39.3], [-0.4, -9.7, -1.8, -4.0, -2.1, -2.2, 39.5],
];
const FILPUSAR: [[f32; 7]; 12] = [
    [-15.6, -3.9, -8.3, -0.9, -7.4, -0.1, 28.5], [-8.6, -10.8, -3.3, -3.9, -4.4, -3.7, 28.0], [-1.0, -14.6, 1.7, -6.6, 0.3, -6.7, 28.7],
    [6.3, -16.9, 7.2, -8.9, 6.1, -8.4, 29.3], [13.3, -9.1, 12.7, -7.5, 11.8, -6.8, 29.8], [20.1, -4.9, 18.1, -4.4, 14.3, -3.9, 28.8],
    [22.2, -0.8, 19.3, 1.2, 13.9, -0.4, 28.5], [18.2, 3.6, 17.4, 5.9, 11.4, 4.1, 29.0], [9.0, 8.0, 8.0, 11.5, 6.6, 8.0, 30.4],
    [-4.6, 13.2, -3.1, 16.4, -1.8, 11.1, 32.5], [-12.9, 13.3, -9.2, 12.6, -5.9, 9.6, 33.0], [-11.8, 7.0, -10.1, 5.6, -8.0, 4.4, 31.0],
];

fn stack(variant: usize, r: &mut Rng) -> Stack {
    match variant {
        0 => Stack {
            corners: STORI.to_vec(), bench: 12.0, flare: 1.25, turf: [0.2, -0.98, 29.8],
            caves: vec![
                // The arch: its throat, the porch to the west and the great hollow to the east.
                [-0.7, 10.2, 4.4, 11.5, 4.8, 12.4, -0.1, 0.0], [-8.9, 8.1, -1.7, 5.1, 9.7, 23.8, -0.41, 0.0], [15.0, 9.0, 0.0, 13.0, 10.0, 26.0, 0.0, 0.0],
                // Where rock has fallen from the west wall.
                [-16.9, -13.3, 45.4, 2.4, 3.4, 6.2, 0.05, 1.0], [-16.7, -12.5, 55.2, 1.8, 2.6, 3.0, 0.12, 1.0], [-8.3, 7.8, 37.2, 2.2, 4.1, 3.2, -0.49, 1.0],
                [-17.5, -29.4, 38.4, 1.9, 3.8, 2.5, 0.45, 1.0], [-18.2, -18.2, 26.5, 1.4, 1.9, 2.2, -0.24, 1.0],
            ],
            ledges: vec![12.3, 22.4, 28.7, 33.5, 39.5, 52.0], columns: [22.0, 0.8],
        },
        1 => Stack {
            corners: LITLI.to_vec(), bench: 8.0, flare: 0.35, turf: [-0.3, -0.95, -3.0], caves: vec![],
            ledges: vec![8.0, 14.0, 21.0, 30.0], columns: [22.0, 0.0],
        },
        2 => Stack {
            corners: FILPUSAR.to_vec(), bench: 4.0, flare: 3.0, turf: [0.0, 0.0, 0.8],
            caves: vec![[-11.0, 8.6, 1.0, 5.0, 1.2, 8.0, -0.1, 0.0]], ledges: vec![6.0, 14.0, 23.0], columns: [18.0, 0.0],
        },
        _ => chance(r, STACK_HEIGHTS[variant]),
    }
}

/// A stack of no place. One side of it stands upright, and from there its top falls to the other, which leans in. Some stand on an arch.
fn chance(r: &mut Rng, high: f32) -> Stack {
    let seed = r.next();
    let (wide, long, taper) = (high * r.range(0.15, 0.24), high * r.range(0.26, 0.42), r.range(0.4, 0.72));
    let turn = r.angle();
    let (north, east) = m32::sin_cos(turn);
    let fall = r.range(0.25, 0.5);
    let corners = (0..32).map(|k| {
        let (sin, cos) = m32::sin_cos(TAU * k as f32 / 32.0);
        let way = v3(cos, sin, 0.0);
        let rough = 1.0 + 0.55 * dice::noise(seed, 1.9 * way, 3);
        let (x, y) = (wide * rough * cos, long * rough * sin);
        let apron = 1.2 + 0.35 * dice::noise(seed ^ 1, 2.0 * way, 2);
        let (tx, ty) = (taper * x + 0.8 * (1.0 - taper) * wide * east, taper * y + 0.8 * (1.0 - taper) * long * north);
        let back = 0.5 - 0.5 * (cos * east + sin * north);
        [apron * x, apron * y, x, y, tx, ty, high * (0.97 - fall * back + 0.06 * dice::noise(seed ^ 2, 2.5 * way, 2))]
    }).collect();
    // A shoulder has broken off its back, and a cleft parts its crown.
    let (sin, cos) = m32::sin_cos(turn + 0.6 * r.signed());
    let mut caves = vec![
        [-0.9 * wide * cos, -0.9 * long * sin, high, 0.6 * wide, 0.8 * long, high * r.range(0.3, 0.45), 0.3 * r.signed(), 1.0],
        [0.3 * wide * east, 0.3 * long * north + 0.25 * long * r.signed(), high,
            3.0 * wide, r.range(1.0, 2.5), high * r.range(0.15, 0.35), 0.4 * r.signed(), 0.0],
    ];
    if r.unit() < 0.4 {
        // Across the neck, not far from the middle.
        let y = 0.3 * long * r.signed();
        caves.push([0.0, y, 0.05 * high, 2.0 * wide, r.range(3.0, 5.0), high * r.range(0.15, 0.28), 0.3 * r.signed(), 0.0]);
    }
    for _ in 0..3 {
        let (sin, cos) = m32::sin_cos(r.angle());
        caves.push([wide * cos, long * sin, 0.0, 0.3 * wide, 0.2 * wide, high * r.range(0.1, 0.3), m32::atan2(sin, cos), 0.0]);
    }
    let mut ledges = vec![r.range(8.0, 13.0)];
    while ledges[ledges.len() - 1] < high { ledges.push(ledges[ledges.len() - 1] + r.range(4.0, 14.0)) }
    let (bench, flare, turf) = (r.range(8.0, 14.0), r.range(0.5, 2.0), [0.0, 1.0, long * r.range(0.0, 1.5)]);
    Stack { corners, bench, flare, turf, caves, ledges, columns: [high * r.unit(), 0.0] }
}

/// A side of an outline: its first corner, the way to the next one, how far north this stands to the last bit, one over the square of the way,
/// the brink over both ends, and the metres along the wall that it begins at and takes up, which hold at every height.
#[derive(Clone, Copy)]
struct Side { x: f32, y: f32, dx: f32, dy: f32, end: f32, inverse: f32, brink: f32, rise: f32, along: f32, run: f32 }

impl Side {
    /// How far along it the place nearest to each point is, and the square of the way there.
    #[inline(always)]
    fn nearest(&self, x: W, y: W) -> (W, W) {
        let (wx, wy) = (x - self.x, y - self.y);
        let t = ((wx * self.dx + wy * self.dy) * self.inverse).unit();
        let (ox, oy) = (wx - t * self.dx, wy - t * self.dy);
        (t, ox * ox + oy * oy)
    }
}

impl Stack {
    /// Its outline at some height, and how far it is around on the whole.
    fn outline(&self, z: f32, out: &mut Vec<Side>) -> f32 {
        let at: Vec<[f32; 2]> = self.corners.iter().map(|c| {
            let swell = 1.0 - m32::pow(1.0 - (z / self.bench).max(0.0), self.flare);
            let (k, t) = if z < self.bench { (0, swell) } else { (2, ((z - self.bench) / (c[6] - self.bench)).min(1.0)) };
            [ramp([c[k], c[k + 2]], t), ramp([c[k + 1], c[k + 3]], t)]
        }).collect();
        (0..at.len()).fold(0.0, |along, i| {
            let j = (i + 1) % at.len();
            let ([x, y], [_, end], c, d) = (at[i], at[j], self.corners[i], self.corners[j]);
            let (dx, dy) = (at[j][0] - x, end - y);
            let run = 0.5 * (m32::hypot(d[2] - c[2], d[3] - c[3]) + m32::hypot(d[4] - c[4], d[5] - c[5]));
            out.push(Side { x, y, dx, dy, end, inverse: 1.0 / (dx * dx + dy * dy).max(1e-6), brink: c[6], rise: d[6] - c[6], along, run });
            along + run
        })
    }
}

/// Metres that points lie outside an outline, how far along it the nearest place is, and how high the brink stands over that.
#[inline(always)]
fn apart(outline: &[Side], x: W, y: W) -> [W; 3] {
    let (mut least, mut along, mut brink, mut sign) = (W::all(f32::MAX), W::ZERO, W::ZERO, W::all(1.0));
    for s in outline {
        let (t, square) = s.nearest(x, y);
        let nearer = square.lt(least);
        least = nearer.pick(square, least);
        along = nearer.pick(s.along + t * s.run, along);
        brink = nearer.pick(s.brink + t * s.rise, brink);
        // Whether a ray due east crosses it.
        let (before, after) = ((x - s.x) * s.dy, (y - s.y) * s.dx);
        let up = y.ge(s.y) & y.lt(s.end) & before.lt(after);
        let down = y.lt(s.y) & y.ge(s.end) & before.gt(after);
        sign = (up | down).pick(-sign, sign);
    }
    [sign * least.sqrt(), along, brink]
}

/// About as many metres as points lie outside a hollow: its middle, half axes, the cosine and sine of its turn and how square it is.
#[inline(always)]
fn hollow(c: &[f32; 9], x: W, y: W, z: W) -> W {
    let (x, y, w) = (x - c[0], y - c[1], (z - c[2]) / c[5]);
    let (u, v) = ((x * c[6] + y * c[7]) / c[3], (y * c[6] - x * c[7]) / c[4]);
    let (a, b, d) = (u * u, v * v, w * w);
    let far = (a + b + d).sqrt();
    let (e, f, g) = (u / c[3], v / c[4], w / c[5]);
    let squared = (a * a + b * b + d * d).sqrt().sqrt();
    far * (far + (squared - far) * c[8] - 1.0) / (e * e + f * f + g * g + 1e-9).sqrt()
}

#[inline(always)]
fn blend(a: W, b: W, t: W) -> W { a + (b - a) * t }
#[inline(always)]
fn smooth(edge: W, other: W, radius: f32) -> W { let h = (radius - (edge - other).abs()).atleast(0.0); edge.max(other) + h * h / (4.0 * radius) }
/// The numbers at eight places.
#[inline(always)]
fn gather(from: &[f32], at: I) -> W { let at = at.array(); W::each(|k| from[at[k] as usize]) }

/// The scale and the octaves of each noise, by their salts less one.
const NOISES: [(V, usize); 9] = [
    (v3(0.03, 0.03, 0.03), 1), (v3(0.15, 0.15, 0.3), 1), (v3(0.07, 0.07, 0.14), 2), (v3(0.05, 0.05, 0.09), 2), (v3(0.11, 0.11, 0.02), 2),
    (v3(0.45, 0.45, 0.0), 3), (v3(0.4, 0.4, 0.0), 2), (v3(0.3, 0.3, 0.1), 2), (v3(0.08, 0.08, 0.04), 2),
];
/// How far the rock of a scanned cliff stands out from its mean, in its own measure, over a square that repeats. Its first row and column
/// follow once more after the last.
struct Relief { size: [usize; 2], out: Vec<f32> }

/// Lays a part of a scan, given in shares of its face, into cells, takes away the shape that it has at large and lets its sides run into each
/// other.
fn relief(root: &str, name: &str, part: [f32; 4]) -> Relief {
    let m = scan::load(root, name, &Affine::NONE);
    let (low, high) = m.bounds();
    let from = low + (high - low) * v3(part[0], 0.0, part[1]);
    let reach = (high - low) * v3(part[2] - part[0], 0.0, part[3] - part[1]);
    let (w, cell) = (256, reach.x() / 255.0);
    let h = (reach.z() / cell) as usize;
    let mut out = vec![-high.y(); w * h];
    for t in m.indices.as_chunks::<3>().0 {
        let [p, q, r] = t.map(|i| ((m.vertices[i as usize].at() - from) / cell).xyz());
        let (ux, uy, vx, vy) = (q[0] - p[0], q[2] - p[2], r[0] - p[0], r[2] - p[2]);
        let area = ux * vy - vx * uy;
        if area == 0.0 { continue }
        let span = |k: usize, most: usize| p[k].min(q[k]).min(r[k]).max(0.0).ceil() as usize..most.min((p[k].max(q[k]).max(r[k]).max(-1.0) + 1.0) as usize);
        for j in span(2, h) {
            for i in span(0, w) {
                let (x, y) = (i as f32 - p[0], j as f32 - p[2]);
                let (b, c) = ((x * vy - vx * y) / area, (ux * y - x * uy) / area);
                if b < 0.0 || c < 0.0 || b + c > 1.0 { continue }
                out[j * w + i] = out[j * w + i].max(-(p[1] + b * (q[1] - p[1]) + c * (r[1] - p[1])) * cell - from.y());
            }
        }
    }
    let (mut shape, mut old) = (out.clone(), out.clone());
    for _ in 0..400 {
        for (row, old) in shape.chunks_exact_mut(w).zip(old.chunks_exact_mut(w)) {
            for i in 1..w - 1 { old[i] = 0.25 * (row[i - 1] + 2.0 * row[i] + row[i + 1]) }
            (old[0], old[w - 1]) = (0.25 * (row[0] + 2.0 * row[0] + row[1]), 0.25 * (row[w - 2] + 2.0 * row[w - 1] + row[w - 1]));
        }
        for (j, row) in shape.chunks_exact_mut(w).enumerate() {
            let [before, here, next] = [j.saturating_sub(1), j, (j + 1).min(h - 1)].map(|j| &old[j * w..][..w]);
            for (k, x) in row.iter_mut().enumerate() { *x = 0.25 * (before[k] + 2.0 * here[k] + next[k]) }
        }
    }
    for (x, mean) in out.iter_mut().zip(shape) { *x -= mean }
    let (seam, rim) = (w / 5, h / 5);
    let (wide, tall) = (w - seam, h - rim);
    let (mut shape, mut square) = (Vec::with_capacity((wide + 1) * (tall + 1)), 0.0);
    for j in 0..tall {
        for i in 0..wide {
            let (s, t) = ((i as f32 / seam as f32).min(1.0), (j as f32 / rim as f32).min(1.0));
            let [up, here] = [(j + tall).min(h - 1), j].map(|j| ramp([out[j * w + (i + wide).min(w - 1)], out[j * w + i]], s));
            let v = ramp([up, here], t);
            shape.push(v);
            square += v * v;
        }
        shape.push(shape[j * (wide + 1)]);
    }
    shape.extend_from_within(..=wide);
    let scale = ((wide * tall) as f32 / square).sqrt();
    // Whatever stands far out breaks off.
    for v in &mut shape { *v = (*v * scale).clamp(-2.5, 1.0) }
    Relief { size: [wide, tall], out: shape }
}

impl Relief {
    /// How far the rock stands out this many widths along and up.
    #[inline]
    fn at(&self, x: W, y: W) -> W {
        let [w, h] = self.size.map(|n| n as f32);
        let rise = y * w / h;
        let (u, v) = ((x - x.floor()) * w, (rise - rise.floor()) * h);
        let (i, j) = (u.int().min(I::all(self.size[0] as i32 - 1)), v.int().min(I::all(self.size[1] as i32 - 1)));
        let row = |from: &[f32]| { let at = j * I::all(self.size[0] as i32 + 1) + i; blend(gather(from, at), gather(&from[1..], at), u - i.float()) };
        blend(row(&self.out), row(&self.out[self.size[0] + 1..]), v - j.float())
    }
}

/// A stack as its surface is drawn.
struct Solid {
    stack: Stack,
    seed: u64,
    low: [f32; 2],
    /// Samples east, north and up, the first two in blocks of eight and four. Nothing of the stack comes near the sides.
    size: [usize; 3],
    /// The outline at each layer of samples.
    outlines: Vec<Side>,
    /// Metres around the wall.
    round: f32,
    caves: Vec<[f32; 9]>,
    noises: [Field; 9],
    /// Columns and gullies, and thin lavas.
    reliefs: &'static [Relief; 2],
    /// How high the rock, then the turf reach over each row of samples from west to east.
    crown: Vec<f32>,
}

impl Solid {
    fn outline(&self, layer: usize) -> &[Side] { let n = self.stack.corners.len(); &self.outlines[layer * n..][..n] }
    /// Where eight samples lie that begin at one and stand so many `apart`.
    #[inline(always)]
    fn row(&self, i: usize, j: usize, apart: usize) -> (W, W) {
        (W::each(|k| self.low[0] + STEP * (i + apart * k) as f32), W::all(self.low[1] + STEP * j as f32))
    }

    /// The height of the top, which joins the brinks all round by the angles that they take up from here.
    fn top(&self, x: W, y: W) -> W {
        let brinks = self.outline(self.size[2] - 1);
        let [near, _, brink] = apart(brinks, x, y);
        let (mut sum, mut all) = (W::ZERO, W::ZERO);
        for eight in brinks.chunks(8) {
            let (mut part, mut whole) = (W::ZERO, W::ZERO);
            for o in eight {
                let (ax, ay, bx, by) = (o.x - x, o.y - y, o.x - x + o.dx, o.y - y + o.dy);
                let (a, b) = ((ax * ax + ay * ay).sqrt(), (bx * bx + by * by).sqrt());
                let half = (ax * by - ay * bx) / (a * b + ax * bx + ay * by);
                part += half * (o.brink / a + (o.brink + o.rise) / b);
                whole += half * (1.0 / a + 1.0 / b);
            }
            (sum, all) = (sum + part, all + whole);
        }
        near.gt(-0.01).pick(brink, sum / all)
    }

    /// Lays rock over the top, and turf wherever that is not too steep.
    fn cover(&self, j: usize) -> Vec<f32> {
        let (mut row, t) = (vec![0.0; 2 * self.size[0]], self.stack.turf);
        let (rock, turf) = row.split_at_mut(self.size[0]);
        for i in (0..rock.len()).step_by(8) {
            let (x, y) = self.row(i, j, 1);
            let top = self.top(x, y);
            let (dx, dy) = (self.top(x + 1.0, y) - self.top(x - 1.0, y), self.top(x, y + 1.0) - self.top(x, y - 1.0));
            let steep = W::each(|k| m32::hypot(dx.lane(k), dy.lane(k))) / 2.0;
            let bare = ((t[0] * x + t[1] * y - t[2]).max(8.0 * (steep - 0.95)) + 1.5 * self.noises[6].at(x, y, W::ZERO)).step(-0.8, 1.0);
            (top - 0.9 + 0.7 * bare + 0.25 * self.reliefs[1].at(x / 17.0, y / 17.0)).store(&mut rock[i..]);
            bare.gt(0.5).pick(W::all(-1e3), top + 0.35 * self.noises[5].at(x, y, W::ZERO) - 2.0 * bare).store(&mut turf[i..]);
        }
        row
    }

    /// Metres that points lie outside the rock and outside the turf, by the sides and hollows near them and how high both reach there.
    #[inline]
    fn measure(&self, sides: &[Side], caves: &[[f32; 9]], tops: [W; 2], x: W, y: W, z: W) -> [W; 2] {
        let (above, green) = (0.8 * (z - tops[0]), 0.8 * (z - tops[1]));
        let clear = above.min(green).gt(2.0);
        if clear.every() { return [above, green] }
        let noise = |salt: usize| self.noises[salt - 1].at(x, y, z);
        let [near, along, _] = apart(sides, x, y);
        let depth = -caves.iter().fold(W::all(f32::MAX), |least, c| least.min(hollow(c, x, y, z)));
        let inside = depth.gt(near);
        let wall = inside.pick(depth, near);
        let mut face = wall;
        let close = wall.abs().lt(5.0) & !clear;
        if close.any() {
            // Waves have rubbed the foot smooth. A hollow goes on along the wall as it goes in.
            let share = 0.4 + (1.0 - 0.4) * z.step(4.0, 13.0);
            let (share, along) = (inside.pick(0.7 * share, share), inside.pick(along - near, along));
            // The lavas are not ruled, and ash between them lies thick in some places only.
            let z = z + 1.2 * noise(1) + 0.4 * noise(2);
            let (mut low, mut high) = (W::all(-ROOT), W::all(self.stack.ledges[0]));
            for ends in self.stack.ledges.windows(2) {
                let over = z.ge(ends[0]);
                (low, high) = (over.pick(W::all(ends[0]), low), over.pick(W::all(ends[1]), high));
            }
            let ash = noise(3).step(-0.2, 0.5);
            let bed = 0.9 * (0.5 - (z - low) / (high - low)) + 0.4 * (1.0 - (z - low).step(0.3, 0.7));
            let slow = (0.8 * noise(4) + (z - self.stack.columns[0] + self.stack.columns[1] * x) / 30.0).step(-0.4, 0.4);
            // The scans go around the wall a whole number of times. Its finest joints are left to `masonry` in engine/shaders/rock.slang.
            let around = |wide: f32| (self.round / wide).round().max(1.0) / self.round * along;
            let (one, two, [flutes, lavas]) = (around(25.0), around(15.0), self.reliefs);
            let columns = 0.25 * flutes.at(one, z / 25.0) + 0.06 * flutes.at(3.0 * one + 0.3, z / 8.3 + 0.2);
            let beds = 0.25 * lavas.at(two, z / 15.0) + 0.05 * lavas.at(3.0 * two + 0.4, z / 5.0 + 0.7);
            // A gully runs down where this is near nothing.
            let gully = noise(5).abs();
            let out = ash * bed - blend(beds, columns, slow) + 1.1 * noise(9) + 1.2 * (1.0 - gully.step(0.0, 0.14));
            face = close.pick(face + share * out, face);
        }
        // Turf lies on the rock no more than two metres deep, and frays at the brink.
        let edge = 0.5 + 0.9 * noise(8);
        [clear.pick(above, smooth(face, above, 0.2)), clear.pick(green, smooth(wall + edge, green, 0.6).max(-1.6 - green))]
    }

    /// Measures a layer of samples, in full only near the surface.
    fn layer(&self, layer: usize, out: &mut [f32]) {
        let (w, z) = (self.size[0], W::all(STEP * layer as f32 - ROOT));
        let measure = |sides: &[Side], caves: &[[f32; 9]], i: usize, j: usize, apart: usize| {
            let tops = [2 * j, 2 * j + 1].map(|row| W::each(|k| self.crown[row * w + (i + apart * k).min(w - 1)]));
            let (x, y) = self.row(i, j, apart);
            let [rock, turf] = self.measure(sides, caves, tops, x, y, z);
            rock.min(turf)
        };
        par::chunks(out, 4 * w, |block, rows| {
            for i in (0..w).step_by(32) {
                // The middles of eight blocks of four by four tell which of them are near.
                let middles = measure(self.outline(layer), &self.caves, i + 2, 4 * block + 2, 4);
                let (mut sides, mut caves) = (vec![], vec![]);
                if middles.abs().le(2.0).any() {
                    // No sample lies farther than 0.71 metres from a middle.
                    let (x, y) = self.row(i + 2, 4 * block + 2, 4);
                    let far = apart(self.outline(layer), x, y)[0].abs() + 1.5;
                    let beside = |s: &Side| s.y.min(s.end) < y.first() + 0.75 && s.y.max(s.end) > y.first() - 0.75;
                    sides.extend(self.outline(layer).iter().filter(|s| beside(s) || s.nearest(x, y).1.sqrt().le(far).any()));
                    caves.extend(self.caves.iter().filter(|c| hollow(c, x, y, z).lt(9.0).any()));
                }
                for at in (i..w.min(i + 32)).step_by(8) {
                    let middle = W::each(|k| middles.lane((at - i + k) / 4));
                    let far = middle.abs().gt(2.0);
                    for (j, row) in rows.chunks_exact_mut(w).enumerate() {
                        let value = if far.every() { middle } else { far.pick(middle, measure(&sides, &caves, at, 4 * block + j, 1)) };
                        value.store(&mut row[at..]);
                    }
                }
            }
        });
    }

    /// Draws the surface through the lattice, a point for each cell that it crosses.
    fn skin(&self) -> Skin {
        let mut body = Skin::default();
        let [w, d, h] = self.size;
        let (mut under, mut over) = (vec![0.0; w * d], vec![0.0; w * d]);
        // The points in the cells under the lower layer and over it.
        let (mut below, mut beside) = (vec![0; w * d], vec![0; w * d]);
        self.layer(0, &mut under);
        for k in 1..h {
            self.layer(k, &mut over);
            for first in (0..(d - 2) * w).step_by(8) {
                let (mut low, mut high) = (W::all(f32::MAX), W::all(f32::MIN));
                for side in [&under, &over] {
                    for after in [0, 1, w, w + 1] { let c = W::load(&side[first + after..]); (low, high) = (low.min(c), high.max(c)) }
                }
                let mut crossed = (low.lt(0.0) & high.ge(0.0)).bits();
                while crossed != 0 {
                    let at = first + crossed.trailing_zeros() as usize;
                    crossed &= crossed - 1;
                    beside[at] = body.points.len() as u32;
                    let cell = v3((at % w) as f32, (at / w) as f32, (k - 1) as f32) + crossing(&under, &over, at, w);
                    body.points.push(v3(self.low[0], self.low[1], -ROOT) + cell * STEP);
                    let (own, risen) = (under[at] < 0.0, k > 1);
                    if risen && (under[at + 1] < 0.0) != own { body.quad([below[at - w], below[at], beside[at], beside[at - w]], own) }
                    if risen && (under[at + w] < 0.0) != own { body.quad([below[at], below[at - 1], beside[at - 1], beside[at]], own) }
                    if (over[at] < 0.0) != own { body.quad([beside[at - w - 1], beside[at - w], beside[at], beside[at - 1]], own) }
                }
            }
            (under, over, below, beside) = (over, under, beside, below);
        }
        body
    }

    /// Shades the surface and scales it into the space of a model.
    fn finish(&self, skin: &Skin, scale: f32) -> Asset {
        const REACHES: [f32; 5] = [0.4, 0.9, 1.8, 3.6, 0.0];
        let mut normals = vec![V::ZERO; skin.points.len()];
        let mut m = mesh::new();
        // Crumbs that hang in the air and voids in the rock stay out.
        let (piece, whole) = skin.pieces();
        let kept: Vec<usize> = (0..piece.len()).filter(|&i| piece[i] == whole).collect();
        let mut place = vec![0; piece.len()];
        for (k, &i) in kept.iter().enumerate() { place[i] = k as u32 }
        for t in skin.triangles.iter().map(|t| t.map(|i| i as usize)).filter(|t| piece[t[0]] == whole) {
            let [a, b, c] = t.map(|i| skin.points[i]);
            for i in t { normals[i] += (b - a).cross(c - a) }
            m.indices.extend(t.map(|i| place[i]));
        }
        let nearest = |x: f32, low: f32, axis: usize| ((x - low) / STEP + 0.5).clamp(0.0, (self.size[axis] - 1) as f32) as usize;
        m.vertices = par::map(kept.len().div_ceil(2048), |part| {
            let part: Vec<_> = kept[2048 * part..].iter().take(2048).map(|&i| (skin.points[i], normals[i].normalize_or(V::Z))).collect();
            // Places near a point, of which those in a layer are measured together.
            let place = |q: usize| part[q % part.len()].0 + part[q % part.len()].1 * REACHES[q / part.len()];
            let mut order: Vec<u64> = (0..5 * part.len()).map(|q| (nearest(place(q).z(), -ROOT, 2) as u64) << 32 | q as u64).collect();
            order.sort_unstable();
            let mut out = vec![[0.0; 2]; order.len()];
            for eight in order.chunk_by(|a, b| a >> 32 == b >> 32).flat_map(|layer| layer.chunks(8)) {
                let mut p = [[0.0; 8]; 5];
                for k in 0..8 {
                    let [x, y, z] = place(eight[k.min(eight.len() - 1)] as u32 as usize).xyz();
                    let at = 2 * nearest(y, self.low[1], 1) * self.size[0] + nearest(x, self.low[0], 0);
                    for (p, x) in p.iter_mut().zip([x, y, z, self.crown[at], self.crown[at + self.size[0]]]) { p[k] = x }
                }
                let [x, y, z, rock, turf] = p.map(W::of);
                let [rock, turf] = self.measure(self.outline((eight[0] >> 32) as usize), &self.caves, [rock, turf], x, y, z);
                for (k, &q) in eight.iter().enumerate() { out[q as u32 as usize] = [rock.lane(k), turf.lane(k)] }
            }
            part.iter().enumerate().map(|(i, &(point, normal))| {
                let near: [[f32; 2]; 5] = std::array::from_fn(|k| out[k * part.len() + i]);
                // How much of the sky the rock around it takes.
                let light = (0..4).fold(1.0, |light, k| light - 0.17 * (1.0 - (near[k][0].min(near[k][1]) / REACHES[k]).clamp(-0.5, 1.0)));
                let noise = |salt: u64, scale: f32| dice::noise(self.seed ^ salt, point * scale, 2);
                // Grass takes the ledges that the spray spares.
                let ledge = normal.z() > 0.8 && point.z() > 18.0 && noise(11, 0.12) > 0.1;
                let part = if near[4][1] < near[4][0] || ledge { MOSS } else if point.z() < 8.0 + 3.0 * noise(10, 0.2) { DARK } else { STONE };
                mesh::vertex(point * scale, normal, part, light.clamp(0.15, 1.0), 0.0)
            }).collect::<Vec<_>>()
        }).concat();
        settle(&mut m);
        Asset { mesh: m, colours: [[0.10, 0.10, 0.10], [0.23, 0.22, 0.20], [0.13, 0.20, 0.06]], flags: 0, radius: 0.0 }
    }
}

/// Where the surface crosses a cell, on the mean over its sides. A corner's bits tell its place.
fn crossing(under: &[f32], over: &[f32], at: usize, w: usize) -> V {
    let place = |k: usize| v3((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32);
    let c = [under[at], under[at + 1], under[at + w], under[at + w + 1], over[at], over[at + 1], over[at + w], over[at + w + 1]];
    let (mut sum, mut count) = (V::ZERO, 0.0);
    for along in [1, 2, 4] {
        for k in (0..8).filter(|k| k & along == 0 && (c[*k] < 0.0) != (c[k | along] < 0.0)) {
            sum += place(k).lerp(place(k | along), c[k] / (c[k] - c[k | along]));
            count += 1.0;
        }
    }
    sum / count
}

#[derive(Default)]
struct Skin { points: Vec<V>, triangles: Vec<[u32; 3]> }

impl Skin {
    /// Two triangles against the clock from outside, or with it.
    fn quad(&mut self, [p, q, r, s]: [u32; 4], outward: bool) {
        let (a, b) = if outward { (q, s) } else { (s, q) };
        let across = |i: u32, j: u32| self.points[i as usize].distance_squared(self.points[j as usize]);
        self.triangles.extend(if across(p, r) < across(a, b) { [[p, a, r], [p, r, b]] } else { [[p, a, b], [a, r, b]] });
    }

    /// The piece that each point belongs to, by its lowest point, and the greatest.
    fn pieces(&self) -> (Vec<u32>, u32) {
        let mut of: Vec<u32> = (0..self.points.len() as u32).collect();
        for &[first, second, third] in &self.triangles {
            for next in [second, third] {
                let [a, b] = [first, next].map(|mut i| { while of[i as usize] != i { i = of[i as usize] } i });
                for i in [a.max(b), first, next] { of[i as usize] = a.min(b) }
            }
        }
        let mut counts = vec![0; of.len()];
        for k in 0..of.len() { of[k] = of[of[k] as usize]; counts[of[k] as usize] += 1 }
        let most = (0..of.len()).max_by_key(|&k| counts[k]).unwrap();
        (of, most as u32)
    }
}

pub fn sea_stack(root: &str, mut r: Rng, variant: usize) -> Asset {
    static RELIEFS: OnceLock<[Relief; 2]> = OnceLock::new();
    let reliefs = RELIEFS.get_or_init(|| [relief(root, "coastal_cliff_02", [0.08, 0.14, 0.92, 0.78]), relief(root, "rock_face_01", [0.12, 0.1, 0.85, 0.8])]);
    let mut stack = stack(variant, &mut r);
    stack.ledges.push(stack.ledges[stack.ledges.len() - 1] + 15.0);
    let seed = r.next() >> 32;
    let reach = |k: usize| stack.corners.iter().flat_map(move |c| [c[k], c[k + 2], c[k + 4]]);
    let high = stack.corners.iter().fold(0.0f32, |high, c| high.max(c[6]));
    // The relief reaches past the outline.
    let low = [0, 1].map(|k| reach(k).fold(0.0, f32::min) - 3.0);
    let [w, d] = [0, 1].map(|k| ((reach(k).fold(0.0, f32::max) - (low[k] + 3.0) + 6.0) / STEP) as usize);
    let size = [w.next_multiple_of(8), (d + 1).next_multiple_of(4), ((high + ROOT + 4.0) / STEP) as usize];
    let (mut outlines, mut round) = (Vec::with_capacity(size[2] * stack.corners.len()), 0.0);
    for k in 0..size[2] { round = stack.outline(STEP * k as f32 - ROOT, &mut outlines) }
    let caves = stack.caves.iter().map(|&[x, y, z, a, b, c, turn, square]| {
        let (sin, cos) = m32::sin_cos(turn);
        [x, y, z, a, b, c, cos, sin, square]
    }).collect();
    // Light is sought up to four metres away.
    let from = v3(low[0], low[1], -ROOT) - V::splat(4.0);
    let to = from + v3(size[0] as f32, size[1] as f32, size[2] as f32) * STEP + V::splat(8.0);
    let noises = std::array::from_fn(|k| Field::new(seed ^ (k as u64 + 1), NOISES[k], from, to));
    let mut s = Solid { stack, seed, low, size, outlines, round, caves, noises, reliefs, crown: vec![] };
    s.crown = par::map(size[1], |j| s.cover(j)).concat();
    s.finish(&s.skin(), 1.0 / STACK_HEIGHTS[variant])
}
