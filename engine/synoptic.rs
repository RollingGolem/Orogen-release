//! The sky over any place at any time, as a function of the climate alone. Lows travel with the prevailing wind and trail their fronts, waves of thunder
//! drift west through the tropics, and the day's heat raises the rest.
use crate::camera::{DEGREE, compass};
use crate::catalog::{layout::{LAPSE, PLANET}, math::{m32, m64}, par, rng, simd::{D, V, W, d3}};
use crate::screens::fixed;
use crate::worldgen::{earth::sheet::{angles, zenith}, noise::{self, over, ramp, smoothstep, unit2}};
use std::{array::from_fn, f32::consts::{PI, TAU}};

const SEED: u64 = 0x534B_5945_5331;
/// Lows alive at any time, by eights, of which the last are waves of the tropics, and how many times each is born in a year. Every other one is of the
/// south.
const LOWS: usize = 112;
const WAVES: usize = 44;
const BIRTHS: f64 = 56.0;
/// Seconds that one lives.
const LIFE: f64 = DAYS * DAY / BIRTHS;
const DAY: f64 = 86_400.0;
/// Of a year, which ends as it began.
const DAYS: f64 = 365.0;
const YEARLY: f64 = std::f64::consts::TAU / DAYS;
/// Beyond so many of its radii a low is not felt.
const REACH: f32 = 2.4;
/// Millimetres an hour that no cloud exceeds.
const CLOUDBURST: f32 = 55.0;
/// How unevenly rain falls: the power of an exponential draw, and the mean of that.
const BURSTS: f32 = 1.7;
const BURSTS_MEAN: f32 = 1.545;

/// What hangs over a place, as shares of the sky, and what falls from it.
#[derive(Clone, Copy, Default)]
pub struct Sky {
    /// The low sheet: stratus, or nimbostratus where it rains. Thunderheads stand in it as `tower` says.
    pub deck: f32,
    pub tower: f32,
    pub cumulus: f32,
    /// Altocumulus, which closes to altostratus, then cirrus, which closes to cirrostratus.
    pub middle: f32,
    pub high: f32,
    /// Millimetres an hour.
    pub rain: f32,
    pub dust: f32,
    /// Metres a second.
    pub wind: [f32; 2],
    /// °C that the air mass and the hour add to the climate's mean.
    pub warmer: f32,
    /// How clear the air is in which fog can form where the wind lets it.
    pub calm: f32,
}

/// The climate and ground of a place.
#[derive(Clone, Copy)]
pub struct Site {
    /// The unit vector to it from the Earth's centre, its degrees north, and how many hours its sun is ahead of that at 0° east.
    up: D,
    latitude: f32,
    ahead: f64,
    /// °C at sea level in the season of growth, less some degrees, and of the air in the warmest and in the coldest quarter of the year.
    pub warmth: f32,
    year: [f32; 2],
    /// Metres a year.
    pub rain: f32,
    /// Elevation in metres, of the sea nought.
    pub height: f32,
    pub land: bool,
}

pub fn site(up: D, warmth: f32, year: [f32; 2], rain: f32, height: f32, land: bool) -> Site {
    let [north, east] = angles(up);
    Site { up, latitude: (north / DEGREE) as f32, ahead: east * (12.0 / std::f64::consts::PI), warmth, year, rain, height, land }
}

/// How far the north is into its winter, from 0 at the height of its summer.
pub fn winter(seconds: f64) -> f32 { 0.5 - 0.5 * m64::cos((seconds / DAY - 201.0) * YEARLY) as f32 }
/// How it cools: 0 in its spring, 1 in its autumn.
pub fn cooling(seconds: f64) -> f32 { winter(seconds + 0.25 * DAYS * DAY) }

/// Degrees of frost times days by the date beyond those that make ice which bears a walker, and those of warmth that a summer brings, as `winterOf` in
/// floes.slang counts them. `year` holds the means of the warmest and the coldest quarter over the point of freezing, and `melts` the metres that a day
/// of thaw wears off.
pub fn frozen(year: [f32; 2], north: bool, melts: f32, seconds: f64) -> (f64, f64) {
    let days = DAYS as f32 / TAU;
    let (mean, swing) = (0.5 * (year[0] + year[1]), ((year[0] - year[1]) / 1.8).max(0.01));
    // It freezes from so many radians before the coldest day until as many after it.
    let half = m32::acos((mean / swing).clamp(-1.0, 1.0));
    let phase = m32::atan2(1.0 - 2.0 * cooling(seconds), 2.0 * winter(seconds) - 1.0) + if north { 0.0 } else { PI };
    let now = (phase + half).rem_euclid(TAU) - half;
    let last = now.min(half);
    let frost = days * (swing * (m32::sin(last) + m32::sin(half)) - mean * (last + half));
    let thaw = days * (mean * (now - last) - swing * (m32::sin(now) - m32::sin(last)));
    let thick = (0.08 + melts * thaw) / 0.025;
    let warmth = (2.0 * days * (swing * m32::sin(half) - mean * half) + DAYS as f32 * mean).max(0.0);
    ((frost - thick * thick - 15.0) as f64, warmth as f64)
}

impl Site {
    /// The hour of its solar day, `seconds` into the year at 0° east.
    pub fn hour(&self, seconds: f64) -> f32 { (seconds / 3600.0 + self.ahead).rem_euclid(24.0) as f32 }

    /// °C of the air at an altitude under a sky. Seasons of the south are half a year from those of the north, as `northAt` in weather.slang.
    pub fn temperature(&self, sky: &Sky, altitude: f32, seconds: f64) -> f32 {
        let (cold, north) = (winter(seconds), ease(self.latitude, -10.0, 10.0));
        self.year[0] + (self.year[1] - self.year[0]) * (1.0 - cold + (2.0 * cold - 1.0) * north) - LAPSE * altitude + sky.warmer
    }

    /// How far a place is desert, whose storms carry dust in place of rain.
    pub fn arid(&self) -> f32 { ramp(self.rain, 0.28, 0.14) * ramp(self.warmth, 6.0, 12.0) }

    /// How damp the still air of a night is, from 0 to 1. Such air lies in tracts, each day elsewhere.
    pub fn damp(&self, seconds: f64) -> f32 { ease(carried(900, self.up * PLANET, D::ZERO, seconds, 130_000.0), 0.38, 0.72) }
}

struct Low {
    /// Unit vectors from the Earth's centre to its middle, and from there to the east and to the nearer pole.
    middle: V,
    east: V,
    pole: V,
    /// The Earth's diameter over its radius.
    scale: f32,
    strength: f32,
    /// Radians by which its winds have turned the air of its middle against that of its rim.
    wound: f32,
    tropical: bool,
}

/// A low that is felt at a place, which lies so many of its radii to the east and to the pole of its middle, and where the air that is there now lay
/// before the low wound it up.
#[derive(Clone, Copy, Default)]
struct Felt { low: usize, at: [f32; 2], from: [f32; 2], r: f32 }

/// The lows of one moment, and for each eight of them their middles by axis and the cosine beyond which they are not felt.
pub struct Chart { seconds: f64, lows: Vec<Low>, rims: Vec<[W; 4]> }

pub fn chart(seconds: f64) -> Chart {
    let lows: Vec<Low> = (0..LOWS).map(|k| {
        let turn = seconds / LIFE + k as f64 * 0.618034;
        let born = noise::hash(SEED + k as u64, turn.floor().rem_euclid(BIRTHS) as i64, 0);
        let age = over(turn);
        let (a, b) = (unit2(born), unit2(rng::mix(born)));
        let tropical = k >= LOWS - WAVES;
        let strength = m32::sin(PI * age as f32).max(0.0).sqrt() * (0.62 + 0.38 * b[1]);
        // Its birthplace in degrees from the equator, metres a second to the east and to the pole, and its radius.
        let (latitude, east, pole, radius) = if tropical { (4.0 + 19.0 * a[1], -4.5 - 2.5 * b[0], 0.6f32, 430_000.0 + 260_000.0 * b[1]) }
            else { (37.0 + 27.0 * a[1], 8.0 + 5.0 * b[0], 1.6, 520_000.0 + 420_000.0 * b[1]) };
        let side = if k % 2 == 0 { 1.0 } else { -1.0 };
        let turned = age * LIFE / (PLANET * DEGREE);
        let up = zenith(side * (latitude as f64 + turned * pole as f64), 360.0 * a[0] as f64 + turned * east as f64 / m64::cos(latitude as f64 * DEGREE));
        let level = compass(up);
        let wound = strength * if tropical { 3.2 } else { 0.6 + 2.6 * age as f32 };
        Low { middle: up.single(), east: level.0.single(), pole: (level.1 * side).single(), scale: 2.0 * PLANET as f32 / radius, strength, wound, tropical }
    }).collect();
    let bound = |l: &Low| { let far = REACH / l.scale; (1.0 - far * far) / (1.0 + far * far) };
    let rims = lows.chunks_exact(8).map(|l| from_fn(|axis| W::each(|k| if axis < 3 { l[k].middle.lane(axis) } else { bound(&l[k]) }))).collect();
    Chart { seconds, lows, rims }
}

/// Wind of the general circulation to the east and north: easterly trades, westerlies, and a weak polar easterly that ends at the pole.
fn prevailing(latitude: f32) -> [f32; 2] {
    let far = latitude.abs();
    let west = ease(far, 25.0, 38.0) * (1.0 - 1.35 * ease(far, 63.0, 76.0)) * ease(far, 90.0, 76.0);
    let trade = 1.0 - ease(far, 21.0, 31.0);
    [7.0 * west - 6.0 * trade, (1.9 * west - 2.6 * trade) * (latitude / 8.0).clamp(-1.0, 1.0)]
}

/// What the air does before the climate says how much water it holds.
struct Air {
    /// Lift that brings rain, whose highest values the climate turns into its wet hours.
    lift: f32,
    /// How much of that lift is convective.
    tower: f32,
    deck: f32,
    middle: f32,
    high: f32,
    cumulus: f32,
    warmer: f32,
    wind: [f32; 2],
    /// How much of a low is felt, from 0 to 1.
    storm: f32,
    heat: f32,
}

/// Eases between two thresholds.
#[inline(always)]
fn ease(value: f32, low: f32, high: f32) -> f32 { smoothstep(ramp(value, low, high)) }

/// Noise in space, which has no seam on the globe, stretched to vary as much as noise on a plane.
fn field(salt: u64, at: D, width: f64) -> f32 {
    let p = at * (1.0 / width);
    let layer = p.z().floor();
    let seed = rng::mix(SEED.wrapping_add(salt)).wrapping_add(layer as i64 as u64);
    let [low, high] = [seed, seed.wrapping_add(1)].map(|seed| noise::value(seed, p.x(), p.y()));
    0.5 + 1.16 * (low + (high - low) * noise::smoothstep64(p.z() - layer) as f32 - 0.5)
}

/// A field that moves with the prevailing wind. Two copies take turns, so that neighbouring winds do not draw it out.
fn carried(salt: u64, at: D, wind: D, seconds: f64, width: f64) -> f32 {
    let copy = |k: u64| {
        let turn = seconds / DAY + 0.5 * k as f64;
        let age = over(turn);
        field(salt + 97 * k + turn.floor().rem_euclid(DAYS) as u64 * 7919, at - wind * (age * DAY), width) * (1.0 - (2.0 * age as f32 - 1.0).abs())
    };
    copy(0) + copy(1)
}

/// From -1 before dawn to 1 in the warmest hour.
fn afternoon(hour: f32) -> f32 { m32::cos((hour - 15.0) * PI / 12.0) }

impl Chart {
    /// °C that the hour adds.
    pub fn warmth(&self, s: &Site) -> f32 { 5.0 * afternoon(s.hour(self.seconds)) }

    /// Even without fronts, cumulus needs moist air and a warm surface lifting it.
    pub fn fair(&self, s: &Site, wind: [f32; 2]) -> Sky {
        let warmer = self.warmth(s);
        let rise = if s.land { ramp(warmer, -2.5, 4.0) } else { 0.69 - 0.035 * warmer };
        let damp = ramp(s.rain, 0.10, 1.45);
        let mut sky = Sky { high: 0.19 + 0.23 * damp, wind, calm: 1.0, warmer, ..Default::default() };
        sky.cumulus = (0.16 + 0.84 * damp) * (0.06 + 0.57 * rise) * ramp(s.temperature(&sky, s.height, self.seconds), -4.0, 15.0);
        sky
    }

    /// The lows felt at a place, how many they are, and in metres where its air came from as they wound it up.
    fn felt(&self, up: V) -> ([Felt; 16], usize, D) {
        let (mut out, mut count, mut origin) = ([Felt::default(); 16], 0, V::ZERO);
        for (eight, rim) in self.rims.iter().enumerate() {
            // Most are out of reach.
            let mut near = (rim[0] * up.x() + rim[1] * up.y() + rim[2] * up.z()).gt(rim[3]).bits();
            while near != 0 && count < out.len() {
                let k = 8 * eight + near.trailing_zeros() as usize;
                near &= near - 1;
                let low = &self.lows[k];
                let scale = low.scale / (1.0 + up.dot(low.middle));
                let (u, v) = (up.dot(low.east) * scale, up.dot(low.pole) * scale);
                let r = m32::hypot(u, v);
                let (sin, cos) = m32::sin_cos(low.wound / (1.0 + 4.0 * r * r) * ease(r, REACH, 1.0));
                let from = [u * cos + v * sin, v * cos - u * sin];
                out[count] = Felt { low: k, at: [u, v], from, r };
                count += 1;
                origin += (low.east * (from[0] - u) + low.pole * (from[1] - v)) * (2.0 * PLANET as f32 / low.scale);
            }
        }
        (out, count, origin.into())
    }

    fn air(&self, s: &Site) -> Air {
        let (steady, level) = (prevailing(s.latitude), compass(s.up));
        let (east, north) = (level.0.single(), level.1.single());
        let hour = s.hour(self.seconds);
        let afternoon = afternoon(hour);
        let cooler = LAPSE * s.height;
        let summer = ramp(s.warmth - cooler, 0.0, 24.0);
        let (felt, count, origin) = self.felt(s.up.single());
        let (at, wind) = (s.up * PLANET + origin, level.0 * steady[0] as f64 + level.1 * steady[1] as f64);
        let [cells, clusters, wander] = [(300, 110_000.0), (500, 420_000.0), (700, 1_900_000.0)].map(|(salt, width)| carried(salt, at, wind, self.seconds, width));
        // The jets draw the broad pattern out along the circles of latitude, and meander.
        let drawn = d3(1.0, 1.0, 2.6);
        let meander = d3(0.0, 0.0, 2_400_000.0 * (wander - 0.5) as f64 + 220_000.0 * (clusters - 0.5) as f64);
        let broad = carried(1, (at + meander) * drawn, wind * drawn, self.seconds, 1_300_000.0);
        // Land heats through the morning and lets go at dusk. The sea hardly notices, and stirs most before dawn.
        let heat = if s.land { ease(hour, 8.0, 14.5) * ease(hour, 21.0, 16.5) } else {
            // Trades meet in a belt that follows the sun by some weeks.
            let season = m64::cos((self.seconds / DAY - 225.0) * YEARLY) as f32;
            let off = (s.latitude - 7.0 * season - 14.0 * (clusters - 0.5)) / 5.0;
            0.36 - 0.12 * afternoon + 0.5 * m32::exp(-off * off)
        };

        let mut a = Air {
            lift: 0.0, tower: 0.0, deck: 0.0, middle: ease(broad, 0.55, 0.85) * 0.5, high: ease(cells * 0.25 + broad * 0.75, 0.42, 0.8) * 0.65,
            cumulus: 0.0, warmer: if s.land { 5.0 } else { 1.0 } * afternoon, wind: steady, storm: 0.0, heat,
        };
        let (mut front, mut burst) = (0.0f32, 0.0f32);
        for &Felt { low, at, from, r } in &felt[..count] {
            let low = &self.lows[low];
            let strength = low.strength;
            let share = strength * ease(r, REACH, 1.0);
            a.storm = a.storm.max(share);
            // Air turns around the middle, to the left in the north, and leans in towards it.
            let q = r / 0.55;
            let speed = if low.tropical { 9.0 } else { 16.5 } * share * 2.0 * q / (1.0 + q * q);
            let way = (low.east * (-at[1] - 0.3 * at[0]) + low.pole * (at[0] - 0.3 * at[1])) * (speed / r.max(0.05));
            a.wind = [a.wind[0] + way.dot(east), a.wind[1] + way.dot(north)];
            if low.tropical {
                // Clusters of thunderheads under the ice that they shed.
                burst = burst.max(strength * ease(r + 1.9 * (0.55 - clusters), 1.15, 0.45));
                a.high = a.high.max(strength * ease(r + 1.6 * (0.55 - clusters) + 0.8 * (0.5 - cells), 1.5, 0.5));
                continue;
            }
            let (u, v) = (from[0] + 0.5 * (broad - 0.5), from[1] + 0.4 * (clusters - 0.5));
            // The warm front curves out east of the middle, and the cold front trails behind towards the equator.
            let ahead = v - if u > 0.0 { 0.06 - 0.34 * u * u } else { 0.06 };
            let behind = if v < 0.0 { -0.06 - 0.42 * v * v } else { -0.06 } - u;
            let sheet = ease(ahead, -0.05, 0.04) * ease(ahead, 0.46, 0.2) * ease(u, -1.0, -0.3) * ease(r, 1.35, 0.8);
            let trail = ease(r, 2.3, 1.4);
            let line = (1.0 - ease(behind.abs(), 0.02, 0.12)) * ease(v, 0.05, -0.08) * trail;
            let cold = ease(behind, 0.0, 0.14) * ease(v, 0.35, -0.1) * ease(r, 2.0, 1.0);
            let warm = ease(ahead, 0.03, -0.06) * ease(behind, 0.05, -0.06) * ease(r, 1.8, 1.0);
            // Warm air climbs all along the cold front and spreads its ice ahead of it.
            let climbing = ease(behind, 0.12, 0.0) * ease(behind, -0.6, -0.15) * ease(v, 0.3, -0.1) * trail;
            front = front.max(strength * sheet);
            let squall = strength * line * (0.75 + 0.5 * cells);
            if squall > front { a.tower = a.tower.max(ease(squall, 0.25, 0.7)) }
            front = front.max(squall);
            burst = burst.max(0.72 * strength * cold * ease(cells, 0.38, 0.8));
            let low = ease(ahead, -0.08, 0.0) * ease(ahead, 0.55, 0.3) * ease(u, -1.1, -0.3) * ease(r, 1.5, 1.0);
            a.deck = a.deck.max(strength * (0.55 * warm).max(low).max(1.0 - ease(behind.abs(), 0.05, 0.2)) * trail);
            let middle = ease(ahead, -0.05, 0.08) * ease(ahead, 0.85, 0.45) * ease(u, -1.1, -0.2) * ease(r, 1.8, 1.2);
            a.middle = a.middle.max(strength * middle.max(0.8 * climbing));
            let high = ease(ahead, 0.0, 0.2) * ease(ahead, 1.3, 0.8) * ease(u, -1.2, -0.1) * ease(r, 2.2, 1.5);
            a.high = a.high.max(strength * high.max(climbing));
            // Behind the front the sky sweeps clear, but for showers.
            let clear = 1.0 - 0.9 * strength * cold;
            a.high *= clear;
            a.middle *= clear;
            a.warmer += strength * (4.0 * warm - 5.0 * cold);
            a.heat += strength * cold * (0.45 - 0.3 * a.heat);
        }
        // The heat of the day breaks out where the air is already ripe for it, most over warm land.
        let ripe = ease(0.35 * cells + 0.45 * clusters + 0.2 * broad, 0.42, 0.74) * summer * (0.35 + 0.65 * heat);
        let thunder = burst * (0.45 + 0.55 * heat) * (0.45 + 0.75 * cells);
        let convective = thunder.max(0.85 * ripe * heat);
        if convective > front { a.tower = a.tower.max(ease(convective, 0.1, 0.45)) }
        a.lift = front.max(convective) + 0.10 * cells;
        a.cumulus = ease(a.heat, 0.05, 0.75) * ramp(s.warmth + a.warmer - cooler, -4.0, 12.0) * (0.45 + 0.75 * cells);
        // The sea breeds low sheets where cool water lies under quiet air.
        if !s.land { a.deck = a.deck.max(0.7 * ease(0.8 * broad + 0.2 * cells, 0.52, 0.72) * ramp(s.warmth, 22.0, 14.0)) }
        let gust = 0.66 + 0.26 * a.heat;
        a.wind = [a.wind[0] * gust + 5.0 * (broad - 0.5), a.wind[1] * gust + 5.0 * (cells - 0.5)];
        a
    }

    pub fn sky(&self, s: &Site, past: &Climatology) -> Sky {
        let a = self.air(s);
        let wet = wet_hours(s.warmth, s.rain);
        // The wettest hours of the year are the climate's own, and their rain adds up to its own.
        let dry = (1.0 - past.rank(s, a.lift)) / wet.max(1e-4);
        let hourly = s.rain * 1000.0 / (8760.0 * wet.max(1e-4));
        let rain = if dry < 1.0 { (hourly / BURSTS_MEAN * m32::pow(-m32::ln(dry.max(2e-3)), BURSTS)).min(CLOUDBURST) } else { 0.0 };
        // Its clouds gather for longer than they rain.
        let gathering = ease(dry, 2.3, 1.05) * ramp(s.rain, 0.03, 0.2);
        let moist = ramp(s.rain, 0.12, 1.3);
        let deck = (a.deck * (0.2 + 0.8 * moist)).max(gathering);
        let strength = m32::hypot(a.wind[0], a.wind[1]);
        let shade = deck.max(0.6 * a.middle);
        Sky {
            deck, tower: a.tower * ramp(rain, 0.0, 1.5).max(0.6 * gathering), rain,
            cumulus: a.cumulus * (0.16 + 0.84 * moist) * (1.0 - deck) * (1.0 - 0.5 * a.middle),
            middle: a.middle * (0.45 + 0.55 * moist), high: a.high,
            dust: s.arid() * ramp(strength, 10.0, 17.0) * (0.35 + 0.65 * a.heat.min(1.0)) * (1.0 - ramp(rain, 0.1, 1.0)),
            wind: a.wind, warmer: a.warmer * if a.warmer > 0.0 { 1.0 - 0.6 * shade } else { 1.0 } - 2.0 * deck,
            calm: (1.0 - shade) * (1.0 - a.storm * 0.5),
        }
    }
}

const BANDS: usize = 22;
const WARMTHS: usize = 4;
const DRAWS: usize = 320;
/// Degrees from the equator, which both hemispheres share.
const LEAST: f32 = 2.0;
const BAND: f32 = 4.0;
const COOLEST: f32 = -8.0;
const WARMTH: f32 = 12.0;

/// How the lift is spread over a year, by bands of latitude, warmth and whether land lies there.
pub struct Climatology { pub ranks: Vec<f32> }

pub fn climatology() -> Climatology {
    let mut ranks = vec![0.0; 2 * BANDS * WARMTHS * DRAWS];
    // Steps that fall on every hour alike.
    let moments = par::map(DRAWS, |k| chart(k as f64 * 101_700.0));
    par::chunks(&mut ranks, DRAWS, |b, out| {
        let latitude = LEAST + BAND * (b / 2 / WARMTHS) as f32;
        let warmth = COOLEST + WARMTH * (b / 2 % WARMTHS) as f32;
        for (k, (lift, moment)) in out.iter_mut().zip(&moments).enumerate() {
            *lift = moment.air(&site(zenith(latitude as f64, 360.0 * k as f64 * 0.618034), warmth, [warmth, warmth], 1.0, 0.0, b % 2 == 1)).lift;
        }
        out.sort_unstable_by(f32::total_cmp);
    });
    Climatology { ranks }
}

impl Climatology {
    /// The share of the year in which the lift at a place is less.
    fn rank(&self, s: &Site, lift: f32) -> f32 {
        let row = ((s.latitude.abs() - LEAST) / BAND).clamp(0.0, (BANDS - 1) as f32 - 0.001);
        let column = ((s.warmth - COOLEST) / WARMTH).clamp(0.0, (WARMTHS - 1) as f32 - 0.001);
        let (i, j) = (row as usize, column as usize);
        let [a, b, c, d] = from_fn(|k| {
            let draws = &self.ranks[DRAWS * (2 * ((i + (k >> 1)) * WARMTHS + j + (k & 1)) + s.land as usize)..][..DRAWS];
            let less = draws.partition_point(|draw| *draw < lift);
            let below = if less == 0 { 0.0 } else { draws[less - 1] };
            let above = draws.get(less).map_or(below + 0.25, |draw| *draw);
            (less as f32 + ramp(lift, below, above.max(below + 1e-6))) / (DRAWS + 1) as f32
        });
        noise::bilerp(a, b, c, d, column - j as f32, row - i as f32).clamp(0.0, 0.9999)
    }
}

/// The share of its hours in which a climate has rain. Warm rain falls in fewer and heavier hours.
pub fn wet_hours(warmth: f32, rain: f32) -> f32 { (1.0 - m32::exp(-0.13 * rain)) * (1.0 - 0.55 * ramp(warmth, 10.0, 26.0)) }

impl Sky {
    /// The cloud that an observer would name first.
    pub fn genus(&self) -> &'static str {
        match self {
            s if s.deck > 0.5 => if s.tower > 0.5 { "cumulonimbus" } else if s.rain > 0.2 { "nimbostratus" } else { "stratus" },
            s if s.cumulus > 0.55 => "cumulus congestus",
            s if s.middle > 0.55 => "altostratus",
            s if s.cumulus > 0.12 => "cumulus",
            s if s.middle > 0.25 => "altocumulus",
            s if s.high > 0.55 => "cirrostratus",
            s if s.high > 0.15 => "cirrus",
            s if s.deck > 0.2 => "stratocumulus",
            _ => "clear",
        }
    }
}

/// Where the wind comes from, and its strength.
pub fn blowing(wind: [f32; 2]) -> String {
    let turn = m32::atan2(-wind[1], -wind[0]) * 4.0 / PI;
    let point = ["E", "NE", "N", "NW", "W", "SW", "S", "SE"][turn.round().rem_euclid(8.0) as usize % 8];
    format!("{point} {} m/s", fixed(m32::hypot(wind[0], wind[1]), 0))
}
