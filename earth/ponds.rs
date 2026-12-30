//! Takes away the ponds of fish and salt and the flooded fields that no book of lakes knows. Straight sides, right corners and dikes tell them from natural lakes,
//! and what lies beside them. `ponds-judge` learned that once from countries full of the ones and of the others, which the edits name (`people`, `wild`), for there
//! nearly all go or none. They also list lone ponds, found by eye (`basin`), and true lakes that people cut up into ponds (`whole`).
//!
//! The judge is 120 trees of 31 nodes: the feature that a node asks for, or -1 in a leaf; the most with which one goes on to the next node, or what the leaf adds to
//! the logarithm of the odds; and the node to go to with more.
use super::{edits::{self, Edit}, grid::{self, Bits, Runs}, ground::*, lakes::{self, Book, Pieces, STRAY, View}, store};
use crate::catalog::par;
use std::{collections::{HashMap, HashSet}, f64::consts::PI, mem};

/// Samples that a pond has, and around a patch in which it lies whole.
const LEAST: usize = 16;
const RIM: i32 = 300;
/// Samples in which lakes tell of each other, though the less of one the broader it is than so many.
const NEAR: i32 = 300;
const BROAD: f64 = 70.0;
/// The logarithm of the odds from which one is taken for people's, and how much more it takes if it has more samples than that, or if a book has it as natural.
const SURE: f64 = 1.0;
const LARGE: usize = 2000;
const MORE: f64 = 1.3;
/// Ponds side by side up to which they leave a valley, not a plain.
const FEW: usize = 3;
/// Samples that no pond has.
const MOST: usize = 300_000;
/// Samples about the place of a `whole` lake in which it lies, with whole words of bits to a row.
const WHOLE: i32 = 928;
/// Samples from a known field of ponds in which its smaller pools lie.
const OUTER: usize = 8;
/// Samples from a `basin` within which its lake has its middle.
const NIGH: f64 = 4.0;
/// Beyond lie none, only lakes of the thaw with straight sides, nor in the plains of ponds that ice sheets left.
const NORTH: f64 = 58.0;
/// Samples about a lake that tell of it, and in which the streams about a drained one are looked for.
const SHORE: i32 = 16;
const ROOM: i32 = lakes::SHORE as i32 + 4;

/// A lake: its first sample, its box, how many samples it has, and the logarithm of the odds that it is people's by its form.
#[derive(Clone, Copy)] struct Lake { first: At, bounds: [i32; 4], size: usize, odds: f64 }
impl Lake { fn middle(&self) -> At { let b = self.bounds; [b[0] + b[2] >> 1, b[1] + b[3] >> 1] } }

/// The middles of the sides of the samples around a mask with an empty rim, once around.
fn edge(own: &[bool], w: usize) -> Vec<[f64; 2]> {
    let first = own.iter().position(|&o| o).unwrap();
    let ([mut x, mut y], [mut dx, mut dy], mut out) = ([(first % w) as i32, (first / w) as i32], [1i32, 0i32], Vec::new());
    let (begin, own) = ([x, y], |x: i32, y: i32| own[y as usize * w + x as usize]);
    loop {
        out.push([x as f64 + 0.5 * dx as f64, y as f64 + 0.5 * dy as f64]);
        (x, y) = (x + dx, y + dy);
        let [left, right] = [own(x + (dx - dy - 1 >> 1), y + (dy + dx - 1 >> 1)), own(x + (dx + dy - 1 >> 1), y + (dy - dx - 1 >> 1))];
        if !left { (dx, dy) = (-dy, dx) } else if right { (dx, dy) = (dy, -dx) }
        if [x, y] == begin && dx == 1 { return out }
    }
}
/// The points of a closed line that keep it within a sample if the way between them is straight.
fn corners(p: &[[f64; 2]]) -> Vec<usize> {
    let (n, mut keep, mut far, mut most) = (p.len(), vec![false; p.len() + 1], 0, 0.0);
    for (k, q) in p.iter().enumerate() { let d = (q[0] - p[0][0]).powi(2) + (q[1] - p[0][1]).powi(2); if d > most { (far, most) = (k, d) } }
    (keep[0], keep[far]) = (true, true);
    let mut todo = vec![(0, far), (far, n)];
    while let Some((a, b)) = todo.pop() {
        let ([ax, ay], end) = (p[a], p[b % n]);
        let (ux, uy) = (end[0] - ax, end[1] - ay);
        let (long, mut most, mut at) = ((ux * ux + uy * uy).sqrt(), 1.0, None);
        for k in a + 1..b {
            let (x, y) = (p[k][0] - ax, p[k][1] - ay);
            let off = if long > 1e-6 { (ux * y - uy * x).abs() / long } else { (x * x + y * y).sqrt() };
            if off > most { (most, at) = (off, Some(k)) }
        }
        if let Some(at) = at { keep[at] = true; todo.push((a, at)); todo.push((at, b)) }
    }
    (0..n).filter(|&k| keep[k]).collect()
}
/// The sides of the least rectangle that holds a line, by steps of two degrees, the longer one first.
fn boxed(p: &[[f64; 2]]) -> [f64; 2] {
    let (mut best, mut out) = (f64::INFINITY, [0.0; 2]);
    for a in (0..90).step_by(2) {
        let (s, c) = (a as f64).to_radians().sin_cos();
        let span = |f: &dyn Fn(&[f64; 2]) -> f64| p.iter().map(f).fold(f64::NEG_INFINITY, f64::max) - p.iter().map(f).fold(f64::INFINITY, f64::min);
        let (wide, high) = (span(&|q| q[0] * c + q[1] * s), span(&|q| q[1] * c - q[0] * s));
        if wide * high < best { (best, out) = (wide * high, [wide.max(high), wide.min(high)]) }
    }
    out
}

/// What the form of a lake tells the judge, by a raster with its samples and `SHORE` more on all sides, the heights there, and whether they are land.
fn form(own: &[bool], z: &[f32], land: &[bool], w: usize, size: usize) -> [f64; 17] {
    let (h, n, more) = (own.len() / w, size as f64, SHORE as f64 - 1.0);
    let line: Vec<[f64; 2]> = edge(own, w).into_iter().map(|p| p.map(|v| v - more)).collect();  // The judge learned from boxes with a rim of one sample.
    let holes = (grid::filled(own, w).iter().filter(|&&f| f).count() - size) as f64;
    // Its sides by length and way: how long all are, how far they agree but for quarter turns, how many right corners they form, and how much leads along the lesser of
    // the two directions.
    let v = corners(&line);
    let after = |k: usize| (k + 1) % v.len();
    let side = |k: usize| { let (a, b) = (line[v[k]], line[v[after(k)]]); let [x, y] = [b[0] - a[0], b[1] - a[1]]; [(x * x + y * y).sqrt(), y.atan2(x)] };
    let sides: Vec<[f64; 2]> = (0..v.len()).map(side).collect();
    let sum = |f: &dyn Fn(&[f64; 2]) -> f64| sides.iter().map(f).sum::<f64>();
    let (long, c, s) = (sum(&|s| s[0]), sum(&|s| s[0] * (4.0 * s[1]).cos()), sum(&|s| s[0] * (4.0 * s[1]).sin()));
    let turn = |a: f64, b: f64| ((b - a + PI).rem_euclid(2.0 * PI) - PI).abs();
    let right = (0..v.len()).map(|k| (sides[k], sides[after(k)])).filter(|(a, b)| a[0].min(b[0]) >= 5.0 && (turn(a[1], b[1]) - PI / 2.0).abs() < 0.22).count();
    let along = sum(&|q| q[0] * (q[1] - s.atan2(c) / 4.0).cos().powi(2)) / long;
    let mut order: Vec<f64> = sides.iter().map(|s| s[0]).collect();
    order.sort_by(|a, b| b.total_cmp(a));
    let [wide, high] = boxed(&line);
    // What stands at the shore, and behind that, before each sample of the edge.
    let (far, near) = grid::nearest(|a| own[a], w, h);
    let level = grid::median(&mut (0..own.len()).filter(|&a| own[a]).map(|a| z[a]).collect::<Vec<_>>());
    let (mut top, mut behind) = (vec![f32::NEG_INFINITY; own.len()], vec![(0.0f64, 0u32); own.len()]);
    let [mut rim, mut other] = [(); 2].map(|_| vec![false; own.len()]);
    for a in 0..own.len() {
        let at = near[a] as usize;
        match far[a] {
            1..=10 if land[a] => top[at] = top[at].max(z[a]),
            31..=90 if land[a] => { behind[at].0 += z[a] as f64; behind[at].1 += 1 }
            4..=30 if !land[a] => other[at] = true,
            _ => {}
        }
        if far[a] == 1 { rim[at] = true }
    }
    let count = |some: &[bool]| some.iter().filter(|&&v| v).count() as f64;
    let both: Vec<(f32, f64)> = top.iter().zip(&behind).filter(|(t, b)| t.is_finite() && b.1 > 0).map(|(&t, b)| (t, b.0 / b.1 as f64)).collect();
    let share = |some: &dyn Fn(&(f32, f64)) -> bool| both.iter().filter(|b| some(b)).count() as f64 / both.len().max(1) as f64;
    let (dike, under) = (share(&|b| b.0 as f64 - b.1 >= 3.0), share(&|b| b.1 < level as f64 - 1.0));
    let bank = if both.is_empty() { 0.0 } else { (grid::median(&mut both.iter().map(|b| b.0).collect::<Vec<_>>()) - level) as f64 };
    let mut crest: Vec<f32> = top.iter().filter(|t| t.is_finite()).map(|t| t - level).collect();
    crest.sort_by(f32::total_cmp);
    // Between two of them as numpy has it to the last bit, for the trees part some lakes that finely.
    let at = |share: f64| {
        let k = (crest.len() - 1) as f64 * share;
        let (a, b, t) = (crest[k as usize], crest[k.ceil() as usize], k.fract());
        if t >= 0.5 { b as f64 - (b - a) as f64 * (1.0 - t) } else { a as f64 + (b - a) as f64 * t }
    };
    let even = if crest.is_empty() { 0.0 } else { at(0.8) - at(0.2) };
    let (root, unit, sides) = (n.sqrt(), UNIT as f64, v.len() as f64);
    [n.ln(), holes / n, sides / long.sqrt(), sum(&|s| if s[0] >= 8.0 { s[0] } else { 0.0 }) / long, c.hypot(s) / long, right as f64 / sides,
        order.iter().take(4).sum::<f64>() / long, along.min(1.0 - along), long / root, order[0] / root, (n + holes) / (wide * high), wide / high.max(1.0),
        dike, under, bank / unit, even / unit, count(&other) / count(&rim)]
}
/// The logarithm of the odds that a lake is people's by its form, a thousand to one at most.
fn odds(trees: &[f64], form: &[f64; 17]) -> f64 {
    let leaf = |t: &[f64]| { let mut k = 0; while t[k] >= 0.0 { k = if form[t[k] as usize] <= t[k + 1] { k + 3 } else { 3 * t[k + 2] as usize } } t[k + 1] };
    trees.chunks_exact(31 * 3).map(leaf).sum::<f64>().clamp(-6.907, 6.907)
}

/// The samples of the lake that some lie in, as far as a box reaches.
fn lake_of(s: &mut Sight, first: impl Iterator<Item = At>, within: [i32; 4]) -> impl Iterator<Item = At> {
    s.spread(first.map(|at| Cell { at, code: 0, kind: LAKE, far: 0 }), within, MOST, false, |_, _, kind| kind == LAKE).into_iter().map(|c| c.at)
}
/// The lakes whose first sample lies in a patch.
fn lakes_of(e: &Earth, trees: &[f64], key: usize) -> Vec<Lake> {
    let (x, y) = place(key);
    let Some(p) = e.patch(x, y) else { return Vec::new() };
    let ([x, y], n, runs, mut s, mut out) = ([x, y].map(|v| v * N as i32), N as i32, Runs::new(p.all(), LAKE, N, false), Sight::new(e), Vec::new());
    let inside = |i: i32, j: i32| (x..x + n).contains(&i) && (y..y + n).contains(&j);
    // By their runs: the row, the first column and the one past the last.
    let mut parts: Vec<Vec<[i32; 3]>> = vec![Vec::new(); runs.count + 1];
    for j in 0..N { for r in runs.row(j) { parts[r[2] as usize].push([y + j as i32, x + r[0] as i32, x + r[1] as i32]) } }
    for k in 1..parts.len() {
        let mut own = mem::take(&mut parts[k]);
        let count = |own: &[[i32; 3]]| own.iter().map(|r| r[2] - r[1]).sum::<i32>() as usize;
        if own.is_empty() || count(&own) > MOST { continue }
        if own.iter().any(|r| r[0] == y || r[0] == y + n - 1 || r[1] == x || r[2] == x + n) {
            // It may go on in other patches, and come back from there.
            let first = own.iter().flat_map(|r| (r[1]..r[2]).map(|i| [i, r[0]]));
            let mut cells: Vec<At> = lake_of(&mut s, first, [i32::MIN, i32::MIN, i32::MAX, i32::MAX]).map(|[i, j]| [j, i]).collect();
            if cells.len() >= MOST { continue }
            cells.sort_unstable();
            for &[j, i] in &cells { if inside(i, j) { parts[runs.at((i - x) as usize, (j - y) as usize) as usize].clear() } }
            if !inside(cells[0][1], cells[0][0]) { continue }
            own.clear();
            for [j, i] in cells { match own.last_mut() { Some(r) if r[0] == j && r[2] == i => r[2] += 1, _ => own.push([j, i, i + 1]) } }
        }
        let size = count(&own);
        if size < LEAST { continue }
        let (south, north) = (own[0][0], own[own.len() - 1][0] + 1);
        let (west, east) = own.iter().fold((i32::MAX, i32::MIN), |(a, b), r| (a.min(r[1]), b.max(r[2])));
        let mut lake = Lake { first: [own[0][1], own[0][0]], bounds: [west, south, east, north], size, odds: 0.0 };
        // Seen as a whole from the patch of its middle.
        let from = lake.middle().map(|v| v.div_euclid(n) * n - RIM + ROOM);
        if west < from[0] || south < from[1] || east > from[0] + n + 2 * (RIM - ROOM) || north > from[1] + n + 2 * (RIM - ROOM) { continue }
        let (w, h) = ((east - west + 2 * SHORE) as usize, (north - south + 2 * SHORE) as usize);
        let (mut mine, mut z, mut land) = (vec![false; w * h], Vec::with_capacity(w * h), Vec::with_capacity(w * h));
        for r in &own { let a = ((r[0] - south + SHORE) * w as i32 + r[1] - west + SHORE) as usize; mine[a..a + (r[2] - r[1]) as usize].fill(true) }
        for j in south - SHORE..north + SHORE {
            for i in west - SHORE..east + SHORE { let (code, kind) = s.at([i, j]); z.push(code as f32); land.push(kind == LAND) }
        }
        lake.odds = odds(trees, &form(&mine, &z, &land, w, size));
        out.push(lake);
    }
    out
}

/// Lakes by the squares of `NEAR` samples that their middles lie in.
struct About<'a> { lakes: &'a [Lake], held: HashMap<At, Vec<u32>> }
impl<'a> About<'a> {
    fn new(lakes: &'a [Lake]) -> Self {
        let mut held: HashMap<At, Vec<u32>> = HashMap::new();
        for (k, l) in lakes.iter().enumerate() { held.entry(l.middle().map(|v| v / NEAR)).or_default().push(k as u32) }
        About { lakes, held }
    }
    /// Those with their middle no farther from a place than `NEAR` samples, and how far.
    fn to(&self, at: [f64; 2]) -> impl Iterator<Item = (usize, f64)> {
        let far = move |k: usize| { let m = self.lakes[k].middle(); (m[0] as f64 - at[0]).hypot(m[1] as f64 - at[1]) };
        about(at.map(|v| v as i32 / NEAR), 1).filter_map(|c| self.held.get(&c)).flatten().map(move |&k| (k as usize, far(k as usize))).filter(|l| l.1 <= NEAR as f64)
    }
}

/// The lake that stands about a place of the list, and what the rules before left of the one that satellites saw there, by their first samples: one whose form has
/// changed since has its middle elsewhere, and goes unless it may be part of a true lake now.
fn remains(e: &Earth, at: At) -> Vec<At> {
    let (mut now, mut was, within) = (Sight::new(e), Sight::first(e), [at[0] - RIM, at[1] - RIM, at[0] + RIM, at[1] + RIM]);
    let far = |q: &At| ((q[0] - at[0]) as f64).hypot((q[1] - at[1]) as f64);
    let old = about(at, 3).filter(|q| far(q) < NIGH && was.at(*q).1 == LAKE).min_by(|a, b| far(a).total_cmp(&far(b)));
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for q in old.map_or(Vec::new(), |q| lake_of(&mut was, [q].into_iter(), within).collect()).into_iter().chain([at]) {
        if now.at(q).1 != LAKE || seen.contains(&q) { continue }
        let cells: Vec<At> = lake_of(&mut now, [q].into_iter(), within).collect();
        out.extend(cells.iter().copied().min_by_key(|c| (c[1], c[0])));
        seen.extend(cells);
    }
    out
}

fn regions<'a>(lines: impl Iterator<Item = &'a Edit>) -> impl Fn([f64; 2]) -> bool {
    let boxes: Vec<_> = lines.map(|l| [0, 1, 2, 3].map(|k| l.number(k))).collect();
    move |[y, x]| boxes.iter().any(|b| b[0] < y && y < b[1] && b[2] < x && x < b[3])
}

/// Which of the lakes about the patches that are due go, by their form and by those of their neighbours. In the countries of the edits nearly all do or none.
fn gone(e: &Earth, book: &Book, edits: &[Edit], lakes: &[Lake], spared: &HashSet<At>) -> Vec<bool> {
    let (people, wild) = (regions(edits::of(edits, "people")), regions(edits::of(edits, "wild")));
    let (near, root) = (About::new(lakes), |l: &Lake| (l.size as f64).sqrt());
    // Whether it takes more, and whether it stays whatever its form is.
    let known = |l: &Lake| {
        let n = book.owner(l.first[0], l.first[1], 1, 1)[0];
        (l.size >= LARGE || book.kept(n), book.natural(n) || spared.contains(&l.first))
    };
    let mut gone = par::map(lakes.len(), |k| {
        let l = &lakes[k];
        let middle = l.middle().map(|v| v as f64);
        let at = e.globe(middle[0], middle[1]);
        if at[0] >= NORTH || book.ice(at) || wild(at) { return false }
        let (mut sum, mut all) = (0.0, 8.0);
        for (q, _) in near.to(middle) { if q != k { let r = root(&lakes[q]); sum += r * lakes[q].odds; all += r } }
        let sure = l.odds + 3.0 * sum / all * (BROAD / root(l)).min(1.0) - if people(at) { -1.0 } else { SURE };
        sure > 0.0 && { let (more, natural) = known(l); !natural && (!more || sure > MORE) }
    });
    let lone: Vec<[f64; 2]> = edits::of(edits, "basin").map(|l| e.cell(l.number(0), l.number(1))).collect();
    let by_first: HashMap<At, usize> = lakes.iter().enumerate().map(|(k, l)| (l.first, k)).collect();
    let some = par::map(lone.len(), |k| match near.to(lone[k]).min_by(|a, b| a.1.total_cmp(&b.1)) {
        None => Vec::new(),
        Some((q, far)) if far < NIGH => if known(&lakes[q]).1 { Vec::new() } else { vec![q] },
        _ => remains(e, lone[k].map(|v| v as i32)).iter().filter_map(|f| by_first.get(f).copied()).filter(|&q| known(&lakes[q]) == (false, false)).collect(),
    });
    for q in some.into_iter().flatten() { gone[q] = true }
    gone
}

/// Makes a lake of all the ponds about a place and of the dikes between them. Gives its samples too.
fn whole(e: &Earth, book: &Book, (at, islands): ([f64; 2], bool)) -> (Vec<(usize, Change)>, Vec<At>) {
    let ([x, y], r) = (at.map(|v| v as i32), WHOLE);
    let mut own = View::new(e, book, e.seen(x - r, y - r, x + r, y + r));
    let (w, h) = (own.w, own.h);
    let (parts, _) = grid::label(|a| own.kind[a] == LAKE, w, h, false);
    let far = |a: usize| (a % w).abs_diff(w / 2).pow(2) + (a / w).abs_diff(h / 2).pow(2);
    let Some(near) = (0..w * h).filter(|&a| parts[a] > 0).min_by_key(|&a| far(a)) else { return Default::default() };
    let lake = |a: usize| parts[a] == parts[near];
    let level = grid::median(&mut (0..w * h).filter(|&a| lake(a)).map(|a| own.code[a] as f32).collect::<Vec<_>>()) as u16;
    let mut closed = lakes::closed(&(0..w * h).map(lake).collect::<Vec<_>>(), w);
    if islands {
        // A low island has a compact core of four by four squares. A narrow one may still rise well above the dikes.
        let high = |a: usize| own.kind[a] == LAND && own.code[a] as i32 > level as i32 + 7 * UNIT;
        let shore = lakes::grown(&(0..w * h).map(high).collect::<Vec<_>>(), w);
        let land = Bits::of(&own.kind, w, |k| k == LAND);
        let core = land.opened();
        let dikes = Bits::mix([&land, &Bits::of(&closed, w, |b| b)], |[l, c]| l & c);
        for part in dikes.parts(false) {
            let island = 3 * part.iter().filter(|&&a| core.has(a as usize)).count() >= part.len();
            for a in part { if island || shore[a as usize] { closed[a as usize] = false } }
        }
    }
    let some: Vec<usize> = (0..w * h).filter(|&a| closed[a] && (own.kind[a] == LAND || own.kind[a] == LAKE)).collect();
    for &a in &some { own.new[a] = level; own.kinds[a] = LAKE }
    let samples = some.iter().map(|a| [own.x0 + (a % w) as i32, own.y0 + (a / w) as i32]).collect();
    (own.changes(), samples)
}

/// Ponds in parts that have nothing to do with each other: no two of these share a square of 64 samples or lie in two side by side.
fn apart(ponds: &[Lake]) -> Vec<Vec<Lake>> {
    let squares = |l: &Lake, more: i32| {
        let [x0, y0, x1, y1] = l.bounds.map(|v| v >> 6);
        (y0 - more..=y1 + more).flat_map(move |y| (x0 - more..=x1 + more).map(move |x| [x, y]))
    };
    let (mut held, mut seen, mut out) = (HashMap::<At, Vec<usize>>::new(), vec![false; ponds.len()], Vec::new());
    for (k, l) in ponds.iter().enumerate() { for q in squares(l, 0) { held.entry(q).or_default().push(k) } }
    for first in 0..ponds.len() {
        if mem::replace(&mut seen[first], true) { continue }
        let (mut own, mut at) = (vec![first], 0);
        while at < own.len() {
            for k in squares(&ponds[own[at]], 1).filter_map(|q| held.get(&q)).flatten() { if !mem::replace(&mut seen[*k], true) { own.push(*k) } }
            at += 1;
        }
        own.sort_unstable();
        out.push(own.into_iter().map(|k| ponds[k]).collect());
    }
    out
}

/// Takes away some ponds in and about a patch.
fn drained(e: &Earth, book: &Book, key: usize, ponds: &[Lake], farms: &impl Fn([f64; 2]) -> bool) -> Vec<(usize, Change)> {
    let n = N as i32;
    let (x, y) = { let (x, y) = place(key); (x * n, y * n) };
    // The part about them of the patch and its rim.
    let (from, to) = ([x - RIM, y - RIM], [x + n + RIM, y + n + RIM]);
    let [x0, y0] = [0, 1].map(|c| (ponds.iter().map(|l| l.bounds[c]).min().unwrap() - 2 * ROOM).max(from[c]));
    let [x1, y1] = [0, 1].map(|c| (ponds.iter().map(|l| l.bounds[c + 2]).max().unwrap() + 2 * ROOM).min(to[c]));
    let mut own = View::new(e, book, e.seen(x0, y0, x1, y1));
    let (w, h) = (own.w, own.h);
    let at = |l: &Lake| (l.first[1] - y0) as usize * w + (l.first[0] - x0) as usize;
    let (parts, count) = grid::label(|a| own.kind[a] == LAKE, w, h, false);
    let mut gone = vec![false; count + 1];
    for l in ponds { gone[parts[at(l)] as usize] = true }
    gone[0] = false;
    let closed = lakes::closed(&parts.iter().map(|&p| gone[p as usize]).collect::<Vec<_>>(), w);
    let (groups, many) = grid::label(|a| closed[a] && own.kind[a] != SEA, w, h, true);
    let mut size = vec![0; many + 1];
    for l in ponds { size[groups[at(l)] as usize] += 1 }
    size[0] = 0;  // Closing leaves what lies at the rim of the window in no group.
    if size.iter().any(|&s| s > FEW) {
        // Among known fish ponds a grid often breaks up into waters too small to judge.
        let mut small: Vec<bool> = grid::sizes(&parts, count).iter().enumerate().map(|(k, &s)| k > 0 && (s as usize) < LEAST).collect();
        let mut fields: Vec<bool> = parts.iter().zip(&groups).map(|(&p, &g)| (small[p as usize] || gone[p as usize]) && size[g as usize] > FEW).collect();
        let mut farm = vec![false; many + 1];
        for l in ponds {
            let (g, [i, j]) = (groups[at(l)] as usize, l.middle());
            if size[g] > FEW && !farm[g] { farm[g] = farms(e.globe(i as f64, j as f64)) }
        }
        if farm.contains(&true) {
            let near = grid::grown(&groups.iter().map(|&g| farm[g as usize]).collect::<Vec<_>>(), w, OUTER, true);
            let shore = |a| grid::around(a, w, h).any(|b| matches!(own.kind[b], RIVER | SEA));
            for (a, &p) in parts.iter().enumerate() { if small[p as usize] && (!near[a] || own.owner[a] != 0 || shore(a)) { small[p as usize] = false } }
            for (field, &p) in fields.iter_mut().zip(&parts) { *field |= small[p as usize] }
        }
        own.plain(&fields, |a| (x..x + n).contains(&(x0 + (a % w) as i32)) && (y..y + n).contains(&(y0 + (a / w) as i32)));
    }
    // Few ponds leave a valley, or level ground if they stood above that or at the sea.
    let (boxes, mut done) = (grid::boxes(&groups, w, many), HashSet::new());
    for l in ponds {
        let (group, [i, j]) = (groups[at(l)], l.middle());
        // The patch with the middle of the first one treats them all.
        if group == 0 || size[group as usize] > FEW || !done.insert(group) || !(x..x + n).contains(&i) || !(y..y + n).contains(&j) { continue }
        let [i0, j0, i1, j1] = boxes[group as usize];
        let more = ROOM as usize;
        if x0 + (i0 as i32) < from[0] + ROOM || y0 + (j0 as i32) < from[1] + ROOM || x0 + i1 as i32 > to[0] - ROOM || y0 + j1 as i32 > to[1] - ROOM { continue }
        let (i0, j0, wide, tall) = (i0 - more, j0 - more, i1 - i0 + 2 * more, j1 - j0 + 2 * more);
        let all: Vec<usize> = (0..wide * tall).map(|k| (j0 + k / wide) * w + i0 + k % wide).collect();
        let mine: Vec<bool> = all.iter().map(|&a| groups[a] == group).collect();
        let [two, four, six] = [2, 4, 6].map(|r| grid::grown(&mine, wide, r, true));
        let level = |some: &dyn Fn(usize) -> bool| grid::median(&mut (0..all.len()).filter(|&k| some(k)).map(|k| own.code[all[k]] as f32).collect::<Vec<_>>());
        let (rim, stood) = (level(&|k| six[k] && !two[k] && own.kind[all[k]] == LAND), level(&|k| mine[k] && gone[parts[all[k]] as usize]));
        let heap = rim < stood - UNIT as f32;
        // Lower ground beside one at the sea is a pit, to which no valley leads.
        let pit = |k: usize| !mine[k] && own.code[all[k]] + 2 * (UNIT as u16) < ZERO;
        if heap || stood >= (ZERO - UNIT as u16) as f32 && (0..all.len()).any(pit) {
            let value = lakes::mend(&all.iter().map(|&a| own.new[a] as f32).collect::<Vec<_>>(), if heap { &four } else { &mine }, wide);
            for (k, &a) in all.iter().enumerate().filter(|&(k, &a)| value[k] < f32::INFINITY && (mine[k] || own.kind[a] == LAND)) {
                let v = value[k].round_ties_even() as u16;
                own.new[a] = if heap { v } else { v.min(own.new[a]) };
                own.kinds[a] = LAND;
            }
        } else {
            let cells: Vec<u32> = all.iter().zip(&mine).filter(|(_, m)| **m).map(|(&a, _)| a as u32).collect();
            own.dry(&Pieces { begin: vec![0, cells.len()], all: cells }, &STRAY, &[]);
        }
    }
    own.changes()
}

pub fn run(e: &mut Earth, book: &Book, edits: &[Edit], due: &[usize]) {
    let trees = store::read::<f64>(&e.root, "ponds-judge").expect("the judge of ponds");
    let place = |l: &Edit| e.cell(l.number(0), l.number(1));
    // The patches that hold a sample or one so far from it to a side or a corner.
    let near = |at: At, far: i32| about([0, 0], 1).map(|q| [0, 1].map(|c| (at[c] + far * q[c]) / N as i32)).map(|[x, y]| key(x, y)).collect::<HashSet<_>>();
    // The lakes of the patches that are due and of those beside them, where one may be a pond.
    let lone: HashSet<usize> = edits::of(edits, "basin").map(place).flat_map(|at| near(at.map(|v| v as i32), RIM)).collect();
    let eighth = |k: usize, q: At| e.globe(((8 * (k % GRID) as i32 + q[0]) * N as i32 / 8) as f64, ((8 * (k / GRID) as i32 + q[1]) * N as i32 / 8) as f64);
    let maybe = |k: usize| lone.contains(&k) || about([4, 4], 5).any(|q| { let at = eighth(k, q); at[0] < NORTH && !book.ice(at) });
    let (set, there): (HashSet<usize>, HashSet<usize>) = (due.iter().copied().collect(), e.keys().into_iter().collect());
    let some: HashSet<usize> = due.iter().flat_map(|&k| beside(k)).filter(|k| there.contains(k)).collect();
    let some = nearby(some.into_iter().filter(|&k| maybe(k)));
    let all: Vec<Lake> = par::map(some.len(), |k| lakes_of(e, &trees, some[k])).concat();
    let mut cut: Vec<_> = edits::of(edits, "whole").map(|l| (place(l), l.words.get(2).is_some_and(|w| w == "islands"))).collect();
    cut.retain(|(at, _)| near(at.map(|v| v as i32), WHOLE).iter().any(|k| some.contains(k)));
    let (mut kept, spared): (Vec<_>, Vec<_>) = par::map(cut.len(), |k| whole(e, book, cut[k])).into_iter().unzip();
    let gone = gone(e, book, edits, &all, &spared.concat().into_iter().collect());
    let mut by: HashMap<usize, Vec<Lake>> = HashMap::new();
    for l in all.iter().zip(&gone).filter(|g| *g.1).map(|g| g.0) {
        for key in near(l.first, RIM) { if there.contains(&key) { by.entry(key).or_default().push(*l) } }
    }
    let mut jobs: Vec<(usize, Vec<Lake>)> = Vec::new();
    for (key, mut ponds) in by {
        ponds.sort_unstable_by_key(|l| (l.first[1], l.first[0]));
        // Beyond so many samples from a patch none has a dike in it.
        let (more, from) = (8 + OUTER as i32, [key % GRID, key / GRID].map(|v| (v * N) as i32));
        let touches = |l: &Lake| (0..2).all(|c| l.bounds[c] < from[c] + N as i32 + more && l.bounds[c + 2] > from[c] - more);
        // A patch beside one that is due may treat ponds of that.
        let asked = |l: &Lake| set.contains(&key) || near(l.first, RIM).iter().any(|k| set.contains(k));
        jobs.extend(apart(&ponds).into_iter().filter(|p| p.iter().any(touches) && p.iter().any(asked)).map(|p| (key, p)));
    }
    jobs.sort_by_key(|j| (j.0, j.1[0].first[1], j.1[0].first[0]));
    let farms = regions(edits::of(edits, "people").filter(|l| lakes::ponded(l)));
    let mut told = par::map(jobs.len(), |k| drained(e, book, jobs[k].0, &jobs[k].1, &farms));
    // Where two patches tell of a sample the first one counts, and true lakes before both.
    told.reverse();
    told.append(&mut kept);
    // Filling these earlier would join the ponds outside their basin to the lake.
    told.extend(edits::of(edits, "fill").filter(|l| lakes::ponded(l)).map(|l| lakes::full(e, l)));
    e.put(told, &set);
}
