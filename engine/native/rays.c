// What rays meet, and the passes that trace them.
//
// A structure for each model at three sizes and two for each quarter of a terrain tile are built once. Each frame places them all anew in
// the structure of the world, so that wind, which leans a whole plant, only changes the place of its model.
#include "gpu.h"

constexpr VkBufferUsageFlags INPUT = ADDRESSED | VK_BUFFER_USAGE_ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_BIT_KHR,
                             STORAGE = ADDRESSED | VK_BUFFER_USAGE_ACCELERATION_STRUCTURE_STORAGE_BIT_KHR,
                             SCRATCH = ADDRESSED | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
constexpr VkDeviceSize ALIGNED = 256;
static inline VkDeviceSize aligned(VkDeviceSize n) { return (n + ALIGNED - 1) & ~(ALIGNED - 1); }

static VkAccelerationStructureGeometryKHR triangles_at(VkDeviceAddress corners, uint32_t count, VkDeviceAddress indices) {
    return (VkAccelerationStructureGeometryKHR){
        VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_KHR, .geometryType = VK_GEOMETRY_TYPE_TRIANGLES_KHR,
        .geometry.triangles = {VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_TRIANGLES_DATA_KHR,
                               .vertexFormat = VK_FORMAT_R32G32B32_SFLOAT, .vertexData.deviceAddress = corners, .vertexStride = 12,
                               .maxVertex = count - 1, .indexType = indices ? VK_INDEX_TYPE_UINT16 : VK_INDEX_TYPE_NONE_KHR,
                               .indexData.deviceAddress = indices},
        .flags = VK_GEOMETRY_OPAQUE_BIT_KHR};
}

static VkAccelerationStructureBuildGeometryInfoKHR building(const VkAccelerationStructureGeometryKHR *geometry, VkAccelerationStructureTypeKHR type) {
    return (VkAccelerationStructureBuildGeometryInfoKHR){
        VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_BUILD_GEOMETRY_INFO_KHR, .type = type,
        .flags = VK_BUILD_ACCELERATION_STRUCTURE_PREFER_FAST_TRACE_BIT_KHR, .geometryCount = 1, .pGeometries = geometry};
}

// Models

/// Faces of a model at most: near the eye, beyond, and where rays show leaves.
constexpr uint32_t SIZES = 3;
static const uint32_t FACES[SIZES] = {24000, 2400, 240000};
/// An instance names its first face in 24 bits, so models begin at whole blocks of faces.
constexpr uint32_t ALL_FACES = 32 << 20, FACE_BLOCK = 16, MOULDS = LAYOUT_RAY_MODELS;
typedef struct { uint32_t entry, first, faces; float (*corners)[3]; } Mould;
static Mould moulds[MOULDS];
static uint32_t mould_count, face_count;

typedef float F3 __attribute__((ext_vector_type(3)));
static inline float dotf(F3 a, F3 b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
static inline F3 crossf(F3 a, F3 b) { return a.yzx * b.zxy - a.zxy * b.yzx; }
static inline F3 unit(F3 a) { return a / sqrtf(fmaxf(dotf(a, a), 1e-20f)); }

static F3 octahedral(uint32_t code, uint32_t width) {
    float scale = 2.0f / ((1u << width) - 1), x = bits(code, 0, width) * scale - 1, y = bits(code, width, width) * scale - 1;
    float z = 1 - fabsf(x) - fabsf(y), back = fmaxf(-z, 0);
    return unit((F3){x - copysignf(back, x), y - copysignf(back, y), z});
}

/// A face as `modelFace` in rays.slang reads it: colour, normal, and whether light passes through or it bounds something solid.
static uint32_t face_word(F3 colour, F3 n, bool thin, bool solid) {
    float sum = fabsf(n.x) + fabsf(n.y) + fabsf(n.z), x = n.x / sum, y = n.y / sum;
    if (n.z < 0) {
        float was = x;
        x = copysignf(1 - fabsf(y), x), y = copysignf(1 - fabsf(was), y);
    }
    #define CODE(v, top) ((uint32_t)(sqrtf(fminf(fmaxf(v, 0), 1)) * top + 0.5f))
    return CODE(colour.x, 31) | CODE(colour.y, 63) << 5 | CODE(colour.z, 31) << 11 | (uint32_t)((x * 0.5f + 0.5f) * 127 + 0.5f) << 16 |
           (uint32_t)((y * 0.5f + 0.5f) * 127 + 0.5f) << 23 | (uint32_t)thin << 30 | (uint32_t)solid << 31;
}

static int by_error(const void *a, const void *b) {
    float x = *(const float *)a, y = *(const float *)b;
    return (x > y) - (x < y);
}

static uint32_t faces_of(const Cluster *c) {
    uint32_t faces = bits(c->counts, LAYOUT_CLUSTER_ELEMENT_BITS, LAYOUT_CLUSTER_TRIANGLE_BITS);
    return faces ? faces : bits(c->counts, 0, LAYOUT_CLUSTER_ELEMENT_BITS);
}

static uint32_t cut_faces(const Cluster *clusters, size_t count, float error) {
    uint32_t faces = 0;
    for (const Cluster *c = clusters; c < clusters + count; c++)
        if (c->error[0] <= error && error < c->error[1]) faces += faces_of(c);
    return faces;
}

/// The finest cut of the clusters with room for no more than `most` faces.
static float cut_error(const Cluster *clusters, size_t count, uint32_t most) {
    float *errors = malloc(count * sizeof *errors);
    for (size_t c = 0; c < count; c++) errors[c] = clusters[c].error[0];
    qsort(errors, count, sizeof *errors, by_error);
    size_t low = 0, high = count - 1;
    while (low < high) {
        size_t middle = (low + high) / 2;
        if (cut_faces(clusters, count, errors[middle]) > most) low = middle + 1; else high = middle;
    }
    float error = errors[low];
    free(errors);
    return error;
}

/// A voxel becomes one triangle that covers as much of the view from any side, turned as its leaves are.
static void speck(const Cluster *c, Voxel v, uint32_t seed, F3 corners[3], F3 *normal) {
    constexpr uint32_t CENTRE = LAYOUT_VOXEL_CENTRE_BITS;
    float cell = c->bounds[3], step = cell / (1 << LAYOUT_VOXEL_STEP_BITS);
    F3 at = (F3){c->bounds[0], c->bounds[1], c->bounds[2]} +
            step * (F3){bits(v.place, 0, CENTRE), bits(v.place, CENTRE, CENTRE), bits(v.place, 2 * CENTRE, CENTRE)};
    float cover = bits(v.place, LAYOUT_VOXEL_COVER_SHIFT, LAYOUT_VOXEL_COVER_BITS) / (float)((1 << LAYOUT_VOXEL_COVER_BITS) - 1);
    float order = bits(v.place, LAYOUT_VOXEL_LENGTH_SHIFT, LAYOUT_VOXEL_LENGTH_BITS) / (float)((1 << LAYOUT_VOXEL_LENGTH_BITS) - 1);
    seed = (seed ^ seed >> 16) * 0x7feb352d, seed = (seed ^ seed >> 15) * 0x846ca68b, seed ^= seed >> 16;
    float z = (seed & 1023) / 511.5f - 1, turn = (seed >> 10 & 1023) * (6.2831853f / 1024), flat = sqrtf(fmaxf(1 - z * z, 0));
    F3 facing = unit(order * octahedral(v.shade, LAYOUT_VOXEL_NORMAL_BITS) + (1 - order) * (F3){flat * cosf(turn), flat * sinf(turn), z} + 1e-5f);
    F3 x = unit(crossf(facing, fabsf(facing.z) < 0.9f ? (F3){0, 0, 1} : (F3){1, 0, 0})), y = crossf(facing, x);
    // Seen from all sides a leaf shows half of its area on average. An equilateral triangle has 1.299 of its reach squared.
    float reach = cell * sqrtf(2 * cover / 1.299f), spin = (seed >> 20) * (6.2831853f / 4096);
    for (int k = 0; k < 3; k++) corners[k] = at + reach * (cosf(spin + k * 2.0943951f) * x + sinf(spin + k * 2.0943951f) * y);
    *normal = facing;
}

static F3 corner_at(const Variant *model, Corner c) {
    constexpr uint32_t GRID = LAYOUT_CORNER_GRID_BITS;
    return (F3){model->cube[0], model->cube[1], model->cube[2]} +
           (model->cube[3] / LAYOUT_CORNER_MAX) * (F3){bits(c.place, 0, GRID), bits(c.place, GRID, GRID), bits(c.shade, 0, GRID)};
}

void gpu_mould(uint32_t variant, const Variant *model, const Cluster *clusters, size_t count, const Corner *corners, size_t,
               const uint8_t (*triangles)[3], size_t, const Voxel *voxels, size_t) {
    if (variant >= LAYOUT_RAY_MODELS / SIZES) die("rays have no room for the model of variant %u", variant);
    // Light passes through leaves, but between needles.
    const bool rock = model->flags & LAYOUT_FLAG_ROCK, needles = model->flags & LAYOUT_FLAG_NEEDLES, leafy = !rock && !needles;
    F3 colours[3];
    for (int k = 0; k < 3; k++) colours[k] = (F3){model->colours[k][0], model->colours[k][1], model->colours[k][2]};
    for (uint32_t size = 0; size < SIZES; size++) {
        float error = cut_error(clusters, count, FACES[size]);
        uint32_t faces = cut_faces(clusters, count, error), room = (faces + FACE_BLOCK - 1) & ~(FACE_BLOCK - 1);
        if (!faces) return;
        uint32_t first = __atomic_fetch_add(&face_count, room, __ATOMIC_RELAXED);
        if (first + faces > ALL_FACES) die("the models that rays meet have more than %u faces", ALL_FACES);
        uint32_t *words = (uint32_t *)buffers[0][BIND_RAY_FACES].bytes + first;
        float (*out)[3] = malloc(faces * 3 * sizeof *out), (*to)[3] = out;
        for (const Cluster *c = clusters; c < clusters + count; c++) {
            if (!(c->error[0] <= error && error < c->error[1])) continue;
            const bool meshed = bits(c->counts, LAYOUT_CLUSTER_ELEMENT_BITS, LAYOUT_CLUSTER_TRIANGLE_BITS);
            for (uint32_t f = 0, n = faces_of(c); f < n; f++) {
                F3 at[3], normal, colour;
                bool thin = false, solid = false;
                if (meshed) {
                    uint32_t shade = 0;
                    for (int k = 0; k < 3; k++) {
                        Corner corner = corners[c->first + triangles[c->triangles / 3 + f][k]];
                        at[k] = corner_at(model, corner);
                        shade = corner.shade;
                    }
                    normal = unit(crossf(at[1] - at[0], at[2] - at[0]));
                    uint32_t part = bits(shade, LAYOUT_CORNER_PART_SHIFT, LAYOUT_CORNER_PART_BITS);
                    solid = rock || part == LAYOUT_PART_BARK;
                    thin = leafy && !solid;
                    colour = rock ? 0.5f * (colours[0] + colours[1]) : colours[part % 3];
                } else {
                    Voxel v = voxels[c->first + f];
                    speck(c, v, c->first + f, at, &normal);
                    float bark = bits(v.shade, LAYOUT_VOXEL_BARK_SHIFT, LAYOUT_VOXEL_SHARE_BITS) / 7.0f,
                          shoot = bits(v.shade, LAYOUT_VOXEL_SHOOT_SHIFT, LAYOUT_VOXEL_SHARE_BITS) / 7.0f;
                    if (needles) bark = bark == 1; // Else it is the snow on a bough.
                    thin = leafy && bark < 0.5f;
                    colour = rock ? 0.5f * (colours[0] + colours[1]) : bark * colours[0] + (1 - bark) * ((1 - shoot) * colours[1] + shoot * colours[2]);
                }
                *words++ = face_word(colour, normal, thin, solid);
                for (int k = 0; k < 3; k++, to++) (*to)[0] = at[k].x, (*to)[1] = at[k].y, (*to)[2] = at[k].z;
            }
        }
        moulds[__atomic_fetch_add(&mould_count, 1, __ATOMIC_RELAXED)] = (Mould){SIZES * variant + size, first, faces, out};
    }
}

// Terrain

/// The ground of a quarter, and walls that hang from its edges, which only mirrors see: a ray that slips under an edge, where the next ground is
/// coarser, would find the sky.
enum { GROUND, WALLS, PARTS };
constexpr uint32_t STEPS = LAYOUT_N / 2 / LAYOUT_RAY_STRIDE, SIDE = STEPS + 2, POINTS = (SIDE + 1) * (SIDE + 1);
static const uint32_t PART_FACES[PARTS] = {2 * STEPS * STEPS, 2 * (SIDE * SIDE - STEPS * STEPS)};
constexpr float WALL = 2000; // Metres.
constexpr uint32_t NEW_TILES = 32;
static struct { Buffer corners; uint32_t layers[NEW_TILES], count; } fresh[FRAMES];
static Buffer grid, ground, tile_scratch;
/// What the layers of a tile without its day hold: spans of -1, then dark knots.
static Buffer dayless;
typedef int16_t Spans[LAYOUT_SPAN_SIDE * LAYOUT_SPAN_SIDE][4];
static VkAccelerationStructureKHR parts_of[LAYERS][4 * PARTS];
static VkDeviceSize part_scratch;

/// How each layer was shaded last, the hour of the sun or the moon by then, for which declination of it its day was worked out, as a sine, and at
/// which hour its probes were lit, unless they were drawn over since.
static struct { Shade shade; float hour, season, lit; bool baked, dull; } lands[LAYERS];
typedef uint64_t Layers[LAYOUT_MAX_LEVEL + 1][(LAYERS + 63) / 64]; // A set of layers, by level.
static Layers pending, around; // Those that lack their day, and those whose surroundings have come since.

/// The step of a quarter's ground over which a line of its grid stands, whose first and last are the feet of the walls.
static inline uint32_t within(uint32_t line) { return line < 1 ? 0 : line > STEPS ? STEPS : line - 1; }

/// Water and the crowns of far stands are part of what rays meet.
void mould_tile(uint32_t layer, const int32_t (*heights)[2], const uint16_t *canopy) {
    if (fresh[slot].count == NEW_TILES) die("a frame uploads more tiles than rays have room for");
    uint32_t k = fresh[slot].count++;
    pending[lands[layer].shade.level][layer / 64] &= ~(1ull << (layer % 64));
    around[lands[layer].shade.level][layer / 64] &= ~(1ull << (layer % 64));
    lands[layer].baked = false;
    fresh[slot].layers[k] = layer;
    float (*to)[3] = (float (*)[3])fresh[slot].corners.bytes + k * 4 * POINTS;
    for (uint32_t quarter = 0; quarter < 4; quarter++) {
        for (uint32_t row = 0; row <= SIDE; row++) {
            for (uint32_t col = 0; col <= SIDE; col++, to++) {
                bool foot = row % SIDE == 0 || col % SIDE == 0;
                uint32_t x = (quarter & 1) * LAYOUT_N / 2 + within(col) * LAYOUT_RAY_STRIDE;
                uint32_t y = (quarter >> 1) * LAYOUT_N / 2 + within(row) * LAYOUT_RAY_STRIDE;
                uint32_t at = (y + LAYOUT_HALO) * LAYOUT_S + x + LAYOUT_HALO;
                // Where no other water stands, the sea does.
                int32_t level = heights[at][1] == INT32_MIN ? 0 : heights[at][1], high = heights[at][0] > level ? heights[at][0] : level;
                // As `shellHeight` in canopy.slang.
                float dense = (canopy[at] & 255) / 255.0f, tall = (canopy[at] >> 8) * 0.25f, t = fminf(fmaxf((dense - 0.03f) / 0.86f, 0), 1);
                (*to)[0] = x, (*to)[1] = y, (*to)[2] = high * 1e-3f + 0.73f * tall * t * t * (3 - 2 * t) - (foot ? WALL : 0);
            }
        }
    }
}

static void build(uint32_t count, const VkAccelerationStructureBuildGeometryInfoKHR *builds, const VkAccelerationStructureBuildRangeInfoKHR *ranges) {
    const VkAccelerationStructureBuildRangeInfoKHR **each = malloc(count * sizeof *each);
    for (uint32_t b = 0; b < count; b++) each[b] = &ranges[b];
    vkCmdBuildAccelerationStructuresKHR(cmd, count, builds, each);
    free(each);
    depend(BUILD, BUILD | COMPUTE);
}

/// Names the structure of a model, or of a quarter of a tile, to the frames from this one on. Those before it may still be running.
static void publish(uint32_t entry, VkDeviceAddress structure, uint32_t first) {
    RayModel model = {.first = first};
    memcpy(model.structure, &structure, sizeof structure);
    vkCmdUpdateBuffer(cmd, buffers[0][BIND_RAY_MODELS].buffer, entry * sizeof model, sizeof model, &model);
}

static VkAccelerationStructureGeometryKHR part_at(VkDeviceAddress corners, uint32_t part) {
    return triangles_at(corners, POINTS, address_of(&grid) + part * 6 * PART_FACES[GROUND]);
}

static void build_tiles(void) {
    if (!fresh[slot].count) return;
    // New ground has no day yet.
    for (uint32_t k = 0; k < fresh[slot].count; k++) {
        copy_layer(BIND_SPANS, fresh[slot].layers[k], &dayless, 0);
        copy_layer(BIND_KNOTS_OUT, fresh[slot].layers[k], &dayless, sizeof(Spans));
    }
    depend(COPY, SHADERS);
    constexpr uint32_t EACH = 4 * PARTS;
    static VkAccelerationStructureGeometryKHR shapes[EACH * NEW_TILES];
    static VkAccelerationStructureBuildGeometryInfoKHR builds[EACH * NEW_TILES];
    static VkAccelerationStructureBuildRangeInfoKHR ranges[EACH * NEW_TILES];
    uint32_t count = EACH * fresh[slot].count;
    for (uint32_t b = 0; b < count; b++) {
        uint32_t layer = fresh[slot].layers[b / EACH], part = b % PARTS;
        shapes[b] = part_at(address_of(&fresh[slot].corners) + b / PARTS * POINTS * 12ull, part);
        builds[b] = building(&shapes[b], VK_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR);
        builds[b].dstAccelerationStructure = parts_of[layer][b % EACH];
        builds[b].scratchData.deviceAddress = aligned(address_of(&tile_scratch)) + b * part_scratch;
        ranges[b] = (VkAccelerationStructureBuildRangeInfoKHR){PART_FACES[part]};
        publish(LAYOUT_RAY_MODELS + EACH * layer + b % EACH, structure_address(parts_of[layer][b % EACH]), 0);
    }
    build(count, builds, ranges);
    fresh[slot].count = 0;
}

/// Moves structures that the device has built into memory of their size, for as long as the program runs, and publishes them.
static void compact(const Mould *models, const VkAccelerationStructureKHR *built, uint32_t count) {
    static VkDeviceSize sizes[MOULDS];
    compact_sizes(count, built, sizes);
    VkDeviceSize stored = 0, at = 0;
    for (uint32_t m = 0; m < count; m++) stored += aligned(sizes[m]);
    Buffer kept = create_buffer(stored, STORAGE, NEAR);
    begin_setup();
    for (uint32_t m = 0; m < count; at += aligned(sizes[m++])) {
        VkAccelerationStructureKHR to = create_structure(&kept, at, sizes[m], VK_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR);
        vkCmdCopyAccelerationStructureKHR(cmd, &(VkCopyAccelerationStructureInfoKHR){
            VK_STRUCTURE_TYPE_COPY_ACCELERATION_STRUCTURE_INFO_KHR, nullptr, built[m], to, VK_COPY_ACCELERATION_STRUCTURE_MODE_COMPACT_KHR});
        publish(models[m].entry, structure_address(to), models[m].first / FACE_BLOCK);
    }
    end_setup();
    for (uint32_t m = 0; m < count; m++) destroy_structure(built[m]);
}

void build_models(void) {
    constexpr uint32_t MOST = 1 << 20; // Faces at a time, unless one model has more.
    static VkAccelerationStructureGeometryKHR shapes[MOULDS];
    static VkAccelerationStructureBuildGeometryInfoKHR builds[MOULDS];
    static VkAccelerationStructureBuildRangeInfoKHR ranges[MOULDS];
    static VkAccelerationStructureKHR made[MOULDS];
    static VkDeviceSize places[MOULDS], sizes[MOULDS], rooms[MOULDS];
    for (uint32_t first = 0, count; first < mould_count; first += count) {
        const Mould *some = moulds + first;
        uint32_t faces = 0;
        for (count = 0; first + count < mould_count && (!count || faces + some[count].faces <= MOST); count++) faces += some[count].faces;
        Buffer inputs = create_buffer(faces * 36ull, INPUT, HOST | NEAR);
        VkDeviceSize stored = 0, room = 0, at = 0;
        for (uint32_t m = 0; m < count; at += some[m++].faces * 36ull) {
            memcpy((char *)inputs.bytes + at, some[m].corners, some[m].faces * 36ull);
            free(some[m].corners);
            shapes[m] = triangles_at(address_of(&inputs) + at, 3 * some[m].faces, 0);
            builds[m] = building(&shapes[m], VK_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR);
            builds[m].flags |= VK_BUILD_ACCELERATION_STRUCTURE_ALLOW_COMPACTION_BIT_KHR;
            ranges[m] = (VkAccelerationStructureBuildRangeInfoKHR){some[m].faces};
            VkAccelerationStructureBuildSizesInfoKHR needs = structure_sizes(&builds[m], &some[m].faces);
            places[m] = stored, sizes[m] = needs.accelerationStructureSize, rooms[m] = room;
            stored += aligned(needs.accelerationStructureSize), room += aligned(needs.buildScratchSize);
        }
        Buffer loose = create_buffer(stored, STORAGE, NEAR), scratch = create_buffer(room + ALIGNED, SCRATCH, NEAR);
        begin_setup();
        for (uint32_t m = 0; m < count; m++) {
            builds[m].dstAccelerationStructure = made[m] = create_structure(&loose, places[m], sizes[m], VK_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR);
            builds[m].scratchData.deviceAddress = aligned(address_of(&scratch)) + rooms[m];
        }
        build(count, builds, ranges);
        end_setup();
        compact(some, made, count);
        destroy_buffer(&inputs), destroy_buffer(&scratch), destroy_buffer(&loose);
    }
}

// The world

static VkAccelerationStructureKHR world;
static Buffer world_storage, world_scratch;

static VkAccelerationStructureGeometryKHR instances_at(VkDeviceAddress at) {
    return (VkAccelerationStructureGeometryKHR){
        VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_KHR, .geometryType = VK_GEOMETRY_TYPE_INSTANCES_KHR,
        .geometry.instances = {VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_GEOMETRY_INSTANCES_DATA_KHR, .data.deviceAddress = at}};
}

/// Whether this frame builds it.
static bool stale = true;

/// The world outlasts some frames, unless a tile in it is built anew: only the lean of plants in the wind is late by then. Rays are carried into the
/// space that it was built in.
void plan_world(Globals *g) {
    constexpr uint32_t HELD = 4;
    static uint32_t age;
    static bool was;
    static double rows[3][4];
    const bool seen = g->rays || g->splashing;
    stale = ++age >= HELD || !g->history || fresh[slot].count || seen != was;
    was = seen;
    if (stale) age = 0;
    double now[3][4];
    for (int r = 0; r < 3; r++) {
        for (int c = 0; c < 4; c++) {
            now[r][c] = c == 3 ? rows[r][3] : 0;
            for (int k = 0; k < 3; k++) now[r][c] += rows[r][k] * view.moved[k][c];
            if (stale) now[r][c] = r == c;
            g->world[r][c] = now[r][c];
        }
    }
    memcpy(rows, now, sizeof rows);
}

void build_world(bool seen, uint32_t quarters, Chunks around, uint32_t plants) {
    if (!stale) return;
    depend(SHADERS | BUILD, COPY | BUILD);
    build_tiles();
    if (!seen) return;
    constexpr uint32_t NEAR_PLANTS = 1 << 14; // At most so many also stand in the world as their finer models.
    uint32_t count = PARTS * quarters + plants + (plants < NEAR_PLANTS ? plants : NEAR_PLANTS);
    if (count > LAYOUT_RAY_INSTANCES) count = LAYOUT_RAY_INSTANCES;
    Buffer *instances = &buffers[0][BIND_RAY_INSTANCES];
    // A place that no instance takes names no structure, and rays pass it by. The first holds the counter.
    vkCmdFillBuffer(cmd, instances->buffer, 0, 64ull * (count + 1), 0);
    depend(COPY, COMPUTE);
    push((PlantList){.first = around.first, .count = around.count, .part = quarters});
    dispatch(RAY_TILES, div_ceil(quarters, 64), 1, 1);
    if (around.count) dispatch(RAY_PLANTS, around.count < LAYOUT_CULL_ROW ? around.count : LAYOUT_CULL_ROW, div_ceil(around.count, LAYOUT_CULL_ROW), 1);
    depend(COMPUTE, BUILD);
    VkAccelerationStructureGeometryKHR shape = instances_at(address_of(instances) + 64);
    VkAccelerationStructureBuildGeometryInfoKHR info = building(&shape, VK_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR);
    info.dstAccelerationStructure = world;
    info.scratchData.deviceAddress = aligned(address_of(&world_scratch));
    build(1, &info, &(VkAccelerationStructureBuildRangeInfoKHR){count});
}

// The light that cells of the world keep

static uint32_t gather_of(const Globals *g) { return g->rays & ((1 << LAYOUT_GATHER_BITS) - 1); }

void make_ray_targets(void) { make_image(BIND_SUN_RAYS, VK_FORMAT_R8_UNORM, extent.width, extent.height, .stored = BIND_SUN_RAYS_OUT); }

/// Whether the cells hold the light of paths, which keep it by pixels and not by places, or -1 where nothing in them counts.
static int kept = -1;

void gpu_forget_light(void) { kept = -1; }

static void clear_cells(bool paths) {
    if (kept == paths) return;
    kept = paths;
    vkCmdFillBuffer(cmd, buffers[0][BIND_CELLS].buffer, 0, VK_WHOLE_SIZE, 0);
    vkCmdFillBuffer(cmd, buffers[0][BIND_CELL_SUMS].buffer, 0, VK_WHOLE_SIZE, 0);
    depend(COPY, COMPUTE);
}

void trace_light(const Globals *g) {
    const uint32_t kind = gather_of(g), square = kind == LAYOUT_GATHER_PATHS ? 2 : LAYOUT_CELL_SQUARE;
    if (g->rays & LAYOUT_RAYS_SUN) dispatch(TRACE_SUN, div_ceil(extent.width, 8), div_ceil(extent.height, 8), 1);
    mark("sunrays");
    if (kind != LAYOUT_GATHER_NONE) {
        push((uint32_t){stale});
        dispatch(kind == LAYOUT_GATHER_PATHS ? FOLLOW_PATHS : LIGHT_CELLS, div_ceil(extent.width, 8 * square), div_ceil(extent.height, 8 * square), 1);
    }
    depend(COMPUTE, SHADERS);
    mark("rays");
}

/// Whether work that can wait leaves a frame alone, because the last ones took long. One frame in four it goes on all the same, each kind on its own.
static bool yields(const Globals *g, uint32_t turn) {
    constexpr double LONG = 13.5; // Of the 16.6 ms that a frame has.
    return gpu_took() > LONG && g->frame_index % 4 != turn;
}

void light_probes(const Globals *g) {
    constexpr uint32_t GROUPS = LAYOUT_PROBE_SIDE / 4;
    clear_cells(gather_of(g) == LAYOUT_GATHER_PATHS); // The first pass of a frame that reads them.
    if (!(g->rays & LAYOUT_RAYS_CANOPY) || (g->history && yields(g, 0))) return;
    dispatch(LIGHT_PROBES, GROUPS, GROUPS, 2 * GROUPS);
    depend(COMPUTE, SHADERS);
    mark("probes");
}

// The day

static float season_of(const Shade *s) { return s->sun[0] * s->pole[0] + s->sun[1] * s->pole[1] + s->sun[2] * s->pole[2]; }

/// The hour of what shines, by one meridian for all lands, and the sine of its declination.
static void place_lamp(const Globals *g, float *hour, float *season) {
    float along[3];
    for (int k = 0; k < 3; k++) along[k] = g->stars[k][0] * g->sun[0] + g->stars[k][1] * g->sun[1] + g->stars[k][2] * g->sun[2];
    *hour = g->stars[2][3] - atan2f(along[1], along[0]), *season = along[2];
}

/// A land as it was shaded last, but under what shines now: that has gone on around the pole since, or another has taken its place.
static Shade present(uint32_t layer, float hour, float season) {
    Shade s = lands[layer].shade;
    float turn = hour - lands[layer].hour, was = season_of(&s);
    F3 sun = {s.sun[0], s.sun[1], s.sun[2]}, pole = {s.pole[0], s.pole[1], s.pole[2]};
    F3 across = sqrtf((1 - season * season) / (1 - was * was)) * (sun - was * pole);
    sun = cosf(turn) * across + sinf(turn) * crossf(across, pole) + season * pole;
    for (int k = 0; k < 3; k++) s.sun[k] = sun[k];
    return s;
}

/// Takes up to `most` layers from a set, the broadest first.
static uint32_t taken(Layers from, uint32_t *batch, uint32_t most) {
    uint32_t n = 0;
    for (uint32_t level = 0; level < COUNT(pending); level++) {
        for (uint32_t w = 0; w < COUNT(pending[0]); w++) {
            for (uint64_t *bits = &from[level][w]; *bits; *bits &= *bits - 1) {
                if (n == most) return n;
                batch[n++] = w * 64 + __builtin_ctzll(*bits);
            }
        }
    }
    return n;
}

/// Works out the day of the layers that lack it, parents first, then again at the edge of what had yet to stream in, and lights the probes of all
/// by the present sun.
void light_day(const Globals *g, const Shade *shades, size_t count) {
    constexpr float NEW_SEASON = 0.0087f; // Half a degree of declination.
    float hour, season;
    place_lamp(g, &hour, &season);
    for (const Shade *s = shades; s < shades + count; s++) {
        lands[s->layer].shade = *s, lands[s->layer].hour = hour, lands[s->layer].dull = true;
        if (!lands[s->layer].baked || fabsf(season_of(s) - lands[s->layer].season) > NEW_SEASON)
            pending[s->level][s->layer / 64] |= 1ull << (s->layer % 64);
        if (!s->fresh) continue;
        for (uint32_t l = 0; l < LAYERS; l++) {
            // Rays read coarser ground the farther they are: three levels up within a tile's width.
            const uint32_t level = lands[l].shade.level, finer = level - s->level;
            if (!lands[l].baked || level < s->level || finer > 3) continue;
            const int x = (lands[l].shade.tile[0] >> finer) - s->tile[0], y = (lands[l].shade.tile[1] >> finer) - s->tile[1];
            if (x >= -1 && x <= 1 && y >= -1 && y <= 1) around[level][l / 64] |= 1ull << (l % 64);
        }
    }
    if (!(g->rays & LAYOUT_RAYS_STREAMED)) return;
    const bool still = g->time_step == 0;
    uint32_t batch[NEW_TILES];
    const uint32_t turn = still ? COUNT(batch) : yields(g, 2) ? 0 : 1;
    uint32_t n = taken(pending, batch, turn);
    n += taken(around, batch + n, turn - n);
    for (uint32_t k = 0; k < n; k++) {
        const uint32_t l = batch[k];
        lands[l].baked = lands[l].dull = true;
        lands[l].season = season_of(&lands[l].shade);
        push(lands[l].shade);
        dispatch(DAY_SPANS, div_ceil(LAYOUT_SPAN_SIDE, 8), div_ceil(LAYOUT_SPAN_SIDE, 8), 1);
    }
    if (n) {
        // The probes look up the spans of their neighbours.
        depend(COMPUTE, SHADERS);
        for (uint32_t k = 0; k < n; k++) {
            push(lands[batch[k]].shade);
            dispatch(DAY_KNOTS, div_ceil(LAYOUT_SHADE_PROBES, 4), div_ceil(LAYOUT_SHADE_PROBES, 4), 1);
        }
        depend(COMPUTE, SHADERS);
    }
    mark("bake");
    // Probes hold until the sun has moved by a twentieth of its width, and some seconds at most, for the air changes too.
    constexpr double MOVED = LAYOUT_SUN_ANGLE / 10;
    constexpr uint32_t MOST = LAYERS / 4, HELD = 256; // Lands lit in a frame, and frames that one can wait.
    static uint32_t next;
    bind_compute(DAY_LIGHT);
    for (uint32_t k = 0, lit = 0; k < LAYERS && (still || lit < MOST); k++, next = (next + 1) % LAYERS) {
        const uint32_t l = next;
        if (!lands[l].baked || !(still || lands[l].dull || fabsf(hour - lands[l].lit) > MOVED || (l ^ g->frame_index) % HELD == 0)) continue;
        lands[l].lit = hour, lands[l].dull = false, lit++;
        Shade land = present(l, hour, season);
        push(land);
        vkCmdDispatch(cmd, div_ceil(LAYOUT_SHADE_PROBES, 8), div_ceil(LAYOUT_SHADE_PROBES, 8), 1);
    }
    depend(COMPUTE, SHADERS);
    mark("day");
}

/// Shows what rays from the eye meet in place of the scene.
void check_rays(void) {
    dispatch(RAY_CHECK, div_ceil(extent.width, LAYOUT_RESOLVE_SIDE), div_ceil(extent.height, LAYOUT_RESOLVE_SIDE), 1);
    depend(COMPUTE, SHADERS);
}

void open_rays(void) {
    buffers[0][BIND_RAY_FACES] = create_buffer(4ull * ALL_FACES, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, HOST | NEAR);
    bind_buffer(BIND_RAY_FACES, &buffers[0][BIND_RAY_FACES]);
    make_buffer(BIND_RAY_MODELS, (LAYOUT_RAY_MODELS + 4 * PARTS * LAYERS) * sizeof(RayModel), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    begin_setup();
    vkCmdFillBuffer(cmd, buffers[0][BIND_RAY_MODELS].buffer, 0, VK_WHOLE_SIZE, 0);
    end_setup();
    constexpr VkDeviceSize ALL_CELLS = LAYOUT_LIGHT_CELLS + 2 * LAYOUT_PROBE_SIDE * LAYOUT_PROBE_SIDE * (LAYOUT_PROBE_SIDE / 2);
    make_buffer(BIND_CELLS, 16 * ALL_CELLS, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_CELL_SUMS, 32 * ALL_CELLS, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_RAY_INSTANCES, 64ull * (LAYOUT_RAY_INSTANCES + 1), INPUT | VK_BUFFER_USAGE_TRANSFER_DST_BIT);

    // The two triangles of a cell part along the diagonal that terrainMesh draws.
    grid = create_buffer(2 * SIDE * SIDE * 6, INPUT, HOST | NEAR);
    uint16_t *index[PARTS] = {grid.bytes, (uint16_t *)grid.bytes + 3 * PART_FACES[GROUND]};
    for (uint32_t row = 0; row < SIDE; row++) {
        for (uint32_t col = 0; col < SIDE; col++) {
            uint16_t a = row * (SIDE + 1) + col, b = a + 1, c = a + SIDE + 1, d = c + 1;
            bool wall = row % (SIDE - 1) == 0 || col % (SIDE - 1) == 0;
            for (int k = 0; k < 6; k++) *index[wall]++ = (uint16_t[]){a, b, d, a, d, c}[k];
        }
    }
    for (uint32_t s = 0; s < FRAMES; s++) fresh[s].corners = create_buffer(NEW_TILES * 4 * POINTS * 12, INPUT, HOST | NEAR);
    VkDeviceSize sizes[PARTS], at = 0;
    for (uint32_t p = 0; p < PARTS; p++) {
        VkAccelerationStructureGeometryKHR shape = part_at(address_of(&grid), p);
        VkAccelerationStructureBuildGeometryInfoKHR info = building(&shape, VK_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR);
        VkAccelerationStructureBuildSizesInfoKHR needs = structure_sizes(&info, &PART_FACES[p]);
        sizes[p] = aligned(needs.accelerationStructureSize);
        if (part_scratch < aligned(needs.buildScratchSize)) part_scratch = aligned(needs.buildScratchSize);
    }
    ground = create_buffer(4 * LAYERS * (sizes[GROUND] + sizes[WALLS]), STORAGE, NEAR);
    tile_scratch = create_buffer(4 * PARTS * NEW_TILES * part_scratch + ALIGNED, SCRATCH, NEAR);
    for (uint32_t q = 0; q < 4 * PARTS * LAYERS; at += sizes[q++ % PARTS])
        parts_of[q / (4 * PARTS)][q % (4 * PARTS)] = create_structure(&ground, at, sizes[q % PARTS], VK_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL_KHR);

    constexpr VkImageUsageFlags CLEARED = VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    dayless = create_buffer(sizeof(Spans) + 3 * LAYOUT_SHADE_PROBES * (LAYOUT_DAY_KNOTS + 1) * LAYOUT_SHADE_PROBES * 8,
                            VK_BUFFER_USAGE_TRANSFER_SRC_BIT, HOST | NEAR);
    memset(dayless.bytes, 0, dayless.size);
    for (size_t k = 0; k < sizeof(Spans) / 2; k++) ((int16_t *)dayless.bytes)[k] = -INT16_MAX;
    make_image(BIND_SPANS, VK_FORMAT_R16G16B16A16_SNORM, LAYOUT_SPAN_SIDE, LAYOUT_SPAN_SIDE, .layers = LAYERS, .stacked = true, .stored = BIND_SPANS_OUT, .usage = CLEARED);
    make_image(BIND_KNOTS_OUT, HDR, 3 * LAYOUT_SHADE_PROBES, (LAYOUT_DAY_KNOTS + 1) * LAYOUT_SHADE_PROBES, .layers = LAYERS, .stacked = true, .usage = CLEARED);
    make_image(BIND_PROBE_LIGHT, HDR, LAYOUT_PROBE_SIDE, LAYOUT_PROBE_SIDE, 2 * LAYOUT_PROBE_SIDE, .stored = BIND_PROBE_LIGHT_OUT,
               .sampler = samplers.repeat);

    VkAccelerationStructureGeometryKHR shape = instances_at(0);
    VkAccelerationStructureBuildGeometryInfoKHR info = building(&shape, VK_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR);
    VkAccelerationStructureBuildSizesInfoKHR needs = structure_sizes(&info, &(uint32_t){LAYOUT_RAY_INSTANCES});
    world_storage = create_buffer(needs.accelerationStructureSize, STORAGE, NEAR);
    world_scratch = create_buffer(needs.buildScratchSize + ALIGNED, SCRATCH, NEAR);
    world = create_structure(&world_storage, 0, needs.accelerationStructureSize, VK_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL_KHR);
    bind_structure(BIND_WORLD, world);
}
