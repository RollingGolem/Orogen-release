// What the engine asks of the renderer: open it, load it, plan a frame, draw it.
#include "gpu.h"
#include <fcntl.h>
#include <sys/stat.h>

struct View view;

constexpr size_t QUADS = 8192; // Of the overlay. The rest are not drawn.
static bool waits; // Presents in step with the display, which stops while the window is hidden.
static Buffer shots[4];

typedef struct { int file; size_t size; char *to; } Reading;

static void read_part(const void *data, size_t part) {
    const Reading *r = data;
    size_t at = part * PART_BYTES, end = at + PART_BYTES < r->size ? at + PART_BYTES : r->size;
    for (ssize_t got; at < end; at += got)
        if ((got = pread(r->file, r->to + at, end - at, at)) <= 0) die("a file of assets/ is cut short");
}

/// Stages files of `assets/` one after the other and returns their size.
static size_t stage_files(const char *root, const char *const names[], uint32_t count) {
    Reading files[2];
    size_t total = 0;
    for (uint32_t f = 0; f < count; f++) {
        char path[4096];
        struct stat about;
        snprintf(path, sizeof path, "%s/assets/%s", root, names[f]);
        if ((files[f].file = open(path, O_RDONLY)) < 0 || fstat(files[f].file, &about)) die("failed to read %s", path);
        files[f].size = about.st_size;
        total += about.st_size;
    }
    char *to = stage(total);
    for (uint32_t f = 0; f < count; to += files[f++].size) {
        files[f].to = to;
        in_parts(div_ceil(files[f].size, PART_BYTES), read_part, &files[f]);
        close(files[f].file);
    }
    return total;
}
#define stage_files(...) stage_files(root, (const char *const[]){__VA_ARGS__}, COUNT(((const char *const[]){__VA_ARGS__})))

void gpu_open(const char *path, size_t path_bytes, bool vsync, const uint8_t *shaders, size_t shader_bytes, const uint8_t *cache,
              size_t cache_bytes, uint64_t room) {
    char root[2048];
    snprintf(root, sizeof root, "%.*s", (int)path_bytes, path);
    waits = vsync;
    open_device(vsync, shaders, shader_bytes, cache, cache_bytes, room);
    constexpr VkFormat COLOUR = VK_FORMAT_BC7_SRGB_BLOCK, PAIR = VK_FORMAT_BC5_UNORM_BLOCK, SINGLE = VK_FORMAT_BC4_UNORM_BLOCK;
    load_layers(BIND_MAT_COLOR, COLOUR, LAYOUT_MATERIAL_SIDE, stage_files("materials/color.bc", "materials/wide-color.bc"));
    load_layers(BIND_MAT_NORMAL, PAIR, LAYOUT_MATERIAL_SIDE, stage_files("materials/normal.bc", "materials/wide-normal.bc"));
    load_layers(BIND_MAT_SURFACE, PAIR, LAYOUT_MATERIAL_SIDE, stage_files("materials/surface.bc", "materials/wide-surface.bc"));
    load_layers(BIND_SCAN_COLOR, COLOUR, LAYOUT_MATERIAL_SIDE, stage_files("scans/color.bc"));
    load_layers(BIND_SCAN_NORMAL, PAIR, LAYOUT_MATERIAL_SIDE, stage_files("scans/normal.bc"));
    load_layers(BIND_SCAN_ROUGHNESS, SINGLE, LAYOUT_MATERIAL_SIDE, stage_files("scans/roughness.bc"));
    load_layers(BIND_CIRRUS, SINGLE, LAYOUT_CIRRUS_SIDE, stage_files("sky/cirrus.bc"));
    if (stage_files("sky/cumulus.bc") != LAYOUT_CUMULUS_SIDE * LAYOUT_CUMULUS_SIDE * LAYOUT_CUMULUS_LAYERS)
        die("sky/cumulus.bc has another size");
    load_image(BIND_CUMULUS, PAIR, LAYOUT_CUMULUS_SIDE, LAYOUT_CUMULUS_SIDE, LAYOUT_CUMULUS_LAYERS, .sampler = samplers.repeat);
    constexpr uint32_t STAR_ROW = 256;
    size_t stars = stage_files("sky/stars.bin");
    load_image(BIND_STARS, VK_FORMAT_R32G32_UINT, STAR_ROW, stars / (STAR_ROW * sizeof(uint32_t[2])));
    open_world();
    open_rays();
    open_splash();
    open_film();
    make_host_buffers(BIND_GLOBALS, sizeof(Globals));
    make_host_buffers(BIND_QUADS, QUADS * sizeof(Quad));
}

void gpu_invalidate(void) {
    forget_world();
    forget_splash();
    forget_film();
    gpu_forget_light();
}

void gpu_reload_shaders(const uint8_t *shaders, size_t shader_bytes, const uint8_t *cache, size_t cache_bytes) {
    build_pipelines(shaders, shader_bytes, cache, cache_bytes);
    bake_noise();
    gpu_invalidate();
}

static void load_texels(uint32_t binding, const void *texels, size_t bytes, size_t wanted, ImageInfo info) {
    if (bytes != wanted) die("the image of binding %u has %zu bytes in place of %zu", binding, bytes, wanted);
    stage_bytes(texels, bytes);
    (load_image)(binding, info);
}

void gpu_upload_maps(const uint8_t *climate, size_t climate_bytes, const uint8_t *snows, size_t snow_bytes, const uint8_t *hues, size_t hue_bytes, const uint8_t *biomes, size_t biome_bytes,
                     const uint8_t *waters, size_t water_bytes, const uint8_t *seasons, size_t season_bytes) {
    constexpr size_t TEXELS = LAYOUT_MAP * LAYOUT_MAP;
    load_texels(BIND_CLIMATE, climate, climate_bytes, 4 * TEXELS, (ImageInfo){VK_FORMAT_R8G8B8A8_UNORM, LAYOUT_MAP, LAYOUT_MAP});
    load_texels(BIND_SNOWS, snows, snow_bytes, 2 * TEXELS, (ImageInfo){VK_FORMAT_R8G8_UNORM, LAYOUT_MAP, LAYOUT_MAP});
    load_texels(BIND_HUES, hues, hue_bytes, 4 * TEXELS, (ImageInfo){VK_FORMAT_R8G8B8A8_UNORM, LAYOUT_MAP, LAYOUT_MAP});
    load_texels(BIND_BIOMES, biomes, biome_bytes, TEXELS, (ImageInfo){VK_FORMAT_R8_UINT, LAYOUT_MAP, LAYOUT_MAP});
    load_texels(BIND_WATERS, waters, water_bytes, TEXELS, (ImageInfo){VK_FORMAT_BC5_UNORM_BLOCK, LAYOUT_MAP, LAYOUT_MAP});
    load_texels(BIND_SEASONS, seasons, season_bytes, 4 * LAYOUT_SEASONS_WIDTH * LAYOUT_SEASONS_HEIGHT,
                (ImageInfo){VK_FORMAT_R16G16_UNORM, LAYOUT_SEASONS_WIDTH, LAYOUT_SEASONS_HEIGHT, .sampler = samplers.repeat});
    gpu_invalidate();
}

void gpu_upload_chart(const uint32_t *rgba, size_t texels, uint32_t side, const float *places, size_t numbers, uint32_t across) {
    load_texels(BIND_CHART, rgba, texels * 4, (size_t)side * side * 4, (ImageInfo){VK_FORMAT_R8G8B8A8_SRGB, side, side, .mips = true});
    load_texels(BIND_CHART_PLACES, places, numbers * 4, (size_t)across * across * 4, (ImageInfo){VK_FORMAT_R32G32_SFLOAT, across, across / 2});
}

void gpu_upload_glyphs(const uint8_t *coverage, size_t bytes, uint32_t width, uint32_t height) {
    load_texels(BIND_GLYPHS, coverage, bytes, (size_t)width * height, (ImageInfo){VK_FORMAT_R8_UNORM, width, height});
}

bool gpu_acquire(uint32_t size[2]) {
    if (window.hidden && waits) return false;
    while (!acquire_target()) {
        fit_window();
        make_targets();
    }
    size[0] = extent.width;
    size[1] = extent.height;
    return true;
}

void gpu_plan(bool chart, const double eye[3], const double sheet[3], double surface, float pixel, double clearance, const float sun[3],
              const double moved[12], double wind, bool volume, Plan *plan) {
    view = (struct View){.eye = {eye[0], eye[1], eye[2]}, .sheet = {sheet[0], sheet[1]}, .scale = sheet[2], .above = eye[2] - surface,
                         .wind = wind, .pixel = pixel, .chart = chart};
    memcpy(view.moved, moved, sizeof view.moved);
    *plan = (Plan){};
    if (chart) return;
    plan_shadows(sun, clearance, plan);
    view.casts = plan->casts;
    plan->light = view.gather = volume && plan_light();
}

static uint32_t fit(size_t count, size_t capacity, const char *what) {
    if (count > capacity) die("a frame has %zu %s, more than %zu", count, what, capacity);
    return count;
}

void gpu_draw(Globals *g, bool restart, bool capture, bool surfaces, const TileInstance *tiles, size_t tile_count, const TileInstance *beside,
              size_t beside_count, const Chunk *chunks, size_t chunk_count,
              const Chunk *nearby, size_t nearby_count, const Chunk *cast_a, size_t cast_a_count, const Chunk *cast_b, size_t cast_b_count,
              const Chunk *around, size_t around_count, const Slab *slabs, size_t slab_count, const Listing *directory, size_t listing_count, uint64_t version, const Shade *shades, size_t shade_count, const Quad *quads, size_t quad_count) {
    static uint32_t frame;
    if (restart) {
        // A pose gives the same picture whatever was shown before.
        gpu_forget_light();
        frame = 0;
    }
    plan_film(g, restart);
    g->frame_index = ++frame;
    plan_grass(g);
    plan_pictures(g);
    plan_splash(g, version);
    plan_world(g);
    memcpy(host(BIND_GLOBALS), g, sizeof *g);
    memcpy(host(BIND_TILES), tiles, fit(tile_count, 4 * LAYERS, "tile quarters") * sizeof *tiles);
    memcpy((TileInstance *)host(BIND_TILES) + tile_count, beside, fit(beside_count, 4 * LAYERS - tile_count, "tile quarters") * sizeof *tiles);
    memcpy(host(BIND_SLABS), slabs, fit(slab_count, SLABS, "slabs") * sizeof *slabs);
    quad_count = quad_count < QUADS ? quad_count : QUADS;
    memcpy(host(BIND_QUADS), quads, quad_count * sizeof *quads);
    static uint64_t held[FRAMES];
    if (held[slot] != version) memcpy(host(BIND_DIRECTORY), directory, fit(listing_count, LISTINGS, "listings") * sizeof *directory);
    held[slot] = version;
    const struct { const Chunk *chunks; size_t count; } lists[] = {{chunks, chunk_count}, {nearby, nearby_count}, {cast_a, cast_a_count},
                                                                   {cast_b, cast_b_count}, {around, around_count}};
    Chunks runs[COUNT(lists)];
    for (uint32_t l = 0, first = 0; l < COUNT(lists); first += runs[l++].count) {
        runs[l] = (Chunks){first, fit(lists[l].count, CHUNKS, "plant chunks in a view")};
        memcpy((Chunk *)host(BIND_CHUNKS) + first, lists[l].chunks, lists[l].count * sizeof(Chunk));
    }

    begin_frame();
    lay_pictures();
    shade_tiles(shades, shade_count);
    // Tiles stream in behind the chart too.
    if (view.chart) {
        build_world(false, 0, runs[4], 0);
        light_day(g, shades, shade_count);
    } else {
        uint32_t plants = 0;
        for (size_t c = 0; c < around_count; c++) plants += around[c].count;
        build_world(g->rays || g->splashing, tile_count + beside_count, runs[4], plants);
        mark("structures");
        raise_sea();
        stir_water(g);
        light_day(g, shades, shade_count);
        draw_sky(g);
        mark("sky");
        cast_shadows(runs + 2);
        mark("sun");
        if (view.gather) gather_light(runs[1]);
        light_probes(g);
        cast_grass();
        mark("grass");
        draw_ground(tiles, tile_count);
        mark("terrain");
        draw_plants(runs[0], g->history > 0);
        mark("cover");
        trace_light(g);
        resolve();
        if (g->rays == LAYOUT_RAYS_CHECK) check_rays();
        draw_air(g);
        develop(g);
    }
    begin_drawing(images[TARGET].view, nullptr, extent, false);
    draw_screen(view.chart ? CHART : TONEMAP);
    if (quad_count) {
        bind_graphics(OVERLAY);
        vkCmdDraw(cmd, 6, quad_count, 0, 0);
    }
    vkCmdEndRendering(cmd);
    mark("film");
    if (capture) {
        depend(TARGETS | COMPUTE, COPY);
        for (uint32_t s = 0; s < COUNT(shots); s++) destroy_buffer(&shots[s]); // Of a capture that nobody fetched.
        shots[0] = read_back(TARGET, 4);
        if (surfaces && !view.chart) {
            shots[1] = read_back(BIND_DEPTH, 4);
            shots[2] = read_back(BIND_VISIBLE, 8);
            shots[3] = create_buffer(4 * LAYOUT_PLACED, VK_BUFFER_USAGE_TRANSFER_DST_BIT, HOST_READS);
            vkCmdCopyBuffer(cmd, buffers[0][BIND_DRAWN].buffer, shots[3].buffer, 1, &(VkBufferCopy){4 * LAYOUT_SOURCES, 0, shots[3].size});
        }
    }
    end_frame(capture);
}

void gpu_capture(uint8_t (*rgba)[4], size_t pixels, float *depth, size_t depths, uint32_t (*visible)[2], size_t ids) {
    if (pixels * 4 != shots[0].size) die("a capture of %zu pixels into %zu", (size_t)shots[0].size / 4, pixels);
    const uint32_t *texels = shots[0].bytes;
    bool swap = images[TARGET].format == VK_FORMAT_B8G8R8A8_SRGB;
    for (size_t i = 0; i < pixels; i++) {
        uint32_t t = texels[i] | 0xFF000000;
        if (swap) t = (t & 0xFF00FF00) | (t >> 16 & 0xFF) | (t & 0xFF) << 16;
        memcpy(rgba[i], &t, 4);
    }
    if (shots[1].size && depths * 4 == shots[1].size) memcpy(depth, shots[1].bytes, shots[1].size);
    if (shots[2].size && ids * 8 == shots[2].size) {
        memcpy(visible, shots[2].bytes, shots[2].size);
        const uint32_t *sources = shots[3].bytes;
        for (size_t i = 0; i < ids; i++) {
            uint32_t id = visible[i][0], kind = id >> LAYOUT_KIND_SHIFT, slot = id & (LAYOUT_ID_LOOSE - 1);
            if (kind == LAYOUT_KIND_PLANT || (kind == LAYOUT_KIND_STONE && !(id & LAYOUT_ID_LOOSE)))
                visible[i][0] = (id ^ slot) | (slot < LAYOUT_PLACED ? sources[slot] : slot - LAYOUT_PLACED);
        }
    }
    for (uint32_t s = 0; s < COUNT(shots); s++) destroy_buffer(&shots[s]);
}
