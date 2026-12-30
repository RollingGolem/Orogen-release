//! Orogen: fly or walk the Earth without people at 1:1 scale. Controls and arguments are in README.md.
#[path = "../assets/mod.rs"]
mod assets;
#[path = "../catalog/mod.rs"]
mod catalog;
#[path = "../earth/mod.rs"]
mod earth;
#[path = "../worldgen/mod.rs"]
mod worldgen;

mod app;
mod atlas;
mod cache;
mod camera;
mod canvas;
mod controls;
mod feedback;
mod font;
mod frame;
mod gpu;
mod options;
mod picture;
mod screens;
mod serve;
mod settings;
mod shaders;
mod sheet;
mod sound;
mod stream;
mod synoptic;
mod walk;
mod weather;

use assets::{models, store};
use frame::Frame;
use catalog::{file, layout, par, records::Variant, rng, species};
use options::{Options, Task};
use std::{env, ffi::c_int, fs, io::{Error, Result}, os::{fd::FromRawFd, unix::net::{UnixListener, UnixStream}}, path::Path, process::ExitCode, thread, time::Instant};
use stream::{blocks, stock, workers};
use worldgen::{map, world};

/// A hash of all under these paths that shapes what this program builds from them. It is another where a file is newer
/// than the program, which then builds something else from it than the next program will.
fn sources(root: &str, paths: &[&str]) -> u64 {
    let built = serve::modified(env::current_exe().unwrap_or_default());
    // What no model knows.
    let other = ["passes", "shared", "biome", "rock", "tint"].map(|name| Path::new("catalog").join(name).with_extension("rs"));
    let files = paths.iter().flat_map(|path| serve::files(Path::new(root).join(path)));
    files.filter(|f| serve::is(f, &["rs", "glb"]) && !other.iter().any(|o| f.ends_with(o))).fold(0, |hash, f| {
        let Ok(bytes) = file::Map::open(&f.to_string_lossy()) else { return hash };
        let (hash, saved) = (store::words(rng::mix(hash ^ bytes.len() as u64), &bytes), serve::modified(&f));
        if saved > built { rng::mix(hash ^ built) } else { hash }
    })
}

/// What cuts a mesh into clusters.
const SHAPING: [&str; 12] = [
    "assets/cluster.rs", "assets/cluster", "assets/clod.rs", "assets/clod", "assets/mesh.rs", "assets/packing.rs", "assets/seeds.rs", "assets/uv.rs", "assets/curve.rs", "assets/dice.rs", "assets/store.rs", "catalog",
];

/// The models that the present sources grow, built unless they are there.
fn grown(root: &str) -> Result<store::Store> {
    let folder = format!("{root}/target/orogen-cache/shapes");
    let hash = sources(root, &["assets", "catalog"]);
    if let Some(kept) = cache::read(root, "models", hash).and_then(|list| store::open(&folder, &cache::keys(&list))) { return Ok(kept) }
    let started = Instant::now();
    fs::create_dir_all(&folder)?;
    let shaping = sources(root, &SHAPING);
    let keys = models::build(root, &folder, shaping, shaping ^ sources(root, &["assets/views.rs"]))?;
    cache::write(root, "models", hash, &cache::listed(&keys), 2);
    cache::sweep(root, "shapes", "models");
    // Threads keep the memory that building took.
    stream::workers::malloc_trim(0);
    eprintln!("built models in {} ms", started.elapsed().as_millis());
    store::open(&folder, &keys).ok_or_else(|| Error::other(format!("{folder} does not hold the models just built")))
}

/// Fails if the Earth is not all there.
fn baked(root: &str) -> Result<()> {
    let lacking: Vec<_> = worldgen::earth::FILES.into_iter().filter(|name| !Path::new(root).join("source/earth").join(name).exists()).collect();
    if lacking.is_empty() { return Ok(()) }
    Err(Error::other(format!("source/earth/ lacks {}. ./share.py get brings it.", lacking.join(", "))))
}

fn play(root: &str, o: Options) -> Result<bool> {
    let server = (!o.serve.is_empty()).then(|| serve::listen(&o.serve)).transpose()?;
    let headless = !o.interactive();
    let _turn = (headless && o.serve.is_empty()).then(|| serve::turn(o.bench > 0.0)).transpose()?;
    // Of two that start at once both would find the same room.
    let starting = headless.then(|| serve::wait("/tmp/orogen-start.lock", true, "another engine to start")).transpose()?;
    let opened = app::now();
    let settings = if o.interactive() { settings::load() } else { settings::Settings { hud: false, ..Default::default() } };
    // What is edited from here on is newer than the shaders.
    let (stamp, size) = (shaders::stamp(root), o.first().size);
    // The shaders, the models and the Earth do not wait for each other.
    let (m, ground, kept) = thread::scope(|s| {
        let compiling = s.spawn(|| shaders::compile(root));
        let growing = s.spawn(|| grown(root));
        let reading = s.spawn(|| map::open(root).map(|m| (atlas::draw(&m), [m.climate.air(), m.climate.snows(), m.climate.colours(), m.seasons()], m)));
        gpu::window::open(size[0], size[1], o.interactive(), settings.fullscreen);
        if o.interactive() && !o.asked.iter().any(|word| word == "--size") { gpu::window::resolve(settings.rows) }
        let pack = compiling.join().unwrap()?;
        pipelines(root, pack.hash, |cache| gpu::open(root.as_bytes(), !o.uncapped && o.serve.is_empty(), &pack.bytes, cache, if headless { room(size) } else { 0 }));
        // Video memory holds what is drawn, so the maps' pictures need not stay, or be there along with the models.
        let (m, ground) = {
            let (whole, [air, snows, hues, seasons], m) = reading.join().unwrap()?;
            gpu::upload_maps(&air, &snows, &hues, m.land, m.waters, &seasons);
            gpu::upload_chart(&whole.picture, layout::MAP as u32, whole.places.as_flattened(), atlas::ACROSS as u32);
            (m, whole.ground)
        };
        Result::Ok((m, ground, growing.join().unwrap()?))
    })?;
    // Their files stay for the pictures that only snow calls for.
    let models = kept.models();
    let (variants, extents) = (stock::load(&models), blocks::extents(&models));
    drop(starting);
    let (past, queue) = (synoptic::climatology(), workers::queue());
    let saved = thread::scope(|s| {
        for _ in 0..par::width().saturating_sub(2).max(1) { s.spawn(|| queue.serve(&m, &ground, &past, &extents, &models)); }
        let saved = fly(root, o, &m, &ground, &past, variants, &extents, &queue, settings, server, stamp, opened);
        queue.close();
        saved
    });
    Ok(saved)
}

/// Bytes of video memory that a window of this size comes to need.
fn room(size: [u32; 2]) -> u64 { 6_700_000_000 + 212 * size[0] as u64 * size[1] as u64 }

/// On an edit the driver can reuse all the unchanged passes. Start afresh once old passes take up too much room.
fn pipelines(root: &str, hash: u64, build: impl FnOnce(&[u8])) {
    let exact = cache::read(root, "pipelines", hash);
    let fresh = exact.is_none();
    let seed = exact.or_else(|| cache::latest(root, "pipelines", 48 << 20)).unwrap_or_default();
    build(&seed);
    let size = gpu::pipelines(&mut []);
    if size > 0 && (fresh || size != seed.len()) {
        let mut grown = vec![0; size];
        let kept = gpu::pipelines(&mut grown);
        if kept > 0 { cache::write(root, "pipelines", hash, &grown[..kept], 4) }
    }
}

/// Runs the game until it is left. False if a picture was not saved.
#[allow(clippy::too_many_arguments)]
fn fly(root: &str, options: Options, map: &map::Map, ground: &[i16], past: &synoptic::Climatology, variants: Vec<Variant>, extents: &blocks::Extents, queue: &workers::Queue, settings: settings::Settings, server: Option<UnixListener>, shader_stamp: u64, opened: u64) -> bool {
    let (o, first, now) = (&options, options.first(), app::now());
    let mut start = first.start;
    if start.fov == camera::FOV { start.fov = settings.fov }
    let at = map.sheet.place(start.latitude, start.longitude);
    let streamer = stream::new(queue, map, extents, variants, at[0], at[1]);
    let mut a = app::App {
        root: root.into(), sound: None, awake: true, map, ground, camera: camera::spawn(&map.sheet, &streamer, &start), streamer, controls: Default::default(), settings,
        weather: weather::begin(first.weather, first.wind, past),
        font: Default::default(), notice: String::new(), noticed: 0, feedback: Default::default(), speed: 0.0, light: first.light, film: first.film, hours: 0.0, animation: 0.0,
        bench: frame::Benchmark { seconds: o.bench, ..Default::default() }, ease: 1.0, took: 0.0, settled: 0, landing: 0.0, extent: first.size, opened, last: now, titled: now,
        frames: 0, title: String::new(), server, shot: None, unsaved: String::new(), filmed: [0.0; 4], commanded: now, watch: o.watch, watched: 0,
        shader_stamp, stale: false, baked: serve::baked(root), shaped: serve::shaped(root), growing: 0, program: serve::modified(env::current_exe().unwrap_or_default()), quit: false, left: false, options,
    };
    a.set_hours(a.options.first().hours());
    if a.options.reply { serve::say(unsafe { UnixStream::from_raw_fd(0) }, &format!("OK rebuilt, and running again after {} ms", (app::now() - opened) / 1_000_000)) }
    if a.options.interactive() { match sound::open(root) { Ok(s) => a.sound = Some(s), Err(e) => eprintln!("the world is silent: {e}") } }
    if a.options.open_map { a.show(controls::Screen::Map) }
    let (mut events, mut wait) = ([Default::default(); 256], 0);
    loop {
        let count = gpu::window::poll(&mut events, wait);
        a.events(&events[..count]);
        wait = match a.frame() { Frame::Drawn => 0, Frame::Skipped => 5, Frame::Last => break };
    }
    if a.options.interactive() { a.settings.save() }
    a.unsaved.is_empty()
}

unsafe extern "C" { fn _exit(status: c_int) -> !; }

/// True if all came out as it should.
fn run(root: &str, o: Options) -> Result<bool> {
    if matches!(o.task, Task::Play | Task::WorldHash) { baked(root)? }
    let started = Instant::now();
    match o.task {
        // The driver may still be compiling, which its own exit handlers do not survive.
        Task::Play => { let saved = play(root, o)?; unsafe { _exit(!saved as c_int) } }
        Task::Control => return serve::send(&o.serve, &o.words),
        Task::WorldHash => {
            let m = map::open(root)?;
            eprintln!("the Earth read in {} ms", started.elapsed().as_millis());
            let started = Instant::now();
            println!("{:016x}", world::worldhash(&m));
            eprintln!("{} chains of {} tiles in {} ms", world::PROBES.len(), layout::MAX_LEVEL + 1, started.elapsed().as_millis());
        }
        Task::ModelHash => println!("{:016x}", grown(root)?.hash()),
        Task::Sheet => {
            let mut variants: Vec<_> = o.words[1..].iter().map(|word| {
                word.parse().ok().filter(|v| *v < species::VARIANTS).map_or_else(|| options::bad(format!("{word}: no variant from 0 to {}", species::VARIANTS - 1)), Ok)
            }).collect::<Result<_>>()?;
            if variants.is_empty() { variants.push(3) }
            sheet::draw(&grown(root)?.models(), &o.words[0], &variants)?;
        }
        Task::Shaders => println!("{:016x}", shaders::compile(root)?.hash),
        Task::Bake => earth::bake(root, &o.words)?,
    }
    Ok(true)
}

fn main() -> ExitCode {
    let own = env::current_exe().unwrap_or_default();
    let above = own.ancestors().find(|folder| folder.join("engine/shaders").exists()).unwrap_or(Path::new("."));
    let root = env::var("OROGEN_ROOT").unwrap_or_else(|_| above.to_string_lossy().into());
    let (error, status) = match options::parse(&root, &env::args().skip(1).collect::<Vec<_>>()).map(|o| run(&root, o)) {
        Ok(Ok(whole)) => return ExitCode::from(!whole as u8),
        Ok(Err(e)) => (e, 1),
        Err(e) => (e, 2),
    };
    eprintln!("{error}");
    ExitCode::from(status)
}
