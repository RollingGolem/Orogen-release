//! Simplifies a group of clusters by collapsing its edges, those with the least quadric error first. After Garland and Heckbert (1997).
use super::*;
use std::arch::x86_64::*;

// What a vertex is, which decides where it may move.
/// On no seam and no border.
const MANIFOLD: u8 = 0;
/// Has exactly two open edges.
const BORDER: u8 = 1;
/// One of two vertices at a place, with exactly two edges between them and their neighbours.
const SEAM: u8 = 2;
/// Anything else, once topology may go: it moves together with all others at its place.
const COMPLEX: u8 = 3;
/// The same on a border.
const FRINGE: u8 = 4;
const LOCKED: u8 = 5;

/// Whether a set of kinds has one.
const fn has(kinds: u8, kind: u8) -> bool { kinds >> kind & 1 != 0 }
const LOOPED: u8 = 1 << BORDER | 1 << SEAM;
const EDGED: u8 = LOOPED | 1 << FRINGE;

/// What edges between two kinds may do.
#[derive(Clone, Copy)]
struct Rule {
    /// Collapse at all, only backwards, or only one way, which then is an error of the other.
    free: bool,
    back: bool,
    one_way: f32,
    /// The surface has another edge that goes back.
    paired: bool,
    /// Only where the loop from the first vertex goes, or that to the second one comes from.
    out: bool,
    into: bool,
}

/// By the kinds of the vertices that an edge leaves and reaches.
static RULES: [[Rule; 6]; 6] = {
    /// The kinds that a kind can collapse onto.
    const ONTO: [u8; 6] = [0b111111, 0b110010, 0b100100, 0b111000, 0b010000, 0];
    /// The kinds that share edges in both directions with a kind.
    const PAIRED: [u8; 6] = [0b111111, 0b000101, 0b100111, 0b000001, 0b000001, 0b000101];
    let mut rules = [[Rule { free: false, back: false, one_way: 0.0, paired: false, out: false, into: false }; 6]; 6];
    let mut i = 0;
    while i < 36 {
        let (k, l) = (i / 6, i % 6);
        let (there, back) = (has(ONTO[k], l as u8), has(ONTO[l], k as u8));
        rules[k][l] = Rule {
            free: there || back,
            back: !there,
            one_way: if there && back { 0.0 } else { f32::MAX },
            paired: has(PAIRED[k], l as u8),
            // Vertices on different borders or seams stay apart.
            out: has(LOOPED, k as u8) && l != MANIFOLD as usize,
            into: has(LOOPED, l as u8) && k != MANIFOLD as usize,
        };
        i += 1;
    }
    rules
};

/// The sum of squared distances to planes at a point p, as `square`·pp + 2 `cross`·p(p.yzx) + 2 `line`·p + `square.w`. Its weight is `cross.w`,
/// and `line.w` is what that divides by, once settled.
#[derive(Clone, Copy, Default)]
pub struct Quadric { square: V, cross: V, line: V }

impl Quadric {
    /// The plane through a point with this normal of any length, which `weigh` gives a weight.
    #[inline(always)]
    fn plane(normal: V, at: V, weigh: impl Fn(f32) -> f32) -> Quadric {
        let length = normal.length();
        let n = if length > 0.0 { normal / length } else { normal };
        let n = n.extend(-n.dot(at));
        let m = n * weigh(length);
        let ([a, b, _, _], [_, y, z, _]) = (n.array(), m.array());
        Quadric { square: n * m, cross: v4(a * y, b * z, a * z, weigh(length)), line: n * m.w() }
    }
    #[inline(always)]
    pub fn triangle([a, b, c]: [V; 3], weight: f32) -> Quadric { Quadric::plane((b - a).cross(c - a), a, |area| area.sqrt() * weight) }
    /// The plane through an edge that stands upright on its triangle.
    fn edge([a, b, c]: [V; 3], weight: f32) -> Quadric {
        let (along, side) = (b - a, c - a);
        let square = along.length_squared();
        Quadric::plane(side * square - along * side.dot(along), a, |_| square.sqrt() * weight)
    }
    #[inline(always)]
    pub fn add(&mut self, q: &Quadric) {
        self.square += q.square;
        self.cross += q.cross;
        self.line += q.line;
    }
    /// Makes the errors count, until more is added.
    #[inline(always)]
    pub fn settle(&mut self) {
        let weight = self.cross.w();
        self.line = self.line.extend(if weight == 0.0 { 0.0 } else { 1.0 / weight });
    }
    /// The errors of two quadrics at a point each.
    #[inline(always)]
    fn errors(a: &Quadric, p: V, b: &Quadric, q: V) -> [f32; 2] {
        let pair = |a: V, b: V| unsafe { W(_mm256_set_m128(b.0, a.0)) };
        macro_rules! lanes { ($a:expr, $k:literal) => { unsafe { W(_mm256_permute_ps::<$k>($a.0)) } } }
        let (square, line, p) = (pair(a.square, b.square), pair(a.line, b.line), pair(p, q));
        let t = ((line + pair(a.cross, b.cross) * lanes!(p, 0b11_00_10_01)) * 2.0 + square * p) * p;
        let sum = lanes!(square, 0b11_11_11_11) + t + lanes!(t, 0b01_01_01_01) + lanes!(t, 0b10_10_10_10);
        let error = sum.abs() * lanes!(line, 0b11_11_11_11);
        [error.lane(0), error.lane(4)]
    }
    pub fn error(&self, p: V) -> f32 { Quadric::errors(self, p, self, p)[0] }
}

/// The number of a vertex in its group, which has at most 21 clusters.
pub type Local = u16;
const NONE: Local = Local::MAX;

/// The edges that leave each vertex, as the next two corners of their triangle.
#[derive(Default)]
struct Fans { starts: Table<Local>, edges: Table<[Local; 2]> }

impl Fans {
    #[inline(always)]
    fn clear(&mut self, vertices: usize) {
        self.starts.fit(vertices + 1);
        self.starts[0..vertices + 1].fill(0);
    }
    #[inline(always)]
    fn count(&mut self, triangles: &[[Local; 3]], root: impl Fn(Local) -> Local) { for &v in triangles.as_flattened() { self.starts[root(v)] += 1 } }
    /// Lists the edges, once those of each vertex are counted.
    #[inline(always)]
    fn fill(&mut self, vertices: usize, triangles: &[[Local; 3]], root: impl Fn(Local) -> Local) {
        // `open` reads eight at a time.
        self.edges.fit(3 * triangles.len() + 8);
        let mut sum = 0;
        for s in &mut self.starts[0..vertices + 1] { sum += *s; *s = sum }
        for t in triangles {
            let [a, b, c] = t.map(&root);
            for (v, edge) in [(a, [b, c]), (b, [c, a]), (c, [a, b])] {
                let start = self.starts[v] - 1;
                self.starts[v] = start;
                self.edges[start] = edge;
            }
        }
    }
    #[inline(always)]
    fn of(&self, v: Local) -> &[[Local; 2]] { &self.edges[self.starts[v] as usize..self.starts[v as usize + 1] as usize] }

    /// Where the only open edge from a vertex goes and that to it comes from. The vertex itself stands for several, or for an edge to itself.
    #[inline(always)]
    fn open(&self, v: Local) -> [Local; 2] {
        let fan = self.of(v);
        let mut open = [NONE; 2];
        for (at, some) in (self.starts[v] as usize..).step_by(8).zip(fan.chunks(8)) {
            // An edge is shut if the fan also comes back along it.
            let mut bits = unsafe {
                let eight = _mm256_loadu_si256(self.edges.as_ptr().add(at).cast());
                let shut = fan.iter().fold(_mm256_setzero_si256(), |shut, &[next, last]| {
                    _mm256_or_si256(shut, _mm256_cmpeq_epi16(eight, _mm256_set1_epi32((next as i32) << 16 | last as i32)))
                });
                let own = _mm256_cmpeq_epi16(eight, _mm256_set1_epi16(v as i16));
                !_mm256_movemask_epi8(_mm256_andnot_si256(own, shut)) as u32
            };
            bits &= u32::MAX >> (32 - 4 * some.len());
            while bits != 0 {
                let k = bits.trailing_zeros() as usize / 2;
                bits &= !(3 << (2 * k));
                let end = some[k / 2][k % 2];
                if end == v { return [v; 2] }
                open[k % 2] = if open[k % 2] == NONE { end } else { v };
            }
        }
        open
    }
}

/// A group of clusters under numbers of its own, in the order in which its triangles meet its vertices.
#[derive(Default)]
pub struct Patch {
    count: usize,
    pub triangles: Vec<[Local; 3]>,
    /// The vertices of the mesh.
    vertices: Table<u32>,
    pub held: Table<bool>,
    /// Positions in the unit cube, and its size.
    pub points: Table<V>,
    pub extent: f32,
    /// The first vertex at the same place, and the next one in a circle.
    root: Table<Local>,
    next: Table<Local>,
    seamed: bool,
    fans: Fans,
    /// The open edge from each vertex and that to it, and the `rim` of vertices that have any.
    open: [Table<Local>; 2],
    rim: Vec<Local>,
    kinds: Table<u8>,
    /// How many edges leave vertices whose kind asks for one back.
    twins: usize,
    /// The number of a vertex of the mesh, where `vertices` has it, and of the first vertex at a place.
    numbers: Table<[Local; 2]>,
}

impl Patch {
    fn load(&mut self, mesh: &Mesh, indices: &[u32], held: impl Fn(u32) -> bool) {
        let most = indices.len();
        for v in [&mut self.root, &mut self.next].into_iter().chain(&mut self.open) { v.fit(most) }
        (self.vertices.fit(most), self.points.fit(most), self.held.fit(most), self.kinds.fit(most));
        let (mut count, mut low, mut high) = (0, V::all(f32::MAX), V::all(f32::MIN));
        self.triangles.clear();
        self.triangles.extend(indices.as_chunks().0.iter().map(|t| t.map(|v| {
            let number = self.numbers[v][0];
            if number < count && self.vertices[number] == v { return number }
            let (number, place) = (count, mesh.place(v));
            count += 1;
            self.numbers[v][0] = number;
            self.vertices[number] = v;
            let first = self.numbers[place][1];
            let seam = first < number && mesh.place(self.vertices[first]) == place;
            if !seam { self.numbers[place][1] = number }
            self.root[number] = if seam { first } else { number };
            self.next[number] = if seam { std::mem::replace(&mut self.next[first], number) } else { number };
            let p = mesh.point(v);
            (low, high) = (p.min(low), p.max(high));
            self.points[number] = p;
            self.held[number] = held(v);
            number
        })));
        self.count = count as usize;
        self.seamed = (0..count).any(|v| self.root[v] != v);
        self.extent = (high - low).xyz().into_iter().fold(0.0, f32::max);
        let scale = if self.extent == 0.0 { 0.0 } else { 1.0 / self.extent };
        for p in &mut self.points[0..self.count] { *p = (*p - low).truncate() * scale }

        self.fans.clear(self.count);
        self.fans.count(&self.triangles, |v| v);
        self.fans.fill(self.count, &self.triangles, |v| v);
        self.rim.clear();
        for v in 0..count {
            let [to, from] = self.fans.open(v);
            (self.open[0][v], self.open[1][v]) = (to, from);
            if to != NONE || from != NONE { self.rim.push(v) }
        }
    }

    /// The vertices at the place of one, from itself on.
    fn wedges(&self, v: Local) -> impl Iterator<Item = Local> { std::iter::successors(Some(v), move |&w| Some(self.next[w]).filter(|&w| w != v)) }

    /// Decides what each vertex is, and tells whether that changed. In a `loose` surface no place holds still for its own topology.
    fn classify(&mut self, loose: bool) -> bool {
        let mut changed = false;
        self.twins = 0;
        for v in 0..self.count as Local {
            let root = self.root[v];
            let kind = if self.held[v] { LOCKED } else if root < v { self.kinds[root] } else {
                match self.shape(v) {
                    SEAM | LOCKED if loose => {
                        let back = |w: Local| self.wedges(w).any(|w| self.fans.of(w).iter().any(|e| self.root[e[0]] == v));
                        if self.wedges(v).all(|w| self.fans.of(w).iter().all(|e| back(e[0]))) { COMPLEX } else { FRINGE }
                    }
                    kind => kind,
                }
            };
            changed |= std::mem::replace(&mut self.kinds[v], kind) != kind;
            self.twins += (kind == MANIFOLD || kind == SEAM) as usize * self.fans.of(v).len();
        }
        changed
    }

    /// What the first vertex at a place is by its open edges.
    fn shape(&self, v: Local) -> u8 {
        let w = self.next[v];
        let open = |v: Local| (self.open[1][v], self.open[0][v]);
        let root = |v: Local| self.root[v];
        let (from, to) = open(v);
        if w == v {
            if from == NONE && to == NONE { MANIFOLD }
            // It joins the two ends of a seam.
            else if from != NONE && to != NONE && root(from) == root(to) && from != v { SEAM }
            else if from != v && to != v { BORDER } else { LOCKED }
        } else if self.next[w] == v {
            let (back, on) = open(w);
            let single = [from, to].iter().all(|&e| e != NONE && e != v) && [back, on].iter().all(|&e| e != NONE && e != w);
            if single && root(from) == root(on) && root(to) == root(back) && root(from) != root(to) { SEAM } else { LOCKED }
        } else {
            LOCKED
        }
    }

    /// Adds up the planes that each place should stay on.
    fn weigh(&self, quadrics: &mut Table<Quadric>) {
        let at = |t: [Local; 3]| t.map(|v| self.points[v]);
        quadrics.fit(self.count);
        quadrics[0..self.count].fill(Quadric::default());
        for &t in &self.triangles {
            let q = Quadric::triangle(at(t), 1.0);
            for v in t { quadrics[self.root[v]].add(&q) }
        }
        // Next to nothing holds each vertex to its own position, for flat surfaces.
        for (q, &p) in quadrics.iter_mut().zip(&self.points[0..self.count]) {
            let weight = q.cross.w() * 1e-7;
            q.square += v4(weight, weight, weight, p.length_squared() * weight);
            q.cross += v4(0.0, 0.0, 0.0, weight);
            q.line -= p * weight;
        }
        for &[a, b, c] in &self.triangles {
            let kinds = [a, b, c].map(|v| self.kinds[v]);
            if !kinds.iter().any(|&k| has(EDGED, k)) { continue }
            for (t, [k, l]) in [([a, b, c], [kinds[0], kinds[1]]), ([b, c, a], [kinds[1], kinds[2]]), ([c, a, b], [kinds[2], kinds[0]])] {
                if k == MANIFOLD || l == MANIFOLD || !has(EDGED, k) && !has(EDGED, l) { continue }
                if has(LOOPED, k) && self.open[0][t[0]] != t[1] || has(LOOPED, l) && self.open[1][t[1]] != t[0] { continue }
                if (k == FRINGE || l == FRINGE) && (k == COMPLEX || l == COMPLEX) { continue }
                let weight = if k == SEAM || l == SEAM { 0.5 } else { 10.0 };
                let mut q = Quadric::edge(at(t), weight);
                let mut side = Quadric::triangle(at(t), weight);
                side.cross = side.cross.truncate();
                q.add(&side);
                for v in [t[0], t[1]] { quadrics[self.root[v]].add(&q) }
            }
        }
        for q in &mut quadrics[0..self.count] { q.settle() }
    }

    /// Lists the edges that may collapse and returns how many there are. Those that may only do so one way have an error already.
    fn pick(&self, left: &[[Local; 3]], loops: &[Table<Local>; 2], most: usize, collapses: &mut Table<([Local; 2], f32)>) -> usize {
        let mut count = 0;
        for &[a, b, c] in left {
            if count > most { break }
            let kinds = [a, b, c].map(|v| self.kinds[v]);
            if kinds == [MANIFOLD; 3] {
                // Each edge goes both ways. Which one comes first is anybody's guess, so nothing here branches.
                for [from, to] in [[a, b], [b, c], [c, a]] {
                    collapses[count] = ([from, to], 0.0);
                    count += (to < from) as usize;
                }
                continue;
            }
            for ([from, to], [k, l]) in [([a, b], [kinds[0], kinds[1]]), ([b, c], [kinds[1], kinds[2]]), ([c, a], [kinds[2], kinds[0]])] {
                let rule = &RULES[k as usize][l as usize];
                let (r, s) = (self.root[from], self.root[to]);
                collapses[count] = (if rule.back { [to, from] } else { [from, to] }, rule.one_way);
                let stays = (r == s) | rule.paired & (s > r) | rule.out & (loops[0][from] != to) | rule.into & (loops[1][to] != from);
                count += (rule.free & !stays) as usize;
            }
        }
        count
    }

    /// Turns every edge to where it costs less, and orders them by the leading 12 bits of their error.
    fn rank(&self, quadrics: &Table<Quadric>, collapses: &mut [([Local; 2], f32)], keys: &mut Table<u16>, order: &mut Table<u16>) {
        const KEYS: usize = 2560;
        let mut starts = [0u16; KEYS];
        (keys.fit(collapses.len()), order.fit(collapses.len()));
        let (mut least, mut most) = (KEYS - 1, 0);
        for ((edge, error), slot) in collapses.iter_mut().zip(keys.iter_mut()) {
            let [i, j] = edge.map(|v| self.root[v]);
            let [there, back] = Quadric::errors(&quadrics[i], self.points[j], &quadrics[j], self.points[i]);
            let back = if *error > back { *error } else { back };
            let turn = back < there;
            *edge = [edge[turn as usize], edge[!turn as usize]];
            *error = if turn { back } else { there };
            let key = ((error.to_bits() << 1 >> 20) as usize).min(KEYS - 1);
            (least, most) = (least.min(key), most.max(key));
            starts[key] += 1;
            *slot = key as u16;
        }
        let mut sum = 0;
        for s in &mut starts[least..=most] { (*s, sum) = (sum, sum + *s) }
        for (i, &key) in (0..).zip(&keys[0..collapses.len()]) {
            let slot = &mut starts[key as usize];
            order[*slot] = i;
            *slot += 1;
        }
    }
}

/// Simplifies groups, one after the other.
pub struct Simplifier<'a> {
    mesh: &'a Mesh,
    /// The triangles that are left, as vertices of the mesh.
    pub out: Vec<u32>,
    patch: Patch,
    left: Table<[Local; 3]>,
    fans: Fans,
    /// The patch's `open` as edges collapse.
    loops: [Table<Local>; 2],
    quadrics: Table<Quadric>,
    /// Edges, with the error where the first vertex goes to the second.
    collapses: Table<([Local; 2], f32)>,
    keys: Table<u16>,
    /// The collapses from the least error on.
    order: Table<u16>,
    /// Where each vertex went in this pass, and the last pass that touched it.
    moved: Table<Local>,
    touched: Table<u16>,
}

impl<'a> Simplifier<'a> {
    pub fn new(mesh: &'a Mesh) -> Self {
        fn none<T: Default>() -> T { T::default() }
        Simplifier {
            mesh, patch: Patch { numbers: Table::new(mesh.vertices.len()), ..none() }, out: none(), left: none(), fans: none(), loops: none(), quadrics: none(),
            collapses: none(), keys: none(), order: none(), moved: none(), touched: none(),
        }
    }

    /// Leaves about `target` of these indices in `out`, or whatever it can reach, and returns the error.
    pub fn simplify(&mut self, indices: &[u32], target: usize, held: impl Fn(u32) -> bool, sloppy: bool) -> f32 {
        self.patch.load(self.mesh, indices, held);
        self.patch.classify(false);
        let mut error = self.collapse(target);
        if self.left.len() * 3 > target && self.patch.classify(true) { error = self.collapse(target) }
        if self.left.len() * 3 > target && sloppy { (self.left.0, error) = sloppy::simplify(&self.patch, target) }
        self.out.clear();
        self.out.extend(self.left.as_flattened().iter().map(|&v| self.patch.vertices[v]));
        if self.out.is_empty() { self.out.extend_from_slice(&indices[..3]) }
        error
    }

    /// Collapses edges until no more than `target` indices are `left`, and returns the error.
    fn collapse(&mut self, target: usize) -> f32 {
        let patch = &self.patch;
        patch.weigh(&mut self.quadrics);
        self.left.0.clone_from(&patch.triangles);
        for (l, o) in self.loops.iter_mut().zip(&patch.open) {
            l.clear();
            l.extend_from_slice(&o[0..patch.count]);
        }
        self.moved.clear();
        self.moved.extend(0..patch.count as Local);
        self.touched.clear();
        self.touched.resize(patch.count, 0);
        // An edge that goes both ways counts once. A broken surface can have more, which are left out.
        let most = patch.triangles.len() * 3 - patch.twins / 2;
        self.collapses.fit(most + 3);
        let mut worst = 0.0;
        for pass in 1.. {
            if self.left.len() * 3 <= target { break }
            let count = self.patch.pick(&self.left, &self.loops, most, &mut self.collapses);
            if count == 0 { break }
            self.patch.rank(&self.quadrics, &mut self.collapses[0..count], &mut self.keys, &mut self.order);
            if !self.perform(count, (self.left.len() * 3 - target) / 3, pass, &mut worst) { break }
        }
        worst.sqrt() * self.patch.extent
    }

    /// Where a vertex goes when another one at its place collapses to `to`: along its own open edge, if that leads there.
    fn along(&self, v: Local, to: Local) -> Local {
        self.loops.iter().map(|l| l[v]).find(|&e| e != NONE && self.patch.root[e] == self.patch.root[to]).unwrap_or(to)
    }

    /// Collapses the cheapest edges that do not touch, until about `goal` triangles are gone. Tells whether any did.
    fn perform(&mut self, count: usize, goal: usize, pass: u16, worst: &mut f32) -> bool {
        let whole = pass == 1 && !self.patch.seamed;
        if !whole {
            let root = |v| self.patch.root[v];
            if pass == 1 {
                self.fans.clear(self.patch.count);
                self.fans.count(&self.left, root);
            }
            self.fans.fill(self.patch.count, &self.left, root);
        }
        let mut gone = 0;
        // Most collapses remove two triangles. The error where these would end bounds the pass.
        let mut last = goal / 2;
        let mut moves: Vec<Local> = Vec::with_capacity(goal + 8);
        for i in 0..count {
            let ([from, to], error) = self.collapses[self.order[i]];
            if gone >= goal { break }
            let limit = if last < count { 1.5 * self.collapses[self.order[last]].1 } else { f32::MAX };
            if error > limit && error > *worst && gone > goal / 6 { break }
            let patch = &self.patch;
            let (r, s) = (patch.root[from], patch.root[to]);
            if self.touched[r] == pass || self.touched[s] == pass { continue }
            if flips(if whole { &patch.fans } else { &self.fans }, &patch.points, &self.moved, r, s) {
                last += 1;
                continue;
            }
            let kind = patch.kinds[from];
            self.moved[from] = to;
            moves.push(from);
            if kind == COMPLEX || kind == FRINGE {
                let mut v = patch.next[from];
                while v != from {
                    self.moved[v] = self.along(v, to);
                    moves.push(v);
                    v = self.patch.next[v];
                }
            } else if kind == SEAM {
                let other = patch.next[from];
                let [out, into] = &self.loops;
                let there = if out[from] == to { into[other] } else { out[other] };
                self.moved[other] = if there != NONE { there } else { patch.next[to] };
                if other != from { moves.push(other) }
            }
            (self.touched[r], self.touched[s]) = (pass, pass);
            gone += if kind == BORDER { 1 } else { 2 };
            *worst = worst.max(error);
        }
        if moves.is_empty() { return false }

        let (root, moved) = (&self.patch.root, &mut self.moved);
        for &v in &moves {
            if root[v] == v {
                let q = self.quadrics[v];
                let into = &mut self.quadrics[root[moved[v]]];
                into.add(&q);
                into.settle();
            }
        }
        for l in &mut self.loops {
            for &v in &self.patch.rim {
                let e = l[v];
                if e == NONE { continue }
                let to = moved[e];
                // An edge may collapse against the direction of its loop.
                l[v] = if to != v { to } else if l[e] != NONE { moved[l[e]] } else { NONE };
            }
        }
        let mut kept = 0;
        self.fans.clear(self.patch.count);
        for i in 0..self.left.len() {
            let t = self.left[i].map(|v| moved[v]);
            let [a, b, c] = t.map(|v| root[v]);
            self.left[kept] = t;
            let keep = (a != b) & (a != c) & (b != c);
            kept += keep as usize;
            for v in [a, b, c] { self.fans.starts[v] += keep as Local }
        }
        self.left.truncate(kept);
        for v in moves { moved[v] = v }
        true
    }
}

/// Whether a triangle turns over when the vertex `from` goes to `to`.
fn flips(fans: &Fans, points: &Table<V>, moved: &Table<Local>, from: Local, to: Local) -> bool {
    let (p, q) = (points[from], points[to]);
    fans.of(from).iter().fold(false, |any, e| {
        let [i, j] = e.map(|v| moved[v]);
        let a = points[i];
        let edge = points[j] - a;
        let (old, new) = (edge.cross(p - a), edge.cross(q - a));
        let over = old.dot(new) <= 0.25 * (old.length_squared() * new.length_squared()).sqrt();
        any | (over & (i != to) & (j != to) & (i != j))
    })
}
