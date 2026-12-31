//! Tiles past `DRAINED` inherit water, add relief, then carve channels.
use super::earth::layers;
use super::map::{Map, Survey};
use super::tile::{self, Crown, DRY, Id, SUNK, Tile};
use super::{falls, noise, stream::{self, Stream}};
use crate::catalog::layout::{DRAINED, HALO, N, S};

pub mod detail;

/// The streams of a parent that reach a tile, in halves as long as they still bend.
pub fn inherit_streams(parent: &Tile, id: Id, world: &Map) -> Vec<Stream> {
    let (cell, measured) = (id.cell() as f32, id.level == DRAINED || !parent.known.is_empty());
    let mut streams = Vec::new();
    for s in &parent.streams {
        let halves = if id.level <= stream::BENT { &s.halves()[..] } else { std::slice::from_ref(s) };
        streams.extend(halves.iter().filter(|s| id.touches(s.a, s.b, s.influence(cell, world, measured))));
    }
    streams
}

pub fn tile(parent: &Tile, id: Id, world: &Map, crowns: &[Crown], snow: &[i32]) -> Tile {
    let water = inherit_water(&parent.water, &parent.height, id, HALO, stream::BANK_GRADE);
    let mut height = tile::refine(&parent.height, id, world);
    keep_dry(parent, id, &mut height);
    let streams = inherit_streams(parent, id, world);
    let original = if water.is_empty() && parent.uncut.is_empty() && streams.is_empty() { Vec::new() } else { height.clone() };

    detail::apply(parent, id, world, snow, &water, &mut height);
    detail::tree_wells(id, world, crowns, &mut height);
    detail::tails(parent, id, world, &mut height);
    stream::clear(id, &streams, &original, &mut height);
    preserve_shores(&mut height, &original, &water, id.cell() as f32);
    watered(parent, world, Tile { id, height, water, streams, ..Default::default() }, &[], &original)
}

/// Gives a tile what more is known of its ground, the `sand` there, and its falls, and cuts its streams.
pub fn watered(parent: &Tile, world: &Map, mut t: Tile, sand: &[f32], original: &[i32]) -> Tile {
    let survey = world.refine(t.id, parent, sand, original, &mut t.height);
    t.falls = falls::near(parent, t.id);
    if !survey.share.is_empty() {
        // A survey tells the banks, up to which it lies level.
        t.still = inherit_water(&parent.still, &[], t.id, layers::RIM, 0.0);
        falls::part(&t.falls, t.id, layers::RIM, &parent.still, &[], &mut t.still, &mut []);
    }
    stream::carve_channels(parent, t.id, &t.streams, &survey, &t.still, &mut t.height, &mut t.water);
    falls::part(&t.falls, t.id, HALO, &parent.water, &parent.height, &mut t.water, &mut t.height);
    Survey { uncut: t.uncut, known: t.known, cap: t.cap, etch: t.etch, .. } = survey;
    t
}

/// Keeps what lies between dry samples above the sea there, below which the curve through them may dip.
pub fn keep_dry(parent: &Tile, id: Id, height: &mut [i32]) {
    let land = &parent.height;
    for (k, z) in height.iter_mut().enumerate().filter(|(_, z)| **z <= 0) {
        let least = id.between(k % S, k / S, HALO).into_iter().map(|i| if parent.water.get(i).is_some_and(|&w| w != DRY) { 0 } else { land[i] }).min().unwrap();
        if least > 0 { *z = least }
    }
}

/// The levels between those of a parent, whose `land` tells where the sea is, and which fall by a `grade` under dry banks, in rasters with so many
/// samples around either tile.
pub fn inherit_water(above: &[i32], land: &[i32], id: Id, margin: usize, grade: f32) -> Vec<i32> {
    if above.is_empty() { return Vec::new() }
    let (side, fall) = (N + 1 + 2 * margin, tile::mm(grade * id.cell() as f32));
    (0..side * side).map(|k| {
        let around = id.between(k % side, k / side, margin);
        let levels = around.map(|k| above[k]);
        if levels == [levels[0]; 4] { return levels[0] }
        water_midpoint(levels, around.iter().filter(|&&k| above[k] == DRY && land.get(k).is_some_and(|&z| z <= 0)).count() as i32, fall)
    }).collect()
}

/// Interpolate wet neighbours and extend the water table downhill under dry banks. Where so many lie under the `sea` it comes down to that.
fn water_midpoint(levels: [i32; 4], sea: i32, fall: i32) -> i32 {
    let wet = levels.iter().filter(|&&z| z != DRY && z != SUNK);
    let (sum, count) = wet.fold((0, 0), |(sum, count), z| (sum + z, count + 1));
    if count == 0 { return if levels.contains(&SUNK) { SUNK } else { DRY } }
    if sea > 0 { return (sum / (count + sea)).max(1) }
    (sum + count / 2) / count - (4 - count) * fall / 2
}

/// Fade relief through the shallows so the waterline can meander across the parent grid.
pub fn preserve_shores(height: &mut [i32], original: &[i32], water: &[i32], cell: f32) {
    let width = (0.08 * cell).max(0.10);
    for ((z, &ground), &level) in height.iter_mut().zip(original).zip(water).filter(|(_, level)| **level != DRY) {
        let clearance = tile::metres(ground - level);
        let weight = noise::smoothstep(noise::ramp(clearance, -width, 2.0 * width));
        let lift = tile::metres(*z - ground);
        let limited = lift.clamp(-width, width);
        let full = noise::ramp(clearance, width, 3.0 * width);
        *z = ground + tile::mm(weight * (limited + full * (lift - limited)));
    }
}
