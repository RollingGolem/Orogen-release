//! Tints that plants take besides those of the biomes, whose IDs come first.
use super::biome;

/// Watered ground in a desert.
pub const OASIS: u8 = biome::COUNT as u8;
/// Parched ground of any other biome.
pub const PARCHED: u8 = OASIS + 1;
/// Meadows in full flower.
pub const SPRING: u8 = OASIS + 2;

pub const COUNT: usize = 3;
pub const IDS: [&str; COUNT] = ["OASIS", "PARCHED", "SPRING"];
