//! World scales and packed data shared by the world, its models, the GPU layer in C and Slang.
use super::wire::consts;

consts! { DEFINES:
    // Tile pyramid, in metres of the sheet.
    TILE_BITS: u32 = 8;
    N: usize = 1 << TILE_BITS as usize;
    HALO: usize = 4;

    // Lattice samples per row of a tile, including both halos.
    S: usize = N + 1 + 2 * HALO;
    ROOT: f64 = 33_554_432.0;
    MAX_LEVEL: u8 = 19;
    /// The first level past the measured ones, whose relief grows from theirs. All after it amplify it.
    DRAINED: u8 = 12;
    /// Metres over the sea within which the water of a river passes into it.
    TIDE: f32 = 0.5;
    FINE_CELL: f64 = ROOT / (N << MAX_LEVEL as usize) as f64;
    PLANET: f64 = 6_371_000.0;
    /// The map of climates and biomes covers the first tile, south first.
    MAP: usize = 4096;
    PIXEL: f64 = ROOT / MAP as f64;
    /// The map of the seasons over the globe, by longitude and latitude.
    SEASONS_WIDTH: usize = 720;
    SEASONS_HEIGHT: usize = 360;

    // Climate.
    LAPSE: f32 = 0.0065;

    // Ground texel, low to high. Three mineral weights, bare earth, damp, salt, dark caprock, then whether the second mineral is ice in place of sand.
    MINERAL_BITS: u32 = 6;
    SOIL_BITS: u32 = 4;
    SOIL_SHIFT: u32 = 3 * MINERAL_BITS;
    SALT_SHIFT: u32 = SOIL_SHIFT + 2 * SOIL_BITS;
    ICE_SHIFT: u32 = 31;
    CAP_SHIFT: u32 = ICE_SHIFT - 1;
    SALT_BITS: u32 = CAP_SHIFT - SALT_SHIFT;
    /// The moisture that no damp at all stands for and that the most does: shares of the kept rain, of which a desert has no less than this, and some over.
    DAMP_LEAST: f32 = 0.38;
    DAMP_MOST: f32 = 1.53;
    DAMP_OVER: f32 = 0.52;
    DAMP_DESERT: f32 = 0.47;
    /// How many cells inside the margin of ice its weight is full. It is none as far beyond, and a half on the margin.
    ICE_REACH: f32 = 2.0;

    // A plant's word, from the low bits: height (sqrt-encoded), species, pitch, tint, uphill aspect.
    TALLEST: f32 = 150.0;
    HEIGHT_BITS: u32 = 12;
    SPECIES_BITS: u32 = 8;
    PITCH_BITS: u32 = 2;
    TINT_BITS: u32 = 6;
    ASPECT_BITS: u32 = 4;
    SPECIES_SHIFT: u32 = HEIGHT_BITS;
    PITCH_SHIFT: u32 = SPECIES_SHIFT + SPECIES_BITS;
    TINT_SHIFT: u32 = PITCH_SHIFT + PITCH_BITS;
    ASPECT_SHIFT: u32 = TINT_SHIFT + TINT_BITS;

    // Plant placement.
    PITCH_STEP: f32 = std::f32::consts::PI / 15.0;
    BOULDER_BURIAL: f32 = 0.20;
    PLANT_STEP: usize = 2;

    // Bedrock and what lies on it. Metres between the greatest joints, how far a joint strays from even spacing, as a share of it, and the share
    // of every other joint below the greatest, in 1/65536, that never opened. Two blocks are one there.
    PANEL: f64 = 128.0;
    STRAY: f64 = 0.72;
    CLOSED: u32 = 27000;
    /// The grade at which the faces of beds stand, and how much rubble heaps up on the treads between them, unless waves keep these clean.
    RISER: f32 = 2.5;
    HEAPED: f32 = 0.6;
    /// By how much gentler a slope can be on which single blocks already stand out of the turf.
    EARLY: f32 = 0.04;
    /// How much steeper turf and roots hold their soil in a wet, mild climate than thin growth does.
    TURF_HOLD: f32 = 0.17;
    /// How much steeper yet the growth of warm, wet lands holds it, which clothes all but cliffs.
    ROOT_HOLD: f32 = 3.5;
    /// How much steeper dwarf shrubs hold it where winters are hard.
    HEATH_HOLD: f32 = 0.3;
    /// °C by which snow fares better on a slope that faces the pole, and more the steeper that is, and worse on one that faces the sun; and how much
    /// steeper than elsewhere wet heights hold it.
    SHADE_COOLS: f32 = 1.5;
    CLINGS: f32 = 1.24;
    /// The slopes between which ice begins to tear and has torn all over, and metres that its surface falls from one crevasse to the next.
    STRAIN: [f32; 2] = [0.09, 0.45];
    ICE_FALL: f32 = 5.5;
    /// No ground lies lower under open sky, in metres.
    LOWEST_GROUND: f64 = -430.0;

    // Model variant flags.
    FLAG_ROCK: u32 = 1 << 0;
    FLAG_ACCENT_SHOOT: u32 = 1 << 1;
    FLAG_REGIONAL_TINT: u32 = 1 << 2;
    FLAG_SCAN: u32 = 1 << 3;
    FLAG_BROADLEAF: u32 = 1 << 4;
    FLAG_LOBED: u32 = 1 << 5;
    FLAG_NEEDLES: u32 = 1 << 6;
    SCAN_SHIFT: u32 = 8;

    /// Of a cluster within its model, in an id. All of them set name a picture.
    CLUSTER_BITS: u32 = 15;

    // A cluster's counts, from the low bits: corners or voxels, triangles, surface flags.
    CLUSTER_ELEMENT_BITS: u32 = 10;
    CLUSTER_TRIANGLE_BITS: u32 = 8;
    CLUSTER_UV: u32 = 1 << 18;
    CLUSTER_LEAF: u32 = 1 << 19;
    /// Its leaves are the kites of twigs.
    CLUSTER_SPRIG: u32 = 1 << 20;
    /// The trunk and limbs of a broadleaf tree, which keep their own bricks.
    CLUSTER_WOOD: u32 = 1 << 21;
    CLUSTER_STEM: u32 = 1 << 22;
    /// Upper bound on leaf length or sprig width, the high bits of a positive float.
    CLUSTER_SPAN_SHIFT: u32 = 23;

    // Mesh shader output limits: a cluster's corners and triangles, a brick's voxels.
    MESH_VERTICES: usize = 64;
    MESH_TRIANGLES: usize = 124;
    BRICK_VOXELS: usize = 256;

    // A corner's part, which picks its colour.
    PART_BARK: u32 = 0;
    PART_LEAF: u32 = 1;
    PART_SHOOT: u32 = 2;
    PART_ROCK: u32 = 3;

    // A corner's place, from the low bits: lattice X, lattice Y, light.
    // Its shade: lattice Z, an octahedral normal with these bits an axis, part, sway.
    CORNER_GRID_BITS: u32 = 14;
    CORNER_NORMAL_BITS: u32 = 6;
    CORNER_PART_BITS: u32 = 2;
    CORNER_LIGHT_BITS: u32 = 4;
    CORNER_SWAY_BITS: u32 = 4;
    CORNER_MAX: u32 = (1 << CORNER_GRID_BITS) - 1;
    CORNER_LIGHT_SHIFT: u32 = 2 * CORNER_GRID_BITS;
    CORNER_NORMAL_SHIFT: u32 = CORNER_GRID_BITS;
    CORNER_PART_SHIFT: u32 = CORNER_NORMAL_SHIFT + 2 * CORNER_NORMAL_BITS;
    CORNER_SWAY_SHIFT: u32 = CORNER_PART_SHIFT + CORNER_PART_BITS;

    // The seed of a leaf or a twig, as two corners. The first is that of its foot, whose place ends in the part and a mark that a leaf is worn or a
    // twig a comb, and whose shade ends in light. The next has the way to its tip, its length in halvings and sway, then its turn about that way,
    // width, bulge and light at the tip.
    SEED_PART_SHIFT: u32 = 2 * CORNER_GRID_BITS;
    SEED_MARK_SHIFT: u32 = SEED_PART_SHIFT + CORNER_PART_BITS;
    SEED_LIGHT_BITS: u32 = 5;
    SEED_LIGHT_SHIFT: u32 = CORNER_NORMAL_SHIFT + 2 * CORNER_NORMAL_BITS;
    SEED_WAY_BITS: u32 = 10;
    SEED_LENGTH_SHIFT: u32 = 2 * SEED_WAY_BITS;
    SEED_SWAY_SHIFT: u32 = SEED_LENGTH_SHIFT + 8;
    SEED_WIDTH_SHIFT: u32 = 8;
    SEED_WIDTH_BITS: u32 = 7;
    SEED_SAG_SHIFT: u32 = SEED_WIDTH_SHIFT + SEED_WIDTH_BITS;
    SEED_SAG_BITS: u32 = 6;
    SEED_TIP_SHIFT: u32 = SEED_SAG_SHIFT + SEED_SAG_BITS;

    // A tapered shoot. The ends carry its width and the offset of the middle from their midpoint.
    STEM_BITS: u32 = (32 - CORNER_GRID_BITS) / 2;
    STEM_RINGS: usize = 5;
    STEM_CORNERS: usize = 3 * STEM_RINGS;
    STEM_FACES: usize = 6 * (STEM_RINGS - 1);
    STEM_TAPER: f32 = 2.0 / 7.0;

    // A voxel's place: its centre on each axis, in steps of a cell, then coverage and the length of
    // its mean normal. Its shade: an octahedral normal, the shares of bark and of shoot, light, sway.
    VOXEL_CENTRE_BITS: u32 = 7;
    VOXEL_STEP_BITS: u32 = 3;
    VOXEL_COVER_BITS: u32 = 6;
    VOXEL_LENGTH_BITS: u32 = 5;
    VOXEL_NORMAL_BITS: u32 = 8;
    VOXEL_SHARE_BITS: u32 = 3;
    VOXEL_LIGHT_BITS: u32 = 5;
    VOXEL_SWAY_BITS: u32 = 5;
    VOXEL_COVER_SHIFT: u32 = 3 * VOXEL_CENTRE_BITS;
    VOXEL_LENGTH_SHIFT: u32 = VOXEL_COVER_SHIFT + VOXEL_COVER_BITS;
    VOXEL_BARK_SHIFT: u32 = 2 * VOXEL_NORMAL_BITS;
    VOXEL_SHOOT_SHIFT: u32 = VOXEL_BARK_SHIFT + VOXEL_SHARE_BITS;
    VOXEL_LIGHT_SHIFT: u32 = VOXEL_SHOOT_SHIFT + VOXEL_SHARE_BITS;
    VOXEL_SWAY_SHIFT: u32 = VOXEL_LIGHT_SHIFT + VOXEL_LIGHT_BITS;

    // A bark vertex's mapping: the turn around its limb, then the arc length along it and its girth,
    // each a share of a span in model heights. The girth's field holds the square root of its share,
    // which resolves a twig and still spans a lying log.
    BARK_TURN_BITS: u32 = 8;
    BARK_ARC_BITS: u32 = 14;
    BARK_GIRTH_BITS: u32 = 10;
    BARK_ARC_SHIFT: u32 = BARK_TURN_BITS;
    BARK_GIRTH_SHIFT: u32 = BARK_ARC_SHIFT + BARK_ARC_BITS;
    BARK_ARC_SPAN: f32 = 8.0;
    BARK_GIRTH_SPAN: f32 = 5.0;

    // A reed vertex's mapping: its place across the blade, along it, and where the blade dries.
    RIBBON_BITS: u32 = 8;

    // A leaf's kite: how far past the scan's margin its widest corners reach, and the fifteenth of its
    // length where they lie.
    LEAF_REACH: f32 = 1.6;
    LEAF_WAIST: u32 = 7;

    // Pictures round a tree. Coverage and depth, snow and its load, then half-size normals, light and wood.
    VIEW_TURNS: u32 = 16;
    VIEW_RINGS: u32 = 4;
    VIEW_RISE: f32 = 1.08;
    VIEW_SIDE: u32 = 1024;
    VIEW_WIDE: u32 = 128;
    VIEW_HIGH: u32 = 256;
    VIEW_LEVELS: u32 = 6;
    VIEW_LAYERS: u32 = 5;

    /// What the bytes of the climate map span, in °C at sea level, in m/yr and in metres above the sea. Rain is the square of its byte's share.
    COLDEST: f32 = -40.0;
    WARMEST: f32 = 45.0;
    WETTEST: f32 = 6.0;
    LOWEST: f32 = -2500.0;
    HIGHEST: f32 = 7000.0;

    // The host wraps cloud positions at this period.
    CLOUD_PERIOD: f64 = 32768.0;
}

/// The `bits` of `word` that start at `shift`.
#[inline(always)]
pub fn field(word: u32, shift: u32, bits: u32) -> u32 { word >> shift & (1 << bits) - 1 }
