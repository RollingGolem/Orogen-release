//! Bakes the Earth. From what satellites measured (`measured`), what books tell (`books/`) and what people know better (`edits.txt`) it finds what the engine reads: the
//! waters with their banks and beds and all streams (`tree`), and maps of the whole Earth (`maps`). `orogen bake` does what is due and nothing else.
pub mod banks;
pub mod channels;
pub mod climate;
pub mod edits;
pub mod flats;
pub mod grid;
pub mod ground;
pub mod hues;
pub mod lakes;
pub mod lines;
pub mod plains;
pub mod ponds;
pub mod rocks;
pub mod sights;
pub mod stands;
pub mod store;
pub mod streams;
pub mod sums;
pub mod water;
pub mod waters;
pub mod weirs;

use crate::catalog::{file::{bytes, typed}, layout::MAP, par, rng, shelf::{self, Shelf, Writer}, squeeze};
use crate::worldgen::{earth::{self as read, finer::Finer, layers::{self, STANDING, STANDS, TABLES}, wet}, tile::{self, Id}};
use edits::Edit;
use plains::Counts;
use ground::{Earth, GRID, LAKE, LAND, N, RIVER, SEA, Window, beside, key};
use std::collections::{BTreeSet, HashMap};
use sums::Sums;
use std::io::{Error, Result};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Records of `tree` that only the bake reads: what the last one went by, where the rule of flats has laid some, and the mark of the `sums` that go
/// with the streams, with the patches whose ground has changed since.
const NOTES: u64 = 1;
const PANS: u64 = 2;
const STALE: u64 = 4;

/// Held while files are written that count only together.
static TOGETHER: Mutex<()> = Mutex::new(());

/// What makes each step what it is, besides the steps before it: its programs, and the verbs of the edits that it reads.
struct Step { name: &'static str, code: &'static [&'static str], verbs: &'static [&'static str] }
macro_rules! step { ($name:literal, [$($file:literal),*], $verbs:expr) => { Step { name: $name, code: &[$(include_str!($file)),*], verbs: &$verbs } } }
const GROUND: Step = step!("ground", ["lakes.rs", "channels.rs", "weirs.rs", "ponds.rs", "flats.rs", "banks.rs", "stands.rs", "grid.rs", "../worldgen/earth/wet.rs"], []);
const AIR: Step = step!("air", ["climate.rs", "rocks.rs", "hues.rs"], ["rain", "woods", "open", "erupts", "awake", "rock", "rocks"]);
const STREAMS: Step = step!("streams", ["water.rs", "lines.rs", "streams.rs", "sums.rs"], ["below"]);
const FLOODS: Step = step!("floods", ["plains.rs", "waters.rs"], []);

fn hashed(from: u64, bytes: &[u8]) -> u64 {
    bytes.chunks(8).fold(from, |h, b| { let mut w = [0; 8]; w[..b.len()].copy_from_slice(b); rng::mix(h ^ u64::from_le_bytes(w)) })
}
impl Step {
    fn hash(&self, before: u64, edits: &[Edit]) -> u64 {
        let code = self.code.iter().fold(before, |h, c| hashed(h, c.as_bytes()));
        edits.iter().filter(|e| self.verbs.contains(&&*e.verb)).fold(code, |h, e| hashed(h, e.line().as_bytes()))
    }
}

/// What the last bake went by: a hash for each step, and the lines of the edits.
#[derive(Default)]
struct Notes { steps: HashMap<String, u64>, edits: String }
impl Notes {
    fn read(e: &Earth) -> Notes {
        let text = e.layers.tree.and_then(|t| t.get(NOTES)).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        let (steps, edits) = text.split_once("\n\n").unwrap_or_default();
        let step = |l: &str| { let (name, hash) = l.split_once(' ')?; Some((name.into(), u64::from_str_radix(hash, 16).ok()?)) };
        Notes { steps: steps.lines().filter_map(step).collect(), edits: edits.into() }
    }
    fn write(&self, w: &mut Writer) -> Result<()> {
        let steps: Vec<_> = self.steps.iter().map(|(name, hash)| format!("{name} {hash:016x}")).collect();
        w.add(NOTES, (steps.join("\n") + "\n\n" + &self.edits).as_bytes())
    }
}

/// Keeps the notes in `tree`.
fn noted(e: &Earth, notes: &Notes) -> Result<()> { let mut w = Writer::more(&path(&e.root, "tree"))?; notes.write(&mut w)?; w.done() }

fn path(root: &str, name: &str) -> String { format!("{root}/source/earth/{name}") }

/// Does what is due, or the steps that are named, or `all`. With `at` and a latitude and longitude only the rules about there, which tries a change to one. With `sight` it
/// fetches the ground of places of `sights.txt`.
pub fn bake(root: &str, words: &[String]) -> Result<()> {
    let _alone = crate::serve::wait(&format!("{root}/target/bake.lock"), true, "another bake")?;
    let began = Instant::now();
    let say = |what: &str| eprintln!("{:6.1} s  {what}", began.elapsed().as_secs_f64());
    let mut e = Earth::open(root)?;
    if let [sight, names @ ..] = words && sight == "sight" {
        let (mark, mut stale) = stale(&e);
        for name in names { stale.extend(sights::import(&e, name)?) }
        let mut w = Writer::more(&path(root, "tree"))?;
        owed(&mut w, mark, stale)?;
        return w.done()
    }
    let list = format!("{root}/earth/edits.txt");
    let (listed, text) = (crate::serve::modified(&list), std::fs::read_to_string(&list)?);
    let edits = edits::parsed(&text);
    let mut notes = Notes::read(&e);
    if let [at, place @ ..] = words && at == "at" {
        let [y, x] = place.iter().filter_map(|w| w.parse().ok()).collect::<Vec<f64>>().try_into().map_err(|_| Error::other("bake at LATITUDE LONGITUDE"))?;
        let [x, y] = e.cell(y, x);
        let due: Vec<usize> = about(&e.keys(), [x, y, x, y], ABOUT).collect();
        return ground(&mut e, &edits, &due, &mut notes, &say);
    }
    // A new edit does not wait for what older ones are still owed: it begins anew at once, and that stays due.
    let mut next = Command::new(format!("{root}/target/orogen"));
    if words.is_empty() { std::thread::spawn(move || {
        while crate::serve::modified(&list) == listed { std::thread::sleep(Duration::from_millis(50)) }
        let _whole = TOGETHER.lock();
        next.arg("bake").exec()
    }); }
    let asked = |s: &Step, notes: &Notes, hash: u64| if words.is_empty() { notes.steps.get(s.name) != Some(&hash) } else {
        words.iter().any(|w| w == s.name || w == "all")
    };
    let own = GROUND.hash(0, &edits);
    let due = if asked(&GROUND, &notes, own) { e.keys() } else if words.is_empty() { touched(&e, &edits::parsed(&notes.edits), &edits) } else { Vec::new() };
    if !due.is_empty() {
        say(&format!("the ground of {} patches", due.len()));
        notes.steps.insert(GROUND.name.into(), own);
        notes.edits = text;
        ground(&mut e, &edits, &due, &mut notes, &say)?;
    } else if words.is_empty() && crate::serve::edited(root) {
        // Nothing on the ground hangs on what is new in the list.
        notes.edits = text;
        noted(&e, &notes)?;
    }
    // Each step rests on those before it. A lake here or there moves no climate.
    let mut before = 0;
    let steps: [(&Step, Run); 3] = [(&AIR, air), (&STREAMS, streams), (&FLOODS, floods)];
    let mut counts = Counts::new(typed(e.layers.tree.and_then(|t| t.get(PANS)).unwrap_or_default()));
    for (step, run) in steps {
        before = step.hash(before, &edits);
        // Streams follow the ground as well. All are found anew when they are asked for by name.
        let (sums, found) = (path(root, "sums"), step.name == STREAMS.name);
        let follows = found && words.is_empty() && (!stale(&e).1.is_empty() || !std::fs::exists(&sums)?);
        if !follows && !asked(step, &notes, before) { continue }
        if found && !words.is_empty() { let _ = std::fs::remove_file(&sums); }
        run(&mut e, &edits, &mut counts, &say)?;
        // Whoever plays starts anew once `tree` is written.
        if notes.steps.insert(step.name.into(), before) != Some(before) { noted(&e, &notes)? }
    }
    for name in ["tree", "maps", "sums"] { if std::fs::exists(path(root, name))? { shelf::swept(&path(root, name))? } }
    say("done");
    Ok(())
}

/// A step after that of the ground. What one counts in the patches that it unpacks another asks for.
type Run = fn(&mut Earth, &[Edit], &mut Counts, &dyn Fn(&str)) -> Result<()>;

/// The mark of the sums that go with the streams, and the patches whose streams are due.
fn stale(e: &Earth) -> (u64, BTreeSet<usize>) {
    let Some((&mark, patches)) = typed::<u64>(e.layers.tree.and_then(|t| t.get(STALE)).unwrap_or_default()).split_first() else { return Default::default() };
    (mark, patches.iter().map(|&k| k as usize).collect())
}
fn owed(w: &mut Writer, mark: u64, stale: BTreeSet<usize>) -> Result<()> {
    w.add(STALE, bytes(&std::iter::once(mark).chain(stale.into_iter().map(|k| k as u64)).collect::<Vec<_>>()))
}

/// Samples about a place that an edit may change, and those about a lake that is to fill again.
const ABOUT: f64 = 1024.0;
const FILLS: f64 = 8192.0;
/// Verbs that name a lake by its number first, and those that tell of a box by south, north, west and east.
const LAKES: [&str; 8] = ["natural", "made", "raised", "sounded", "stood", "foot", "tall", "mouth"];
const BOXES: [&str; 9] = ["flood", "tide", "still", "dry", "people", "wild", "even", "rising", "below"];

/// Those of some patches that come near a box on the lattice.
fn about(land: &[usize], [x0, y0, x1, y1]: [f64; 4], more: f64) -> impl Iterator<Item = usize> {
    let [x0, y0, x1, y1] = [x0 - more, y0 - more, x1 + more, y1 + more].map(|v| (v / N as f64).floor().clamp(0.0, GRID as f64 - 1.0) as i32);
    (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| key(x, y))).filter(|k| land.binary_search(k).is_ok())
}
/// The patches about what an edit speaks of.
fn reached(e: &Earth, book: &lakes::Book, land: &[usize], c: &Edit) -> BTreeSet<usize> {
    // Not all words of a line are numbers, but those that tell where come first.
    let v: Vec<f64> = c.words.iter().map_while(|w| w.parse().ok()).collect();
    let (more, mut out) = (if c.verb == "fill" { FILLS } else { ABOUT }, BTreeSet::new());
    let mut add = |x0: f64, y0: f64, x1: f64, y1: f64| out.extend(about(land, [x0, y0, x1, y1], more));
    if BOXES.contains(&&*c.verb) {
        // The sheet bends, so along the edges too.
        let at: Vec<[f64; 2]> = (0..=8).flat_map(|k| {
            let t = k as f64 / 8.0;
            let (y, x) = (v[0] + t * (v[1] - v[0]), v[2] + t * (v[3] - v[2]));
            [[y, v[2]], [y, v[3]], [v[0], x], [v[1], x]].map(|p| e.cell(p[0], p[1]))
        }).collect();
        for p in at.windows(2) { add(p[0][0].min(p[1][0]), p[0][1].min(p[1][1]), p[0][0].max(p[1][0]), p[0][1].max(p[1][1])) }
        return out;
    }
    let mut k = LAKES.contains(&&*c.verb) as usize;
    if k == 1 { let b = book.bounds[v[0] as usize].map(f64::from); add(b[0], b[1], b[2], b[3]) }
    // Pairs of a latitude and a longitude, wherever they begin.
    while k + 1 < v.len() { if v[k].abs() <= 90.0 && v[k + 1].abs() <= 180.0 { let [x, y] = e.cell(v[k], v[k + 1]); add(x, y, x, y); k += 2 } else { k += 1 } }
    out
}
/// Those about what came, went or changed since the last bake.
fn touched(e: &Earth, old: &[Edit], new: &[Edit]) -> Vec<usize> {
    let lines = |all: &[Edit]| all.iter().filter(|e| e.verb != "is" && !AIR.verbs.contains(&&*e.verb)).map(Edit::line).collect::<BTreeSet<_>>();
    let changed: Vec<Edit> = lines(old).symmetric_difference(&lines(new)).flat_map(|l| edits::parsed(l)).collect();
    if changed.is_empty() { return Vec::new() }
    let (book, land) = (lakes::Book::open(e, new).unwrap(), e.keys());
    changed.iter().flat_map(|c| reached(e, &book, &land, c)).collect::<BTreeSet<_>>().into_iter().collect()
}

/// The rules, one after the other, on some patches and those about them, and what they leave of these in `tree`.
fn ground(e: &mut Earth, edits: &[Edit], due: &[usize], notes: &mut Notes, say: &dyn Fn(&str)) -> Result<()> {
    let land = e.keys();
    let wide: Vec<usize> = due.iter().flat_map(|&k| beside(k)).collect::<BTreeSet<_>>().into_iter().filter(|k| land.binary_search(k).is_ok()).collect();
    e.begin(&wide);
    let book = lakes::Book::open(e, edits)?;
    // What the lists tell of other places is of no use here.
    let near = |l: &&Edit| wide.len() == land.len() || reached(e, &book, &land, l).iter().any(|k| wide.binary_search(k).is_ok());
    let edits = &edits.iter().filter(|l| !AIR.verbs.contains(&&*l.verb)).filter(near).cloned().collect::<Vec<_>>()[..];
    lakes::run(e, &book, edits, &wide);
    say("lakes");
    channels::run(e, &book, edits, &wide);
    say("channels");
    weirs::run(e, &book, edits, &wide);
    say("weirs");
    ponds::run(e, &book, edits, &wide);
    say("ponds");
    let mut pans = flats::run(e, &book, edits, &wide);
    say("flats");
    banks::run(e, edits, &wide);
    say("banks");
    let basins = basins(edits);
    let laid = |k: usize| e.laid.get(&k).map(|c| &**c);
    let (path, left) = (path(&e.root, "tree"), layers::Runs::new());
    let mut w = Writer::more(&path)?;
    // All records go by the tables that the first bake made.
    let coder = if let Some(t) = e.layers.tree {
        // The rule tells only of the patches that it went over.
        pans.extend(t.get(PANS).map_or(&[][..], typed::<[u16; 2]>).iter().filter(|p| wide.binary_search(&key((p[1] / 64) as i32, (p[0] / 64) as i32)).is_err()));
        wet::Coder::open(t.get(TABLES).unwrap()).0
    } else {
        let (some, counts) = (wide.len().min(200), Mutex::new(wet::counts()));
        par::each(some, |k| {
            let own = Mutex::new(wet::counts());
            let (key, tell) = (wide[k * wide.len() / some], |s: &[wet::Stand]| { wet::count(s, &mut own.lock().unwrap()); vec![0] });
            let (x, y) = ground::place(key);
            let nine: [_; 9] = std::array::from_fn(|q| stands::Fine::of(e, x + q as i32 % 3 - 1, y + q as i32 / 3 - 1, &laid, &basins, (q == 4).then_some((&tell, &left))));
            stands::records(e, key, nine.each_ref(), &book.beds(x, y), &tell);
            for (a, b) in counts.lock().unwrap().iter_mut().zip(&*own.lock().unwrap()) { for (a, b) in a.iter_mut().zip(b) { *a += b } }
        });
        let counts = counts.into_inner().unwrap();
        let coder = wet::Coder::new(&counts);
        w.add(TABLES, &coder.0.head())?;
        coder
    };
    pans.sort_unstable();
    w.add(PANS, bytes(&pans))?;
    // Only what is not as it was is written, and noted for the streams.
    let (mark, stale) = stale(e);
    let out = Mutex::new((w, stale));
    let tell = |s: &[wet::Stand]| coder.packed(s);
    let read = |x: i32, y: i32| stands::Fine::of(e, x, y, &laid, &basins, wide.binary_search(&key(x.max(0), y.max(0))).is_ok().then_some((&tell, &left)));
    ground::sweep(&wide, read, |k, nine| {
        let (x, y) = ground::place(k);
        let made = stands::records(e, k, nine, &book.beds(x, y), &tell);
        for (kind, record) in [STANDS, STANDING].into_iter().zip(&made) {
            let number = kind | k as u64;
            if e.layers.tree.and_then(|t| t.get(number)).unwrap_or_default() == record { continue }
            let mut out = out.lock().unwrap();
            out.0.add(number, record).expect("source/earth/tree");
            out.1.insert(k);
        }
    });
    let (mut w, stale) = out.into_inner().unwrap();
    say(&format!("other ground in {} patches", stale.len()));
    if !stale.is_empty() { notes.steps.remove(FLOODS.name); }
    owed(&mut w, mark, stale)?;
    notes.write(&mut w)?;
    w.done()?;
    say("the tree");
    e.settle(Some(left))?;
    judged(e, edits, due, say);
    Ok(())
}
/// Tells which places are not as an edit has it: `is` with a latitude and longitude, what stands there, and between which metres.
fn judged(e: &Earth, edits: &[Edit], due: &[usize], say: &dyn Fn(&str)) {
    // What most of the nine samples there are, and how high they stand.
    let most = |w: Window| -> (u8, f32) {
        let kind = [SEA, LAND, LAKE, RIVER].into_iter().max_by_key(|&k| w.kind.iter().filter(|&&own| own == k).count()).unwrap();
        (kind, grid::median(&mut w.code.iter().zip(&w.kind).filter(|c| *c.1 == kind).map(|c| ground::metres(*c.0)).collect::<Vec<_>>()))
    };
    for l in edits::of(edits, "is") {
        let [x, y] = e.cell(l.number(0), l.number(1)).map(|v| v as i32);
        if due.binary_search(&key(x / N as i32, y / N as i32)).is_err() { continue }
        let (kind, z) = most(e.seen(x - 1, y - 1, x + 2, y + 2));
        let some: &[u8] = match &*l.words[2] {
            "lake" => &[LAKE], "river" => &[RIVER], "water" => &[LAKE, RIVER, SEA], "sea" => &[SEA], "no-lake" => &[LAND, RIVER, SEA], _ => &[LAND],
        };
        let saw = most(e.first_seen(x - 1, y - 1, x + 2, y + 2)).1;
        let [low, high] = if l.words[2] == "raw" { [saw - 2.0, saw + 2.0] } else if l.words.len() > 4 { [3, 4].map(|k| l.number(k) as f32) } else { [f32::MIN, f32::MAX] };
        if !some.contains(&kind) || z < low || z > high {
            say(&format!("not so: {}, for {} stands there at {z:.1} m", l.line(), ["land", "the sea", "a lake", "a river"][kind as usize]))
        }
    }
}

fn basins(edits: &[Edit]) -> Vec<stands::Basin> { edits::of(edits, "below").map(|l| { let v = l.numbers(); [v[0], v[1], v[2], v[3]] }).collect() }

fn air(e: &mut Earth, edits: &[Edit], _: &mut Counts, say: &dyn Fn(&str)) -> Result<()> {
    let climate = climate::bake(e, edits, &rocks::bake(e, edits), &hues::bake(e));
    let mut w = Writer::more(&path(&e.root, "maps"))?;
    w.add(read::CLIMATE, &squeeze::packed(&climate))?;
    w.done()?;
    say("the climate");
    Ok(())
}

/// The ground of finer tiles as the game shows it, and as it was measured, on which that of the next level rests. Some are kept.
struct Fine<'a> { e: &'a Earth, finer: Finer, held: Mutex<HashMap<Id, [Arc<Vec<i32>>; 2]>> }
impl Fine<'_> {
    fn get(&self, id: Id) -> Option<[Arc<Vec<i32>>; 2]> {
        self.finer.get(id)?;
        if let Some(z) = self.held.lock().unwrap().get(&id) { return Some(z.clone()) }
        let above = Id { level: id.level - 1, x: id.x / 2, y: id.y / 2 };
        let [shown, uncut] = if above.level == layers::FINEST { let z = Arc::new(self.e.layers.read(above, &[]).0); [z.clone(), z] } else {
            self.get(above)?
        };
        let (uncut, mut shown) = (self.finer.finer(id, &uncut)?, tile::subdivide(&shown, id, layers::W));
        self.finer.blend(id, layers::RIM, &uncut, &mut shown);
        let (z, mut held) = ([shown, uncut].map(Arc::new), self.held.lock().unwrap());
        if held.len() > 3000 { held.clear() }
        held.insert(id, z.clone());
        Some(z)
    }
}
/// The streams. With the sums that the last ones left only those are found anew that changes of the ground reach, as long as the rules, the rain and the warmth are
/// the same.
fn streams(e: &mut Earth, edits: &[Edit], counts: &mut Counts, say: &dyn Fn(&str)) -> Result<()> {
    let (climate, basins) = (read::map(&e.root, read::CLIMATE)?, basins(edits));
    let fine = Fine { e, finer: Finer::open(&path(&e.root, "fine"))?, held: Default::default() };
    let old = |number: u64| e.layers.tree.and_then(|t| t.get(number)).unwrap_or_default();
    let (mark, due) = stale(e);
    let hash = [1, 4, 5].map(|k| &climate[k * MAP * MAP..][..MAP * MAP]).into_iter().fold(STREAMS.hash(0, edits), hashed);
    let (mut sums, mut w) = (Sums::open(&e.root, Some(hash), mark), Writer::more(&path(&e.root, "tree"))?);
    let land = water::Land::open(e, climate, &basins, counts);
    let mut found = water::all(e, &land, &mut sums, &due, say);
    let mut records = lines::all(e, &mut found, &mut sums, &|id| fine.get(id).map(|[shown, _]| shown));
    if sums.bare() {
        // Those that streams had before and now have none.
        let there: BTreeSet<u64> = records.iter().map(|r| r.0).collect();
        let all = e.layers.tree.iter().flat_map(|t| t.numbers()).filter(|n| n >> 32 == layers::STREAMS >> 32).map(|n| n as u32 as u64);
        records.extend(all.filter(|n| !there.contains(n)).map(|n| (n, Vec::new())));
    }
    records.retain(|(n, r)| old(layers::STREAMS | n) != r);
    for (n, r) in &records { w.add(layers::STREAMS | n, r)? }
    say(&format!("lines in {} patches, {:.1} MB", records.len(), records.iter().map(|r| r.1.len()).sum::<usize>() as f64 * 1e-6));
    let _whole = TOGETHER.lock();
    let (mark, much) = sums.done()?;
    owed(&mut w, mark, BTreeSet::new())?;
    w.done()?;
    say(&format!("sums, {:.1} MB", much as f64 * 1e-6));
    e.settle(None)
}

/// What great rivers make of the land beside them, and what all waters carry.
fn floods(e: &mut Earth, edits: &[Edit], counts: &mut Counts, say: &dyn Fn(&str)) -> Result<()> {
    let air = plains::Air(read::map(&e.root, read::CLIMATE)?);
    let sums = Sums::open(&e.root, None, stale(e).0);
    if sums.bare() { return Err(Error::other("the floods ask for the `sums` of the streams: bake streams floods")) }
    let great = lines::great(&sums);
    say("great rivers");
    let book = lakes::Book::open(e, edits)?;
    let (hues, salt) = (hues::bake(e), rocks::salt(e));
    let counted = counts.all(e);
    say("land by pixels");
    let plains = plains::bake(e, &counted, air, &great, &hues, &salt, &book);
    say("plains");
    let waters = waters::bake(e, &counted, air, &great);
    say("waters");
    let maps = Shelf::open(&path(&e.root, "maps"))?;
    let made = [(read::PLAINS, squeeze::packed(&plains)), (read::WATERS, squeeze::packed(&waters))].into_iter();
    let made: Vec<(u64, Vec<u8>)> = made.filter(|(n, m)| maps.get(*n).unwrap_or_default() != m).collect();
    if made.is_empty() { return Ok(()) }
    let mut w = Writer::more(&path(&e.root, "maps"))?;
    for (n, m) in made { w.add(n, &m)? }
    w.done()
}
