//! How far the sea throws its spray and its salt.
use super::tile::{self, DRY, Tile};
use super::noise;
use crate::catalog::layout::{DRAINED, HALO, S, TIDE};
use crate::catalog::simd::W;

/// Millimetres above the sea that spray climbs to.
pub const REACH: i32 = 22_000;
/// Metres from the sea where salt is full and where it ends.
const FULL: f32 = 22.0;
const LAST: f32 = 105.0;
/// Millimetres above the sea below which inland water beside it comes down to it, and the most that such water has of the sea farther in.
const LOW: i32 = 3_000;
const INNER: u8 = 230;

/// How far the ground rises and falls within `COAST` metres of a shore of sand, and of one that waves have worn to the rock.
const RISES: [f32; 2] = [8.0, 24.0];
const COAST: f32 = 96.0;

/// Gives a tile whose ground comes near the level of the sea its salt, and how rocky its shore is, and lets its rivers come down to the sea beside
/// them. A parent that has them hands them down once its cells are fine enough to have measured the distance. The rim of a finer tile is too narrow to
/// look for the sea itself.
pub fn touch(t: &mut Tile, parent: Option<&Tile>) {
    if let Some(p) = parent.filter(|_| t.id.cell() < 32.0) {
        if !p.salt.is_empty() { (t.salt, t.rocky) = (tile::halved(&p.salt, t.id), tile::halved(&p.rocky, t.id)) }
    } else {
        t.salt = salt(t, parent);
        t.rocky = rocky(t);
    }
}

/// What `merge` makes of each sample and all within `span` of it along either axis, and how far off each lies: first along the rows, then over them.
fn spread<T: Copy>(raster: &[T], span: usize, merge: impl Fn(T, T, u8) -> T) -> Vec<T> {
    let mut along = raster.to_vec();
    for (out, row) in along.chunks_exact_mut(S).zip(raster.chunks_exact(S)) {
        for d in 1..=span {
            for (out, &z) in out.iter_mut().zip(&row[d..]) { *out = merge(*out, z, d as u8) }
            for (out, &z) in out[d..].iter_mut().zip(row) { *out = merge(*out, z, d as u8) }
        }
    }
    let mut out = along.clone();
    for (j, out) in out.chunks_exact_mut(S).enumerate() {
        for y in (j.saturating_sub(span)..S.min(j + span + 1)).filter(|&y| y != j) {
            for (out, &z) in out.iter_mut().zip(&along[y * S..]) { *out = merge(*out, z, j.abs_diff(y) as u8) }
        }
    }
    out
}

/// Coarse cells look farther from the sea, and hold wide water alone: the wider a mouth the longer it takes to become the sea.
fn salt(t: &mut Tile, parent: Option<&Tile>) -> Vec<u8> {
    let (cell, mut out) = (t.id.cell() as f32, vec![0; S * S]);
    // The water of the parent lacks what streams lay at `DRAINED`.
    let above: &[i32] = parent.map_or(&[], |p| &p.water);
    let wide = parent.filter(|p| !p.salt.is_empty()).map(|p| tile::halved(&p.salt, t.id));
    let sea: Vec<u8> = (0..S * S).map(|k| if t.height[k] <= 0 && t.water.get(k).is_none_or(|&w| w == DRY) { 0 } else { u8::MAX }).collect();
    // Squares of the samples to the nearest one that the sea covers.
    let nearest = |span| spread(&sea, span, |own, beside, d| own.min(beside.saturating_add(d * d)));
    let near = nearest(((LAST / cell).ceil() as usize).min(HALO));
    let inland = if t.water.is_empty() { Vec::new() } else { nearest(HALO) };
    for k in 0..S * S {
        let z = t.height[k];
        if z >= REACH { continue }
        let low = t.water.get(k).is_some_and(|&w| w > z && w < LOW);
        let (far, square) = if low { (HALO as f32 * cell, inland[k]) } else { (LAST, near[k]) };
        // The shore lies about halfway to the first sample under water.
        let least = if square == u8::MAX { far } else { far.min(((square as f32).sqrt() - 0.5).max(0.0) * cell) };
        if low && least < far { t.water[k] = (t.water[k] as f32 * least / far) as i32 }
        // A river nears the sea by its level, and other water by its distance.
        let river = low && t.id.level == DRAINED && (above.is_empty() || above[t.id.between(k % S, k / S, HALO)[0]] == DRY);
        let share = if river { 1.0 - (tile::metres(t.water[k]).abs() / TIDE).min(1.0) } else { noise::ramp(least, far, if low { 0.0 } else { FULL }) };
        let inner = wide.as_ref().filter(|_| low && !river).map_or(0, |w| w[k].min(INNER));
        out[k] = inner.max((255.0 * share) as u8);
    }
    out
}

/// By how much the ground rises and falls within reach of land.
fn rocky(t: &Tile) -> Vec<u8> {
    let cell = t.id.cell() as f32;
    // Neighbours need not agree about the outermost samples.
    let span = ((COAST / cell).round() as usize).clamp(1, HALO - 1);
    let steeper = (span as f32 * cell / COAST).max(1.0);
    let (least, most) = (spread(&t.height, span, |a, b, _| a.min(b)), spread(&t.height, span, |a, b, _| a.max(b)));
    let worn = |rise: i32| (255.0 * noise::ramp(tile::metres(rise), RISES[0] * steeper, RISES[1] * steeper)) as u8;
    least.iter().zip(most).map(|(least, most)| if most <= 0 { 0 } else { worn(most - least) }).collect()
}

/// How far waves keep the rock of a steep coast bare at so many metres above the sea or under it, from a tile's bytes of rocky shore.
#[inline(always)]
pub fn washed(salt: W, rocky: W, elevation: W) -> W { salt * rocky / 255.0 * elevation.abs().ramp(13.0, 7.0) }

/// What of the salt acts on ground so many metres above the sea.
#[inline(always)]
pub fn acting(salt: W, elevation: W) -> W { elevation.lt(REACH as f32 * 1e-3).pick(salt / 255.0, W::ZERO) }

/// Eight bytes of a raster from one on, or zeros where it is empty.
#[inline(always)]
pub fn eight(salt: &[u8], first: usize) -> W { W::of(tile::window(salt, first).map(|byte| byte as f32)) }
