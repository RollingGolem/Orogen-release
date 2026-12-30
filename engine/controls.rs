//! What the player holds, which screen is open and where the map looks.
use crate::{camera, catalog::{layout::{PIXEL, PLANET}, math::m64, simd::{self, d3}}, worldgen::earth::sheet::angles};
use std::f64::consts::PI;

/// Places on the keyboard, by their evdev codes.
macro_rules! keys { ($($NAME:ident $code:literal)*) => { $(pub const $NAME: u32 = $code;)* } }
keys! {
    ESCAPE 1 BACKSPACE 14 W 17 EARLIER 26 LATER 27 ENTER 28 CTRL 29 A 30 S 31 D 32 F 33 G 34 L 38 SHIFT 42 V 47 M 50 RIGHT_SHIFT 54 SPACE 57
    F1 59 F2 60 F3 61 F5 63 F8 66 F10 68 F11 87 PAD_ENTER 96 RIGHT_CTRL 97 HOME 102 LEFT 105 RIGHT 106 END 107
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Screen {
    #[default] World,
    Menu,
    Settings,
    Map,
    /// Writing a report on the frame, with the world held still.
    Feedback,
}

/// Metres per pixel at the closest zoom, where a pixel of the map spans four.
const CLOSEST: f64 = PIXEL / 4.0;

/// The globe from afar, north up. `chartUp` in map.slang lays it on the screen the same way.
#[derive(Clone, Copy)]
pub struct Chart {
    /// The place in the middle, in radians north and east.
    pub centre: [f64; 2],
    /// Metres per pixel there.
    pub scale: f64,
}

impl Chart {
    /// Unit vectors to the right of the screen, up it, and towards the eye.
    fn axes(&self) -> [simd::D; 3] {
        let ((north, level), (east, front)) = (m64::sin_cos(self.centre[0]), m64::sin_cos(self.centre[1]));
        [d3(-east, front, 0.0), d3(-north * front, -north * east, level), d3(level * front, level * east, north)]
    }

    /// The unit vector from the Earth's centre to what a pixel of a frame of `extent` shows of the globe.
    pub fn pointed(&self, cursor: [f64; 2], extent: [u32; 2]) -> Option<simd::D> {
        let x = (cursor[0] - extent[0] as f64 / 2.0) * self.scale / PLANET;
        let y = (extent[1] as f64 / 2.0 - cursor[1]) * self.scale / PLANET;
        let (high, a) = (1.0 - x * x - y * y, self.axes());
        (high > 0.0).then(|| a[0] * x + a[1] * y + a[2] * high.sqrt())
    }

    /// The pixel of a frame of `extent` that shows the end of a unit vector, unless the globe hides it.
    pub fn pixel(&self, up: simd::D, extent: [u32; 2]) -> Option<[f64; 2]> {
        let (a, radius) = (self.axes(), PLANET / self.scale);
        (up.dot(a[2]) > 0.0).then(|| [extent[0] as f64 / 2.0 + up.dot(a[0]) * radius, extent[1] as f64 / 2.0 - up.dot(a[1]) * radius])
    }

    /// Keeps the globe no smaller than a frame of `extent` has room for.
    pub fn fit(&mut self, extent: [u32; 2]) {
        self.scale = self.scale.max(CLOSEST).min(2.24 * PLANET / extent[0].min(extent[1]) as f64);
        self.centre = [self.centre[0].clamp(-0.5 * PI, 0.5 * PI), (self.centre[1] + PI).rem_euclid(2.0 * PI) - PI];
    }

    /// Turns the globe with a pointer that moves by so many pixels.
    pub fn turn(&mut self, x: f64, y: f64) {
        let radians = self.scale / PLANET;
        self.centre = [self.centre[0] + y * radians, self.centre[1] - x * radians / m64::cos(self.centre[0]).max(0.1)];
    }

    /// Comes closer by a factor, to what lies under the cursor.
    pub fn zoom(&mut self, factor: f64, cursor: [f64; 2], extent: [u32; 2]) {
        let before = self.pointed(cursor, extent);
        self.scale /= factor;
        self.fit(extent);
        if let (Some(place), Some(there)) = (before, self.pointed(cursor, extent)) {
            // The eye moves as what is under the cursor now must, to come to the place that was.
            let (eye, axis) = (self.axes()[2], there.cross(place));
            self.centre = angles(eye + axis.cross(eye) + axis.cross(axis.cross(eye)) * (1.0 / (1.0 + there.dot(place)).max(1e-6)));
        }
    }
}

#[derive(Default)]
pub struct Controls {
    pub screen: Screen,
    /// The screen that a report was opened over.
    pub behind: Screen,
    /// The next frame is to be reported.
    pub reporting: bool,
    /// The map's view, kept while it is closed.
    pub chart: Option<Chart>,
    /// The map shows the weather.
    pub chart_weather: bool,
    pub cursor: [f64; 2],
    /// The left button went down since the last frame.
    pub pressed: bool,
    pub down: bool,
    /// The menu row whose slider is being dragged, from 1, or 0.
    pub slider: u32,
    /// Pixels the map has been dragged since the button went down.
    pub drag: Option<f64>,
    /// The keys held, a bit each.
    keys: [u64; 4],
    pub grabbed: bool,
}

impl Controls {
    pub fn set(&mut self, key: u32, down: bool) {
        let word = &mut self.keys[key as usize >> 6 & 3];
        *word = *word & !(1 << (key & 63)) | (down as u64) << (key & 63);
    }
    pub fn release(&mut self) { self.keys = [0; 4] }
    pub fn holding(&self) -> bool { self.keys != [0; 4] }
    /// Whether a key is down, on any screen.
    pub fn down(&self, key: u32) -> bool { self.keys[key as usize >> 6 & 3] >> (key & 63) & 1 != 0 }
    pub fn held(&self, key: u32) -> bool { self.screen == Screen::World && self.down(key) }
    pub fn axis(&self, positive: u32, negative: u32) -> f64 { self.held(positive) as i32 as f64 - self.held(negative) as i32 as f64 }
    pub fn wish(&self) -> camera::Wish {
        camera::Wish { ahead: self.axis(W, S), aside: self.axis(D, A), climb: self.axis(SPACE, SHIFT), sprint: self.held(CTRL), jump: self.held(SPACE) }
    }

    /// Forgets the presses a frame has acted on.
    pub fn settle(&mut self) {
        self.pressed = false;
        if !self.down { self.slider = 0 }
    }

    /// The map's view while it shows.
    pub fn open_chart(&self) -> Option<Chart> {
        let shown = if self.screen == Screen::Feedback { self.behind } else { self.screen };
        self.chart.filter(|_| shown == Screen::Map)
    }
}
