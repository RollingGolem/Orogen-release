//! What the sky over the camera does: the clouds and the rain of the moment, and the maps that the shaders read them from.
use crate::catalog::{layout::{self, CLOUD_PERIOD, LAPSE, PLANET, ROOT}, math::{m32, m64}, par, passes::{self, FOG_MAP, WEATHER_MAP as MAP}, rng, rock, simd::{D, W}};
use crate::{app, camera::{self, Eye}, gpu, options::defaults, screens::{date, fixed}, stream::{Streamer, workers::Job}, synoptic::{self, Climatology, Site, Sky}};
use crate::worldgen::{climate, earth::sheet::{Place, Z}, map::{self, Map}, noise::{bilerp, ramp}, tile::Tile};
use std::{array::from_fn, f64::consts::PI, sync::Arc};

/// The wind of the modes without weather of their own, in metres a second to the east and north.
const BREEZE: [f32; 2] = [10.8, 3.6];
const GALE: [f32; 2] = [25.2, 8.4];
/// Millimetres an hour.
pub const DOWNPOUR: f32 = 40.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Off, Fronts, Storm, Overcast }
/// As the command line and `ctl` write them, in the order that a key goes through them.
pub const MODES: [(&str, Mode); 4] = [("off", Mode::Off), ("fronts", Mode::Fronts), ("storm", Mode::Storm), ("overcast", Mode::Overcast)];
impl Mode { pub fn name(self) -> &'static str { MODES[self as usize].0 } }

/// Conditions at the camera.
#[derive(Clone, Copy, Default)]
pub struct State {
    pub sky: Sky,
    /// Precipitation in mm/h.
    pub fall: f32,
    pub snow: f32,
    /// Extinction per metre.
    pub fog: f32,
    pub humidity: f32,
    pub temperature: f32,
}

/// The climate at a point of the sheet, whose place on the globe is `up`. `ground` holds the elevation of each pixel of the map. Open sea that the sheet
/// does not reach has that of its latitude.
fn site(m: &Map, ground: &[i16], at: [f64; 2], up: D) -> Site {
    if !m.sheet.holds(at[0], at[1]) {
        let mild = 28.0 - 32.0 * (up.z() * up.z()) as f32;
        return synoptic::site(up, mild, [mild + 3.0, mild - 3.0], 1.0, 0.0, false);
    }
    let high = height(ground, at);
    let warmth = m.climate.heights(at[0], at[1]).temperature(W::all(high)).first() + LAPSE * high;
    synoptic::site(up, warmth, m.climate.year(at[0], at[1]), m.climate.rains(at[0], at[1]), high.max(0.0), high > 0.0)
}

/// The elevation of the map at a point of the sheet.
fn height(ground: &[i16], at: [f64; 2]) -> f32 { climate::mean(ground, map::texel(at[0], at[1])).first() }

/// How damp the air over a place is under a sky.
fn dampness(s: &Site, sky: &Sky) -> f32 {
    let closed = sky.deck * sky.deck;
    (0.35 + 0.15 * s.rain.min(2.0)) * (1.0 - closed) + closed
}

/// The altitude at which damp air condenses over a point of the sheet: low over its region, the mean of nine places.
fn condensation(m: &Map, ground: &[i16], at: [f64; 2], damp: f32) -> f32 {
    let near = |k: usize| height(ground, [at[0] + REGION * ((k % 3) as f64 - 1.0), at[1] + REGION * ((k / 3) as f64 - 1.0)]).max(0.0);
    let sum = if m.sheet.holds(at[0], at[1]) { (0..9).fold(0.0, |sum, k| sum + near(k)) } else { 0.0 };
    sum / 9.0 + 500.0 + 1600.0 * (1.0 - damp)
}

/// The climate under a point of the weather map, and the place whose axes are the map's there. The map lies about `middle` as the eye's own does, or on
/// the sheet for the chart, which has nothing where the sheet does not reach. `near` is a point of the sheet to look from.
fn under(m: &Map, ground: &[i16], middle: Option<Place>, at: [f64; 2], near: &mut [f64; 2]) -> Option<(Site, Place)> {
    if let Some(p) = middle {
        let up = camera::off(&p, at);
        *near = m.sheet.settle(camera::flat(&p, at), Z { re: near[0], im: near[1] });
        if !m.sheet.holds(near[0], near[1]) { *near = m.sheet.under(up) }
        return Some((site(m, ground, *near, up), p));
    }
    if !m.sheet.holds(at[0], at[1]) { return None }
    *near = at;
    let p = m.sheet.at(at[0], at[1]);
    Some((site(m, ground, at, p.up), p))
}

/// What the compass tells of a wind, along the sheet's axes at a place.
fn along(p: &Place, wind: [f32; 2]) -> [f32; 2] {
    let [x, y] = p.north().map(|n| n as f32);
    [wind[0] * y + wind[1] * x, wind[1] * y - wind[0] * x]
}

/// How much of a place's hollows a morning fills with mist. It gathers through the night in cool, damp, quiet air, and over the wettest woods in warm air
/// too, and lifts after dawn.
fn misty(s: &Site, sky: &Sky, seconds: f64) -> f32 {
    let hour = s.hour(seconds);
    let cool = ramp(s.temperature(sky, s.height, seconds) - 11.0 * ramp(s.rain, 1.5, 2.5), 16.0, 8.0);
    let most = ramp(hour, 0.0, 4.0) * ramp(hour, 10.5, 7.5) * ramp(s.rain, 0.35, 0.9) * sky.calm * cool;
    if most > 0.0 { most * s.damp(seconds) } else { 0.0 }
}

/// Fragments of low cloud under a damp sky. Strong winds mix them back into the deck.
fn scud(s: &Site, sky: &Sky) -> f32 {
    let still = ramp(m32::hypot(sky.wind[0], sky.wind[1]), 10.0, 3.0);
    ramp(s.rain, 0.85, 2.4) * ramp(dampness(s, sky), 0.73, 0.91) * still
}

/// The sky that a mode brings to a place, under a `steady` wind if one was asked for.
fn over(mode: Mode, steady: Option<[f32; 2]>, chart: &synoptic::Chart, past: &Climatology, s: &Site) -> Sky {
    let mut sky = match mode {
        Mode::Off => chart.fair(s, BREEZE),
        Mode::Storm => {
            let arid = s.arid();
            let rain = DOWNPOUR * (0.25 + 0.75 * ramp(s.rain, 0.2, 2.0)) * (1.0 - arid);
            Sky { deck: 1.0 - 0.7 * arid, tower: 1.0 - arid, rain, dust: arid, wind: GALE, warmer: 0.4 * chart.warmth(s) - 2.0, ..Default::default() }
        }
        Mode::Overcast => Sky { deck: 1.0, middle: 0.6, wind: BREEZE, warmer: 0.3 * chart.warmth(s), ..Default::default() },
        Mode::Fronts => chart.sky(s, past),
    };
    sky.wind = steady.unwrap_or(sky.wind);
    if mode == Mode::Fronts || steady.is_some() { sky.calm *= ramp(m32::hypot(sky.wind[0], sky.wind[1]), 7.5, 3.5) }
    sky
}

const INTERVAL: f64 = 0.25;
/// Fronts cross a hundredth of the weather map's finest texel in this many seconds.
const LASTS: f64 = 8.0;
const LAND_LEVEL: u8 = 7;
/// Metres between the places whose mean lifts the low clouds.
const REGION: f64 = 16_000.0;
/// Metres that thunderheads rise over the low sheets, and how far off they show from the ground.
const TOWERS: f32 = 7500.0;
const TOWERS_SEEN: f64 = 90_000.0;
/// Metres past the horizon that the highest clouds show, and the least width of the weather map.
const CLOUDS: f64 = 390_000.0;
const NARROWEST: f64 = ROOT / 16.0;
const LAND_SMOOTH: f64 = 5.0;
/// The cosine by which the wind may stray from the way its gusts roll, and seconds in which they die down before they turn.
const VEER: f32 = 0.985;
const LULL: f32 = 2.5;

defaults! {
    Weather<'a> {
        mode: Mode = Mode::Off,
        /// The wind to the east and north that blows whatever the mode, if one was asked for.
        steady: Option<[f32; 2]>,
        past: &'a Climatology = const { &Climatology { ranks: vec![] } },
        state: State,
        /// The wind at the camera along the sheet's axes, in metres a second.
        wind: [f32; 2],
        /// Smoothed land elevation under the camera, and the altitude of the base of the low clouds.
        land: f64 = f64::NAN,
        base: f64 = f64::NAN,
        /// Metres of the sheet that the clouds have blown, wrapped every `CLOUD_PERIOD`. At first as far as this wind takes them in the year so far, so
        /// that each moment has a sky of its own.
        drift: [f64; 2] = [f64::NAN; 2],
        /// Where the eye lies in the noise of the clouds, wrapped alike, and the way of the sheet's axis in it. Both last where the sheet is torn.
        afloat: [f64; 2],
        turn: [f64; 2] = [1.0, 0.0],
        stood: Option<(Place, [f64; 2])>,
        /// The way that gusts roll, in eighths so that their pattern joins where the drift wraps, and their strength.
        gust_way: [f32; 2],
        gusts: f32 = 1.0,
        /// The middle of the maps of the relief, then that of the last ones asked for and a hash of the tiles at their corners, zero for none.
        fog_centre: [f64; 2],
        fog_sought: [f64; 2],
        fog_tiles: u64,
        /// The greatest extinction per metre of mist within sight.
        mist: f32,
        scud: f32,
        /// What the weather map shows, whether a newer one is being drawn, and whether low cloud, rain or dust is on it.
        shown: Option<Scene>,
        asked: bool,
        active: bool,
        /// Metres from the base of the low clouds to the highest tops within sight.
        deep: f32 = passes::SHEETS,
        /// How brightly lightning flashes, from 0 to 1.
        flash: f32,
        /// Ground contact and integer path seed plus fractional seconds since the leader. Zero stays in the clouds.
        struck: [f64; 2],
        path: f32,
        striking: f64 = -1.0,
        brewing: f64,
        /// Seconds since the maps were checked.
        age: f64 = f64::INFINITY,
    }
}

/// A weather map: the mode, the wind asked for, the time of year, the middle, or none for the chart's, and the width in metres of the sheet and about that middle.
#[derive(Clone, Copy)]
pub struct Scene { mode: Mode, steady: Option<[f32; 2]>, seconds: f64, middle: Option<Place>, span: f64, pub side: f64 }

pub struct Painted { pub scene: Scene, pub pixels: Vec<u8> }

/// The middle of the maps of the relief under the fog and the tiles at their corners, of which they touch no others.
pub struct Land { centre: [f64; 2], corners: Vec<Arc<Tile>> }
pub struct Relief { centre: [f64; 2], texels: Vec<u16> }

/// What a worker has drawn.
pub enum Drawn { Sky(Painted), Fog(Relief) }

/// Seconds between chances of a strike.
const STRIKE_STEP: f64 = 0.07;
const STRIKES: u64 = 0x424F_4C54;
const PATHS: u64 = 0x5041_5448;

pub fn begin(mode: Mode, steady: Option<[f32; 2]>, past: &Climatology) -> Weather<'_> { Weather { mode, steady, past, ..Default::default() } }

#[inline(always)]
fn snap(v: f64, cell: f64) -> f64 { (v / cell).round() * cell }
fn turned(by: [f64; 2], v: [f64; 2]) -> [f64; 2] { [by[0] * v[0] - by[1] * v[1], by[0] * v[1] + by[1] * v[0]] }
fn pulse(age: f32, decay: f32) -> f32 { if age < 0.0 { 0.0 } else { m32::exp(-age / decay) } }

/// The greatest share within `far` metres that a layer of the maps holds in a channel.
fn greatest(texels: &[u8], channel: usize, side: f64, far: f64) -> f32 {
    let reach = ((far / (side / MAP as f64)).ceil() as usize + 1).min(MAP / 2);
    let near = MAP / 2 - reach..MAP / 2 + reach;
    let most = texels.as_chunks::<4>().0.chunks_exact(MAP).take(near.end).skip(near.start).flat_map(|row| &row[near.clone()]).map(|t| t[channel]).max();
    most.unwrap_or(0) as f32 / 255.0
}

impl Weather<'_> {
    /// Forgets the land and the maps of the place the eye left.
    pub fn arrive(&mut self, mode: Mode) { *self = begin(mode, self.steady, self.past) }

    /// Moves on to the next mode.
    pub fn cycle(&mut self) {
        self.mode = MODES[(self.mode as usize + 1) % 4].1;
        self.invalidate();
    }

    /// Checks the maps on the next update.
    pub fn invalidate(&mut self) { self.age = f64::INFINITY }

    fn conditions(&self, m: &Map, ground: &[i16], eye: &Eye, seconds: f64) -> State {
        let [x, y, z] = eye.position.xyz();
        let here = site(m, ground, [x, y], eye.place.up);
        let sky = over(self.mode, self.steady, &synoptic::chart(seconds), self.past, &here);
        let temperature = here.temperature(&sky, z.min(11_000.0) as f32, seconds);
        State {
            sky, temperature,
            fog: passes::FOG * misty(&here, &sky, seconds),
            fall: sky.rain * (2.0 - (z - self.land) / (self.base - self.land).max(1.0)).clamp(0.0, 1.0) as f32,
            snow: ramp(temperature, passes::SLEET, passes::SNOWFALL),
            humidity: dampness(&here, &sky),
        }
    }

    /// Sets the conditions at the eye, `seconds` into the year and `dt` after the last update, and uploads the maps that changed. Workers draw new ones
    /// beside the frames, unless they must come out the same each time, `evenly`.
    pub fn update(&mut self, m: &Map, ground: &[i16], s: &Streamer, eye: &Eye, seconds: f64, dt: f64, evenly: bool) {
        let [x, y, z] = eye.position.xyz();
        self.age += dt;
        // Past a tear the sheet's axes lie another way.
        self.shown = self.shown.filter(|shown| shown.middle.is_none_or(|p| p.right.dot(eye.place.right) >= 0.99));
        let refresh = self.age > INTERVAL || self.shown.is_none();

        // Follow kilometre-scale terrain gradually so cloud height changes smoothly.
        let follow = |at: f64, to: f64| if at.is_nan() { to } else { at + (to - at) * (dt / LAND_SMOOTH).min(1.0) };
        self.land = follow(self.land, higher(s.under(x, y, LAND_LEVEL), x, y) as f64);
        self.state = self.conditions(m, ground, eye, seconds);
        self.base = follow(self.base, condensation(m, ground, [x, y], self.state.humidity) as f64);
        self.wind = along(&eye.place, self.state.sky.wind);
        if self.drift[0].is_nan() { self.drift = self.blown(eye, [0.0; 2], seconds) }
        self.float(eye.place, [x, y]);
        if !eye.chart && self.mist <= 0.0 && self.mode == Mode::Off {
            self.fog_tiles = 0;
        } else if !eye.chart && (refresh || self.fog_tiles == 0) {
            // On the lattice of the widest map, and so of all.
            let centre = [x, y].map(|v| snap(v, fog_cell(passes::FOG_LAYERS - 1)));
            let corners = || (0..FOG_CORNERS).map(|k| (fog_corner(k, centre), fog_level(k / 4)));
            let tiles = corners().fold(1, |hash, (at, level)| {
                let id = s.under(at[0], at[1], level).id;
                rng::mix(hash ^ (id.level as u64) << 56 ^ (id.x as u64) << 28 ^ id.y as u64)
            });
            if self.fog_sought != centre || self.fog_tiles != tiles {
                let land = Land { centre, corners: corners().map(|(at, level)| s.under(at[0], at[1], level).clone()).collect() };
                let first = self.fog_tiles == 0;
                (self.fog_sought, self.fog_tiles) = (centre, tiles);
                if first || evenly { self.cover(&relief(land)) } else { s.queue.send(Job::Fog(land)) }
            }
        }
        let horizon = 2.0 * PLANET * (z.max(0.0) / (2.0 * PLANET + z.max(0.0))).sqrt();
        match s.queue.sky() {
            Some(Drawn::Sky(p)) => {
                if self.asked && self.shown.is_some() && p.scene.middle.is_none() == eye.chart { self.take(&p, horizon) }
                self.asked = false;
            }
            Some(Drawn::Fog(r)) if r.centre == self.fog_sought => self.cover(&r),
            _ => {}
        }
        if !refresh { return }
        // As far as clouds show over the horizon, in steps, so that the texels keep their places while the eye climbs.
        let sight = 2.0 * (horizon + CLOUDS);
        let span = if eye.chart { ROOT } else { NARROWEST * m64::exp2((2.0 * m64::log2(sight / NARROWEST)).ceil().max(0.0) / 2.0) };
        let away = self.centre(eye);
        let near = self.shown.filter(|d| d.middle.is_none() == eye.chart);
        let current = near.is_some_and(|d| d.mode == self.mode && d.steady == self.steady && d.span == span && (seconds - d.seconds).abs() < LASTS
            && (m32::hypot(away[0], away[1]) as f64) < d.side / MAP as f64);
        if !current && !(near.is_some() && self.asked) {
            // About a point of the sheet's lattice, whose cells the texels then match.
            let [x, y] = [x, y].map(|v| snap(v, span / MAP as f64));
            let middle = (!eye.chart).then(|| if eye.lost || !m.sheet.holds(x, y) { eye.place } else { m.sheet.at(x, y) });
            let scene = Scene { mode: self.mode, steady: self.steady, seconds, middle, span, side: middle.map_or(span, |p| span * p.scale) };
            if near.is_some() && !evenly {
                self.asked = true;
                s.queue.send(Job::Sky(scene));
            } else { self.take(&Painted { scene, pixels: scene.draw(m, ground, self.past) }, horizon) }
        }
        self.age = 0.0;
    }

    /// Takes up a map of the relief.
    fn cover(&mut self, r: &Relief) {
        self.fog_centre = r.centre;
        gpu::upload_weather(&[], &r.texels);
    }

    /// Takes up a weather map, for an eye with its horizon so many metres away.
    fn take(&mut self, p: &Painted, horizon: f64) {
        let layer = |k: usize| &p.pixels[4 * MAP * MAP * k..][..4 * MAP * MAP];
        self.active = layer(1).iter().any(|b| *b != 0) || self.state.sky.dust > 0.0;
        let sight = horizon.max(TOWERS_SEEN);
        self.deep = passes::SHEETS + TOWERS * greatest(layer(1), 2, p.scene.side, sight);
        self.mist = passes::FOG * greatest(layer(3), 1, p.scene.side, sight);
        self.scud = greatest(layer(3), 2, p.scene.side, passes::RAG_REACH as f64);
        self.shown = Some(p.scene);
        gpu::upload_weather(&p.pixels, &[]);
    }

    /// The middle of the weather map on the eye's.
    pub fn centre(&self, eye: &Eye) -> [f32; 2] { self.shown.and_then(|s| s.middle).map_or([0.0; 2], |p| camera::onto(&eye.place, p.up).map(|v| v as f32)) }

    pub fn state(&self) -> &State { &self.state }

    /// Metres a second of the wind at the camera.
    pub fn speed(&self) -> f32 { m32::hypot(self.wind[0], self.wind[1]) }

    /// When lightning last struck, by a clock of its own, where on the sheet, and whether it came down.
    pub fn stroke(&self) -> (f64, [f64; 2], bool) { (self.striking, self.struck, self.path > 0.0) }

    /// The width in metres of the weather map.
    pub fn side(&self) -> f64 { self.shown.map_or(1.0, |s| s.side) }

    /// Carries the clouds downwind for `wind_dt` seconds, and lets the gusts die down before they follow a wind that has veered.
    pub fn blow(&mut self, eye: &Eye, wind_dt: f64) {
        let ([x, y], [along, aside]) = (self.wind, self.gust_way);
        let strength = m32::hypot(x, y).max(0.01);
        let way = [x / strength, y / strength];
        let kept = (way[0] * along + way[1] * aside) / m32::hypot(along, aside).max(0.01) > VEER;
        let step = wind_dt as f32 / LULL;
        self.gusts = if kept { (self.gusts + step).min(1.0) } else { self.gusts - step };
        let still = self.gust_way == [0.0; 2];
        if !kept && (self.gusts <= 0.0 || still) {
            self.gusts = if still { 1.0 } else { 0.0 };
            self.gust_way = way.map(|v| (8.0 * v).round() / 8.0);
        }
        self.lighten(eye.position, wind_dt);
        self.drift = self.blown(eye, self.drift, wind_dt);
        let by = turned(self.turn, [x as f64, y as f64]);
        self.afloat = from_fn(|k| (self.afloat[k] - by[k] * wind_dt / eye.place.scale).rem_euclid(CLOUD_PERIOD));
    }

    /// Takes the eye through the noise of the clouds as far as it has moved over the sheet.
    fn float(&mut self, here: Place, at: [f64; 2]) {
        let by = match self.stood {
            Some((last, stood)) => {
                let (along, aside) = (last.right.dot(here.right), last.ahead.dot(here.right));
                if along < 0.99 {
                    // The sheet's axes lie another way past a tear.
                    let long = m64::hypot(along, aside).max(1e-9);
                    self.turn = turned(self.turn, [along / long, aside / long]);
                    [0.0; 2]
                } else { turned(self.turn, [at[0] - stood[0], at[1] - stood[1]]) }
            }
            None => [at[0] - self.drift[0], at[1] - self.drift[1]],
        };
        self.afloat = from_fn(|k| (self.afloat[k] + by[k]).rem_euclid(CLOUD_PERIOD));
        self.stood = Some((here, at));
    }

    /// Where the wind takes clouds in `dt` seconds.
    fn blown(&self, eye: &Eye, from: [f64; 2], dt: f64) -> [f64; 2] { from_fn(|k| (from[k] + self.wind[k] as f64 * dt / eye.place.scale).rem_euclid(CLOUD_PERIOD)) }

    /// A faint leader, the return stroke, then two more strokes along the same channel.
    fn lighten(&mut self, eye: D, dt: f64) {
        let before = (self.brewing / STRIKE_STEP).floor() as u64;
        self.brewing += dt;
        self.flash = 0.0;
        let chance = 0.012 * self.state.sky.tower * ramp(self.state.sky.rain, 3.0, 14.0);
        for tick in before + 1..=(self.brewing / STRIKE_STEP).floor() as u64 {
            let start = tick as f64 * STRIKE_STEP;
            if start - self.striking < 0.9 || rng::unit(rng::mix(tick ^ STRIKES)) >= chance { continue }
            self.striking = start;
            // Two in three come down, most of them kilometres away.
            let roll = rng::mix(tick ^ PATHS);
            let draw = |k: u64| rng::unit(rng::mix(roll + k));
            let turn = 2.0 * PI * rng::unit(roll) as f64;
            let far = 1200.0 + 9000.0 * draw(1) as f64;
            self.struck = [eye.x() + far * m64::cos(turn), eye.y() + far * m64::sin(turn)];
            self.path = if draw(2) < 0.67 { 1.0 + (4000.0 * draw(3)).floor() } else { 0.0 };
        }
        let age = (self.brewing - self.striking) as f32;
        if age >= 0.9 { return }
        if self.path > 0.0 { self.path = self.path.floor() + age }
        let t = age - 0.10;
        self.flash = if t < 0.0 { 0.45 * age } else { (pulse(t, 0.052) + 0.8 * pulse(t - 0.147, 0.044) + 0.46 * pulse(t - 0.34, 0.064) + 0.14 * pulse(t, 0.24)).min(1.0) };
    }

    pub fn show(&self) -> String {
        let (s, percent) = (&self.state, |share: f32| fixed(share * 100.0, 0));
        let [low, middle, high, cumulus, dust, fog, humidity] =
            [s.sky.deck, s.sky.middle, s.sky.high, s.sky.cumulus, s.sky.dust, s.fog / passes::FOG, s.humidity].map(percent);
        let (kind, fall, temperature) = (if s.snow > 0.5 { "snow" } else { "rain" }, fixed(s.fall, 1), fixed(s.temperature, 0));
        let (mode, genus, wind) = (self.mode.name(), s.sky.genus(), synoptic::blowing(s.sky.wind));
        format!("weather {mode}: {genus}, low {low}% middle {middle}% high {high}% cumulus {cumulus}%, {kind} {fall} mm/h, dust {dust}%, fog {fog}%, \
            wind {wind}, humidity {humidity}%, {temperature} °C")
    }

    /// The next two days at a point of the sheet, whose ground is so high, a line for every three hours.
    pub fn forecast(&self, m: &Map, ground: &[i16], [x, y]: [f64; 2], high: f64, hours: f64) -> String {
        let p = m.sheet.at(x, y);
        let here = site(m, ground, [x, y], p.up);
        let line = |k| {
            let at = hours + 3.0 * k as f64;
            let s = synoptic::chart(at * 3600.0).sky(&here, self.past);
            let (date, warmth) = (date((at + p.longitude() / 15.0).rem_euclid(app::YEAR)), here.temperature(&s, high as f32, at * 3600.0));
            format!("{date}  {}, {} mm/h, {}, {} °C", s.genus(), fixed(s.rain, 1), synoptic::blowing(s.wind), fixed(warmth, 0))
        };
        let (climate, h, [summer, winter]) = (&m.climate, m.climate.heights(x, y), m.climate.year(x, y));
        let pixel = map::pixel(x, y);
        let [red, green, blue] = from_fn(|k| climate.hues[k * map::AREA + pixel]);
        let about = format!("trees end at {} m, snow lasts from {} m, {} m of rain a year, {} °C in summer and {} °C in winter, {} on {}, bare ground #{red:02x}{green:02x}{blue:02x}", fixed(h.trees.first(), 0),
            fixed(h.snow.first(), 0), fixed(climate.rains(x, y), 2), fixed(summer - LAPSE * high as f32, 1), fixed(winter - LAPSE * high as f32, 1), m.name(x, y),
            rock::IDS[(m.land[pixel] >> rock::KIND_BITS) as usize].to_lowercase());
        std::iter::once(about).chain((0..17).map(line)).collect::<Vec<_>>().join("\n")
    }
}

/// Seconds ago and the share of the snowfall still visible.
const SNOWS: [(f64, f32); 5] = [(3600.0, 0.9), (7200.0, 0.8), (14400.0, 0.6), (28800.0, 0.35), (57600.0, 0.12)];
/// Millimetres an hour that leave the ground white or soaked.
const COVERING: f32 = 2.5;
/// Rows and columns that share their past, and the corners of such cells to a side.
const COARSE: usize = 4;
const CORNERS: usize = MAP / COARSE + 1;
#[inline(always)]
fn byte(share: f32) -> u8 { (share.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 }

/// No point of the sheet.
const FAR: [f64; 2] = [f64::INFINITY; 2];

/// Manhattan distance in texels to the nearest low cloud and rain. Carry both on the wind layer.
fn clearances(texels: &mut [[u8; 16]]) {
    for stride in [1, MAP] {
        for j in 0..MAP {
            let mut gap = [255u8; 2];
            for i in (0..MAP).chain((0..MAP).rev()) {
                let t = &mut texels[j * (MAP + 1 - stride) + stride * i];
                for k in 0..2 {
                    gap[k] = t[10 + k].min(gap[k].saturating_add(1));
                    t[10 + k] = gap[k];
                }
            }
        }
    }
}

impl Scene {
    /// Texels along the map's axes in the layers of weather.slang.
    pub fn draw(&self, m: &Map, ground: &[i16], past: &Climatology) -> Vec<u8> {
        let &Scene { mode, steady, seconds, middle, side, .. } = self;
        let now = synoptic::chart(seconds);
        let before = SNOWS.map(|(ago, share)| (synoptic::chart(seconds - ago), share));
        // How far a texel of a map lies from its middle.
        let offset = |column: usize, row: usize| [column, row].map(|k| ((k as f64 + 0.5) / MAP as f64 - 0.5) * side);
        let soaked = |rain: f32| (rain / COVERING).min(1.0);
        // What lies of the falls before and how high the low clouds hang, at the corners of coarse cells.
        let mut coarse = vec![[0.0f32; 2]; CORNERS * CORNERS];
        par::chunks(&mut coarse, CORNERS, |row, out| {
            let mut near = FAR;
            for (i, [lain, base]) in out.iter_mut().enumerate() {
                let Some((here, _)) = under(m, ground, middle, offset(COARSE * i, COARSE * row), &mut near) else { continue };
                *base = condensation(m, ground, near, dampness(&here, &over(mode, steady, &now, past, &here))) / passes::WEATHER_BASE;
                if mode == Mode::Off { continue }
                for (chart, share) in &before {
                    if *lain >= *share { break }
                    *lain = lain.max(share * soaked(over(mode, steady, chart, past, &here).rain));
                }
            }
        });
        let mut texels = vec![[0u8; 16]; MAP * MAP];
        par::chunks(&mut texels, MAP, |row, out| {
            let mut near = FAR;
            for (column, out) in out.iter_mut().enumerate() {
                (out[10], out[11]) = (255, 255);
                let Some((here, place)) = under(m, ground, middle, offset(column, row), &mut near) else { continue };
                let s = over(mode, steady, &now, past, &here);
                let wind = along(&place, s.wind).map(|v| 0.5 + v / (2.0 * passes::WEATHER_WIND));
                let (u, v) = ((column % COARSE) as f32 / COARSE as f32, (row % COARSE) as f32 / COARSE as f32);
                let c = row / COARSE * CORNERS + column / COARSE;
                let (p, q, r, t) = (coarse[c], coarse[c + 1], coarse[c + CORNERS], coarse[c + CORNERS + 1]);
                let [lain, base] = from_fn(|k| bilerp(p[k], q[k], r[k], t[k], u, v));
                let shares = [s.cumulus, s.dust, s.middle, s.high, s.deck, (s.rain / DOWNPOUR).sqrt(), s.tower, lain.max(soaked(s.rain)), wind[0], wind[1]];
                out[..10].copy_from_slice(&shares.map(byte));
                (out[12], out[13], out[14]) = (byte(base), byte(misty(&here, &s, seconds)), byte(scud(&here, &s)));
                for k in 0..2 { if out[4 + k] != 0 { out[10 + k] = 0 } }
            }
        });
        if mode != Mode::Off { clearances(&mut texels) }
        let layer = |k: usize| texels.iter().map(|t| t.as_chunks::<4>().0[k]).collect::<Vec<_>>();
        [layer(0), layer(1), layer(2), layer(3)].concat().into_flattened()
    }
}

/// Corners of all layers.
const FOG_CORNERS: usize = 4 * passes::FOG_LAYERS;

/// Metres of the sheet to a texel of a layer of the fog maps, and the level of tiles whose cells are as wide.
#[inline(always)]
fn fog_cell(layer: usize) -> f64 { passes::FOG_CELL * (1u64 << (2 * layer)) as f64 }
fn fog_level(layer: usize) -> u8 { m64::log2(ROOT / layout::N as f64 / fog_cell(layer)).round() as u8 }

/// Where a texel lies on the sheet along one axis of a layer centred on `centre`.
#[inline(always)]
fn fog_coordinate(layer: usize, index: usize, centre: f64) -> f64 { (centre + (index as f64 + 0.5 - FOG_MAP as f64 / 2.0) * fog_cell(layer)).clamp(-ROOT / 2.0, ROOT / 2.0) }

/// The place of one of the `FOG_CORNERS`.
fn fog_corner(k: usize, centre: [f64; 2]) -> [f64; 2] { from_fn(|axis| fog_coordinate(k / 4, (k >> axis & 1) * (FOG_MAP - 1), centre[axis])) }

/// Elevation of the ground or water in a tile.
#[inline(always)]
fn higher(t: &Tile, x: f64, y: f64) -> f32 { let [ground, water] = t.surface_at(x, y); ground.max(water) }

/// Each texel joined with those around it, `step` apart as far as `radius` along each axis, and scaled by `share` for each. Whole rows are joined at
/// once, and the map is turned over its diagonal after each axis.
#[inline]
fn swept(from: &[f32], radius: usize, step: usize, share: f32, join: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let (mut map, mut out) = (from.to_vec(), vec![0.0; from.len()]);
    for _axis in 0..2 {
        for row in 0..FOG_MAP {
            let other = |i: usize| &map[(row + i * step).saturating_sub(radius).min(FOG_MAP - 1) * FOG_MAP..][..FOG_MAP];
            let mut sums: [f32; FOG_MAP] = *other(0).first_chunk().unwrap();
            for i in 1..=2 * radius / step { for (sum, z) in sums.iter_mut().zip(other(i)) { *sum = join(*sum, *z) } }
            for (k, sum) in sums.iter().enumerate() { out[k * FOG_MAP + row] = sum * share }
        }
        std::mem::swap(&mut map, &mut out);
    }
    map
}

/// 1 for a place along one axis in the second of the two tiles that a layer may touch there, or else 0.
#[inline(always)]
fn beyond(layer: usize, x: f64, centre: f64) -> usize {
    let side = fog_cell(layer) * layout::N as f64;
    ((x / side).floor() > (fog_coordinate(layer, 0, centre) / side).floor()) as usize
}

/// Texels of a layer that reach about as far as `n` of the first.
fn reach(n: usize, layer: usize) -> usize { ((n + (1 << (2 * layer)) / 2) >> (2 * layer)).max(1) }

/// The least height over a map from which no slope is steeper than air climbs, by a sweep there and one back.
fn climbed(mut map: Vec<f32>, cell: f64) -> Vec<f32> {
    let (beside, across) = (passes::CLIMBS * cell as f32, 1.414 * passes::CLIMBS * cell as f32);
    for _sweep in 0..2 {
        for k in FOG_MAP..map.len() {
            let mut top = map[k].max(map[k - FOG_MAP] - beside);
            if k % FOG_MAP > 0 { top = top.max(map[k - 1] - beside).max(map[k - FOG_MAP - 1] - across) }
            if (k + 1) % FOG_MAP > 0 { top = top.max(map[k - FOG_MAP + 1] - across) }
            map[k] = top;
        }
        map.reverse();
    }
    map
}

/// Each texel given the mean of those around it, `step` apart as far as `radius` along each axis, twice.
fn smoothed(from: &[f32], radius: usize, step: usize) -> Vec<f32> {
    let mean = |map: &[f32]| swept(map, radius, step, 1.0 / (2 * radius / step + 1) as f32, |a, b| a + b);
    mean(&mean(from))
}

impl Land {
    /// The heights of the texels of a layer, as the tiles of another tell them.
    fn heights(&self, layer: usize, tiles: usize) -> Vec<f32> {
        let [across, along] = self.centre.map(|centre| (0..FOG_MAP).map(|k| fog_coordinate(layer, k, centre)).map(|x| (x, beyond(tiles, x, centre))).collect::<Vec<_>>());
        along.iter().flat_map(|&(y, up)| across.iter().map(move |&(x, right)| higher(&self.corners[4 * tiles + right + 2 * up], x, y))).collect()
    }
}

/// The ceiling of the fog, which fills the lowest terrain or water within a mile; how high the land lifts the air that flows over it; the highest ground
/// within four kilometres, where clouds may cling; and the mean height within one. All of them smoothed.
pub fn relief(l: Land) -> Relief {
    let layers = par::map(passes::FOG_LAYERS, |layer| {
        let heights = l.heights(layer, layer);
        let far = |n| reach(n, layer);
        let step = far(4);
        // Mist fills no gully so narrow that only the first tiles tell of it.
        let broad = if layer == 0 { &l.heights(0, 1) } else { &heights };
        let floor = smoothed(&swept(broad, far(24), step, 1.0, f32::min), far(8), step);
        let near = swept(&heights, far(16), step, 1.0, f32::max);
        let wide = smoothed(&swept(&near, far(48), far(32), 1.0, f32::max), far(12), step);
        // The edges of cliffs stand farther out than cells so wide can tell.
        let lifted = smoothed(&climbed(swept(&heights, far(2), 1, 1.0, f32::max), fog_cell(layer)), 1, 1);
        let mean = smoothed(&heights, far(12), step);
        let share = |z: f32| ((z + passes::FOG_CEILING_BIAS) / passes::FOG_CEILING_RANGE * 65535.0).clamp(0.0, 65535.0) as u16;
        (0..floor.len()).flat_map(|k| [floor[k] + passes::FOG_DEEP, lifted[k], wide[k], mean[k]].map(share)).collect::<Vec<_>>()
    });
    Relief { centre: l.centre, texels: layers.concat() }
}
