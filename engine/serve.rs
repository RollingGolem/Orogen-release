//! The scene server (`--serve`) on a Unix socket, and its client (`ctl`).
use crate::{app::{App, now}, controls::*, frame::{Benchmark, SETTLE}, gpu, options::{self, bad, list}, shaders, worldgen::earth::FILES};
use std::os::unix::{fs::{FileTypeExt, MetadataExt}, net::{UnixListener, UnixStream}, process::CommandExt};
use std::{env, fs::{self, File}, io::{BufRead, BufReader, Error, Read, Result, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, thread, time::Duration};

/// When a film turns its camera, for how long, and to what bearing, pitch and field of view in degrees. It turns the shorter way.
#[derive(Clone, Copy)]
pub struct Pan { pub begins: f64, pub lasts: f64, pub bearing: f64, pub pitch: f64, pub fov: f64 }

/// A picture or benchmark that a client waits for.
pub struct Shot {
    /// Where the picture goes, if anywhere, and what lies behind its pixels: for each, metres along the view as an f32, 0 in the sky, and
    /// the visibility id as a u32.
    pub path: String,
    pub behind: String,
    /// The size that the window must reach first, or zero.
    pub size: [u32; 2],
    pub client: UnixStream,
    /// Frames a second of its own time that a film takes, and whether it keeps them all, in a folder.
    pub rate: f64,
    pub reel: bool,
    pub pan: Option<Pan>,
    /// Each frame's latitude and longitude in degrees, metres above the sea, bearing, pitch and field of view in degrees, and hour of
    /// the sun there on the pose's day, which runs on past 24.
    pub track: Vec<[f64; 7]>,
    /// Frames that a film runs before it keeps any.
    pub lead: usize,
    /// Keeps one frame in this many after that.
    pub every: usize,
    /// Frames that a picture lets the film and the light gather once all has streamed.
    pub settle: u32,
}

/// Clients that come before the program is ready wait for it.
pub fn listen(path: &str) -> Result<UnixListener> {
    if UnixStream::connect(path).is_ok() { return bad(format!("a server already answers on {path}")) }
    if fs::symlink_metadata(path).is_ok_and(|about| about.file_type().is_socket()) { fs::remove_file(path)? }
    let bound = UnixListener::bind(path).and_then(|l| l.set_nonblocking(true).map(|_| l));
    bound.map_err(|e| Error::other(format!("cannot listen on {path}: {e}")))
}

/// Parts the words of a command, the first of which is the client's folder.
const BREAK: char = '\x1f';

/// Answers a client and lets it go.
pub fn say(mut client: UnixStream, text: &str) { let _ = writeln!(client, "{text}"); }

/// Holds a lock file until it is dropped, alone or among others who share it. Tells what it waits for.
pub fn wait(path: &str, alone: bool, what: &str) -> Result<File> {
    let file = File::create(path)?;
    if (if alone { file.try_lock() } else { file.try_lock_shared() }).is_err() {
        eprintln!("waiting for {what}");
        if alone { file.lock()? } else { file.lock_shared()? }
    }
    Ok(file)
}

/// A turn on the GPU, which all copies of the program share. Whoever measures has it alone.
pub fn turn(alone: bool) -> Result<File> { wait("/tmp/orogen-gpu.lock", alone, if alone { "a turn alone on the GPU" } else { "another engine to end its benchmark" }) }

/// Sends one command to a server and prints its answer. True if it succeeded. Who asks for a view need not start one first.
pub fn send(path: &str, words: &[String]) -> Result<bool> {
    let views = words.first().is_some_and(|w| ["shot", "film", "pose", "forecast"].contains(&&**w));
    let _turn = words.first().is_some_and(|w| w == "shot" || w == "film").then(|| turn(words[0] == "shot" && words.iter().any(|w| w == "--bench"))).transpose()?;
    let line = [&*env::current_dir()?.to_string_lossy()].into_iter().chain(words.iter().map(|w| &**w)).collect::<Vec<_>>().join(&BREAK.to_string());
    loop {
        let mut server = if views { reach(path)? } else {
            UnixStream::connect(path).map_err(|_| Error::other(format!("nothing answers on {path}")))?
        };
        let mut answer = String::new();
        let _ = writeln!(server, "{line}").and_then(|_| server.read_to_string(&mut answer));
        // The program became its new build, which has yet to do what else was asked.
        if answer.starts_with("OK rebuilt") && words.iter().any(|w| w == "--auto") { continue }
        if answer.is_empty() { return bad(format!("the server on {path} ended without an answer{}", last_words(path))) }
        println!("{}", answer.trim());
        return Ok(answer.starts_with("OK"))
    }
}

/// Where a server that `ctl` starts writes what it has to say.
fn log(path: &str) -> PathBuf { Path::new(path).with_extension("log") }
fn last_words(path: &str) -> String { fs::read_to_string(log(path)).map_or(String::new(), |said| format!(". {}:\n{}", log(path).display(), said.trim())) }

/// Connects to the server on a socket, which is started if there is none.
fn reach(path: &str) -> Result<UnixStream> {
    let _alone = wait(&format!("{path}.lock"), true, "another client to start the server")?;
    if let Ok(server) = UnixStream::connect(path) { return Ok(server) }
    let said = File::create(log(path))?;
    let mut server = Command::new(env::current_exe()?);
    server.args(["--serve", path]).stdin(Stdio::null()).stdout(said.try_clone()?).stderr(said).process_group(0);
    let mut server = server.spawn()?;
    loop {
        if let Ok(server) = UnixStream::connect(path) { return Ok(server) }
        if server.try_wait()?.is_some() { return bad(format!("no server came up{}", last_words(path))) }
        thread::sleep(Duration::from_millis(10));
    }
}

/// The keys that a client can name.
const KEYS: [(&str, u32); 23] = [
    ("w", W), ("a", A), ("s", S), ("d", D), ("f", F), ("g", G), ("l", L), ("m", M), ("v", V), ("f1", F1), ("f2", F2), ("f3", F3), ("f5", F5), ("f10", F10), ("f11", F11), ("enter", ENTER),
    ("backspace", BACKSPACE), ("left", LEFT), ("right", RIGHT), ("space", SPACE), ("shift", SHIFT), ("ctrl", CTRL), ("escape", ESCAPE),
];

impl App<'_> {
    /// Acts on a queued command, if a client has connected. True if it asks the program to quit.
    pub fn obey(&mut self) -> bool {
        let Some((client, _)) = self.server.as_ref().and_then(|s| s.accept().ok()) else { return false };
        let mut line = String::new();
        let _ = BufReader::new(&client).read_line(&mut line);
        let (folder, words) = line.trim_end_matches('\n').split_once(BREAK).unwrap_or_default();
        let done = self.command(&words.split(BREAK).collect::<Vec<_>>(), Path::new(folder), &client);
        self.commanded = now();
        let answer = match done {
            Ok(None) => return false,
            Ok(Some(text)) => format!("OK {text}"),
            Err(e) => format!("ERR {e}"),
        };
        say(client, &answer);
        answer == "OK bye"
    }

    /// Does what a client in a folder asks. A shot is answered once it is taken.
    fn command(&mut self, words: &[&str], folder: &Path, client: &UnixStream) -> Result<Option<String>> {
        let Some((&name, rest)) = words.split_first() else { return bad("empty command".into()) };
        let value = rest.first().copied().unwrap_or("");
        let answer = match name {
            "shot" | "film" | "pose" => return self.expose(name, rest, folder, client),
            "reload" => self.reload(Some(client))?,
            "tap" | "press" | "release" => {
                let Some(&(_, key)) = KEYS.iter().find(|k| k.0 == value) else { return bad(format!("unknown key {value}")) };
                if name != "release" { self.key(key, 1, 0) }
                if name != "press" { self.key(key, 0, 0) }
                "sent".into()
            }
            "type" => {
                if self.controls.screen != Screen::Feedback { return bad("no report is open".into()) }
                self.feedback.insert(&rest.join(" "));
                "typed".into()
            }
            "point" | "click" | "drag" => {
                let [x, y, to @ ..] = if name == "drag" { list(value)? } else { list(value).map(|[x, y]| [x, y, x, y])? };
                self.point([x, y]);
                if name != "point" {
                    self.left_button(true);
                    if name == "drag" { self.point(to) }
                    self.left_button(false);
                }
                "sent".into()
            }
            "scroll" => {
                self.scroll(list::<1>(value)?[0]);
                "sent".into()
            }
            "forecast" => self.weather.forecast(self.map, self.ground, self.camera.at, self.streamer.ground(self.camera.at[0], self.camera.at[1]), self.hours),
            "status" => self.title.clone(),
            "quit" => "bye".into(),
            _ => return bad(format!("unknown command {name}")),
        };
        Ok(Some(answer))
    }

    /// Takes a pose, and begins a picture, a benchmark or a film from it.
    fn expose(&mut self, name: &str, words: &[&str], folder: &Path, client: &UnixStream) -> Result<Option<String>> {
        // A new place comes with the sky and the light that the server was started with, and any other view keeps those of the moment.
        let moved = words.iter().any(|word| ["--pos", "--alt", "--look", "--fov", "--roll", "--walk", "--track"].contains(word));
        let (hours, mut p) = (self.local_hours(), options::Pose { size: [0; 2], ..self.options.pose });
        if !moved { (p.day, p.hour, p.weather, p.wind, p.light) = ((hours / 24.0).floor() + 1.0, hours.rem_euclid(24.0), self.weather.mode, self.weather.steady, self.light) }
        let reel = name == "film";
        let mut shot = Shot { path: String::new(), behind: String::new(), size: [0; 2], client: client.try_clone()?, rate: 120.0, reel, pan: None, track: vec![], lead: 0, every: 1, settle: SETTLE };
        let (mut bench, mut flight, mut auto) = (if reel { 5.0 } else { 0.0 }, 0.0, false);
        let mut words = words.iter();
        while let Some(&name) = words.next() {
            if name == "--auto" {
                auto = true;
                continue;
            }
            if !name.starts_with("--") {
                shot.path = folder.join(name).to_string_lossy().into();
                continue;
            }
            let Some(&value) = words.next() else { return bad(format!("{name} needs a value")) };
            let one = || Ok::<_, std::io::Error>(list::<1>(value)?[0]);
            match name {
                "--bench" => bench = one()?,
                "--rate" => shot.rate = one()?.clamp(1.0, 10_000.0),
                "--pan" => {
                    let [begins, lasts, bearing, pitch, fov] = list(value)?;
                    shot.pan = Some(Pan { begins, lasts: lasts.max(1e-3), bearing, pitch, fov });
                }
                "--lead" => shot.lead = one()? as usize,
                "--every" => shot.every = one()?.max(1.0) as usize,
                "--settle" => shot.settle = one()?.max(1.0) as u32,
                "--behind" => shot.behind = folder.join(value).to_string_lossy().into(),
                "--track" => {
                    shot.track = fs::read_to_string(folder.join(value))?.trim().lines().map(list).collect::<Result<_>>()?;
                    let Some(first) = shot.track.first() else { return bad(format!("{value} is empty")) };
                    (p.start.latitude, p.start.longitude, p.start.height) = (first[0], first[1], 100.0);
                }
                "--fly" => flight = one()?,
                _ => if !p.read(name, value)? { return bad(format!("unknown option {name}")) },
            }
        }
        if name != "pose" && shot.path.is_empty() && (reel || bench <= 0.0) { return bad(format!("a {name} needs a path")) }
        if !shot.track.is_empty() { bench = (shot.track.len() as f64 + 0.5) / shot.rate }
        bench += shot.lead as f64 / shot.rate;
        if auto { self.reload(Some(client))?; }
        if moved { self.place(&p.start) }
        self.set_hours(p.hours());
        self.light = p.light;
        self.film = p.film;
        // The clouds go back to where they belong at that time, so that a pose always gives the same picture.
        self.weather.steady = p.wind;
        self.weather.arrive(p.weather);
        gpu::invalidate();
        if name == "pose" {
            if p.size[0] != 0 { gpu::window::resize(p.size[0], p.size[1]) }
            return Ok(Some("pose updated".into()));
        }
        shot.size = p.size;
        self.bench = Benchmark { seconds: bench, flight, ..Default::default() };
        self.settled = 0;
        self.filmed = [self.camera.bearing(), self.camera.pitch, self.camera.fov, 24.0 * (p.day - 1.0)];
        self.shot = Some(shot);
        Ok(None)
    }

    /// Reloads what has changed: the shaders and the shapes of the ground in place, and the program or the Earth by becoming its new build, which then answers `client`.
    pub fn reload(&mut self, client: Option<&UnixStream>) -> Result<String> {
        if newest(&self.root) > self.program { return self.rebuild(client) }
        if edited(&self.root) { bake(&self.root)? }
        if baked(&self.root) > self.baked { return self.restart(client) }
        let mut came = Vec::new();
        if shaped(&self.root) != self.shaped { came.push(self.reshape()?) }
        if self.stale || shaders::stamp(&self.root) != self.shader_stamp { came.push(self.reload_shaders()?) }
        Ok(if came.is_empty() { "up to date".into() } else { came.join(", ") })
    }
}

/// When a file was last written in nanoseconds, or zero.
pub fn modified(path: impl AsRef<Path>) -> u64 { fs::metadata(path).map_or(0, |m| (m.mtime() * 1_000_000_000 + m.mtime_nsec()) as u64) }

/// When the Earth was last baked, and whether what people know better has changed since.
pub fn baked(root: &str) -> u64 { FILES.iter().map(|name| modified(format!("{root}/source/earth/{name}"))).max().unwrap_or(0) }
pub fn edited(root: &str) -> bool { modified(format!("{root}/earth/edits.txt")) > modified(format!("{root}/source/earth/tree")) }
/// When the list of shapes was last saved.
pub fn shaped(root: &str) -> u64 { modified(format!("{root}/earth/shapes.txt")) }
/// Lets an edit show. The ground is there when this returns, and the streams follow by themselves.
pub fn bake(root: &str) -> Result<()> {
    let log = format!("{root}/target/bake.log");
    // An older bake that this one takes over from may still tell something.
    fs::write(&log, "")?;
    let mut baking = Command::new("nice");
    baking.args(["-n", "5", &format!("{root}/target/orogen"), "bake"]).stdin(Stdio::null()).stdout(Stdio::null()).process_group(0);
    baking.stderr(File::options().append(true).open(&log)?);
    let mut baking = baking.spawn()?;
    while edited(root) {
        if baking.try_wait()?.is_some() && edited(root) { return bad(fs::read_to_string(log)?) }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// All files under a path in the order of their names, or the path itself if it is a file.
pub fn files(path: PathBuf) -> Vec<PathBuf> {
    let Ok(folder) = fs::read_dir(&path) else { return vec![path] };
    let mut inside: Vec<_> = folder.flatten().map(|entry| entry.path()).collect();
    inside.sort();
    inside.into_iter().flat_map(files).collect()
}

/// Whether a file has one of these extensions.
pub fn is(path: &Path, extensions: &[&str]) -> bool { path.extension().is_some_and(|e| extensions.iter().any(|x| e == *x)) }

/// When a source of the program was last edited.
fn newest(root: &str) -> u64 {
    let sources = ["Cargo.toml", ".cargo", "catalog", "worldgen", "earth", "assets", "engine"].into_iter().flat_map(|part| files(Path::new(root).join(part)));
    sources.filter(|f| is(f, &["rs", "c", "h", "glb", "bc", "bin", "toml"])).map(modified).max().unwrap_or(0)
}
