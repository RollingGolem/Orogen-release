//! The kinds of rock that the land is made of. Row order is the ID in the map and on the GPU.
use super::biome;

pub const COUNT: usize = 9;
/// Loose are till, gravel, loess and clay. Shale lies by turns with sandstone and limestone. Basalt is dark lava, flow upon flow, tuff pale lava and
/// ash, and gabbro the dark rock of the deep.
pub const IDS: [&str; COUNT] = ["LOOSE", "SANDSTONE", "SHALE", "LIMESTONE", "BASALT", "TUFF", "GRANITE", "GABBRO", "GNEISS"];
pub const BASALT: u8 = 4;

/// Whether each lies in level beds. The others are massive.
pub const BEDDED: [bool; COUNT] = [false, true, true, true, true, true, false, false, false];
/// Whether waves wear it too slowly to leave much sand.
pub const HARD: [bool; COUNT] = [false, false, false, false, true, false, true, true, true];

/// A stone's tint is the kind of its rock and above it, past these bits, its zone.
pub const KIND_BITS: u32 = 4;
/// The biomes whose ground stands for that of each zone, and the zone of every biome.
pub const ZONES: [u8; 4] = [biome::SEA, biome::TUNDRA, biome::STEPPE, biome::DESERT];
pub const ZONE: [u8; biome::COUNT] = [0, 1, 1, 1, 0, 0, 0, 2, 2, 3, 2, 0];
