//! Clusters of a surface and of its ever simpler copies, after meshoptimizer 1.3 by Arseny Kapoulkine ([MIT](clod/LICENSE)), for the one way
//! we call it. Results are hashed: every sum keeps its order, and every tie falls the same way.
use super::mesh::{Vertex, places};
use crate::catalog::simd::*;
use std::{ops::*, slice::SliceIndex};

mod meshlets;
mod partition;
mod simplify;
mod sloppy;

/// Clusters that keep more than this share of their triangles stay as they are.
const STUCK: f32 = 0.85;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
pub struct Lod { pub sphere: [f32; 4], pub error: f32 }

/// Clusters that switch to a simpler copy together. Theirs end before `end`, and begin where the last group's end.
pub struct Group { pub lod: Lod, pub end: u32 }

/// A cluster and the group that it simplifies, or -1. Its indices end before `end`.
pub struct Cluster { pub refined: i32, pub end: u32 }

#[derive(Default)]
pub struct Clusters { pub groups: Vec<Group>, pub clusters: Vec<Cluster>, pub indices: Vec<u32> }

/// What counts vertices, triangles and clusters.
trait Id { type At; fn at(self) -> Self::At; }
macro_rules! ids { ($($T:ty)*) => { $(impl Id for $T { type At = usize; #[inline(always)] fn at(self) -> usize { self as usize } })* } }
ids! { u16 u32 usize }
impl Id for Range<usize> { type At = Self; #[inline(always)] fn at(self) -> Self { self } }

/// Items that only our own numbers index, which are never too great: `clusters` checks what it is given.
#[derive(Clone, Default)]
struct Table<T>(Vec<T>);
impl<T> Deref for Table<T> { type Target = Vec<T>; #[inline(always)] fn deref(&self) -> &Vec<T> { &self.0 } }
impl<T> DerefMut for Table<T> { #[inline(always)] fn deref_mut(&mut self) -> &mut Vec<T> { &mut self.0 } }
impl<T, I: Id<At: SliceIndex<[T]>>> Index<I> for Table<T> {
    type Output = <I::At as SliceIndex<[T]>>::Output;
    #[inline(always)]
    fn index(&self, i: I) -> &Self::Output { unsafe { self.0.get_unchecked(i.at()) } }
}
impl<T, I: Id<At: SliceIndex<[T]>>> IndexMut<I> for Table<T> {
    #[inline(always)]
    fn index_mut(&mut self, i: I) -> &mut Self::Output { unsafe { self.0.get_unchecked_mut(i.at()) } }
}
impl<T: Clone + Default> Table<T> {
    fn new(count: usize) -> Self { Table(vec![T::default(); count]) }
    /// Makes room for so many items, whatever they are.
    fn fit(&mut self, count: usize) { if self.len() < count { self.0.resize(count, T::default()) } }
}

/// A cluster that no group has taken yet, whose indices are `first..end` of its level.
#[derive(Clone, Copy)]
struct Part { first: u32, end: u32, refined: i32, lod: Lod }

/// The clusters that are as simple as each other.
#[derive(Default)]
struct Level { parts: Vec<Part>, indices: Vec<u32> }
impl Level { fn of(&self, p: &Part) -> &[u32] { &self.indices[p.first as usize..p.end as usize] } }

/// The positions of vertices, with the first one at the same place in the fourth lane.
struct Mesh { vertices: Table<V> }

impl Mesh {
    fn new(vertices: &[Vertex]) -> Mesh {
        let points = vertices.iter().zip(places(vertices, 0));
        Mesh { vertices: Table(points.map(|(v, first)| v.at().extend(f32::from_bits(first))).collect()) }
    }
    #[inline(always)]
    fn point(&self, v: u32) -> V { self.vertices[v].truncate() }
    #[inline(always)]
    fn place(&self, v: u32) -> u32 { self.vertices[v].w().to_bits() }

    /// The sphere round a cluster.
    fn sphere(&self, indices: &[u32]) -> [f32; 4] {
        let mut recent = [NONE; 512];
        let corners: Vec<V> = indices.iter().filter(|&&v| std::mem::replace(&mut recent[v as usize % 512], v) != v).map(|&v| self.point(v)).collect();
        ball(&corners)
    }
}

/// A sphere round spheres, which have their radius in the fourth lane.
fn ball(spheres: &[V]) -> [f32; 4] {
    const D: f32 = 0.577_350_26;
    let axes = [[1.0, 0.0, 0.0, D, -D, D, D, 1.0], [0.0, 1.0, 0.0, D, D, -D, D, 0.0], [0.0, 0.0, 1.0, D, D, D, -D, 0.0]].map(W::of);
    let (mut low, mut high, mut first, mut last) = (W::all(f32::MAX), W::all(f32::MIN), I::ZERO, I::ZERO);
    for (i, s) in spheres.iter().enumerate() {
        let [x, y, z, r] = s.array();
        let along = axes[0] * x + axes[1] * y + axes[2] * z;
        let (from, to, i) = (along - r, along + r, I::all(i as i32));
        (first, last) = (from.lt(low).choose(i, first), to.gt(high).choose(i, last));
        (low, high) = (from.min(low), to.max(high));
    }
    // The two that lie farthest apart.
    let (mut a, mut b, mut width) = (spheres[first.lane(0) as usize], spheres[last.lane(0) as usize], 0.0);
    for k in 0..7 {
        let (p, q) = (spheres[first.lane(k) as usize], spheres[last.lane(k) as usize]);
        let wide = q.distance(p) + p.w() + q.w();
        if wide > width { (a, b, width) = (p, q, wide) }
    }
    spheres.iter().fold(partition::around(a, b), |all, &s| partition::around(all, s)).array()
}

/// Cuts a surface into clusters, and simplifies it group by group until nothing more goes. A `sloppy` surface may lose its topology.
pub fn clusters(vertices: &[Vertex], indices: &[u32], sloppy: bool) -> Clusters {
    assert!(indices.len() % 3 == 0 && indices.iter().all(|&v| (v as usize) < vertices.len()));
    let mesh = Mesh::new(vertices);
    let (mut splitter, mut grouper, mut simplifier) = (meshlets::Splitter::new(&mesh), partition::Grouper::new(&mesh), simplify::Simplifier::new(&mesh));
    let (mut level, mut coarser) = (Level::default(), Level::default());
    let mut out = Clusters { indices: Vec::with_capacity(indices.len() * 9 / 4), ..Default::default() };
    splitter.split(indices, -1, Lod::default(), &mut level);
    for i in 0..level.parts.len() { level.parts[i].lod.sphere = mesh.sphere(level.of(&level.parts[i])) }
    while !level.parts.is_empty() {
        let last = level.parts.len() == 1;
        grouper.group(&level);
        for parts in grouper.order.chunk_by(|a, b| a.0 == b.0) {
            let parts: Vec<Part> = parts.iter().map(|&(_, p)| level.parts[p as usize]).collect();
            let first = out.indices.len();
            for p in &parts {
                out.indices.extend_from_slice(level.of(p));
                out.clusters.push(Cluster { refined: p.refined, end: out.indices.len() as u32 });
            }
            let mut lod = parts[0].lod;
            if !last {
                // The bounds of a group hold all that it ever simplifies to.
                lod.sphere = ball(&parts.iter().map(|p| V::of(p.lod.sphere)).collect::<Vec<V>>());
                for p in &parts { lod.error = lod.error.max(p.lod.error) }
                let group = &out.indices[first..];
                let error = simplifier.simplify(group, group.len() / 6 * 3, |v| grouper.held(v), sloppy);
                let stuck = simplifier.out.len() as f32 > group.len() as f32 * STUCK;
                lod.error = if stuck { f32::MAX } else { lod.error.max(error) };
                if !stuck { splitter.split(&simplifier.out, out.groups.len() as i32, lod, &mut coarser) }
            } else {
                lod.error = f32::MAX;
            }
            out.groups.push(Group { lod, end: out.clusters.len() as u32 });
        }
        std::mem::swap(&mut level, &mut coarser);
        (coarser.parts.clear(), coarser.indices.clear());
    }
    out
}
