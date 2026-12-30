//! The whole Earth at a glance: how high each pixel of the map lies, and the picture that the chart lays on its globe. Both begin in the south-west.
use crate::catalog::{biome, layout::{MAP, N, ROOT}, par, simd::{V, v3}};
use crate::worldgen::{earth::layers::{BEYOND, RIM, W}, map::{AREA, Map}, noise, tile::{DRY, Id, TOP}};

pub struct Atlas {
    /// Metres of the ground, or `BLANK` where the sheet does not reach.
    pub ground: Vec<i16>,
    /// sRGB from the low byte.
    pub picture: Vec<u32>,
    /// The shares of the sheet's width and height at which a grid of longitudes and latitudes lies, from 180° west and the south pole on. Open sea
    /// that the sheet leaves out has those of the nearest that it holds.
    pub places: Vec<[f32; 2]>,
}

/// Longitudes of the grid, and half as many latitudes.
pub const ACROSS: usize = 1024;

pub const BLANK: i16 = i16::MIN;
/// The level whose cells are the map's pixels, and its tiles to a side.
const LEVEL: u8 = 4;
const SIDE: usize = MAP / N;

/// Metres of the ground, or of the lake on it.
#[derive(Clone, Copy)]
struct Pixel { z: i16, lake: bool }

pub fn draw(m: &Map) -> Atlas {
    let mut above = vec![m.measured(TOP, &[])[0].clone()];
    for level in 1..LEVEL {
        let across = 1 << level;
        above = par::map(across * across, |k| {
            let (x, y) = (k % across, k / across);
            let [ground, _] = m.measured(Id { level, x: x as u32, y: y as u32 }, &above[y / 2 * (across / 2) + x / 2]);
            ground
        });
    }
    let mut pixels = vec![Pixel { z: BLANK, lake: false }; AREA];
    par::chunks(&mut pixels, N * MAP, |row, out| for column in 0..SIDE {
        let [ground, water] = m.measured(Id { level: LEVEL, x: column as u32, y: row as u32 }, &above[row / 2 * (SIDE / 2) + column / 2]);
        lay(&ground, &water, column * N, out);
    });
    let mut picture = vec![0; AREA];
    par::chunks(&mut picture, MAP, |row, out| for (column, c) in out.iter_mut().enumerate() { *c = colour(&pixels, m, column, row) });
    let mut places = vec![[0.0; 2]; ACROSS * ACROSS / 2];
    par::chunks(&mut places, ACROSS, |row, out| for (k, place) in out.iter_mut().enumerate() {
        let step = 360.0 / ACROSS as f64;
        let (north, east) = ((row as f64 + 0.5) * step - 90.0, (k as f64 + 0.5) * step - 180.0);
        let [x, y] = m.sheet.place(north, east);
        if m.sheet.holds(x, y) && (m.sheet.at(x, y).latitude() - north).abs() < 0.01 { *place = [x, y].map(|at| (at / ROOT + 0.5) as f32) }
    });
    fill(&mut places);
    Atlas { ground: pixels.iter().map(|p| p.z).collect(), picture, places }
}

/// Lets cells of the grid without a place take that of one beside them, one ring after another.
fn fill(places: &mut [[f32; 2]]) {
    let bare = |places: &[[f32; 2]], k: usize| places[k][0] == 0.0;
    let last = places.len() - ACROSS;
    let around = |k: usize| {
        let (row, column) = (k / ACROSS * ACROSS, k % ACROSS);
        [if row > 0 { k - ACROSS } else { k }, if row < last { k + ACROSS } else { k }, row + (column + 1) % ACROSS, row + (column + ACROSS - 1) % ACROSS]
    };
    let mut ring: Vec<usize> = (0..places.len()).filter(|&k| !bare(places, k)).collect();
    while !ring.is_empty() {
        let next = ring.iter().flat_map(|&k| around(k)).filter(|&k| bare(places, k));
        let taken: Vec<_> = next.filter_map(|k| Some((k, places[around(k).into_iter().find(|&beside| !bare(places, beside))?]))).collect();
        ring.clear();
        for (k, place) in taken {
            if bare(places, k) { ring.push(k) }
            places[k] = place;
        }
    }
}

/// Writes the means of a tile's cells to rows of the map, from a column on, and where lakes lie. Dry basins below the sea count as land at its
/// level.
fn lay(z: &[i32], water: &[i32], left: usize, out: &mut [Pixel]) {
    for (row, out) in out.chunks_exact_mut(MAP).enumerate() {
        for (column, pixel) in out[left..left + N].iter_mut().enumerate() {
            let k = (W + 1) * RIM + row * W + column;
            let around = [k, k + 1, k + W, k + W + 1];
            if around.iter().any(|&k| z[k] <= BEYOND) { continue }
            let level = water.get(k).copied().unwrap_or(DRY);
            let lake = level != DRY && level > z[k];
            let metres = if lake { level / 1000 } else { around.iter().map(|&k| z[k]).sum::<i32>() / 4000 };
            *pixel = Pixel { z: if level == DRY { metres } else { metres.max(1) } as i16, lake };
        }
    }
}

/// What the biomes look like from afar, by ID. The first is land that none claims.
/// Deserts have the colours that have been measured, `PALE` times as bright.
const LAND: [u32; biome::COUNT] = [0x8c9080, 0xe9eff3, 0x9d9a80, 0x4a6350, 0x4c6e4d, 0x66894c, 0x457f45, 0x90935a, 0xb9ae70, 0xdac592, 0xaba657, 0x32703a];
const ROCK: u32 = 0xb5a999;
const PALE: f32 = 1.22;
/// The sea by the root of its share of the deepest, and metres of that.
const SEA: [u32; 3] = [0x86b7c4, 0x2f6b92, 0x0e2546];
const DEEPEST: f32 = 7000.0;
/// Open sea beyond the sheet, some 3,800 m deep.
const OPEN: u32 = 0x1f4a6e;

#[inline(always)]
fn hue(hex: u32) -> V { let [_, r, g, b] = hex.to_be_bytes(); v3(r as f32, g as f32, b as f32) }

fn colour(ground: &[Pixel], m: &Map, column: usize, row: usize) -> u32 {
    let k = row * MAP + column;
    let own = ground[k];
    if own.z == BLANK { return OPEN.swap_bytes() >> 8 | 0xFF00_0000 }
    // How high a pixel beside this one lies, or if that is blank or off the map this one.
    let height = |there: bool, beside: usize| if there && ground[beside].z != BLANK { ground[beside].z } else { own.z } as f32;
    let across = height(column < MAP - 1, k + 1) - height(column > 0, k.wrapping_sub(1));
    let along = height(row < MAP - 1, k + MAP) - height(row > 0, k.wrapping_sub(MAP));
    // Lit from the upper left. Hills show, and mountains do not drown in black.
    let rise = across - along;
    let lit = rise / (rise * rise + 1400.0 * 1400.0).sqrt();
    let z = own.z as f32;
    let c = if own.lake {
        hue(SEA[0])
    } else if z <= 0.0 {
        let deep = 2.0 * (-z / DEEPEST).min(1.0).sqrt();
        let [shore, shelf, abyss] = SEA.map(hue);
        (if deep < 1.0 { shore.lerp(shelf, deep) } else { shelf.lerp(abyss, deep - 1.0) }) * (1.0 + 0.18 * lit)
    } else {
        let (kind, hues) = (m.land[k] & 15, |plane: usize| m.climate.hues[plane * AREA + k] as f32);
        let sure = if kind == biome::DESERT { hues(3) / 255.0 } else { 0.0 };
        let plain = hue(LAND[kind as usize]).lerp(hue(ROCK), 0.5 * noise::ramp(z, 1500.0, 5000.0));
        plain.lerp(v3(hues(0), hues(1), hues(2)) * PALE, sure) * (1.0 + 0.42 * lit)
    };
    let [r, g, b, _] = c.array().map(|v| v as u8);
    u32::from_le_bytes([r, g, b, 255])
}
