//! What is drawn over the world: the flight readout, the menu, and the marks on the map.
use crate::canvas::{self, Align::*, Canvas, rgba};
use crate::catalog::{biome, math::m64, passes::Quad};
use crate::font::{self, Size::{self, *}};
use crate::{app::App, camera::{Camera, MAX_RATE, MIN_RATE}, controls::Screen, gpu, weather::Mode, worldgen::{earth::sheet::Place, map}};
use std::{f64::consts::PI, ops::Range};

const INK: u32 = 0x0a1016;
const PARCHMENT: u32 = 0xece4d2;
const MUTED: u32 = 0xa9a596;
const GOLD: u32 = 0xc8aa6e;
const MARKER: u32 = 0xffcf33;

/// Rows of pixels to choose from under those of the screen.
const ROWS: [u32; 5] = [1800, 1440, 1080, 900, 720];

const HELP: [[&str; 2]; 8] = [
    ["W A S D", "Fly level"], ["Space / Shift", "Up / down"], ["Ctrl", "Sprint, eight times faster"], ["Scroll", "Change speed"],
    ["M", "World map"], ["G", "Walk or fly"], ["F", "Change the weather"], ["[  ]", "Turn back or advance time"],
];
const HINT: &str = "W A S D  fly     Space / Shift  up / down     Ctrl  sprint     Scroll  speed     M  map     F2  report a problem     Esc  menu";
const MAP_HELP: &str = "Click  travel there     Drag  turn     Scroll  zoom     V  weather     M or Esc  close";

/// Seconds that the controls show at first, and a notice.
const HINT_SECONDS: f32 = 14.0;
const NOTICE_SECONDS: f32 = 4.0;

const MENU_WIDTH: f32 = 520.0;
const MARGIN: f32 = 56.0;
const WIDTH: f32 = MENU_WIDTH - 2.0 * MARGIN;
const ROW: f32 = 46.0;

const FOV: [f64; 2] = [25.0, 110.0];
const SENSITIVITY: [f64; 2] = [0.2, 3.0];
/// Metres above ground at which a click on the map arrives.
const ARRIVAL: f64 = 150.0;

/// Opacity after `age` of the `length` seconds that something shows.
fn fade(age: f32, length: f32) -> f32 { ((length - age) / 1.5).min(age / 0.4).clamp(0.0, 1.0) }

/// A number with so many digits after the point.
pub fn fixed(v: impl Into<f64>, digits: usize) -> String { format!("{:.digits$}", v.into()) }

pub fn metres(distance: f64) -> String { if distance.abs() < 10_000.0 { fixed(distance, 0) + " m" } else { fixed(distance / 1e3, 1) + " km" } }

pub fn pace(c: &Camera, speed: f64) -> String { format!("{} {}", c.gait(), if c.on_foot { fixed(speed, 1) + " m" } else { metres(speed) }) }

pub fn time_of_day(hours: f64) -> String {
    let minutes = (hours * 60.0).round() as u64;
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// The day of the year and its time from hours of the year.
pub fn date(hours: f64) -> String { format!("day {}, {}", (hours * 60.0).round() as u64 / 1440 % 365 + 1, time_of_day(hours)) }

/// "36.0617° N, 112.1077° W", with this many digits after the point.
pub fn coordinates(p: &Place, digits: usize) -> String {
    let (north, east) = (p.latitude(), p.longitude());
    format!("{}° {}, {}° {}", fixed(north.abs(), digits), if north < 0.0 { 'S' } else { 'N' }, fixed(east.abs(), digits), if east < 0.0 { 'W' } else { 'E' })
}

/// The rows of the menu, laid out as they are read.
struct Rows<'a> { canvas: Canvas<'a>, pointer: [f32; 2], pressed: bool, slider: u32, y: f32, count: u32 }

impl Rows<'_> {
    /// Lays out a row. True with the pointer over it.
    fn row(&mut self, label: &str, value: &str) -> bool {
        self.count += 1;
        let ([x, y], row) = (self.pointer, [MARGIN - 16.0, self.y, WIDTH + 32.0, ROW]);
        let over = if self.slider != 0 { self.slider == self.count } else { inside(row, x, y) };
        if over { self.canvas.fill(row, 6.0, rgba(GOLD, 0.16)) }
        let middle = self.y + ROW / 2.0;
        self.canvas.text(MARGIN, middle, Body, Left, rgba(if over { 0xffffff } else { PARCHMENT }, 1.0), label);
        self.canvas.text(MARGIN + WIDTH, middle, Small, Right, rgba(GOLD, 1.0), value);
        self.y += ROW;
        over
    }

    fn button(&mut self, label: &str, value: &str) -> bool { self.row(label, value) && self.pressed }

    /// The new value while the slider is dragged across `range`.
    fn slide(&mut self, label: &str, value: &str, range: [f64; 2], at: f64) -> Option<f64> {
        let (left, long, wide) = (MARGIN + 190.0, 140.0, range[1] - range[0]);
        let over = self.row(label, value);
        if over && self.pressed { self.slider = self.count }
        let held = self.slider == self.count;
        let share = if held { ((self.pointer[0] - left) / long).clamp(0.0, 1.0) as f64 } else { ((at - range[0]) / wide).clamp(0.0, 1.0) };
        let (filled, middle, knob) = (share as f32 * long, self.y - ROW / 2.0, if over { 8.0 } else { 6.0 });
        self.canvas.fill([left, middle - 1.5, long, 3.0], 1.5, rgba(PARCHMENT, 0.22));
        self.canvas.fill([left, middle - 1.5, filled, 3.0], 1.5, rgba(GOLD, 1.0));
        self.canvas.fill([left + filled - knob, middle - knob, 2.0 * knob, 2.0 * knob], knob, rgba(PARCHMENT, 1.0));
        held.then(|| range[0] + wide * share)
    }

    fn heading(&mut self, text: &str) {
        self.canvas.text(MARGIN, self.y + 14.0, Small, Left, rgba(MUTED, 1.0), text);
        self.y += 30.0;
    }

    fn rule(&mut self) {
        self.canvas.fill([MARGIN, self.y + 9.0, WIDTH, 1.0], 0.0, rgba(GOLD, 0.35));
        self.y += 19.0;
    }
}

fn inside([left, top, width, height]: [f32; 4], x: f32, y: f32) -> bool { x >= left && x < left + width && y >= top && y < top + height }

/// Breaks `text` between words into lines within `room`, as ranges of its bytes.
fn wrap(c: &Canvas, text: &str, room: f32) -> Vec<Range<usize>> {
    // Where the line starts, where it can break, and how long it is.
    let (mut lines, mut start, mut word, mut long) = (vec![], 0, 0, 0.0);
    for (at, letter) in text.char_indices() {
        let end = at + letter.len_utf8();
        long += c.width(Body, 0.0, &text[at..end]);
        if letter == '\n' {
            lines.push(start..at);
            (start, word, long) = (end, end, 0.0);
        } else if letter == ' ' {
            word = end;
        } else if long > room && at > start {
            let cut = if word > start { word } else { at };
            lines.push(start..cut);
            (start, word, long) = (cut, cut, c.width(Body, 0.0, &text[cut..end]));
        }
    }
    lines.push(start..text.len());
    lines
}

/// Where the map shows a sight: the box around its dot, and its name if there is room.
struct Label { sight: usize, area: [f32; 4], named: bool }

/// A point of the sheet and metres above it.
type Destination = ([f64; 2], f64);

impl App<'_> {
    /// The biome at a point of the sheet, or the water there. An open chart tells the sea by its pixels.
    pub fn named(&self, at: [f64; 2]) -> &'static str {
        let [ground, water] = self.streamer.surface(at[0], at[1]);
        let sea = if self.controls.open_chart().is_some() { self.ground[map::pixel(at[0], at[1])] <= 0 } else { ground < water && water == 0.0 };
        if sea { biome::NAMES[biome::SEA as usize] } else if ground < water { "Inland water" } else { self.map.name(at[0], at[1]) }
    }

    /// The cursor in canvas units.
    fn pointer(&self) -> [f32; 2] { self.controls.cursor.map(|v| v as f32 / self.font.scale) }

    /// Runs the open screen for one frame and returns what it draws. `bare` keeps the last notice out of a report or a picture.
    pub fn overlay(&mut self, bare: bool) -> Vec<Quad> {
        let scale = font::scale(self.extent);
        if self.font.scale != scale {
            self.font = font::new(include_bytes!("fonts/Marcellus-Regular.ttf"), scale);
            gpu::upload_glyphs(&self.font.atlas, font::WIDTH as u32, self.font.rows() as u32);
        }
        let (mut c, screen) = (canvas::new(&self.font, self.extent), self.controls.screen);
        if screen == Screen::World && self.settings.hud { self.readout(&mut c) }
        if screen == Screen::Map { self.marks(&mut c) }
        if !bare && !self.notice.is_empty() { faded(&mut c, 76.0, Body, fade(self.since(self.noticed), NOTICE_SECONDS), &self.notice) }
        let mut quads = c.quads;
        if screen == Screen::Menu { self.menu(&mut quads) } else if screen == Screen::Settings { self.setup(&mut quads) } else if screen == Screen::Feedback { self.comment(&mut quads) }
        self.controls.settle();
        quads
    }

    fn readout(&self, c: &mut Canvas) {
        let ([width, height], first) = (c.size, c.quads.len());
        let (ink, muted) = (rgba(PARCHMENT, 1.0), rgba(PARCHMENT, 0.8));
        let rate = if self.camera.on_foot { String::new() } else { format!("   ×{}", fixed(self.camera.rate, 2)) };
        c.text(34.0, height - 64.0, Body, Left, ink, self.named(self.camera.at));
        c.text(34.0, height - 34.0, Small, Left, muted, &format!("{}   {}", coordinates(&self.camera.place, 4), date(self.local_hours())));
        c.text(width - 34.0, height - 64.0, Body, Right, ink, &(metres(self.camera.above(&self.streamer)) + " above ground"));
        c.text(width - 34.0, height - 34.0, Small, Right, muted, &format!("{}/s{rate}", pace(&self.camera, self.speed)));
        c.halo(first);
        faded(c, 40.0, Small, fade(self.since(self.opened), HINT_SECONDS), HINT);
    }

    /// The panel at the left, with room for its rows.
    fn panel(&self) -> Rows<'_> {
        let mut c = canvas::new(&self.font, self.extent);
        let height = c.size[1];
        c.fill([0.0, 0.0, MENU_WIDTH, height], 0.0, rgba(INK, 0.86));
        c.fill([MENU_WIDTH, 0.0, 1.5, height], 0.0, rgba(GOLD, 0.6));
        c.spaced(MARGIN, 96.0, Title, Left, 0.08, rgba(PARCHMENT, 1.0), "Orogen");
        c.text(MARGIN + 3.0, 148.0, Small, Left, rgba(MUTED, 1.0), "The Earth, to scale");
        Rows { canvas: c, pointer: self.pointer(), pressed: self.controls.pressed, slider: self.controls.slider, y: 190.0, count: 0 }
    }

    fn menu(&mut self, quads: &mut Vec<Quad>) {
        let mut r = self.panel();
        for (k, [keys, does]) in HELP.iter().enumerate() {
            let y = r.canvas.size[1] - 38.0 - 26.0 * (HELP.len() - k) as f32;
            r.canvas.text(MARGIN, y, Small, Left, rgba(GOLD, 0.9), keys);
            r.canvas.text(MARGIN + 150.0, y, Small, Left, rgba(MUTED, 1.0), does);
        }
        let resume = r.button("Resume", "Esc");
        let map = r.button("World map", "M");
        let settings = r.button("Settings", "F10");
        let report = r.button("Report a problem", "F2");
        r.rule();
        let hours = self.local_hours();
        let time = r.slide("Time of day", &time_of_day(hours), [0.0, 23.99], hours.rem_euclid(24.0));
        let weather = r.button("Weather", match self.weather.mode { Mode::Fronts => "Passing fronts", Mode::Storm => "Storm", Mode::Overcast => "Overcast", Mode::Off => "Clear" });
        let travel = r.button("Travel", if self.camera.on_foot { "On foot" } else { "Flying" });
        let rate = r.slide("Flight speed", &format!("×{}", fixed(self.camera.rate, 2)), [MIN_RATE, MAX_RATE].map(m64::log10), m64::log10(self.camera.rate));
        r.rule();
        let quit = r.button("Quit", "");
        let slider = r.slider;
        quads.append(&mut r.canvas.quads);

        self.controls.slider = slider;
        if let Some(hour) = time { self.set_hours((hours / 24.0).floor() * 24.0 + hour) }
        if weather { self.weather.cycle() }
        self.camera.on_foot ^= travel;
        if let Some(power) = rate { self.camera.rate = m64::pow(10.0, power) }
        self.quit |= quit;
        if resume { self.show(Screen::World) }
        if map { self.show(Screen::Map) }
        if settings { self.show(Screen::Settings) }
        if report { self.ask() }
    }

    fn setup(&mut self, quads: &mut Vec<Quad>) {
        let mut r = self.panel();
        let on = |yes: bool| if yes { "On" } else { "Off" };
        let back = r.button("Back", "Esc");
        r.rule();
        r.heading("Resolution");
        // A window that the compositor sizes can have all rows of the screen, and a free one those that leave room for its frame.
        let mut screen = [0; 2];
        let filling = gpu::window::screen(&mut screen);
        let (shown, mut chosen) = (self.extent[1], None);
        for rows in filling.then_some(0).into_iter().chain(ROWS.into_iter().filter(|&rows| rows < screen[1])) {
            let tall = if rows == 0 { screen[1] } else { rows };
            let label = format!("{} × {tall}", (screen[0] * tall / screen[1].max(1) + 1) & !1);
            let value = if if rows == 0 { self.settings.rows == 0 || self.settings.rows >= tall } else { shown == rows } { "in use" } else if rows == 0 { "all of the screen" } else { "" };
            if r.button(&label, value) { chosen = Some(rows) }
        }
        let fullscreen = r.button("Fullscreen", on(self.settings.fullscreen));
        r.rule();
        let volume = r.slide("Sound", &(fixed(self.settings.volume * 100.0, 0) + "%"), [0.0, 1.0], self.settings.volume);
        let degrees = self.camera.fov * 180.0 / PI;
        let fov = r.slide("Field of view", &(fixed(degrees, 0) + "°"), FOV, degrees);
        let mouse = r.slide("Mouse speed", &format!("×{}", fixed(self.settings.sensitivity, 2)), SENSITIVITY, self.settings.sensitivity);
        let hud = r.button("Readout", on(self.settings.hud));
        let slider = r.slider;
        quads.append(&mut r.canvas.quads);

        self.controls.slider = slider;
        if let Some(rows) = chosen {
            self.settings.rows = rows;
            gpu::window::resolve(rows);
        }
        if let Some(volume) = volume { self.settings.volume = volume }
        if let Some(degrees) = fov {
            self.settings.fov = degrees * PI / 180.0;
            self.camera.fov = self.settings.fov;
        }
        if let Some(speed) = mouse { self.settings.sensitivity = speed }
        self.settings.hud ^= hud;
        if fullscreen { self.toggle_fullscreen() }
        if back { self.show(Screen::Menu) }
    }

    /// The box a report's comment is written in, and the mark on the frame it is about.
    fn comment(&mut self, quads: &mut Vec<Quad>) {
        let (wide, pad, line, most) = (760.0, 24.0, 29.0, 10);
        let (mut c, f) = (canvas::new(&self.font, self.extent), &self.feedback);
        let [width, height] = c.size;
        let [x, y] = f.mark.map(|v| v as f32 / self.font.scale);
        c.outline([x - 19.0, y - 19.0, 38.0, 38.0], 19.0, 5.0, rgba(INK, 0.8));
        c.outline([x - 17.5, y - 17.5, 35.0, 35.0], 17.5, 2.0, rgba(MARKER, 1.0));
        let first = c.quads.len();
        // The label turns back at the right edge.
        let (from, align) = if x < 0.6 * width { (x + 30.0, Left) } else { (x - 30.0, Right) };
        c.text(from, y, Small, align, rgba(PARCHMENT, 1.0), &format!("{}{}", f.spot.name, f.spot.distance()));
        c.halo(first);

        let lines = wrap(&c, &f.comment, wide - 4.0 * pad);
        let row = lines.iter().rposition(|l| l.start <= f.caret).unwrap_or(0);
        let top_line = (row + 1).saturating_sub(most);
        let high = lines.len().clamp(3, most) as f32 * line;
        let tall = 58.0 + high + 26.0 + 62.0;
        let (left, top) = ((width - wide) / 2.0, height - tall - 36.0);
        let (ink, muted) = (rgba(PARCHMENT, 1.0), rgba(MUTED, 1.0));
        c.fill([left, top, wide, tall], 9.0, rgba(INK, 0.92));
        c.outline([left, top, wide, tall], 9.0, 1.2, rgba(GOLD, 0.6));
        c.text(left + pad, top + 31.0, Body, Left, ink, "What is wrong here?");
        c.text(left + wide - pad, top + 31.0, Small, Right, muted, "Click the picture to move the mark");
        c.fill([left + pad, top + 58.0, wide - 2.0 * pad, high + 14.0], 5.0, rgba(0x000000, 0.45));
        for (k, l) in lines.iter().enumerate().skip(top_line).take(most) {
            let y = top + 65.0 + ((k - top_line) as f32 + 0.5) * line;
            c.text(left + 2.0 * pad, y, Body, Left, ink, &f.comment[l.clone()]);
            if k == row && self.since(self.opened).fract() < 0.6 {
                let along = c.width(Body, 0.0, &f.comment[l.start..f.caret.min(l.end)]);
                c.fill([left + 2.0 * pad + along, y - 11.0, 1.8, 22.0], 0.0, rgba(GOLD, 1.0));
            }
        }

        let ([px, py], foot) = (self.pointer(), top + tall - 50.0);
        let [cancel, save] = [(290.0, "Cancel", "Esc"), (140.0, "Save", "Enter")].map(|(back, does, key)| {
            let from = left + wide - pad - back;
            let over = inside([from, foot, 140.0, 36.0], px, py);
            c.fill([from, foot, 140.0, 36.0], 6.0, rgba(GOLD, if over { 0.32 } else { 0.14 }));
            c.text(from + 14.0, foot + 18.0, Small, Left, ink, does);
            c.text(from + 126.0, foot + 18.0, Small, Right, rgba(GOLD, 1.0), key);
            over
        });
        c.text(left + pad, foot + 18.0, Small, Left, muted, "Shift + Enter  new line");
        quads.append(&mut c.quads);

        if !self.controls.pressed { return }
        if save { self.file() } else if cancel { self.show(self.controls.behind) } else if !inside([left, top, wide, tall], px, py) {
            self.feedback.mark = self.controls.cursor;
            self.identify();
        }
    }

    fn labels(&self, c: &Canvas) -> Vec<Label> {
        let mut out: Vec<Label> = vec![];
        let Some(chart) = self.controls.chart else { return out };
        for (sight, s) in self.map.sights.iter().enumerate() {
            let Some(at) = chart.pixel(self.map.sheet.at(s.at[0], s.at[1]).up, self.extent) else { continue };
            let [x, y] = at.map(|v| v as f32 / c.font.scale);
            if x < 0.0 || y < 0.0 || x > c.size[0] || y > c.size[1] { continue }
            let mut area = [x - 9.0, y - 12.0, 26.0 + c.width(Small, 0.0, &s.name), 24.0];
            let named = !out.iter().any(|o| o.named && o.area[0] < area[0] + area[2] && area[0] < o.area[0] + o.area[2] && (o.area[1] - area[1]).abs() < 25.0);
            if !named { area[2] = 18.0 }
            out.push(Label { sight, area, named });
        }
        out
    }

    /// The sight that the cursor points to on the map.
    fn sighted(&self, labels: &[Label]) -> Option<usize> {
        let [x, y] = self.pointer();
        labels.iter().rfind(|l| inside(l.area, x, y)).map(|l| l.sight)
    }

    /// Where a click at the cursor leads, if the sheet reaches there.
    pub fn destination(&self) -> Option<Destination> { self.led(self.sighted(&self.labels(&canvas::new(&self.font, self.extent)))) }

    /// A wide sight is seen from higher up.
    fn led(&self, sight: Option<usize>) -> Option<Destination> {
        if let Some(k) = sight {
            let s = &self.map.sights[k];
            return Some((s.at, (s.wide / 30.0).clamp(ARRIVAL, 1500.0)));
        }
        let at = self.map.sheet.under(self.controls.chart?.pointed(self.controls.cursor, self.extent)?);
        self.map.sheet.holds(at[0], at[1]).then_some((at, ARRIVAL))
    }

    fn marks(&self, c: &mut Canvas) {
        let Some(chart) = self.controls.chart else { return };
        let [width, height] = c.size;
        let labels = self.labels(c);
        // Names lie over the dots of the sights that have no room for theirs.
        for named in [false, true] {
            for l in labels.iter().filter(|l| l.named == named) {
                let (x, y, s) = (l.area[0] + 9.0, l.area[1] + 12.0, &self.map.sights[l.sight]);
                if named {
                    c.fill(l.area, 5.0, rgba(INK, 0.88));
                    c.text(x + 9.0, y, Small, Left, rgba(PARCHMENT, 1.0), &s.name);
                }
                c.fill([x - 4.5, y - 4.5, 9.0, 9.0], 4.5, rgba(INK, 0.9));
                c.fill([x - 3.0, y - 3.0, 6.0, 6.0], 3.0, rgba(MARKER, 1.0));
            }
        }
        // The camera, and dots that lead the way it faces.
        let (stands, faces) = (self.camera.place, self.camera.heading());
        let ahead = (stands.up + (stands.right * faces[0] + stands.ahead * faces[1]) * 0.01).normalize();
        if let (Some(here), Some(there)) = (chart.pixel(stands.up, self.extent), chart.pixel(ahead, self.extent)) {
            let [x, y] = here.map(|v| v as f32 / c.font.scale);
            let way = [there[0] - here[0], there[1] - here[1]];
            let [right, down] = way.map(|v| (v / m64::hypot(way[0], way[1]).max(1e-9)) as f32);
            for (rim, colour) in [(2.2, rgba(INK, 0.9)), (0.0, rgba(MARKER, 1.0))] {
                for (along, wide) in [(0.0, 8.0), (14.0, 4.2), (22.0, 3.2), (29.0, 2.2)] {
                    let r = wide + rim;
                    c.fill([x + along * right - r, y + along * down - r, 2.0 * r, 2.0 * r], r, colour);
                }
            }
        }

        let sight = self.sighted(&labels);
        if let Some((at, ..)) = self.led(sight) {
            let (name, detail) = (sight.map_or_else(|| self.named(at), |k| self.map.sights[k].name), coordinates(&self.map.sheet.at(at[0], at[1]), 2));
            let long = c.width(Body, 0.0, name).max(c.width(Small, 0.0, &detail)) + 36.0;
            let [x, y] = self.pointer();
            // The card flips to stay on screen.
            let left = if x + 22.0 + long < width { x + 22.0 } else { x - 22.0 - long };
            let top = if y + 96.0 < height - 60.0 { y + 22.0 } else { y - 96.0 };
            c.fill([left, top, long, 74.0], 7.0, rgba(INK, 0.95));
            c.outline([left, top, long, 74.0], 7.0, 1.2, rgba(GOLD, 0.55));
            c.text(left + 18.0, top + 25.0, Body, Left, rgba(PARCHMENT, 1.0), name);
            c.text(left + 18.0, top + 52.0, Small, Left, rgba(MUTED, 1.0), &detail);
        }
        c.fill([0.0, height - 46.0, width, 46.0], 0.0, rgba(INK, 0.8));
        c.text(width / 2.0, height - 23.0, Small, Centre, rgba(PARCHMENT, 0.9), MAP_HELP);
    }
}

/// Writes a line in the middle, unless it has faded away.
fn faded(c: &mut Canvas, y: f32, size: Size, shown: f32, text: &str) {
    if shown <= 0.0 { return }
    let first = c.quads.len();
    c.text(c.size[0] / 2.0, y, size, Centre, rgba(PARCHMENT, shown), text);
    c.halo(first);
}
