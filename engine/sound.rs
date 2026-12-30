//! What is heard at the eye: wind and leaves, rain, surf, running and falling water, and thunder. All of it follows from the world that is drawn. The
//! sounds in `assets/sound/` are loops, which a thread of its own mixes for the sound server. Without one the world stays silent.
use crate::{camera::Eye, catalog::{file::{Map, bytes, typed}, layout::{HALO, S}, math::{m32::{cos, exp, hypot, pow, sin}, m64}, rng}, stream::Streamer, weather::{self, Weather}};
use crate::worldgen::{noise::ramp, tile::{Id, Tile}};
use std::{ffi::{CStr, c_char, c_int, c_void}, f32::consts::{PI, TAU}, io::Result, ptr, sync::{Arc, Mutex, PoisonError}, thread, time::Duration};

const RATE: u32 = 48_000;
/// Samples to an ear that are mixed at once, a hundredth of a second, and how much of the way to a new loudness each block goes.
const BLOCK: usize = 480;
const FOLLOW: f32 = 0.06;

/// The loops and how fast each plays. Slower is larger.
macro_rules! loops { ($($NAME:ident $file:literal $speed:literal)*) => {
    #[allow(non_camel_case_types, clippy::upper_case_acronyms)] #[derive(Clone, Copy)] enum Loop { $($NAME),* }
    use Loop::*;
    const LOOPS: &[(&str, f64)] = &[$(($file, $speed)),*];
} }
loops! {
    WIND "wind" 1.0 GALE "gale" 1.0 LEAVES "leaves" 1.0 SURF "surf" 1.0 BREAKERS "breakers" 0.8 BROOK "brook" 1.0 RIVER "river" 1.0 FALL "fall" 0.85
    RAIN "rain" 1.0 RAIN_LEAVES "rain-leaves" 1.0 RAIN_WATER "rain-water" 1.0
}
/// Thunder from near to far, and the metres from which on each sounds.
const THUNDER: [(&str, f32); 4] = [("thunder-near", 0.0), ("thunder", 2_000.0), ("thunder-roll", 4_000.0), ("thunder-far", 7_000.0)];

/// How loud something is in each ear, and the pitch in Hz above which the air has swallowed it.
#[derive(Clone, Copy, Default)]
struct Heard { ears: [f32; 2], clear: f32 }

/// A clap that is on its way for so many seconds.
struct Clap { file: usize, wait: f64, speed: f64, heard: Heard }

#[derive(Default)]
struct Orders { loops: [Heard; LOOPS.len()], claps: Vec<Clap> }

/// The bearings along which the coast is looked for, some each frame, and the metres to the first and from each step to the next.
const WAYS: usize = 32;
const EACH: usize = 2;
const STEPS: i32 = 18;
const FIRST: f64 = 4.0;
const STRIDE: f64 = 1.5;
/// The level of the tiles that tell of streams and woods, the frames from one count of the streams to the next, and the metres in which the air takes most of a sound.
const LEVEL: u8 = 13;
const WOODS: u8 = 12;
const COUNT: u64 = 6;
const AIR: f32 = 2500.0;
/// The loudness squared of a brook of 0.3 m³/s that falls 5 cm in a metre, 5 m away.
const BROOKS: f32 = 0.0098;
const LIP: f32 = 2.0;
/// How much louder all is than the files.
const LOUD: f32 = 5.0;

/// Loudness squared from all around, how much more of it comes from the right than from the left, and the metres to it, both weighed by it.
#[derive(Clone, Copy, Default)]
struct Sum { power: f32, right: f32, far: f32 }
impl Sum {
    fn add(&mut self, power: f32, right: f32, far: f32) { self.power += power; self.right += power * right; self.far += power * far }
    /// As loud as `gain` where the power is `usual`. Ears tell differences of loudness as less than they are.
    fn heard(&self, gain: f32, usual: f32) -> Heard {
        if self.power <= 0.0 { return Heard::default() }
        let far = self.far / self.power;
        placed((gain * pow(self.power / usual, 0.38)).min(2.4), self.right / self.power, 16_000.0 / (1.0 + far / 120.0))
    }
}

/// A sound so far to the right, from -1 to 1. Even from the side it reaches the other ear.
fn placed(gain: f32, right: f32, clear: f32) -> Heard {
    let turn = 0.25 * PI * (1.0 + 0.8 * right.clamp(-1.0, 1.0));
    Heard { ears: [cos(turn), sin(turn)].map(|share| gain * share * 2f32.sqrt()), clear: clear.max(150.0) }
}

pub struct Sound {
    orders: Arc<Mutex<Orders>>,
    /// Along each bearing, the metres to the coast, or none, and the share of the way that is open sea.
    coast: [(f32, f32); WAYS],
    water: [Sum; 3],
    frames: u64,
    /// Seconds, for the gusts.
    time: f64,
    /// When lightning last struck, and how loud all of it is.
    struck: f64,
    master: f32,
}

/// Starts the thread that plays.
pub fn open(root: &str) -> Result<Sound> {
    let orders = Arc::new(Mutex::new(Orders::default()));
    let open = |name: &str| Map::open(&format!("{root}/assets/sound/{name}.pcm"));
    let loops = LOOPS.iter().map(|l| open(l.0)).collect::<Result<Vec<_>>>()?;
    let thunder = THUNDER.iter().map(|t| open(t.0)).collect::<Result<Vec<_>>>()?;
    let asked = orders.clone();
    thread::Builder::new().name("sound".into()).spawn(move || play(&loops, &thunder, &asked))?;
    Ok(Sound { orders, coast: [(f32::INFINITY, 0.0); WAYS], water: Default::default(), frames: 0, time: 0.0, struck: -1.0, master: 0.0 })
}

impl Sound {
    /// Tells the thread what the eye hears now, at a loudness from 0 to 1.
    pub fn listen(&mut self, s: &Streamer, w: &Weather, eye: &Eye, volume: f32, dt: f64) {
        self.frames += 1;
        self.time += dt;
        let [x, y, z] = eye.position.xyz();
        let scale = eye.place.scale;
        let [across, along] = { let [x, y, _] = eye.right; let long = hypot(x, y).max(1e-6); [x / long, y / long] };
        // The slider follows the ear, and thin air carries little.
        let master = LOUD * volume * volume * exp(-(z.max(0.0) as f32) / 9000.0) * ramp(z as f32, 60_000.0, 20_000.0);
        self.master += (master - self.master) * (dt as f32 * 4.0).min(1.0);

        for k in (0..EACH).map(|k| (self.frames as usize * EACH + k) % WAYS) { self.coast[k] = shore(s, [x, y], scale, TAU * k as f32 / WAYS as f32) }
        if self.frames % COUNT == 1 { self.water = waters(s, [x, y, z], scale, [across, along]) }

        let (above, state) = (eye.above() as f32, w.state());
        let [ground, water] = s.surface(x, y);
        let (cover, tall) = woods(s.under(x, y, WOODS), [x, y]);
        let mut out = [Heard::default(); LOOPS.len()];
        let even = |gain: f32| placed(gain, 0.0, 20_000.0);

        // Wind: the third power of its speed is a loudness squared. It slackens near the ground and among trees, and comes in gusts.
        let t = self.time as f32;
        let gust = 1.0 + 0.22 * sin(0.31 * t) * sin(0.127 * t + 1.0) + 0.16 * sin(0.83 * t + 2.0) * sin(0.211 * t);
        let speed = w.speed() * gust * (0.6 + 0.4 * ramp(above, 0.0, 50.0));
        let within = cover * ramp(above, tall.max(1.0), 0.6 * tall.max(1.0));
        let blows = pow(speed / 5.0, 1.5) * (1.0 - 0.6 * within);
        let gale = ramp(speed, 8.0, 18.0);
        out[WIND as usize] = even((0.30 * blows * (1.0 - 0.7 * gale)).min(1.6));
        out[GALE as usize] = even((0.26 * blows * gale).min(2.2));
        let near = |reach: f32, from: f32| 1.0 / (1.0 + (above - from).max(0.0) / reach);
        out[LEAVES as usize] = even((0.55 * pow(speed / 5.0, 1.2) * cover * near(60.0, tall)).min(2.0));

        // Rain is heard where it lands, and snow is not.
        let rain = 2.2 * (state.fall / weather::DOWNPOUR).max(0.0).sqrt() * (1.0 - state.snow);
        let wet = if water > ground { 1.0 } else { 0.0 };
        out[RAIN as usize] = even(rain * (1.0 - wet) * (1.0 - 0.8 * cover) * near(60.0, 2.0));
        out[RAIN_LEAVES as usize] = even(rain * (1.0 - wet) * cover * near(60.0, tall));
        out[RAIN_WATER as usize] = even(rain * wet * near(60.0, 2.0));

        // Each stretch of coast is as loud as it is long. The wider the sea before it, the higher its waves.
        let open = self.coast.iter().map(|c| c.1).sum::<f32>() / WAYS as f32;
        let waves = ramp(open, 0.0, 0.4) * (0.6 + 0.4 * ramp(w.speed(), 2.0, 14.0));
        let mut surf = Sum::default();
        for (k, &(far, _)) in self.coast.iter().enumerate().filter(|(_, c)| c.0.is_finite()) {
            let turn = TAU * k as f32 / WAYS as f32;
            let away = hypot(far, z as f32).max(4.0);
            let right = (cos(turn) * across + sin(turn) * along) * far / away;
            surf.add(TAU / WAYS as f32 * far.max(4.0) / (away * away) * exp(-away / AIR), right, away);
        }
        let high = ramp(waves, 0.45, 0.95);
        out[SURF as usize] = surf.heard(1.5 * waves * (1.0 - 0.5 * high), 0.15);
        out[BREAKERS as usize] = surf.heard(1.5 * waves * high, 0.15);

        for (k, gain) in [(BROOK, 1.0), (RIVER, 1.1), (FALL, 1.3)] { out[k as usize] = self.water[k as usize - BROOK as usize].heard(gain, BROOKS) }

        for h in &mut out { h.ears = h.ears.map(|ear| ear * self.master) }
        let mut orders = self.orders.lock().unwrap_or_else(PoisonError::into_inner);
        orders.loops = out;
        let (when, at, lands) = w.stroke();
        if when != self.struck {
            self.struck = when;
            let [dx, dy] = [at[0] - x, at[1] - y].map(|v| (v * scale) as f32);
            let far = hypot(dx, dy).max(300.0);
            let file = THUNDER.iter().rposition(|k| far >= k.1).unwrap_or(0);
            let gain = 0.4 * pow(1200.0 / far, 0.8) * if lands { 1.0 } else { 0.6 } * self.master;
            // Sound takes three seconds for a kilometre. No two claps are alike.
            let odds = rng::unit(rng::mix(when.to_bits()));
            let clear = 20_000.0 / (1.0 + far / 600.0);
            if gain > 0.0 { orders.claps.push(Clap { file, wait: far as f64 / 340.0, speed: 0.8 + 0.35 * odds as f64, heard: placed(gain, (dx * across + dy * along) / far, clear) }) }
        }
    }
}

/// The metres to the coast along a bearing, from land or from sea, and how much of the way it goes over open sea.
fn shore(s: &Streamer, [x, y]: [f64; 2], scale: f64, turn: f32) -> (f32, f32) {
    let (north, east) = m64::sin_cos(turn as f64);
    let sea = |far: f64| { let [ground, water] = s.surface(x + east * far / scale, y + north * far / scale); water == 0.0 && ground < 0.0 };
    let (here, mut far, mut last, mut coast, mut open) = (sea(0.0), FIRST, 0.0, f32::INFINITY, 0.0);
    for _ in 0..STEPS {
        let wet = sea(far);
        if wet != here && coast.is_infinite() { coast = (0.5 * (last + far)) as f32 }
        if wet { open += far - last }
        (last, far) = (far, far * STRIDE);
    }
    (coast, (open / last) as f32)
}

/// The brooks, the rivers and the falls about the eye. A stretch of a stream sounds as loud as the work that its water does: how much flows, times how
/// far it falls. That adds up as the light of a glowing line does. Of wide rivers only the lips are told, over which water goes `LIP` m³/s to the metre.
fn waters(s: &Streamer, [x, y, z]: [f64; 3], scale: f64, [across, along]: [f32; 2]) -> [Sum; 3] {
    let (mut sums, mut seen): ([Sum; 3], Vec<Id>) = Default::default();
    let side = Id { level: LEVEL, x: 0, y: 0 }.side();
    for k in 0..9 {
        let tile = s.under(x + side * (k % 3 - 1) as f64, y + side * (k / 3 - 1) as f64, LEVEL);
        if seen.contains(&tile.id) { continue }
        seen.push(tile.id);
        let (low, long) = (tile.id.origin(), tile.id.side());
        // A line that several tiles tell of belongs to the one with its middle.
        let own = |a: [f64; 2], b: [f64; 2]| (0..2).all(|k| (0.0..long).contains(&(0.5 * (a[k] + b[k]) - low[k])));
        let from = |p: [f64; 2], level: f32| [((p[0] - x) * scale) as f32, ((p[1] - y) * scale) as f32, (level as f64 - z) as f32];
        for l in tile.streams.iter().filter(|l| own(l.a, l.b)) {
            let (a, b, drop, flow) = (from(l.a, l.level[0]), from(l.b, l.level[1]), (l.level[0] - l.level[1]).abs(), l.flow.max(0.0));
            let (long, level) = (hypot(hypot(b[0] - a[0], b[1] - a[1]), drop).max(0.1), hypot(b[0] - a[0], b[1] - a[1]).max(0.1));
            let [power, right, far] = line(a, b, 1.5 + 0.3 * flow.sqrt(), [across, along]);
            let (steep, big) = (ramp(drop / level, 0.25, 0.8), ramp(flow, 1.0, 20.0));
            let shares = [(1.0 - steep) * (1.0 - big), 0.3 * steep + (1.0 - steep) * big, steep];
            for (sum, share) in sums.iter_mut().zip(shares) { sum.add(flow * drop / long * power * share, right, far) }
        }
        for f in tile.falls.iter().filter(|f| own(f.a, f.b)) {
            let foot = f.level[0].min(f.level[1]);
            let [power, right, far] = line(from(f.a, foot), from(f.b, foot), 6.0, [across, along]);
            let power = LIP * (f.level[0] - f.level[1]).abs() * 0.5 * (f.share[0] + f.share[1]) * power;
            for (k, share) in [(1, 0.3), (2, 1.0)] { sums[k].add(power * share, right, far) }
        }
    }
    sums
}

/// What the eye gets of a line that sounds alike all along, no closer than `least` metres: its loudness squared, how far to the right its nearest point lies,
/// and the metres to that.
fn line(a: [f32; 3], b: [f32; 3], least: f32, [across, along]: [f32; 2]) -> [f32; 3] {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let way = [0, 1, 2].map(|k| b[k] - a[k]);
    let long = dot(way, way).sqrt().max(0.1);
    let past = -dot(a, way) / long;
    let aside = (dot(a, a) - past * past).max(0.0).sqrt().max(least);
    let near = [0, 1, 2].map(|k| a[k] + way[k] / long * past.clamp(0.0, long));
    let far = dot(near, near).sqrt().max(1.0);
    let seen = m64::atan2((long - past) as f64, aside as f64) + m64::atan2(past as f64, aside as f64);
    [seen as f32 / aside * exp(-far / AIR), (near[0] * across + near[1] * along) / far, far]
}

/// The share of the ground that trees cover at a point, and how high they are.
fn woods(t: &Tile, at: [f64; 2]) -> (f32, f32) {
    let (low, cell) = (t.id.origin(), t.id.cell());
    let [column, row] = [0, 1].map(|k| (((at[k] - low[k]) / cell).round().max(0.0) as usize + HALO).min(S - 1));
    t.canopy.get(row * S + column).map_or((0.0, 0.0), |&c| ((c & 255) as f32 / 255.0, (c >> 8) as f32 / 4.0))
}

// The sound server, through its simplest interface.

#[repr(C)] struct Format { format: c_int, rate: u32, channels: u8 }
#[repr(C)] struct Room { most: u32, held: u32, before: u32, asked: u32, fragment: u32 }
unsafe extern "C" {
    fn pa_simple_new(server: *const c_char, name: *const c_char, way: c_int, device: *const c_char, stream: *const c_char, format: *const Format, map: *const c_void,
        room: *const Room, error: *mut c_int) -> *mut c_void;
    fn pa_simple_write(to: *mut c_void, data: *const c_void, bytes: usize, error: *mut c_int) -> c_int;
    fn pa_simple_free(it: *mut c_void);
}
const PLAYBACK: c_int = 1;
const FLOAT32LE: c_int = 5;

/// Opens a stream that is heard so many blocks after it is mixed.
fn stream() -> *mut c_void {
    const BEHIND: usize = 6;
    let (name, what): (&CStr, &CStr) = (c"Orogen", c"The world");
    let (own, usual) = ((size_of::<[f32; 2]>() * BLOCK) as u32, u32::MAX);
    let room = Room { most: usual, held: BEHIND as u32 * own, before: usual, asked: usual, fragment: usual };
    unsafe { pa_simple_new(ptr::null(), name.as_ptr(), PLAYBACK, ptr::null(), what.as_ptr(), &Format { format: FLOAT32LE, rate: RATE, channels: 2 }, ptr::null(), &room, ptr::null_mut()) }
}

/// A place in a sound between two samples.
fn sample(from: &[i16], at: f64) -> f32 {
    let k = at as usize;
    let (a, b) = (from[k] as f32, from[if k + 1 < from.len() { k + 1 } else { 0 }] as f32);
    (a + (b - a) * (at - k as f64) as f32) * (1.0 / 32768.0)
}

/// What a sound was like at the end of the last block.
#[derive(Default)]
struct Voice { at: [f64; 2], heard: Heard, held: [f32; 2] }
impl Voice {
    /// Adds a block. Each ear hears a loop from another place, a little slower in one of them, so that it lies all around and does not repeat with the loop.
    /// False once a sound that does not go `round` has ended.
    fn mix(&mut self, from: &[i16], speed: f64, to: Heard, round: bool, out: &mut [[f32; 2]]) -> bool {
        let clear = if self.heard.clear == 0.0 { to.clear } else { self.heard.clear + FOLLOW * (to.clear - self.heard.clear) };
        let swallows = 1.0 - exp(-TAU * clear.min(0.45 * RATE as f32) / RATE as f32);
        let (mut there, count) = (true, out.len() as f32);
        for ear in 0..2 {
            let (was, will) = (self.heard.ears[ear], self.heard.ears[ear] + FOLLOW * (to.ears[ear] - self.heard.ears[ear]));
            let step = if round && ear == 1 { 0.983 * speed } else { speed };
            self.heard.ears[ear] = if will < 1e-5 { 0.0 } else { will };
            if was.max(will) < 1e-5 { self.at[ear] = (self.at[ear] + step * out.len() as f64) % from.len() as f64; continue }
            for (k, o) in out.iter_mut().enumerate() {
                if self.at[ear] >= from.len() as f64 { if round { self.at[ear] -= from.len() as f64 } else { there = false; break } }
                self.held[ear] += swallows * (sample(from, self.at[ear]) - self.held[ear]);
                o[ear] += self.held[ear] * (was + (will - was) * k as f32 / count);
                self.at[ear] += step;
            }
        }
        self.heard.clear = clear;
        there
    }
}

fn play(loops: &[Map], thunder: &[Map], asked: &Mutex<Orders>) {
    let (loops, thunder) = (loops.iter().map(|m| typed::<i16>(m)).collect::<Vec<_>>(), thunder.iter().map(|m| typed::<i16>(m)).collect::<Vec<_>>());
    let mut voices: Vec<Voice> = loops.iter().enumerate().map(|(k, l)| Voice { at: [0.13 * k as f64 % 1.0, (0.13 * k as f64 + 0.5) % 1.0].map(|v| v * l.len() as f64), ..Default::default() }).collect();
    let (mut claps, mut to): (Vec<(Clap, Voice)>, _) = (vec![], ptr::null_mut::<c_void>());
    loop {
        if to.is_null() {
            to = stream();
            // It may come back, or come up later.
            if to.is_null() { thread::sleep(Duration::from_secs(5)); continue }
        }
        let heard = {
            let mut orders = asked.lock().unwrap_or_else(PoisonError::into_inner);
            claps.extend(orders.claps.drain(..).map(|c| (c, Voice::default())));
            orders.loops
        };
        let mut out = [[0.0f32; 2]; BLOCK];
        for (k, v) in voices.iter_mut().enumerate() { v.mix(loops[k], LOOPS[k].1, heard[k], true, &mut out); }
        claps.retain_mut(|(c, v)| {
            c.wait -= BLOCK as f64 / RATE as f64;
            if c.wait > 0.0 { return true }
            // A clap is as loud as it is from its first moment.
            v.heard = c.heard;
            v.mix(thunder[c.file], c.speed, c.heard, false, &mut out)
        });
        // Soft up to full scale, which it never passes.
        for v in out.as_flattened_mut() { let a = v.abs(); if a > 0.6 { *v = v.signum() * (0.6 + 0.4 * (1.0 - exp((0.6 - a) / 0.4))) } }
        if unsafe { pa_simple_write(to, bytes(&out).as_ptr().cast(), size_of_val(&out), ptr::null_mut()) } < 0 {
            unsafe { pa_simple_free(to) }
            to = ptr::null_mut();
        }
    }
}
