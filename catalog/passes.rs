//! Sizes, lists and records of the passes that draw a frame, shared by the engine, the GPU layer in C and Slang. No model or tile
//! depends on them.
use super::wire::{consts, records};
use super::{biome, layout, tint};

/// What each name of `--light` stands for.
pub const LIGHTS: [(&str, u32); 8] = [
    ("raster", GATHER_NONE), ("paths", LIGHT_FULL - GATHER_CACHE + GATHER_PATHS), ("cache", GATHER_CACHE), ("canopy", RAYS_CANOPY), ("streamed", RAYS_STREAMED),
    ("selective", RAYS_SUN | RAYS_MIRROR), ("full", LIGHT_FULL), ("check", RAYS_CHECK),
];

consts! { DEFINES:
    // Listings a side at each level around the eye, and how the rasters of terrain are chosen.
    DIRECTORY_SIDE: usize = 32;
    SHARPER: f64 = 4.0;
    GRAZING: f64 = 8.0;

    // Sun and sky.
    SUN_ANGLE: f32 = 0.00465;
    /// Its illuminance past the air.
    SUNLIGHT: f64 = 120_000.0;
    SUN_LEVELS: usize = 7;
    /// Metres that the low sheets rise above their base.
    SHEETS: f32 = 3500.0;
    SKY_SIDE: u32 = 384;
    SKY_ROWS: u32 = 108;

    // A tile packs its quarter, level, open ocean flag and parent layer from low to high.
    SLAB_LAYER_BITS: u32 = 16;
    TILE_QUARTER_BITS: u32 = 2;
    TILE_PARENT_SHIFT: u32 = 8;
    TILE_OCEAN: u32 = 1 << (TILE_PARENT_SHIFT - 1);
    OCEAN_DEPTH: i32 = 64;

    // A cliff stands upright at this pitch step, and its foot is this share of its height below its middle.
    CLIFF_PITCH: u32 = 2;
    CLIFF_LIFT: f32 = 0.5;
    ROCK_SETTLE: f32 = 0.5;

    // The plant passes' view index of the camera; the sun's levels follow it.
    CAMERA: u32 = 0;

    // Culling of plants.
    SLAB_BITS: u32 = 2 * (layout::TILE_BITS - 1);
    CHUNK: u32 = 64;
    CULL_ROW: u32 = 1024;

    // Capacity of the cluster lists that the plant passes fill.
    PAIRS: u32 = (12 << 20) + 2 * (1 << 18) + 3 * (1 << 16);

    // The skyline of the terrain around the eye, by direction and by rings, of which each octave of the distance has some.
    SKYLINE_WAYS: u32 = 2048;
    SKYLINE_RINGS: u32 = 128;

    // Screen passes.
    DEPTH_TILE: u32 = 64;
    /// Pixels a side of the finest squares of the depth horizon. Each level after it has twice as wide ones, up to `DEPTH_TILE`.
    HORIZON_CELL: u32 = 4;
    HORIZON_LEVELS: u32 = 5;
    RESOLVE_SIDE: u32 = 16;
    RESOLVE_ROW: u32 = 64;
    MATERIAL_SIDE: u32 = 2048;

    // Ground cover, and the light around the eye.
    GRASS_SHADOW_SIDE: u32 = 2048;
    GRASS_SHADOW_WIDTH: f32 = 16.0;
    GRAVEL_RANGE: f32 = 17.0;
    LITTER_RANGE: f32 = 9.0;
    LIGHT_SIDE: u32 = 96;
    LIGHT_LIFT: f32 = 6.0;
    /// Groups that share a tree of many clusters.
    CROWN_PARTS: u32 = 8;

    // How surfaces take their light. A gather traces rays from the visible pixels, and each flag adds to any of them.
    GATHER_NONE: u32 = 0;
    /// Paths from the pixels, which a still view sums up.
    GATHER_PATHS: u32 = 1;
    /// The light that cells of the world keep.
    GATHER_CACHE: u32 = 2;
    GATHER_BITS: u32 = 3;
    /// The sun near the eye, over the whole of its disc.
    RAYS_SUN: u32 = 1 << 3;
    /// Mirrors in water and on wet ground.
    RAYS_MIRROR: u32 = 1 << 4;
    /// Shows what rays from the eye meet.
    RAYS_CHECK: u32 = 1 << 5;
    /// The sun and the light of the land for the whole day, which each tile works out once.
    RAYS_STREAMED: u32 = 1 << 6;
    /// Probes that look through leaves as through a mist, and past them along rays.
    RAYS_CANOPY: u32 = 1 << 7;
    /// All but `GATHER_PATHS`, which the world opens with.
    LIGHT_FULL: u32 = GATHER_CACHE | RAYS_SUN | RAYS_MIRROR | RAYS_STREAMED | RAYS_CANOPY;
    /// Probes a side of the two grids around the eye, half as many up, and metres between those of the first. The second has four times that.
    PROBE_SIDE: u32 = 48;
    PROBE_STEP: u32 = 2;
    /// Times of day at which tiles keep the light of the land, and texels a side of the hours of its sun.
    DAY_KNOTS: u32 = 8;
    SPAN_SIDE: u32 = 133;
    /// Metres around the eye within which rays meet the plants of each size class.
    RAY_RANGE: [f32; 6] = [3000.0, 1000.0, 420.0, 160.0, 50.0, 0.0];
    /// Instances that rays can meet, and models by variant, each at three sizes.
    RAY_INSTANCES: u32 = 1 << 18;
    RAY_MODELS: u32 = 1152;
    /// Cells of terrain to a side of the squares that rays meet.
    RAY_STRIDE: u32 = 4;
    /// Cells of the world that can keep light, a power of two, and pixels a side of the squares of which one asks for its cell in each frame.
    LIGHT_CELLS: u32 = 1 << 21;
    CELL_SQUARE: u32 = 8;
    /// The bits that count frames in the time that cells go by.
    CLOCK_FRAMES: u32 = 22;

    /// Metres to the plane where the view begins.
    NEAR: f32 = 0.1;
    // Plant shadow clipmap: texels a side, metres of depth, and the lowest sun that casts.
    SUN_SIDE: u32 = 2048;
    SUN_DEPTH: f64 = 65536.0;
    MIN_SUN_Z: f64 = 0.03;

    // Words of the plant draw buffer: a counter per list, three statistics, how much of each list the first pass drew, a command per
    // list, then one that reduces the depth for the next frame.
    LEAF_LIST: u32 = 4;
    MOSS_LIST: u32 = 5;
    /// What is so near that it opens into finer parts than the models store: sprays and leaves, then triangles.
    OPEN_LIST: u32 = 6;
    DICE_LIST: u32 = 7;
    VIEW_LIST: u32 = 8;
    CUT_LIST: u32 = 9;
    /// What the first pass finds hidden waits for the second: whole plants and clusters.
    HELD_LIST: u32 = 10;
    HIDDEN_LIST: u32 = 11;
    LISTS: u32 = 12;
    INSTANCE_COUNT: u32 = LISTS;
    TRIANGLE_COUNT: u32 = LISTS + 1;
    VOXEL_COUNT: u32 = LISTS + 2;
    /// Not zero if a conifer under snow is far enough off for a picture.
    LADEN_COUNT: u32 = LISTS + 3;
    LIST_BEGINS: u32 = LISTS + 4;
    DISPATCH_BASE: u32 = LIST_BEGINS + LISTS;
    /// Then the last pass, from one, that has a brick reach each `DEPTH_TILE` of the screen, in rows of this many.
    BRICK_TILES: u32 = DISPATCH_BASE + 3 * (LISTS + 1);
    BRICK_TILE_ROW: u32 = 128;
    DRAWN: u32 = BRICK_TILES + BRICK_TILE_ROW * BRICK_TILE_ROW;
    /// After the lists, two rows of counters of the screen area that each plant won.
    AREA_BINS: u32 = 1 << 14;
    /// A view's placed plants and the slab index of each.
    PLACED: u32 = 1 << 19;
    SOURCES: u32 = DRAWN + 2 * AREA_BINS;

    // Resolve lists in pairs. The first three kinds are encoded in visibility.
    KIND_TERRAIN: u32 = 1;
    KIND_PLANT: u32 = 2;
    KIND_STONE: u32 = 3;
    KIND_CROWN: u32 = 4;
    KIND_GRAVEL: u32 = 5;
    KIND_MOSS: u32 = 6;

    // The ground by what it can hold: loose sand alone, snow alone, soil, that with rock, with snow too, soil and rock under
    // still water or beside it, and ice on water. These lay a surface.
    KIND_SAND: u32 = 7;
    KIND_SNOWFIELD: u32 = 8;
    KIND_MEADOW: u32 = 9;
    KIND_CRAG: u32 = 10;
    KIND_ALP: u32 = 11;
    KIND_BANK: u32 = 12;
    KIND_ICE: u32 = 13;

    // Soil and rock with waves or a river over them, all of it with snow, the bed of a deep lake, and the open sea.
    KIND_SHORE: u32 = 14;
    KIND_FROZEN: u32 = 15;
    KIND_SILT: u32 = 16;
    KIND_SEA: u32 = 17;

    // What the air passes draw on their own.
    KIND_LAKE: u32 = 18;
    KIND_SKY: u32 = 19;

    // Pixels of ground that keep the material of the frame before.
    KIND_KEPT_GROUND: u32 = 20;

    // Pixels of the sky that are due a march through the cumuli. The last kind has a layer to itself, for these are listed as sky too.
    KIND_CLOUD: u32 = 21;

    // A visibility id's first word holds the kind above its instance, or a flag for pre-shaded grass.
    KIND_SHIFT: u32 = 29;
    ID_GRASS: u32 = 1 << 31;

    // A plant drawn as a far point or a stone of the gravel.
    ID_LOOSE: u32 = 1 << 28;

    // Rows of biomes and then of tints that `lookCompute` bakes.
    LOOKS: u32 = (2 * biome::COUNT + tint::COUNT) as u32;

    // Dispatch shapes: threads a side of a compute group, or task groups per unit.
    PATCHES_PER_QUARTER: u32 = 4;
    SHADE_GROUP: u32 = 8;
    /// Probes of the light of the land along a side of a tile, one to a group.
    SHADE_PROBES: u32 = layout::N as u32 / SHADE_GROUP + 1;
    VOLUME_GROUP: u32 = 4;
    RIPPLE_GROUP: u32 = 8;
    LIGHT_INJECT_GROUP: u32 = 8;
    LIGHT_GATHER_GROUP: u32 = 4;
    GRAVEL_SIZES: u32 = 3;
    // Of loose stones around the eye that can open, for each size.
    LOOSE_CELLS: u32 = 16;
    DROP_VERTICES: u32 = 6;
    /// Where the pictures of conifers under snow are.
    PICTURES_AWAY: u32 = 0;
    PICTURES_MOVING: u32 = 1;
    PICTURES_THERE: u32 = 2;
    /// Texels a side of each of the two maps of the ground's relief.
    RELIEF_SIDE: u32 = 1024;

    // Water that is stirred and thrown about around the eye. Both maps wrap where they stand in the world, whose detail period their
    // widths divide.
    /// Texels a side of the waves on shallow water and of what has got wet, both equally fine, and metres that they span.
    WAKE_SIDE: u32 = 1024;
    WAKE_SPAN: f32 = 16.0;
    WET_SIDE: u32 = 2048;
    WET_SPAN: f32 = 32.0;
    /// Steps of the waves in a second.
    WAKE_RATE: u32 = 120;
    /// Drops in the air, those of them that surf and rapids throw up, and the units in which they leave their water.
    DROPS: u32 = 32768;
    SURF_DROPS: u32 = 4096;
    WET_UNIT: u32 = 4096;
    /// Flags of `Globals.splashing`.
    SPLASH_MAPS: u32 = 1;
    SPLASH_RAIN: u32 = 2;
    SPLASH_TRACKS: u32 = 4;
    /// Drops on the leaves within so many metres, those of them that can run and drip, how many places a frame tries for a new one, and
    /// leaves that can nod under them at once.
    BEADS: u32 = 8192;
    BEAD_RANGE: f32 = 2.6;
    RUNNERS: u32 = 2048;
    BEAD_TRIES: u32 = 1024;
    LEAF_BENDS: u32 = 4096;
    /// Blows on water or ground that a frame can deal.
    BLOWS: usize = 4;

    // The open sea: modes a side of each band of waves, the swell and then what the wind raises, and how many times each band's tile fits in
    // `DETAIL_PERIOD`. No two share a factor, so that their repeats never line up.
    SEA_SIDE: u32 = 256;
    SEA_BANDS: u32 = 5;
    SEA_REPEATS: [u32; SEA_BANDS as usize] = [1, 2, 11, 61, 337];
    /// The sheets of its foam and of its ice, and texels a side of each.
    FOAM_SHEETS: u32 = 5;
    FOAM_SIDE: u32 = 1024;
    /// The coast around the eye: texels a side of each of its maps, which grow fourfold from cells of half a metre, and how many there are.
    COAST_SIDE: u32 = 1024;
    COASTS: u32 = 7;
    /// Passes that carry the nearest shore to every texel, and those that carry the swell across a map of every fourth.
    COAST_SPREADS: u32 = 11;
    COAST_BENDS: u32 = 40;
    /// Three words to a texel of each map, then the work on one: three to a texel, and five to every sixteenth.
    COAST_WORDS: u32 = COAST_SIDE * COAST_SIDE / 16 * (48 * COASTS + 53);
    /// Light that waves focus on a bed: texels a side, and layers that each lie twice as deep as the one before.
    CAUSTIC_SIDE: u32 = 256;
    CAUSTIC_LAYERS: u32 = 6;
    /// The band of the sea whose waves focus it.
    CAUSTIC_BAND: u32 = 3;
    /// Pieces of a stroke of lightning: those of its trunk, its branches, and those of each.
    BOLT_TRUNK: u32 = 256;
    BOLT_BRANCHES: u32 = 28;
    BOLT_TWIG: u32 = 40;

    // Texture sizes in texels.
    TRANSMITTANCE_WIDTH: u32 = 256;
    TRANSMITTANCE_HEIGHT: u32 = 64;
    SKY_TABLE: u32 = 32;
    AERIAL_SIDE: u32 = 32;
    NOISE_SIDE: u32 = 64;
    CIRRUS_SIDE: u32 = 2048;
    CUMULUS_SIDE: u32 = 512;
    CUMULUS_LAYERS: u32 = 80;
    CLOUD_SHADOW_SIDE: u32 = 768;
    SHEET_SHADOW_SIDE: u32 = 512;
    DOME_SIDE: u32 = 512;
    GALAXY_WIDTH: u32 = 2048;
    GALAXY_HEIGHT: u32 = 512;
    DOME_STRIPS: u32 = 16;
    TONES_WIDE: u32 = 32;
    TONES_HIGH: u32 = 18;
    TONES_DEEP: u32 = 20;
    SKY_GROUP: u32 = 8;
    FOG_SCALE: u32 = 3;
    /// How much coarser plants are drawn once water has fewer pixels shaded as well.
    LATE: f32 = 1.5;

    // Texture encodings: the fog ceiling in metres, and rivers in metres a second and in texels, whose roots are stored.
    FOG_CEILING_BIAS: f32 = 512.0;
    FOG_CEILING_RANGE: f32 = 8192.0;
    /// The extinction per metre of full mist, and how far it stands over the lowest ground of its hollow, in metres.
    FOG: f32 = 0.012;
    FOG_DEEP: f32 = 80.0;
    RAG_REACH: f32 = 40000.0;
    FLOW_SPEED: f32 = 8.0;
    FLOW_REACH: f32 = 1600.0;

    // Rain turns to snow between these temperatures.
    SLEET: f32 = 1.5;
    SNOWFALL: f32 = -0.5;
    /// Flakes drawn for each drop the same precipitation would bring as rain.
    FLAKES_PER_DROP: f32 = 4.0;

    // The host wraps animation seconds and detail positions at these periods.
    ANIMATION_PERIOD: f64 = 600.0;
    DETAIL_PERIOD: f64 = 1024.0;
    /// The rasters of so many terrain layers stand in a column in one layer of an image, whose rows drivers round up to 128.
    STACK: u32 = 32;
    /// Texels a side of the map of the weather, of which each layer tells something else.
    WEATHER_MAP: usize = 256;
    /// Metres a second that it can hold.
    WEATHER_WIND: f32 = 40.0;
    /// Metres up that it can hold.
    WEATHER_BASE: f32 = 8192.0;
    FOG_LAYERS: usize = 4;
    /// The metres that air climbs for each over the ground, at most: before a steeper slope it begins to sooner.
    CLIMBS: f32 = 0.8;

    // Names of their own in the shaders.
    FLOW_SIDE: usize = FLOW;
    FOG_SIDE: f64 = FOG_MAP as f64 * FOG_CELL;
}

// What the engine and the GPU layer agree on and the shaders never see.
consts! { OWN:
    /// Terrain layers, plant slabs, chunks a view can list, and terrain tiles a frame may upload.
    LAYERS: u32 = 1024;
    SLABS: u32 = 1024;
    CHUNKS: u32 = 1 << 18;
    UPLOADS: u32 = 16;
    LISTINGS: usize = (layout::MAX_LEVEL as usize + 1) * DIRECTORY_SIDE * DIRECTORY_SIDE;
    /// Flow texels span `FLOW_CELLS` cells, with a one-texel border on every side.
    FLOW_CELLS: usize = 4;
    FLOW: usize = layout::N / FLOW_CELLS + 2;
    /// Lights local to the camera fade out between these heights above the ground, in metres.
    LIGHTS_FULL: usize = 32;
    LIGHTS_NONE: usize = 56;
    /// Metres over the ground within which anybody sees a drop.
    SPLASH_HEIGHT: f64 = 12.0;
    WEATHER_LAYERS: usize = 4;
    /// Texels a side of the map of the fog's ceiling, of which each layer spans four times as much as the one before.
    FOG_MAP: usize = 256;
    /// Metres of the sheet to a texel of the first layer.
    FOG_CELL: f64 = 64.0;
    /// What an `Event` tells. `state` is 1 for a press or a gain, 0 for a release or a loss, 2 for a key's repeat.
    EVENT_CLOSE: u32 = 0;
    EVENT_FOCUS: u32 = 1;
    /// `code` is the evdev code of the key's place on the keyboard, `text` the character it types or 0.
    EVENT_KEY: u32 = 2;
    /// `code` is the evdev code of the button.
    EVENT_BUTTON: u32 = 3;
    /// The cursor is at a pixel.
    EVENT_POINT: u32 = 4;
    /// The captured mouse moved by `x` and `y` counts.
    EVENT_TURN: u32 = 5;
    /// The wheel turned `y` notches away from the hand.
    EVENT_SCROLL: u32 = 6;
    WEATHER_BYTES: usize = 4 * WEATHER_MAP * WEATHER_MAP;
    SLAB_PLANTS: usize = 1 << SLAB_BITS;
    BINDINGS: usize = 153;
}

records! { RECORDS:
    /// Per-frame uniforms. Positions are those of the eye's map unless noted, which prelude.slang tells of. `gpu_draw` sets what the
    /// frame takes from the ones before it: the fields that default to zero, but for the chart's.
    Globals {
        view_proj: [[f32; 4]; 4],
        /// From straight places about the eye of this frame to the screen of the one before.
        previous_view_proj: [[f32; 4]; 4],
        /// View axes scaled to the edge of the frustum at unit distance.
        right: [f32; 3],
        /// Radians subtended by one pixel.
        pixel_angle: f32,
        up: [f32; 3],
        /// Fades lights local to the camera as it leaves the ground.
        local_light: f32,
        forward: [f32; 3],
        /// How much coarser than their measure plants are cut, up to twice, so that the frame lasts no longer than it may.
        ease: f32,
        /// Where the eye lies on the sheet, wrapped every `CLOUD_PERIOD`, and its altitude.
        eye: [f32; 3],
        /// Elevation of the ground or water under the camera.
        floor_height: f32,
        sun: [f32; 3],
        /// Animation seconds, wrapped every `ANIMATION_PERIOD` and held at zero for a capture.
        time: f32,
        /// Metres that the eye has moved since the previous frame.
        motion: [f32; 3],
        previous_time: f32,
        /// Eye relative to the origin of the cached grass shadow.
        grass_shadow_eye: [f32; 3],
        grass_shadow_strength: f32,
        /// Target size in pixels.
        screen: [f32; 2],
        /// Sub-pixel offset of this frame, in pixels.
        jitter: [f32; 2],
        jitter_index: f32,
        /// One when the previous frame can be reprojected.
        history: f32,
        /// Seconds of wind and animation since the previous frame.
        time_step: f32,
        humidity: f32,
        morph_start: f32,
        morph_scale: f32,
        /// Terrain draw distance in tile widths.
        terrain_range: f32,
        /// Tree draw distance in metres.
        tree_range: f32,
        /// Metres per second.
        wind: [f32; 2],
        /// Metres of the sheet that the clouds have drifted.
        cloud_drift: [f32; 2],
        /// The way that gusts roll, in eighths. `gusts` is their strength, which fades while the wind veers.
        gust_way: [f32; 2],
        /// The middle of the weather map and its side, in metres of the eye's map, and the middle of the fog maps in metres of the sheet.
        weather_centre: [f32; 2],
        fog_centre: [f32; 2],
        weather_side: f32,
        /// Metres from the base of the low clouds to the highest tops within sight.
        cloud_deep: f32,
        /// How brightly lightning lights the clouds from within.
        flash: f32,
        /// One while the weather map holds clouds.
        weather_on: f32,
        /// The greatest extinction per metre of mist within sight, and that at the eye.
        mist: f32,
        fog: f32,
        /// Share of a downpour.
        precipitation: f32,
        snow: f32,
        dust: f32,
        /// Diurnal temperature offset in °C.
        warmer: f32,
        /// Smoothed land elevation under the camera.
        land_level: f32,
        /// The Earth's radii to a pixel, zero while the chart is closed, and what lies in its middle, in radians north and east.
        chart_scale: f32,
        chart_centre: [f32; 2],
        /// Where the eye lies in the root tile.
        root_uv: [f32; 2],
        /// Where the eye lies on the sheet, wrapped every `DETAIL_PERIOD`: the origin of what is fixed to the ground.
        detail_origin: [f32; 2],
        /// Metres that the eye has travelled along its axes, wrapped every `DETAIL_PERIOD`: the origin of what moves on its own, such as waves.
        travelled: [f32; 2],
        /// One while the chart shows the weather.
        chart_weather: f32,
        /// Draw distance of the shorter trees in metres.
        canopy_range: f32,
        /// The eye's map to sheet metres and back: two complex polynomials of four powers from the first on, two to a vector.
        lattice: [[f32; 4]; 2],
        unlattice: [[f32; 4]; 2],
        /// The eye's axes turned to those of the fixed stars. The last row is the Earth's north pole, and how far the Earth has turned.
        stars: [[f32; 4]; 3],
        /// From straight places about the eye to those of the frame in which the world that rays meet was built.
        world: [[f32; 4]; 3],
        /// A gather and flags of `RAYS_*`.
        rays: u32,
        /// Counts frames since a restart of the film.
        frame_index: u32,
        /// Seconds that the splashes around the eye move on, which a scripted walk also counts.
        splash_step: f32,
        /// Flags of `SPLASH_*`.
        splashing: u32,
        /// One where surf or rapids can be near the eye.
        surf: f32,
        /// Whether the pictures of conifers under snow are there.
        pictures: f32,
        /// Metres that the eye has moved east and north since they were last brought up to date.
        splash_shift: [f32; 2],
        /// The first of the drops that this frame's blows throw up, and a seed for them.
        first_drop: u32,
        splash_seed: u32,
        gusts: f32,
        /// Metres to a sheet metre at the eye.
        scale: f32,
        /// The sole of each foot that comes down and how many drops it can throw up, or none for a body that wades.
        blows: [[f32; 4]; BLOWS],
        /// Its velocity, and how wet it is.
        blow_ways: [[f32; 4]; BLOWS],
        /// Where the eye lies in the noise of the clouds, wrapped every `CLOUD_PERIOD`, and the way of the sheet's axis in it.
        cloud_axes: [f32; 4],
        /// Where the last lightning struck, east and north of the eye, the seed of its path, and how brightly it glows.
        bolt: [f32; 4],
        /// The colour grade: slope, offset, power and shoulder, the first three before what else develops the film, which is the exposure, the
        /// saturation, and how much of its falloff the lens shows.
        grade: [[f32; 4]; 4],
        /// The middle of what is kept of the frame in UV, and the width and height of the frame at one metre.
        cut: [f32; 4],
        /// The first texel of each map of the coast, from the eye, and metres to a texel, or 0 for one that is not drawn. All of the sheet.
        coasts: [[f32; 4]; COASTS as usize],
        /// Altitude of the base of the low clouds.
        cloud_base: f32,
        /// Spread of the exposure from grain to grain of the film, in stops.
        grain: f32,
        /// How far the north is into its winter, from 0 at the height of its summer.
        winter: f32,
        /// How the north cools: 0 in its spring, 1 in its autumn.
        cooling: f32,
        /// The illuminance past the air of what stands at `sun`, which is the Moon once that outshines the dusk; the last tells how far it has come.
        lamp: [f32; 4],
        /// The way to the Sun itself, wherever it stands.
        day: [f32; 3],
        /// Greatest cover of scud within reach of the eye.
        scud: f32,
        /// The way to the Moon, and the radius of its disc in radians.
        moon: [f32; 4],
        /// The eye's axes turned to those of the galaxy: towards its centre, along its turn and to its north pole.
        galaxy: [[f32; 4]; 3],
    }

    /// Push constant of the passes that draw a map of the coast.
    CoastStep {
        /// The first texel: its cell of the finest level, and where it lies from the eye in metres of the sheet.
        cell: [i32; 2],
        from: [f32; 2],
        map: u32,
        /// Of a pass that runs many times.
        turn: u32,
    }

    /// A drop in flight, or a dead one of no radius. Its place wraps every `DETAIL_PERIOD` east and north.
    Droplet {
        at: [f32; 3],
        radius: f32,
        velocity: [f32; 3],
        age: f32,
    }

    /// A drop on a leaf. The place on the scan of its leaf is what stays; where that is by the eye, the frame works out.
    Bead {
        /// The plant by its hash and by its place in the slabs, then the cluster above four bits for the leaf within it.
        plant: u32,
        instance: u32,
        leaf: u32,
        state: u32,
        spot: [f32; 2],
        radius: f32,
        /// Seconds since it landed, negative before.
        age: f32,
        at: [f32; 3],
        speed: f32,
        /// The way it runs or, in the air, its velocity.
        along: [f32; 3],
        /// How far its neck has given way, from 0 to 1.
        hang: f32,
        normal: [f32; 3],
        /// Metres since it last left a bead behind.
        trail: f32,
    }

    /// How far a leaf that drops have struck nods about its foot, in radians. The one after the last only counts beads.
    LeafBend {
        key: u32,
        angle: f32,
        rate: f32,
        /// The angle of the frame before.
        before: f32,
        /// What the beads of this frame add to its rate and to its load.
        push: i32,
        load: i32,
        /// The widest drop on it, by its radius in units of a 65536th of a metre above 16 bits for its number, and the volume that others
        /// bring it, in thousandths of a cubic millimetre. Of the frame before, and of this one.
        widest: u32,
        widening: u32,
        gain: i32,
        gained: i32,
    }

    /// A rounded box or, at a negative radius, a glyph. Pixels from the top left.
    Quad {
        low: [f32; 2],
        high: [f32; 2],
        uv_low: [f32; 2],
        uv_high: [f32; 2],
        /// Linear, not premultiplied.
        colour: [f32; 4],
        radius: f32,
        /// Width of an outline; zero fills the box.
        stroke: f32,
        pad: [f32; 2],
    }

    /// Written by the frame compute pass and read by every later one.
    FrameData {
        cam_sun: [f32; 3],
        /// One while ice can lie on the sea within sight.
        icy: f32,
        cam_sky: [f32; 3],
        post_scale: f32,
        post_gain: [f32; 3],
        post_contrast: f32,
        dome_gain: [f32; 3],
        /// One while a great fall is so near that its spray shows.
        falls: f32,
        /// Share of the light that the haze keeps, and its extinction per metre over the land.
        haze_tint: [f32; 3],
        haze: f32,
        /// The camera's light over that of clear weather.
        valley_gain: [f32; 3],
        aerosol: f32,
        /// How far the sky's light leans east and north, as shares of its light on level ground.
        sky_east: [f32; 3],
        /// The long-wave displacement under an eye at sea level, in metres.
        swell: f32,
        sky_north: [f32; 3],
        /// The depth to the zenith of the sea salt over the eye, in air that does not swell it.
        salt: f32,
        /// The lux that cells and probes count light in: those on level ground under a clear sky, so that they stay right while the day dims.
        ray_lux: f32,
        /// How far the light has changed with the sun and the weather since the start, wrapped every 128. What cells know goes down by e to that.
        light_way: f32,
        /// The time that cells go by: frames in the low bits, and above `CLOCK_FRAMES` of them `light_way` in eighths.
        cell_clock: u32,
        /// Stops by which a photographer prints the light of the hour brighter than that of a dull day.
        key: f32,
        /// The way to what shines, and the share of its light that the clouds over the region let through.
        lamp_way: [f32; 3],
        through: f32,
    }

    /// A quarter of a tile as it lies on the eye's map.
    TileInstance {
        /// A complex polynomial of the place on the quarter, from -1 to 1 across it.
        terms: [[f32; 2]; 6],
        /// Of the sea over the eye.
        z: f32,
        /// Metres to a cell at its middle.
        cell: f32,
        layer: u32 as "int",
        /// Quarter, level, open sea, then parent layer from bit eight.
        place: u32 as "int",
        tile: [u32; 2] as "int2",
    }

    /// A tile's line in the terrain directory.
    Listing {
        layer: u32,
        key: u32,
    }

    /// Push constant of the terrain shade pass.
    Shade {
        layer: u32,
        level: u32,
        tile: [i32; 2],
        top: f32,
        parent: u32,
        fresh: u32,
        /// Metres to a cell.
        cell: f32,
        /// The sun and the Earth's north pole from the tile's middle: along the sheet's axes there, and up.
        sun: [f32; 3],
        pad: u32,
        pole: [f32; 3],
        spare: u32,
    }

    PatchGrid {
        base_cell: [i32; 2],
        snap_offset: [f32; 2],
        patch_cells: i32,
        range: f32,
        cast: u32,
        scree: u32,
        /// Metres to a patch.
        size: f32,
        pad: u32,
    }

    /// What rays meet of a model or of a quarter of a tile: its structure, and its first face.
    RayModel {
        structure: [u32; 2],
        first: u32,
        pad: u32,
    }

    /// Push constant of the plant passes.
    PlantList {
        list: u32,
        view: u32,
        /// A view's chunks: their start and how many there are.
        first: u32,
        count: u32,
        /// The part of the spare sun map to draw: its columns, rows, column and row, a byte each. Zero for the whole of any other.
        part: u32,
        /// The first pass, the turn to the second or the second.
        stage: u32,
    }

    Chunk {
        first: u32,
        count: u32,
    }

    Slab {
        /// Where its plants stand on the eye's map: a complex polynomial of their sheet metres from the tile's south-west corner.
        terms: [[f32; 2]; 3],
        /// Of the sea over the eye.
        z: f32,
        range: f32,
        /// Sheet metres from the corner of its ground's tile, and to a cell of that.
        offset: [f32; 2],
        cell: f32,
        /// Ground layer in bits 0–15, size class above.
        place: u32,
    }

    SunLevel {
        right: [f32; 4],
        up: [f32; 4],
        depth: [f32; 4],
        texel: f32,
        reach: f32,
        layer: u32,
        pad: f32,
    }
}

// What the shaders never see.
records! { PRIVATE:
    /// Something that happened to the window, by `EVENT_*`.
    Event {
        kind: u32,
        code: u32,
        state: u32,
        text: u32,
        x: f32,
        y: f32,
    }

    /// The shadow levels that a frame redraws, and whether it gathers the light around the camera.
    Plan {
        /// Four planes for each cast. What it draws lies inside all of them.
        planes: [[f32; 4]; 8] as "float[]",
        casts: u32,
        /// Levels left out of date for a later frame.
        behind: u32,
        /// One when the frame needs the plants around the light probes.
        light: u32,
    }

    /// What the camera's plant passes drew in the last frame that has finished.
    Counts {
        plants: u32,
        clusters: u32,
        triangles: u32,
        voxels: u32,
        /// Not zero if a conifer under snow was far enough off for a picture.
        laden: u32,
    }
}
