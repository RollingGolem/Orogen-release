//! The ground above the amplified levels: measured down to cells of 64 m, then one level that grows the first relief too small for them.
use super::earth::{layers, rivers};
use super::map::{Map, Survey};
use super::tile::{self, DRY, Id, Tile};
use super::{amplify, falls, noise, stream, walls};
use crate::catalog::layout::{DRAINED, HALO, S};
use crate::catalog::{par, simd::W as Wide};

pub mod dunes;
pub mod erosion;
pub mod landforms;

/// Samples to a side with the rim that a child needs.
pub const W: usize = layers::W;
pub const MARGIN: usize = layers::RIM;

// Noise streams. Their values shape the world.
const RELIEF: u64 = 0x5641_4C4C;
pub const FOLD: u64 = RELIEF + 301;
pub const JOINT: u64 = RELIEF + 401;
pub const WARP: u64 = RELIEF + 501;
pub const ROCK: u64 = RELIEF + 601;
pub const RESISTANCE: u64 = RELIEF + 708;

/// Without the rim that only a child needs.
pub fn crop<T: Copy>(raster: &[T]) -> Vec<T> {
    const SKIP: usize = MARGIN - HALO;
    let mut out = Vec::with_capacity(raster.len().min(S * S));
    for row in raster.chunks_exact(W).skip(SKIP).take(S) { out.extend_from_slice(&row[SKIP..SKIP + S]) }
    out
}

/// Which samples lie below the sea but not under it, or nothing.
fn hollows(ground: &[i32], water: &[i32]) -> Vec<u8> {
    let low: Vec<_> = ground.iter().zip(water).map(|(&ground, &water)| (ground <= 0 && water != DRY) as u8).collect();
    if low.contains(&1) { low } else { Vec::new() }
}

/// `hollows` between those of the parent.
fn between(low: &[u8], id: Id) -> Vec<u8> {
    if low.is_empty() { return Vec::new() }
    (0..W * W).map(|k| id.between(k % W, k / W, MARGIN).into_iter().fold(0, |any, i| any | low[i])).collect()
}

/// A tile down to `DRAINED`.
pub fn tile(parent: Option<&Tile>, id: Id, world: &Map) -> Tile {
    let above: &[i32] = parent.map_or(&[], |p| &p.uncut);
    if id.level < DRAINED {
        let [uncut, mut water] = world.measured(id, above);
        let mut t = Tile { id, height: crop(&uncut), ..Default::default() };
        if id.level >= rivers::WIDEST { t.streams = world.streams(id) }
        if id.level == rivers::LEVEL {
            let mut ground = uncut.clone();
            t.falls = falls::find(id, &mut water, &mut ground);
            let buried = world.buried();
            t.falls.retain(|f| !buried(f.a, f.b));
            t.low = hollows(&ground, &water);
            t.height = crop(&ground);
        }
        (t.uncut, t.water) = (uncut, crop(&water));
        if id.level == rivers::LEVEL { t.still = water }
        return t;
    }
    let p = parent.unwrap();
    let water = amplify::inherit_water(&p.water, &p.height, id, HALO, stream::BANK_GRADE);
    let mut ground = tile::subdivide(above, id, W);
    let low = between(&p.low, id);
    if low.is_empty() && ground.iter().all(|&z| z <= 0) {
        let mut height = crop(&ground);
        let Survey { uncut, known, cap, .. } = world.refine(id, p, &[], &[], &mut height);
        return Tile { id, height, water, uncut, known, cap, ..Default::default() };
    }
    let sand = dunes::ashore(id, world, &ground, &water);
    walls::stand(&mut ground, W, id.cell() as f32, &sand);
    let smooth = if water.is_empty() { Vec::new() } else { crop(&ground) };
    roughen(above, id, &low, &sand, &mut ground);
    erosion::carve(&mut ground, &low, &sand, id);
    let mut height = crop(&ground);
    amplify::keep_dry(p, id, &mut height);
    amplify::preserve_shores(&mut height, &smooth, &water, id.cell() as f32);
    amplify::watered(p, world, Tile { id, height, water, streams: amplify::inherit_streams(p, id, world), ..Default::default() }, &sand, &[])
}

/// Raises folds as rough as the measured ground is at twice their size, on land but for its `sand`.
fn roughen(parent: &[i32], id: Id, low: &[u8], sand: &[f32], ground: &mut [i32]) {
    // How far each of the parent's samples stands off the mean of those around it, in metres, and that over a neighbourhood.
    let mut bend = vec![0.0f32; W * W];
    for j in 1..W - 1 {
        for k in j * W + 1..(j + 1) * W - 1 { bend[k] = (4 * parent[k] - parent[k - 1] - parent[k + 1] - parent[k - W] - parent[k + W]).abs() as f32 * 0.25e-3 }
    }
    let mut rough = vec![0.0f32; W * W];
    for j in 2..W - 2 {
        for k in j * W + 2..(j + 1) * W - 2 { rough[k] = [k - W, k, k + W].iter().flat_map(|&k| &bend[k - 1..k + 2]).fold(0.0, |sum, z| sum + z) / 9.0 }
    }
    let band = par::band(W * W, W);
    par::chunks(ground, band, |b, out| for (row, out) in out.chunks_exact_mut(W).enumerate() {
        let j = b * band / W + row;
        for (block, out) in out.chunks_mut(8).enumerate() {
            let amplitude = Wide::each(|k| {
                let i = 8 * block + k;
                let Some(&z) = out.get(k) else { return 0.0 };
                let at = id.between(i, j, MARGIN)[0];
                let z = tile::metres(z);
                let above_sea = noise::ramp(if !low.is_empty() && low[j * W + i] != 0 { z.abs() } else { z }, 0.0, 12.0);
                above_sea * noise::bilerp(rough[at], rough[at + 1], rough[at + W], rough[at + W + 1], 0.5 * (i & 1) as f32, 0.5 * (j & 1) as f32)
            });
            let firm = if sand.is_empty() { Wide::all(1.0) } else { 1.0 - Wide::each(|k| sand[(j * W + 8 * block + k).min(W * W - 1)]) };
            let lift = tile::mms(firm * landforms::uplift(id, &id.points(8 * block, j, MARGIN), amplitude));
            for (z, lift) in out.iter_mut().zip(lift) { *z += lift }
        }
    });
}
