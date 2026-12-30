//! Gathers clusters into groups of about 16 that share many vertices, after Kurita's agglomerative clustering with a heap (1991).
use super::*;

/// How many clusters a group should have, and at most has.
const TARGET: u32 = 16;
const MOST: u32 = TARGET + TARGET / 3;
/// So few groups look for the nearest among them all.
const LEAF: usize = 8;

/// Clusters that merged, as a list that begins at the group's own.
#[derive(Clone, Copy)]
struct Part {
    group: u32,
    next: u32,
    /// Zero once merged into another.
    size: u32,
    vertices: u32,
    sphere: V,
}

/// A place in a level, by its first vertex, with the number of clusters there and the last one met.
struct Place { vertex: u32, clusters: u32, last: u32 }

pub struct Grouper<'a> {
    mesh: &'a Mesh,
    /// Every cluster of the level behind the number of its group, group by group.
    pub order: Vec<(u32, u32)>,
    /// The group that last used a place, or `shared`.
    owner: Table<u32>,
    shared: u32,
    /// The number of the first group of the next level, so that no owner needs to be cleared.
    base: u32,
    /// The number of a place in this level, where `used` has it.
    slot: Table<u32>,
    /// The last cluster that met a vertex.
    met: Table<u32>,
    epoch: u32,
}

/// How little a sphere grows when it takes in another, from 0 to 1.
fn closeness(a: V, b: V) -> f32 {
    let radius = around(a, b).w();
    if radius > 0.0 { a.w() / radius } else { 0.0 }
}

/// The sphere round two.
pub fn around(a: V, b: V) -> V {
    let (d, p, q) = (b.distance(a), a.w(), b.w());
    if d + p < q { return b }
    if d + q <= p { return a }
    let k = if d > 0.0 { (d + q - p) / (2.0 * d) } else { 0.0 };
    (a + (b - a) * k).extend((d + p + q) / 2.0)
}

/// Pushes to a heap whose least number of vertices comes first. Ties depend on every step of it.
fn push(heap: &mut Vec<(u32, u32)>, item: (u32, u32)) {
    let mut i = heap.len();
    heap.push(item);
    while i > 0 && heap[i].0 < heap[(i - 1) / 2].0 {
        heap.swap(i, (i - 1) / 2);
        i = (i - 1) / 2;
    }
}

fn pop(heap: &mut Vec<(u32, u32)>) -> Option<u32> {
    if heap.is_empty() { return None }
    let top = heap.swap_remove(0);
    let mut i = 0;
    while 2 * i + 1 < heap.len() {
        let j = 2 * i + 1;
        let j = j + (j + 1 < heap.len() && heap[j + 1].0 < heap[j].0) as usize;
        if heap[j].0 >= heap[i].0 { break }
        heap.swap(i, j);
        i = j;
    }
    Some(top.1)
}

/// The clusters of a group.
fn members(parts: &[Part], group: u32) -> impl Iterator<Item = u32> {
    std::iter::successors(Some(group), |&c| Some(parts[c as usize].next).filter(|&c| c != NONE))
}

impl<'a> Grouper<'a> {
    pub fn new(mesh: &'a Mesh) -> Self {
        let owner = Table::new(mesh.vertices.len());
        Grouper { mesh, order: vec![], slot: owner.clone(), met: owner.clone(), owner, shared: NONE, base: 1, epoch: 0 }
    }

    /// Whether a vertex must hold still because two groups share it, so that no gap opens between a group and a simpler neighbour.
    pub fn held(&self, v: u32) -> bool { self.owner[self.mesh.place(v)] == self.shared }

    pub fn group(&mut self, level: &Level) {
        let count = level.parts.len();
        self.order.clear();
        if count <= TARGET as usize {
            self.shared = NONE;
            return self.order.extend((0..count as u32).map(|c| (0, c)));
        }

        // The numbers of the places of each cluster, one cluster after the other.
        let (mut places, mut used, mut starts): (Vec<u32>, Vec<Place>, Vec<u32>) = (vec![], vec![], vec![0]);
        let mut parts = Vec::with_capacity(count);
        for (c, part) in (0..).zip(&level.parts) {
            let first = places.len();
            let mut centre = V::ZERO;
            self.epoch += 1;
            for &v in level.of(part) {
                if std::mem::replace(&mut self.met[v], self.epoch) == self.epoch { continue }
                let p = self.mesh.place(v);
                let slot = &mut self.slot[p];
                if used.get(*slot as usize).is_none_or(|u| u.vertex != p) {
                    *slot = used.len() as u32;
                    used.push(Place { vertex: p, clusters: 0, last: NONE });
                }
                let u = &mut used[*slot as usize];
                if u.last != c {
                    (u.clusters, u.last) = (u.clusters + 1, c);
                    places.push(*slot);
                    centre += self.mesh.point(p);
                }
            }
            let own = &places[first..];
            centre = centre / own.len() as f32;
            let square = own.iter().fold(0.0, |most: f32, &s| most.max(self.mesh.point(used[s as usize].vertex).distance_squared(centre)));
            parts.push(Part { group: c, next: NONE, size: 1, vertices: own.len() as u32, sphere: centre.extend(square.sqrt()) });
            starts.push(places.len() as u32);
        }
        let near = Near::new(&places, &starts, &used);
        merge(&mut parts, &near);
        let mut left: Vec<u32> = (0..count as u32).filter(|&c| parts[c as usize].size > 0).collect();
        gather(&mut parts, &mut left);

        let groups = (0..count as u32).filter(|&c| parts[c as usize].size > 0);
        for (g, c) in (0..).zip(groups) { self.order.extend(members(&parts, c).map(|c| (g, c))) }
        self.order.sort_unstable();

        let base = self.base;
        self.shared = base + count as u32;
        self.base = self.shared + 1;
        for &(g, c) in &self.order {
            for &s in &places[starts[c as usize] as usize..starts[c as usize + 1] as usize] {
                let owner = &mut self.owner[used[s as usize].vertex];
                *owner = if *owner < base { base + g } else if *owner == base + g { *owner } else { self.shared };
            }
        }
    }
}

/// The clusters next to each cluster in the order that its places meet them, with how many places they share.
struct Near { ends: Vec<usize>, all: Vec<(u32, u32)> }

impl Near {
    fn new(places: &[u32], starts: &[u32], used: &[Place]) -> Near {
        let own = |c: usize| &places[starts[c] as usize..starts[c + 1] as usize];
        let count = starts.len() - 1;
        // The clusters at each place.
        let mut at = vec![0; places.len()];
        let mut ends: Vec<usize> = used.iter().scan(0, |end, u| Some(std::mem::replace(end, *end + u.clusters as usize))).collect();
        for c in 0..count {
            for &p in own(c) {
                at[ends[p as usize]] = c as u32;
                ends[p as usize] += 1;
            }
        }
        let mut near = Near { ends: vec![0], all: vec![] };
        let mut slot = vec![0; count];
        for c in 0..count {
            let first = near.all.len();
            for &p in own(c) {
                let (end, n) = (ends[p as usize], used[p as usize].clusters as usize);
                if n == 1 { continue }
                for &other in at[end - n..end].iter().filter(|&&o| o != c as u32) {
                    let s = &mut slot[other as usize];
                    // Slots of former clusters lie before this one's first.
                    if *s <= first {
                        near.all.push((other, 0));
                        *s = near.all.len();
                    }
                    near.all[*s - 1].1 += 1;
                }
            }
            near.ends.push(near.all.len());
        }
        near
    }
    fn of(&self, c: u32) -> &[(u32, u32)] { &self.all[self.ends[c as usize]..self.ends[c as usize + 1]] }
}

/// Merges the smallest group with the best of its neighbours, over and over.
fn merge(parts: &mut [Part], near: &Near) {
    let mut heap = Vec::with_capacity(parts.len());
    for (c, p) in (0..).zip(&*parts) { push(&mut heap, (p.vertices, c)) }
    let mut shares = vec![0; parts.len()];
    while let Some(id) = pop(&mut heap) {
        let own = parts[id as usize];
        if own.size == 0 { continue }
        let list: Vec<u32> = members(parts, id).collect();
        for &c in &list { parts[c as usize].group = NONE }
        if own.size >= TARGET { continue }

        let borders = || list.iter().flat_map(|&c| near.of(c));
        for &(c, share) in borders() {
            let other = parts[c as usize].group;
            if other != NONE { shares[other as usize] += share }
        }
        let edge = 1.0 / (own.vertices as f32).sqrt();
        let mut best = (0.0, NONE, 0);
        for &(c, _) in borders() {
            let other = parts[c as usize].group;
            if other == NONE { continue }
            let share = std::mem::take(&mut shares[other as usize]);
            let p = &parts[other as usize];
            if share == 0 || own.size + p.size > MOST { continue }
            let score = share as f32 * (edge + 1.0 / (p.vertices as f32).sqrt()) * (1.0 + 0.4 * closeness(own.sphere, p.sphere));
            if score > best.0 { best = (score, other, share) }
        }
        let (_, other, share) = best;
        if other == NONE { continue }
        parts[*list.last().unwrap() as usize].next = other;
        let p = parts[other as usize];
        parts[other as usize].size = 0;
        let vertices = own.vertices + p.vertices;
        let all = &mut parts[id as usize];
        all.size += p.size;
        all.vertices = if vertices > share { vertices - share } else { 1 };
        all.sphere = around(own.sphere, p.sphere);
        push(&mut heap, (all.vertices, id));
        let list: Vec<u32> = members(parts, id).collect();
        for c in list { parts[c as usize].group = id }
    }
}

/// Merges groups that stayed small with whatever is near.
fn gather(parts: &mut [Part], order: &mut [u32]) {
    let count = order.len();
    if count > LEAF && order.iter().map(|&c| parts[c as usize].size).sum::<u32>() > MOST {
        // Splits where the centres vary most, with Welford's algorithm.
        let (mut mean, mut spread) = (V::ZERO, V::ZERO);
        for (i, &c) in order.iter().enumerate() {
            let p = parts[c as usize].sphere.truncate();
            let delta = p - mean;
            mean += delta * (1.0 / (i + 1) as f32);
            spread += delta * (p - mean);
        }
        let [x, y, z] = spread.xyz();
        let axis = if x >= y && x >= z { 0 } else if y >= z { 1 } else { 2 };
        let mut middle = 0;
        for i in 0..count {
            order.swap(middle, i);
            middle += (parts[order[middle] as usize].sphere.lane(axis) < mean.lane(axis)) as usize;
        }
        if middle <= LEAF / 2 || count - middle <= LEAF / 2 { middle = count / 2 }
        let (low, high) = order.split_at_mut(middle);
        gather(parts, low);
        return gather(parts, high);
    }
    for &id in &*order {
        let own = parts[id as usize];
        if own.size == 0 || own.size >= TARGET { continue }
        let mut best = (-1.0, NONE);
        for &other in &*order {
            let p = &parts[other as usize];
            if other == id || p.size == 0 || own.size + p.size > MOST { continue }
            let score = closeness(own.sphere, p.sphere);
            if score > best.0 { best = (score, other) }
        }
        if best.1 == NONE { continue }
        let tail = members(parts, best.1).last().unwrap();
        parts[tail as usize].next = id;
        parts[id as usize].size = 0;
        let into = &mut parts[best.1 as usize];
        into.size += own.size;
        into.sphere = around(into.sphere, own.sphere);
    }
}
