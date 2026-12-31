# Architecture

Orogen shows the Earth of today at 1:1 scale without any trace of people: a planet that most would recognise. What has been measured lies in files, all finer detail is computed when it is needed, and the engine does nothing but draw that one world.

- **In scope:** a globe of terrain, water, dense vegetation, sky and weather, and how they sound; streaming; a camera that walks and flies, with collision; ground that people shape while the engine runs.
- **Out of scope:** buildings, characters, multiplayer, destruction, scripting.
- **Performance:** a solid 60 fps at native 4K on an RTX 5080. No frame over 16.6 ms, no upscaling.

## Layout

| Folder | Holds |
|---|---|
| `earth/` | The bake: finds waters, streams and climate from what is measured. |
| `worldgen/` | Reads the baked Earth and grows terrain tiles and plant placements from it. |
| `assets/` | Procedural plants and rocks, their clusters, packed CC0 scans, and sounds. |
| `catalog/` | What all share: biomes, species, GPU records and layouts, vector math, packing. |
| `engine/` | Streaming, weather, screens and the program in Rust; `shaders/` in Slang; `native/` for Vulkan and the window in C. |
| `source/earth/`, `tools/` | The baked Earth and the Vulkan SDK. Git ignores both. |
| `share.py`, `data.txt` | [Bring](#sharing) what is too big for git. |

One Rust crate without dependencies, and C where it meets Vulkan 1.4 and Wayland. Sound goes to the server through `libpulse-simple`. `engine/main.rs` is the root, and `engine/build.rs` compiles the C.

## The world

**Every tile is a function of its parent, of what is measured and shaped where it lies, and of one seed.** Any machine grows the same one, bit for bit.

### The sheet

The engine wants one flat plane of tiles, so the land is unfolded onto one: a conformal (Schwarz-Christoffel) map, on which shapes and angles hold everywhere, torn only through deep ocean. A metre of it is 0.84 to 1.19 metres of the ground over all land.

- It is a square of 2²⁵ m, X and Y in metres from its middle, Z up, the sea at 0. North lies another way at every place; [`sheet.rs`](worldgen/earth/sheet.rs) tells it, with the scale.
- No tile knows of the globe but by the scale and the way to the sun. The engine lifts what it draws onto the sphere.

### The pyramid of tiles

Generation, streaming, collision and drawing share one quadtree. A tile has 256 × 256 cells and a halo of 4 samples; its cells are 2^(17−L) m wide.

| Level | Cell | |
|---|---|---|
| L0–L10 | 131 km – 128 m | measured, at less detail; the sea floor ends at L8 |
| L11 | 64 m | the finest measured ground of all land, and its streams |
| L12–L15 | 32 – 4 m | cliffs, folds, runoff and channels |
| L16–L19 | 2 – 0.25 m | rock, soil, sand and snow in detail; every plant and stone |

A tile holds rasters (height, water level, ground weights, canopy), streams, and plants at the levels that carry a size class. Neighbours agree on every sample they share.

### What is measured

- **Ground** ([`layers.rs`](worldgen/earth/layers.rs)) is packed by [a wavelet](worldgen/earth/pack.rs) whose steps are as wide as the survey errs, and [finished as it is read](worldgen/earth/finish.rs): beds under the water, banks that hold it, smooth shores. At hundreds of [sights](earth/sights.txt) measured ground goes on below 64 m, down to 1 m, and fades into grown ground at the rim.
- **Water** is that of an Earth without people. Reservoirs are valleys again, dried-up lakes such as the Aral Sea are full, and canals, ponds, salt works and polders are gone.
- **Rivers** are [routed](earth/water.rs) over our own ground, so each runs down its valley and ends in a sea, a lake or a basin. Known courses guide the great ones. Runoff comes from the climate.
- **Maps** of 8 km to a pixel hold the climate, biomes, rock, sand, colour of bare ground, floods and salt of dry lands, and the mud, tannin and rock flour that waters carry.
- **Ice** is part of the measured ground. Mountain glaciers follow surveyed outlines at 64 m. The great ice sheets follow climate. Slope, height and snow refine both (`glaciers` in [`patch.rs`](worldgen/map/patch.rs), `keptIce` in `terrain.slang`).

### What is grown

From 64 m to 16 m [walls stand up](worldgen/walls.rs) along their steepest line, folds too small to be measured rise as rough as those around them, and [runoff cuts them](worldgen/relief/erosion.rs). From 16 m on each doubling refines the ground ([`detail.rs`](worldgen/amplify/detail.rs)): channels and falls, beds and joints of rock, dunes and ripples, snow that buries, drifts and slides. Measured shores and surveyed ground are kept.

Plants follow from the same fields ([`ecology/`](worldgen/ecology)). Climate, shade, slope, moisture and salt make a habitat, which soil, distant forest and single plants all read. Six cohorts recruit in order, from giants at L13 to ground cover at L19, each in the shade of the ones before. Coarse tiles keep only the density and height of stands, for the distant canopy.

### What is shaped

[`earth/shapes.txt`](earth/shapes.txt) lists ground as people shape it: ridges and valleys as lines, whose points tell a height and how steeply the ground falls to either side. [`shapes.rs`](worldgen/shapes.rs) cuts every tile from L12 on by them, after what was measured there, and nothing grows over it. A line takes some hundred bytes at any size, and is as sharp as the cells of each level.

### Determinism

- Worldgen runs on the CPU, without fast-math or FMA. Take `sin`, `exp`, `pow` and the like from `catalog/math.rs`, never from std, and mind the order of operations.
- Hashes are keyed by lattice coordinates. Outputs are integers (heights in mm). Threads split work, never results.
- Nothing that a tile holds comes from the GPU, whose results differ between cards.
- `target/orogen worldhash` rolls seven chains of tiles into one number, and `modelhash` all models. A refactor must keep both.

## Baking

`source/earth/` holds the Earth in [shelves](catalog/shelf.rs) of numbered records. A change adds its records and leaves the rest.

| File | GB | Holds |
|---|---|---|
| `measured` | 6.9 | source: ground every 64 m, waters as satellites saw them, the sea floor every 512 m |
| `fine` | 0.9 | source: the finer ground of the sights and outlines of glaciers |
| `books` | 0.2 | source: lakes and dams, river courses, climate, plants, rock, glaciers |
| `sheet` | 0.01 | source: how the globe unfolds |
| `tree` | 0.6 | baked: waters, the ground laid under and beside them, and every stream |
| `maps` | 0.02 | baked: the maps of 8 km to a pixel |
| `sums` | 0.1 | baked: what lets an edit find again only the streams that it changes. Only the bake reads it |

**No bake undoes what was made by hand.** Shapes are cut after it, as tiles grow. Edits are what it goes by. The surveys that people mended lie in `fine`, to which only `bake sight` writes, and that refuses every place that `sights.txt` calls `kept`. The sources cannot be made again from this repository; the release holds a copy.

`target/orogen bake` does what is due after a change to a rule or a list. `bake all` does everything in under five minutes, `bake STEP...` some steps, and `bake at LATITUDE LONGITUDE` tries a changed rule on one place in seconds. [`mod.rs`](earth/mod.rs) puts the steps together:

| Step | Modules | Finds |
|---|---|---|
| ground | `lakes` | valleys in place of reservoirs, and the lakes that people dried up |
| | `channels` | rivers that the survey lacks, most of them in the north, where the radar saw ice |
| | `weirs` | valleys in place of pools behind dams that no book lists |
| | `ponds` | dry ground in place of ponds, salt works and flooded fields, by their shape |
| | `flats` | flats of mud and salt in place of lakes that are seldom wet |
| | `banks` | waters no higher than their banks, and land between waters at different heights |
| | `stands` | the result for every tile and level |
| air | `rocks`, `hues`, `climate` | rock, colour of bare ground, tree and snow lines, biomes, rain, sand, seasons |
| streams | `water`, `lines`, `sums` | where water runs and how much, and smooth lines from that |
| floods | `plains`, `waters` | flood plains, salt pans, and what waters carry |

### Shaping the ground

No bake is needed. Save [`earth/shapes.txt`](earth/shapes.txt) while the engine runs, and the tiles about what changed grow again, from the coarsest on, each drawn until another takes its place: `reshape` in [`stream.rs`](engine/stream.rs). Its head tells how a shape is written. F3 marks the ground in the middle of the view as the next point, so that a crest can be drawn by flying along it. To match a photograph, follow the skill [`orogen-shape-ground`](.agents/skills/orogen-shape-ground/SKILL.md): its script turns pixels into points of a line.

### Editing the Earth

[`earth/edits.txt`](earth/edits.txt) lists what people know better than the rules, a line each: a verb, a place or the number of a lake, and why. `target/orogen ctl shot --auto OUT.png` bakes the patches around a new line in four seconds and shows them. Its streams follow 15 seconds later and the floods within a minute.

To add a sight, list it in [`earth/sights.txt`](earth/sights.txt), run `bake sight NAME`, which fetches it with `gdalwarp`, and then `bake`. Credit its source in [README.md](README.md#credits).

### Sharing

The Earth, the packed textures (`assets/**/*.bc`) and the sounds (`assets/sound/*.pcm`) are too big for git. [`data.txt`](data.txt) lists them in parts of 128 MB by their hashes, and a release on GitHub holds the parts under these names. So every commit names the Earth that it was made with, and a new bake uploads only the parts that it changed.

- `./share.py get`, which `play.sh` runs, fetches what is missing or newer. A file that was changed here, by a bake or a new sight, stays as it is.
- After a bake, a new sight or a new texture: `./share.py put`, and commit `data.txt`.
- `./share.py release MESSAGE` puts the last commit on the public repository as a single one, without the history before it. Its author is the account that `gh` knows, with the address that GitHub gives it.

## The engine

### A frame

The GPU drives itself, through a visibility buffer. `engine/shaders/orogen.slang` lists the passes in the order in which `gpu_draw` in `engine/native/gpu.c` records them.

1. Stream the tiles that the camera needs, and refresh sun maps and light probes as they are due.
2. Draw the terrain that no skyline hides.
3. Draw plants and rocks in two passes: first what the last frame's depth does not hide, then what that left out and this frame's depth shows after all.
4. Shade by indirect dispatch, one small shader for each kind of ground. Blocks of pixels take turns, and keep their surface or light in between.
5. Resolve water, sky, clouds, fog and rain.
6. Accumulate jittered samples and [develop](engine/shaders/post.slang) the picture as a landscape photograph: tones dodged and burnt, colours parted, AgX.

### Plants and rocks

| Distance | Drawn as |
|---|---|
| 0 – ~50 m | triangle clusters, of which the nearest open into finer ones |
| ~50 m – 8 km | voxel bricks in the same hierarchy ([`clod.rs`](assets/clod.rs)) |
| ~1.2 km – horizon | a canopy shell that fills in as the trees fade |

Snowy conifers and dead trunks give way to [pictures of themselves](assets/views.rs) in between.

**Seeds** ([`open.slang`](engine/shaders/open.slang), [`seeds.slang`](engine/shaders/seeds.slang)): twigs and leaves are stored as 16 bytes and grown on the GPU. A primitive that gets large on the screen opens into needles, blades, relief of bark, stone or ground, by pixels alone. An opening begins as what it replaces, so nothing pops, and edges are cut by their own length, so nothing cracks. `ease` raises every threshold when frames take too long.

### Ground

The mesh is the pyramid itself, morphed between levels. Each pixel blends the two levels nearest to its size. Ground weights choose [scans](assets/materials/manifest.toml), and [one layout of joints](catalog/joints.rs), mirrored in `joints.slang`, sets the steps of the terrain, the ledges and the faces of all bedrock. Below 128 m real stones, scree, litter and grass blades stand on it.

### Lighting

`--light NAME`, or L in the game, chooses a way. `LIGHTS` in [`passes.rs`](catalog/passes.rs) names them.

| Name | |
|---|---|
| `raster` | no rays: sun maps, terrain probes and a volume about the eye |
| `cache` | light from sky and surfaces kept in [cells of the world](engine/shaders/gather.slang), a hash table that one ray in 64 pixels feeds |
| `canopy` | grids of probes in the air, for grass, leaves and mist |
| `streamed` | each tile's light for the whole day, worked out once ([`day.slang`](engine/shaders/day.slang)) |
| `selective` | rays where sun maps are in doubt, in water and over wet ground |
| `full` | all of these together; the default |
| `paths` | path tracing, the reference that the others are checked against |

### Sky, weather and water

- **Weather** is a function of place and time alone ([`synoptic.rs`](engine/synoptic.rs)), so any hour can be visited. Lows, fronts, trades and the heat of the day lift the air, and the climate map says how much of that becomes rain.
- **Air and clouds:** scattering by lookup tables (Hillaire), cumulus and cirrus from [simulations](assets/sky/clouds.py), storm sheets and mountain clouds from the weather map.
- **Seasons and time:** the sun, the Moon and the [stars](assets/sky/stars.py) stand where they do in 2026. Snow, ice, leaves and grass follow the warmth of the date.
- **Sea:** five bands of waves by Fourier transform ([`ocean.slang`](engine/shaders/ocean.slang)). Maps of the coast tell how swell bends, breaks and foams ([`coast.slang`](engine/shaders/coast.slang)). Lakes, rivers and falls take their level and flow from the streams.
- **Colour of water** comes from the map of what it carries (`carriedAt` in [`water.slang`](engine/shaders/water.slang)), ice from the frost of the year so far ([`floes.slang`](engine/shaders/floes.slang)).

### Sound

[`sound.rs`](engine/sound.rs) tells each frame what the ear gets of the world as it is drawn, in some 20 µs, and a thread of its own mixes eleven loops to that.

- **Running water** is as loud as the work it does: how much flows, times how far it falls. Every stretch of a stream within 4 km counts, as a line that sounds. The lips of wide falls count apart.
- **Surf** comes from the coast found along 32 bearings, louder the wider the sea before it.
- **Wind** grows with its speed, in leaves where trees stand. **Rain** sounds by what it lands on, and snow does not.
- **Thunder** follows its flash by three seconds for each kilometre.
- What is far sounds duller, what lies to one side is louder in that ear, and thin air falls silent.

Pictures, benchmarks and servers are silent. Nor is anything heard over the map or while the window lacks the focus.

### Streaming and precision

- World positions are f64 on the CPU. The GPU sees camera-relative f32.
- A worker pool runs worldgen. The frame never waits, for a tile's parent is always resident.
- About the eye the sheet is laid on a stereographic map in metres, and from there each vertex is lifted onto the sphere. Light, shadows and rays all live in that one straight space.
- Built models are cached in `target/orogen-cache` by a hash of what they are made from.
- `pace` in [`frame.rs`](engine/frame.rs) cuts plants coarser once the GPU takes more than 14.6 ms. Where that falls short, water shades one pixel in four in place of two. Pictures always show everything.

### Frame times

Native 4K on the RTX 5080 with `full` light, in milliseconds from frame to frame, of which 60 fps allows 16.6. The camera turns, or flies at 150 m/s close over the land, for 10 s.

| View | Turning: median | 99 of 100 | longest | Flying: median | 99 of 100 | longest |
|---|---|---|---|---|---|---|
| Grand Canyon | 12.1 | 15.5 | 15.8 | 13.6 | 16.0 | 17.3 |
| Yosemite | 14.4 | 16.1 | 17.0 | 16.6 | 22.8 | 24.6 |
| Amazon | 13.6 | 17.2 | 17.7 | 18.2 | 22.8 | 23.3 |
| Sahara | 9.1 | 12.1 | 12.8 | 9.2 | 13.9 | 14.7 |
| Aletsch glacier | 11.2 | 14.9 | 15.2 | 12.3 | 15.7 | 16.5 |
| Faroes | 13.8 | 16.1 | 16.7 | 13.6 | 17.5 | 18.8 |

Fast flight low over dense forest misses 60 fps, for leaves that were not seen before must be shaded afresh. Elsewhere a frame now and then takes up to 2 ms too long.

## Where to change what

| Task | Start here |
|---|---|
| A biome's look | One function per biome in `engine/shaders/biomes.slang`; `tintLook` tints its plants. |
| Terrain of a biome | One row per biome in `worldgen/traits.rs`. |
| Where a species grows | Weights in `worldgen/ecology/palette.rs`, landform and stand in `habitat.rs`, spacing in `planting.rs`. |
| A plant's shape or look | Its grower under `assets/`; `engine/shaders/plant_material.slang`. Unusual ones have a `Form` in `catalog/species.rs`. |
| Grass, flowers, turf | `engine/shaders/grass.slang` near the eye, `swardAt` in `ground.slang` beyond. |
| What opens near the eye | `engine/shaders/open.slang`, `relief.slang` for the ground, `gravel.slang` for loose stones. `assets/seeds.rs` and `seeds.slang` change together. |
| Cliffs, boulders, scree | `catalog/joints.rs` with `joints.slang`, `catalog/rock.rs`, `rockLook` in `biomes.slang`; `rock.slang` shades bedrock, `stone.slang` placed stones, `moss.slang` what grows on both. |
| One dune, ridge or valley | Its lines in `earth/shapes.txt`. |
| Dunes, snow, small relief | `worldgen/amplify/detail.rs`, `worldgen/relief/dunes.rs`; `terrain.slang` and `ripple.slang` near the eye. |
| Rivers and falls in the ground | `worldgen/stream.rs`, `worldgen/falls.rs`. |
| Glaciers | `glaciers` in `worldgen/map/patch.rs`, `keptIce` in `terrain.slang`; `ice.slang` shades them. |
| A wrong lake, river or coast | A line in `earth/edits.txt`. |
| Lakes, beaches, surf, sea | `water.slang`, `ocean.slang`, `coast.slang`; `engine/native/splash.c` schedules them. |
| Splashes, wet marks, tracks, rain on leaves | `splash.slang`, `beads.slang`; `Walker::tread` in `engine/walk.rs`. |
| Sun, shade, indirect light | `light.slang`, `shading.slang`, `gather.slang`, `probes.slang`, `occlusion.slang`, `sun_shadow.slang`, `terrain_shade.slang`; `engine/native/world.c` and `rays.c` schedule them. |
| Sky, clouds, mist, night | `atmosphere.slang`, `sky.slang`, `clouds.slang`, `fog.slang`, `night.slang`. |
| Weather, wind, lightning | `engine/synoptic.rs` decides, `engine/weather.rs` maps; `weather.slang`, `wind.slang`. |
| The film | `temporal.slang` and `post.slang`; `engine/native/film.c`. |
| What is heard | `engine/sound.rs`; a sound itself in `assets/sound/sounds.json`, then `assets/sound/pack.sh`. |
| Menu, map, readout | `engine/screens.rs`, drawn through `canvas.rs`; input in `engine/native/window.c`. |
| Flight and walking | `Camera::step` in `engine/camera.rs`, `engine/walk.rs`. |
| A surface or rock scan | `assets/materials/manifest.toml` with `uv run assets/materials/pack.py`; `assets/scans/manifest.toml` with `uv run assets/scans/pack.py`, in the order of `SCANS` in `assets/rocks/cliffs.rs`. |
| GPU resources and passes | `catalog/shared.rs` for slots, `passes.rs` for a frame's records, `records.rs` and `layout.rs` for models, plants and ground, told once for Rust, C and Slang. |

**Add a plant**, as `OAK` does it: a row in `catalog/species.rs` (its order is the species ID), a grower beside `oak` in `assets/broadleafs.rs`, its name in `grow` in `assets/models.rs` with a seed of its own, and a weight in `canopy` in `worldgen/ecology/palette.rs`.

**Add a biome:** its ID in `catalog/biome.rs` and where it lies in `earth/climate.rs`; its rows in `worldgen/traits.rs`, `LAND` in `engine/atlas.rs` and `ZONE` in `catalog/rock.rs`; its function and case in `biomeLook` in `biomes.slang`. The build fails until all have it.

**Rust habits:** a 3-vector is a `V` from `catalog/simd.rs` whose fourth lane stays zero. Hot code takes eight lanes at once as a `W`, in plain loops, for `array::map` over registers often does not inline. Work splits through `catalog/par.rs`.

## Working on it

Skills in `.agents/skills/` go deeper: `orogen-hot-loop` for iterating in a running program, `orogen-visual-review` for pictures, `orogen-shape-ground` for giving a place the shape a photograph shows, `orogen-worldgen-assets` for terrain and flora, `orogen-vulkan-perf` for validation and benchmarks.

- `cargo check` takes a second, `./play.sh build` a few. `target/orogen shaders` compiles the shaders. `cargo test --release` checks that neighbouring tiles agree on their edges.
- `target/orogen ctl shot --auto POSE OUT.png` brings a running engine up to date with any edit, starting one if there is none, and takes a picture. The same pose always gives the same view.
- Measure with `--size 3840,2160 --bench 10` in place of a picture.
- Other agents share this machine. Put scratch files in a folder of `mktemp -d`, and map files of the Earth rather than reading them whole.

| View | Arguments |
|---|---|
| Grand Canyon | `--pos 36.0617,-112.1077,250 --look -14,-13` |
| Yosemite | `--pos 37.7157,-119.6770,40 --look 75,-4` |
| Everest from Gokyo | `--pos 27.9617,86.6833,60 --look 82,4` |
| Amazon | `--pos -3.1,-60.0,30 --look 60,-8` |
| Sahara | `--pos 30.9,7.5,60 --look 200,-8` |
| Serengeti | `--pos -2.35,34.80,12 --look 120,-3` |
| Milford Sound | `--pos -44.655,167.905,40 --look 315,4` |
| Faroes | `--pos 62.0756,-7.4210,328 --look 113,-27 --weather overcast --wind 215,10` |
| Aletsch glacier | `--pos 46.5,8.03,900 --look 200,-12` |
| Transantarctic Mountains | `--pos -77.6,162.5,800 --look 200,-10 --day 355` |
| The globe | `--pos 15,-20,12000000 --look 0,-90` |

**Feedback:** F2 in the game files a report as `feedback/NNN/`. Read `report.md`, `mark.png` and `shot.png`, reproduce it with the report's `View` line (`target/orogen ctl shot --auto VIEW /tmp/now.png`), fix it, take the same shot again, and move the folder to `feedback/done/`.
