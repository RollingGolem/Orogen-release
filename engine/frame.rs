//! Advances the simulation, draws one frame, and captures a fixed number of frames after streaming settles.
use crate::app::{App, YEAR, now};
use crate::camera::{DEGREE, Eye, STROLL_STEP};
use crate::catalog::{layout::*, math::m64::*, passes::*, simd::*};
use crate::controls::{Chart, EARLIER, LATER, Screen};
use crate::options::{bad, defaults};
use crate::stream::lod::{CANOPY, TREES};
use crate::worldgen::{earth::sheet::{Place, Z}, noise::smoothstep64};
use crate::{gpu, picture, screens, serve, shaders, synoptic, weather};
use std::{f64::consts::{PI, TAU}, fs, mem::take};

const MAX_STEP: f64 = 0.1;
const TITLE_INTERVAL: u64 = 250_000_000;
/// Whole jitter cycles, so a capture always lands on the same sample of a restarted film.
pub const SETTLE: u32 = 64;
/// Hours a second.
const SCRUB: f64 = 2.0;
/// Seconds a benchmark's view must stay settled before it measures.
const WARMUP: f64 = 0.25;
/// The benchmark camera turns and slides at these rates per second.
const BENCH_TURN: f64 = 0.07;
const BENCH_SLIDE: f64 = 0.8;
/// A server draws for this long after a command, then leaves the GPU to others.
const IDLE: u64 = 5_000_000_000;
/// It leaves after this long, for a start takes a second or two and it holds some 7 GB of video memory.
const LEAVE: u64 = 30_000_000_000;
const WATCH_INTERVAL: u64 = 200_000_000;
/// What a frame may usually take of the device, in milliseconds, and the most that plants are cut coarser for it.
const LONG: f64 = 14.6;
const COARSEST: f64 = 2.0;

defaults! {
    /// Measures for this long, or not at all.
    Benchmark {
        seconds: f64,
        /// Metres per second flown ahead at one height over the ground, in place of the turn and slide.
        flight: f64,
        /// Seconds of warm-up left.
        warmup: f64 = WARMUP,
        elapsed: f64,
        times: Vec<f64>,
    }
}

/// What came of a frame. The last one ends the program, for all is captured or measured, or the menu quits.
pub enum Frame { Drawn, Skipped, Last }

#[derive(PartialEq)]
enum Phase { None, Warming, Measuring, Done }

impl Benchmark {
    /// Counts a frame that took `interval` seconds once the view has settled.
    fn advance(&mut self, interval: f64, loading: bool) -> Phase {
        if self.seconds <= 0.0 { return Phase::None }
        if self.warmup > 0.0 {
            // Startup and shader compilation cannot satisfy the warmup in one frame.
            self.warmup = if loading { WARMUP } else { self.warmup - interval.min(MAX_STEP) };
            return Phase::Warming
        }
        // The frame at t=0 starts on the reference pose. Include any new streaming work.
        self.times.push(interval * 1000.0);
        self.elapsed += interval;
        if self.elapsed >= self.seconds { Phase::Done } else { Phase::Measuring }
    }

    fn report(&mut self) -> String {
        self.times.sort_by(f64::total_cmp);
        let (t, n) = (&self.times, self.times.len());
        let fast = t.iter().filter(|ms| **ms < 1000.0 / 60.0).count();
        let (rate, median, late, most) = (n as f64 / self.elapsed, (t[(n - 1) / 2] + t[n / 2]) * 0.5, t[(n * 99 - 1) / 100], t[n - 1]);
        format!("{n} frames, {rate:.2} fps, {median:.2} ms median, {late:.2} ms p99, {most:.2} ms max, {fast}/{n} above 60 fps")
    }
}

/// The Earth's orbit in 2026: how far the axis leans, how long the ellipse is, the days into the year when the Earth is nearest to the sun, and how far past the
/// equinox of 21 March it then sees that. Then the galaxy's north pole and its centre, east of that equinox and north of the equator, to which the
/// precession of the axis has brought them. Last, for the moon at the start of the year, how far it is past the sun,
/// past its nearest point and past the plane of the orbit. Angles are in degrees.
const LEAN: f64 = 23.44;
const OVAL: f64 = 0.0167;
const NEAREST: f64 = 3.0;
const PAST: f64 = 283.0;
const GALAXY: [[f64; 2]; 2] = [[193.18, 26.99], [266.82, -28.94]];
const MOON: [f64; 3] = [147.30, 6.67, 85.80];

/// The sky at an hour of the year, in the Earth's axes: the ways to the sun and to the moon, this in radii of the Earth, and to the galaxy's north pole and
/// centre, and the angle that the Earth has turned from the axes of the fixed stars.
struct Heavens { sun: D, moon: D, galaxy: [D; 2], turned: f64 }

/// Clocks follow the sun, which stands highest at noon on every day.
fn heavens(hours: f64) -> Heavens {
    let mean = TAU * (hours - 24.0 * NEAREST) / YEAR;
    let past = PAST * DEGREE;
    let (sine, cosine) = sin_cos(past + mean + 2.0 * OVAL * sin(mean) + 1.25 * OVAL * OVAL * sin(2.0 * mean));
    let (lean, upright) = sin_cos(LEAN * DEGREE);
    let level = hypot(cosine, sine * upright);
    let past_noon = (hours - 12.0) * PI / 12.0;
    let (west, noon) = sin_cos(past_noon);
    let turned = atan2(sine * upright, cosine) + past_noon;
    // The direction so far along a circle and north of it.
    let pointed = |along: f64, north: f64| { let ((y, x), (z, level)) = (sin_cos(along), sin_cos(north)); d3(x * level, y * level, z) };
    // Turns the axes of the fixed stars to those of the Earth.
    let (s, c) = sin_cos(turned);
    let about = |v: D| d3(c * v.x() + s * v.y(), c * v.y() - s * v.x(), v.z());
    // The moon runs unevenly, by its distance and by the pull of the sun.
    let days = hours / 24.0;
    let [ahead, near, node] = [0, 1, 2].map(|k| MOON[k] * DEGREE + [0.21276871, 0.22802714, 0.23089572][k] * days);
    let long = past + mean + ahead + 0.10976 * sin(near) + 0.02224 * sin(2.0 * ahead - near) + 0.01149 * sin(2.0 * ahead);
    let [x, y, z] = pointed(long, 0.0895 * sin(node)).xyz();
    let far = 60.36 - 3.28 * cos(near) - 0.58 * cos(2.0 * ahead - near) - 0.46 * cos(2.0 * ahead);
    Heavens {
        sun: d3(level * noon, -level * west, sine * lean), moon: about(d3(x, y * upright - z * lean, y * lean + z * upright) * far), turned,
        galaxy: GALAXY.map(|[along, north]| about(pointed(along * DEGREE, north * DEGREE))),
    }
}

/// How far the sun stands under the horizon of all that is in sight, as sines, while the lamp passes from it to the moon, which is about as bright then as
/// the dusk.
const HANDOVER: [f64; 3] = [0.14, 0.16, 0.185];

/// What shines on the land: the way to it, its illuminance past the air, and how far the moon has come in its place, up to one. The moon takes the sun's
/// place once that has left the air, if it is not too thin to shine.
fn lamp(sun: V, moon: D, height: f64) -> (V, [f32; 4]) {
    let under = sin(asin(-(sun.z() as f64).clamp(-1.0, 1.0)) - acos(PLANET / (PLANET + height.max(0.0))));
    let far = moon.length();
    let passed = |v: f64, from: f64, over: f64| smoothstep64(((v - from) / over).clamp(0.0, 1.0));
    let risen = smoothstep64(((moon.z() / far + 0.05) / 0.08).clamp(0.0, 1.0));
    let phase = acos((D::from(sun).dot(moon) * (-1.0 / far)).clamp(-1.0, 1.0)) / DEGREE;
    // By the magnitude of its phases (Allen), 0.32 lux when it is full, less what drowns in the light of the stars.
    let light = 0.32 * exp2(-1.3288 * (0.026 * phase + 4e-9 * phase * phase * phase * phase)) * (60.36 / far) * (60.36 / far) - 0.004;
    let [begins, middle, ends] = HANDOVER;
    if risen <= 0.0 || light <= 0.0 || under < middle {
        let gone = if light <= 0.0 { 0.0 } else { risen * passed(under, begins, middle - begins) };
        let left = (SUNLIGHT * (1.0 - gone)).max(1e-3) as f32;
        return (sun, [left, left, left, 0.0])
    }
    let come = (risen * passed(under, middle, ends - middle)).max(1e-3);
    let shed = (light * come) as f32;
    ((moon * (1.0 / far)).single(), [shed, shed, 0.9 * shed, come as f32])
}

impl App<'_> {
    pub fn frame(&mut self) -> Frame {
        if self.quit || self.shot.is_none() && self.obey() { return Frame::Last }
        let now = now();
        if self.shot.is_none() {
            let quiet = if self.server.is_some() && !self.controls.holding() { now - self.commanded } else { 0 };
            if quiet > LEAVE && !self.watch {
                eprintln!("left, for nobody asked for anything");
                return Frame::Last
            }
            if quiet > IDLE { return Frame::Skipped }
            if self.growing != 0 && self.streamer.backlog() == 0 && self.last > self.growing {
                self.notify(&format!("The ground is as shaped, after {} ms", (now - self.growing) / 1_000_000));
                self.growing = 0;
            }
            let look = now - self.watched > WATCH_INTERVAL;
            if look {
                self.watched = now;
                if serve::shaped(&self.root) != self.shaped && let Err(e) = self.reshape() { self.tell(Err(e)) }
            }
            if look && self.watch {
                if shaders::stamp(&self.root) != self.shader_stamp { let came = self.reload_shaders(); self.tell(came) }
                if serve::edited(&self.root) && let Err(e) = serve::bake(&self.root) { self.watch = false; self.tell(Err(e)) }
                if serve::baked(&self.root) > self.baked { let came = self.restart(None); self.tell(came) }
            }
        }

        // A compositor configure can arrive after the capture request.
        let size = self.shot.as_ref().map_or([0; 2], |s| s.size);
        if size[0] != 0 { gpu::window::resize(size[0], size[1]) }
        // A frame that streams must also draw, and a hidden window cannot.
        if !gpu::acquire(&mut self.extent) { return Frame::Skipped }
        let extent = self.extent;
        if let Some(chart) = &mut self.controls.chart { chart.fit(extent) }
        let reporting = take(&mut self.controls.reporting);
        let quads = self.overlay(reporting || self.shot.is_some());

        let film = self.shot.as_ref().filter(|s| self.bench.seconds > 0.0 && !s.path.is_empty());
        let filmed = film.is_some();
        // A benchmark that ends in a picture takes even steps, so that two runs end on the same one.
        let interval = film.map_or((now - self.last) as f64 * 1e-9, |s| 1.0 / s.rate);
        let resizing = size[0] != 0 && size != extent;
        let phase = self.bench.advance(interval, self.streamer.backlog() > 0 || resizing);
        let (measured, reel) = (self.bench.times.len(), film.filter(|s| s.reel));
        let pan = reel.and_then(|s| s.pan);
        let tracked = reel.and_then(|s| s.track.get(measured.saturating_sub(1 + s.lead)).or(s.track.last()).copied());
        let kept = reel.filter(|_| phase == Phase::Measuring).and_then(|s| {
            let past = measured.checked_sub(s.lead + 1)?;
            (past % s.every == 0).then(|| format!("{}/{}.png", s.path, 10_001 + past / s.every))
        });
        let reel = reel.is_some();
        if self.landing > 0.0 {
            self.landing -= interval;
            if self.landing <= 0.0 { self.show(Screen::World) }
        }
        // The world holds still behind a report, as the frame it is about shows it.
        let dt = if self.controls.screen == Screen::Feedback { 0.0 } else { interval.min(MAX_STEP) };
        self.last = now;
        if phase == Phase::Warming { gpu::times(&mut []); }
        else if phase != Phase::None && self.bench.flight > 0.0 { self.camera.glide(&self.streamer, self.bench.flight * interval) }
        else if phase != Phase::None && !self.camera.on_foot && !reel {
            self.camera.face(BENCH_TURN * interval);
            self.camera.travel(0.0, BENCH_SLIDE * interval);
        }
        if let Some(p) = pan { self.pan(p) }
        if let Some(at) = tracked { self.follow(at) }
        // Screenshots stop the clock, wind and animation while streaming continues, but for the steps of a scripted walk.
        let frozen = (!self.options.shot.is_empty() || self.shot.is_some()) && phase == Phase::None || filmed && phase == Phase::Warming;
        let strolling = self.camera.on_foot && self.camera.stroll > 0.0;
        if self.camera.on_foot { self.camera.walker.bears = self.ice() }
        let step = if phase == Phase::Warming { 0.0 } else if frozen && strolling { STROLL_STEP } else { dt };
        self.speed = self.camera.step(&self.streamer, &self.controls.wish(), step);
        let chart = self.controls.open_chart();
        let mut eye = self.camera.eye(&self.streamer, extent);
        eye.chart = chart.is_some();

        let wind = if frozen { 0.0 } else { dt };
        self.animation = if frozen { 0.0 } else { (self.animation + dt).rem_euclid(ANIMATION_PERIOD) };
        // A moving sun keeps the terrain shade backlog nonempty during warmup.
        let rate = if frozen || phase == Phase::Warming { 0.0 } else { 1.0 / 3600.0 };
        self.hours = (self.hours + dt * (rate + SCRUB * self.controls.axis(LATER, EARLIER))).rem_euclid(YEAR);
        let sky = heavens(self.hours);
        let day = seen(&eye.place, sky.sun);
        // Seen from here, not from the middle of the Earth.
        let moon = D::from(seen(&eye.place, sky.moon)) - d3(0.0, 0.0, 1.0 + eye.position.z() / PLANET);
        let (sun, light) = lamp(day, moon, eye.position.z());
        // Drops meet the stones that rays do.
        self.streamer.draws.rays = self.light != GATHER_NONE || eye.above() < SPLASH_HEIGHT;
        self.streamer.draws.volume = self.light & RAYS_CANOPY == 0;
        self.streamer.update(&eye, sun, wind);
        self.weather.update(self.map, self.ground, &self.streamer, &eye, self.hours * 3600.0, dt, frozen || filmed);
        self.weather.blow(&eye, wind);
        if let Some(sound) = &mut self.sound {
            let heard = self.awake && !eye.chart && self.controls.screen != Screen::Feedback;
            sound.listen(&self.streamer, &self.weather, &eye, if heard { self.settings.volume as f32 } else { 0.0 }, dt.max(interval.min(MAX_STEP)));
        }

        // A capture waits for streaming and a scripted walk, restarting the film until both finish.
        let restart = frozen && (self.streamer.backlog() > 0 || filmed || self.camera.stroll > 0.0 && self.camera.on_foot || resizing);
        self.settled = if restart { 0 } else { self.settled + 1 };
        if frozen || filmed { self.ease = 1.0 } else { self.pace() }
        let mut g = Globals {
            lamp: light, day: day.xyz(), moon: moon.normalize().single().extend((0.27241 / moon.length()) as f32).array(),
            splash_step: if frozen { self.camera.strolled } else { dt } as f32, ..self.globals(&eye, chart, sun, &sky, wind)
        };
        let done = phase == Phase::Done;
        let due = done || frozen && self.settled == self.shot.as_ref().map_or(SETTLE, |s| s.settle);
        let d = &self.streamer.draws;
        let surfaces = reporting || self.shot.as_ref().is_some_and(|s| !s.behind.is_empty());
        gpu::draw(&mut g, restart, due || reporting || kept.is_some(), surfaces, &d.tiles, &d.beside, &d.camera, &d.nearby, &d.casts[0], &d.casts[1],
            &d.around, &d.slabs, &d.directory, d.directory_version, &d.shades, &quads);
        if let Some(path) = kept { self.save(&path, "") }
        self.frames += 1;
        if now - self.titled > TITLE_INTERVAL || due || reporting || self.title.is_empty() { self.retitle(&eye, now) }
        if reporting { self.report(&eye, &g) }
        if due && self.deliver(done) { Frame::Last } else { Frame::Drawn }
    }

    /// Metres of still water under which ice bears a walker, of a lake and of the sea.
    fn ice(&self) -> [f64; 2] {
        let [x, y] = self.camera.at;
        let (year, low) = (self.map.climate.year(x, y), LAPSE * self.streamer.ground(x, y) as f32);
        let frozen = |year, melts| synoptic::frozen(year, self.camera.place.up.z() > 0.0, melts, self.hours * 3600.0);
        let ((lake, _), (sea, summer)) = (frozen(year.map(|t| t - low), 0.008), frozen(year.map(|t| t + 1.8), 0.004));
        // A lake first gives off the warmth of its upper 200 m, and the sea more than half of the summer's, the less the shallower it is.
        let warmth = 0.55 * summer;
        [if lake > 1000.0 { f64::MAX } else { lake / 5.0 }, if sea > warmth { f64::MAX } else { OCEAN_DEPTH as f64 * sea / warmth.max(1.0) }]
    }

    /// Cuts plants coarser while frames take too long, and finer again once there is time to spare. One long frame alone is no reason.
    fn pace(&mut self) {
        let took = gpu::took();
        let usual = took.min(self.took);
        self.took = took;
        let by = if usual > LONG { 1.0 + 0.04 * (usual - LONG).min(1.0) } else if usual < LONG - 1.4 { 0.997 } else { 1.0 };
        self.ease = (self.ease * by).clamp(1.0, COARSEST);
    }

    /// Turns the camera of a film from the view that it began with.
    fn pan(&mut self, p: serve::Pan) {
        let [bearing, pitch, fov, _] = self.filmed;
        let share = smoothstep64(((self.bench.elapsed - p.begins) / p.lasts).clamp(0.0, 1.0));
        let turn = (p.bearing * DEGREE - bearing + PI).rem_euclid(TAU) - PI;
        self.camera.face(bearing + turn * share - self.camera.bearing());
        self.camera.pitch = pitch + (p.pitch * DEGREE - pitch) * share;
        self.camera.fov = fov + (p.fov * DEGREE - fov) * share;
    }

    /// Puts the camera of a film where its track has it.
    fn follow(&mut self, [latitude, longitude, altitude, bearing, pitch, fov, hour]: [f64; 7]) {
        self.camera.stand(latitude, longitude, bearing * DEGREE);
        (self.camera.altitude, self.camera.pitch, self.camera.fov) = (altitude, pitch * DEGREE, fov * DEGREE);
        self.set_hours(self.filmed[3] + hour);
    }

    /// Writes what is kept of the frame just drawn, and what lies behind all of it.
    fn save(&mut self, path: &str, behind: &str) {
        let (whole, [left, top, width, height]) = (picture::capture(self.extent, !behind.is_empty()), self.film.cut.map(|v| v as usize));
        let away = |depth: f32| if depth > 0.0 { NEAR / depth } else { 0.0 };
        let pixels = || whole.depth.iter().zip(&whole.visible).flat_map(|(depth, id)| [away(*depth).to_le_bytes(), id[0].to_le_bytes()]).flatten();
        let saved = if !behind.is_empty() && let Err(e) = fs::write(behind, pixels().collect::<Vec<u8>>()) { Err(e) }
            else if width == 0 { whole.save(path) }
            else if height == 0 || left >= whole.width || top >= whole.height { bad(format!("no pixel of its {}×{} is in the cut", whole.width, whole.height)) }
            else { whole.part(left, top, width, height).save(path) };
        if let Err(e) = saved {
            self.unsaved = format!("{path} was not saved: {e}");
            eprintln!("{}", self.unsaved);
        }
    }

    /// Hands over the picture or the benchmark that this frame completed. True if no client waited for it.
    fn deliver(&mut self, benched: bool) -> bool {
        let report = if benched {
            let mut text = [0; 2048];
            let bytes = gpu::times(&mut text);
            let (passes, [width, height]) = (String::from_utf8_lossy(&text[..bytes]), self.extent);
            format!("{width}×{height}  {}, GPU ms, mean/longest/in the slowest frame:{passes}", self.bench.report())
        } else { self.title.clone() };
        self.bench = Benchmark::default();
        self.commanded = now();
        let shot = self.shot.take();
        if take(&mut self.left) { self.leave() }
        let (path, behind) = shot.as_ref().map_or((self.options.shot.clone(), String::new()), |s| if s.reel { Default::default() } else { (s.path.clone(), s.behind.clone()) });
        if !path.is_empty() { self.save(&path, &behind) }
        let Some(s) = shot else { println!("{report}"); return true };
        serve::say(s.client, &if self.unsaved.is_empty() { format!("OK {report}") } else { take(&mut self.unsaved) });
        false
    }

    /// Says in the title bar where the camera is and what it takes to draw that.
    fn retitle(&mut self, eye: &Eye, now: u64) {
        let [x, y, z] = eye.position.xyz();
        let c = gpu::counts();
        let [triangles, voxels] = [c.triangles, c.voxels].map(|n| n as f64 / 1e6);
        let drawn = format!("{} plants in {} clusters, {triangles:.1} M triangles, {voxels:.1} M voxels", c.plants, c.clusters);
        let rate = self.frames as f64 * 1e9 / ((now - self.titled) as f64).max(1.0);
        self.title = format!("Orogen | {}, {} | alt {}, above ground {} | {}/s | {} | {rate:.0} fps | {} | {drawn} | {} | {}",
            screens::coordinates(&eye.place, 6), self.named([x, y]), screens::metres(z), screens::metres(eye.above()), screens::pace(&self.camera, self.speed),
            screens::date(self.local_hours()), self.streamer.show(), self.weather.show(), self.streamer.under_foot(self.map, x, y));
        gpu::window::title(self.title.as_bytes());
        (self.titled, self.frames) = (now, 0);
    }

    /// Series of four powers from the first on: from the eye's map to metres of the sheet, and back.
    fn lattices(&self, eye: &Eye) -> [[[f32; 4]; 2]; 2] {
        let mut c = [Z::default(); 4];
        c[0].re = eye.place.scale;
        if !eye.lost {
            // Across two metres a square's own coordinate counts metres.
            let seen = self.map.sheet.bend(eye.position.x(), eye.position.y(), 2.0).seen(&eye.place);
            for (c, [re, im]) in c.iter_mut().zip(&seen[1..]) { *c = Z { re: *re as f64, im: *im as f64 } }
        }
        // Turns the series about.
        let first = Z { re: 1.0, im: 0.0 }.over(c[0]);
        let (a, b, d) = (c[1].times(first), c[2].times(first), c[3].times(first));
        let squared = a.times(a);
        let mut back = [first, a.scaled(-1.0), squared.scaled(2.0).minus(b), a.times(b).minus(squared.times(a)).scaled(5.0).minus(d)];
        let mut power = first;
        for z in &mut back[1..] {
            power = power.times(first);
            *z = z.times(power);
        }
        [back, c].map(|c| [[c[0], c[1]], [c[2], c[3]]].map(|[a, b]| [a.re, a.im, b.re, b.im].map(|v| v as f32)))
    }

    /// The frame uniforms, but for the few that `frame` adds and what the renderer takes from earlier frames.
    fn globals(&self, eye: &Eye, chart: Option<Chart>, sun: V, sky: &Heavens, wind: f64) -> Globals {
        let (at, z, p, scale) = ([eye.position.x(), eye.position.y()], eye.position.z(), &eye.place, eye.place.scale);
        let (w, l, film, seconds) = (&self.weather, &self.streamer.lod, &self.film, self.hours * 3600.0);
        let s = &w.state;
        let wrapped = |at: [f64; 2], period: f64| at.map(|v| v.rem_euclid(period) as f32);
        let on = |on: bool| on as u32 as f32;
        let ([x, y], [morph_start, morph_scale], [lattice, unlattice]) = (wrapped(at, CLOUD_PERIOD), l.morph(), self.lattices(eye));
        let ((sin, cos), [pole, centre]) = (sin_cos(sky.turned), sky.galaxy);
        let (size, north) = (eye.extent.map(|n| n as f32), seen(p, d3(0.0, 0.0, 1.0)));
        let mut g = Globals {
            view_proj: eye.rows, right: eye.right, up: eye.up, forward: eye.forward, pixel_angle: eye.pixel, local_light: eye.local_light(),
            ease: self.ease as f32, eye: [x, y, z as f32], floor_height: eye.surface as f32, sun: sun.xyz(), screen: size,
            time: self.animation as f32, time_step: wind as f32, humidity: s.humidity,
            morph_start, morph_scale, terrain_range: l.terrain as f32, tree_range: l.plants[TREES] as f32, canopy_range: l.plants[CANOPY] as f32,
            wind: w.wind, cloud_drift: w.drift.map(|v| v as f32), gust_way: w.gust_way, gusts: w.gusts, weather_centre: w.centre(eye),
            fog_centre: [(w.fog_centre[0] - at[0]) as f32, (w.fog_centre[1] - at[1]) as f32], weather_side: w.side() as f32, cloud_deep: w.deep, flash: w.flash,
            weather_on: on(w.active), mist: w.mist, fog: s.fog, scud: w.scud, precipitation: s.fall / weather::DOWNPOUR, snow: s.snow, dust: s.sky.dust, warmer: s.sky.warmer,
            land_level: w.land as f32, cloud_base: w.base as f32, root_uv: at.map(|v| (v / ROOT + 0.5) as f32), rays: self.light,
            detail_origin: wrapped(at, DETAIL_PERIOD), travelled: wrapped(eye.travelled, DETAIL_PERIOD), scale: scale as f32, lattice, unlattice,
            stars: [seen(p, d3(cos, -sin, 0.0)), seen(p, d3(sin, cos, 0.0)), north.extend(sky.turned.rem_euclid(TAU) as f32)].map(V::array),
            splash_seed: seconds as u32, surf: on(self.watered(eye)), cloud_axes: [w.afloat[0], w.afloat[1], w.turn[0], w.turn[1]].map(|v| v as f32),
            bolt: [((w.struck[0] - at[0]) * scale) as f32, ((w.struck[1] - at[1]) * scale) as f32, w.path, if w.path > 0.0 { w.flash } else { 0.0 }],
            chart_weather: on(self.controls.chart_weather), grain: film.grain as f32, winter: synoptic::winter(seconds), cooling: synoptic::cooling(seconds),
            galaxy: [seen(p, centre), seen(p, pole.cross(centre)), seen(p, pole)].map(V::array),
            cut: [0.5, 0.5, eye.pixel * size[0], eye.pixel * size[1]], ..Globals::default()
        };
        // What the walker did to the ground and the water.
        for (k, b) in self.camera.walker.blows.iter().enumerate() { (g.blows[k], g.blow_ways[k]) = (b.at, b.velocity) }
        let last = [exp2(film.develop[0]), film.develop[2], film.develop[1], 0.0];
        for (row, (by, last)) in g.grade.iter_mut().zip(film.grade.chunks_exact(3).zip(last)) { *row = [by[0], by[1], by[2], last].map(|v| v as f32) }
        if film.cut[2] > 0.0 { for k in 0..2 { g.cut[k] = ((film.cut[k] + 0.5 * film.cut[k + 2]) / eye.extent[k] as f64) as f32 } }
        if let Some(c) = chart { (g.chart_scale, g.chart_centre) = ((c.scale / PLANET) as f32, c.centre.map(|v| v as f32)) }
        g
    }

    /// Whether water lies near enough for its surf or its rapids to splash.
    fn watered(&self, eye: &Eye) -> bool {
        eye.above() < SPLASH_HEIGHT && (0..9).any(|k| {
            let [ground, water] = self.streamer.surface(eye.position.x() + 7.0 * (k % 3) as f64 - 7.0, eye.position.y() + 7.0 * (k / 3) as f64 - 7.0);
            water > ground
        })
    }
}

/// A vector of the Earth's axes in those of the eye.
fn seen(p: &Place, v: D) -> V { d3(v.dot(p.right), v.dot(p.ahead), v.dot(p.up)).single() }
