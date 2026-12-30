//! What sets each biome apart, indexed by catalog ID. Species preferences live with the species.
use crate::catalog::biome;

#[derive(Clone, Copy)]
pub struct Biome {
    /// Share of suitable ground that trees take.
    pub forest: f32,
    /// Noise levels where trees begin and where they close into forest.
    pub grove: [f32; 2],
    /// Scale of hummocks and hollows.
    pub roughness: f32,
    /// Slope given up before rock shows through.
    pub rock_bias: f32,
    /// Share of the year that its plants rest through, and drink little.
    pub winter: f32,
}
const fn biome(forest: f32, grove: [f32; 2], roughness: f32, rock_bias: f32, winter: f32) -> Biome { Biome { forest, grove, roughness, rock_bias, winter } }

pub static BIOMES: [Biome; biome::COUNT] = [
    // SEA: wind and salt let no tree stand on its coasts.
    biome(0.0, [0.33, 0.56], 1.10, 0.0, 0.0),
    // ICE, TUNDRA
    biome(0.0, [0.33, 0.56], 0.5, 0.0, 0.0),
    biome(0.0, [0.33, 0.56], 1.20, 0.04, 0.25),
    // TAIGA, MIXED
    biome(1.25, [0.18, 0.44], 1.10, 0.0, 0.45),
    biome(1.25, [0.10, 0.38], 1.10, 0.0, 0.5),
    // BROADLEAF, LAUREL
    biome(1.20, [0.12, 0.40], 1.10, 0.0, 0.4),
    biome(1.20, [0.10, 0.36], 1.25, 0.0, 0.0),
    // MAQUIS, STEPPE
    biome(0.60, [0.42, 0.66], 1.10, 0.03, 0.25),
    biome(0.02, [0.55, 0.78], 0.95, 0.0, 0.4),
    // DESERT, SAVANNA, JUNGLE
    biome(0.04, [0.48, 0.71], 0.75, 0.0, 0.0),
    biome(0.42, [0.30, 0.80], 1.10, 0.0, 0.0),
    biome(1.25, [0.01, 0.25], 1.15, 0.0, 0.0),
];
