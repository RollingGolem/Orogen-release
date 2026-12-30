//! The biomes of the Earth. Row order is the ID in the map and on the GPU.

/// The open sea, and any land that no biome claims.
pub const SEA: u8 = 0;
/// Ground under ice through the year.
pub const ICE: u8 = 1;
pub const TUNDRA: u8 = 2;
pub const TAIGA: u8 = 3;
/// Conifers among broad leaves, and the great conifer woods of wet coasts.
pub const MIXED: u8 = 4;
pub const BROADLEAF: u8 = 5;
/// Evergreen broad leaves where winters are mild and summers wet.
pub const LAUREL: u8 = 6;
/// Scrub and open woods of dry summers.
pub const MAQUIS: u8 = 7;
pub const STEPPE: u8 = 8;
pub const DESERT: u8 = 9;
pub const SAVANNA: u8 = 10;
pub const JUNGLE: u8 = 11;

pub const COUNT: usize = 12;
pub const NAMES: [&str; COUNT] = ["Sea", "Ice", "Tundra", "Taiga", "Mixed forest", "Broadleaf forest", "Laurel forest", "Maquis", "Steppe", "Desert", "Savanna", "Jungle"];
pub const IDS: [&str; COUNT] = ["SEA", "ICE", "TUNDRA", "TAIGA", "MIXED", "BROADLEAF", "LAUREL", "MAQUIS", "STEPPE", "DESERT", "SAVANNA", "JUNGLE"];
