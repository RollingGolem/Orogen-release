//! Finishes measured ground: beds under rivers and lakes, banks that hold them, a floor that runs up to the shore, and shores that no longer follow the steps of the
//! lattice. All in millimetres, at whatever level.
use super::wet::{LAKE, LAND, RIVER, SEA, SOUNDED, SUNKEN, watery};
use crate::catalog::math::m64;
use crate::worldgen::tile::{DRY, SUNK};

/// Metres from the land within which it shapes the sea floor, and to either side of a river over which its level is evened.
const REACH: f64 = 4096.0;
const EVEN: f64 = 512.0;
/// Samples of a level that a finished one depends on.
pub fn pad(cell: f64) -> usize { (REACH / cell) as usize + (EVEN / cell) as usize + 5 }

/// A window, `w` samples to a row. `ground` is that of the land, `level` that of waters, `floor` that of the sea, which may be empty where none is near.
pub struct Raw { pub w: usize, pub kind: Vec<u8>, pub ground: Vec<i32>, pub level: Vec<i32>, pub floor: Vec<i32>, pub beds: Beds }
/// The beds of lakes as far as they are known, else their levels, and the ground beside them, on the lattice of level 8, of which each sample of the window is `share`
/// of one, with its first at `x`, `y`; and how sure they are, from 0 to 1.
#[derive(Default)]
pub struct Beds { pub w: usize, pub bed: Vec<i32>, pub sure: Vec<f32>, pub x: f64, pub y: f64, pub share: f64 }
impl Beds {
    fn at(&self, i: usize, j: usize) -> (f64, f64) {
        let (x, y) = (self.x + i as f64 * self.share, self.y + j as f64 * self.share);
        let (c, r) = (x as usize, y as usize);
        let (u, v, k) = (x - c as f64, y - r as f64, r * self.w + c);
        let of = |a: [f64; 4]| (1.0 - v) * ((1.0 - u) * a[0] + u * a[1]) + v * ((1.0 - u) * a[2] + u * a[3]);
        let four = [k, k + 1, k + self.w, k + self.w + 1];
        (of(four.map(|k| self.bed[k] as f64)), of(four.map(|k| self.sure[k] as f64)))
    }
}

/// Squared samples to the nearest that is `marked`, `reach` squared at most.
fn shore(w: usize, h: usize, reach: usize, marked: impl Fn(usize) -> bool) -> Vec<i32> {
    let (far, most) = ((reach * reach) as i32, reach as i32);
    let mut up: Vec<i32> = (0..w * h).map(|a| if marked(a) { 0 } else { most }).collect();
    for j in 1..h { let (before, here) = up.split_at_mut(j * w); for (u, &b) in here[..w].iter_mut().zip(&before[(j - 1) * w..]) { *u = (*u).min(b + 1) } }
    for j in (0..h - 1).rev() { let (here, after) = up.split_at_mut((j + 1) * w); for (u, &a) in here[j * w..].iter_mut().zip(&after[..w]) { *u = (*u).min(a + 1) } }
    // Beyond the edges nothing is known.
    let mut row = vec![far; w + 2 * reach];
    for best in up.chunks_exact_mut(w) {
        for (r, b) in row[reach..].iter_mut().zip(&mut *best) { *b *= *b; *r = *b }
        let mut top = best.iter().fold(0, |a, &b| a.max(b));
        if best.iter().fold(far, |a, &b| a.min(b)) == far { continue }
        for k in 1..reach {
            let square = (k * k) as i32;
            if square >= top { break }
            for ((b, &l), &r) in best.iter_mut().zip(&row[reach - k..]).zip(&row[reach + k..]) { *b = (*b).min(square + l.min(r)) }
            if k % 8 == 0 { top = best.iter().fold(0, |a, &b| a.max(b)) }
        }
    }
    up
}
/// The best of the squares of so many samples about each, clipped at the edges.
fn extreme(w: usize, radius: usize, from: Vec<i32>, best: impl Fn(i32, i32) -> i32) -> Vec<i32> {
    let (h, mut a, mut b) = (from.len() / w, from, Vec::new());
    // How far each looks to either side so far. Each turn looks from where the last ones end.
    let mut seen = 0;
    while seen < radius {
        let step = (seen + 1).min(radius - seen);
        b.clone_from(&a);
        for (row, out) in a.chunks_exact(w).zip(b.chunks_exact_mut(w)) {
            for (o, &v) in out[step..].iter_mut().zip(row) { *o = best(*o, v) }
            for (o, &v) in out.iter_mut().zip(&row[step..]) { *o = best(*o, v) }
        }
        a.clone_from(&b);
        for j in 0..h {
            for y in [j.checked_sub(step), (j + step < h).then_some(j + step)].into_iter().flatten() {
                for (o, &v) in a[j * w..][..w].iter_mut().zip(&b[y * w..]) { *o = best(*o, v) }
            }
        }
        seen += step;
    }
    a
}

/// Sums over the squares of so many samples about each, clipped at the edges, for the rows that are asked for.
fn boxed(w: usize, h: usize, radius: usize, from: &[i32], rows: &[bool]) -> Vec<i64> {
    let (mut columns, mut out, mut run) = (vec![0i64; w], vec![0i64; w * h], vec![0i64; w + 1]);
    for row in from.chunks_exact(w).take(radius) { for (c, &v) in columns.iter_mut().zip(row) { *c += v as i64 } }
    for j in 0..h {
        if j + radius < h { for (c, &v) in columns.iter_mut().zip(&from[(j + radius) * w..]) { *c += v as i64 } }
        if j > radius { for (c, &v) in columns.iter_mut().zip(&from[(j - radius - 1) * w..]) { *c -= v as i64 } }
        if !rows[j] { continue }
        let mut sum = 0;
        for (r, &c) in run[1..].iter_mut().zip(&columns) { sum += c; *r = sum }
        for (i, o) in out[j * w..][..w].iter_mut().enumerate() { *o = run[(i + radius + 1).min(w)] - run[i.saturating_sub(radius)] }
    }
    out
}

/// Levels of waters. That of a river is the mean over the stretch about it that lies about as high.
fn levels(r: &Raw, near: usize, rim: usize) -> Vec<i32> {
    let (w, h, k) = (r.w, r.kind.len() / r.w, &r.kind[..]);
    let mut out: Vec<i32> = k.iter().zip(&r.level).map(|(&k, &l)| if watery(k) { l } else { DRY }).collect();
    let Some(base) = k.iter().zip(&r.level).filter(|(k, _)| **k == RIVER).map(|(_, &l)| l).min() else { return out };
    let round = |l: i32| (l + 25).div_euclid(50) * 50;
    if near == 0 { for (o, &k) in out.iter_mut().zip(k) { if k == RIVER { *o = round(*o) } } return out }
    let own = |none: i32| k.iter().zip(&r.level).map(|(&k, &l)| if k == RIVER { l } else { none }).collect::<Vec<_>>();
    let (low, high) = (extreme(w, near, own(i32::MAX), |a, b| a.min(b)), extreme(w, near, own(i32::MIN), |a, b| a.max(b)));
    let rows: Vec<bool> = k.chunks_exact(w).enumerate().map(|(j, row)| j >= rim && j < h - rim && row.contains(&RIVER)).collect();
    let river: Vec<i32> = k.iter().map(|&k| (k == RIVER) as i32).collect();
    let (sum, count) = (boxed(w, h, near, &own(base).iter().map(|l| l - base).collect::<Vec<_>>(), &rows), boxed(w, h, near, &river, &rows));
    for j in 0..h { if rows[j] { for a in j * w + rim..(j + 1) * w - rim {
        if k[a] != RIVER { continue }
        let own = r.level[a];
        let (mut total, mut many) = (sum[a] + (base - own) as i64 * count[a], count[a]);
        if high[a] - own > 4000 || own - low[a] > 4000 {
            let i = a - j * w;
            (total, many) = (0, 0);
            for y in j.saturating_sub(near)..(j + near + 1).min(h) { for b in y * w + i.saturating_sub(near)..y * w + (i + near + 1).min(w) {
                let off = r.level[b].wrapping_sub(own);
                let about = (k[b] == RIVER && off.wrapping_abs() <= 4000) as i32;
                total += (about * off) as i64;
                many += about as i64;
            } }
        }
        out[a] = round(own + total.div_euclid(many) as i32);
    } } }
    out
}

/// Metres of depth in a river by the squared samples to its bank.
fn channel(cell: f64, limit: i32) -> Vec<f64> { (0..=limit).map(|far| (0.35 * m64::pow(cell * (far as f64).sqrt(), 0.6)).min(30.0)).collect() }

/// Ground and levels of water without `pad(cell)` samples at the edges. The level is `DRY` where no inland water stands.
pub fn finished(r: &Raw, cell: f64) -> (Vec<i32>, Vec<i32>) {
    let (w, h, pad) = (r.w, r.kind.len() / r.w, pad(cell));
    let (ground, level) = whole(r, cell, pad - 3);
    let cut = |a: &[i32]| {
        let mut out = Vec::with_capacity((w - 2 * pad) * (h - 2 * pad));
        for row in a.chunks_exact(w).skip(pad).take(h - 2 * pad) { out.extend_from_slice(&row[pad..w - pad]) }
        out
    };
    (cut(&ground), cut(&level))
}
/// The same with its edges, `rim` samples of which are of no use.
fn whole(r: &Raw, cell: f64, rim: usize) -> (Vec<i32>, Vec<i32>) {
    let (w, h) = (r.w, r.kind.len() / r.w);
    let (k, g) = (&r.kind[..], &r.ground[..]);
    let mut has = [false; 8];
    for &k in k { has[k as usize & 7] = true }
    let lake = has[LAKE as usize] || has[SOUNDED as usize];
    let dry = |k: u8, g: i32| if k == LAND { g.max(300) } else { g };
    if !(has[SEA as usize] || has[RIVER as usize] || lake) {
        let ground: Vec<i32> = k.iter().zip(g).map(|(&k, &g)| dry(k, g)).collect();
        let level = k.iter().zip(&ground).map(|(&k, &z)| if k == SUNKEN && z <= 0 { SUNK } else { DRY }).collect();
        return (ground, level);
    }
    let land = |k: u8| k == LAND || k == SUNKEN;
    let (reach, near) = ((REACH / cell) as usize, (EVEN / cell) as usize);
    let limit = (reach * reach) as i32;
    let mut level = levels(r, near, rim);
    let tidal = has[SEA as usize] && level.iter().any(|&l| l > DRY && l < 3000);
    let far = if reach > 0 { shore(w, h, reach, |a| land(k[a])) } else { vec![1; w * h] };
    let sea = if tidal && reach > 0 { shore(w, h, reach, |a| k[a] == SEA) } else { Vec::new() };
    let (mut steep, mut ground) = (Vec::new(), Vec::new());
    if lake && reach > 0 {
        let rows: Vec<bool> = k.chunks_exact(w).enumerate().map(|(j, row)| j >= rim && j < h - rim && row.iter().any(|&k| k == LAKE || k == SOUNDED)).collect();
        let mut slope = vec![0i32; w * h];
        for (j, out) in slope.chunks_exact_mut(w).enumerate().take(h - 1).skip(1) {
            let [below, here, above] = [j - 1, j, j + 1].map(|j| &g[j * w..][..w]);
            let k = &k[j * w..][..w];
            for i in 1..w - 1 { let v = (here[i + 1] - here[i - 1]).abs() + (above[i] - below[i]).abs() >> 1; out[i] = if land(k[i]) { v.min(64000) } else { 0 } }
        }
        steep = boxed(w, h, reach, &slope, &rows);
        for (s, &k) in slope.iter_mut().zip(k) { *s = land(k) as i32 }
        ground = boxed(w, h, reach, &slope, &rows);
    }
    // Off the shore the floor sinks at least a little, and past the land's reach it is as it is.
    let sinks: Vec<i32> = (0..=limit.max(1)).map(|far| if reach == 0 { -500 } else { let d = (far as f32).sqrt() / reach as f32; -((500.0 + 6000.0 * d * (1.0 - d)) as i32) }).collect();
    let floor = |a: usize| if r.floor.is_empty() { -20_000 } else { r.floor[a] };
    // Banks hold their water.
    let hold = extreme(w, 1, level.clone(), |a, b| a.max(b));
    let mut z: Vec<i32> = k.iter().zip(g).zip(&hold).map(|((&k, &g), &top)| dry(k, g).max(top + 250)).collect();
    let inner = || (rim..h - rim).flat_map(|j| j * w + rim..(j + 1) * w - rim);
    if has[SEA as usize] { for a in inner() { if k[a] == SEA { z[a] = floor(a).min(sinks[far[a] as usize]) } } }
    let channel = if has[RIVER as usize] { channel(cell, limit.max(1)) } else { Vec::new() };
    // Samples of 64 m to one of these.
    let wide = cell / 64.0;
    for a in inner() {
        if !watery(k[a]) { continue }
        let d = (far[a] as f64).sqrt();
        let depth = if k[a] == RIVER { channel[far[a] as usize] } else {
            let slope = if !ground.is_empty() && ground[a] != 0 { steep[a] as f64 / (1000.0 * cell) / ground[a] as f64 } else { 0.03 };
            let most = 4.0 + 500.0 * slope;
            let mut own = most * (1.0 - m64::exp(-slope.max(0.01) * cell * d / most));
            if !r.beds.bed.is_empty() {
                let (bed, sure) = r.beds.at(a % w, a / w);
                let known = ((level[a] as f64 - bed) * 0.001).max(0.0);
                let off = ((d * wide - 4.0).max(0.0) / 12.0).min(1.0) * sure.max(((known - 4.0).max(0.0) / 8.0).min(1.0));
                own += (known - own) * if own > known { sure.max(off) } else { off };
                if level[a] < 3000 && sure == 0.0 { own = own.min(12.0) }  // Lagoons are shallow.
            }
            own
        };
        let mut bed = level[a] - (1000.0 * depth.max(0.7)) as i32;
        if level[a] < 3000 {
            let offing = floor(a).min(sinks[far[a] as usize]);
            bed = bed.max(offing);  // Where the tide runs the sounded floor counts.
            // The bed of a river mouth runs out into the floor of the sea, the farther up the wider it is.
            let s = if sea.is_empty() { limit } else { sea[a] } as f64;
            let t = if limit == 0 { 1.0 } else { (s.sqrt() / (4.0 * d + 4.0 / wide).min(reach as f64)).min(1.0) };
            bed = offing + ((bed - offing) as f64 * (t * t * (3.0 - 2.0 * t))) as i32;
        }
        z[a] = bed;
    }
    // Both sides of every shore by how much water lies about it, so that the water ends along a smooth line.
    let wet: Vec<i32> = k.iter().map(|&k| (k == SEA || watery(k)) as i32).collect();
    let (mut across, mut out) = (vec![0i32; w * h], z.clone());
    for (row, out) in wet.chunks_exact(w).zip(across.chunks_exact_mut(w)) {
        for (o, r) in out[2..].iter_mut().zip(row.windows(5)) { *o = r[0] + 4 * r[1] + 6 * r[2] + 4 * r[3] + r[4] }
    }
    let mut share = vec![0i32; w];
    for j in rim.max(2)..h - rim.max(2) {
        let [a, b, c, d, e] = [j - 2, j - 1, j, j + 1, j + 2].map(|j| &across[j * w..][..w]);
        let mut any = 0;
        // Within 1.7 of the shore, where 1 is on the first samples beside a straight one.
        for i in 0..w {
            let s = a[i] + 4 * b[i] + 6 * c[i] + 4 * d[i] + e[i] - 128;
            share[i] = if s.abs() <= 81 { s } else { i32::MAX };
            any |= (s.abs() <= 81) as i32
        }
        if any == 0 { continue }
        for i in rim.max(2)..w - rim.max(2) {
            if share[i] == i32::MAX { continue }
            let (a, share) = (j * w + i, share[i] as f64 / 48.0);
            let (own, mut total, mut count) = (wet[a], 0i64, 0i64);
            for b in [a - w - 1, a - w, a - w + 1, a - 1, a + 1, a + w - 1, a + w, a + w + 1] {
                if wet[b] != own { let q = if own == 1 { a } else { b }; total += if k[q] == SEA { 0 } else { level[q] as i64 }; count += 1 }
            }
            if count == 0 { continue }
            let top = total.div_euclid(count) as i32;
            let over = z[a] - top;
            if own == 1 { out[a] = top + (over as f64 * share.max(0.12)) as i32 }
            else if over > 0 && over < 16000 {
                let part = (-share).max(0.1);
                out[a] = top + (over as f64 * (1.0 + (part - 1.0) * ((16000 - over) as f64 / 8000.0).min(1.0))) as i32;
            }
        }
    }
    if has[SUNKEN as usize] { for a in 0..w * h { if k[a] == SUNKEN && out[a] <= 0 { level[a] = SUNK } } }
    (out, level)
}
