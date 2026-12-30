//! What stands on the ground once the rules are done with it, for `tree`: of each patch at levels 3 to 8, and of its tiles at 9 to 11.
use super::ground::*;
use crate::worldgen::earth::{layers::{Runs, many}, wet::{self, AS_IS, SOUNDED, Stand, watery}};

/// Samples to a side of a tile and of a patch at level 8, and of the blocks that lie in a basin or do not.
const T: usize = 256;
const BLOCK: usize = 8;
/// Samples about a tile that shape its levels down to 8, and those about a patch at level 8 that shape its coarser ones. Each level needs one more than twice as many as the
/// one above.
const NEAR: usize = 7;
const RIM: usize = 31;

/// Land that may lie below the sea without being it: south, north, west, east.
pub type Basin = [f64; 4];
/// The changes that hold for a patch.
pub type Laid<'a> = &'a (dyn Fn(usize) -> Option<&'a Change> + Sync);

/// A square that is all of one kind and as it was measured, or whatever it is.
enum Square { Plain(u8), Some(Stand) }
/// A tile of level 11 by its column and row, as the rules have it.
fn tile(e: &Earth, x: i32, y: i32, laid: Laid, basins: &[Basin]) -> Square {
    if x < 0 || y < 0 || x.max(y) >= GRID as i32 * 8 { return Square::Plain(SEA) }
    let (own, t) = (self::key(x / 8, y / 8), (y % 8 * 8 + x % 8) as usize);
    // As the last bake left it, but for what is done afresh.
    let change = laid(own);
    let mut out = match if e.fresh(own) || change.is_some() { None } else { e.layers.stands(own, t) }.unwrap_or_else(|| e.layers.saw(own, t)) {
        Ok(s) => Square::Some(s), Err(k) => Square::Plain(k),
    };
    if let Some(c) = change { c.within(t, |i, j, k| {
        let (s, a, kind, code) = (out.whole(), j * T + i, c.kind[k], c.code[k] as i32);
        (s.kind[a], s.level[a], s.laid[a]) = (kind, if watery(kind) { code } else { 0 }, if kind == LAND { code } else { AS_IS });
    }) }
    // Marks the land of basins, and lifts waters below the sea elsewhere to its level.
    let at = |i: usize, j: usize| e.globe((x as usize * T + i) as f64, (y as usize * T + j) as f64);
    let holds = |[y, x]: [f64; 2], more: f64| basins.iter().any(|b| b[0] - more < y && y < b[1] + more && b[2] - more / 0.3 < x && x < b[3] + more / 0.3);
    let near = (0..4).any(|k| holds(at(k % 2 * T, k / 2 * T), 0.5));
    if !near && !matches!(&out, Square::Some(s) if s.kind.iter().zip(&s.level).any(|(&k, &l)| watery(k) && l < ZERO as i32)) { return out }
    for (i, j) in (0..T).step_by(BLOCK).flat_map(|j| (0..T).step_by(BLOCK).map(move |i| (i, j))) {
        let within = near && holds(at(i, j), 0.0);
        if matches!(out, Square::Plain(k) if !within || k != LAND) { continue }
        let s = out.whole();
        for q in (j..j + BLOCK).flat_map(|j| j * T + i..j * T + i + BLOCK) {
            if within { if s.kind[q] == LAND { s.kind[q] = SUNKEN } } else if watery(s.kind[q]) { s.level[q] = s.level[q].max(ZERO as i32) }
        }
    }
    out
}
impl Square {
    /// Its samples one by one.
    fn whole(&mut self) -> &mut Stand {
        if let Square::Plain(k) = *self { *self = Square::Some(Stand::plain(T, k)) }
        let Square::Some(s) = self else { unreachable!() };
        s
    }
    /// Lays a part of it into a window `w` samples wide: from which column and row on, how many, and where to.
    fn lay(&self, [x, y]: [usize; 2], [n, m]: [usize; 2], to: usize, w: usize, out: &mut Stand) {
        for j in 0..m {
            let (to, from) = (to + j * w..to + j * w + n, (y + j) * T + x..(y + j) * T + x + n);
            match self {
                Square::Plain(k) => out.kind[to].fill(*k),
                Square::Some(s) => {
                    out.kind[to.clone()].copy_from_slice(&s.kind[from.clone()]);
                    out.level[to.clone()].copy_from_slice(&s.level[from.clone()]);
                    out.laid[to].copy_from_slice(&s.laid[from])
                }
            }
        }
    }
}
/// The part of a square of `T` samples that a window with a rim takes from the one so many squares on: its first sample there, how many, and the first in the window.
fn part(on: usize, rim: usize) -> (usize, usize, usize) { [(T - rim, rim, 0), (0, T, rim), (0, rim, T + rim)][on] }
/// One square of `T` samples to a side with a rim, from the nine about it, or its kind if all of it is plain.
fn window(nine: [&Square; 9], rim: usize) -> Result<Stand, u8> {
    let w = T + 2 * rim;
    if let Square::Plain(own) = *nine[4] {
        let same = |q: usize| match nine[q] {
            Square::Plain(k) => *k == own,
            Square::Some(s) => {
                let ((x, n, _), (y, m, _)) = (part(q % 3, rim), part(q / 3, rim));
                (y..y + m).all(|j| { let row = j * T + x..j * T + x + n; s.kind[row.clone()].iter().all(|&k| k == own) && s.laid[row].iter().all(|&z| z == AS_IS) })
            }
        };
        if (0..9).all(same) { return Err(own) }
    }
    let mut out = Stand::plain(w, SEA);
    for (q, s) in nine.into_iter().enumerate() {
        let ((x, n, i), (y, m, j)) = (part(q % 3, rim), part(q / 3, rim));
        s.lay([x, y], [n, m], j * w + i, w, &mut out)
    }
    Ok(out)
}
fn cut(s: &Stand, wide: usize, x: usize, y: usize, n: usize) -> Stand {
    fn part<V: Copy>(a: &[V], wide: usize, x: usize, y: usize, n: usize) -> Vec<V> {
        let mut out = Vec::with_capacity(n * n);
        for j in y..y + n { out.extend_from_slice(&a[j * wide + x..][..n]) }
        out
    }
    Stand { kind: part(&s.kind, wide, x, y, n), level: part(&s.level, wide, x, y, n), laid: part(&s.laid, wide, x, y, n) }
}

/// The beds of the lakes of a patch at level 8: from the book, or as the radar saw them where a lake had been drained, or as somebody sounded them.
fn bedded(e: &Earth, key: usize, beds: Option<&[f32]>, rim: usize, s: &mut Stand) {
    let wide = T + 2 * rim;
    let spot = |a: usize| (a / T + rim) * wide + a % T + rim;
    if !(0..T * T).any(|a| s.kind[spot(a)] == LAKE) { return }
    let (land, deep) = (e.layers.land(key), e.layers.deep(key));
    let dry: Vec<bool> = {
        let saw: Vec<_> = (0..64).map(|t| e.layers.saw(key, t)).collect();
        (0..T * T).map(|a| {
            let (i, j) = (a % T, a / T);
            match &saw[j / 32 * 8 + i / 32] { Err(k) => *k == LAND, Ok(p) => p.kind[j % 32 * 8 * T + i % 32 * 8] == LAND }
        }).collect()
    };
    for a in 0..T * T {
        let q = spot(a);
        if s.kind[q] != LAKE { continue }
        let (top, depth) = (s.level[q], beds.map_or(0.0, |b| b[a]));
        let ground = land.as_ref().filter(|_| dry[a]).map(|z| z[a] + 8 >> 4).map(|z| z + ZERO as i32);
        if depth > 0.0 { (s.kind[q], s.laid[q]) = (SOUNDED, top - (4.0 * depth) as i32) }
        else if let Some(z) = ground.filter(|&z| z < top) { (s.kind[q], s.laid[q]) = (SOUNDED, z) }
        else if let Some(d) = deep.as_ref().filter(|d| d.kind[a] == LAKE && d.laid[a] < top) { s.laid[q] = d.laid[a] }
    }
}

/// What becomes of the levels of a square, the coarsest first: a record, or numbers to count.
pub type Tell<'a> = &'a (dyn Fn(&[Stand]) -> Vec<u8> + Sync);
/// The levels 9 to 11 of each tile of a patch as they are told, and all of it at level 8. An empty record says that nothing is otherwise than measured.
pub struct Fine { tiles: Vec<Vec<u8>>, own: Square }
impl Fine {
    /// The tiles are told if anybody will read them, and kept for the next step.
    pub fn of(e: &Earth, x: i32, y: i32, laid: Laid, basins: &[Basin], tell: Option<(Tell, &Runs)>) -> Fine {
        let there = |x: i32, y: i32| (0..GRID as i32).contains(&x) && (0..GRID as i32).contains(&y);
        if !there(x, y) || !e.layers.told(key(x, y)) && laid(key(x, y)).is_none() && tell.is_none() { return Fine { tiles: Vec::new(), own: Square::Plain(SEA) } }
        let all: Vec<Square> = (0..100).map(|k| tile(e, 8 * x + k % 10 - 1, 8 * y + k / 10 - 1, laid, basins)).collect();
        let (mut own, mut tiles) = (Stand::plain(T, SEA), Vec::with_capacity(64));
        for t in 0..64 {
            let (i, j, n) = (t % 8, t / 8, T / 8);
            let nine = std::array::from_fn(|q| &all[(j + q / 3) * 10 + i + q % 3]);
            let plain = match e.layers.saw_any(key(x, y), t) { true => LAND, false => SEA };
            let (levels, eighth) = match window(nine, NEAR) {
                Err(k) if k == plain => (Vec::new(), Square::Plain(k)),
                Err(k) => ([T / 4, T / 2, T].map(|n| Stand::plain(n, k)).to_vec(), Square::Plain(k)),
                Ok(s) => {
                    let ten = wet::coarser(&s, T + 2 * NEAR - 2);
                    let nine = wet::coarser(&ten, T / 2 + 4);
                    let eight = wet::coarser(&nine, T / 4);
                    let levels = vec![cut(&nine, T / 4 + 2, 1, 1, T / 4), cut(&ten, T / 2 + 6, 3, 3, T / 2), cut(&s, T + 2 * NEAR, NEAR, NEAR, T)];
                    let same = |s: &Stand| s.kind.iter().all(|&k| k == plain) && s.laid.iter().all(|&z| z == AS_IS);
                    (if levels.iter().all(same) { Vec::new() } else { levels }, Square::Some(eight))
                }
            };
            for r in 0..n {
                let to = (j * n + r) * T + i * n..(j * n + r) * T + i * n + n;
                match &eighth {
                    Square::Plain(k) => own.kind[to].fill(*k),
                    Square::Some(s) => {
                        own.kind[to.clone()].copy_from_slice(&s.kind[r * n..][..n]);
                        own.level[to.clone()].copy_from_slice(&s.level[r * n..][..n]);
                        own.laid[to].copy_from_slice(&s.laid[r * n..][..n])
                    }
                }
            }
            tiles.push(tell.filter(|_| !levels.is_empty()).map_or(Vec::new(), |(tell, left)| { left.keep(key(x, y), t, &levels[2]); tell(&levels) }));
        }
        Fine { tiles, own: Square::Some(own) }
    }
}
/// The two records of a patch, from what it and those about it are at level 8. `beds` are metres of depth of its lakes there, or 0.
pub fn records(e: &Earth, key: usize, nine: [&Fine; 9], beds: &[f32], tell: Tell) -> [Vec<u8>; 2] {
    let mut s = window(nine.map(|f| &f.own), RIM).unwrap_or_else(|k| Stand::plain(T + 2 * RIM, k));
    bedded(e, key, Some(beds), RIM, &mut s);
    let (mut own, mut side, mut rim) = (vec![cut(&s, T + 2 * RIM, RIM, RIM, T)], T, RIM);
    while side > 8 {
        (side, rim) = (side / 2, rim / 2);
        s = wet::coarser(&s, 2 * (side + 2 * rim));
        own.push(cut(&s, side + 2 * rim, rim, rim, side));
    }
    own.reverse();
    let tiles = &nine[4].tiles;
    [if own.iter().all(Stand::bare) { Vec::new() } else { tell(&own) }, if tiles.iter().all(Vec::is_empty) { Vec::new() } else { many(tiles) }]
}
