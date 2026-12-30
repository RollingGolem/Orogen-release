//! Biome and climate at eight points, keeping what the map holds around the last ones.
use super::{AREA, Map, NONE, Texels, texel, texels};
use crate::catalog::layout::{CLINGS, HALO, HEATH_HOLD, LAPSE, MAP, PIXEL, ROOT, ROOT_HOLD, S, TURF_HOLD};
use crate::catalog::simd::{M, W};
use crate::catalog::{biome, rock};
use crate::worldgen::climate::{self, Heights, SNOWLINE};
use crate::worldgen::earth::finer::Glaciers;
use crate::worldgen::traits::{BIOMES, Biome};
use crate::worldgen::{noise, spatial::Points, tile::Id};
use std::{array::from_fn, cell::OnceCell};

/// Traits blended across the borders of biomes.
#[derive(Clone, Copy, Default)]
pub struct Traits { pub forest: W, pub grove: [W; 2], pub roughness: W, pub rock_bias: W, pub winter: W }

const FRAY: u64 = 0x4652_4159;

pub struct Patch<'a> {
    pub map: &'a Map,
    glaciers: Glaciers<'a>,
    icy: bool,
    /// The map pixels before the points.
    first: [usize; 8],
    /// The map's bytes for trees, rain, sand, winter, summer, snow and the rain of winter at the corners around each point.
    corners: [[W; 4]; 7],
    /// How high floods rise and salt lies there, and whether either does.
    tops: [[W; 4]; 2],
    low: bool,
    /// Biomes at the four corners around each point, a bit for each of them, and their shares, which sum to one.
    ids: [[u8; 8]; 4],
    here: u32,
    shares: [W; biome::COUNT],
    /// The rocks at those corners, which of them lie in level beds, and how far the points lie from the first of them towards the others.
    rocks: [[u8; 8]; 4],
    beds: [W; 4],
    along: [W; 2],
    /// Whether sand can lie loose anywhere on the tile.
    pub sandy: bool,
    pub traits: Traits,
    pub heights: Heights,
    /// °C of the air at sea level in the coldest quarter of the year.
    pub coldest: W,
    /// Metres per year, and that of the coldest quarter against a quarter of it.
    pub rain: W,
    pub wintry: W,
    /// Share of the ground under loose sand.
    pub sand: W,
    /// Whether the rock lies in level beds.
    pub layered: M,
    /// Metres above the sea up to which a great river floods the ground, and up to which salt lies on it, or `map::NONE`.
    pub flood: W,
    pub salt: W,
    /// What `place` found.
    place: OnceCell<[W; 2]>,
}

/// What a level told at the corners around points is there, by those that have it. In quarters of a metre to metres. Towards the corners that have
/// none it dives ever deeper from where fewer than `least` do, and so meets the ground, however far below, before it comes to the border of a pixel.
fn over(tops: &[W; 4], t: &Texels, least: W) -> W {
    let share = [(1.0 - t.u) * (1.0 - t.v), t.u * (1.0 - t.v), (1.0 - t.u) * t.v, t.u * t.v];
    let (mut sum, mut total) = (W::ZERO, W::ZERO);
    for (&top, share) in tops.iter().zip(share) {
        let known = top.gt(NONE);
        sum += known.pick(share * top, W::ZERO);
        total += known.pick(share, W::ZERO);
    }
    total.gt(0.0).pick((0.25 * sum - 200.0 * (least - total).atleast(0.0)) / total.atleast(1e-9), W::all(NONE))
}

/// Noise of so many metres' grain.
fn fray(at: &Points, grain: f64) -> W { noise::each(FRAY + grain as u64, |k| [at.x[k] / grain, at.y[k] / grain]) }

/// Where something holds, as shares.
#[inline(always)]
fn held(on: impl Fn(usize) -> bool) -> W { W::each(|k| on(k) as u8 as f32) }

impl Map {
    pub fn patch(&self, id: Id) -> Patch<'_> {
        let [low, high] = [0, S - 1].map(|k| { let at = id.point(k, k, HALO); texel(at[0], at[1]).first });
        let none = W::all(NONE);
        let mut p = Patch {
            map: self, glaciers: self.finer.glaciers(), icy: false, first: [low; 8], corners: Default::default(), tops: Default::default(), low: false, ids: Default::default(), here: 0,
            shares: Default::default(), rocks: Default::default(), beds: Default::default(), along: Default::default(), sandy: true, traits: Default::default(),
            heights: Default::default(), coldest: W::ZERO, rain: W::ZERO, wintry: W::ZERO, sand: W::ZERO, layered: M::default(), flood: none, salt: none,
            place: OnceCell::new(),
        };
        p.read();
        p.sandy = low != high || p.corners[2].iter().any(|c| c.first() > 0.0);
        p
    }
}

impl Patch<'_> {
    #[inline(always)]
    fn lone(&self) -> bool { self.here.is_power_of_two() }

    /// Reads the map around the points.
    fn read(&mut self) {
        let (land, c) = (self.map.land, &self.map.climate);
        self.icy = self.first.into_iter().any(|p| self.glaciers.near(p));
        (self.here, self.low) = (0, false);
        for corner in 0..4 {
            let i = self.first.map(|k| k + (corner & 1) + (corner >> 1) * MAP);
            self.ids[corner] = i.map(|i| land[i] & 15);
            self.rocks[corner] = i.map(|i| land[i] >> rock::KIND_BITS);
            for id in self.ids[corner] { self.here |= 1 << id }
            self.beds[corner] = held(|k| rock::BEDDED[self.rocks[corner][k] as usize]);
            let maps = [c.trees, c.rain, c.sand, c.winter, c.summer, c.snow, c.frost];
            for (corners, map) in self.corners.iter_mut().zip(maps) { corners[corner] = W::each(|k| map[i[k]] as f32) }
            for (top, tops) in self.tops.iter_mut().enumerate() {
                tops[corner] = W::each(|k| self.map.plains[top * AREA + i[k]] as f32);
                self.low |= tops[corner].gt(NONE).any();
            }
        }
        self.place.take();
        self.shares = Default::default();
        if self.lone() {
            self.shares[self.here.trailing_zeros() as usize] = W::all(1.0);
            self.blend();
        }
    }

    /// Moves to other points.
    pub fn enter(&mut self, at: &Points) {
        let t = texels(at);
        if t.first != self.first {
            self.first = t.first;
            self.read();
        }
        self.along = [t.u, t.v];
        let [trees, rain, sand, winter, summer, snow, frost] = self.corners.map(|c| noise::bilerps(c, t.u, t.v));
        self.rain = climate::wet(rain);
        self.wintry = climate::wet(frost) / self.rain.atleast(0.01);
        self.coldest = climate::warm(winter);
        let summer = climate::warm(summer);
        self.heights = Heights { trees: climate::high(trees), snow: climate::high(snow), summer, mild: climate::mild(summer, self.coldest) };
        self.sand = sand / 255.0;
        self.layered = noise::bilerps(self.beds, t.u, t.v).gt(0.5);
        (self.flood, self.salt) = (W::all(NONE), W::all(NONE));
        if self.low {
            let least = 0.5 + 1.6 * (0.45 * fray(at, 9100.0) + 0.3 * fray(at, 2700.0) + 0.15 * fray(at, 900.0) + 0.1 * fray(at, 300.0) - 0.5);
            [self.flood, self.salt] = [0, 1].map(|top| over(&self.tops[top], &t, least.clamp(0.06, 0.94)));
        }
        if self.lone() { return }
        // Interpolating each biome's presence at the corners keeps a lone one at exactly one.
        for id in self.biomes() { self.shares[id] = noise::bilerps(from_fn(|c| held(|k| self.ids[c][k] as usize == id)), t.u, t.v).atleast(0.0) }
        self.blend();
    }

    /// The biomes at the corners.
    #[inline(always)]
    fn biomes(&self) -> impl Iterator<Item = usize> + use<> { let here = self.here; (0..biome::COUNT).filter(move |id| here >> id & 1 == 1) }

    fn blend(&mut self) {
        let mean = |value: fn(&Biome) -> f32| self.biomes().fold(W::ZERO, |sum, id| sum + self.shares[id] * value(&BIOMES[id]));
        self.traits = Traits {
            forest: mean(|b| b.forest), grove: [mean(|b| b.grove[0]), mean(|b| b.grove[1])], roughness: mean(|b| b.roughness),
            rock_bias: mean(|b| b.rock_bias), winter: mean(|b| b.winter),
        };
    }

    /// The rain of a year against what its warmth could draw from the ground, as `keptRain` in `engine/shaders/ground.slang`.
    pub fn kept(&self, temperature: W) -> W {
        // Cold leaves the heights far above the woods as bare as drought does.
        (14.4 * self.rain / ((1.0 - self.traits.winter) * temperature.atleast(2.0))).atmost(3.0) * temperature.step(-5.0, -1.5)
    }

    /// The steepest that soil lies at a temperature, as `soilHold` in `engine/shaders/ground.slang`.
    pub fn hold(&self, temperature: W, elevation: W) -> W { 0.55 + self.clothed(temperature, elevation) + 0.35 * self.sand }

    /// How much steeper turf and roots let it lie, as `clothed` there.
    pub fn clothed(&self, temperature: W, elevation: W) -> W {
        TURF_HOLD * self.turf(temperature) + ROOT_HOLD * self.lush(temperature) + HEATH_HOLD * self.heath(temperature, elevation)
    }

    /// How well dwarf shrubs thrive, which close to mats over open ground where winters are hard, as `heath` there.
    pub fn heath(&self, temperature: W, elevation: W) -> W {
        self.kept(temperature).ramp(0.17, 0.54) * (self.coldest - LAPSE * elevation).ramp(2.0, -4.0) * temperature.ramp(-4.0, -0.5) * temperature.ramp(14.0, 6.5)
    }

    /// How well the scrub of dry summers thrives, which closes to such mats too, as `garrigue` there.
    pub fn garrigue(&self, temperature: W) -> W { 0.75 * self.biome(biome::MAQUIS) * self.kept(temperature).ramp(0.2, 0.5) }

    /// How firm a sward grows, which thrives where it is wet and mild, and how far warmth and rain clothe every slope.
    pub fn turf(&self, temperature: W) -> W { (self.kept(temperature).step(1.1, 2.6) * temperature.step(-1.0, 3.0)).max(self.lush(temperature)) }
    fn lush(&self, temperature: W) -> W { self.rain.step(0.9, 1.9) * temperature.step(1.5, 16.0) }

    /// How much steeper than elsewhere faces hold their snow, by how cold it lies, as `clings` in `engine/shaders/weather.slang`.
    pub fn clings(&self, chill: W) -> W { 1.0 + CLINGS * chill.ramp(SNOWLINE + 2.5, SNOWLINE - 1.0) * self.rain.ramp(1.0, 2.4) * self.wintry.ramp(0.9, 0.4) }

    /// How far points lie between two latitudes and two longitudes, which blur over a degree.
    pub fn between(&self, latitudes: [f32; 2], longitudes: [f32; 2]) -> W {
        let [latitude, longitude] = self.place();
        (latitude - latitudes[0]).unit() * (latitudes[1] - latitude).unit() * (longitude - longitudes[0]).unit() * (longitudes[1] - longitude).unit()
    }

    /// Degrees north and east. Only some ask for them, and they take long to find.
    pub fn place(&self) -> [W; 2] {
        *self.place.get_or_init(|| {
            let mut at = [[0.0; 2]; 8];
            for k in 0..8 {
                if k > 0 && self.first[k] == self.first[k - 1] { at[k] = at[k - 1]; continue }
                let [x, y] = [self.first[k] % MAP, self.first[k] / MAP].map(|n| (n + 1) as f64 * PIXEL - 0.5 * ROOT);
                let place = self.map.sheet.at(x, y);
                at[k] = [place.latitude() as f32, place.longitude() as f32];
            }
            [0, 1].map(|axis| W::each(|k| at[k][axis]))
        })
    }

    /// Share of the ground in a biome.
    #[inline(always)]
    pub fn biome(&self, id: u8) -> W { self.shares[id as usize] }

    /// Metres inside mountain glaciers. On the ice sheets and in broad cells the climate tells how far ice reaches.
    pub fn glaciers(&self, at: &Points, elevation: W, span: f32) -> W {
        if span <= 256.0 && !self.icy { return W::all(-640.0) }
        let ends = (5.5 + 5.5 * self.rain.step(0.8, 3.0)) / LAPSE;
        let land = 1.0 - self.biome(biome::SEA);
        // Where it knows none, any land is iced on which snow lies through the year down to the sea.
        let share = land.gt(0.02).pick(self.biome(biome::ICE) / land.atleast(0.02), self.heights.snow.step(150.0, 50.0));
        let broad = ((share - 0.5) * PIXEL as f32).min(10.0 * (ends - self.heights.snow + elevation));
        if span > 256.0 { return broad }
        W::each(|k| self.glaciers.inside([at.x[k], at.y[k]]).unwrap_or_else(|| broad.lane(k)))
    }

    /// Share of hard rock around the points.
    pub fn hard(&self) -> W { noise::bilerps(from_fn(|c| held(|k| rock::HARD[self.rocks[c][k] as usize])), self.along[0], self.along[1]) }

    /// The rock under a point, taken from the corner that a roll of the dice picks by how near it is.
    pub fn rock(&self, k: usize, roll: f32) -> u8 {
        let (u, v) = (self.along[0].lane(k), self.along[1].lane(k));
        let up = roll < v;
        let rest = if up { roll / v } else { (roll - v) / (1.0 - v) };
        self.rocks[(up as usize) << 1 | (rest < u) as usize][k]
    }
}
