//! What `earth/` baked: the measured Earth.
use crate::catalog::{file::{Map, bytes}, shelf::Shelf, squeeze};
use std::io::{Error, Result};

pub mod finer;
pub mod finish;
pub mod layers;
pub mod pack;
pub mod wet;
pub mod rivers;
pub mod sheet;

/// What an engine needs of `source/earth/`. The bake reads `books` besides.
pub const FILES: [&str; 5] = ["sheet", "measured", "tree", "maps", "fine"];

/// A file of the Earth, mapped for as long as the process runs.
pub fn open(root: &str, name: &str) -> std::io::Result<&'static [u8]> { Ok(&*Box::leak(Box::new(Map::open(&format!("{root}/source/earth/{name}"))?))) }

/// The number that lies at a byte.
#[inline(always)]
pub fn load<T: Copy>(bytes: &[u8], at: usize) -> T { unsafe { bytes[at..at + size_of::<T>()].as_ptr().cast::<T>().read_unaligned() } }

/// The numbers of the maps in the file `maps`, 8 km to a pixel. `worldgen/map.rs` tells what each holds.
pub const CLIMATE: u64 = 1;
pub const PLAINS: u64 = 3;
pub const WATERS: u64 = 5;

/// One of them, whole.
pub fn map(root: &str, number: u64) -> Result<&'static [u8]> {
    let shelf = Shelf::open(&format!("{root}/source/earth/maps"))?;
    let record = shelf.get(number).ok_or_else(|| Error::other(format!("source/earth/maps lacks its record {number}: target/orogen bake makes it")))?;
    Ok(bytes(&*squeeze::unpacked(record).leak()))
}
