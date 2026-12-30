//! Every plant and stone. Row order is the packed ID used in tiles and on the GPU.
use super::layout::BOULDER_BURIAL;

pub const VARIANTS: usize = 6;
/// A tree's first variants are saplings.
pub const YOUNG: usize = 2;
/// Metres to a unit of each model of a sea stack, by variant: Stóri Drangur, Lítli Drangur, Filpusardrangur and three of no place.
pub const STACK_HEIGHTS: [f32; VARIANTS] = [76.0, 40.0, 34.0, 60.0, 45.0, 52.0];

/// How a species is placed or shaded where it differs from an ordinary plant.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Form {
    Plain, LushGrass, Flowers, Bulrush, FallenLog, Snag,
    // Cliff faces that lean on a slope, stones bedded in it, and loose stones scattered over it.
    Cliff, Boulder, Talus, Cobbles,
    // Rock that stands by the compass in the sea.
    Stack,
}
use Form::*;
impl Form {
    pub const ALL: [Form; 11] = [Plain, LushGrass, Flowers, Bulrush, FallenLog, Snag, Cliff, Boulder, Talus, Cobbles, Stack];
    pub fn loose(self) -> bool { matches!(self, Talus | Cobbles) }
}

#[derive(Clone, Copy)]
pub struct Profile {
    /// The name of the constant, after `SPECIES_` in the shaders.
    pub name: &'static str,
    pub height: [f32; 2],
    pub rock: bool,
    pub form: Form,
    /// Share of the height sunk below the ground.
    pub burial: f32,
    /// Smaller near the waterline.
    pub waterworn: bool,
    /// Larger on steeper walls, where a placement cell spans more surface.
    pub fills_walls: bool,
    /// Keeps its broad leaves through a cold winter.
    pub evergreen: bool,
}
const PLAIN: Profile = Profile { name: "", height: [0.0; 2], rock: false, form: Plain, burial: 0.0, waterworn: false, fills_walls: false, evergreen: false };

/// A constant for each species, and its row: heights, and what sets it apart.
macro_rules! species {
    ($($NAME:ident $height:tt { $($rest:tt)* })*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)] enum Id { $($NAME),* }
        $(pub const $NAME: u8 = Id::$NAME as u8;)*
        pub const COUNT: usize = [$(Id::$NAME),*].len();
        pub const PROFILES: [Profile; COUNT] = [$(Profile { name: stringify!($NAME), height: $height, $($rest)* ..PLAIN }),*];
    };
}
species! {
    CLIFF_LEDGE [6.0, 16.0] { rock: true, form: Cliff, burial: 0.49, fills_walls: true, }
    CLIFF_BUTTRESS [30.0, 72.0] { rock: true, form: Cliff, burial: 0.56, }
    JUNGLE_EMERGENT [36.0, 56.0] { evergreen: true, }
    BOREAL_SPRUCE [14.0, 33.0] {}
    ALPINE_PINE [7.0, 20.0] {}
    OAK [10.0, 24.0] {}
    SILVER_BIRCH [8.0, 21.0] {}
    CHERRY [7.0, 18.0] {}
    MAPLE [6.0, 16.0] {}
    WILLOW [8.0, 19.0] {}
    CYPRESS [6.4, 17.0] {}
    JUNGLE_CANOPY [14.0, 30.0] { evergreen: true, }
    TROPICAL_PALM [7.0, 18.0] {}
    ACACIA [5.0, 13.0] { evergreen: true, }
    LARGE_OUTCROP [3.0, 9.5] { rock: true, form: Boulder, burial: BOULDER_BURIAL, }
    LUSH_SHRUB [0.65, 2.3] {}
    BLOSSOM_SHRUB [0.65, 2.0] { form: Flowers, evergreen: true, }
    JUNGLE_FERN [0.55, 1.75] { evergreen: true, }
    ALPINE_HEATHER [0.35, 1.15] { evergreen: true, }
    DESERT_SCRUB [0.45, 1.45] { evergreen: true, }
    MOSSY_BOULDER [0.65, 2.6] { rock: true, form: Boulder, burial: BOULDER_BURIAL, waterworn: true, }
    FALLEN_LOG [0.35, 0.68] { form: FallenLog, }
    LUSH_GRASS [0.22, 0.64] { form: LushGrass, }
    WILDFLOWERS [0.22, 0.58] { form: Flowers, }
    RIVER_COBBLES [0.16, 0.42] { rock: true, form: Cobbles, burial: BOULDER_BURIAL, waterworn: true, }
    HAZEL [0.9, 2.5] {}
    BULRUSH [0.75, 1.65] { form: Bulrush, }
    TALUS [0.11, 0.39] { rock: true, form: Talus, burial: BOULDER_BURIAL, }
    FOREST_BEECH [8.5, 18.5] {}
    SILVER_FIR [9.0, 24.0] {}
    JUNGLE_LAUREL [10.0, 22.0] { evergreen: true, }
    ALDER [5.0, 14.0] {}
    BROKEN_SNAG [4.2, 17.0] { form: Snag, }
    SAPLING [2.6, 8.7] {}
    YOUNG_FIR [2.6, 9.6] {}
    TREE_FERN [2.6, 6.8] { evergreen: true, }
    BANK_WILLOW [1.0, 2.7] {}
    MOUNTAIN_JUNIPER [0.48, 1.65] { evergreen: true, }
    WOOD_FERN [0.24, 0.68] {}
    TUFTED_SEDGE [0.30, 0.78] {}
    STEPPE_TUSSOCK [0.29, 0.70] {}
    FALLEN_BOUGH [0.10, 0.29] { form: FallenLog, }
    SCRUB_OAK [3.8, 9.0] { evergreen: true, }
    WILD_GINGER [0.37, 0.77] {}
    RED_MANGROVE [3.2, 8.5] { evergreen: true, }
    RIVER_BAMBOO [3.0, 8.6] { evergreen: true, }
    TAMARISK [0.85, 2.4] {}
    WOOD_SORREL [0.09, 0.22] {}
    HAWTHORN [2.9, 5.6] {}
    REDWOOD [30.0, 55.0] {}
    POPPY [0.32, 0.69] { form: Flowers, }
    BUTTERCUP [0.24, 0.57] { form: Flowers, }
    OLD_OAK [15.0, 28.0] {}
    SEA_STACK [34.0, 76.0] { rock: true, form: Stack, }
    SAGEBRUSH [0.40, 1.10] { evergreen: true, }
    YUCCA [0.60, 1.60] {}
    SAGUARO [2.4, 11.0] {}
}
