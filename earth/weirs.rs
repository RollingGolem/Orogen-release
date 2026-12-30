//! Gives the valleys back that dams in great rivers drowned, where the book of the lakes does not tell how far. Where wide water that hardly rises for a
//! kilometre and more falls by 6 m within two samples, it falls over a dam, or else over the rocks of a `fall` of the edits. And where no glacier dug lakes
//! one whose shore drops as steeply to lower ground stands behind a dam or on a heap. Two great falls that the radar smeared get their step back, and
//! lakes that it saw at another time their level.
use super::{edits::{self, Edit}, grid, ground::*, lakes::{self, Book, Fact, STRAY, View}};
use crate::catalog::par;
use std::{cmp::Reverse, collections::{HashMap, HashSet}, f64::consts::PI};

/// What tells a dam from one water to another and from a lake to dry ground, what is no step, and how much higher than at its dam a pool ends.
const STEP: i32 = 6 * UNIT;
const HANG: i32 = 8 * UNIT;
const SAME: i32 = UNIT;
const RISE: f64 = 2.0 * UNIT as f64;
/// But no river falls less than 10 cm in a kilometre, and no more seems to in a pool.
const SLOPE: f64 = 0.1 * UNIT as f64 * CELL / 1000.0;
/// Samples about a patch in which its pools are looked at, that a pool is long and has at least, and that a lake has.
const RIM: i32 = 1024;
const LONG: u32 = 16;
const LARGE: usize = 200;
const SMALL: usize = 12;
/// Samples that a lake has at least where most are natural, no farther from the equator than as many degrees, and at most anywhere.
const WILD: usize = 60;
const GREAT: usize = 50_000;
const MOST: usize = 4_000_000;
/// Samples about a true fall in which no step is a dam's, between a canal and its river, and from a dam in which its pool is looked for.
const FAR: f64 = 32.0;
const BESIDE: u32 = 30;
const REACH: i32 = 4000;
/// Degrees north from where on no small lake is people's, and the mask lacks waters.
const NORTH: f64 = 58.0;

fn wet(kind: u8) -> bool { kind == LAKE || kind == RIVER }
fn code(metres: f64) -> f64 { (metres - FLOOR as f64) * UNIT as f64 + 1.0 }
fn apart(a: At, b: [f64; 2]) -> f64 { (a[0] as f64 - b[0]).hypot(a[1] as f64 - b[1]) }
/// By how much the lowest water two samples about some lies lower than it, or the lowest ground about a lake, where that tells a step: by 0 on its lower side.
fn step(s: &mut Sight, at: At) -> Option<(Cell, i32)> {
    let (code, kind) = s.at(at);
    if !wet(kind) { return None }
    let mut fall = None;
    for q in about(at, 2) {
        let (below, what) = s.at(q);
        let down = code - below;
        if wet(what) && down.abs() >= STEP || what == LAND && kind == LAKE && down >= HANG { fall = fall.max(Some(down.max(0))) }
    }
    fall.map(|f| (Cell { at, code, kind, far: 0 }, f))
}
/// Whether any of 64 samples in a row lies at a step, without its patches' neighbours.
fn steep(p: &Patch, a: usize) -> bool {
    let row = |a: usize| -> (&[u16; 64], &[u8; 64]) { (p.codes(a, 64).first_chunk().unwrap(), p.kinds(a, 64).first_chunk().unwrap()) };
    let (c, k) = row(a);
    (0..25).filter(|o| *o != 12).any(|o| {
        let ((d, q), mut any) = (row(a + o / 5 * N + o % 5 - 2 * N - 2), false);
        for i in 0..64 {
            let down = c[i] as i32 - d[i] as i32;
            any |= (k[i] >= LAKE) & ((q[i] >= LAKE) & (down.abs() >= STEP) | (q[i] == LAND) & (k[i] == LAKE) & (down >= HANG))
        }
        any
    })
}
/// The water within a dozen samples of a step up which its level goes, for the radar smears a step.
fn climbed(s: &mut Sight, first: impl Iterator<Item = Cell>, within: [i32; 4]) -> Vec<Cell> {
    s.spread(first, within, usize::MAX, true, |c, code, kind| c.far < 12 && wet(kind) && code >= c.code - SAME)
}
/// The water that joins some that stands so high without a step, and is no higher, or hardly so far away.
fn pool(s: &mut Sight, near: &[Cell], level: f64, within: [i32; 4], most: usize) -> Vec<Cell> {
    let first = near.iter().filter(|c| c.code as f64 >= level - SAME as f64).copied();
    s.spread(first, within, most, true, |c, code, kind| wet(kind) && (code - c.code).abs() <= SAME && code as f64 <= level + RISE + SLOPE * c.far as f64)
}
/// The middle height of the land that touches some water.
fn bank(s: &mut Sight, cells: &[Cell]) -> Option<f64> {
    let (mut seen, mut codes) = (Vec::new(), Vec::new());
    for at in cells.iter().flat_map(|c| about(c.at, 1)) { let (code, kind) = s.at(at); if kind == LAND && s.mark(at) { seen.push(at); codes.push(code as f32) } }
    for at in seen { s.forget(at) }
    (!codes.is_empty()).then(|| grid::median(&mut codes) as f64)
}

/// A step down from water behind which something is dammed: where, how high that stands, by how much lower what is below, and how long the pool is.
#[derive(Clone, Copy)] struct Step { at: At, level: f64, fall: f64, far: u32 }

/// The samples of steps in parts, whose squares of five samples touch each other.
fn parts(marks: Vec<(Cell, i32)>) -> Vec<Vec<(Cell, i32)>> {
    fn top(up: &mut [usize], mut k: usize) -> usize { while up[k] != k { up[k] = up[up[k]]; k = up[k] } k }
    let mut up: Vec<usize> = (0..marks.len()).collect();
    for a in 0..marks.len() {
        for b in (0..a).rev() {
            let [x, y] = [0, 1].map(|k| (marks[a].0.at[k] - marks[b].0.at[k]).abs());
            if y > 5 { break }
            if x <= 4 || x == 5 && y <= 4 { let (p, q) = (top(&mut up, a), top(&mut up, b)); up[p.max(q)] = p.min(q) }
        }
    }
    let mut out: Vec<Vec<(Cell, i32)>> = vec![Vec::new(); marks.len()];
    for (k, m) in marks.into_iter().enumerate() { out[top(&mut up, k)].push(m) }
    out.retain(|p| !p.is_empty());
    out
}

/// The steps down from the waters of a patch behind which something is dammed, and whether another may be one yet once what lies about it has changed.
fn found(e: &Earth, book: &Book, falls: &[[f64; 2]], rising: &[Vec<f64>], key: usize) -> (Vec<Step>, bool) {
    let (x, y) = place(key);
    let Some(p) = e.patch(x, y) else { return Default::default() };
    let ([x, y], n, mut s, mut marks, mut open) = ([x, y].map(|v| v * N as i32), N as i32, Sight::new(e), Vec::new(), false);
    for a in (0..N * N).step_by(64) {
        let inner = (2..N - 2).contains(&(a / N)) && (64..N - 64).contains(&(a % N));
        if p.kinds(a, 64).iter().fold(0, |a, &b| a.max(b)) < LAKE || inner && !steep(&p, a) { continue }
        marks.extend((a..a + 64).filter_map(|a| step(&mut s, [x + (a % N) as i32, y + (a / N) as i32])));
    }
    let within = [x - RIM, y - RIM, x + n + RIM, y + n + RIM];
    let steps = parts(marks).into_iter().filter_map(|part| {
        let most = part.iter().map(|m| m.1).max()? as f64;
        let some: Vec<(Cell, i32)> = part.into_iter().filter(|m| m.1 as f64 >= (0.6 * most).max(STEP as f64)).collect();
        let low = some.iter().map(|(c, fall)| c.code - fall).min()? as f64;
        let middle = [0, 1].map(|k| some.iter().map(|m| m.0.at[k] as f64).sum::<f64>() / some.len() as f64);
        let at = some.iter().map(|m| m.0.at).min_by(|&a, &b| apart(a, middle).total_cmp(&apart(b, middle)))?;
        if falls.iter().any(|&f| apart(at, f) < FAR) { return None }
        let near = climbed(&mut s, some.iter().map(|m| m.0), within);
        let level = grid::percentile(&mut near.iter().map(|c| c.code as f32).collect::<Vec<_>>(), 90.0) as f64;
        let fall = level - low;
        if level < code(4.0) && low < code(-2.0) { return None }  // What the sea reaches, beside a pit.
        let place = e.globe(at[0] as f64, at[1] as f64);
        if rising.iter().any(|r| r[0] < place[0] && place[0] < r[1] && r[2] < place[1] && place[1] < r[3]) { return None }
        open = true;
        // A lake that is too great shows soon, for a search goes on to the nearest first.
        let lakes = |cells: &[Cell]| 2 * cells.iter().filter(|c| c.kind == LAKE).count() >= cells.len();
        let mut cells = pool(&mut s, &near, level, within, 2 * GREAT);
        if cells.len() >= 2 * GREAT { if lakes(&cells) { return None } cells = pool(&mut s, &near, level, within, MOST) }
        let (size, far, step) = (cells.len(), cells.iter().map(|c| c.far).max()?, |far| Some(Step { at, level, fall, far }));
        if !lakes(&cells) {
            let past = cells.iter().filter(|c| (c.code as f64) < level - 2.0 * SAME as f64).count();
            return if far < LONG || size < LARGE || 10 * past >= size { None } else { step(far) }
        }
        if size < SMALL || size > GREAT || fall < HANG as f64 && (size < LARGE || 2 * far < LONG) { return None }
        let few = book.share(place) < 0.85;
        if !few && (size < WILD || place[0].abs() > WILD as f64) || book.ice(place) || fall < HANG as f64 && !few { return None }
        if bank(&mut s, &cells).is_some_and(|b| b - level < -SAME as f64) { return None }  // No wall holds it: the radar saw the tops of trees over it.
        if book.carved(place, metres(level as u16), 1300.0) { None } else { step(far) }
    }).collect();
    (steps, open)
}

/// What becomes of the pool above a step, if it is no natural lake.
fn drained(e: &Earth, book: &Book, &Step { at, level, fall, .. }: &Step) -> Vec<(usize, Change)> {
    let (mut s, unit) = (Sight::new(e), UNIT as f64);
    let within = [at[0] - REACH, at[1] - REACH, at[0] + REACH, at[1] + REACH];
    let first: Vec<Cell> = about(at, 12).filter_map(|q| step(&mut s, q)).map(|m| m.0).filter(|c| c.code as f64 >= level - fall / 2.0).collect();
    let near = climbed(&mut s, first.into_iter(), within);
    if !near.iter().any(|c| c.code as f64 >= level - SAME as f64) { return Vec::new() }  // Another pool stands at the middle of the step.
    let mut cells = pool(&mut s, &near, level, within, MOST);
    cells.extend(near);
    drop(s);
    let more = lakes::SHORE as i32 + 8;
    let span = |k: usize| cells.iter().map(|c| c.at[k]).fold((i32::MAX, i32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let ((x0, x1), (y0, y1)) = (span(0), span(1));
    let mut own = View::new(e, book, e.seen(x0 - more, y0 - more, x1 + more + 1, y1 + more + 1));
    let (w, n) = (own.w, own.code.len());
    let mut lake = vec![false; n];
    for c in &cells { lake[(c.at[1] - own.y0) as usize * w + (c.at[0] - own.x0) as usize] = true }
    let count = |some: &dyn Fn(usize) -> bool| (0..n).filter(|&a| some(a)).count();
    let canal = 2 * count(&|a| lake[a] && own.kind[a] == RIVER) > count(&|a| lake[a]);
    // Its rim too, whose level the radar mixed with that of the ground.
    let (low, high) = (level - fall + 2.0 * SAME as f64, level + STEP as f64);
    for _ in 0..4 {
        let more = grid::grown(&lake, w, 1, true);
        for a in 0..n { lake[a] |= more[a] && wet(own.kind[a]) && own.code[a] as f64 > low && own.code[a] as f64 <= high }
    }
    let cells: Vec<u32> = (0..n as u32).filter(|&a| lake[a as usize]).collect();
    let (size, place) = (cells.len(), e.globe(at[0] as f64, at[1] as f64));
    let share = |some: &dyn Fn(usize) -> bool| cells.iter().filter(|&&a| some(a as usize)).count() as f64 / size as f64;
    if place[0] > NORTH {
        // None is dammed there of the waters that the mask lacks.
        let first = e.first_seen(own.x0, own.y0, own.x0 + w as i32, own.y0 + own.h as i32);
        if share(&|a| first.kind[a] == LAND) > 0.5 { return Vec::new() }
    }
    let under: Vec<bool> = (0..n).map(|a| wet(own.kind[a]) && (own.code[a] as f64) < level - fall / 2.0).collect();
    let [two, three, six] = [2, 3, 6].map(|r| grid::grown(&lake, w, r, true));
    let ring = || (0..n).filter(|&a| six[a] && !two[a]);
    let beside = grid::median(&mut ring().filter(|&a| own.kind[a] == LAND).map(|a| own.code[a] as f32).collect::<Vec<_>>()) as f64;
    let (mut made, mut most) = (false, 0);
    if !canal {
        let mut whose: HashMap<u32, usize> = HashMap::new();
        for &a in &cells { *whose.entry(own.owner[a as usize]).or_default() += 1 }
        if share(&|a| book.natural(own.owner[a])) > 0.2 { return Vec::new() }  // Of some lakes the book knows hardly half.
        most = whose.into_iter().max_by_key(|&(k, c)| (c, Reverse(k))).unwrap().0;
        // What no book knows was dammed since the radar flew first, or is a pond, and what one has as natural is so, unless few lakes there are or it falls from
        // one water into another.
        made = most > 0 && book.made(most);
        let (known, falls, share) = (most > 0 && !made, (0..n).any(|a| three[a] && under[a]), book.share(place));
        let middle = [0, 1].map(|k| cells.iter().map(|&a| [a as usize % w, a as usize / w][k] as f64).sum::<f64>() / size as f64);
        let far = cells.iter().map(|&a| ((a as usize % w) as f64 - middle[0]).hypot((a as usize / w) as f64 - middle[1])).fold(0.0, f64::max);
        let round = size as f64 > 0.6 * PI * far * far;  // As craters are.
        let whole = known && (book.kept(most) || !falls && (share >= 0.5 || size > LARGE || fall < 10.0 * unit));
        if beside >= level - 2.0 * unit && !made && (share >= 0.85 || round || whole || most == 0 && size < 2 * SMALL && share >= 0.5) { return Vec::new() }
    }
    let off = grid::nearest(|a| under[a], w, n / w).0;
    let low = ring().filter(|&a| (own.code[a] as f64) < level - 2.0 * unit).count() as f64 > 0.35 * ring().count() as f64;
    if canal && share(&|a| off[a] < BESIDE * BESIDE) > 0.6 && low || beside < level - unit {
        // A canal beside the old river, to which the ground falls away, or a basin that people walled in.
        let value = lakes::mend(&own.code.iter().map(|&c| c as f32).collect::<Vec<_>>(), &two, w);
        for a in 0..n { if value[a] < f32::INFINITY && (lake[a] || own.kind[a] == LAND) { own.new[a] = value[a].round_ties_even() as u16; own.kinds[a] = LAND } }
        return own.changes();
    }
    // It is as long as the wall goes on which has the pool on one side and low ground on the other. The river is as wide as below it.
    let lowest = grid::extreme(&(0..n).map(|a| if lake[a] { u16::MAX } else { own.code[a] }).collect::<Vec<_>>(), w, 4, u16::min);
    let wall: Vec<bool> = (0..n).map(|a| three[a] && !lake[a] && (lowest[a] as f64) < level - 2.0 * unit).collect();
    let wall = grid::grown(&wall, w, 1, true);
    let (parts, count) = grid::label(|a| wall[a], w, n / w, false);
    let from = |a: usize| ((a % w) as f64 + (own.x0 - at[0]) as f64).hypot((a / w) as f64 + (own.y0 - at[1]) as f64);
    let nearest = (0..n).filter(|&a| parts[a] > 0).min_by(|&a, &b| from(a).total_cmp(&from(b)));
    let length = nearest.map_or(0.0, |a| {
        let b = grid::boxes(&parts, w, count)[parts[a] as usize];
        ((b[2] - b[0] - 1) as f64).hypot((b[3] - b[1] - 1) as f64) * CELL
    });
    let shore = lakes::SHORE as f64;
    let wide = if canal || made { (0..n).filter(|&a| under[a] && from(a) < shore).count() as f64 / shore } else { 0.0 };
    let (high, flow) = ([0.4 * fall / unit, fall / unit + 10.0].map(|v| v as f32), (wide * CELL / 7.2).powi(2) as f32);
    let fact = Fact { dam: at.map(|v| v as f32), high, flow, length: length as f32, ..STRAY };
    let pieces = lakes::pieces(&cells, w, &mut own.taken);
    own.dry(&pieces, &fact, book.stood.get(&most).map_or(&[], |s| s));
    if own.kinds.contains(&RIVER) {
        // Where the river lies hardly lower than the pool did it keeps the breadth and the arms of that.
        let (far, near) = grid::nearest(|a| own.kinds[a] == RIVER, w, n / w);
        for a in cells.into_iter().map(|a| a as usize).filter(|&a| own.kind[a] == RIVER && far[a] > 0) {
            let b = near[a] as usize;
            if own.code[a] as f64 - own.new[b] as f64 + 0.35 * (far[a] as f64).sqrt() < 2.0 * unit { own.new[a] = own.new[b]; own.kinds[a] = RIVER }
        }
    }
    own.changes()
}
/// Makes one step of a fall.
fn gathered(e: &Earth, book: &Book, l: &Edit) -> Vec<(usize, Change)> {
    let (at, r) = (e.cell(l.number(0), l.number(1)).map(|v| v as i32), l.number(2) as i32 + 1);
    let mut own = View::new(e, book, e.seen(at[0] - r, at[1] - r, at[0] + r, at[1] + r));
    let below: Vec<usize> = (0..own.code.len()).filter(|&a| wet(own.kind[a]) && (own.code[a] as f64) < code(l.number(3))).collect();
    let low = below.iter().map(|&a| own.code[a]).min();
    for a in below { own.new[a] = low.unwrap() }
    own.changes()
}
/// Gives lakes that the radar saw at low water the level of the others.
fn evened(e: &Earth, book: &Book, l: &Edit) -> Vec<(usize, Change)> {
    let (b, ([x0, y0, x1, y1], here)) = (l.numbers(), lakes::within(e, &l.numbers(), 8));
    let mut own = View::new(e, book, e.seen(x0, y0, x1, y1));
    let between = |c: u16| c as f64 > code(b[4]) && (c as f64) < code(b[5]);
    for a in 0..here.len() { if here[a] && own.kind[a] == LAKE && between(own.code[a]) { own.new[a] = code(b[5]) as u16 } }
    own.changes()
}

/// The patches in which a change of one may leave another step.
fn touched(k: usize, c: &Change) -> HashSet<usize> {
    let ((x, y), side, mut out) = (place(k), |v: usize| (v + 2 >= N) as i32 - (v < 2) as i32, HashSet::from([k]));
    for a in c.at.iter().map(|&a| a as usize) {
        let (dx, dy) = (side(a % N), side(a / N));
        if dx != 0 || dy != 0 { out.extend([(dx, 0), (0, dy), (dx, dy)].map(|(dx, dy)| key((x + dx).max(0), (y + dy).max(0)))) }
    }
    out
}

pub fn run(e: &mut Earth, book: &Book, edits: &[Edit], due: &[usize]) {
    let falls: Vec<[f64; 2]> = edits::of(edits, "fall").map(|f| e.cell(f.number(0), f.number(1))).collect();
    let rising: Vec<Vec<f64>> = edits::of(edits, "rising").map(|r| r.numbers()).collect();
    let (set, there): (HashSet<usize>, HashSet<usize>) = (due.iter().copied().collect(), e.keys().into_iter().collect());
    // A dam beside the patches that are due may hold a pool in them. And one may stand in the pool of another, so what lies about changes is looked at again.
    let mut ask = nearby(due.iter().flat_map(|&k| beside(k)).filter(|k| there.contains(k)).collect::<HashSet<_>>());
    let mut open = HashSet::new();
    for _ in 0..3 {
        let told = par::map(ask.len(), |k| found(e, book, &falls, &rising, ask[k]));
        for (k, t) in ask.iter().zip(&told) { if t.1 { open.insert(*k); } }
        let mut steps: Vec<Step> = told.into_iter().flat_map(|t| t.0).collect();
        steps.sort_by_key(|s| s.far > 1000);
        let at = steps.partition_point(|s| s.far <= 1000);
        let mut made = par::map(at, |k| drained(e, book, &steps[k]));
        made.extend(steps[at..].iter().map(|s| drained(e, book, s)));  // One by one, for a pool of a hundred kilometres takes gigabytes.
        let mut more: HashSet<usize> = made.iter().flatten().flat_map(|(k, c)| touched(*k, c)).filter(|k| set.contains(k)).collect();
        for k in e.put(made, &set) { more.extend(beside(k).filter(|k| set.contains(k) && open.contains(k))) }
        ask = nearby(more);
    }
    let some: Vec<_> = edits::of(edits, "smeared").map(|l| gathered(e, book, l)).chain(edits::of(edits, "even").map(|l| evened(e, book, l))).collect();
    e.put(some, &set);
}
