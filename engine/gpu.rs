//! The window and the renderer, which `native` implements. There is one of each, and only the main thread may call
//! them, but for what says any thread.
use crate::catalog::{passes::*, records::*};

/// A function for each of C's. `name[T]` is a slice, which goes as its pointer and its length.
macro_rules! native {
    ($($(#[$doc:meta])* fn $name:ident = $c:ident($($a:ident $([$S:ty])? $(mut [$M:ty])? $(: $T:ty)?),*) $(-> $R:ty)?;)*) => { $(
        $(#[$doc])* pub fn $name($($a: $(&[$S])? $(&mut [$M])? $($T)?),*) $(-> $R)? {
            unsafe extern "C" { fn $c($($($a: *const $S, _: usize)? $($a: *mut $M, _: usize)? $($a: $T)?),*) $(-> $R)?; }
            unsafe { $c($($($a.as_ptr() as *const $S, $a.len())? $($a.as_mut_ptr() as *mut $M, $a.len())? $($a as $T)?),*) }
        }
    )* };
}

/// Sizes are in pixels.
pub mod window {
    use super::Event;
    native! {
        fn open = window_open(width: u32, height: u32, decorated: bool, fullscreen: bool);
        /// Waits up to `wait` milliseconds for something to happen, and returns how much of `events` it filled.
        fn poll = window_poll(events mut [Event], wait: u32) -> usize;
        /// The compositor may refuse, here as in `open`.
        fn resize = window_resize(width: u32, height: u32);
        /// The size of the screen, and whether the window's own is the compositor's to choose, as in fullscreen.
        fn screen = window_screen(size: &mut [u32; 2]) -> bool;
        /// Draws so many rows of pixels, which the compositor enlarges where the window has more. A free window takes that size. 0 is as many as the window has.
        fn resolve = window_resolve(rows: u32);
        /// A captured mouse turns and does not point. It is let go in the middle of the window.
        fn capture = window_capture(on: bool);
        fn fullscreen = window_fullscreen(on: bool);
        fn title = window_title(text[u8]);
    }
}

// A frame is `acquire`, `plan`, uploads, then `draw`.
native! {
    /// Opens the renderer on the open window and loads `assets/` under `root`. `pack` is from `shaders::compile`, `cache` what `pipelines` gave for it.
    /// Waits a while for others to leave `room` bytes of video memory.
    fn open = gpu_open(root[u8], vsync: bool, pack[u8], cache[u8], room: u64);
    fn reload_shaders = gpu_reload_shaders(pack[u8], cache[u8]);
    /// What the driver keeps of the present shaders' pipelines. Returns its size, for an empty `out` as well.
    fn pipelines = gpu_pipelines(out mut [u8]) -> usize;

    /// `layout::MAP` texels a side, south first: what `climateAt` in weather.slang and `carriedAt` in water.slang decode, and
    /// IDs. Then the seasons of the globe, which `seasonsOver` in floes.slang does.
    fn upload_maps = gpu_upload_maps(climate[u8], snows[u8], hues[u8], land[u8], waters[u8], seasons[u8]);
    /// Makes room for as many `variants` as every frame draws, as many `views` words of pictures, and bytes of geometry for `fill`.
    fn upload_model = gpu_upload_model(variants: usize, views: usize, geometry: usize);
    /// Keeps what rays are to meet of a variant, whose model has no seeds left. Any thread.
    fn mould = gpu_mould(variant: u32, model: &Variant, clusters[Cluster], corners[Corner], triangles[[u8; 3]], voxels[Voxel]);
    /// Copies a variant's model to video memory and returns the place of its first cluster. Any thread.
    fn fill = gpu_fill(clusters[Cluster], corners[Corner], triangles[[u8; 3]], voxels[Voxel]) -> u32;
    /// Stages the pictures of a tree, `at` words into those of all. Any thread. Once all are staged, `upload_views` uploads them.
    fn picture = gpu_picture(views[u64], at: usize);
    fn upload_views = gpu_upload_views(views: usize);
    /// Makes room for the pictures of so many conifers, each of which `fetch_picture` then takes. Any thread, while there are none.
    fn open_pictures = gpu_open_pictures(trees: usize);
    fn fetch_picture = gpu_fetch_picture(views[u64], tree: usize);
    /// Has the next frames upload them. Any thread.
    fn pictures_fetched = gpu_pictures_fetched();
    /// `PICTURES_AWAY`, `PICTURES_THERE`, or between the two.
    fn pictures = gpu_pictures() -> u32;
    /// Frees them once no frame uses them.
    fn drop_pictures = gpu_drop_pictures();
    /// The models as the shaders read them, once all are filled and before the first frame.
    fn upload_variants = gpu_upload_variants(variants[Variant]);
    /// The chart's picture of the sheet in sRGB, `side` texels a side, and the shares of it at which a grid of so many longitudes and half
    /// as many latitudes lies.
    fn upload_chart = gpu_upload_chart(rgba[u32], side: u32, places[f32], across: u32);
    fn upload_glyphs = gpu_upload_glyphs(coverage[u8], width: u32, height: u32);
    /// The next three are copied by the next frame, at most `UPLOADS` tiles (a full chain on a jump) and as many slabs.
    fn upload_tile = gpu_upload_tile(layer: u32, heights[[i32; 2]], ground[u32], canopy[u16], flow[[u16; 4]]);
    fn upload_plants = gpu_upload_plants(slab: u32, plants[Plant]);
    /// An empty map stays as it is.
    fn upload_weather = gpu_upload_weather(map[u8], fog[u16]);
    /// Redraws the shadows that reach a box, whose ground or plants have changed. It counts in the metres of `plan`'s `eye`.
    fn disturb = gpu_disturb(low: &[f64; 3], high: &[f64; 3]);
    /// Forgets every view that later frames would reuse. New maps and shaders do so themselves.
    fn invalidate = gpu_invalidate();
    /// Forgets the light that rays have found, as when much of what they met was still missing.
    fn forget_light = gpu_forget_light();

    /// Acquires the target of the next frame, first following the window to its size, and gives that. False while nobody can see the window: skip the frame.
    fn acquire = gpu_acquire(extent: &mut [u32; 2]) -> bool;
    /// Plans the shadows and the light of the frame. `eye` is how many metres the eye has travelled along its own two axes, and its altitude, in which
    /// all counts that outlasts a frame. `sheet` is where it lies on the sheet, and the metres to a sheet metre there. `wind` is the seconds of wind
    /// since the last frame. `surface` and `moved` are those of `Eye`, and `clearance` the distance to the nearest ground that shows shadows.
    /// `volume` lets the crowns around the eye spread their light in a volume.
    fn plan = gpu_plan(chart: bool, eye: &[f64; 3], sheet: &[f64; 3], surface: f64, pixel: f32, clearance: f64, sun: &[f32; 3], moved: &[f64; 12],
        wind: f64, volume: bool, plan: &mut Plan);
    /// Draws and presents the frame, and fills in what `globals` takes from the ones before. `restart` drops temporal history. The lists are those of
    /// `stream::Draws`. `directory` is read when `version` changes.
    fn draw = gpu_draw(globals: &mut Globals, restart: bool, capture: bool, surfaces: bool, tiles[TileInstance], beside[TileInstance], chunks[Chunk],
        nearby[Chunk], cast_a[Chunk], cast_b[Chunk], around[Chunk], slabs[Slab], directory[Listing], version: u64, shades[Shade],
        quads[Quad]);
    /// Reads the frame drawn with `capture`: every pixel, and with `surfaces` behind it reversed depth and visibility ids, which the chart has none of.
    fn capture = gpu_capture(rgba mut [[u8; 4]], depth mut [f32], visible mut [[u32; 2]]);
    fn counts = gpu_counts() -> Counts;
    /// Writes what each pass took of the device since the last call, and returns the bytes.
    fn times = gpu_times(text mut [u8]) -> usize;
    /// The milliseconds that the last frame did.
    fn took = gpu_took() -> f64;
}
