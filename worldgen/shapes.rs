//! Ground as people shape it: `earth/shapes.txt` lists ridges and valleys as lines, and every tile from `DRAINED` on is cut by them, as sharp as its cells
//! allow. A line takes a few bytes at any size, and shows as soon as the tiles about it have grown again.
//!
//! Sand that is poured along a line comes to rest as the highest of the cones that stand on it. That is what a face is here, so crests are sharp and faces
//! even, however the line bends.
use super::{earth::{layers::{self, Layers, RIM, W as SIDE}, sheet::Sheet}, noise, spatial::{Bounds, Points, dist2}, tile::{self, Id}};
use crate::catalog::{layout::ROOT, math::m64, simd::W};
use std::io::{Error, Result};
use std::sync::Arc;

/// The share of its reach over which a shape gives way to the ground about it, and metres of height over which a face runs out at its foot.
const FADE: f32 = 0.35;
const FOOT: f32 = 2.0;
/// Samples to a side of the blocks that look for the stretches near them.
const BLOCK: usize = 8;

/// A straight piece of a line, in metres of the sheet from the place of its shape: its beginning, its way and its length, how high it begins and how it climbs, the
/// mean and half-difference of its grades, how much farther up the line feeds a face per metre aside, and how much of the line came before.
struct Stretch { at: [f32; 2], way: [f32; 2], long: f32, z: f32, climb: f32, fall: f32, tilt: f32, lead: f32, before: f32 }
/// A line, and whether it is the bottom of a valley, all heights of which are then upside down.
struct Line { stretches: Vec<Stretch>, ends: [[f32; 2]; 2], fade: f32, sunk: bool }

pub struct Shape {
    /// As the list has it.
    text: String,
    at: [f64; 2],
    /// Metres of the sheet from its lines within which it holds.
    reach: f32,
    lines: Vec<Line>,
    /// Exposures of the contact between pale rock and its dark roof.
    contact: Vec<[f32; 3]>,
    /// Ground around the shape, interpolated under it. Empty where the ground itself stays.
    rim: Vec<[f32; 3]>,
    pub bounds: Bounds,
}

/// East, north and up of a point in metres, and degrees by which the ground falls to the left and to the right.
type Point = [f64; 5];

/// The shapes of a list. Those that `old` has as well are taken from there.
pub fn read(text: &str, layers: &Layers, sheet: &Sheet, old: &[Arc<Shape>]) -> Result<Vec<Arc<Shape>>> {
    let mut blocks: Vec<(usize, Vec<&str>)> = Vec::new();
    for (k, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap().trim();
        if line.starts_with("shape ") { blocks.push((k + 1, Vec::new())) }
        if line.is_empty() { continue }
        let Some(block) = blocks.last_mut() else { return Err(Error::other(format!("earth/shapes.txt:{}: a `shape` comes first", k + 1))) };
        block.1.push(line);
    }
    blocks.into_iter().filter_map(|(first, lines)| {
        let text = lines.join("\n");
        if let Some(same) = old.iter().find(|s| s.text == text) { return Some(Ok(same.clone())) }
        Shape::new(text, &lines, layers, sheet).map(|s| s.map(Into::into)).map_err(|e| Error::other(format!("earth/shapes.txt:{first}: {e}"))).transpose()
    }).collect()
}

fn numbers<const K: usize>(words: &str) -> std::result::Result<[f64; K], String> {
    let all = words.split_whitespace().map(|w| w.parse().map_err(|_| format!("`{w}` in `{words}` is no number"))).collect::<std::result::Result<Vec<f64>, _>>()?;
    all.try_into().map_err(|v: Vec<f64>| format!("`{words}` has {} numbers, not {K}", v.len()))
}

fn place(words: &str) -> std::result::Result<([f64; 4], bool), String> {
    let keep = words.strip_suffix(" keep");
    Ok((numbers(keep.unwrap_or(words))?, keep.is_some()))
}

/// The way north on the sheet at a place, and metres of the ground to one of the sheet.
struct Compass { x: f64, y: f64 }
fn compass(sheet: &Sheet, at: [f64; 2]) -> (Compass, f64) { let p = sheet.at(at[0], at[1]); let [x, y] = p.north(); (Compass { x, y }, p.scale) }

/// The list with a place of the sheet and its metres above the sea as one more point of the last line, or of a new shape if the last one lies far away.
pub fn marked(text: &str, sheet: &Sheet, at: [f64; 2], z: f64) -> String {
    const AWAY: f64 = 5e3;
    const REACH: f64 = 150.0;
    let last = text.lines().map(|l| l.split('#').next().unwrap().trim()).filter(|l| !l.is_empty());
    let place = last.clone().filter_map(|l| place(l.strip_prefix("shape ")?.trim().split_once(' ')?.1).ok().map(|p| p.0)).last();
    let near = place.map(|[latitude, longitude, altitude, _]| (sheet.place(latitude, longitude), altitude)).filter(|(p, _)| dist2(*p, at) < AWAY * AWAY);
    let mut out = format!("{}\n", text.trim_end());
    let (from, altitude) = near.unwrap_or_else(|| {
        let p = sheet.at(at[0], at[1]);
        out += &format!("\nshape new {:.6} {:.6} {:.0} {REACH}\ncrest\n", p.latitude(), p.longitude(), z);
        (at, z.round())
    });
    let ((Compass { x, y }, scale), [dx, dy]) = (compass(sheet, from), [at[0] - from[0], at[1] - from[1]]);
    let faces = last.last().filter(|_| near.is_some()).and_then(|l| numbers::<5>(l).ok()).map_or([30.0; 2], |p| [p[3], p[4]]);
    out + &format!("{:.1} {:.1} {:.1} {} {}\n", (dx * y - dy * x) * scale, (dx * x + dy * y) * scale, z - altitude, faces[0], faces[1])
}

impl Shape {
    /// Nothing while no line of it has two points.
    fn new(text: String, words: &[&str], layers: &Layers, sheet: &Sheet) -> std::result::Result<Option<Shape>, String> {
        let (name, site) = words[0]["shape ".len()..].trim().split_once(' ').ok_or("a shape has a name and a place")?;
        let ([latitude, longitude, altitude, reach], keep) = place(site)?;
        if !(reach > 0.0) { return Err(format!("{name} reaches nowhere")) }
        let at = sheet.place(latitude, longitude);
        let (Compass { x, y }, scale) = compass(sheet, at);
        let mut paths: Vec<Vec<Point>> = Vec::new();
        let local = |east: f64, north: f64| [(east * y + north * x) / scale, (north * y - east * x) / scale];
        let mut contact = Vec::new();
        for line in &words[1..] {
            if let Some(point) = line.strip_prefix("contact ") {
                let [east, north, up] = numbers(point)?;
                let [x, y] = local(east, north);
                contact.push([x as f32, y as f32, (altitude + up) as f32]);
                continue
            }
            if *line == "crest" { paths.push(Vec::new()); continue }
            let [east, north, up, left, right] = numbers(line)?;
            if left.abs().max(right.abs()) > 85.0 || left * right < 0.0 { return Err(format!("`{line}`: faces both fall or both rise, by 85 degrees at most")) }
            let at = local(east, north);
            paths.last_mut().ok_or("points follow a `crest`")?.push([at[0], at[1], altitude + up, left, right]);
        }
        paths.retain(|p| p.len() > 1);
        if paths.is_empty() { return Ok(None) }
        let lines: Vec<Line> = paths.iter().map(|p| Line::new(&curve(p), scale)).collect();
        let reach = (reach / scale) as f32;
        let mut s = Shape { text, at, reach, lines, contact, rim: Vec::new(), bounds: Bounds { low: [f64::MAX; 2], high: [f64::MIN; 2] } };
        for q in s.lines.iter().flat_map(|l| &l.stretches) { for k in 0..2 {
            let (a, b) = (q.at[k], q.at[k] + q.way[k] * q.long);
            s.bounds.low[k] = s.bounds.low[k].min(at[k] + (a.min(b) - reach) as f64);
            s.bounds.high[k] = s.bounds.high[k].max(at[k] + (a.max(b) + reach) as f64);
        } }
        if !keep {
            s.look(layers);
            if s.rim.is_empty() { return Err(format!("{name} leaves no ground around it")) }
        }
        Ok(Some(s))
    }

    /// Looks up the ground at both sides of each line, at the end of its reach.
    fn look(&mut self, layers: &Layers) {
        let cell = ROOT / (256u64 << layers::FINEST) as f64;
        let first = self.bounds.low.map(|v| ((v + ROOT / 2.0) / cell).floor() as i32 - 1);
        let [w, h] = [0, 1].map(|k| ((self.bounds.high[k] - self.bounds.low[k]) / cell) as usize + 5);
        let ground = layers.window(layers::FINEST, first[0], first[1], w, h).0;
        let high = |p: [f32; 2]| {
            let [x, y] = [0, 1].map(|k| (self.at[k] + p[k] as f64 + ROOT / 2.0) / cell - first[k] as f64);
            let (i, j) = (x as usize, y as usize);
            let z = |k: usize| ground[k] as f32 * 1e-3;
            noise::bilerp(z(j * w + i), z(j * w + i + 1), z(j * w + w + i), z(j * w + w + i + 1), (x - i as f64) as f32, (y - j as f64) as f32)
        };
        let far = |p: [f32; 2]| self.lines.iter().flat_map(|l| &l.stretches).map(|s| s.far(p)).fold(f32::MAX, f32::min);
        let mut rim = Vec::new();
        for l in &self.lines {
            let mut next = 0.0;
            for s in &l.stretches {
                if s.before < next { continue }
                next += self.reach / 8.0;
                for side in [-self.reach, self.reach] {
                    let p = [s.at[0] - side * s.way[1], s.at[1] + side * s.way[0]];
                    if far(p) > 0.95 * self.reach { rim.push([p[0], p[1], high(p)]) }
                }
            }
        }
        self.rim = rim;
    }

    /// Whether a tile with its rim meets the shape.
    pub fn meets(&self, id: Id) -> bool { id.bounds(RIM as f64 * id.cell()).overlaps(self.bounds.low, self.bounds.high) }

    /// Shapes the ground of a tile, `SIDE` samples to a side, and raises how far each sample counts as shaped.
    pub fn lay(&self, id: Id, ground: &mut [i32], share: &mut [f32], cap: &mut Vec<u8>) {
        if !self.contact.is_empty() { cap.resize(SIDE * SIDE, 0) }
        let cell = id.cell() as f32;
        let middle = |col: usize, row: usize, span: usize| {
            let p = id.point(col, row, RIM);
            [0, 1].map(|k| (p[k] - self.at[k]) as f32 + 0.5 * (span - 1) as f32 * cell)
        };
        // From the tile to squares within it and finally blocks of eight by eight.
        let mut scratch = Vec::new();
        let mut some = vec![Vec::new(); self.lines.len()];
        let mut near = some.clone();
        let mut here = some.clone();
        for (line, group) in self.lines.iter().zip(&mut some) {
            about(&line.stretches.iter().collect::<Vec<_>>(), middle(0, 0, SIDE), 0.708 * SIDE as f32 * cell, self.reach, &mut scratch, group)
        }
        const SQUARE: usize = 6 * BLOCK;
        for j in (0..SIDE).step_by(SQUARE) { for i in (0..SIDE).step_by(SQUARE) {
            let at = middle(i, j, SQUARE);
            for (a, b) in some.iter().zip(&mut near) { about(a, at, 0.708 * SQUARE as f32 * cell, self.reach, &mut scratch, b) }
            if near.iter().all(Vec::is_empty) { continue }
            for y in (j..SIDE.min(j + SQUARE)).step_by(BLOCK) { for x in (i..SIDE.min(i + SQUARE)).step_by(BLOCK) {
                let at = middle(x, y, BLOCK);
                for (a, b) in near.iter().zip(&mut here) { about(a, at, 0.708 * BLOCK as f32 * cell, self.reach, &mut scratch, b) }
                if here.iter().all(Vec::is_empty) { continue }
                for row in y..(y + BLOCK).min(SIDE) { self.eight(&id.points(x, row, RIM), &here, row * SIDE + x, SIDE - x, ground, share, cap) }
            } }
        } }
    }
    fn eight(&self, at: &Points, near: &[Vec<&Stretch>], first: usize, room: usize, ground: &mut [i32], share: &mut [f32], cap: &mut [u8]) {
        let (x, y) = (W::each(|k| (at.x[k] - self.at[0]) as f32), W::each(|k| (at.y[k] - self.at[1]) as f32));
        let keep = self.rim.is_empty();
        let mut z = if keep { tile::eight(ground, first) } else { weighted(&self.rim, x, y, true) };
        let mut holds = W::ZERO;
        for (l, near) in self.lines.iter().zip(near).filter(|(_, near)| !near.is_empty()) {
            let (own, across, face) = l.over(near, x, y, self.reach);
            let next = if l.sunk { -joined(-z, face) } else { joined(z, face) };
            holds = holds.max(if keep { own * (next - z).abs().step(0.0, FOOT) } else { own });
            z += (next - z) * if keep { own } else { across };
        }
        let roof = if self.contact.is_empty() { 0 } else { z.gt(weighted(&self.contact, x, y, false)).bits() };
        let (z, holds) = ((z * 1e3).array(), holds.array());
        for k in 0..BLOCK.min(room) {
            let (g, s) = (&mut ground[first + k], holds[k]);
            *g += ((z[k] - *g as f32) * s).round() as i32;
            share[first + k] = share[first + k].max(s);
            if !cap.is_empty() && s >= 0.5 { cap[first + k] = (roof >> k & 1) as u8 }
        }
    }
}

/// Heights between surveyed points. Under the shape the nearest rim counts most.
fn weighted(points: &[[f32; 3]], x: W, y: W, local: bool) -> W {
    let (mut sum, mut all) = (W::ZERO, W::ZERO);
    for &[a, b, z] in points {
        let (dx, dy) = (x - a, y - b);
        let d = dx * dx + dy * dy + 1.0;
        let w = 1.0 / if local { d * d * d } else { d };
        sum += w * z;
        all += w;
    }
    sum / all
}

/// Keep a stretch that may be nearest or highest within `r`. Its height changes by at most `r` times its steepest grade.
fn about<'a>(some: &[&'a Stretch], at: [f32; 2], r: f32, reach: f32, scratch: &mut Vec<(f32, f32)>, out: &mut Vec<&'a Stretch>) {
    out.clear();
    if some.is_empty() { return }
    scratch.clear();
    let (mut least, mut floor) = (f32::MAX, f32::MIN);
    scratch.extend(some.iter().map(|s| {
        let [along, side] = s.local(at);
        let off = along - along.clamp(0.0, s.long);
        let dist = (off * off + side * side).sqrt();
        least = least.min(dist);
        let t = (along + side.abs() * s.lead).clamp(0.0, s.long);
        let z = t * s.climb + s.z - s.fall * ((along - t) * (along - t) + side * side).sqrt() - s.tilt * side;
        let height = r * (s.fall + s.tilt.abs());
        floor = floor.max(z - height);
        (dist, z + height)
    }));
    if least > reach + r { return }
    out.extend(some.iter().zip(scratch.iter()).filter(|(_, (d, z))| *d <= least + 2.0 * r || *z >= floor - 0.1).map(|(s, _)| *s));
}
/// The higher of two, rounded where they meet.
#[inline(always)]
fn joined(a: W, b: W) -> W { let near = (1.0 - (a - b).abs() / FOOT).atleast(0.0); a.max(b) + near * near * (0.25 * FOOT) }

/// Follows the curve more closely where it turns or the face changes grade.
fn curve(p: &[Point]) -> Vec<Point> {
    let apart: Vec<f64> = p.windows(2).map(|w| m64::hypot(w[1][0] - w[0][0], w[1][1] - w[0][1]).max(1e-3)).collect();
    // By the roots of their distances, so that it makes no loops (centripetal Catmull-Rom).
    let h: Vec<f64> = apart.iter().map(|d| d.sqrt()).collect();
    let rate = |k: usize, n: usize| (p[k + 1][n] - p[k][n]) / h[k];
    let slope = |k: usize, n: usize| if k == 0 { rate(0, n) } else if k == h.len() { rate(k - 1, n) } else { (rate(k, n) * h[k - 1] + rate(k - 1, n) * h[k]) / (h[k - 1] + h[k]) };
    let mut out = vec![p[0]];
    for k in 0..h.len() {
        // A straight chord of an interval 1/n misses by at most max|second derivative| / (8 n²).
        let mut many = apart[k] / 24.0;
        for n in 0..5 {
            let (d, a, b) = (p[k + 1][n] - p[k][n], h[k] * slope(k, n), h[k] * slope(k + 1, n));
            let bend = (6.0 * d - 4.0 * a - 2.0 * b).abs().max((6.0 * d - 2.0 * a - 4.0 * b).abs());
            many = many.max((bend / (8.0 * 0.15)).sqrt());
            if n >= 3 { many = many.max(d.abs()) }
        }
        let many = many.ceil();
        out.extend((1..=many as usize).map(|i| {
            let t = i as f64 / many;
            let (s, u) = (1.0 - t, t * t * (3.0 - 2.0 * t));
            std::array::from_fn(|n| p[k][n] * (1.0 - u) + p[k + 1][n] * u + h[k] * t * s * (s * slope(k, n) - t * slope(k + 1, n)))
        }));
    }
    out
}

impl Line {
    fn new(p: &[Point], scale: f64) -> Line {
        let sunk = p.iter().any(|p| p[3] < 0.0 || p[4] < 0.0);
        let (mut stretches, mut before) = (Vec::with_capacity(p.len()), 0.0);
        for w in p.windows(2) {
            let [a, b] = [w[0], w[1]];
            let long = m64::hypot(b[0] - a[0], b[1] - a[1]);
            if long < 1e-6 { continue }
            let sign = if sunk { -1.0 } else { 1.0 };
            let climb = sign * (b[2] - a[2]) / long;
            let [left, right] = [3, 4].map(|n| m64::tan((0.5 * (a[n] + b[n]).abs()).min(85.0) * (std::f64::consts::PI / 180.0)).max(1e-3) * scale);
            // Tilt each cone continuously between its two grades, even around a bend or beyond an end.
            let fall = (left + right) * 0.5;
            let lead = (climb / (fall * fall - climb * climb).max(1e-8).sqrt()) as f32;
            stretches.push(Stretch {
                at: [a[0] as f32, a[1] as f32], way: [((b[0] - a[0]) / long) as f32, ((b[1] - a[1]) / long) as f32], long: long as f32,
                z: (sign * a[2]) as f32, climb: climb as f32, fall: fall as f32, tilt: ((left - right) * 0.5) as f32, lead, before: before as f32,
            });
            before += long;
        }
        let ends = [p[0], p[p.len() - 1]].map(|p| [p[0] as f32, p[1] as f32]);
        Line { stretches, ends, fade: (before / 3.0) as f32, sunk }
    }

    /// Coverage of the shape, of this face within it, and the height of the face.
    #[inline(always)]
    fn over(&self, some: &[&Stretch], x: W, y: W, reach: f32) -> (W, W, W) {
        let (mut near, mut z) = (W::all(f32::MAX), W::all(f32::MIN));
        for s in some {
            let (ahead, aside) = s.place(x, y);
            let off = ahead - ahead.clamp(0.0, s.long);
            near = near.min(off * off + aside * aside);
            let t = (ahead + aside.abs() * s.lead).clamp(0.0, s.long);
            z = z.max(t * s.climb + s.z - s.fall * ((ahead - t) * (ahead - t) + aside * aside).sqrt() - s.tilt * aside);
        }
        // The distance along a straight crest, continuous even where two stretches tie for nearest.
        let [a, b] = self.ends.map(|[u, v]| (x - u) * (x - u) + (y - v) * (y - v));
        let along = (a.min(b) - near).atleast(0.0).sqrt();
        let across = near.sqrt().step(reach, (1.0 - FADE) * reach);
        (across * along.step(0.0, reach.min(self.fade)), across, z)
    }
}

impl Stretch {
    /// Metres along it and to its left.
    #[inline(always)]
    fn place(&self, x: W, y: W) -> (W, W) {
        let (dx, dy) = (x - self.at[0], y - self.at[1]);
        (dx * self.way[0] + dy * self.way[1], dy * self.way[0] - dx * self.way[1])
    }
    fn local(&self, p: [f32; 2]) -> [f32; 2] {
        let (dx, dy) = (p[0] - self.at[0], p[1] - self.at[1]);
        [dx * self.way[0] + dy * self.way[1], dy * self.way[0] - dx * self.way[1]]
    }
    fn far(&self, p: [f32; 2]) -> f32 {
        let [ahead, aside] = self.local(p);
        let off = ahead - ahead.clamp(0.0, self.long);
        (off * off + aside * aside).sqrt()
    }
}
