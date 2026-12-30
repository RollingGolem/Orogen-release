//! Writes the headers of what the GPU layer in C shares with the engine and of the Wayland protocols, compiles that layer, only what changed, and links it
//! with the system's libraries.
#![allow(dead_code)]
use std::{env, fs, path::{Path, PathBuf}, process::{Command, exit}, thread, time::SystemTime};

/// The part of the catalog that C knows.
#[path = "../catalog"]
mod catalog {
    pub mod biome;
    pub mod layout;
    pub mod passes;
    pub mod records;
    pub mod rock;
    pub mod shared;
    pub mod species;
    pub mod tint;
    pub mod wire;
}

use catalog::{passes, records, shared::{BINDINGS, defines}, wire::Record};

const KINDS: [&str; 6] = ["UNIFORM_BUFFER", "STORAGE_BUFFER", "SAMPLED_IMAGE", "STORAGE_IMAGE", "COMBINED_IMAGE_SAMPLER", "ACCELERATION_STRUCTURE_KHR"];

/// The struct in C that mirrors a record.
fn mirror(r: &Record) -> String {
    let mut out = format!("typedef struct {} {{\n", r.name);
    for (field, (scalar, width, count), _) in r.fields {
        let scalar = match *scalar { "uint" => "uint32_t", "int" => "int32_t", other => other };
        let [many, wide] = [(*count, 0), (*width, 1)].map(|(n, none)| if n > none { format!("[{n}]") } else { String::new() });
        out += &format!("    {scalar} {field}{many}{wide};\n");
    }
    out + &format!("}} {0};\n_Static_assert(sizeof({0}) == {1}, \"{0}\");\n\n", r.name, r.bytes)
}

/// What the shaders know, and what only the engine shares with the GPU layer.
fn header() -> String {
    let mut text = String::from("// Written by engine/build.rs.\n#pragma once\n#include <stdint.h>\n\n");
    for (name, value) in defines() { if name.starts_with("LAYOUT_") || name.starts_with("BIND_") { text += &format!("#define {name} {value}\n") } }
    for (name, value) in passes::OWN { text += &format!("#define {name} {value:?}\n") }
    text += "\n// The type of each binding, as an array initializer.\n#define BINDING_KINDS";
    for (i, (_, slot)) in BINDINGS.iter().enumerate() { text += &format!(" \\\n    [{i}] = VK_DESCRIPTOR_TYPE_{},", KINDS[*slot as usize]) }
    text += "\n\n";
    for r in records::RECORDS.iter().chain(passes::RECORDS).chain(passes::PRIVATE) { text += &mirror(r) }
    text
}

/// Those that window.c speaks, under `/usr/share/wayland-protocols`.
const PROTOCOLS: [&str; 7] = ["stable/xdg-shell/xdg-shell", "stable/viewporter/viewporter", "staging/fractional-scale/fractional-scale-v1", "staging/cursor-shape/cursor-shape-v1",
    "unstable/xdg-decoration/xdg-decoration-unstable-v1", "unstable/pointer-constraints/pointer-constraints-unstable-v1", "unstable/relative-pointer/relative-pointer-unstable-v1"];

/// What wayland-scanner makes of a protocol: its functions, then its messages.
fn protocol(name: &str) -> String {
    let xml = format!("/usr/share/wayland-protocols/{name}.xml");
    println!("cargo::rerun-if-changed={xml}");
    ["client-header", "private-code"].map(|part| {
        let input = fs::File::open(&xml).unwrap_or_else(|e| fail(&format!("cannot read {xml}: {e}. It comes with wayland-protocols; README.md lists what a build needs.")));
        let done = Command::new("wayland-scanner").arg(part).stdin(input).output()
            .unwrap_or_else(|e| fail(&format!("cannot run wayland-scanner: {e}. It comes with the development files of Wayland; README.md lists what a build needs.")));
        if !done.status.success() { fail(&format!("wayland-scanner {part} failed on {xml}:\n{}", String::from_utf8_lossy(&done.stderr))) }
        String::from_utf8(done.stdout).unwrap()
    }).concat()
}

fn fail(why: &str) -> ! {
    eprintln!("{why}");
    exit(1)
}

/// Writes a header, unless it is there already, and returns when it last changed.
fn write(path: &Path, text: String) -> Option<SystemTime> {
    if fs::read_to_string(path).ok().as_ref() != Some(&text) { fs::write(path, text).unwrap() }
    modified(path)
}

const FLAGS: [&str; 6] = ["-std=gnu23", "-O3", "-Wall", "-Wextra", "-Wno-missing-field-initializers", "-c"];

fn modified(path: &Path) -> Option<SystemTime> { fs::metadata(path).ok()?.modified().ok() }

/// Compiles a source into its object, unless that is newer than it and what all sources share. An object is as old as the start of its making.
fn compile(source: &Path, out: &Path, shared: Option<SystemTime>) -> PathBuf {
    let object = out.join(source.file_name().unwrap()).with_extension("o");
    if modified(&object) > shared.max(modified(source)) { return object }
    let began = SystemTime::now();
    let done = Command::new("clang").args(FLAGS).arg("-I").arg(out).arg(source).arg("-o").arg(&object).output().expect("clang is not installed");
    let said = String::from_utf8_lossy(&done.stderr);
    if !done.status.success() { fail(&said) }
    for line in said.lines() { println!("cargo::warning={line}") }
    fs::File::open(&object).and_then(|o| o.set_modified(began)).unwrap();
    object
}

fn main() {
    println!("cargo::rerun-if-changed=engine/native");
    let out = &PathBuf::from(env::var("OUT_DIR").unwrap());
    let headers = [write(&out.join("shared.h"), header()), write(&out.join("wayland.h"), PROTOCOLS.map(protocol).concat())];
    let files: Vec<_> = fs::read_dir("engine/native").unwrap().map(|e| e.unwrap().path()).collect();
    let of = |kind| files.iter().filter(move |p| p.extension().is_some_and(|e| e == kind));
    let shared = of("h").map(|p| modified(p)).chain(headers).chain([modified(Path::new("engine/build.rs"))]).max().flatten();
    thread::scope(|s| {
        let objects: Vec<_> = of("c").map(|source| s.spawn(move || compile(source, out, shared))).collect();
        for object in objects { println!("cargo::rustc-link-arg-bins={}", object.join().unwrap().display()) }
    });
    // After the objects, for GNU ld passes over a library that nothing before it asks for.
    for library in ["vulkan", "wayland-client", "xkbcommon", "pulse-simple"] { println!("cargo::rustc-link-arg-bins=-l{library}") }
}
