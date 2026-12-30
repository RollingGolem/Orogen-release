//! Cuts triangles into clusters of up to 64 vertices and 124 triangles, along the splits that leave the least area on either side.
use super::*;
use std::arch::x86_64::*;

const VERTICES: usize = 64;
const TRIANGLES: usize = 124;
/// A split leaves so many triangles on either side, where it can.
const LEAST: usize = TRIANGLES / 3;
/// So many triangles always have few enough vertices.
const SURE: usize = VERTICES / 3;
/// How many triangles the search for a split takes at a time.
const BLOCK: usize = 16;

/// A box: its least corner in lanes 0 to 2, and the negative of its greatest in 4 to 6. The lesser of two boxes holds both.
type Bounds = W;

/// Half the surface of a box.
#[inline(always)]
fn area(b: Bounds) -> f32 {
    unsafe {
        let size = V(_mm_add_ps(_mm256_castps256_ps128(b.0), _mm256_extractf128_ps::<1>(b.0)));
        size.dot(V(_mm_permute_ps::<0b11_00_10_01>(size.0)))
    }
}

/// The box round nothing.
const NOTHING: Bounds = W::of([f32::MAX; 8]);

/// The triangles in `at..at + count` of each order.
struct Node { at: usize, count: usize }

impl Node {
    /// How many triangles may go to the left.
    #[inline(always)]
    fn splits(&self) -> RangeInclusive<usize> {
        let least = if self.count <= TRIANGLES { SURE } else { LEAST };
        least..=if self.count >= 2 * least { self.count - least } else { self.count - 1 }
    }
    #[inline(always)]
    fn cost(&self, left: f32, split: usize, right: f32) -> f32 { left * split as f32 + right * (self.count - split) as f32 }
}

/// Sorts by the bits from 34 on, and keeps the order of the others.
fn radix<const PASSES: usize, const DIGITS: usize>(keys: &mut Table<u64>, spare: &mut Table<u64>) {
    let digit = |key: u64, pass: usize| (key >> (34 + DIGITS.trailing_zeros() as usize * pass)) as usize % DIGITS;
    let mut starts = [[0u32; DIGITS]; PASSES];
    for &key in keys.iter() { for pass in 0..PASSES { starts[pass][digit(key, pass)] += 1 } }
    for (pass, starts) in starts.iter_mut().enumerate() {
        if starts[digit(keys[0u32], pass)] as usize == keys.len() { continue }
        let mut sum = 0;
        for s in starts.iter_mut() { (*s, sum) = (sum, sum + *s) }
        for &key in keys.iter() {
            let slot = &mut starts[digit(key, pass)];
            spare[*slot] = key;
            *slot += 1;
        }
        std::mem::swap(keys, spare);
    }
}

pub struct Splitter<'a> {
    mesh: &'a Mesh,
    boxes: Table<Bounds>,
    /// The triangles from the least centre to the greatest, along each axis.
    orders: [Table<u32>; 3],
    keys: [Table<u64>; 4],
    /// The box and the area of all before each block, and of all from it on, along each axis.
    before: [Table<(Bounds, f32)>; 3],
    after: [Table<(Bounds, f32)>; 3],
    /// Which triangles go to the right of a split, and room for them.
    beyond: Table<bool>,
    moved: Table<u32>,
    /// How many triangles each cluster has.
    leaves: Vec<usize>,
    /// The last count of vertices that met each.
    met: Table<u32>,
    counts: u32,
}

impl<'a> Splitter<'a> {
    pub fn new(mesh: &'a Mesh) -> Self {
        fn none<T: Default>() -> T { T::default() }
        Splitter {
            mesh, boxes: none(), orders: none(), keys: none(), before: none(), after: none(), beyond: none(), moved: none(), leaves: none(),
            met: Table::new(mesh.vertices.len()), counts: 0,
        }
    }

    /// Adds the clusters of a surface to a level.
    pub fn split(&mut self, indices: &[u32], refined: i32, lod: Lod, out: &mut Level) {
        let triangles = indices.as_chunks().0;
        let count = triangles.len();
        if count == 0 { return }
        self.sort(triangles);
        self.beyond.fit(count);
        self.moved.fit(count);
        self.leaves.clear();
        let fits = count <= TRIANGLES && self.fits(triangles, 0, count);
        if fits { self.leaves.push(count) } else { self.cut(triangles, Node { at: 0, count }) }
        let mut first = out.indices.len() as u32;
        for &leaf in &self.leaves {
            let end = first + 3 * leaf as u32;
            out.parts.push(Part { first, end, refined, lod });
            first = end;
        }
        let start = out.indices.len();
        out.indices.resize(first as usize, 0);
        for (to, &t) in out.indices[start..].as_chunks_mut().0.iter_mut().zip(self.orders[0].iter()) { *to = triangles[t as usize] }
    }

    /// Orders the triangles along each axis by their centres.
    fn sort(&mut self, triangles: &[[u32; 3]]) {
        self.keys.iter_mut().for_each(|k| k.resize(triangles.len(), 0));
        self.boxes.resize(triangles.len(), W::ZERO);
        let [x, y, z, spare] = &mut self.keys;
        for (i, t) in triangles.iter().enumerate() {
            let [a, b, c] = t.map(|v| self.mesh.point(v));
            let (low, high) = (c.min(a.min(b)), -c.max(a.max(b)));
            self.boxes[i] = unsafe { W(_mm256_set_m128(high.0, low.0)) };
            // Negative numbers count backwards.
            let keys = ((low - high) * 0.5).xyz().map(|x| x.to_bits() ^ ((x.to_bits() as i32 >> 31) as u32 | 1 << 31));
            (x[i], y[i], z[i]) = keys.map(|key| (key as u64) << 32 | i as u64).into();
        }
        for (keys, order) in [x, y, z].into_iter().zip(&mut self.orders) {
            if triangles.len() < 5000 { radix::<4, 256>(keys, spare) } else { radix::<3, 1024>(keys, spare) }
            order.clear();
            order.extend(keys.iter().map(|&k| k as u32));
        }
    }

    /// Whether so many triangles have few enough vertices for a cluster. A vertex that a triangle repeats counts twice.
    fn fits(&mut self, triangles: &[[u32; 3]], at: usize, count: usize) -> bool {
        self.counts += 1;
        let mut vertices = 0;
        self.orders[0][at..at + count].iter().all(|&t| {
            let t = triangles[t as usize];
            for v in t { vertices += (self.met[v] != self.counts) as usize }
            for v in t { self.met[v] = self.counts }
            vertices <= VERTICES
        })
    }

    /// Finds the clusters of a node's triangles, which are too many for one.
    fn cut(&mut self, triangles: &[[u32; 3]], node: Node) {
        let Node { at, count } = node;
        let cheapest = [0, 1, 2].map(|axis| self.survey(&node, axis)).into_iter().fold(f32::MAX, f32::min);
        let mut best = (f32::MAX, 0);
        let mut axis = 0;
        for k in 0..3 {
            let better = self.search(&node, k, cheapest, best);
            if better.0 < best.0 { (best, axis) = (better, k) }
        }
        let split = best.1;
        for i in 0..count { self.beyond[self.orders[axis][at + i]] = i >= split }
        let parts = [(at, split), (at + split, count - split)];
        let mut fits = [false; 2];
        for k in 0..3 {
            // A cluster needs only the first order.
            if k == 1 {
                fits = parts.map(|(at, count)| count <= TRIANGLES && self.fits(triangles, at, count));
                if fits == [true; 2] { break }
            }
            if k == axis { continue }
            let order = &mut self.orders[k];
            let (mut l, mut r) = (at, 0);
            for i in at..at + count {
                let t = order[i];
                let beyond = self.beyond[t] as usize;
                (order[l], self.moved[r]) = (t, t);
                (l, r) = (l + 1 - beyond, r + beyond);
            }
            order[l..l + r].copy_from_slice(&self.moved[0..r]);
        }
        for (fits, (at, count)) in fits.into_iter().zip(parts) {
            if fits { self.leaves.push(count) } else { self.cut(triangles, Node { at, count }) }
        }
    }

    /// Measures the blocks of a node along an axis, and returns what the cheapest split between two of them costs.
    fn survey(&mut self, node: &Node, axis: usize) -> f32 {
        let (order, boxes) = (&self.orders[axis], &self.boxes);
        let bounds = |i: usize| boxes[order[node.at + i]];
        let blocks = node.count.div_ceil(BLOCK);
        let (before, after) = (&mut self.before[axis], &mut self.after[axis]);
        (before.fit(blocks), after.fit(blocks + 1));
        let mut all = NOTHING;
        for b in 0..blocks {
            // Two at a time, as they do not wait for each other.
            let (from, to) = (b * BLOCK, node.count.min((b + 1) * BLOCK));
            let (mut own, mut other) = (NOTHING, if to % 2 == 1 { bounds(to - 1) } else { NOTHING });
            for i in (from..to & !1).step_by(2) { (own, other) = (own.min(bounds(i)), other.min(bounds(i + 1))) }
            let own = own.min(other);
            before[b] = (all, area(all));
            after[b].0 = own;
            all = all.min(own);
        }
        after[blocks] = (NOTHING, 0.0);
        let mut cheapest = f32::MAX;
        for b in (0..blocks).rev() {
            let all = after[b].0.min(after[b + 1].0);
            after[b] = (all, area(all));
            if node.splits().contains(&(b * BLOCK)) { cheapest = cheapest.min(node.cost(before[b].1, b * BLOCK, after[b].1)) }
        }
        cheapest
    }

    /// The first of the cheapest splits along an axis, if it is cheaper than the `best` so far. Another costs no more than `cheapest`.
    fn search(&self, node: &Node, axis: usize, cheapest: f32, mut best: (f32, usize)) -> (f32, usize) {
        let bounds = |i: usize| self.boxes[self.orders[axis][node.at + i]];
        let splits = node.splits();
        for b in splits.start() / BLOCK..=splits.end() / BLOCK {
            let (from, to) = (b * BLOCK, node.count.min((b + 1) * BLOCK));
            let ((mut left, small), (mut right, rest)) = (self.before[axis][b], self.after[axis][b + 1]);
            // No split in this block costs less.
            let floor = small * from as f32 + rest * (node.count + 1).saturating_sub(from + BLOCK) as f32;
            if floor > cheapest || floor >= best.0 { continue }
            let mut areas = [0.0; BLOCK];
            for i in (from..to).rev() {
                right = right.min(bounds(i));
                areas[i - from] = area(right);
            }
            for i in from..to {
                let cost = node.cost(area(left), i, areas[i - from]);
                if cost < best.0 && splits.contains(&i) { best = (cost, i) }
                left = left.min(bounds(i));
            }
        }
        best
    }
}
