//! What the command line asks for.
use crate::{app::App, camera::{DEGREE, FOV, Start}, catalog::{math::m64, passes}, screens::fixed, weather::{MODES, Mode}};
use std::io::{Error, Result};

/// Structs with the defaults of some fields beside them.
macro_rules! defaults {
    ($($(#[$note:meta])* $Name:ident $(<$a:lifetime>)? { $($(#[$doc:meta])* $field:ident: $T:ty $(= $value:expr)?,)* })+) => {$(
        $(#[$note])* pub struct $Name $(<$a>)? { $($(#[$doc])* pub $field: $T),* }
        impl $(<$a>)? Default for $Name $(<$a>)? { fn default() -> Self { Self { $($field: defaults!($($value)?)),* } } }
    )+};
    () => { Default::default() };
    ($value:expr) => { $value };
}
pub(crate) use defaults;

#[derive(Default)]
pub enum Task { #[default] Play, WorldHash, ModelHash, Shaders, Sheet, Control, Bake }

defaults! {
    /// What a command can ask of a view.
    #[derive(Clone, Copy)]
    Pose {
        /// Over the south rim of the Grand Canyon, looking across it.
        start: Start = Start {
            latitude: 36.0617, longitude: -112.1077, height: 250.0, altitude: None, bearing: -14.0 * DEGREE, pitch: -13.0 * DEGREE, roll: 0.0, fov: FOV, stroll: 0.0,
        },
        /// The day of the year from 1, by default 1 June, and the hour of the sun there.
        day: f64 = 152.0,
        hour: f64 = 15.0,
        weather: Mode = Mode::Fronts,
        /// Metres a second to the east and north, or what the weather brings.
        wind: Option<[f32; 2]>,
        /// The window size to ask for, which the compositor may change.
        size: [u32; 2] = [1920, 1080],
        film: Film,
        /// How surfaces take their light: a gather and flags of `passes::RAYS_*`.
        light: u32 = passes::LIGHT_FULL,
    }

    /// How a picture is developed.
    #[derive(Clone, Copy)]
    Film {
        /// The left, top, width and height in pixels of what is kept of the frame, or zeros for all.
        cut: [f64; 4],
        /// Stops on top of what the meter gives, how much of its falloff the lens shows, 1 for a bare one, and the saturation.
        develop: [f64; 3] = [0.0, 0.08, 1.0],
        /// Spread of the exposure from grain to grain, in stops.
        grain: f64,
        /// Slope, offset and power of red, green and blue as the screen shows them, and one over the white that they near, 0 for none.
        grade: [f64; 12] = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
    }

    Options {
        task: Task,
        /// What was asked for at the start, and in which words. A new build that takes over begins from the view of the old one instead.
        pose: Pose,
        asked: Vec<String>,
        resumed: Option<Pose>,
        open_map: bool,
        uncapped: bool,
        /// Where a single picture goes.
        shot: String,
        /// Seconds to benchmark for.
        bench: f64,
        /// Listens for commands on this Unix socket.
        serve: String,
        /// Reloads shaders whose files change.
        watch: bool,
        /// The command to send to the program that listens on `serve`, or the arguments of a sheet.
        words: Vec<String>,
        /// A client waits at the program's input for it to have started.
        reply: bool,
    }
}

/// A complaint about the arguments.
pub fn bad<T>(reason: String) -> Result<T> { Err(Error::other(reason)) }

/// So many numbers parted by commas.
pub fn list<const N: usize>(value: &str) -> Result<[f64; N]> {
    let numbers = value.split(',').map(|word| word.trim().parse().ok()).collect::<Option<Vec<f64>>>();
    numbers.and_then(|v| v.try_into().ok()).map_or_else(|| bad(format!("{value}: expected {N} numbers")), Ok)
}

/// What goes by a name in a list.
fn named<T: Copy>(kind: &str, list: &[(&str, T)], name: &str) -> Result<T> {
    list.iter().find(|l| l.0 == name).map_or_else(|| bad(format!("unknown {kind} {name}")), |l| Ok(l.1))
}

impl Pose {
    /// Hours of the year by the sun over it.
    pub fn hours(&self) -> f64 { 24.0 * (self.day - 1.0) + self.hour }

    /// Reads one argument of a pose and its value. False for any other.
    pub fn read(&mut self, name: &str, value: &str) -> Result<bool> {
        let (start, film) = (&mut self.start, &mut self.film);
        match name {
            "--pos" => {
                [start.latitude, start.longitude, start.height] = list(value)?;
                if start.latitude.abs() > 90.0 { return bad(format!("{value}: no such latitude")) }
            }
            "--alt" => start.altitude = Some(list::<1>(value)?[0]),
            "--look" => [start.bearing, start.pitch] = list(value)?.map(f64::to_radians),
            "--fov" => [start.fov] = list(value)?.map(f64::to_radians),
            "--roll" => [start.roll] = list(value)?.map(f64::to_radians),
            "--walk" => [start.stroll] = list(value)?,
            "--cut" => film.cut = list(value)?,
            "--develop" => film.develop = list(value)?,
            "--grain" => [film.grain] = list(value)?,
            "--grade" => film.grade = list(value)?,
            "--day" => [self.day] = list(value)?,
            "--hour" => [self.hour] = list(value)?,
            "--weather" => self.weather = named("weather", &MODES, value)?,
            "--light" => self.light = named("light", &passes::LIGHTS, value)?,
            "--wind" => {
                // Where it comes from by the compass, and its strength.
                let [from, strength] = list(value)?;
                let (sin, cos) = m64::sin_cos(from * DEGREE);
                self.wind = Some([(-strength * sin) as f32, (-strength * cos) as f32]);
            }
            "--size" => {
                self.size = list(value)?.map(|v| v as u32);
                if self.size.contains(&0) { return bad("empty size".into()) }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// `root` is where the program lies. Each copy of it has a server of its own.
pub fn parse(root: &str, words: &[String]) -> Result<Options> {
    use Task::*;
    let usual = || format!("{root}/target/orogen.sock");
    let (mut o, mut serves) = (Options::default(), false);
    let mut words = words.iter().peekable();
    while let Some(name) = words.next() {
        let mut value = || words.next().map_or_else(|| bad(format!("{name} is unknown or needs a value")), Ok);
        match name.as_str() {
            "ctl" => {
                let named = words.next_if(|w| *w == "--sock").and_then(|_| words.next());
                return Ok(Options { task: Control, serve: named.cloned().unwrap_or_else(usual), words: words.cloned().collect(), ..o });
            }
            "sheet" => return Ok(Options { task: Sheet, words: [value()?].into_iter().chain(words).cloned().collect(), ..o }),
            "bake" => return Ok(Options { task: Bake, words: words.cloned().collect(), ..o }),
            "worldhash" => o.task = WorldHash,
            "modelhash" => o.task = ModelHash,
            "shaders" => o.task = Shaders,
            "--map" => o.open_map = true,
            "--uncapped" => o.uncapped = true,
            "--watch" => o.watch = true,
            "--reply" => o.reply = true,
            "--serve" => (serves, o.serve) = (true, words.next_if(|w| !w.starts_with('-')).cloned().unwrap_or_default()),
            "--shot" => o.shot = value()?.clone(),
            "--bench" => ([o.bench], o.uncapped) = (list(value()?)?, true),
            "--resume" => o.resumed = Some(Pose { film: o.pose.film, ..Default::default() }),
            _ => {
                let value = value()?;
                if !o.resumed.as_mut().unwrap_or(&mut o.pose).read(name, value)? { return bad(format!("unknown argument {name}")) }
                if o.resumed.is_none() { o.asked.extend([name.clone(), value.clone()]) }
            }
        }
    }
    if serves && o.serve.is_empty() { o.serve = usual() }
    Ok(o)
}

/// The arguments that reproduce the present view, parted by spaces.
pub fn view(a: &App) -> String {
    let (c, hours) = (&a.camera, a.local_hours());
    // A tenth of a millimetre.
    let [north, east] = [c.place.latitude(), c.place.longitude()].map(|angle| fixed(angle, 9));
    let height = fixed(if c.on_foot { 0.0 } else { c.above(&a.streamer) }, 3);
    let [bearing, pitch, fov, roll] = [(c.bearing() / DEGREE).rem_euclid(360.0), c.pitch / DEGREE, c.fov / DEGREE, c.roll / DEGREE].map(|angle| fixed(angle, 6));
    let (day, hour, [width, tall]) = (fixed((hours / 24.0).floor() + 1.0, 0), fixed(hours.rem_euclid(24.0), 5), a.extent);
    let light = passes::LIGHTS.iter().find(|l| l.1 == a.light).map_or("raster", |l| l.0);
    let wind = a.weather.steady.map_or(String::new(), |wind| {
        let [e, n] = wind.map(f64::from);
        format!(" --wind {},{}", fixed((m64::atan2(-e, -n) / DEGREE).rem_euclid(360.0), 4), fixed(m64::hypot(e, n), 4))
    });
    format!("--pos {north},{east},{height} --look {bearing},{pitch} --fov {fov} --roll {roll} --day {day} --hour {hour} --weather {}{wind} --light {light} \
        --size {width},{tall}", a.weather.mode.name())
}

impl Options {
    /// A person holds the controls.
    pub fn interactive(&self) -> bool { self.shot.is_empty() && self.serve.is_empty() && self.bench == 0.0 }

    /// The view to begin with.
    pub fn first(&self) -> &Pose { self.resumed.as_ref().unwrap_or(&self.pose) }

    /// The arguments with which a new build of the program takes over.
    pub fn again(&self, a: &App, reply: bool) -> Vec<String> {
        let mut line = format!("--resume {}", view(a));
        for (name, on) in [("uncapped", self.uncapped), ("watch", a.watch), ("reply", reply)] { if on { line += &format!(" --{name}") } }
        let serve = if self.serve.is_empty() { vec![] } else { vec!["--serve", &self.serve] };
        self.asked.iter().map(|word| &**word).chain(line.split(' ')).chain(serve).map(String::from).collect()
    }
}
