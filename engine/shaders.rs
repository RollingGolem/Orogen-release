//! Compiles engine/shaders to SPIR-V with slangc and keeps the result.
use crate::{assets::store, cache, catalog::{par, rng, shared}, options::bad, serve::{files, is, modified}, worldgen::traits::BIOMES};
use std::{env, collections::{BTreeSet, HashMap, HashSet}, fs, io::Result, path::{Path, PathBuf}, process::Command, time::Instant};

/// SPIR-V modules in the form that `gpu::open` takes, then the key of each, by the hash of all that went into them.
pub struct Pack { pub hash: u64, pub bytes: Vec<u8> }

/// A `[shader("...")]` function with all that it may use, and a hash of that.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Entry { stage: String, name: String, key: u64, source: String }

impl Entry {
    /// spirv-opt takes up to nine seconds for each of the greatest passes, and the driver makes them no faster for it.
    fn level(&self) -> &'static str { if ["resolve", "air", "ground", "lay", "frameCompute"].iter().any(|n| self.name.starts_with(n)) { "-O0" } else { "-O1" } }
}

const OPTIONS: [&str; 4] = ["-fvk-use-entrypoint-name", "-default-image-format-unknown", "-warnings-disable", "39001"];

/// Compiles the shaders under `root` that no cached pack holds.
pub fn compile(root: &str) -> Result<Pack> {
    let folders = format!("{root}/tools/vulkan-sdk/Bin:{}", env::var("PATH").unwrap_or_default());
    let slangc = env::split_paths(&folders).map(|folder| folder.join("slangc")).find(|file| file.exists()).unwrap_or_default();
    let entries = scan(&format!("{root}/engine/shaders"), modified(&slangc))?;
    let hash = entries.iter().fold(0, |hash, e| rng::mix(hash ^ e.key));
    if let Some(bytes) = cache::read(root, "shaders", hash) { return Ok(Pack { hash, bytes }) }

    let started = Instant::now();
    let packs = cache::all(root, "shaders");
    let kept: HashMap<_, _> = packs.iter().flat_map(|pack| modules(pack)).collect();
    let work = format!("{root}/target/orogen-cache/slang-{}", std::process::id());
    fs::create_dir_all(&work)?;
    let built = build(&slangc, &work, &entries, &kept);
    let _ = fs::remove_dir_all(&work);
    let bytes = built?;
    cache::write(root, "shaders", hash, &bytes, 8);
    let new = entries.iter().filter(|e| !kept.contains_key(&e.key)).count();
    eprintln!("compiled {new} of {} shaders in {} ms", entries.len(), started.elapsed().as_millis());
    Ok(Pack { hash, bytes })
}

/// The modules of a pack by their keys.
fn modules(pack: &[u8]) -> Vec<(u64, &[u8])> {
    let word = |at: usize| pack.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    let mut at = 4;
    let all: Vec<_> = (0..word(0)).map_while(|_| { let from = at + 4; at = from + word(at); pack.get(from..at) }).collect();
    cache::keys(pack.get(at..).unwrap_or_default()).into_iter().zip(all).collect()
}

/// Each shader is compiled by itself: mesh shaders that share a SPIR-V module come out wrong.
fn build(slangc: &Path, work: &str, entries: &[Entry], kept: &HashMap<u64, &[u8]>) -> Result<Vec<u8>> {
    let mut bytes = (entries.len() as u32).to_le_bytes().to_vec();
    for module in par::map(entries.len(), |k| {
        let (e, file) = (&entries[k], format!("{work}/{}", entries[k].name));
        if let Some(module) = kept.get(&e.key) { return Ok(module.to_vec()) }
        fs::write(format!("{file}.slang"), &e.source)?;
        run(Command::new(slangc).args([&*format!("{file}.slang"), "-target", "spirv", e.level(), "-entry", &e.name, "-stage", &e.stage, "-o", &file]).args(OPTIONS))?;
        fs::read(file)
    }) {
        let spirv = module?;
        bytes.extend((spirv.len() as u32).to_le_bytes());
        bytes.extend(spirv);
    }
    bytes.extend(cache::listed(&entries.iter().map(|e| e.key).collect::<Vec<_>>()));
    Ok(bytes)
}

fn run(slangc: &mut Command) -> Result<()> {
    match slangc.output() {
        Ok(done) if done.status.success() => Ok(()),
        Ok(done) => bad(String::from_utf8_lossy(&done.stderr).into()),
        Err(_) => bad("slangc is neither in tools/vulkan-sdk/Bin nor installed".into()),
    }
}

/// Changes when a shader is edited.
pub fn stamp(root: &str) -> u64 { sources(&format!("{root}/engine/shaders")).iter().fold(0, |stamp, path| rng::mix(stamp ^ modified(path))) }

fn sources(folder: &str) -> Vec<PathBuf> { files(folder.into()).into_iter().filter(|f| is(f, &["slang"])).collect() }

/// The entry points, sorted by stage and name, each with what it reaches by name. What it lacked would not compile. `made` tells one compiler from another.
fn scan(folder: &str, made: u64) -> Result<Vec<Entry>> {
    let mut texts = vec![("catalog/shared.rs".to_string(), shared::slang())];
    for path in sources(folder) { texts.push((path.to_string_lossy().into(), fs::read_to_string(&path)?)) }
    for (_, text) in &mut texts { *text = text.lines().map(|l| l.split("//").next().unwrap().trim_end()).collect::<Vec<_>>().join("\n") }
    let winters = ("BIOME_WINTERS".into(), format!("{:?}", BIOMES.map(|b| b.winter)).replace('[', "{").replace(']', "}"));
    let defines: Vec<_> = shared::defines().into_iter().chain([winters]).map(|(name, value)| (format!("#define {name} {value}"), name)).collect();
    let mut all: Vec<_> = defines.iter().map(|(text, name)| Declaration { file: "", line: 0, text, names: vec![name] }).collect();
    for (file, text) in &texts { declarations(file, text, &mut all) }

    let (mut by_name, mut constants) = (HashMap::<_, Vec<_>>::new(), HashSet::new());
    for (i, d) in all.iter().enumerate() {
        for name in &d.names {
            by_name.entry(*name).or_default().push(i);
            // Of two constants with one name in its module Slang takes either, without a word.
            if d.text.starts_with("static const ") && !constants.insert(name) { return bad(format!("{}:{}: {name} has been declared before", d.file, d.line)) }
        }
    }
    let uses: Vec<Vec<usize>> = par::map(all.len(), |i| free(all[i].text).into_iter().filter_map(|w| by_name.get(w)).flatten().copied().collect());
    let starts: Vec<_> = (0..all.len()).filter(|&i| all[i].text.contains("[shader(\"")).collect();
    let mut entries = par::map(starts.len(), |k| {
        let d = &all[starts[k]];
        let stage = d.text.split('"').nth(1).unwrap().to_string();
        let Some(name) = d.names.first().map(|n| n.to_string()) else { return bad(format!("{}:{}: expected a shader", d.file, d.line)) };
        let (mut reached, mut next) = (BTreeSet::from([starts[k]]), vec![starts[k]]);
        while let Some(i) = next.pop() { next.extend(uses[i].iter().filter(|&&used| reached.insert(used))) }
        let (mut e, mut key) = (Entry { stage, name, key: 0, source: String::new() }, 0x534C_414E_4732 ^ made);
        for d in reached.iter().map(|&i| &all[i]) {
            if d.line > 0 { e.source += &format!("#line {} \"{}\"\n", d.line, d.file) }
            e.source += d.text;
            e.source += "\n";
            // Neither comments nor the lines that things stand on count.
            for line in d.text.lines().filter(|l| !l.is_empty()) { key = hash_bytes(key, line.as_bytes()) }
        }
        e.key = hash_bytes(key, [&e.stage, &e.name, e.level(), &OPTIONS.concat()].concat().as_bytes());
        Ok(e)
    }).into_iter().collect::<Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}

/// Something declared outside of all braces, and what it may be called by.
struct Declaration<'a> { file: &'a str, line: usize, text: &'a str, names: Vec<&'a str> }

fn declarations<'a>(file: &'a str, text: &'a str, all: &mut Vec<Declaration<'a>>) {
    let (mut names, mut from, mut at, mut line, mut depth, mut last, mut value) = (vec![], 0, 0, 1, 0, "", false);
    while let Some(c) = text[at..].chars().next() {
        if let Some(word) = words(&text[at..]).next().filter(|_| is_word(c)) {
            if depth == 0 { last = word }
            at += word.len();
            continue;
        }
        at += c.len_utf8();
        // What follows `=` names nothing, and `<` opens a list of types only before that.
        if depth == 0 && !value && "(=[;{:,".contains(c) && !last.is_empty() { names.push(std::mem::take(&mut last)) }
        match c {
            '=' if depth == 0 => value = true,
            ',' if depth == 0 => value = false,
            '(' | '[' | '{' => depth += 1,
            '<' if !value && depth == 0 => at += text[at..].find('>').map_or(0, |end| end + 1),
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth > 0 || !(c == ';' || c == '}' && !text[at..].trim_start().starts_with([';', ','])) { continue }
        let whole = &text[from..at];
        let body = whole.trim_start();
        let above = whole[..whole.len() - body.len()].matches('\n').count();
        // The members of an enum may be called by their names alone.
        if body.starts_with("enum ") { names.extend(words(body)) }
        // What makes the files one module says nothing to a shader by itself.
        if !["module ", "implementing ", "__include "].iter().any(|head| body.starts_with(head)) {
            all.push(Declaration { file, line: line + above, text: body, names: std::mem::take(&mut names) });
        }
        names.clear();
        line += whole.matches('\n').count();
        (from, last, value) = (at, "", false);
    }
}

/// The words of a declaration that may name others. One after a dot is a member, and one between a type and `=`, `,` or the like a local.
fn free(text: &str) -> HashSet<&str> {
    let (mut free, mut own, mut last) = (HashSet::new(), HashSet::new(), "");
    for word in words(text) {
        let at = word.as_ptr() as usize - text.as_ptr() as usize;
        let (before, after) = (text[..at].trim_end(), text[at + word.len()..].trim_start());
        let typed = before.ends_with(is_word) && !["return", "else", "case", "do"].contains(&last);
        if typed && after.starts_with(['=', ';', ',', ')', '[', ':']) { own.insert(word); } else if !before.ends_with('.') { free.insert(word); }
        last = word;
    }
    &free - &own
}

fn is_word(c: char) -> bool { c.is_alphanumeric() || c == '_' }
fn words(text: &str) -> impl Iterator<Item = &str> { text.split(|c| !is_word(c)).filter(|w| !w.is_empty()) }

fn hash_bytes(from: u64, bytes: &[u8]) -> u64 { rng::mix(store::words(from, bytes) ^ bytes.len() as u64) }
