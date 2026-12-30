// Terrain, plants, their sun shadows, ground cover and the light around the camera.
#include "gpu.h"
#include <float.h>

static inline D3 cross(D3 a, D3 b) { return (D3){a.y * b.z - b.y * a.z, a.z * b.x - b.z * a.x, a.x * b.y - b.x * a.y}; }
static inline double wrap(double x, double period) {
    double rest = fmod(x, period);
    return rest < 0 ? rest + period : rest;
}
static void plane(float out[4], D3 normal, double offset) {
    for (int i = 0; i < 3; i++) out[i] = normal[i];
    out[3] = offset;
}

// Sun shadows of the plants, one map per level. Wind moves the finest, with texels up to 12.5 cm. They are always being drawn anew,
// a part in a frame, on a spare layer that takes over once it is whole. The others wait until they are out of date.

constexpr double HALF_WIDTHS[LAYOUT_SUN_LEVELS] = {8, 32, 128, 384, 1024, 2048, 4096};
constexpr double CAST_TEXELS = 400, MIN_PIXEL_FRACTION = 0.35, PART_INTERVAL = 1.0 / 160;
constexpr uint32_t WIND_LEVELS = 3;
/// Parts either way of a finest level, and in all of them.
static const uint32_t PARTS[WIND_LEVELS][2] = {{2, 2}, {4, 2}, {2, 2}};
constexpr double ALL_PARTS = 16;

typedef struct { D3 right, up, sun, origin; bool drawn, dirty; } Level;
static Level levels[LAYOUT_SUN_LEVELS], growing; // What each map holds, and what the spare layer will.
static uint32_t layers[LAYOUT_SUN_LEVELS + 1];   // The layer of each map, and the spare one.
static uint32_t turn, grown;                     // The level that is drawn anew, and how many parts of it are.
static struct { uint32_t level, part; Level state; } casts[CASTS];
static VkImageView layer_views[LAYOUT_SUN_LEVELS + 1];
static double wind_timer;

static double texel(uint32_t level) { return 2 * HALF_WIDTHS[level] / LAYOUT_SUN_SIDE; }

/// Whether the sun has moved the shadow of a 20 m tree by half a texel.
static bool turned(uint32_t l, D3 sun) {
    const Level *map = &levels[l];
    double cosine = dot(map->sun, sun) / sqrt(dot(map->sun, map->sun) * dot(sun, sun));
    return acos(fmax(fmin(cosine, 1), -1)) > texel(l) / 40;
}

static bool stale(uint32_t l, D3 focus, D3 sun) {
    const Level *map = &levels[l];
    D3 delta = focus - map->origin;
    return !map->drawn || fmax(fabs(dot(delta, map->right)), fabs(dot(delta, map->up))) > HALF_WIDTHS[l] / 4 || turned(l, sun);
}

/// A part's columns and rows, then its own, or zero for a whole map.
static uint32_t pack_part(uint32_t l, uint32_t k) {
    const uint32_t *n = PARTS[l];
    return n[0] | n[1] << 8 | k % n[0] << 16 | k / n[0] << 24;
}

/// Its sides from the middle of the map, in halves of its width.
static void part_sides(uint32_t part, double low[2], double high[2]) {
    for (int k = 0; k < 2; k++) {
        uint32_t count = part ? part >> 8 * k & 255 : 1, at = part >> (16 + 8 * k) & 255;
        low[k] = 2.0 * at / count - 1;
        high[k] = 2.0 * (at + 1) / count - 1;
    }
}

static void plan_cast(Plan *plan, uint32_t l, Level state, uint32_t part) {
    casts[plan->casts].level = l;
    casts[plan->casts].part = part;
    casts[plan->casts].state = state;
    float (*side)[4] = plan->planes + 4 * plan->casts++;
    D3 offset = state.origin - view.eye;
    double low[2], high[2], half = HALF_WIDTHS[l];
    part_sides(part, low, high);
    plane(side[0], state.right, -low[0] * half - dot(offset, state.right));
    plane(side[1], -state.right, high[0] * half + dot(offset, state.right));
    plane(side[2], state.up, -low[1] * half - dot(offset, state.up));
    plane(side[3], -state.up, high[1] * half + dot(offset, state.up));
}

/// A level centred on `focus`, on whole texels.
static Level snapped(uint32_t l, D3 focus, D3 sun) {
    D3 right = {-sun.y, sun.x, 0};
    double scale = 1 / length(right);
    right = isfinite(scale) ? right * scale : (D3){1, 0, 0};
    D3 up = cross(sun, right);
    D3 origin = focus - right * wrap(dot(focus, right), texel(l)) - up * wrap(dot(focus, up), texel(l));
    return (Level){right, up, sun, origin, .drawn = true};
}

/// Draws the next part of the finest levels, `step` metres from the last. Each is centred on where the eye will be while it is used.
static void grow(Plan *plan, D3 focus, D3 sun, D3 step) {
    wind_timer = 0;
    for (uint32_t k = 0; !grown && k < WIND_LEVELS; k++) {
        turn = (turn + 1) % WIND_LEVELS;
        if (levels[turn].drawn) break;
    }
    if (!levels[turn].drawn) return;
    uint32_t count = PARTS[turn][0] * PARTS[turn][1];
    // Its texels stay where they are until the sun has moved, or edges would crawl.
    if (!grown) growing = snapped(turn, focus + step * (count + ALL_PARTS / 2), turned(turn, sun) ? sun : levels[turn].sun);
    plan_cast(plan, turn, growing, pack_part(turn, grown));
    grown = (grown + 1) % count;
}

/// `clearance` metres below the eye is the nearest ground that shows shadows, on which the levels centre.
void plan_shadows(const float to_sun[3], double clearance, Plan *plan) {
    D3 sun = {to_sun[0], to_sun[1], to_sun[2]};
    if (sun.z <= LAYOUT_MIN_SUN_Z) {
        memset(levels, 0, sizeof levels);
        grown = 0;
        return;
    }
    static D3 before;
    D3 focus = view.eye - (D3){0, 0, clearance}, step = (focus - before) * fmax(1, PART_INTERVAL / view.wind);
    before = focus;
    double finest = MIN_PIXEL_FRACTION * fmax(clearance, 2) * view.pixel;
    uint32_t first = 0;
    for (; first < LAYOUT_SUN_LEVELS - 1 && texel(first) < finest; first++) levels[first].drawn = false;
    if (!levels[turn].drawn) grown = 0;
    wind_timer += view.wind;
    bool still = view.wind == 0;
    uint32_t late = 0, old = UINT32_MAX, dirty = UINT32_MAX;
    for (uint32_t l = first; l < LAYOUT_SUN_LEVELS; l++) {
        if (!levels[l].drawn) {
            late++;
            if (plan->casts < CASTS) plan_cast(plan, l, snapped(l, focus, sun), 0);
        } else if (l >= WIND_LEVELS || still) {
            bool gone = stale(l, focus, sun);
            late += gone || levels[l].dirty;
            if (gone && old == UINT32_MAX) old = l;
            if (levels[l].dirty && dirty == UINT32_MAX) dirty = l;
        }
    }
    // One whole level is enough for a frame. When the parts, which only wind calls for, are late as well, they take turns.
    static bool parted;
    uint32_t next = old != UINT32_MAX ? old : dirty;
    if (!plan->casts && next != UINT32_MAX && (still || parted || wind_timer < 2 * PART_INTERVAL)) {
        plan_cast(plan, next, snapped(next, focus, sun), 0);
        parted = false;
    }
    plan->behind = late - plan->casts;
    if (!plan->casts && !still && wind_timer >= PART_INTERVAL) {
        grow(plan, focus, sun, step);
        parted = true;
    }
}

void gpu_disturb(const double low[3], const double high[3]) {
    D3 a = {low[0], low[1], low[2]}, b = {high[0], high[1], high[2]};
    D3 centre = (b + a) * 0.5, reach = (b - a) * 0.5;
    for (uint32_t l = 0; l < LAYOUT_SUN_LEVELS; l++) {
        const D3 axes[] = {levels[l].right, levels[l].up};
        bool overlaps = true;
        for (int i = 0; i < 2; i++) {
            D3 size = {fabs(axes[i].x), fabs(axes[i].y), fabs(axes[i].z)};
            overlaps &= fabs(dot(centre - levels[l].origin, axes[i])) <= HALF_WIDTHS[l] + dot(reach, size);
        }
        levels[l].dirty |= overlaps;
    }
}

// Plants. A view's chunks are culled into cluster, leaf, brick, moss and picture lists, each drawn by one indirect command.

static VkDeviceSize command(uint32_t list) { return 4 * LAYOUT_DISPATCH_BASE + sizeof(VkDrawMeshTasksIndirectCommandEXT) * list; }

static void dispatch_list(Pipeline pipeline, uint32_t list) {
    bind_compute(pipeline);
    vkCmdDispatchIndirect(cmd, buffers[0][BIND_DRAWN].buffer, command(list));
}

/// Cuts the plants with too many clusters for the pass that found them.
static void cut_plants(void) {
    depend(COMPUTE, COMPUTE);
    dispatch(TALLY, 1, 1, 1);
    depend(COMPUTE, COMPUTE | INDIRECT);
    dispatch_list(CUT, LAYOUT_CUT_LIST);
    depend(COMPUTE, COMPUTE);
}

static void build_lists(uint32_t view_index, Chunks chunks, uint32_t part, bool reset) {
    VkBuffer drawn = buffers[0][BIND_DRAWN].buffer;
    push((PlantList){.view = view_index, .first = chunks.first, .count = chunks.count, .part = part});
    depend(SHADERS | INDIRECT | COPY, COPY);
    vkCmdFillBuffer(cmd, drawn, 0, 4 * (reset ? LAYOUT_SOURCES : LAYOUT_DRAWN), 0);
    depend(COPY, COMPUTE);
    if (chunks.count) {
        uint32_t rows = div_ceil(chunks.count, LAYOUT_CULL_ROW);
        dispatch(CULL, rows > 1 ? LAYOUT_CULL_ROW : chunks.count, rows, 1);
        cut_plants();
    }
    dispatch(TALLY, 1, 1, 1);
    depend(COMPUTE, SHADERS | INDIRECT | COPY | TARGETS);
}

static void draw_list(Pipeline pipeline, uint32_t view_index, uint32_t list, uint32_t part) {
    bind_graphics(pipeline);
    push((PlantList){.list = list, .view = view_index, .part = part});
    vkCmdDrawMeshTasksIndirectEXT(cmd, buffers[0][BIND_DRAWN].buffer, command(list), 1, sizeof(VkDrawMeshTasksIndirectCommandEXT));
}

/// The camera's bricks are splatted before.
static void draw_lists(uint32_t view_index, uint32_t part) {
    bool cast = view_index != LAYOUT_CAMERA;
    draw_list(CLUSTERS + cast, view_index, 0, part);
    if (view_index <= LAYOUT_CAMERA + 1) draw_list(MOSS + cast, view_index, LAYOUT_MOSS_LIST, part);
    draw_list(LEAVES + cast, view_index, LAYOUT_LEAF_LIST, part);
    for (uint32_t list = 1; cast && list < LAYOUT_LEAF_LIST; list++) draw_list(BRICKS, view_index, list, part);
    draw_list(PICTURES + cast, view_index, LAYOUT_VIEW_LIST, part);
    if (cast) return;
    draw_list(OPENED, view_index, LAYOUT_OPEN_LIST, part);
    draw_list(DICED, view_index, LAYOUT_DICE_LIST, part);
}

static SunLevel sun_row(uint32_t l, const Level *map, uint32_t layer) {
    SunLevel row = {};
    if (!map->drawn) return row;
    D3 offset = map->origin - view.eye;
    double half = HALF_WIDTHS[l];
    plane(row.right, map->right / half, -dot(offset, map->right) / half);
    plane(row.up, map->up / half, -dot(offset, map->up) / half);
    plane(row.depth, map->sun / LAYOUT_SUN_DEPTH, 0.5 - dot(offset, map->sun) / LAYOUT_SUN_DEPTH);
    row.texel = texel(l);
    row.reach = l + 1 == LAYOUT_SUN_LEVELS ? FLT_MAX : fmax(CAST_TEXELS * texel(l), 24) * map->sun.z;
    row.layer = layer;
    return row;
}

void cast_shadows(const Chunks chunks[CASTS]) {
    SunLevel *rows = host(BIND_SUN_LEVELS);
    uint32_t into[CASTS];
    for (uint32_t c = 0; c < view.casts; c++) {
        uint32_t l = casts[c].level;
        into[c] = layers[casts[c].part ? LAYOUT_SUN_LEVELS : l];
        if (casts[c].part) rows[LAYOUT_SUN_LEVELS] = sun_row(l, &casts[c].state, into[c]);
        if (casts[c].part && grown) continue;
        levels[l] = casts[c].state;
        // Its last part makes the spare layer whole.
        if (casts[c].part) layers[LAYOUT_SUN_LEVELS] = layers[l], layers[l] = into[c];
    }
    for (uint32_t l = 0; l < LAYOUT_SUN_LEVELS; l++) rows[l] = sun_row(l, &levels[l], layers[l]);
    for (uint32_t c = 0; c < view.casts; c++) {
        uint32_t index = LAYOUT_CAMERA + 1 + casts[c].level, part = casts[c].part;
        double low[2], high[2];
        part_sides(part, low, high);
        constexpr double HALF = LAYOUT_SUN_SIDE / 2;
        VkRect2D area = {{(1 + low[0]) * HALF, (1 - high[1]) * HALF}, {(high[0] - low[0]) * HALF, (high[1] - low[1]) * HALF}};
        build_lists(index, chunks[c], part, false);
        begin_part(layer_views[into[c]], (VkExtent2D){LAYOUT_SUN_SIDE, LAYOUT_SUN_SIDE}, area);
        draw_lists(index, part);
        vkCmdEndRendering(cmd);
    }
    if (view.casts) depend(TARGETS, SHADERS);
}

Counts gpu_counts(void) {
    const uint32_t *counted = host(COUNTERS);
    Counts counts = {counted[LAYOUT_INSTANCE_COUNT], .triangles = counted[LAYOUT_TRIANGLE_COUNT], .voxels = counted[LAYOUT_VOXEL_COUNT],
                     .laden = counted[LAYOUT_LADEN_COUNT]};
    for (uint32_t list = 0; list <= LAYOUT_LEAF_LIST; list++) counts.clusters += counted[list];
    return counts;
}

static uint64_t *pictures;

void gpu_upload_variants(const Variant *variants, size_t count) {
    for (uint32_t f = 0; f < FRAMES; f++) memcpy(buffers[f][BIND_VARIANTS].bytes, variants, count * sizeof *variants);
    build_models();
}

void gpu_upload_model(size_t variants, size_t views, size_t geometry) {
    buffers[0][HEAP] = create_buffer(geometry, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, HOST | NEAR);
    static const uint32_t GEOMETRY[] = {BIND_CLUSTERS, BIND_CORNERS, BIND_VOXELS, BIND_TRIANGLES};
    for (uint32_t k = 0; k < COUNT(GEOMETRY); k++) bind_buffer(GEOMETRY[k], &buffers[0][HEAP]);
    make_host_buffers(BIND_VARIANTS, variants * sizeof(Variant));
    pictures = stage(views * sizeof *pictures);
}

void gpu_picture(const uint64_t *views, size_t count, size_t at) { memcpy(pictures + at, views, count * sizeof *views); }

void gpu_upload_views(size_t views) {
    load_layers(BIND_VIEWS, VK_FORMAT_BC5_UNORM_BLOCK, LAYOUT_VIEW_SIDE, views * sizeof *pictures);
    bind_views(BIND_LADEN_VIEWS, images[BIND_VIEWS].view, images[BIND_VIEWS].view, samplers.material);
}

// Only snow calls for the pictures of conifers. Until then they stay on the disk, and while they come clusters stand in for them.
// Workers fetch them into system memory, from which each frame uploads one tree: all at once would hold it up.

static struct {
    Image image;
    Buffer *staged; // One for each tree.
    uint32_t trees, turn; // Frames since they were fetched.
    uint32_t bound; // To these frame slots.
    bool fetched, leaving;
} snowy;
constexpr uint32_t SLOTS_ALL = (1u << FRAMES) - 1;

void gpu_open_pictures(size_t trees) {
    snowy.trees = trees;
    snowy.staged = calloc(trees, sizeof *snowy.staged);
    snowy.image = create_image(BIND_LADEN_VIEWS, (ImageInfo){VK_FORMAT_BC5_UNORM_BLOCK, LAYOUT_VIEW_SIDE, LAYOUT_VIEW_SIDE,
                                                             .layers = trees * LAYOUT_VIEW_LAYERS, .mips = true, .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT});
}

void gpu_fetch_picture(const uint64_t *views, size_t count, size_t tree) {
    snowy.staged[tree] = create_buffer(count * sizeof *views, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, HOST);
    memcpy(snowy.staged[tree].bytes, views, count * sizeof *views);
}

void gpu_pictures_fetched(void) { __atomic_store_n(&snowy.fetched, true, __ATOMIC_RELEASE); }

uint32_t gpu_pictures(void) {
    return !snowy.trees ? LAYOUT_PICTURES_AWAY : snowy.bound == SLOTS_ALL && !snowy.leaving ? LAYOUT_PICTURES_THERE : LAYOUT_PICTURES_MOVING;
}

void gpu_drop_pictures(void) { snowy.leaving = true; }

/// The slot in hand has finished its last frame, so its set may change, and what that frame alone used may go.
void plan_pictures(Globals *g) {
    if (!__atomic_load_n(&snowy.fetched, __ATOMIC_ACQUIRE)) return;
    Image *image = &images[BIND_LADEN_VIEWS];
    if (!image->image) *image = snowy.image;
    if (snowy.leaving) {
        bind_view(BIND_LADEN_VIEWS, images[BIND_VIEWS].view, samplers.material);
        if (snowy.bound &= ~(1u << slot)) return;
        destroy_image(image);
        free(snowy.staged);
        memset(&snowy, 0, sizeof snowy);
        return;
    }
    if (snowy.bound != SLOTS_ALL) {
        if (snowy.turn >= FRAMES) destroy_buffer(&snowy.staged[snowy.turn - FRAMES]);
        if (snowy.turn >= snowy.trees) {
            bind_view(BIND_LADEN_VIEWS, image->view, samplers.material);
            snowy.bound |= 1u << slot;
        }
    }
    g->pictures = snowy.bound == SLOTS_ALL;
}

void lay_pictures(void) {
    if (!images[BIND_LADEN_VIEWS].image || snowy.bound == SLOTS_ALL) return;
    if (snowy.turn < snowy.trees) {
        copy_chains(&snowy.staged[snowy.turn], BIND_LADEN_VIEWS, snowy.turn * LAYOUT_VIEW_LAYERS, LAYOUT_VIEW_LAYERS);
        depend(COPY, SHADERS);
    }
    snowy.turn++;
}

// The heap holds the geometry of every model in a block of its own: clusters, corners, voxels and triangles, one kind after another.

/// A block begins at a whole cluster and a whole corner.
constexpr uint32_t UNIT = 2 * sizeof(Cluster);
static uint32_t heap_units; // That blocks have taken.

uint32_t gpu_fill(const Cluster *clusters, size_t count, const Corner *corners, size_t corner_count,
                  const uint8_t (*triangles)[3], size_t faces, const Voxel *voxels, size_t voxel_count) {
    size_t corner = (count * sizeof *clusters + 7) / 8, voxel = corner + corner_count, triangle = 8 * (voxel + voxel_count);
    uint32_t units = (triangle + 3 * faces + UNIT - 1) / UNIT, at = __atomic_fetch_add(&heap_units, units, __ATOMIC_RELAXED);
    if ((size_t)(at + units) * UNIT > buffers[0][HEAP].size) die("the models outgrow their heap");
    size_t base = (size_t)at * UNIT;
    char *heap = buffers[0][HEAP].bytes;
    corner += base / 8, voxel += base / 8, triangle += base;
    for (size_t c = 0; c < count; c++) {
        Cluster placed = clusters[c];
        placed.first += bits(placed.counts, LAYOUT_CLUSTER_ELEMENT_BITS, LAYOUT_CLUSTER_TRIANGLE_BITS) ? corner : voxel;
        if (!(placed.counts & LAYOUT_CLUSTER_LEAF)) placed.triangles += triangle;
        memcpy(heap + base + c * sizeof placed, &placed, sizeof placed);
    }
    memcpy(heap + 8 * corner, corners, 8 * corner_count);
    memcpy(heap + 8 * voxel, voxels, 8 * voxel_count);
    memcpy(heap + triangle, triangles, 3 * faces);
    return 2 * at;
}

void gpu_upload_plants(uint32_t slab, const Plant *plants, size_t count) {
    upload(BIND_PLANTS, slab * SLAB_PLANTS * sizeof *plants, plants, count * sizeof *plants);
}

// Terrain

void gpu_upload_tile(uint32_t layer, const int32_t (*heights)[2], size_t height_count, const uint32_t *ground, size_t ground_count,
                     const uint16_t *canopy, size_t canopy_count, const uint16_t (*flow)[4], size_t flow_count) {
    constexpr size_t TEXELS = LAYOUT_S * LAYOUT_S;
    if (height_count != TEXELS || ground_count != TEXELS || (canopy_count && canopy_count != TEXELS) || flow_count != FLOW * FLOW)
        die("a tile's rasters have the wrong size");
    // An empty canopy still overwrites the layer's previous contents.
    static const uint16_t BARE[TEXELS];
    upload(BIND_HEIGHTS, layer, heights, TEXELS * sizeof *heights);
    upload(BIND_GROUND, layer, ground, TEXELS * sizeof *ground);
    upload(BIND_CANOPY, layer, canopy_count ? canopy : BARE, sizeof BARE);
    upload(BIND_FLOWS, layer, flow, FLOW * FLOW * sizeof *flow);
    mould_tile(layer, heights, canopy_count ? canopy : BARE);
}

/// Shades each level after its parents. `shades` is sorted by level.
void shade_tiles(const Shade *shades, size_t count) {
    constexpr uint32_t GROUPS = (LAYOUT_S + LAYOUT_SHADE_GROUP - 1) / LAYOUT_SHADE_GROUP;
    for (size_t i = 0; i < count; i++) {
        push(shades[i]);
        dispatch(SHADE_TILE, GROUPS, GROUPS, 1);
        if (i + 1 == count || shades[i + 1].level != shades[i].level) depend(COMPUTE, SHADERS);
    }
}

/// Metres over the ground from which none of it is cut finer than its cells, and to the middle of a quarter that may hold some that is.
constexpr double CUT_BELOW = 17, CUT_REACH = 40;

/// Clears the visibility ids and reversed depth, and draws the terrain into them.
void draw_ground(const TileInstance *quarters, uint32_t count) {
    dispatch(SKYLINE, LAYOUT_SKYLINE_WAYS, 1, 1);
    if (view.above < CUT_BELOW) dispatch(LAY_RELIEF, LAYOUT_RELIEF_SIDE / 8, LAYOUT_RELIEF_SIDE / 8, 2);
    depend(COMPUTE, SHADERS);
    begin_drawing(images[BIND_VISIBLE].view, images[BIND_DEPTH].view, extent, false);
    bind_graphics(TERRAIN);
    vkCmdDrawMeshTasksEXT(cmd, LAYOUT_PATCHES_PER_QUARTER * count, 1, 1);
    bind_graphics(CUT_GROUND);
    if (view.above < CUT_BELOW) for (uint32_t k = 0; k < count; k++) {
        constexpr uint32_t MESHLETS = (LAYOUT_SHADE_PROBES - 1) / 2;
        const float *middle = quarters[k].terms[0];
        if ((quarters[k].place & (LAYOUT_TILE_OCEAN - 1)) >> LAYOUT_TILE_QUARTER_BITS < LAYOUT_MAX_LEVEL || hypotf(middle[0], middle[1]) > CUT_REACH) continue;
        push(k);
        vkCmdDrawMeshTasksEXT(cmd, MESHLETS * MESHLETS, 1, 1);
    }
    vkCmdEndRendering(cmd);
    depend(TARGETS, SHADERS | TARGETS);
}

// Grass, gravel and litter grow on patches of the finest terrain cells. Their sun shadow is cached.

constexpr double GRASS_RANGE = 88, SCREE_RANGE = 128;
constexpr int32_t PATCH_CELLS = 8, SCREE_CELLS = 4 * PATCH_CELLS;
/// `grassTask` amplifies a square of this many patches a side.
constexpr double TASK_PATCHES = 4;
/// The shadow fades out between these heights above the ground, and in as the sun's direction rises between these.
constexpr float SHADOW_LOW = 9, SHADOW_HIGH = 14, SUN_DARK = 0.1f, SUN_LIT = 0.2f;
/// Seconds a shadow map lasts, and on frames that also draw tree shadows.
constexpr float SHADOW_LIFE = 1.0f / 90, SHADOW_LIFE_BUSY = 1.0f / 48;
/// The map is redrawn once the eye has moved this many metres or the sun this far.
constexpr double SHADOW_DRIFT = 0.5;
constexpr float SHADOW_SUN_DRIFT = 1e-4f;

/// The shadow map as it was last drawn.
static struct { D3 origin; float sun[3], time; bool drawn; } baked;
static bool grass_casts;

static float ramp(float x, float zero, float one) { return fmaxf(fminf((x - zero) / (one - zero), 1), 0); }

/// Keeps the shadow map while the blades have moved less than a texel within it.
void plan_grass(Globals *g) {
    float strength = view.chart ? 0 : ramp(view.above, SHADOW_HIGH, SHADOW_LOW) * ramp(g->sun[2], SUN_DARK, SUN_LIT);
    g->grass_shadow_strength = strength;
    grass_casts = false;
    if (strength == 0) {
        baked.drawn = false;
        return;
    }
    D3 ground = {view.eye.x, view.eye.y, g->floor_height};
    float age = g->time - baked.time, x = g->sun[0] - baked.sun[0], y = g->sun[1] - baked.sun[1], z = g->sun[2] - baked.sun[2];
    bool kept = baked.drawn && g->history > 0 && g->time_step > 0 && age >= 0 && age < (view.casts ? SHADOW_LIFE_BUSY : SHADOW_LIFE) &&
                length(ground - baked.origin) < SHADOW_DRIFT && sqrtf(x * x + y * y + z * z) < SHADOW_SUN_DRIFT;
    if (!kept) {
        constexpr double TEXEL = LAYOUT_GRASS_SHADOW_WIDTH / LAYOUT_GRASS_SHADOW_SIDE;
        D2 projected = ground.xy - (D2){g->sun[0], g->sun[1]} * (ground.z / g->sun[2]);
        for (int k = 0; k < 2; k++) baked.origin[k] = ground[k] - (projected[k] - floor(projected[k] / TEXEL) * TEXEL);
        baked.origin.z = ground.z;
        memcpy(baked.sun, g->sun, sizeof baked.sun);
        baked.time = g->time;
        baked.drawn = grass_casts = true;
    }
    for (int k = 0; k < 3; k++) g->grass_shadow_eye[k] = view.eye[k] - baked.origin[k];
}

/// Lays the patches over the cells of the sheet around the eye. Returns the metres to one.
static double push_patches(bool cast, bool scree) {
    PatchGrid grid = {.patch_cells = scree ? SCREE_CELLS : PATCH_CELLS, .range = scree ? SCREE_RANGE : GRASS_RANGE, .cast = cast,
                      .scree = scree};
    double side = grid.patch_cells * LAYOUT_FINE_CELL;
    for (int k = 0; k < 2; k++) {
        double at = view.sheet[k] + LAYOUT_ROOT / 2, patch = floor(at / side);
        grid.base_cell[k] = (int32_t)patch * grid.patch_cells;
        grid.snap_offset[k] = (patch * side - at) * view.scale;
    }
    grid.size = side * view.scale;
    push(grid);
    return side * view.scale;
}

/// Task groups that cover `range` metres either way with patches of `width`.
static void draw_patches(double range, double width, uint32_t kinds) {
    uint32_t groups = 2 * (uint32_t)ceil(range / width) + 1;
    vkCmdDrawMeshTasksEXT(cmd, groups, groups, kinds);
}

static void draw_cover(bool cast) {
    if (view.above > SCREE_RANGE && !cast) return;
    double patch = push_patches(cast, false);
    if (cast || view.above <= GRASS_RANGE) {
        bind_graphics(BLADES + cast);
        draw_patches(cast ? LAYOUT_GRASS_SHADOW_WIDTH : GRASS_RANGE, TASK_PATCHES * patch, 1);
    }
    if (cast || view.above <= LAYOUT_LITTER_RANGE) {
        bind_graphics(LITTER + cast);
        draw_patches(LAYOUT_LITTER_RANGE, patch, 1);
    }
    for (int scree = 0; scree < 2; scree++) {
        double range = scree ? SCREE_RANGE : LAYOUT_GRAVEL_RANGE;
        patch = push_patches(cast, scree);
        bind_graphics(GRAVEL + cast);
        if (cast || view.above <= range) draw_patches(cast && scree ? LAYOUT_GRASS_SHADOW_WIDTH : range, patch, LAYOUT_GRAVEL_SIZES);
        bind_graphics(LOOSE);
        if (!cast && view.above <= LAYOUT_LOOSE_CELLS) draw_patches(LAYOUT_LOOSE_CELLS, 1, LAYOUT_GRAVEL_SIZES);
    }
}

void cast_grass(void) {
    if (!grass_casts) return;
    depend(SHADERS, TARGETS);
    begin_drawing(nullptr, images[BIND_GRASS_DEPTH].view, (VkExtent2D){LAYOUT_GRASS_SHADOW_SIDE, LAYOUT_GRASS_SHADOW_SIDE}, false);
    draw_cover(true);
    vkCmdEndRendering(cmd);
    depend(TARGETS, SHADERS);
}

/// Reduces the depth to its farthest over squares of the screen.
static void reduce_depth(void) {
    dispatch(HORIZON, div_ceil(extent.width, LAYOUT_DEPTH_TILE), div_ceil(extent.height, LAYOUT_DEPTH_TILE), 1);
    depend(COMPUTE, COMPUTE);
}

/// Draws what a pass has listed. Leaves the camera's targets open.
static void draw_pass(uint32_t stage) {
    uint32_t columns = div_ceil(extent.width, LAYOUT_DEPTH_TILE), rows = div_ceil(extent.height, LAYOUT_DEPTH_TILE);
    push((PlantList){.view = LAYOUT_CAMERA, .stage = stage});
    dispatch(CLEAR_SPLATS, columns, rows, 1);
    depend(COMPUTE, COMPUTE);
    for (uint32_t list = 1; list < LAYOUT_LEAF_LIST; list++) {
        push((PlantList){.list = list, .view = LAYOUT_CAMERA, .stage = stage});
        dispatch_list(SPLAT, list);
    }
    depend(COMPUTE, SHADERS);
    mark("splats");
    begin_drawing(images[BIND_VISIBLE].view, images[BIND_DEPTH].view, extent, true);
    bind_graphics(SPLATTED);
    vkCmdDraw(cmd, 6, columns * rows, 0, 0);
    draw_lists(LAYOUT_CAMERA, 0);
    mark("plants");
}

/// Draws the camera's plants and the ground cover over the terrain. Most plants in a forest lie behind others. The first pass leaves
/// out what the depth of the frame before hides, and the second draws what of it this frame's does not.
void draw_plants(Chunks camera, bool history) {
    static bool has_depth;
    if (!camera.count) {
        // Ground cover is independent of the plant lists. Refresh depth when they come back.
        has_depth = false;
        memset(host(COUNTERS), 0, 4 * LAYOUT_DISPATCH_BASE);
        if (view.above <= SCREE_RANGE) {
            begin_drawing(images[BIND_VISIBLE].view, images[BIND_DEPTH].view, extent, true);
            draw_cover(false);
            vkCmdEndRendering(cmd);
            depend(TARGETS, SHADERS);
        }
        return;
    }
    bool reset = !history || !has_depth;
    if (reset) reduce_depth();
    build_lists(LAYOUT_CAMERA, camera, 0, reset);
    has_depth = true;
    mark("cull");
    draw_pass(0);
    vkCmdEndRendering(cmd);
    depend(TARGETS | SHADERS, COMPUTE);
    reduce_depth();
    push((PlantList){.view = LAYOUT_CAMERA, .stage = 1});
    dispatch(TALLY, 1, 1, 1);
    depend(COMPUTE, COMPUTE | INDIRECT);
    push((PlantList){.view = LAYOUT_CAMERA, .stage = 2});
    dispatch_list(CULL, LAYOUT_HELD_LIST);
    dispatch_list(RETRY, LAYOUT_HIDDEN_LIST);
    cut_plants();
    dispatch(TALLY, 1, 1, 1);
    depend(COMPUTE, SHADERS | INDIRECT | COPY | TARGETS);
    vkCmdCopyBuffer(cmd, buffers[0][BIND_DRAWN].buffer, buffers[slot][COUNTERS].buffer, 1, &(VkBufferCopy){0, 0, 4 * LAYOUT_DISPATCH_BASE});
    mark("cull");
    draw_pass(2);
    draw_cover(false);
    vkCmdEndRendering(cmd);
    depend(TARGETS, SHADERS);
    // If the view has just opened, the next frame needs to know what has come into it.
    dispatch_list(HORIZON, LAYOUT_LISTS);
}

// Metre-scale radiance of canopy and terrain, gathered by probes two metres apart.

/// Seconds between gathers, and on frames that also draw tree shadows.
constexpr double GATHER_INTERVAL = 1.0 / 24, GATHER_INTERVAL_BUSY = 0.1;
static struct { D3 cell; double age; bool lit; } gathered;

static D3 probe_cell(void) { return (D3){floor(view.eye.x * 0.5), floor(view.eye.y * 0.5), floor(view.eye.z * 0.5)}; }

/// Decided before the stream lists plants, so that a frame that keeps its light lists no crowns out of view.
bool plan_light(void) {
    if (view.above >= LIGHTS_NONE) {
        gathered.lit = false;
        return false;
    }
    gathered.age += view.wind;
    D3 cell = probe_cell();
    bool moved = !gathered.lit || cell.x != gathered.cell.x || cell.y != gathered.cell.y || cell.z != gathered.cell.z;
    return view.wind == 0 || gathered.age >= (view.casts ? GATHER_INTERVAL_BUSY : GATHER_INTERVAL) || moved;
}

void gather_light(Chunks nearby) {
    gathered.cell = probe_cell();
    gathered.age = 0;
    gathered.lit = true;
    depend(SHADERS, COPY);
    vkCmdFillBuffer(cmd, buffers[0][BIND_EXTINCTION].buffer, 0, VK_WHOLE_SIZE, 0);
    depend(COPY, COMPUTE);
    if (nearby.count) {
        push((PlantList){.first = nearby.first, .count = nearby.count});
        dispatch(CROWNS, nearby.count, LAYOUT_CHUNK, LAYOUT_CROWN_PARTS);
        depend(COMPUTE, COMPUTE);
    }
    constexpr uint32_t COLUMNS = LAYOUT_LIGHT_SIDE / LAYOUT_LIGHT_INJECT_GROUP, PROBES = LAYOUT_LIGHT_SIDE / 2 / LAYOUT_LIGHT_GATHER_GROUP;
    dispatch(INJECT, COLUMNS, COLUMNS, 1);
    depend(COMPUTE, SHADERS);
    dispatch(GATHER, PROBES, PROBES, PROBES / 2);
    depend(COMPUTE, SHADERS);
}

void forget_world(void) {
    memset(levels, 0, sizeof levels);
    grown = 0;
    baked.drawn = gathered.lit = false;
}

void open_world(void) {
    constexpr VkImageUsageFlags DRAWN_INTO = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT, FILLED = VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    make_image(BIND_HEIGHTS, VK_FORMAT_R32G32_SINT, LAYOUT_S, LAYOUT_S, .layers = LAYERS, .stacked = true, .usage = FILLED);
    make_image(BIND_GROUND, VK_FORMAT_R32_UINT, LAYOUT_S, LAYOUT_S, .layers = LAYERS, .stacked = true, .usage = FILLED);
    make_image(BIND_CANOPY, VK_FORMAT_R8G8_UNORM, LAYOUT_S, LAYOUT_S, .layers = LAYERS, .stacked = true, .usage = FILLED);
    make_image(BIND_RELIEF, VK_FORMAT_R16_SFLOAT, LAYOUT_RELIEF_SIDE, LAYOUT_RELIEF_SIDE, .layers = 2, .stored = BIND_RELIEF_OUT, .sampler = samplers.repeat);
    make_image(BIND_RELIEF_KEYS, VK_FORMAT_R32_UINT, LAYOUT_RELIEF_SIDE / 8, LAYOUT_RELIEF_SIDE / 8, .layers = 2);
    make_image(BIND_FLOWS, VK_FORMAT_R16G16B16A16_UNORM, FLOW, FLOW, .layers = LAYERS, .stacked = true, .usage = FILLED);
    make_image(BIND_MESH_HEIGHTS, VK_FORMAT_R32G32_SFLOAT, LAYOUT_SHADE_PROBES - 1, LAYOUT_SHADE_PROBES - 1, .layers = LAYERS);
    // The shade pass reads each parent's layer while it writes the child's.
    make_image(BIND_SHADE, VK_FORMAT_R8G8_UNORM, LAYOUT_S, LAYOUT_S, .layers = LAYERS, .stacked = true, .stored = BIND_SHADING);
    make_image(BIND_VALLEY, HDR, 3 * LAYOUT_SHADE_PROBES, LAYOUT_SHADE_PROBES, .layers = LAYERS, .stacked = true, .stored = BIND_VALLEY_OUT);
    make_host_buffers(BIND_TILES, 4 * LAYERS * sizeof(TileInstance));
    make_host_buffers(BIND_DIRECTORY, LISTINGS * sizeof(Listing));

    make_buffer(BIND_PLANTS, (VkDeviceSize)SLABS * SLAB_PLANTS * sizeof(Plant), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_image(BIND_SKYLINE, VK_FORMAT_R32_SFLOAT, LAYOUT_SKYLINE_WAYS, LAYOUT_SKYLINE_RINGS);
    make_buffer(BIND_DRAWN, 4 * (LAYOUT_SOURCES + LAYOUT_PLACED),
                VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_PAIRS, LAYOUT_PAIRS * sizeof(uint32_t[2]), 0);
    make_buffer(BIND_PLACED, LAYOUT_PLACED * 64, 0);
    make_host_buffers(BIND_SLABS, SLABS * sizeof(Slab));
    make_host_buffers(BIND_CHUNKS, (3 + CASTS) * CHUNKS * sizeof(Chunk));
    // The lists of plants, then those of `resolve`.
    constexpr size_t COUNTED = 4 * LAYOUT_DISPATCH_BASE + 16 * LAYOUT_KIND_CLOUD;
    for (uint32_t s = 0; s < FRAMES; s++) {
        buffers[s][COUNTERS] = create_buffer(COUNTED, VK_BUFFER_USAGE_TRANSFER_DST_BIT, HOST_READS);
        memset(buffers[s][COUNTERS].bytes, 0, COUNTED);
    }

    make_image(BIND_SUN_DEPTHS, DEPTH, LAYOUT_SUN_SIDE, LAYOUT_SUN_SIDE, .layers = LAYOUT_SUN_LEVELS + 1, .usage = DRAWN_INTO,
               .sampler = samplers.shadow);
    bind_views(BIND_SUN_HEIGHTS, images[BIND_SUN_DEPTHS].view, images[BIND_SUN_DEPTHS].view, samplers.clamp);
    for (uint32_t l = 0; l <= LAYOUT_SUN_LEVELS; l++) layer_views[l] = layer_view(BIND_SUN_DEPTHS, layers[l] = l);
    make_host_buffers(BIND_SUN_LEVELS, (LAYOUT_SUN_LEVELS + 1) * sizeof(SunLevel));
    make_image(BIND_GRASS_DEPTH, DEPTH, LAYOUT_GRASS_SHADOW_SIDE, LAYOUT_GRASS_SHADOW_SIDE, .usage = DRAWN_INTO,
               .sampler = samplers.shadow);

    constexpr uint32_t SIDE = LAYOUT_LIGHT_SIDE;
    make_buffer(BIND_EXTINCTION, SIDE * SIDE * SIDE / 2 * sizeof(uint32_t), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_image(BIND_RADIANCE, HDR, SIDE, SIDE, SIDE / 2, .stored = BIND_RADIANCE_OUT);
    make_image(BIND_IRRADIANCE, HDR, SIDE / 2, SIDE / 2, SIDE / 2, .stored = BIND_IRRADIANCE_OUT);
}
