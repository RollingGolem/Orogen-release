// Water that feet, surf and rapids stir and throw about around the eye.
#include "gpu.h"

/// Metres to a pixel at which `seaBlur` in ocean.slang leaves no wave to see.
constexpr double SEA_BLUR = 64;
/// Seconds after the last splash or footfall by which every mark has dried, and tracks in the snow are forgotten.
constexpr double DRIES = 600;
/// Seconds after a shower by which the leaves have shed it.
constexpr double SHEDS = 40;
/// The waves drop what a slow frame leaves of its time.
constexpr uint32_t MOST_STEPS = 6;

static struct { D3 eye; double quiet, left, shed; uint32_t next, seed; bool live, clean, tracked, rained, filled, sunlit, sea, reset_sea; } pool;

// The maps of the coast, one of which is drawn anew at a time, a stage to a frame, or whole for a still.
typedef struct { int32_t cell[2]; float wind[2]; uint64_t tiles; uint32_t frame; bool drawn; } Coast;
enum { SOUND_STAGE, SPREAD_STAGE, BEND_STAGE, LAY_STAGE, COAST_STAGES };
static struct { Coast maps[LAYOUT_COASTS], next; uint32_t map, stage, stages; } coast;

void forget_splash(void) {
    pool = (typeof(pool)){};
    coast = (typeof(coast)){};
}

/// Cells of the finest level to a texel of a map.
static int32_t coast_cells(uint32_t map) { return 2 << 2 * map; }

/// Metres of the sheet from the eye to such a cell.
static double coast_from(int32_t cell, int axis) { return cell * LAYOUT_FINE_CELL - LAYOUT_ROOT / 2 - view.sheet[axis]; }

/// Whether a map no longer fits the eye, the wind or, for some frames, the tiles that are loaded. Then `next` is one that does.
static bool coast_due(uint32_t m, const Globals *g, uint64_t tiles) {
    constexpr int32_t SNAP = LAYOUT_COAST_SIDE / 16, HALF = LAYOUT_COAST_SIDE / 2, LASTS = 30;
    const Coast *old = &coast.maps[m];
    coast.next = (Coast){.wind = {g->wind[0], g->wind[1]}, .tiles = tiles, .frame = g->frame_index, .drawn = true};
    bool moved = false;
    for (int k = 0; k < 2; k++) {
        double texels = (view.sheet[k] + LAYOUT_ROOT / 2) / LAYOUT_FINE_CELL / coast_cells(m);
        coast.next.cell[k] = ((int32_t)lround(texels / SNAP) * SNAP - HALF) * coast_cells(m);
        moved |= abs(coast.next.cell[k] / coast_cells(m) - old->cell[k] / coast_cells(m)) >= 2 * SNAP;
    }
    double turned = hypot(g->wind[0] - old->wind[0], g->wind[1] - old->wind[1]);
    if (old->drawn && !moved) memcpy(coast.next.cell, old->cell, sizeof old->cell);
    bool stale = old->tiles != tiles && (view.wind == 0 || g->frame_index - old->frame > LASTS);
    return !old->drawn || moved || stale || turned > 0.05 * hypot(g->wind[0], g->wind[1]) + 0.2;
}

static void plan_coast(Globals *g, uint64_t tiles) {
    // From high up the finest show less than a pixel does.
    uint32_t finest = fmin(fmax(log2(view.above / 60) / 2, 0), LAYOUT_COASTS - 1);
    coast.stages = 0;
    // The widest tells the air how far off the sea is, wherever the eye stands.
    if (!view.chart && (pool.sea || !coast.maps[LAYOUT_COASTS - 1].drawn)) {
        // Wide maps come before those that they enclose.
        for (uint32_t k = 0; k < LAYOUT_COASTS && !coast.stage && !coast.stages; k++) {
            coast.map = (coast.map + LAYOUT_COASTS - 1) % LAYOUT_COASTS;
            if (coast.map >= finest && coast_due(coast.map, g, tiles)) coast.stages = 1;
        }
        if (coast.stage) coast.stages = 1;
        if (coast.stages && view.wind == 0) coast.stages = COAST_STAGES - coast.stage;
        if (coast.stages && coast.stage + coast.stages == COAST_STAGES) coast.maps[coast.map] = coast.next;
    }
    for (uint32_t m = finest; m < LAYOUT_COASTS; m++)
        if (coast.maps[m].drawn)
            memcpy(g->coasts[m], (float[]){coast_from(coast.maps[m].cell[0], 0), coast_from(coast.maps[m].cell[1], 1),
                                           coast_cells(m) * LAYOUT_FINE_CELL, 0}, sizeof g->coasts[m]);
}

void plan_splash(Globals *g, uint64_t tiles) {
    pool.reset_sea = !g->history || (!pool.sunlit && g->sun[2] > 0);
    pool.sunlit = g->sun[2] > 0;
    // Two frames ago this slot counted the pixels of each kind of water. Those of open sea that no tile covers count as sky.
    pool.sea = !view.chart && (pool.reset_sea || g->floor_height == 0 || seen_lately(LAYOUT_KIND_SEA) || seen_lately(LAYOUT_KIND_SHORE));
    plan_coast(g, tiles);
    bool struck = false;
    uint32_t thrown = 0;
    for (uint32_t b = 0; b < LAYOUT_BLOWS; b++) {
        struck |= g->blow_ways[b][3] > 0;
        thrown += g->blows[b][3];
    }
    bool near = !view.chart && view.above < SPLASH_HEIGHT;
    if (!near) g->surf = 0;
    pool.quiet = near && (struck || g->surf > 0) ? 0 : pool.quiet + g->splash_step;
    if (g->splash_step > 0) pool.live = pool.quiet == 0 || (pool.live && pool.quiet < DRIES);
    // Between showers the last drops run off.
    bool raining = near && g->precipitation * (1 - g->snow) > 0;
    pool.shed = raining ? 0 : pool.shed + g->splash_step;
    if (g->splash_step > 0) pool.rained = near && (raining || (pool.rained && pool.shed < SHEDS));
    pool.tracked = pool.live && (pool.tracked || (near && thrown && g->splash_step > 0));
    g->splashing = view.chart ? 0 : (pool.live ? LAYOUT_SPLASH_MAPS : 0) | (pool.rained ? LAYOUT_SPLASH_RAIN : 0) |
                                  (pool.tracked ? LAYOUT_SPLASH_TRACKS : 0);
    if (!pool.live) pool.clean = false;
    if (!g->splashing) return;
    if (g->splash_step == 0) return;
    // A map that holds nothing yet lies out of reach.
    for (int k = 0; k < 2; k++) g->splash_shift[k] = pool.clean ? fmax(fmin(view.eye[k] - pool.eye[k], 1e6), -1e6) : 1e6;
    pool.eye = view.eye;
    constexpr uint32_t THROWN = LAYOUT_DROPS - LAYOUT_SURF_DROPS - LAYOUT_RUNNERS;
    g->first_drop = pool.next;
    // Each second of the year has drops of its own.
    g->splash_seed = ++pool.seed + 7919 * g->splash_seed;
    pool.next = (pool.next + thrown) % THROWN;
}

/// What moves by itself.
static const uint32_t POOLS[] = {BIND_DROPLETS, BIND_BEADS, BIND_LEAF_BENDS};

void stir_water(const Globals *g) {
    if (!g->splashing || g->splash_step == 0) return;
    if (!pool.filled || (g->splashing & LAYOUT_SPLASH_MAPS && !pool.clean)) {
        depend(SHADERS, COPY);
        for (uint32_t b = 0; b < COUNT(POOLS); b++) vkCmdFillBuffer(cmd, buffers[0][POOLS[b]].buffer, 0, VK_WHOLE_SIZE, 0);
        pool.filled = true;
        clear_layer(BIND_SPATTER, 0);
        depend(COPY, COMPUTE);
        pool.clean = true;
        pool.left = 0;
    }
    constexpr uint32_t WAKES = LAYOUT_WAKE_SIDE / LAYOUT_RIPPLE_GROUP, MARKS = LAYOUT_WET_SIDE / LAYOUT_RIPPLE_GROUP;
    // The frame before may still read them.
    depend(SHADERS | BUILD, COMPUTE);
    if (g->splashing & LAYOUT_SPLASH_RAIN) {
        dispatch(BEND_LEAVES, LAYOUT_LEAF_BENDS / 64, 1, 1);
        depend(COMPUTE, COMPUTE);
        if (g->precipitation > 0 && g->history > 0) dispatch(LAND_BEADS, LAYOUT_BEAD_TRIES / 64, 1, 1);
        depend(COMPUTE, COMPUTE);
        dispatch(RIDE_BEADS, LAYOUT_BEADS / 64, 1, 1);
        depend(COMPUTE, COMPUTE);
    }
    dispatch(FLY_DROPS, LAYOUT_DROPS / 64, 1, 1);
    if (!(g->splashing & LAYOUT_SPLASH_MAPS)) {
        depend(COMPUTE, SHADERS);
        mark("splash");
        return;
    }
    depend(COMPUTE, COMPUTE);
    dispatch(STIR_WAKE, WAKES, WAKES, 1);
    pool.left += g->splash_step * LAYOUT_WAKE_RATE;
    uint32_t steps = pool.left;
    pool.left -= steps;
    for (uint32_t s = 0; s < steps && s < MOST_STEPS; s++) {
        depend(COMPUTE, COMPUTE);
        dispatch(PUSH_WAKE, WAKES, WAKES, 1);
        depend(COMPUTE, COMPUTE);
        dispatch(LIFT_WAKE, WAKES, WAKES, 1);
    }
    depend(COMPUTE, COMPUTE);
    dispatch(DRY_MARKS, MARKS, MARKS, 1);
    depend(COMPUTE, SHADERS);
    mark("splash");
}

static void coast_pass(Pipeline p, CoastStep step, uint32_t side, uint32_t turns) {
    for (step.turn = 0; step.turn < turns; step.turn++) {
        push(step);
        dispatch(p, side, side, 1);
        depend(COMPUTE, COMPUTE);
    }
}

/// Finds the shores in reach of a map, sends the swell in among them and lays what comes of it.
static void draw_coast(void) {
    constexpr uint32_t WHOLE = LAYOUT_COAST_SIDE / 8, LEE = WHOLE / 4;
    if (!coast.stages) return;
    CoastStep step = {.cell = {coast.next.cell[0], coast.next.cell[1]}, .map = coast.map,
                      .from = {coast_from(coast.next.cell[0], 0), coast_from(coast.next.cell[1], 1)}};
    depend(SHADERS | BUILD, COMPUTE);
    for (; coast.stages; coast.stages--) {
        if (coast.stage == SOUND_STAGE) {
            coast_pass(SOUND_COAST, step, WHOLE, 1);
            coast_pass(TRACE_COAST, step, WHOLE, 1);
        } else if (coast.stage == SPREAD_STAGE) {
            coast_pass(SPREAD_COAST, step, WHOLE, LAYOUT_COAST_SPREADS);
        } else if (coast.stage == BEND_STAGE) {
            coast_pass(GAUGE_SWELL, step, LEE, 1);
            coast_pass(BEND_SWELL, step, LEE / 2, LAYOUT_COAST_BENDS);
        } else {
            coast_pass(SHELTER_SEA, step, LEE, 1);
            coast_pass(STRIKE_COAST, step, LEE, 1);
            coast_pass(LAY_COAST, step, WHOLE, 1);
        }
        coast.stage = (coast.stage + 1) % COAST_STAGES;
    }
    depend(COMPUTE, SHADERS);
    mark("coast");
}

void raise_sea(void) {
    constexpr uint32_t TILES = LAYOUT_SEA_SIDE / 8, SPOTS = LAYOUT_CAUSTIC_SIDE / 8;
    draw_coast();
    if (!pool.reset_sea && view.above * view.pixel > SEA_BLUR) return;
    bool sea = pool.sea;
    if (!sea && (!pool.sunlit || !seen_lately(LAYOUT_KIND_LAKE))) return;
    if (pool.reset_sea) {
        depend(SHADERS, COPY);
        for (uint32_t l = 0; l < LAYOUT_CAUSTIC_LAYERS; l++) clear_layer(BIND_CAUSTIC_SUM, l);
        depend(COPY, COMPUTE);
    }
    // Lakes only need the waves that focus light.
    uint32_t first = sea ? 0 : LAYOUT_CAUSTIC_BAND, bands = sea ? LAYOUT_SEA_BANDS : 1;
    depend(SHADERS, COMPUTE);
    push(first);
    dispatch(RAISE_SEA, 1, LAYOUT_SEA_SIDE, bands);
    depend(COMPUTE, COMPUTE);
    dispatch(CROSS_SEA, LAYOUT_SEA_SIDE, 1, bands);
    depend(COMPUTE, COMPUTE);
    dispatch(LAY_SEA, TILES, TILES, bands);
    depend(COMPUTE, COPY);
    filter_mips(BIND_SEA, LAYOUT_SEA_BANDS);
    if (sea) filter_mips(BIND_SEA_LIFT, LAYOUT_SEA_BANDS - 1);
    depend(COPY, SHADERS);
    if (pool.sunlit) {
        dispatch(FOCUS_LIGHT, 2 * SPOTS, 2 * SPOTS, 1);
        depend(COMPUTE, COMPUTE);
        dispatch(LAY_CAUSTICS, SPOTS, SPOTS, LAYOUT_CAUSTIC_LAYERS);
        depend(COMPUTE, COPY);
        filter_mips(BIND_CAUSTIC, LAYOUT_CAUSTIC_LAYERS);
        depend(COPY, SHADERS);
    }
    mark("waves");
}

static void make_waves(uint32_t binding, VkFormat format, uint32_t side, uint32_t layers, uint32_t out) {
    make_image(binding, format, side, side, .layers = layers, .mips = true, .stored = out, .sampler = samplers.material,
               .usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT);
}

void open_splash(void) {
    make_buffer(BIND_SEA_MODES, LAYOUT_SEA_SIDE * LAYOUT_SEA_SIDE * LAYOUT_SEA_BANDS * 8 * sizeof(float), 0);
    make_waves(BIND_SEA, HDR, LAYOUT_SEA_SIDE, LAYOUT_SEA_BANDS, BIND_SEA_OUT);
    make_waves(BIND_FOAM, VK_FORMAT_R16G16_SFLOAT, LAYOUT_FOAM_SIDE, LAYOUT_FOAM_SHEETS, BIND_FOAM_OUT);
    make_buffer(BIND_COAST, LAYOUT_COAST_WORDS * sizeof(uint32_t), 0);
    make_waves(BIND_SEA_LIFT, VK_FORMAT_R16_SFLOAT, LAYOUT_SEA_SIDE, LAYOUT_SEA_BANDS - 1, BIND_SEA_LIFT_OUT);
    make_waves(BIND_CAUSTIC, VK_FORMAT_R16_SFLOAT, LAYOUT_CAUSTIC_SIDE, LAYOUT_CAUSTIC_LAYERS, BIND_CAUSTIC_OUT);
    make_image(BIND_CAUSTIC_SUM, VK_FORMAT_R32_UINT, LAYOUT_CAUSTIC_SIDE, LAYOUT_CAUSTIC_SIDE, .layers = LAYOUT_CAUSTIC_LAYERS,
               .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT);
    make_image(BIND_TRACKS, VK_FORMAT_R16_SFLOAT, LAYOUT_WET_SIDE, LAYOUT_WET_SIDE, .stored = BIND_TRACKS_OUT, .sampler = samplers.repeat);
    make_buffer(BIND_DROPLETS, LAYOUT_DROPS * sizeof(Droplet), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_BEADS, LAYOUT_BEADS * sizeof(Bead), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_LEAF_BENDS, (LAYOUT_LEAF_BENDS + 1) * sizeof(LeafBend), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_image(BIND_WAKE_FLOW, HDR, LAYOUT_WAKE_SIDE, LAYOUT_WAKE_SIDE);
    make_image(BIND_WAKE, VK_FORMAT_R16G16_SFLOAT, LAYOUT_WAKE_SIDE, LAYOUT_WAKE_SIDE, .stored = BIND_WAKE_OUT, .sampler = samplers.repeat);
    make_image(BIND_SPATTER, VK_FORMAT_R32_UINT, LAYOUT_WET_SIDE, LAYOUT_WET_SIDE, .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT);
    make_image(BIND_WET, VK_FORMAT_R16_SFLOAT, LAYOUT_WET_SIDE, LAYOUT_WET_SIDE, .stored = BIND_WET_OUT, .sampler = samplers.repeat);
}
