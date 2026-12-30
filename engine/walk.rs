//! Ground and water contact, clearance, and movement on foot. Places are the sheet's, lengths and speeds true metres.
use crate::catalog::math::m64::hypot;
use crate::catalog::simd::*;
use crate::stream::Streamer;
use crate::worldgen::{ecology, spatial::dist2, tile};

/// Eye height over the ground or the water, in metres.
pub const EYE: f64 = 1.8;
const AFLOAT: f64 = 0.3;
const BODY_RADIUS: f64 = 0.3;
const WALK_SPEED: f64 = 1.6;
const RUN_SPEED: f64 = 5.5;
const SWIM_SPEED: f64 = 1.0;
const KNEE_DEPTH: f64 = 0.4;
const WADING_RANGE: f64 = 0.9;
const MAX_SLOPE: f64 = 1.0;
const MAX_STEP_DOWN: f64 = 0.3;
const GRAVITY: f64 = 9.81;
const JUMP_SPEED: f64 = 4.0;
/// How high a jump lifts the feet.
const JUMP: f64 = JUMP_SPEED * JUMP_SPEED / (2.0 * GRAVITY);
/// Metres between one footfall and the next, how far feet stand to either side, and the share of its water that a sole keeps at each step on dry ground.
const PACE: f64 = 0.72;
const RUNNING_PACE: f64 = 1.35;
const STANCE: f64 = 0.1;
const KEPT: f64 = 0.88;
/// How far to look for the trunks of the first size classes, which have some.
const REACH: [f64; 4] = [38.0, 5.0, 2.0, 1.0];

/// The eye's elevation where a body rests on the ground or floats, and whether it floats.
#[inline(always)]
fn stance([ground, water]: [f64; 2]) -> (f64, bool) {
    let (standing, floating) = (ground + EYE, water + AFLOAT);
    if floating > standing { (floating, true) } else { (standing, false) }
}

/// A destination pushed clear of trunks and saplings, where a metre of the sheet is `scale` metres.
pub fn clearance(s: &Streamer, mut to: [f64; 2], feet: f64, scale: f64) -> [f64; 2] {
    for (class, reach) in ecology::CLASSES.iter().zip(REACH) {
        s.nearby(to[0], to[1], class.level, reach / scale, |corner, p| {
            let (height, girth) = (tile::height_of(p), s.girth[tile::species_of(p) as usize]);
            let (x, y) = (corner[0] + p.x as f64, corner[1] + p.y as f64);
            let clear = ((girth * height) as f64 + BODY_RADIUS) / scale;
            let (dx, dy) = (to[0] - x, to[1] - y);
            let square = dx * dx + dy * dy;
            if girth != 0.0 && feet < (p.z + height) as f64 && square < clear * clear {
                let length = square.sqrt();
                to = if length > 0.0 { [x + dx / length * clear, y + dy / length * clear] } else { [x + clear, y] };
            }
        });
    }
    to
}

/// A foot that comes down, or a body that wades and throws up no drops.
#[derive(Clone, Copy)]
pub struct Blow {
    /// Metres from the eye along the sheet's axes, and up, and how many drops it throws up.
    pub at: [f32; 4],
    /// Metres a second, and how wet it is.
    pub velocity: [f32; 4],
}

#[derive(Default)]
pub struct Walker {
    vertical_speed: f64,
    pub aloft: bool,
    pub afloat: bool,
    /// Metres of still water under which ice bears it, of a lake and of the sea.
    pub bears: [f64; 2],
    /// What it did to the ground and the water in the last step.
    pub blows: Vec<Blow>,
    /// Metres since a foot last came down, which foot comes next, and how wet both are.
    paced: f64,
    left: bool,
    soles: f64,
}

impl Walker {
    /// Puts down a foot under the eye, `depth` metres under water.
    fn tread(&mut self, [x, y]: [f64; 2], fall: f64, depth: f64, aside: f64) {
        let pace = hypot(x, y);
        let ahead = if pace > 0.1 { [x / pace, y / pace] } else { [0.0, 1.0] };
        let (reach, wet) = (0.2 * pace.min(2.0), depth > 0.004);
        self.soles = if wet { 1.0 } else { self.soles * KEPT };
        // The first of a dry foot's drops are its print.
        let drops = if wet { 60.0 + 230.0 * fall * fall.sqrt() + 90.0 * pace } else if self.soles > 0.1 { 190.0 } else { 1.0 };
        self.blows.push(Blow {
            at: [ahead[0] * reach + ahead[1] * aside, ahead[1] * reach - ahead[0] * aside, -EYE, drops.min(2600.0)].map(|v| v as f32),
            velocity: [1.3 * x, 1.3 * y, -fall, self.soles.max(0.02)].map(|v| v as f32),
        });
    }

    /// Elevations of the ground and the water at a point, which are one where ice bears.
    fn underfoot(&self, s: &Streamer, x: f64, y: f64) -> [f64; 2] {
        let z = s.surface(x, y);
        if z[0] < z[1] && z[1] - z[0] <= self.bears[(z[1] == 0.0) as usize] { [z[1]; 2] } else { z }
    }

    /// Where the eye comes to in `dt` seconds along `heading`, at most one long, on a sheet of which a metre is `scale` metres.
    pub fn step(&mut self, s: &Streamer, at: D, heading: [f64; 2], run: bool, jump: bool, dt: f64, scale: f64) -> D {
        let [x, y, mut height] = at.xyz();
        let start = [x, y];
        let here = self.underfoot(s, x, y);
        let base = if run { RUN_SPEED } else { WALK_SPEED };
        let wading = ((here[1] - here[0] - KNEE_DEPTH) / WADING_RANGE).clamp(0.0, 1.0);
        let pace = (base + (SWIM_SPEED - base) * wading) * dt / scale;
        let mut to = clearance(s, [x + heading[0] * pace, y + heading[1] * pace], height - EYE, scale);
        let mut surface = self.underfoot(s, to[0], to[1]);

        // On steep ground try the contour instead, then stop if even that climbs too fast. A jump gets onto a step that the feet have risen over, but not
        // up a slope: the ground beyond, as far as a jump is high, may climb no faster either. Steep ground deeper below a fall is no matter.
        let far = |to| dist2(to, start).sqrt() * scale;
        let blocks = |surface, to: [f64; 2]| {
            let (rest, low, far) = (stance(surface).0, stance(here).0, far(to));
            if far == 0.0 || rest - low <= MAX_SLOPE * far { return false }
            let beyond = |k: usize| to[k] + (to[k] - start[k]) * JUMP / far;
            !self.aloft || height < rest || height < rest + JUMP && stance(self.underfoot(s, beyond(0), beyond(1))).0 - low > MAX_SLOPE * (far + JUMP)
        };
        if !self.afloat && blocks(surface, to) {
            let ground = |dx, dy| self.underfoot(s, x + dx, y + dy)[0];
            let (east, north) = (ground(0.5, 0.0) - ground(-0.5, 0.0), ground(0.0, 0.5) - ground(0.0, -0.5));
            let steep = hypot(east, north);
            let uphill = if steep > 0.0 { [east / steep, north / steep] } else { [0.0; 2] };
            let climb = (to[0] - x) * uphill[0] + (to[1] - y) * uphill[1];
            let along = [to[0] - uphill[0] * climb, to[1] - uphill[1] * climb];
            let beside = self.underfoot(s, along[0], along[1]);
            (to, surface) = if along != start && !blocks(beside, along) { (along, beside) } else { (start, here) };
        }

        let (rest, floats) = stance(surface);
        if jump && !self.aloft && !floats { (self.vertical_speed, self.aloft) = (JUMP_SPEED, true) }
        if self.aloft || height > rest + MAX_STEP_DOWN {
            self.vertical_speed -= GRAVITY * dt;
            height += self.vertical_speed * dt;
            self.aloft = height > rest;
        }
        if !self.aloft {
            let going = if dt > 0.0 { [(to[0] - x) * scale / dt, (to[1] - y) * scale / dt] } else { [0.0; 2] };
            let depth = surface[1] - surface[0];
            if self.vertical_speed < -1.0 {
                for side in [-1.0, 1.0] { self.tread(going, -self.vertical_speed, depth, side * 1.4 * STANCE) }
                self.paced = 0.0;
            }
            if dt > 0.0 {
                self.paced += far(to);
                if !floats && self.paced > (if run { RUNNING_PACE } else { PACE }) * (1.0 - 0.45 * wading) {
                    self.tread(going, if run { 2.2 } else { 1.1 }, depth, if self.left { -STANCE } else { STANCE });
                    self.left = !self.left;
                    self.paced = 0.0;
                }
                if depth > 0.06 && self.paced > 0.0 {
                    self.blows.push(Blow { at: [0.0, 0.0, -EYE as f32, 0.0], velocity: [going[0] as f32, going[1] as f32, 0.0, 1.0] });
                }
            }
            (height, self.vertical_speed) = (rest, 0.0);
        }
        self.afloat = floats && !self.aloft;
        d3(to[0], to[1], height)
    }
}
