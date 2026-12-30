//! How high trees and snow lie, rain, sand and the seasons, from `earth/climate.rs`.
use super::map::{AREA, Map, Texel, pixel, texel};
use super::{noise, tile::Id};
use crate::catalog::layout::{COLDEST, HALO, HIGHEST, LAPSE, LOWEST, MAP, S, SEASONS_HEIGHT, SEASONS_WIDTH, WARMEST, WETTEST};
use crate::catalog::{par, simd::W};
use std::array::from_fn;

/// Snow lies through the year below this warmth.
pub const SNOWLINE: f32 = -3.0;

pub struct Climate {
    /// How high trees grow, and from where on snow lies through the summer: shares of the way from `LOWEST` to `HIGHEST` for each pixel.
    pub trees: &'static [u8],
    pub snow: &'static [u8],
    /// The root of the share of `WETTEST` that falls in a year.
    pub rain: &'static [u8],
    /// Share of the ground under loose sand.
    pub sand: &'static [u8],
    /// How warm the air is at sea level in the warmest and in the coldest quarter of the year: shares of the way from `COLDEST` to `WARMEST`.
    pub summer: &'static [u8],
    pub winter: &'static [u8],
    /// As `rain`, if it fell all year as it does in the coldest quarter.
    pub frost: &'static [u8],
    /// The roots of the shares of red, green and blue light that the ground throws back where it lies bare, and how sure they are: a map of each.
    pub hues: &'static [u8],
}

/// °C at sea level, metres of rain a year and metres above the sea from filtered bytes of the maps.
#[inline(always)] pub fn warm(byte: W) -> W { COLDEST + byte * ((WARMEST - COLDEST) / 255.0) }
#[inline(always)] pub fn wet(byte: W) -> W { byte * byte * (WETTEST / 65025.0) }
#[inline(always)] pub fn high(byte: W) -> W { LOWEST + byte * ((HIGHEST - LOWEST) / 255.0) }

/// What the climate makes of the height of a place.
#[derive(Clone, Copy, Default)]
pub struct Heights {
    /// Metres above the sea where trees end, and from which on snow lies through the summer.
    pub trees: W,
    pub snow: W,
    /// °C at sea level in the warmest quarter of the year, and by which plants fare there: the warmest month less some degrees.
    pub summer: W,
    pub mild: W,
}

impl Heights {
    /// °C that the air cools from a place up to where trees end, negative above that.
    #[inline(always)]
    pub fn under(&self, elevation: W) -> W { LAPSE * (self.trees - elevation) }

    /// °C by which plants fare `elevation` metres above the sea, 1.5 where trees end. It falls faster in the woods below their edge than the air does.
    /// Beyond that edge the summer alone tells how far herbs go on, high in the mountains or on the plains of the Arctic: they close at -1.5, where the
    /// warmest quarter has 3.5 °C, and end at -5, where it has 1.5. As `climateOn` in weather.slang.
    #[inline(always)]
    pub fn temperature(&self, elevation: W) -> W {
        let (under, air) = (self.under(elevation), self.summer - LAPSE * elevation);
        let open = (1.5 + 3.0 * under / (air - under - 3.5).atleast(2.0)).min(1.75 * (air - 3.5) - 1.5);
        let edge = under.lt(0.0).pick(open, 1.5 + under);
        edge + (self.mild - LAPSE * elevation - edge) * edge.ramp(4.5, 10.5)
    }

    /// °C by which snow fares there: it lasts through the summer below `SNOWLINE`.
    #[inline(always)]
    pub fn chill(&self, elevation: W) -> W { SNOWLINE + LAPSE * (self.snow - elevation) }
}

/// °C at sea level by which plants fare, from the air of the warmest and of the coldest quarter.
#[inline(always)]
pub fn mild(summer: W, winter: W) -> W {
    let year = summer - winter;
    summer + 0.05 * year - 3.5 - 2.5 * (0.044 * year).atmost(1.0)
}

/// What a raster holds about a texel.
#[inline(always)]
pub fn mean<T: Copy + Into<f32>>(raster: &[T], t: Texel) -> W {
    let [a, b, c, d] = [0, 1, MAP, MAP + 1].map(|k| raster[t.first + k].into());
    W::all(noise::bilerp(a, b, c, d, t.u, t.v))
}

/// Pixels of the map to either side whose mean a point of `seasons` holds.
const AROUND: usize = 3;

/// Some of the maps with the bytes of each pixel beside each other, as the GPU reads them.
fn beside<const K: usize>(maps: [&[u8]; K]) -> Vec<u8> {
    let mut out = vec![0; K * AREA];
    par::chunks(out.as_chunks_mut::<K>().0, MAP, |row, out| {
        let rows = maps.map(|m| &m[row * MAP..][..MAP]);
        for (i, out) in out.iter_mut().enumerate() { *out = rows.map(|r| r[i]) }
    });
    out
}

impl Climate {
    /// Metres of rain in a year.
    #[inline]
    pub fn rains(&self, x: f64, y: f64) -> f32 { wet(mean(self.rain, texel(x, y))).first() }

    /// Metres above the sea where trees end.
    #[inline]
    pub fn trees(&self, x: f64, y: f64) -> f32 { high(mean(self.trees, texel(x, y))).first() }

    /// °C of the air at sea level in the warmest and in the coldest quarter of the year.
    pub fn year(&self, x: f64, y: f64) -> [f32; 2] { [self.summer, self.winter].map(|raster| warm(mean(raster, texel(x, y))).first()) }

    /// What the climate at a point makes of its height.
    pub fn heights(&self, x: f64, y: f64) -> Heights {
        let (t, year) = (texel(x, y), self.year(x, y).map(W::all));
        Heights { trees: high(mean(self.trees, t)), snow: high(mean(self.snow, t)), summer: year[0], mild: mild(year[0], year[1]) }
    }

    /// How high trees grow, rain, summer and winter; and how high snow lies, and how much falls in winter.
    pub fn air(&self) -> Vec<u8> { beside([self.trees, self.rain, self.summer, self.winter]) }
    pub fn snows(&self) -> Vec<u8> { beside([self.snow, self.frost]) }
    pub fn colours(&self) -> Vec<u8> { beside(from_fn::<_, 4, _>(|k| &self.hues[k * AREA..][..AREA])) }
}

impl Map {
    /// Summer and winter by longitude from 180° W and latitude from the south pole, whatever the sheet does there: pairs of the bytes that the GPU
    /// reads as shares of 65535, on the scale of theirs.
    pub fn seasons(&self) -> Vec<u8> {
        const SIDE: usize = 2 * AROUND + 1;
        let mut out = vec![0; 4 * SEASONS_WIDTH * SEASONS_HEIGHT];
        par::chunks(&mut out, 4 * SEASONS_WIDTH, |row, out| for (column, out) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let degree = |k: usize, count: usize, all: f64| (k as f64 + 0.5) * all / count as f64 - all / 2.0;
            let at = self.sheet.place(degree(row, SEASONS_HEIGHT, 180.0), degree(column, SEASONS_WIDTH, 360.0));
            let middle = pixel(at[0], at[1]);
            let [x, y] = [middle % MAP, middle / MAP].map(|k| k.saturating_sub(AROUND).min(MAP - SIDE));
            for (out, raster) in out.as_chunks_mut::<2>().0.iter_mut().zip([self.climate.summer, self.climate.winter]) {
                let sum: usize = (y..y + SIDE).flat_map(|y| &raster[y * MAP + x..][..SIDE]).map(|&b| b as usize).sum();
                *out = ((sum * 257 / (SIDE * SIDE)) as u16).to_le_bytes();
            }
        });
        out
    }

    /// The least height above the sea in a tile from which on snow lies through the summer.
    pub fn snows(&self, id: Id) -> f32 {
        let [first, last] = [0, S - 1].map(|k| { let at = id.point(k, k, HALO); texel(at[0], at[1]).first });
        let least = (first / MAP..=last / MAP + 1).flat_map(|row| &self.climate.snow[row * MAP..][first % MAP..=last % MAP + 1]).min();
        high(W::all(*least.unwrap() as f32)).first()
    }
}
