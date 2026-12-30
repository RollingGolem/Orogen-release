//! Where the eye is on the globe, how it moves there, and the projection about it.
use crate::catalog::{layout::PLANET, math::m64::{atan2, exp, hypot, sin_cos, tan}, passes::{LIGHTS_FULL, LIGHTS_NONE, NEAR}, simd::*};
use crate::worldgen::{earth::sheet::{Place, Sheet, Z, zenith}, spatial::dist2};
use crate::{stream::Streamer, walk::{self, Walker}};

pub const DEGREE: f64 = std::f64::consts::PI / 180.0;
const MAX_HEIGHT: f64 = 20_000_000.0;
const MIN_FLIGHT_SPEED: f64 = 10.0;
/// Bounds of the wheel's speed multiplier.
pub const MIN_RATE: f64 = 0.01;
pub const MAX_RATE: f64 = 100.0;
const SPRINT: f64 = 8.0;
/// Seconds over which a flight eases into and out of motion.
const GLIDE: f64 = 0.15;
/// Seconds between the frames of a scripted walk that ends in a picture.
pub const STROLL_STEP: f64 = 1.0 / 60.0;
/// The default vertical field of view.
pub const FOV: f64 = 1.0;
/// A camera that starts no higher than this above the ground moves clear of trunks.
const TRUNK_HEIGHT: f64 = 3.0;

/// Where a frame is drawn from. The projection is of the straight space about the eye, along the sheet's axes there.
#[derive(Clone, Copy)]
pub struct Eye {
    /// The point of the sheet below, and metres above the sea.
    pub position: D,
    /// How the sheet lies on the globe there. Where it does not reach, the eye is `lost` over open sea, with the last point that the sheet had and the
    /// axes of there, carried along.
    pub place: Place,
    pub lost: bool,
    /// Metres that the eye has come along its axes.
    pub travelled: [f64; 2],
    /// Three rows that take a place in the straight space about this eye to that about the eye of the frame before.
    pub moved: [f64; 12],
    /// Elevation of the ground or water below.
    pub surface: f64,
    /// Rows of the view-projection matrix.
    pub rows: [[f32; 4]; 4],
    /// Radians subtended by one pixel.
    pub pixel: f32,
    /// View axes scaled to the edge of the frustum at unit distance.
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    /// Target size in pixels.
    pub extent: [u32; 2],
    /// The chart covers the world, which is not drawn.
    pub chart: bool,
}

impl Eye {
    /// Metres above the ground or water.
    pub fn above(&self) -> f64 { self.position.z() - self.surface }
    /// Fades lights local to the camera as it leaves the ground.
    pub fn local_light(&self) -> f32 { ((LIGHTS_NONE as f64 - self.above()) / (LIGHTS_NONE - LIGHTS_FULL) as f64).clamp(0.0, 1.0) as f32 }
    pub fn planes(&self) -> [V; 5] {
        let [x, y, z, w] = self.rows.map(V::of);
        [w + x, w - x, w + y, w - y, w - z]
    }
}

/// The pose the arguments ask for.
#[derive(Clone, Copy, Debug)]
pub struct Start {
    /// Degrees north and east.
    pub latitude: f64,
    pub longitude: f64,
    /// Metres above the ground or water. Zero starts on foot.
    pub height: f64,
    /// Metres above the sea instead, whatever becomes of the ground.
    pub altitude: Option<f64>,
    /// Radians clockwise from north, and up.
    pub bearing: f64,
    pub pitch: f64,
    /// How far the camera leans to the right.
    pub roll: f64,
    /// Vertical field of view.
    pub fov: f64,
    /// Seconds of scripted walk.
    pub stroll: f64,
}

/// What the controls ask of the camera, each from -1 to 1.
#[derive(Clone, Copy, Default)]
pub struct Wish { pub ahead: f64, pub aside: f64, pub climb: f64, pub sprint: bool, pub jump: bool }

pub struct Camera<'a> {
    sheet: &'a Sheet,
    /// As in `Eye`.
    pub at: [f64; 2],
    pub place: Place,
    lost: bool,
    /// Metres above the sea.
    pub altitude: f64,
    /// The level way that it looks, a unit vector in the Earth's axes.
    ahead: D,
    pub pitch: f64,
    pub roll: f64,
    pub fov: f64,
    pub rate: f64,
    /// Metres a second to the right, ahead and up.
    velocity: D,
    pub on_foot: bool,
    pub walker: Walker,
    /// Seconds left of a scripted walk, and what the last step took of it.
    pub stroll: f64,
    pub strolled: f64,
    travelled: [f64; 2],
    /// The axes of the last frame's eye and where it stood, in the Earth's axes.
    drawn: Option<([D; 3], D)>,
}

/// Level unit vectors to the east and the north, which at a pole are those of the meridian of 0°.
pub fn compass(up: D) -> (D, D) {
    let [x, y, z] = up.xyz();
    let flat = hypot(x, y);
    let (cos, sin) = if flat > 0.0 { (x / flat, y / flat) } else { (1.0, 0.0) };
    (d3(-sin, cos, 0.0), d3(-z * cos, -z * sin, flat))
}

/// Where a unit vector lies on the map about a place, stereographic in metres along the sheet's axes there.
pub fn onto(p: &Place, up: D) -> [f64; 2] {
    let part = 2.0 * PLANET / (1.0 + p.up.dot(up)).max(1e-9);
    [p.right.dot(up) * part, p.ahead.dot(up) * part]
}

/// A point of that map in the plane that the sheet's patches lead to, as a fraction. Between two stereographic planes lies a Moebius map.
fn moebius(p: &Place, at: [f64; 2]) -> (Z, Z) {
    let step = Z { re: at[0], im: at[1] }.scaled(1.0 / (2.0 * PLANET)).times(p.turn);
    (p.z.plus(step), Z { re: 1.0, im: 0.0 }.minus(p.z.conjugate().times(step)))
}
pub fn flat(p: &Place, at: [f64; 2]) -> Z { let (above, below) = moebius(p, at); above.over(below) }

/// The unit vector to a point of that map.
pub fn off(p: &Place, at: [f64; 2]) -> D {
    let [x, y] = at.map(|v| v / (2.0 * PLANET));
    let q = x * x + y * y;
    (p.up * (1.0 - q) + p.right * (2.0 * x) + p.ahead * (2.0 * y)) * (1.0 / (1.0 + q))
}

/// A point of the sheet and its place, if it is the one looked for, within a millimetre.
fn found(s: &Sheet, at: [f64; 2], up: D) -> Option<([f64; 2], Place)> {
    let p = s.holds(at[0], at[1]).then(|| s.at(at[0], at[1]))?;
    ((p.up - up).length_squared() < 1e-20).then_some((at, p))
}

/// A place carried to a unit vector along a great circle, as if the sheet lay there too.
fn carried(p: &Place, up: D) -> Place {
    let over = (p.up + up) * (1.0 / (1.0 + p.up.dot(up)).max(1e-9));
    let (above, below) = moebius(p, onto(p, up));
    let turn = p.turn.times(below.conjugate()).times(below.conjugate()).scaled(1.0 / below.squared());
    Place { z: above.over(below), up, right: p.right - over * p.right.dot(up), ahead: p.ahead - over * p.ahead.dot(up), scale: p.scale, turn }
}

pub fn spawn<'a>(world: &'a Sheet, s: &Streamer, start: &Start) -> Camera<'a> {
    let mut c = Camera {
        sheet: world, at: [0.0; 2], place: world.at(0.0, 0.0), lost: false, altitude: 0.0, ahead: D::ZERO, pitch: 0.0, roll: 0.0, fov: FOV, rate: 1.0,
        velocity: D::ZERO, on_foot: false, walker: Walker::default(), stroll: 0.0, strolled: 0.0, travelled: [0.0; 2], drawn: None,
    };
    c.settle(s, start);
    c
}

impl Camera<'_> {
    /// Takes the eye to a unit vector, and finds the point of the sheet below: near the last one, or else from the globe.
    fn arrive(&mut self, up: D) {
        let (s, last) = (self.sheet, self.place.up);
        self.place = carried(&self.place, up);
        let near = s.settle(self.place.z, Z { re: self.at[0], im: self.at[1] });
        let below = found(s, near, up).or_else(|| found(s, s.under(up), up));
        self.lost = below.is_none();
        if let Some(below) = below { (self.at, self.place) = below }
        self.ahead = (self.ahead - self.place.up * self.ahead.dot(self.place.up)).normalize();
        // The ground goes back by as much on the eye's map.
        let back = onto(&self.place, last);
        self.travelled = [self.travelled[0] - back[0], self.travelled[1] - back[1]];
    }

    /// Takes a new pose, on ground known to its finest level.
    pub fn settle(&mut self, s: &Streamer, start: &Start) {
        self.at = self.sheet.place(start.latitude, start.longitude);
        self.place = self.sheet.at(self.at[0], self.at[1]);
        self.stand(start.latitude, start.longitude, start.bearing);
        (self.pitch, self.roll, self.fov) = (start.pitch, start.roll, start.fov.clamp(0.02, 2.6));
        (self.on_foot, self.stroll) = (start.height <= 0.0 && start.altitude.is_none(), start.stroll);
        (self.velocity, self.walker, self.drawn) = (D::ZERO, Walker::default(), None);
        let height = start.height.max(walk::EYE);
        if height <= TRUNK_HEIGHT {
            for _ in 0..4 {
                let next = walk::clearance(s, self.at, s.surface(self.at[0], self.at[1])[0], self.place.scale);
                if dist2(self.at, next) < 1e-6 { break }
                self.shift(next);
            }
        }
        let ground = self.ground(s);
        self.altitude = start.altitude.map_or(ground + height, |z| z.max(ground + walk::EYE));
        self.travelled = [0.0; 2];
    }

    pub fn gait(&self) -> &'static str {
        if !self.on_foot { "flying" } else if self.walker.afloat { "swimming" } else if self.walker.aloft { "falling" } else { "walking" }
    }

    fn ground(&self, s: &Streamer) -> f64 { s.ground(self.at[0], self.at[1]) }
    /// Metres above the ground or water.
    pub fn above(&self, s: &Streamer) -> f64 { self.altitude - self.ground(s) }

    /// The level way that it looks along the sheet's axes.
    pub fn heading(&self) -> [f64; 2] { [self.ahead.dot(self.place.right), self.ahead.dot(self.place.ahead)] }

    /// Radians clockwise from north.
    pub fn bearing(&self) -> f64 { let (east, north) = compass(self.place.up); atan2(self.ahead.dot(east), self.ahead.dot(north)) }

    /// Puts the eye over a latitude and longitude in degrees, looking `bearing` radians clockwise from north.
    pub fn stand(&mut self, latitude: f64, longitude: f64, bearing: f64) {
        let up = zenith(latitude, longitude);
        let ((east, north), (sin, cos)) = (compass(up), sin_cos(bearing));
        self.ahead = north * cos + east * sin;
        self.arrive(up);
    }

    /// Turns to the right by radians, and leaves a flight its way.
    pub fn face(&mut self, turn: f64) {
        let ((sin, cos), [x, y, z]) = (sin_cos(turn), self.velocity.xyz());
        self.ahead = self.ahead * cos + self.ahead.cross(self.place.up) * sin;
        self.velocity = d3(x * cos - y * sin, x * sin + y * cos, z);
    }

    /// Moves along a great circle by a level vector in metres at the eye's height. It is one turn of the globe, exact for any length.
    fn go(&mut self, by: D) {
        let length = by.length();
        if length == 0.0 { return }
        let (way, up) = (by * (1.0 / length), self.place.up);
        let (sin, cos) = sin_cos(length / (PLANET + self.altitude));
        self.ahead += (way * (cos - 1.0) - up * sin) * self.ahead.dot(way);
        self.arrive(up * cos + way * sin);
    }

    /// Moves by metres ahead and to the right.
    pub fn travel(&mut self, ahead: f64, aside: f64) { self.go(self.ahead * ahead + self.ahead.cross(self.place.up) * aside) }

    /// Moves to a point nearby.
    fn shift(&mut self, to: [f64; 2]) {
        let p = &self.place;
        self.go((p.right * (to[0] - self.at[0]) + p.ahead * (to[1] - self.at[1])) * p.scale)
    }

    /// Moves `metres` ahead, as high over the ground as before.
    pub fn glide(&mut self, s: &Streamer, metres: f64) {
        let above = self.above(s);
        self.travel(metres, 0.0);
        self.altitude = self.ground(s) + above;
    }

    /// Moves by the controls for `dt` seconds and returns the speed in metres per second.
    pub fn step(&mut self, s: &Streamer, wish: &Wish, dt: f64) -> f64 {
        let strolling = self.on_foot && self.stroll > 0.0;
        // Scripted walks wait until streaming settles.
        let step = if strolling && s.backlog() > 0 { 0.0 } else { dt };
        self.strolled = if strolling { step } else { 0.0 };
        self.stroll -= self.strolled;
        let (ahead, aside) = if strolling { (1.0, 0.0) } else { (wish.ahead, wish.aside) };
        let length = hypot(ahead, aside).max(1.0);
        let (ahead, aside) = (ahead / length, aside / length);

        if self.on_foot {
            self.walker.blows.clear();
            self.velocity = D::ZERO;
            let h = self.heading();
            let way = [h[0] * ahead + h[1] * aside, h[1] * ahead - h[0] * aside];
            let to = self.walker.step(s, d3(self.at[0], self.at[1], self.altitude), way, wish.sprint, wish.jump, step, self.place.scale);
            let point = [to.x(), to.y()];
            let speed = dist2(point, self.at).sqrt() * self.place.scale / step.max(1e-6);
            self.shift(point);
            self.altitude = to.z();
            return speed;
        }
        self.walker = Walker::default();
        let climb = self.rate * self.above(s).max(MIN_FLIGHT_SPEED);
        let speed = if wish.sprint { SPRINT * climb } else { climb };
        // As for a Minecraft spectator, looking up or down does not climb or dive, and a sprint does not hurry the climb.
        let target = d3(aside * speed, ahead * speed, wish.climb * climb);
        let settled = 1.0 - exp(-dt / GLIDE);
        let by = target * dt + (self.velocity - target) * (GLIDE * settled);
        self.velocity += (target - self.velocity) * settled;
        self.travel(by.y(), by.x());
        self.altitude = (self.altitude + by.z()).min(MAX_HEIGHT).max(self.ground(s) + walk::EYE);
        speed
    }

    /// The eye of the next frame, with the projection of the world onto a target of `extent` pixels.
    pub fn eye(&mut self, s: &Streamer, extent: [u32; 2]) -> Eye {
        let (p, [x, y]) = (self.place, self.at);
        let now = ([p.right, p.ahead, p.up], p.up * (PLANET + self.altitude));
        let last = self.drawn.replace(now).unwrap_or(now);
        let mut moved = [0.0; 12];
        for (row, axis) in moved.chunks_exact_mut(4).zip(last.0) {
            for (to, from) in row.iter_mut().zip([now.0[0], now.0[1], now.0[2], now.1 - last.1]) { *to = axis.dot(from) }
        }

        let (h, (rise, level)) = (self.heading(), sin_cos(self.pitch));
        let forward = d3(h[0] * level, h[1] * level, rise);
        let level = d3(h[1], -h[0], 0.0);
        let upright = level.cross(forward);
        let (sin, cos) = sin_cos(self.roll);
        let (right, up) = (level * cos - upright * sin, upright * cos + level * sin);
        let [width, height] = extent.map(|n| n.max(1) as f64);
        let (aspect, tangent) = (width / height, tan(self.fov / 2.0));
        Eye {
            position: d3(x, y, self.altitude), place: p, lost: self.lost, travelled: self.travelled, moved, surface: s.ground(x, y),
            // Reversed depth, infinitely far.
            rows: [right * (1.0 / (tangent * aspect)), up * (1.0 / tangent), D::of([0.0, 0.0, 0.0, NEAR as f64]), forward].map(|row| row.single().array()),
            pixel: (2.0 * tangent / height) as f32, extent, chart: false,
            right: (right * (tangent * aspect)).single().xyz(), up: (up * tangent).single().xyz(), forward: forward.single().xyz(),
        }
    }
}
