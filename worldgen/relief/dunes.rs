//! Sand seas as surveys show them: a sensor sees little of loose sand and leaves lumps and pits there, but dunes run evenly along their crests.
use super::{MARGIN, W};
use crate::catalog::{layout::{HALO, S}, par};
use crate::worldgen::{map::Map, tile::{DRY, Id, metres}};
use std::array::from_fn;

/// Samples to either side over which sand slides and is evened out, and over which its lie is told. As many more at the edges are of no use after either.
const REACH: i32 = 4;
const LIE: usize = REACH as usize - 1;
/// Millimetres to a metre of the slope at which it comes to rest.
const REPOSE: f32 = 620.0;

/// The share under loose sand of each sample of a raster, `width` to a side with a `margin` around the tile, whose heights are given. Rivers flood none of it.
pub fn sand(id: Id, world: &Map, width: usize, margin: usize, height: impl Fn(usize) -> i32) -> Vec<f32> {
    let mut patch = world.patch(id);
    if !patch.sandy { return Vec::new() }
    let mut out = vec![0.0; width * width];
    for (j, row) in out.chunks_exact_mut(width).enumerate() { for (block, out) in row.chunks_mut(8).enumerate() {
        patch.enter(&id.points(8 * block, j, margin));
        for (k, out) in out.iter_mut().enumerate() { if metres(height(j * width + 8 * block + k)) > patch.flood.lane(k) + 5.0 { *out = patch.sand.lane(k) } }
    } }
    if out.iter().any(|&s| s > 0.0) { out } else { Vec::new() }
}

/// The same for measured ground, but not beside `water`, whose raster may lack the rim.
pub fn ashore(id: Id, world: &Map, ground: &[i32], water: &[i32]) -> Vec<f32> {
    let mut out = sand(id, world, W, MARGIN, |k| ground[k]);
    let (side, rim) = if water.len() == W * W { (W, 0) } else { (S, MARGIN - HALO) };
    if out.is_empty() { return out }
    for (k, _) in water.iter().enumerate().filter(|(_, w)| **w != DRY) {
        let at = (k / side + rim) * W + k % side + rim;
        for row in [at.wrapping_sub(W), at, at + W] { for k in row.wrapping_sub(1)..=row.wrapping_add(1) { if let Some(o) = out.get_mut(k) { *o = 0.0 } } }
    }
    out
}

/// Lets sand come to rest: heaps it at the feet of slopes that it could not hold, then evens it out.
pub fn rest(ground: &mut Vec<i32>, sand: &[f32], cell: f32) {
    if sand.is_empty() { return }
    slide(ground, sand, cell);
    even(ground, sand)
}

fn slide(ground: &mut [i32], sand: &[f32], cell: f32) {
    let from = ground.to_vec();
    for (x, y) in (-REACH..=REACH).flat_map(|y| (-REACH..=REACH).map(move |x| (x, y))) {
        let (by, fall) = ((y * W as i32 + x) as isize, (REPOSE * cell * ((x * x + y * y) as f32).sqrt()) as i32);
        let (skip, take) = (0.max(-by) as usize, W * W - by.unsigned_abs());
        for (z, &above) in ground[skip..].iter_mut().zip(&from[skip.wrapping_add_signed(by)..]).take(take) { *z = (*z).max(above - fall) }
    }
    for ((z, &from), &sand) in ground.iter_mut().zip(&from).zip(sand) { *z = from + ((*z - from) as f32 * sand) as i32 }
}

/// Evens out sand along its crests, never across them.
pub fn even(ground: &mut Vec<i32>, sand: &[f32]) {
    if sand.is_empty() { return }
    let z = &ground[..];
    // How steeply the ground rises eastwards and northwards, squared, and both together, in sums over rows.
    let steep: Vec<[f32; 3]> = (0..W * W).map(|k| {
        if k < W || k + W >= W * W { return [0.0; 3] }
        let [x, y] = [z[k + 1] - z[k - 1], z[k + W] - z[k - W]].map(|d| 0.5 * d as f32);
        [x * x, y * y, x * y]
    }).collect();
    let sum = |of: &[[f32; 3]], k: usize, by: usize| from_fn(|n| (0..2 * LIE + 1).map(|d| of[k + d * by - LIE * by][n]).sum::<f32>());
    let rows: Vec<[f32; 3]> = (0..W * W).map(|k| if k < LIE || k + LIE >= W * W { [0.0; 3] } else { sum(&steep, k, 1) }).collect();
    let mut out = ground.clone();
    let (edge, band) = (REACH as usize, par::band(W * W, W));
    par::chunks(&mut out, band, |b, out| for (row, out) in out.chunks_exact_mut(W).enumerate() {
        let j = b * band / W + row;
        if j < edge || j >= W - edge { continue }
        for i in edge..W - edge {
            let k = j * W + i;
            if sand[k] <= 0.0 { continue }
            let [xx, yy, xy]: [f32; 3] = sum(&rows, k, W);
            let apart = ((xx - yy) * (xx - yy) + 4.0 * xy * xy).sqrt();
            if apart <= 0.0 { continue }
            // Along the crest the ground changes least.
            let turn = (xx - yy) / apart;
            let along = [-(0.5 * (1.0 - turn)).max(0.0).sqrt().copysign(xy), (0.5 * (1.0 + turn)).max(0.0).sqrt()];
            let mut total = 0.0;
            for step in (-REACH..=REACH).filter(|&s| s != 0) {
                let [x, y] = along.map(|a| a * step as f32);
                let (left, below) = (x.floor(), y.floor());
                let (at, u, v) = (k.wrapping_add_signed(below as isize * W as isize + left as isize), x - left, y - below);
                let off = |to: usize| (z[to.min(W * W - 1)] - z[k]) as f32;
                total += (1.0 - v) * ((1.0 - u) * off(at) + u * off(at + 1)) + v * ((1.0 - u) * off(at + W) + u * off(at + W + 1));
            }
            let sure = (1.5 * apart / (xx + yy)).min(1.0);
            out[i] += (sand[k] * sure * total / (2 * REACH + 1) as f32).round() as i32;
        }
    });
    *ground = out;
}
