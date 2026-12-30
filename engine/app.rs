//! The game's state, and what keys, the pointer and the menus do to it.
use crate::{camera, catalog::{layout::PLANET, math::m64, passes::*, simd}, controls::{Screen::{Menu, Settings as Setup, World}, *}, feedback::Feedback, font::Font, sound::Sound, frame::Benchmark, gpu, options, serve, shaders};
use crate::{settings::Settings, stream::Streamer, weather::Weather, worldgen::{earth::sheet::angles, map::Map, shapes}};
use std::{os::{fd::OwnedFd, unix::{net::{UnixListener, UnixStream}, process::CommandExt}}, io::Result, process::Command, sync::LazyLock, time::Instant};

/// Radians to a count of mouse travel.
const MOUSE_TURN: f64 = 0.002;
const MAX_PITCH: f64 = 1.55;
const WHEEL: f64 = 1.25;
/// Pixels that the pointer may stray in a click.
const DRAG: f64 = 4.0;
/// Seconds that the map stays up on arrival, in which the ground there streams in.
const LANDING: f64 = 0.3;
/// Hours of the year, which begins with 1 January at 0° east.
pub const YEAR: f64 = 24.0 * 365.0;

/// Nanoseconds since this was first asked.
pub fn now() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_nanos() as u64
}

pub struct App<'a> {
    pub root: String,
    pub options: options::Options,
    pub map: &'a Map,
    /// Metres of ground for each pixel of the map.
    pub ground: &'a [i16],
    pub streamer: Streamer<'a>,
    pub camera: camera::Camera<'a>,
    pub controls: Controls,
    pub settings: Settings,
    /// None where nobody plays, or without its files.
    pub sound: Option<Sound>,
    /// The window has the focus.
    pub awake: bool,
    pub weather: Weather<'a>,
    /// The glyphs of the interface at the scale of the last frame.
    pub font: Font,
    /// What became of the last report or reload, and when.
    pub notice: String,
    pub noticed: u64,
    /// The report being written.
    pub feedback: Feedback,
    /// Metres per second, as of the last frame.
    pub speed: f64,
    pub light: u32,
    pub film: options::Film,
    /// Hours of the year at 0° east.
    pub hours: f64,
    /// Seconds of wind and animation, wrapped every `ANIMATION_PERIOD`.
    pub animation: f64,
    pub bench: Benchmark,
    /// How much coarser than their measure plants are cut, and the milliseconds that the last frame took of the device.
    pub ease: f64,
    pub took: f64,
    /// Frames drawn since the view settled.
    pub settled: u32,
    /// Seconds until the map gives way to where the eye has gone, or 0.
    pub landing: f64,
    /// Pixels of the frame being drawn. Until the first, the size that was asked for.
    pub extent: [u32; 2],
    pub opened: u64,
    pub last: u64,
    /// When the title was last set, and frames since.
    pub titled: u64,
    pub frames: u32,
    pub title: String,
    pub server: Option<UnixListener>,
    pub shot: Option<serve::Shot>,
    /// Why the last picture that failed was not saved, until a client is told.
    pub unsaved: String,
    /// Bearing, pitch and field of view where a film began, and the hours of the year before its day.
    pub filmed: [f64; 4],
    /// When the server last heard a command.
    pub commanded: u64,
    pub watch: bool,
    pub watched: u64,
    /// The sources that the shaders were last compiled from, whether that failed, and when the build of the program began.
    pub shader_stamp: u64,
    pub stale: bool,
    /// When the Earth that it shows was baked, when the ground that people shaped was saved, and since when that grows again, or 0.
    pub baked: u64,
    pub shaped: u64,
    pub growing: u64,
    pub program: u64,
    pub quit: bool,
    /// The window lost the focus during a shot.
    pub left: bool,
}

impl App<'_> {
    /// Seconds since a reading of the clock.
    pub fn since(&self, then: u64) -> f32 { (self.last - then) as f32 * 1e-9 }

    pub fn notify(&mut self, text: &str) {
        eprintln!("{text}");
        self.notice = text.into();
        self.noticed = self.last;
    }

    /// Shows what came of a reload.
    pub fn tell(&mut self, came: Result<String>) { self.notify(&came.unwrap_or_else(|e| format!("ERR {e}"))) }

    /// Hours of the year by the sun.
    pub fn local_hours(&self) -> f64 { (self.hours + self.camera.place.longitude() / 15.0).rem_euclid(YEAR) }
    pub fn set_hours(&mut self, local: f64) { self.hours = (local - self.camera.place.longitude() / 15.0).rem_euclid(YEAR) }

    /// Moves the camera to a new pose at the same hour of the sun, on ground known to its finest level.
    pub fn place(&mut self, start: &camera::Start) {
        let hours = self.local_hours();
        let at = self.map.sheet.place(start.latitude, start.longitude);
        self.streamer.jump(self.map, at[0], at[1]);
        self.camera.settle(&self.streamer, start);
        self.set_hours(hours);
        gpu::invalidate();
    }

    pub fn show(&mut self, screen: Screen) {
        if screen == Screen::Map && self.controls.chart.is_none() {
            let mut c = Chart { centre: angles(self.camera.place.up), scale: f64::INFINITY };
            c.fit(self.extent);
            self.controls.chart = Some(c);
        }
        self.weather.invalidate();
        if screen == Screen::Feedback { self.controls.release() } else { self.feedback = Feedback::default() }
        self.landing = 0.0;
        let c = &mut self.controls;
        (c.screen, c.drag, c.pressed, c.slider) = (screen, None, false, 0);
        self.grab(screen == World);
    }

    /// Hides and holds a person's pointer, or frees it in the middle of the window.
    fn grab(&mut self, on: bool) {
        let on = on && self.options.interactive();
        if on == self.controls.grabbed { return }
        self.controls.grabbed = on;
        if !on { self.controls.cursor = self.extent.map(|side| side as f64 / 2.0) }
        gpu::window::capture(on);
    }

    pub fn toggle_fullscreen(&mut self) {
        self.settings.fullscreen ^= true;
        gpu::window::fullscreen(self.settings.fullscreen);
    }

    /// Reports the next frame, of the world if the menu covers it.
    pub fn ask(&mut self) {
        if matches!(self.controls.screen, Menu | Setup) { self.show(World) }
        self.controls.reporting = true;
    }

    /// `text` is the character that the key types, or 0.
    pub fn key(&mut self, key: u32, state: u32, text: u32) {
        let screen = self.controls.screen;
        // A key held since before the box opened types nothing in it.
        if state == 2 && !(screen == Screen::Feedback && self.controls.down(key)) { return }
        self.controls.set(key, state != 0);
        if state == 0 { return }
        if screen == Screen::Feedback { return self.write(key, text) }
        match key {
            ESCAPE => self.show(if matches!(screen, World | Setup) { Menu } else { World }),
            F10 => self.show(if screen == Setup { World } else { Setup }),
            M => self.show(if screen == Screen::Map { World } else { Screen::Map }),
            V => self.controls.chart_weather ^= true,
            F => self.weather.cycle(),
            L => {
                let at = LIGHTS.iter().position(|l| l.1 == self.light).unwrap_or(0);
                let (name, light) = LIGHTS[(at + 1) % LIGHTS.len()];
                self.light = light;
                gpu::invalidate();
                self.notify(&format!("Light: {name}"));
            }
            G => self.camera.on_foot ^= true,
            F1 => self.settings.hud ^= true,
            F2 => self.ask(),
            F3 => if let Err(e) = self.mark() { self.tell(Err(e)) },
            F5 => { let came = self.reload(None); self.tell(came) }
            F8 => {
                self.watch ^= true;
                self.notify(&format!("{} the shaders", if self.watch { "Watching" } else { "No longer watching" }));
            }
            F11 => self.toggle_fullscreen(),
            _ => {}
        }
    }

    /// Edits the comment, or files or drops the report.
    fn write(&mut self, key: u32, text: u32) {
        let either = |a, b| self.controls.down(a) || self.controls.down(b);
        let (shift, ctrl, f) = (either(SHIFT, RIGHT_SHIFT), either(CTRL, RIGHT_CTRL), &mut self.feedback);
        match key {
            ESCAPE => self.show(self.controls.behind),
            ENTER | PAD_ENTER => if shift { f.insert("\n") } else { self.file() },
            BACKSPACE => f.erase(ctrl),
            LEFT => f.caret = f.beside(false),
            RIGHT => f.caret = f.beside(true),
            HOME => f.caret = 0,
            END => f.caret = f.comment.len(),
            _ => if let Some(c) = char::from_u32(text).filter(|c| !c.is_ascii_control()) { f.insert(c.encode_utf8(&mut [0; 4])) },
        }
    }

    pub fn left_button(&mut self, down: bool) {
        self.controls.down = down;
        match self.controls.screen {
            World => if down { self.grab(true) },
            Menu | Setup | Screen::Feedback => self.controls.pressed |= down,
            Screen::Map => {
                let clicked = !down && self.controls.drag.is_some_and(|far| far < DRAG);
                self.controls.drag = down.then_some(0.0);
                if clicked && let Some((to, height)) = self.destination() { self.travel(to, height) }
            }
        }
    }

    /// Goes to a point of the sheet, on foot or flying so high above ground, and closes the map.
    fn travel(&mut self, to: [f64; 2], height: f64) {
        let (p, c) = (self.map.sheet.at(to[0], to[1]), &self.camera);
        let start = camera::Start {
            latitude: p.latitude(), longitude: p.longitude(), height: if c.on_foot { 0.0 } else { height }, altitude: None, bearing: c.bearing(), pitch: c.pitch,
            roll: 0.0, fov: c.fov, stroll: 0.0,
        };
        self.weather.arrive(self.weather.mode);
        self.place(&start);
        self.landing = LANDING;
    }

    /// Turns the wheel by `notches`, away from the hand being positive.
    pub fn scroll(&mut self, notches: f64) {
        let factor = m64::pow(WHEEL, notches);
        match (self.controls.screen, &mut self.controls.chart) {
            (World, _) => self.camera.rate = (self.camera.rate * factor).clamp(camera::MIN_RATE, camera::MAX_RATE),
            (Screen::Map, Some(c)) => c.zoom(factor, self.controls.cursor, self.extent),
            _ => {}
        }
    }

    pub fn point(&mut self, to: [f64; 2]) {
        let Controls { cursor, drag, chart, .. } = &mut self.controls;
        let (dx, dy) = (to[0] - cursor[0], to[1] - cursor[1]);
        *cursor = to;
        if let (Some(far), Some(c)) = (drag, chart) {
            c.turn(dx, dy);
            c.fit(self.extent);
            *far += m64::hypot(dx, dy);
        }
    }

    /// A narrow view turns as slowly as it magnifies.
    fn turn(&mut self, x: f64, y: f64) {
        let turn = MOUSE_TURN * self.settings.sensitivity * m64::tan(self.camera.fov / 2.0) / m64::tan(camera::FOV / 2.0);
        self.camera.face(x * turn);
        self.camera.pitch = (self.camera.pitch - y * turn).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// The window has lost the focus. That opens the menu, unless a tool drives the camera.
    pub fn leave(&mut self) {
        self.awake = false;
        let c = &mut self.controls;
        c.release();
        (c.down, c.drag) = (false, None);
        if c.screen == World && self.options.interactive() { self.show(Menu) }
    }

    /// Acts on what happened to the window. A capture takes no input, but knows of the keys let go.
    pub fn events(&mut self, events: &[Event]) {
        for e in events {
            let (x, y, on) = (e.x as f64, e.y as f64, e.state != 0);
            match e.kind {
                EVENT_CLOSE => self.quit = true,
                EVENT_KEY if !on => self.controls.set(e.code, false),
                // Until a film ends, the keys that a client holds lead it.
                _ if !self.options.shot.is_empty() || self.shot.is_some() => self.left |= e.kind == EVENT_FOCUS && !on,
                EVENT_KEY => self.key(e.code, e.state, e.text),
                EVENT_BUTTON => if e.code == 0x110 { self.left_button(on) },
                EVENT_POINT => self.point([x, y]),
                EVENT_TURN => if self.controls.grabbed { self.turn(x, y) },
                EVENT_SCROLL => self.scroll(y),
                EVENT_FOCUS if on => { self.awake = true; if self.controls.screen == World { self.grab(true) } }
                EVENT_FOCUS => self.leave(),
                _ => {}
            }
        }
    }

    /// Recompiles the shaders and swaps every pipeline. Returns what came of it.
    pub fn reload_shaders(&mut self) -> Result<String> {
        let started = Instant::now();
        (self.shader_stamp, self.stale) = (shaders::stamp(&self.root), true);
        let pack = shaders::compile(&self.root)?;
        crate::pipelines(&self.root, pack.hash, |cache| gpu::reload_shaders(&pack.bytes, cache));
        self.streamer.invalidate_shading();
        self.stale = false;
        Ok(format!("reloaded shaders in {} ms", started.elapsed().as_millis()))
    }

    /// Takes in the ground as people shape it now. What that changes grows again while the old is drawn.
    pub fn reshape(&mut self) -> Result<String> {
        (self.shaped, self.growing) = (serve::shaped(&self.root), now());
        let changed = self.map.reshape(&self.root)?;
        self.streamer.reshape(&changed);
        Ok(format!("shaping {} places", changed.len()))
    }

    /// Adds the ground in the middle of the view to the list of shapes.
    fn mark(&mut self) -> Result<()> {
        let (eye, sheet) = (self.camera.eye(&self.streamer, self.extent), &self.map.sheet);
        let ahead = simd::D::from(simd::V::from(eye.forward));
        // A step farther each time by as much as a ray can go before it may meet the ground.
        let mut far = 0.0;
        let at = loop {
            let ray = ahead * far;
            let from = eye.place.right * ray.x() + eye.place.ahead * ray.y() + eye.place.up * (ray.z() + eye.position.z() + PLANET);
            let high = from.length();
            let [x, y] = sheet.under(from * (1.0 / high));
            let over = high - PLANET - self.streamer.surface(x, y)[0];
            if over < 0.05 { break [x, y] }
            far += 0.25 * over + 0.001 * far;
            if far > 2e4 { return options::bad("no ground in the middle of the view".into()) }
        };
        let (path, z) = (format!("{}/earth/shapes.txt", self.root), self.streamer.surface(at[0], at[1])[0]);
        std::fs::write(&path, shapes::marked(&std::fs::read_to_string(&path)?, sheet, at, z))?;
        self.notify(&format!("Marked the ground {far:.0} m ahead, {z:.1} m high, in earth/shapes.txt"));
        Ok(())
    }

    /// Builds the program again and becomes it, at the same pose. Returns only if that fails. The new program answers on `reply`.
    pub fn rebuild(&mut self, reply: Option<&UnixStream>) -> Result<String> {
        // The new program could not start without its shaders.
        for (program, does) in [("play.sh", "build"), ("target/orogen", "shaders")] {
            let done = Command::new(format!("{}/{program}", self.root)).arg(does).output()?;
            if !done.status.success() { return options::bad(String::from_utf8_lossy(&done.stderr).into()) }
        }
        self.restart(reply)
    }

    /// Becomes the program as it is now built, at the same pose. Returns only if that fails.
    pub fn restart(&self, reply: Option<&UnixStream>) -> Result<String> {
        if self.options.interactive() { self.settings.save() }
        let mut next = Command::new(format!("{}/target/orogen", self.root));
        next.args(self.options.again(self, reply.is_some()));
        // The client outlives this program as the input of the next.
        if let Some(client) = reply.and_then(|c| c.try_clone().ok()) { next.stdin(OwnedFd::from(client)); }
        Err(next.exec())
    }
}
