//! Pictures of a tree from all round, which stand for its mesh once a texel of them is no wider than a pixel. Their mip levels average what
//! the mesh shows, so a tree keeps its colours at any distance.
use super::mesh::{Asset, Part, Vertex};
use crate::catalog::{layout::*, math::m32, rng::{mix, unit}, simd::*};
use std::{arch::x86_64::*, array::from_fn, f32::consts::TAU, mem};

/// Samples along each axis of a texel.
const FINE: usize = 4;
/// Texels of air kept round a picture.
const MARGIN: f32 = 2.0;
const WIDE: usize = VIEW_WIDE as usize;
const HIGH: usize = VIEW_HIGH as usize;
const SIDE: usize = VIEW_SIDE as usize;
const LEVELS: usize = VIEW_LEVELS as usize;
const TURNS: usize = VIEW_TURNS as usize;
const RINGS: usize = VIEW_RINGS as usize;
const MIPS: usize = SIDE.ilog2() as usize + 1;
const OFFSETS: [usize; MIPS + 1] = {
    let mut out = [0; MIPS + 1];
    let mut level = 0;
    while level < MIPS {
        out[level + 1] = out[level] + 2 * (SIDE >> level).div_ceil(4).pow(2);
        level += 1;
    }
    out
};
pub const WORDS: usize = VIEW_LAYERS as usize * OFFSETS[MIPS];
/// Samples to a picture. They lie in strips eight samples wide, each a run of rows. The odd length keeps the strips out of each other's way in
/// the cache.
const WIDTH: usize = WIDE * FINE;
const HEIGHT: usize = HIGH * FINE;
const STRIPS: usize = WIDTH / 8;
const STRIDE: usize = HEIGHT + 24;
/// Rows that are cleared together.
const BLOCK: usize = 8;
/// Triangles that are placed in one go, and batches of them that are sorted as one.
const BATCH: usize = 8;
const BUNDLE: usize = 12;
const AIR: f32 = f32::NEG_INFINITY;
const LANES: I = I::of([0, 1, 2, 3, 4, 5, 6, 7]);
const STEPS: W = W::of([0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5]);

/// How high above the horizon a ring of views stands.
fn rise(ring: usize) -> f32 { VIEW_RISE * m32::pow(ring as f32 / (RINGS - 1) as f32, 1.5) }

/// Brings something into the cache that is read soon.
#[inline(always)]
fn prefetch<T>(what: &T) {
    for line in 0..size_of::<T>().div_ceil(64) { unsafe { _mm_prefetch::<_MM_HINT_T0>((&raw const *what).cast::<i8>().wrapping_add(64 * line)) } }
}

/// The corners of each triangle, and of each corner its normal and light. A minus sign on the light marks wood.
struct Looks<'a> { triangles: &'a [[u32; 3]], corners: Vec<V> }

/// Eight triangles: the places of their corners, their numbers in the mesh, and the marks of their corners where a cutout trims them.
struct Batch { corners: [[W; 3]; 3], index: [i32; BATCH], marks: [u32; BATCH] }

/// The triangles of one layer, the snow or all else, and the centre and half the size of the box round each bundle of batches.
struct Layer { batches: Vec<Batch>, boxes: Vec<(V, V)> }
impl Layer {
    fn new(asset: &Asset, middle: f32, snow: bool) -> Self {
        let mut triangles = asset.mesh.indices.as_chunks::<3>().0.iter().enumerate().filter_map(|(index, t)| {
            let corners = t.map(|i| &asset.mesh.vertices[i as usize]);
            if (corners[0].part() == Part::Rock) != snow { return None }
            let cut = corners[0].cutout(asset.flags) && !snow;
            let mark = if cut { corners.iter().rev().fold(1, |mark, v| mark << 2 | v.uv & 3) } else { 0 };
            Some((index as i32, mark, corners.map(|v| v.at() - V::Z * middle)))
        }).fuse();
        let batches: Vec<Batch> = std::iter::from_fn(|| {
            // The last batch is filled up with points, which cover nothing.
            let own: [_; BATCH] = from_fn(|_| triangles.next());
            own[0].is_some().then(|| own.map(|t| t.unwrap_or_default())).map(|own| Batch {
                corners: from_fn(|k| from_fn(|axis| W::each(|i| own[i].2[k].lane(axis)))), index: own.map(|t| t.0), marks: own.map(|t| t.1),
            })
        }).collect();
        let boxes = batches.chunks(BUNDLE).map(|own| {
            let all = |axis: usize| own.iter().flat_map(move |b| b.corners.iter().map(move |c| c[axis]));
            let low = V::from([0, 1, 2].map(|axis| all(axis).fold(W::all(f32::MAX), W::min).least()));
            let high = V::from([0, 1, 2].map(|axis| all(axis).fold(W::all(f32::MIN), W::max).most()));
            ((low + high) * 0.5, (high - low) * 0.5)
        }).collect();
        Self { batches, boxes }
    }
}

/// The way that a picture looks, and how it lays the mesh out on its samples.
struct Eye { right: V, up: V, toward: V, scale: f32 }

/// The nearest triangles at eight samples of a row, and how near they are, or minus infinity in the air.
#[derive(Clone, Copy)] #[repr(align(64))]
struct Row { near: W, index: I }

/// The nearest surfaces of a picture.
struct Hits {
    rows: Vec<Row>,
    /// What the last two corners of its triangle weigh at each sample.
    weights: Vec<[W; 2]>,
    /// Which blocks of rows have any.
    used: Vec<bool>,
}
impl Hits {
    fn new() -> Self {
        let air = Row { near: W::all(AIR), index: I::ZERO };
        Self { rows: vec![air; STRIPS * STRIDE], weights: vec![[W::ZERO; 2]; STRIPS * STRIDE], used: vec![false; STRIPS * STRIDE / BLOCK] }
    }

    /// Draws a layer over an empty picture, from the front so that less is drawn over. The result does not depend on the order: the nearest
    /// surface wins, and of equals the first in the mesh.
    fn draw(&mut self, layer: &Layer, eye: &Eye) {
        for (used, rows) in self.used.iter_mut().zip(self.rows.chunks_mut(BLOCK)) { if mem::take(used) { for row in rows { row.near = W::all(AIR) } } }
        let near = layer.boxes.iter().map(|(centre, half)| centre.dot(eye.toward) + half.dot(eye.toward.abs()));
        let mut order: Vec<_> = near.zip(layer.batches.chunks(BUNDLE)).collect();
        order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let batches = || order.iter().flat_map(|o| o.1);
        let mut later = batches().skip(BUNDLE);
        for batch in batches() { later.next().inspect(|b| prefetch(*b)); self.batch(batch, eye) }
    }

    fn batch(&mut self, b: &Batch, eye: &Eye) {
        let ([rx, ry, _], [ux, uy, uz], [tx, ty, tz]) = (eye.right.xyz(), eye.up.xyz(), eye.toward.xyz());
        let place = |[x, y, z]: [W; 3]| (0.5 * WIDTH as f32 + eye.scale * (x * rx + y * ry),
            0.5 * HEIGHT as f32 - eye.scale * (x * ux + y * uy + z * uz), x * tx + y * ty + z * tz);
        let ((ax, ay, az), (bx, by, bz), (cx, cy, cz)) = (place(b.corners[0]), place(b.corners[1]), place(b.corners[2]));
        let (abx, aby, abz, acx, acy, acz) = (bx - ax, by - ay, bz - az, cx - ax, cy - ay, cz - az);
        let area = abx * acy - aby * acx;
        // Rounding moves an edge by less than a hundredth of a sample.
        let first = |a: W, b: W, c: W| (a.min(b).min(c) - 0.51).ceil().atleast(0.0);
        let end = |a: W, b: W, c: W, size: usize| (a.max(b).max(c) + 0.51).floor().atmost(size as f32);
        let (left, top, right, bottom) = (first(ax, bx, cx), first(ay, by, cy), end(ax, bx, cx, WIDTH), end(ay, by, cy, HEIGHT));
        let shown = area.abs().ge(1e-9) & left.lt(right) & top.lt(bottom);
        if !shown.any() { return }

        // Along X and Y the weights of a triangle's last two corners, and how near it is, rise by about these steps. What a sample says differs
        // by less than `fuzz`, and `depth_fuzz`.
        let each = 1.0 / area;
        let (vx, vy, wx, wy) = (acy * each, -acx * each, -aby * each, abx * each);
        let (steep, climb) = (vx * abz + wx * acz, vy * abz + wy * acz);
        let fuzz = 1e-5 + 4e-7 * (right - left + (bottom - top) + 2.0) * (vx.abs() + vy.abs() + wx.abs() + wy.abs());
        let depth_fuzz = 1e-6 + fuzz * (abz.abs() + acz.abs()) + 1e-3 * (steep.abs() + climb.abs());
        let base = az + depth_fuzz - steep * (ax - 0.5) - climb * (ay - 0.5);
        // The first and the last sample that each edge leaves of the top row, and how far they move from one row to the next.
        let edges = [(vx, vy, fuzz), (wx, wy, fuzz), (-vx - wx, -vy - wy, 1.0 + fuzz)].map(|(x, y, more)| {
            let (falls, each, none) = (x.lt(0.0), 1.0 / x.abs(), W::all(f32::INFINITY));
            let (slope, more) = (y * each, (more + y * (top + 0.5 - ay)) * each);
            (falls.pick(-none, ax - 0.01 - more), falls.pick(W::ZERO, -slope), falls.pick(ax - 0.99 + more, none), falls.pick(slope, W::ZERO))
        });
        let tall = shown.pick(bottom - top, W::ZERO);
        let [px, pz, abx, aby, abz, acx, acy, acz, area, steeps] = [ax, az, abx, aby, abz, acx, acy, acz, area, steep].map(W::array);
        for row in 0..tall.most() as usize {
            // The samples of this row that lie within all three edges.
            let (row, line) = (W::all(row as f32), top + row as f32);
            let (mut from, mut to) = (left, right - 1.0);
            for &(first, first_moves, last, last_moves) in &edges {
                from = row.fma(first_moves, first).max(from);
                to = row.fma(last_moves, last).min(to);
            }
            let [mut first, last] = [from.atmost(WIDTH as f32), to].map(|x| unsafe { I(_mm256_cvtps_epi32(x.0)) });
            let mut hit = tall.gt(row) & !first.gt(last);
            let (y, base) = ((line + 0.5 - ay).array(), line.fma(climb, base));
            while hit.any() {
                // Eight samples of each triangle.
                let strip = first & I::all(!7);
                let ats = (strip * I::all(STRIDE as i32 / 8) + line.int()).array();
                let (firsts, lasts) = ((first - strip).array(), (last - strip).array());
                let (strips, bases) = (strip.float().array(), strip.float().fma(steep, base).array());
                let mut bits = hit.bits();
                first = strip + I::all(8);
                hit = hit & !first.gt(last);
                while bits != 0 {
                    let i = bits.trailing_zeros() as usize & 7;
                    bits &= bits - 1;
                    let at = ats[i] as usize;
                    let row = &mut self.rows[at];
                    let within = !I::all(firsts[i]).gt(LANES) & !LANES.gt(I::all(lasts[i]));
                    if !(within & LANES.float().fma(W::all(steeps[i]), W::all(bases[i])).ge(row.near)).any() { continue }

                    let (x, y, number) = (STEPS + strips[i] - px[i], y[i], I::all(b.index[i]));
                    let u = (x * acy[i] - y * acx[i]) / area[i];
                    let v = (abx[i] * y - aby[i] * x) / area[i];
                    let near = pz[i] + u * abz[i] + v * acz[i];
                    let mut seen = u.ge(0.0) & v.ge(0.0) & (u + v).le(1.0) & (near.gt(row.near) | near.is(row.near) & row.index.gt(number));
                    if b.marks[i] != 0 && seen.any() {
                        // A draw for each sample.
                        let first = (b.index[i] as u64 / 2) << 32 | (at % STRIDE * WIDTH + at / STRIDE * 8) as u64;
                        seen = seen & cover(b.marks[i], u, v).gt(W::each(|k| unit(mix(first + k as u64))));
                    }
                    if !seen.any() { continue }
                    *row = Row { near: seen.pick(near, row.near), index: seen.choose(number, row.index) };
                    let weights = &mut self.weights[at];
                    *weights = [seen.pick(u, weights[0]), seen.pick(v, weights[1])];
                    self.used[at / BLOCK] = true;
                }
            }
        }
    }
}

/// `sprigCover` of the shaders at a point of a kite, whose corners are its foot, left, right and tip.
#[inline(always)]
fn cover(marks: u32, u: W, v: W) -> W {
    let w = 1.0 - u - v;
    let blend = |codes: [f32; 4]| { let [a, b, c] = [0, 2, 4].map(|shift| codes[(marks >> shift & 3) as usize]); a * w + b * u + c * v };
    let (across, along) = (blend([0.0, -1.0, 1.0, 0.0]).abs(), blend([0.0, 0.36, 0.36, 1.0]));
    let margin = across / (along / 0.36).min((1.0 - along) / 0.64).atleast(0.02);
    let rank = 6.5 * along - 2.2 * across;
    let shoots = 1.0 - (rank - rank.floor() - 0.5).abs().step(0.18, 0.42);
    let shown = (1.0 - across.step(0.10, 0.26)).max(shoots * (1.0 - 0.5 * margin * margin));
    margin.gt(1.0).pick(W::ZERO, shown)
}

/// What the samples of a texel add up to.
#[derive(Clone, Copy, Default)]
struct Sum {
    /// Samples covered, their depth, and those that show snow with the loads at which it falls.
    seen: V,
    /// In the frame of the view.
    normal: V,
    /// Samples below snow, their light, wood coverage and squared light.
    base: V,
}
impl Sum {
    #[inline(always)]
    fn add(&mut self, s: Sum) { self.seen += s.seen; self.normal += s.normal; self.base += s.base }

    /// The eight channels. What this texel has nothing of comes from the one that covers it a level up. Depth is a share of the reach that a
    /// picture allows for.
    #[inline(always)]
    fn channels(&self, samples: f32, span: f32, above: W) -> W {
        let ([seen, depth, snow, turn], [base, light, wood, squares]) = (self.seen.array(), self.base.array());
        if seen == 0.0 { return above * W::of([0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0]) }
        let n = self.normal.with_z(self.normal.z().max(0.0)).normalize_or_zero() * 0.5 + V::splat(0.5);
        let mut light = light / base.max(1.0);
        if samples > (FINE * FINE) as f32 && above.lane(0) > 0.0 && base > 1.0 {
            // Restore only the contrast that the covered samples lost to averaging.
            let variance = (squares / base - light * light).max(0.0);
            let detail = light - above.lane(6);
            light = (light + 0.32 * detail * variance / (variance + detail * detail + 0.0025)).clamp(0.0, 1.0);
        }
        let counts = W::of([samples, seen, 1.0, 1.0, seen, snow, base.min(1.0), base]);
        counts.gt(0.0).pick(W::of([seen, seen * 0.5 + 0.5 * depth / span, n.x(), n.y(), snow, turn, light, wood]) / counts, above)
    }
}

/// Swaps rows and columns of both halves, each four by four.
#[inline(always)]
fn turn([a, b, c, d]: [W; 4]) -> [W; 4] {
    unsafe {
        let halves = |ab, cd| [W(_mm256_shuffle_ps::<0x44>(ab, cd)), W(_mm256_shuffle_ps::<0xee>(ab, cd))];
        let [x, y] = halves(_mm256_unpacklo_ps(a.0, b.0), _mm256_unpacklo_ps(c.0, d.0));
        let [z, w] = halves(_mm256_unpackhi_ps(a.0, b.0), _mm256_unpackhi_ps(c.0, d.0));
        [x, y, z, w]
    }
}

/// The normals and light of the surfaces that eight samples hit, and which are wood.
#[inline(always)]
fn blend(looks: &Looks, hits: &Hits, row: usize) -> ([W; 4], W) {
    let ([u, v], own) = (hits.weights[row], hits.rows[row].index.array().map(|i| looks.triangles[i as usize]));
    let corner = |k: usize| turn(from_fn(|i| unsafe { mem::transmute::<[V; 2], W>([own[i], own[i + 4]].map(|t| looks.corners[t[k] as usize])) }));
    let (mut a, mut b, mut c, w) = (corner(0), corner(1), corner(2), 1.0 - u - v);
    let wood = M(a[3].0).pick(W::all(1.0), W::ZERO);
    for corner in [&mut a, &mut b, &mut c] { corner[3] = corner[3].abs() }
    (from_fn(|k| w * a[k] + u * b[k] + v * c[k]), wood)
}

/// Adds up the samples of each texel.
fn gather(looks: &Looks, base: &Hits, snow: &Hits, eye: &Eye, sums: &mut Vec<Sum>) {
    sums.clear();
    for (line, strip) in (0..HIGH).flat_map(|line| (0..STRIPS).map(move |strip| (line, strip))) {
        // The sums of two texels side by side.
        let mut pair = [W::ZERO; 3];
        let first = strip * STRIDE + line * FINE;
        if base.used[first / BLOCK] || snow.used[first / BLOCK] {
            for row in base.rows.iter().skip(first + 3 * STRIDE).take(FINE) { for i in row.index.array() { prefetch(&looks.triangles[i as usize]) } }
            for row in base.rows.iter().skip(first + 2 * STRIDE).take(FINE) { for i in row.index.array() { prefetch(&looks.corners[looks.triangles[i as usize][0] as usize]) } }
            for row in first..first + FINE {
                let (under, over) = (base.rows[row].near, snow.rows[row].near);
                let (dark, white) = (under.gt(AIR), over.gt(under));
                let hit = dark | white;
                if !hit.any() { continue }
                let (below, wood) = blend(looks, base, row);
                let mut top = below;
                if white.any() { let over = blend(looks, snow, row).0; top = from_fn(|k| white.pick(over[k], below[k])) }
                let [x, y, z] = [eye.right, eye.up, eye.toward].map(|axis| axis.x() * top[0] + axis.y() * top[1] + axis.z() * top[2]);
                let each = 1.0 / (x * x + y * y + z * z).sqrt();
                let sound = each.gt(0.0) & each.lt(f32::INFINITY);
                // A surface shows the side that faces the view.
                let each = (z.lt(0.0) & !white).pick(-each, each);
                let normal = [sound.pick(x * each, W::ZERO), sound.pick(y * each, W::ZERO), sound.pick(z * each, W::all(1.0)), W::ZERO];
                let (one, light) = (W::all(1.0), below[3]);
                let seen = [one, white.pick(over, under), white.pick(one, W::ZERO), white.pick(top[3], W::ZERO)];
                for (sum, (own, all)) in pair.iter_mut().zip([(hit, seen), (hit, normal), (dark, [one, light, wood, light * light])]) {
                    for sample in turn(all.map(|x| own.pick(x, W::ZERO))) { *sum = *sum + sample }
                }
            }
        }
        let [seen, normal, base] = pair.map(|sum| unsafe { mem::transmute::<W, [V; 2]>(sum) });
        sums.extend([0, 1].map(|k| Sum { seen: seen[k], normal: normal[k], base: base[k] }));
    }
}

/// The pictures of an asset as layers of block pairs, and the width of a texel in its heights.
pub fn bake(asset: &Asset) -> (Vec<u64>, f32) {
    let vertices = &asset.mesh.vertices;
    let (low, high) = asset.mesh.bounds();
    let reach = vertices.iter().fold(0.0, |most: f32, v| most.max(v.at().xy().length_squared())).sqrt();
    let tall = (0..RINGS).map(rise).fold(0.0, |most: f32, rise| most.max((high.z() - low.z()) * m32::cos(rise) + 2.0 * reach * m32::sin(rise)));
    let texel = (2.0 * reach / (WIDE as f32 - 2.0 * MARGIN)).max(tall / (HIGH as f32 - 2.0 * MARGIN));
    let look = |v: &Vertex| v.normal().extend(if v.cutout(asset.flags) { v.light() } else { -v.light() });
    let looks = Looks { triangles: asset.mesh.indices.as_chunks().0, corners: vertices.iter().map(look).collect() };

    let mut layers = vec![0; WORDS];
    let columns = SIDE / WIDE;
    let cells = columns * (SIDE / HIGH);

    let [bare, white] = [false, true].map(|snow| Layer::new(asset, 0.5 * (low.z() + high.z()), snow));
    let (mut base, mut snow) = (Hits::new(), Hits::new());
    let mut sums: [Vec<Sum>; LEVELS] = Default::default();
    for view in 0..RINGS * TURNS {
        let (sin, cos) = m32::sin_cos(TAU * (view % TURNS) as f32 / TURNS as f32);
        let (climb, out) = m32::sin_cos(rise(view / TURNS));
        let (toward, right) = (v3(cos * out, sin * out, climb), v3(-sin, cos, 0.0));
        let eye = Eye { right, up: toward.cross(right), toward, scale: FINE as f32 / texel };
        base.draw(&bare, &eye);
        snow.draw(&white, &eye);
        gather(&looks, &base, &snow, &eye, &mut sums[0]);
        for level in 1..LEVELS {
            let (fine, coarse) = sums.split_at_mut(level);
            let (w, h) = (WIDE >> level, HIGH >> level);
            coarse[0].clear();
            coarse[0].extend((0..w * h).map(|i| {
                let first = 2 * (i / w) * (2 * w) + 2 * (i % w);
                let mut sum = Sum::default();
                for at in [first, first + 1, first + 2 * w, first + 2 * w + 1] { sum.add(fine[level - 1][at]) }
                sum
            }));
        }
        let mut above = vec![W::of([0.0, 0.5, 0.5, 0.5, 0.0, 0.5, 0.5, 0.0])];
        for level in (0..LEVELS).rev() {
            let (w, h) = (WIDE >> level, HIGH >> level);
            let samples = ((FINE * FINE) << (2 * level)) as f32;
            let coarser = |i: usize| if above.len() == 1 { above[0] } else { above[i / w / 2 * (w / 2) + i % w / 2] };
            let texels: Vec<W> = sums[level].iter().enumerate().map(|(i, sum)| sum.channels(samples, texel * HIGH as f32 * 0.5, coarser(i))).collect();
            let row = (SIDE >> level) / 4;
            let layer = view / cells * OFFSETS[MIPS];
            let (left, top) = (view % columns * w / 4, view % cells / columns * h / 4);
            for (y, x) in (0..h / 4).flat_map(|y| (0..w / 4).map(move |x| (y, x))) {
                let own = blocks(&texels[4 * y * w + 4 * x..], w);
                let at = layer + OFFSETS[level] + 2 * ((top + y) * row + left + x);
                layers[at..at + 2].copy_from_slice(&own[..2]);
                let snow_at = 2 * OFFSETS[MIPS] + at;
                layers[snow_at..snow_at + 2].copy_from_slice(&own[4..6]);
                if level > 0 {
                    // Two views share a cell. Normals on its left, light and wood on its right.
                    let col = view / 2 % columns * w / 2 + x;
                    let line = (view / (2 * columns) * 2 + view % 2) * h / 4 + y;
                    let start = 4 * OFFSETS[MIPS] + OFFSETS[level - 1] + 2 * (line * 2 * row + col);
                    layers[start..][..2].copy_from_slice(&own[2..4]);
                    layers[start + w / 2..][..2].copy_from_slice(&own[6..]);
                }
            }
            above = texels;
        }
    }
    (compact(&layers), texel)
}

// Empty space round the crown repeats flat blocks. Their run starts with an impossible pair of endpoints.
const RUN: u64 = 0xff00;

fn compact(layers: &[u64]) -> Vec<u64> {
    let mut out = Vec::new();
    for run in layers.as_chunks::<2>().0.chunk_by(|a, b| a == b) {
        let [a, b] = run[0];
        if a | b <= 0xffff {
            out.push(RUN | (a & 255) << 16 | (b & 255) << 24 | (run.len() as u64) << 32);
        } else {
            out.extend_from_slice(run.as_flattened());
        }
    }
    out
}

pub fn expand(mut packed: &[u64]) -> Vec<u64> {
    let mut out = Vec::with_capacity(WORDS);
    while let Some(&code) = packed.first() {
        if code & 0xffff == RUN {
            let pair = [16, 24].map(|shift| (code >> shift & 255) * 257);
            out.extend(std::iter::repeat_n(pair, (code >> 32) as usize).flatten());
            packed = &packed[1..];
        } else {
            out.extend_from_slice(&packed[..2]);
            packed = &packed[2..];
        }
    }
    assert_eq!(out.len(), WORDS);
    out
}

/// Four by four texels as a block for each channel: eight levels between the least and the most of them, in eight bytes.
#[inline(always)]
fn blocks(texels: &[W], stride: usize) -> [u64; 8] {
    let own: [W; 16] = std::array::from_fn(|i| texels[i / 4 * stride + i % 4]);
    let end = |x: W| (255.0 * x.atmost(1.0).atleast(0.0)).round();
    let low = end(own.iter().fold(W::all(1.0), |low, &x| low.min(x)));
    let high = end(own.iter().fold(W::ZERO, |high, &x| high.max(x)));
    let varied = high.gt(low);
    // The ends come first in the code of a level, then the steps from high to low. A float holds eight codes of three bits.
    let [first, last] = [&own[..8], &own[8..]].map(|half| varied.pick(half.iter().rev().fold(W::ZERO, |codes, &x| {
        let step = (7.0 * (high - 255.0 * x) / (high - low)).round();
        codes * 8.0 + step.ge(7.0).pick(W::all(1.0), step.le(0.0).pick(W::ZERO, step + 1.0))
    }), W::ZERO).int().array());
    let [low, high] = [low, high].map(|x| x.int().array());
    std::array::from_fn(|k| high[k] as u64 | (low[k] as u64) << 8 | (first[k] as u64) << 16 | (last[k] as u64) << 40)
}
