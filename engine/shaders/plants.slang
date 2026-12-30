implementing orogen;

static const uint SLAB_BITS = LAYOUT_SLAB_BITS;
static const uint CHUNK = LAYOUT_CHUNK;
static const uint WORK = 64;
static const uint WALK = 16; // The most clusters that one lane cuts in turn, while others wait for it.
static const uint ROW = 32768;

// A slab holds the plants of one size class.
enum Size { giant, overstory, canopy, midstory, understory, groundCover }
// By size: the error in pixels at which a cluster is refined, and the height under which a plant is young.
static const float TOLERANCE[6] = { 1.85, 1.68, 2.14, 2.38, 2.12, 2.84 };
static const float HIDDEN = 1.6; // How much farther the leaves behind a crown seem than they are.
static const float YOUNG_UNDER[6] = { 0.0, 11.5, 10.0, 4.7, 0.9, 0.28 };

// The parts of a plant that a corner can belong to.
enum Part { bark = LAYOUT_PART_BARK, leaf = LAYOUT_PART_LEAF, shoot = LAYOUT_PART_SHOOT, rock = LAYOUT_PART_ROCK }

// Opaque triangles, three brick sizes, leaf silhouettes, moss roots, what opens near the eye, pictured trees, deferred cuts, and the
// plants and clusters that the first pass finds hidden.
static const uint TRI_LIST = 0;
static const uint LEAF_LIST = LAYOUT_LEAF_LIST;
static const uint MOSS_LIST = LAYOUT_MOSS_LIST;
static const uint VIEW_LIST = LAYOUT_VIEW_LIST;
static const uint OPEN_LIST = LAYOUT_OPEN_LIST;
static const uint DICE_LIST = LAYOUT_DICE_LIST;
static const uint CUT_LIST = LAYOUT_CUT_LIST;
static const uint HELD_LIST = LAYOUT_HELD_LIST;
static const uint HIDDEN_LIST = LAYOUT_HIDDEN_LIST;
static const uint ROOM[LAYOUT_LISTS] = { 1 << 20, 4 << 20, 1 << 20, 1 << 18, 1 << 20, 1 << 16, 1 << 16, 1 << 16, 1 << 20, 1 << 18, 1 << 20, 1 << 20 };
static const uint FIRST[LAYOUT_LISTS] = { 0, 1 << 20, 5 << 20, 6 << 20, (6 << 20) + (1 << 18), (7 << 20) + (1 << 18), (7 << 20) + (1 << 18) + (1 << 16),
                                          (7 << 20) + (1 << 18) + (2 << 16), (7 << 20) + (1 << 18) + (3 << 16), (8 << 20) + (1 << 18) + (3 << 16),
                                          (8 << 20) + (2 << 18) + (3 << 16), (10 << 20) + (2 << 18) + (3 << 16) };
static const uint LADEN = 1u << 31; // Marks the cluster of a laden conifer in a list, or one of the twigs of a bare crown.
static const uint TUFTS = 1u << 30; // The half of a cluster of twigs that shows near by alone.
static const uint DRIFTS = 24; // One bit per twig that bears snow.
uint clusterIn(uint2 pair) { return bits(pair.y, 0, LAYOUT_CLUSTER_BITS); }
static const uint SLOTS[4] = { 0, 16, 64, 256 };

static const uint INSTANCE_COUNT = LAYOUT_INSTANCE_COUNT;
static const uint TRIANGLE_COUNT = LAYOUT_TRIANGLE_COUNT;
static const uint VOXEL_COUNT = LAYOUT_VOXEL_COUNT;
static const uint DISPATCH_BASE = LAYOUT_DISPATCH_BASE;

[[vk::binding(BIND_VARIANTS, 0)]] StructuredBuffer<Variant> variants;
[[vk::binding(BIND_CLUSTERS, 0)]] StructuredBuffer<Cluster> clusters;
[[vk::binding(BIND_CORNERS, 0)]] StructuredBuffer<Corner> corners;
[[vk::binding(BIND_TRIANGLES, 0)]] StructuredBuffer<uint> triangleCorners;
[[vk::binding(BIND_VOXELS, 0)]] StructuredBuffer<Voxel> voxels;
[[vk::binding(BIND_PLANTS, 0)]] StructuredBuffer<Plant> plants;
[[vk::binding(BIND_SLABS, 0)]] StructuredBuffer<Slab> slabs;
[[vk::binding(BIND_CHUNKS, 0)]] StructuredBuffer<Chunk> chunks;
[[vk::binding(BIND_DRAWN, 0)]] RWStructuredBuffer<uint> drawn;
[[vk::binding(BIND_PAIRS, 0)]] RWStructuredBuffer<uint2> pairs;
[[vk::binding(BIND_HORIZON, 0)]]
[[vk::image_format("r32f")]]
RWTexture2D<float> depthHorizon;
[[vk::push_constant]] ConstantBuffer<PlantList> plantList;

// `plantList.view` is the camera, or one more than the sun level that the pass draws.
static const uint CAMERA = LAYOUT_CAMERA;
SunLevel castLevel() { return sunLevels[plantList.part != 0 ? SUN_LEVELS : plantList.view - 1]; }

// The place in a list of what a group draws or cuts first. It goes on where the pass before ended.
uint listSlot(uint list, uint3 group, uint size) { return drawn[LAYOUT_LIST_BEGINS + list] + (group.y * ROW + group.x) * size; }

float4 quad(float values[4]) {
    return float4(values[0], values[1], values[2], values[3]);
}

uint clusterSize(Cluster c) {
    return bits(c.counts, 0, LAYOUT_CLUSTER_ELEMENT_BITS);
}

uint triangleCount(Cluster c) {
    return bits(c.counts, LAYOUT_CLUSTER_ELEMENT_BITS, LAYOUT_CLUSTER_TRIANGLE_BITS);
}

uint cornerIndex(uint offset) {
    return (triangleCorners[offset / 4] >> (offset % 4 * 8)) & 255;
}

// Shoots and leaf kites have implicit triangles.
uint3 cornersOf(Cluster c, uint triangle) {
    if ((c.counts & LAYOUT_CLUSTER_LEAF) != 0) return 2 * (triangle & ~1u) + ((triangle & 1) == 0 ? uint3(0, 1, 2) : uint3(0, 2, 3));
    if ((c.counts & LAYOUT_CLUSTER_STEM) != 0) {
        uint i = triangle % LAYOUT_STEM_FACES / 2, a = triangle / LAYOUT_STEM_FACES * LAYOUT_STEM_CORNERS + i;
        uint b = a - i % 3 + (i + 1) % 3;
        return (triangle & 1) == 0 ? uint3(a, b, a + 3) : uint3(b, b + 3, a + 3);
    }
    uint offset = c.triangles + 3 * triangle;
    return uint3(cornerIndex(offset), cornerIndex(offset + 1), cornerIndex(offset + 2));
}

struct Instance {
    float3 foot;
    float height;
    float2 turn, pitch, spin; // Loose stone spins about its own axis before the slope pitches it.
    uint variant, hash;
    float2 spot;
    int layer;
    Size size;
    uint tintId;
    Form form;
};

bool looseStone(Instance p) {
    return p.form == Form.talus || p.form == Form.cobbles;
}

uint variantIndex(Size size, float height, uint seed) {
    float threshold = YOUNG_UNDER[size];
    if (threshold == 0) return seed % VARIANTS;
    return height < threshold ? seed % YOUNG : YOUNG + seed % (VARIANTS - YOUNG);
}

uint plantHash(Plant plant) {
    uint species = bits(plant.packed, LAYOUT_SPECIES_SHIFT, LAYOUT_SPECIES_BITS);
    return hash(asuint(plant.x) ^ hash(asuint(plant.y)) ^ species * GOLDEN_HASH);
}

Instance instanceAt(uint instance) {
    Slab slab = slabs[instance >> SLAB_BITS];
    Plant plant = plants[instance];
    uint packed = plant.packed;
    float heightScale = bits(packed, 0, LAYOUT_HEIGHT_BITS) / float((1u << LAYOUT_HEIGHT_BITS) - 1);
    float height = heightScale * heightScale * LAYOUT_TALLEST;

    Instance p;
    // A slab's place packs its size class above the layer of its raster.
    p.size = (Size)(slab.place >> LAYOUT_SLAB_LAYER_BITS);
    p.layer = bits(slab.place, 0, LAYOUT_SLAB_LAYER_BITS);
    uint species = bits(packed, LAYOUT_SPECIES_SHIFT, LAYOUT_SPECIES_BITS);
    p.form = formOf(species);
    p.spin = float2(1, 0);
    p.tintId = bits(packed, LAYOUT_TINT_SHIFT, LAYOUT_TINT_BITS);
    // The slab bends as the sheet does around the eye. Within the range of plants its turn does not show in a crown.
    float2 sheet = float2(plant.x, plant.y);
    p.foot = float3(slab.terms[0] + cmul(sheet, slab.terms[1] + cmul(sheet, slab.terms[2])), slab.z + plant.z);
    p.spot = (sheet + slab.offset) / slab.cell;
    p.hash = plantHash(plant);
    bool cliff = p.form == Form.cliff;
    bool boulder = p.form == Form.boulder;
    bool loose = looseStone(p);
    bool stone = cliff || boulder || loose;
    // The step of the compass tells one sea stack from another.
    bool stack = p.form == Form.stack;
    uint own = stack ? packed >> LAYOUT_ASPECT_SHIFT : stone ? p.hash % VARIANTS : variantIndex(p.size, height, p.hash);
    p.variant = species * VARIANTS + own;
    float dist = length(p.foot);
    float range = slab.range;
    if (p.size >= Size.understory && p.form != Form.fallenLog) {
        float pixels = loose ? 3 : p.form == Form.lushGrass ? 9 : 6;
        range = min(range, height / (pixels * g.pixelAngle));
    }
    float fade = rangeFade(dist, range);
    p.height = height * saturate(2 - 2 * fade - unit8(p.hash >> 12));
    if (p.form == Form.flowers && p.size == Size.groundCover) p.height *= step(0.05 + 0.9 * unit8(p.hash >> 20), inFlower(p.foot));
    int pitch = int(bits(packed, LAYOUT_PITCH_SHIFT, LAYOUT_PITCH_BITS)) - (cliff ? LAYOUT_CLIFF_PITCH : 0);
    const float ASPECT_STEP = 2 * PI / (1 << LAYOUT_ASPECT_BITS);
    float angle = cliff || p.form == Form.fallenLog || pitch != 0 ? (packed >> LAYOUT_ASPECT_SHIFT) * ASPECT_STEP : (p.hash >> 8) * 1e-3;
    if (cliff || stone && pitch != 0) angle += (unit8(p.hash >> 24) - 0.5) * ASPECT_STEP;
    p.turn = unitVector(angle);
    if (stack && own < 3) {
        // The first three stand where they were surveyed.
        float2 north = normalize(upright(g.stars[2].xyz, p.foot.xy).xy);
        p.turn = float2(north.y, -north.x);
    }
    p.pitch = unitVector(pitch * LAYOUT_PITCH_STEP);
    // Few trees stand plumb.
    if (!stone && p.size <= Size.midstory && p.form == Form.plain) p.pitch = unitVector(0.09 * (unit8(p.hash >> 6) - 0.5));
    if (boulder || loose) p.spin = unitVector((p.hash >> 8) * 1e-3);
    if (cliff) p.foot.z += LAYOUT_CLIFF_LIFT * p.height;
    // Follow the terrain morph beneath rock, windthrow and trees. What the ground has left too far under it is gone.
    bool tree = !stone && !stack && p.size <= Size.midstory && p.form != Form.fallenLog;
    if ((boulder || cliff || tree || p.form == Form.fallenLog) && dist < 0.5 * g.terrainRange * N * slab.cell) {
        TileInstance t;
        Raster r = underfoot(p.foot, t);
        if (sheetCell(t) < slab.cell) {
            float anchor = g.eye.z + p.foot.z + height * (cliff ? -0.09 : boulder ? LAYOUT_BOULDER_BURIAL : 0);
            float floorZ = footing(r).z;
            float morph = morphAt(dist, t);
            if (morph > 0) {
                float parent = 2 * sheetCell(t) == slab.cell ? anchor : footing(rasterAt(t, r.lattice, tileLevel(t) - 1)).z;
                floorZ = lerp(floorZ, parent, morph);
            }
            float drop = max(0, anchor - floorZ);
            float limit = height * (tree ? 0.12 : LAYOUT_ROCK_SETTLE);
            p.foot.z -= min(drop, limit);
            p.height *= 1 - smoothstep(0.65 * limit, limit, drop);
        }
    }
    return p;
}

// The cut, mesh and shading of a plant share the one placement on the moving ground.
struct Placement {
    float4 foot, turn, spin;
    uint4 own;
};
[[vk::binding(BIND_PLACED, 0)]] RWStructuredBuffer<Placement> placements;

uint placeOnce(uint slot, uint instance, Instance p) {
    if (slot >= LAYOUT_PLACED) return LAYOUT_PLACED + instance;
    Placement at = { float4(p.foot, p.height), float4(p.turn, p.pitch), float4(p.spin, p.spot),
                     uint4(p.variant, p.hash, p.layer | (uint(p.size) << LAYOUT_SLAB_LAYER_BITS), p.tintId) };
    placements[slot] = at;
    drawn[LAYOUT_SOURCES + slot] = instance;
    return slot;
}

uint sourceOf(uint slot) {
    if (slot >= LAYOUT_PLACED) return slot - LAYOUT_PLACED;
    return drawn[LAYOUT_SOURCES + slot];
}

Instance placedAt(uint slot) {
    if (slot >= LAYOUT_PLACED) return instanceAt(slot - LAYOUT_PLACED);
    Placement at = placements[slot];
    Instance p;
    p.foot = at.foot.xyz;
    p.height = at.foot.w;
    p.turn = at.turn.xy;
    p.pitch = at.turn.zw;
    p.spin = at.spin.xy;
    p.spot = at.spin.zw;
    p.variant = at.own.x;
    p.hash = at.own.y;
    p.layer = bits(at.own.z, 0, LAYOUT_SLAB_LAYER_BITS);
    p.size = (Size)(at.own.z >> LAYOUT_SLAB_LAYER_BITS);
    p.tintId = at.own.w;
    p.form = formOf(p.variant / VARIANTS);
    return p;
}

float3 turned(Instance p, float3 v) {
    v.xy = float2(v.x * p.spin.x - v.y * p.spin.y, v.x * p.spin.y + v.y * p.spin.x);
    v.xz = float2(v.x * p.pitch.x - v.z * p.pitch.y, v.x * p.pitch.y + v.z * p.pitch.x);
    return float3(v.x * p.turn.x - v.y * p.turn.y, v.x * p.turn.y + v.y * p.turn.x, v.z);
}

float3 toPlant(Instance p, float3 v) {
    float x = dot(v.xy, p.turn);
    float3 own = float3(x * p.pitch.x + v.z * p.pitch.y, dot(v.xy, float2(-p.turn.y, p.turn.x)),
                        v.z * p.pitch.x - x * p.pitch.y);
    return float3(dot(own.xy, p.spin), dot(own.xy, float2(-p.spin.y, p.spin.x)), own.z);
}

// How much wider than its model a tree grew. No crown moves out of the margin that `inside` leaves round a cluster.
float spreadOf(Instance p, Variant v) {
    float girth = (v.flags & LAYOUT_FLAG_NEEDLES) != 0 ? 0.28 : (v.flags & LAYOUT_FLAG_BROADLEAF) != 0 && p.size <= Size.canopy ? 0.16 : 0;
    return 1 + girth * (unit8(p.hash >> 12) - 0.3);
}

// A direction in metres in the space of the model.
float3 toModel(Instance p, Variant v, float3 way) {
    return toPlant(p, way) / (p.height * float3(float2(spreadOf(p, v)), 1));
}

// What the wind adds to a place in the space of the model: its lean for each square of the height, and how far it rises.
float3 swayAt(Instance p, float3 local, float sway, float time) {
    if (p.form == Form.fallenLog || p.form == Form.snag) return 0;
    float phase = unit8(p.hash) * (2 * PI);
    float2 wind = g.wind / 12 / max(1, length(g.wind) / 24);
    float flutter = sin(phaseAt(time, 248) + phase + 60 * (local.x + local.y));
    float bend = sin(phaseAt(time, 76) + phase) + 0.5 * sin(phaseAt(time, 201) + 1.7 * phase);
    return float3(wind * (0.012 * bend), (p.size <= Size.midstory ? 0.0018 : 0.006) * (0.3 + length(wind)) * sway * sway * flutter);
}

float3 placed(Instance p, Variant v, float3 local, float sway, float time) {
    local.xy *= spreadOf(p, v);
    float3 blown = 0;
    if ((v.flags & LAYOUT_FLAG_ROCK) == 0) blown = swayAt(p, local, sway, time);
    local.z += blown.z;
    return p.foot + (turned(p, local) + float3(blown.xy * local.z * local.z, 0)) * p.height;
}

// How far from here the wind had that place in the frame before.
float3 blownFrom(Instance p, Variant v, float3 local, float sway) {
    local.xy *= spreadOf(p, v);
    float3 blown = swayAt(p, local, sway, g.previousTime) - swayAt(p, local, sway, g.time);
    return (turned(p, float3(0, 0, blown.z)) + float3(blown.xy * local.z * local.z, 0)) * p.height;
}

// That field as a share of its largest value.
float share(uint word, uint shift, uint count) {
    return bits(word, shift, count) / float((1u << count) - 1);
}

static const float EXTRA_STEPS = (1 << LAYOUT_CORNER_SWAY_BITS) - 1;

struct Vertex {
    float3 grid, normal;
    float light;
    uint part;
    uint extra; // Sway on a plant, hold of snow on a rock or the row of a leaf, in `EXTRA_STEPS`.
    uint strip; // The part of the scan that a sprig of needles shows.
};

Vertex unpackCorner(Corner c) {
    Vertex vertex;
    uint grid = LAYOUT_CORNER_GRID_BITS;
    vertex.grid = float3(bits(c.place, 0, grid), bits(c.place, grid, grid), bits(c.shade, 0, grid));
    vertex.light = share(c.place, LAYOUT_CORNER_LIGHT_SHIFT, LAYOUT_CORNER_LIGHT_BITS);
    vertex.normal = octahedral(c.shade >> LAYOUT_CORNER_NORMAL_SHIFT, LAYOUT_CORNER_NORMAL_BITS);
    vertex.part = bits(c.shade, LAYOUT_CORNER_PART_SHIFT, LAYOUT_CORNER_PART_BITS);
    vertex.extra = bits(c.shade, LAYOUT_CORNER_SWAY_SHIFT, LAYOUT_CORNER_SWAY_BITS);
    vertex.strip = 0;
    return vertex;
}

// How much of the snow that falls on them its boughs hold. Wind and sun strip some stands, and small
// trees stay laden.
float boughHold(Instance p) {
    float stand = grain(float3(worldAt(p.foot).xy, 0), 256, 0).x - GRAIN.x;
    return clamp(0.66 + 1.0 * stand + 0.36 * (unit8(p.hash >> 4) - 0.5) + 0.2 * smoothstep(14, 5, p.height), 0.45, 1);
}

float boughLoad(Instance p) {
    float load = lyingSnow(p.foot);
    return load > 0 ? load * boughHold(p) : 0;
}

// Metres of snow piled on a rock of this height. Its cover starts at a hold of one half.
float rockSnow(Instance p, float hold) {
    if (hold <= 0.46) return 0;
    return min(0.10 * p.height, 0.9) * smoothstep(0.46, 1, hold) * lyingSnow(p.foot);
}

float3 cornerAt(Instance p, Variant v, Vertex vertex, float time) {
    float3 local = quad(v.cube).xyz + vertex.grid * (v.cube[3] / LAYOUT_CORNER_MAX);
    if ((v.flags & LAYOUT_FLAG_ROCK) != 0)
        return placed(p, v, local, 0, time) + float3(0, 0, rockSnow(p, vertex.extra / EXTRA_STEPS));
    float sway = vertex.extra / EXTRA_STEPS;
    if ((v.flags & LAYOUT_FLAG_BROADLEAF) != 0 && (Part)vertex.part == Part.bark) {
        sway = 0;
        // A stem far below a pixel would fade before its leaves do.
        local += vertex.normal * (0.35 * g.pixelAngle * length(p.foot) / p.height);
    }
    return placed(p, v, local, sway, time);
}

// A leaf that drops have struck nods about its foot.
[[vk::binding(BIND_LEAF_BENDS, 0)]] StructuredBuffer<LeafBend> leafBends;

uint leafKey(uint instance, uint cluster, uint corner) { return max(hash(instance ^ hash(cluster << 4 | corner >> 2)), 1); }

float3 nodded(float3 at, float3 foot, float3 tip, float angle) {
    float3 axis = normalize(cross(AXIS_Z, tip - foot) + 1e-6), arm = at - foot;
    float2 turn = unitVector(angle);
    return foot + arm * turn.x + cross(axis, arm) * turn.y + axis * (dot(axis, arm) * (1 - turn.x));
}

// Its angle now and in the frame before.
float2 nodOf(uint instance, uint cluster, uint corner, float3 at) {
    if ((g.splashing & LAYOUT_SPLASH_RAIN) == 0 || dot(at, at) > 9 * LAYOUT_BEAD_RANGE * LAYOUT_BEAD_RANGE) return 0;
    uint key = leafKey(instance, cluster, corner);
    LeafBend b = leafBends[key % LAYOUT_LEAF_BENDS];
    return b.key == key ? float2(b.angle, b.before) : 0;
}

// Transform the frustum once per instance. All cluster tests use model space.
struct Sight {
    float4 planes[5];
    float lengths[5];
    float3 eye;
    float3 centre, shrink, away; // Of a crown, the inverse of its radii, and the way through that sphere from the eye.
    float pixels;
    bool sun;
    bool leafCutout;
    float reach;
    float mossRange;
    uint first; // Of its clusters. Lists and ids count from there.
    uint damp;
    uint laden; // Snow held by a conifer, of 255.
    float shed; // Share of its leaves that has fallen, and what tells which.
    uint own;
    bool needles, fern;
    float breadth; // Maximum stretch of its leaves.
    float relief; // Metres that its bark or stone stands in and out.
    bool stone;
};

// Of a tree that sheds its leaves. Each has a week of its own for that.
Leafage leafage(Instance p) {
    Leafage kept = { 0, 0 };
    if ((variants[p.variant].flags & LAYOUT_FLAG_BROADLEAF) == 0 || evergreen(p.variant / VARIANTS) || looks[TINTS + p.tintId].ground.sheds == 0) return kept;
    return leafageOf(p.foot.xy, g.eye.z + p.foot.z, 3 * (unit8(p.hash >> 6) - 0.5));
}

// Whether a cluster of its leaves has fallen.
bool fallen(uint own, uint cluster, float shed) { return shed > 0 && unit8(hash(own ^ cluster)) < 1.01 * shed; }

// A count-min sketch of visible area. A collision can only buy a plant more detail. The key stays with it if its slab moves.
static const uint AREA_STEP = 8;
uint2 areaBins(uint key) {
    return LAYOUT_DRAWN + uint2(0, LAYOUT_AREA_BINS) + (uint2(key, key >> 16) & (LAYOUT_AREA_BINS - 1));
}

// One vote per square, after depth and cutouts. Half of each frame survives to the next.
void countArea(uint2 pixel, uint instance) {
    if (any((pixel & (AREA_STEP - 1)) != 0)) return;
    uint2 bins = areaBins(plantHash(plants[instance]));
    InterlockedAdd(drawn[bins.x], 1);
    InterlockedAdd(drawn[bins.y], 1);
}

// A crown seen through a few gaps can use a coarser cut. Never hide a surface on this evidence.
float cutBudget(Instance p, float distance) {
    if (g.history == 0) return 1;
    uint2 bins = areaBins(p.hash);
    float pixels = min(drawn[bins.x], drawn[bins.y]) * (0.5 * AREA_STEP * AREA_STEP);
    float share = pixels / (g.screen.x * g.screen.y);
    float subject = smoothstep(0.01, 0.08, share);
    float span = p.height / max(g.pixelAngle * distance, 1e-6);
    float exposed = smoothstep(0.003, 0.052, pixels / (span * span));
    float hidden = smoothstep(70, 180, span) * (1 - exposed) * (1 - smoothstep(0.0003, 0.004, share));
    return lerp(1 - 0.49 * hidden, 1.1 * g.ease, subject);
}

Sight sightOf(Instance p) {
    Sight s;
    float3 foot = p.foot;
    float4 world[5];
    s.sun = plantList.view != CAMERA;
    s.centre = s.shrink = s.away = 0;
    s.leafCutout = plantList.view == CAMERA + 1;
    s.first = variants[p.variant].first;
    if (s.sun) {
        SunLevel level = castLevel();
        float4 origin = float4(0, 0, 0, 1);
        float2 low = -1, high = 1;
        if (plantList.part != 0) {
            uint4 part = plantList.part >> uint4(0, 8, 16, 24) & 255;
            low = 2 * float2(part.zw) / part.xy - 1;
            high = low + 2 / float2(part.xy);
        }
        world[0] = level.right - low.x * origin;
        world[1] = high.x * origin - level.right;
        world[2] = level.up - low.y * origin;
        world[3] = high.y * origin - level.up;
        world[4] = origin;
        float tolerance = 2.0 + (p.size >= Size.canopy ? 2.25 : 1.55) * smoothstep(0.006, 0.052, level.texel);
        // An isolated crown casts its own outline. Closed stands merge theirs.
        if (p.size <= Size.canopy && (variants[p.variant].flags & LAYOUT_FLAG_ROCK) == 0)
            tolerance = lerp(1.6, tolerance, smoothstep(0.05, 0.4, nearbyForest(foot.xy).density));
        // A shrub can be right against a lit trunk. Keep the leaf silhouette
        // there instead of projecting square voxel splats onto the bark.
        if (plantList.view <= CAMERA + 2 && p.size == Size.understory && (variants[p.variant].flags & LAYOUT_FLAG_BROADLEAF) != 0) {
            float near = s.leafCutout ? 0.47 : 0.91;
            tolerance = lerp(near, tolerance, smoothstep(5, 17, length(foot)));
            s.leafCutout = length(foot) < 15;
        }
        s.pixels = p.height / (level.texel * tolerance);
        s.reach = level.reach / p.height;
    } else {
        foot = ontoSphere(foot);
        frustumPlanes(world);
        s.leafCutout = (variants[p.variant].flags & LAYOUT_FLAG_BROADLEAF) != 0;
        // Splats are cut down to leaves, which keeps an outline fine over a few pixels but no more.
        float tolerance = p.form == Form.stack ? 0.9 : TOLERANCE[p.size];
        Variant v = variants[p.variant];
        if ((v.flags & LAYOUT_FLAG_ROCK) == 0) {
            // A cell draws leaves finer than itself, which hides its width in all but the nearest trees.
            tolerance = lerp(1.6, 3.0, smoothstep(0.03, 0.14, g.pixelAngle * length(foot)));
            // Snow and needles must not show as chips before pictures stand for them.
            if (v.texel > 0 && g.pictures > 0 && lyingSnow(p.foot) > 0) tolerance = 0.9;
            s.shrink = 1 / float3(v.extent[0], v.extent[0], 0.5 * (v.extent[2] - v.extent[1]));
            s.centre = float3(0, 0, 0.5 * (v.extent[1] + v.extent[2]));
            s.away = normalize((s.centre - toPlant(p, -foot) / p.height) * s.shrink);
        }
        if (p.size >= Size.understory) tolerance = lerp(0.72, tolerance, smoothstep(5, 19, length(foot)));
        s.pixels = cutBudget(p, length(foot)) / (g.pixelAngle * tolerance * g.ease);
        s.reach = FAR;
    }
    [unroll]
    for (int k = 0; k < 5; k++) {
        float3 n = world[k].xyz;
        float3 local = toPlant(p, n);
        s.planes[k] = float4(local * p.height, dot(n, foot) + world[k].w);
        s.lengths[k] = length(n) * p.height;
    }
    s.eye = toPlant(p, -p.foot) / p.height;
    s.mossRange = 0;
    s.damp = 0;
    s.laden = (variants[p.variant].flags & LAYOUT_FLAG_NEEDLES) != 0 ? uint(ceil(255 * boughLoad(p))) : 0;
    s.shed = leafage(p).shed;
    s.own = p.hash;
    s.stone = (variants[p.variant].flags & LAYOUT_FLAG_ROCK) != 0;
    s.relief = s.stone ? stoneRelief(p) : barkRelief(p, variants[p.variant]);
    s.fern = p.variant / VARIANTS == SPECIES_WOOD_FERN;
    s.needles = (variants[p.variant].flags & LAYOUT_FLAG_NEEDLES) != 0;
    s.breadth = max(1, spreadOf(p, variants[p.variant]));
    if (plantList.view <= CAMERA + 1 && (p.form == Form.cliff || p.form == Form.boulder) && p.height > 0.26) {
        float4 sphere = quad(variants[p.variant].sphere);
        float range = MOSS_RANGE / p.height;
        if (distance(s.eye, sphere.xyz) < sphere.w + range) {
            s.damp = uint(round(255 * mossDamp(p)));
            if (s.damp > 20) s.mossRange = range;
        }
    }
    return s;
}

float nearest(Sight s, float sphere[4]) {
    return s.sun ? 1 : max(distance(quad(sphere).xyz, s.eye) - sphere[3], 1e-6);
}

// The distance to judge detail at. The leaves inside a crown and on its far side show only through its gaps,
// and its outline shows most. A limb shows whole, and so does a cluster that spans the crown.
float remoteness(Sight s, Cluster c, float sphere[4]) {
    if ((c.counts & LAYOUT_CLUSTER_WOOD) != 0) return nearest(s, sphere);
    float3 at = (quad(sphere).xyz - s.centre) * s.shrink;
    float depth = dot(at, s.away) + 0.5 * (0.9 * length(s.away) - length(at)) - 1.5 * s.shrink.x * sphere[3];
    return nearest(s, sphere) * (1 + HIDDEN * smoothstep(0, 0.7, depth));
}

// The farthest depth in squares of `HORIZON_CELL` pixels, then of twice as many for each level. The finest level is followed on its
// right by a column of the others. A clear pixel (sky) leaves its square open.
static const uint HORIZON_SIDE = LAYOUT_DEPTH_TILE / LAYOUT_HORIZON_CELL;

uint2 horizonAt(uint level, uint2 cell) {
    uint2 finest = (uint2(g.screen) + LAYOUT_DEPTH_TILE - 1) / LAYOUT_DEPTH_TILE * HORIZON_SIDE;
    return level == 0 ? cell : cell + uint2(finest.x, finest.y - (finest.y >> (level - 1)));
}

// The squares of a level of the horizon that a sphere may reach, and the nearest that it comes. All of them if it reaches the eye.
struct Box {
    uint level;
    uint2 low, high;
    float front;
};

// About how many squares either way a sphere is tested on. More see further into a gap between leaves.
static const uint HORIZON_REACH = 4;

Box boxOf(float3 xyw, float radius) {
    float front = xyw.z - radius;
    float2 low = 0, high = g.screen - 1;
    if (front > LAYOUT_NEAR) {
        // Tangents to the sphere in each view plane. Keep a pixel either side for jitter and point coverage.
        float2 xy = xyw.xy * float2(0.5, -0.5) * g.screen;
        float square = front * (xyw.z + radius);
        float2 centre = 0.5 * g.screen + xy * (xyw.z / square);
        float2 span = 2 + radius / square * sqrt(xy * xy + square / (g.pixelAngle * g.pixelAngle));
        low = clamp(centre - span, 0, g.screen - 1);
        high = clamp(centre + span, 0, g.screen - 1);
    }
    uint2 a = uint2(low) / LAYOUT_HORIZON_CELL, b = uint2(high) / LAYOUT_HORIZON_CELL;
    uint wide = max(b.x - a.x, b.y - a.y) / HORIZON_REACH;
    uint level = wide == 0 ? 0 : min(firstbithigh(wide) + 1, LAYOUT_HORIZON_LEVELS - 1);
    Box box = { level, a >> level, b >> level, max(front, 0) };
    return box;
}

// Whether all that has been drawn in a box lies before it.
bool hidden(Box box) {
    if (box.front == 0 || any(box.high - box.low >= 2 * HORIZON_REACH)) return false;
    uint2 start = horizonAt(box.level, box.low) - box.low;
    for (uint y = box.low.y; y <= box.high.y; y++)
        for (uint x = box.low.x; x <= box.high.x; x++)
            if (depthHorizon[start + uint2(x, y)] * box.front <= LAYOUT_NEAR) return false;
    return true;
}

// A place in clip space as the horizon at hand has it. In the first pass that is the one of the frame before, if there was one.
float3 horizonView(float3 xyw) {
    if (plantList.stage > 0 || g.history == 0) return xyw;
    float4 at = float4(g.right * xyw.x + g.up * xyw.y + g.forward * xyw.z, 1);
    return float3(dot(g.previousViewProj[0], at), dot(g.previousViewProj[1], at), dot(g.previousViewProj[3], at));
}

// One allocation per wave when every lane writes to the same list.
uint reservePairs(uint list, uint count) {
    uint offset = WavePrefixSum(count), total = WaveActiveSum(count), first = 0;
    if (WaveIsFirstLane()) InterlockedAdd(drawn[list], total, first);
    return WaveReadLaneFirst(first) + offset;
}

// The camera retries a hidden plant or cluster once against this frame's depth.
bool putOff(uint list, uint2 pair, uint use, Box box) {
    if (plantList.stage > 0) return true;
    if (any(box.low >= 1024)) return false;
    uint slot = reservePairs(list, 1);
    if (slot >= ROOM[list]) return false;
    uint2 size = box.high - box.low;
    // One too wide to be hidden now is taken for seen.
    if (any(size >= 2 * HORIZON_REACH)) box.front = 0;
    size = min(size, 2 * HORIZON_REACH - 1);
    pairs[FIRST[list] + 2 * slot] = pair;
    pairs[FIRST[list] + 2 * slot + 1] = uint2(box.low.x | box.low.y << 10 | box.level << 20 | size.x << 23 | size.y << 26 | use << 29,
                                              asuint(box.front));
    return true;
}

Box boxPutOff(uint list, uint slot) {
    uint2 word = pairs[FIRST[list] + 2 * slot + 1];
    uint2 low = uint2(bits(word.x, 0, 10), bits(word.x, 10, 10));
    Box box = { bits(word.x, 20, 3), low, low + uint2(bits(word.x, 23, 3), bits(word.x, 26, 3)), asfloat(word.y) };
    return box;
}

// Flags the tiles of the screen that a brick may draw into.
void flagTiles(Box box) {
    uint shift = firstbithigh(HORIZON_SIDE) - box.level;
    for (uint y = box.low.y >> shift; y <= box.high.y >> shift; y++)
        for (uint x = box.low.x >> shift; x <= box.high.x >> shift; x++)
            drawn[LAYOUT_BRICK_TILES + y * LAYOUT_BRICK_TILE_ROW + x] = 1 + plantList.stage;
}

// Whether a sphere meets the frustum, whose opposite planes give its place in clip space.
bool inside(Sight s, float sphere[4], out float3 xyw) {
    float d[5];
    bool visible = true;
    [unroll]
    for (int k = 0; k < 5; k++) {
        d[k] = dot(s.planes[k].xyz, quad(sphere).xyz) + s.planes[k].w;
        visible = visible && d[k] >= -(sphere[3] + 0.05) * s.lengths[k];
    }
    xyw = 0.5 * float3(d[0] - d[1], d[2] - d[3], d[0] + d[1]);
    return visible;
}

float leafRange() {
    return min(13.0, 0.010 / g.pixelAngle);
}

void appendPair(uint list, uint2 pair) {
    static_assert(FIRST[HIDDEN_LIST] + 2 * ROOM[HIDDEN_LIST] == LAYOUT_PAIRS, "the lists fill the buffer the host allocates");
    uint slot;
    if (WaveActiveAllEqual(list)) slot = reservePairs(list, 1);
    else InterlockedAdd(drawn[list], 1, slot);
    if (slot < ROOM[list]) pairs[FIRST[list] + slot] = pair;
}

// Lists a cluster in view. The camera's first pass puts off what the depth of the frame before hides.
bool listSeen(uint list, uint2 pair, Sight s, float sphere[4]) {
    float3 xyw;
    if (!inside(s, sphere, xyw)) return false;
    if (!s.sun) {
        float radius = (sphere[3] + 0.06) * s.lengths[4];
        Box box = boxOf(xyw, radius);
        if (hidden(boxOf(horizonView(xyw), radius)) && putOff(HIDDEN_LIST, pair, list, box)) return false;
        if (list > TRI_LIST && list < LEAF_LIST) flagTiles(box);
    }
    appendPair(list, pair);
    return true;
}

// The triangles that a list entry draws of a cluster.
uint shownFaces(Cluster c) { return triangleCount(c) >> ((c.counts & LAYOUT_CLUSTER_SPRIG) != 0 ? 1 : 0); }

// The triangles or the voxels of a cluster, for the readout.
uint2 contents(Cluster c) { return triangleCount(c) > 0 ? uint2(shownFaces(c), 0) : uint2(0, clusterSize(c)); }

// Whether a cluster of sprays or leaves stands so large on the screen that they open.
bool opens(Sight s, Cluster c) {
    float far = nearest(s, c.bounds) * s.lengths[4];
    if (s.fern) return LEAFLET * s.lengths[4] > LEAFLET_OPENS * g.pixelAngle * g.ease * far;
    if ((c.counts & LAYOUT_CLUSTER_LEAF) == 0 || far > 12) return false;
    float span = asfloat((c.counts >> LAYOUT_CLUSTER_SPAN_SHIFT) << (LAYOUT_CLUSTER_SPAN_SHIFT - 1)) * s.breadth * s.lengths[4];
    return s.needles ? needlePixels(span, far) > OPENS : span > LEAF_OPENS * g.pixelAngle * g.ease * far;
}

// Whether the relief of its bark or stone stands out by enough pixels to be cut into the mesh.
bool diced(Sight s, Cluster c) {
    return s.relief > 0 && (s.stone || (c.counts & LAYOUT_CLUSTER_UV) != 0) && reliefPixels(s.relief, nearest(s, c.bounds) * s.lengths[4]) > DICES;
}

void listCluster(uint instance, Sight s, uint cluster, inout uint2 totals) {
    Cluster c = clusters[s.first + cluster];
    if (c.error[0] * s.pixels > remoteness(s, c, c.fine)) return;
    // Root on the original triangles even when the visible cut is coarser.
    if (s.mossRange > 0 && c.error[0] == 0 && triangleCount(c) > 0 && distance(s.eye, quad(c.bounds).xyz) < s.mossRange + c.bounds[3])
        listSeen(MOSS_LIST, uint2(instance, cluster | (s.damp << 24)), s, c.bounds);
    if (c.error[1] * s.pixels <= remoteness(s, c, c.coarse)) return;

    uint count = clusterSize(c);
    uint faces = triangleCount(c);
    uint list;
    bool tufts = false;
    if (faces > 0) {
        if (c.bounds[2] - c.bounds[3] > s.reach) return;
        bool close = s.leafCutout || !s.sun && nearest(s, c.bounds) * s.lengths[4] < leafRange();
        tufts = close && (c.counts & LAYOUT_CLUSTER_SPRIG) != 0;
        list = (close || !s.sun) && (c.counts & LAYOUT_CLUSTER_LEAF) != 0 ? LEAF_LIST : TRI_LIST;
        if (!s.sun && opens(s, c)) list = OPEN_LIST;
        else if (!s.sun && diced(s, c)) list = DICE_LIST;
    } else {
        if (c.bounds[2] > s.reach) return;
        list = count <= SLOTS[1] ? 1 : count <= SLOTS[2] ? 2 : 3;
    }
    // From afar the twigs of a bare crown stand where its leaves were.
    uint mark = s.laden > 0 ? LADEN : 0;
    if ((c.counts & LAYOUT_CLUSTER_WOOD) == 0 && fallen(s.own, cluster, s.shed)) {
        if (faces > 0) return;
        mark = LADEN;
    }
    float sphere[4] = faces > 0 ? c.bounds : c.fine;
    if (listSeen(list, uint2(instance, cluster | mark), s, sphere)) totals += contents(c);
    if (tufts) listSeen(list, uint2(instance, cluster | mark | TUFTS), s, sphere);
    if (s.laden > 0 && (c.counts & LAYOUT_CLUSTER_SPRIG) != 0) {
        uint4 held = (c.triangles >> uint4(0, 8, 16, 24)) & 255;
        uint4 bears = uint4(held > 255 - s.laden);
        uint mask = bears.x | bears.y << 1 | bears.z << 2 | bears.w << 3;
        uint driftList = tufts ? LEAF_LIST : TRI_LIST;
        if (mask != 0 && listSeen(driftList, uint2(instance, cluster | mask << DRIFTS), s, sphere))
            totals.x += countbits(mask) * DRIFT_FACES;
    }
}

void flushStats(uint2 totals) {
    uint2 sum = WaveActiveSum(totals);
    if (plantList.view == CAMERA && WaveIsFirstLane()) {
        if (sum.x > 0) InterlockedAdd(drawn[TRIANGLE_COUNT], sum.x);
        if (sum.y > 0) InterlockedAdd(drawn[VOXEL_COUNT], sum.y);
    }
}

// Coarse errors are descending. Bracket the cutoff before searching the short visible prefix.
uint candidateCount(Variant v, Sight s) {
    float near = nearest(s, v.sphere);
    uint low = 0;
    uint high = min(1u, v.count);
    while (high < v.count && clusters[v.first + high - 1].error[1] * s.pixels > near) {
        low = high;
        high = min(2 * high, v.count);
    }
    while (low < high) {
        uint mid = (low + high) / 2;
        if (clusters[v.first + mid].error[1] * s.pixels <= near) high = mid;
        else low = mid + 1;
    }
    return low;
}

// Four consecutive lanes hold the children of one square.
float farOfFour(float z, uint step) {
    uint lane = WaveGetLaneIndex();
    z = min(z, WaveReadLaneAt(z, lane ^ step));
    return min(z, WaveReadLaneAt(z, lane ^ (2 * step)));
}

uint2 quadPlace(uint i) { return uint2(i & 1, (i >> 1) & 1); }

groupshared float s_farthest[16];

[shader("compute")]
[numthreads(256, 1, 1)]
void depthHorizons(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    static_assert(HORIZON_SIDE == 16 && LAYOUT_HORIZON_CELL == 4 && LAYOUT_HORIZON_LEVELS == 5, "64 pixel depth tiles");
    uint2 cell = group.xy * 16 + quadPlace(lane) + 2 * quadPlace(lane >> 2) + 4 * quadPlace(lane >> 4) + 8 * quadPlace(lane >> 6);
    float4 depths = 1;
    [unroll] for (uint i = 0; i < 4; i++)
        depths = min(depths, sceneDepth.GatherRed((cell * 4 + 2 * quadPlace(i) + 1) / g.screen));
    float farthest = min(min(depths.x, depths.y), min(depths.z, depths.w));
    depthHorizon[cell] = farthest;
    farthest = farOfFour(farthest, 1);
    if ((lane & 3) == 0) depthHorizon[horizonAt(1, cell >> 1)] = farthest;
    farthest = farOfFour(farthest, 4);
    if ((lane & 15) == 0) {
        depthHorizon[horizonAt(2, cell >> 2)] = farthest;
        s_farthest[lane >> 4] = farthest;
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane >= 16) return;
    farthest = farOfFour(s_farthest[lane], 1);
    if ((lane & 3) == 0) depthHorizon[horizonAt(3, group.xy * 2 + quadPlace(lane >> 2))] = farthest;
    farthest = WaveActiveMin(farthest);
    if (lane == 0) depthHorizon[horizonAt(4, group.xy)] = farthest;
}

[shader("compute")]
[numthreads(CHUNK, 1, 1)]
void plantCull(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint instance = 0;
    bool listed;
    if (plantList.stage > 0) {
        uint index = listSlot(HELD_LIST, group, CHUNK) + lane;
        listed = index < min(drawn[HELD_LIST], ROOM[HELD_LIST]);
        if (listed) listed = !hidden(boxPutOff(HELD_LIST, index));
        if (listed) instance = pairs[FIRST[HELD_LIST] + 2 * index].x;
    } else {
        // Rows of groups keep a long chunk list within the dispatch limit of one axis.
        uint index = group.x + group.y * LAYOUT_CULL_ROW;
        Chunk chunk = (Chunk)0;
        if (index < plantList.count) chunk = chunks[plantList.first + index];
        instance = chunk.first + lane;
        listed = lane < chunk.count;
    }
    Variant v = (Variant)0;
    Sight s = (Sight)0;
    Instance p = (Instance)0;
    bool seen = false;
    if (listed) {
        p = instanceAt(instance);
        if (p.height > 0) {
            v = variants[p.variant];
            s = sightOf(p);
            float3 xyw;
            seen = inside(s, v.sphere, xyw);
            if (seen && !s.sun) {
                float middle = 0.5 * (v.extent[1] + v.extent[2]);
                xyw = project(p.foot + turned(p, float3(0, 0, middle)) * p.height).xyw;
                float radius = (length(float2(v.extent[0], v.extent[2] - middle)) + 0.06) * p.height;
                seen = plantList.stage > 0 || !hidden(boxOf(horizonView(xyw), radius)) || !putOff(HELD_LIST, uint2(instance, 0), 0, boxOf(xyw, radius));
            }
        }
    }

    uint count = WaveActiveCountBits(seen);
    uint start = 0;
    if (count > 0 && WaveIsFirstLane()) InterlockedAdd(drawn[INSTANCE_COUNT], count, start);
    uint slotIndex = WaveReadLaneFirst(start) + WavePrefixCountBits(seen);
    if (seen) instance = placeOnce(slotIndex, instance, p);
    uint2 totals = 0;
    if (seen && pictured(p, v, s)) appendPair(VIEW_LIST, uint2(instance, 0));
    else if (seen) {
        uint candidates = s.mossRange > 0 ? v.count : candidateCount(v, s);
        if (candidates <= WALK) {
            for (uint k = 0; k < candidates; k++) listCluster(instance, s, k, totals);
        } else {
            uint batches = (candidates + WORK - 1) / WORK, slot = reservePairs(CUT_LIST, batches);
            batches = min(batches, ROOM[CUT_LIST] - min(slot, ROOM[CUT_LIST]));
            for (uint batch = 0; batch < batches; batch++) {
                // A deferred cut names its first cluster below its last lane.
                uint k = batch * WORK, lastLane = min(candidates - k, WORK) - 1;
                pairs[FIRST[CUT_LIST] + slot + batch] = uint2(instance, k | (lastLane << 24));
            }
        }
    }
    flushStats(totals);
}

groupshared Sight s_cutSight;
groupshared uint2 s_cutWork;

[shader("compute")]
[numthreads(WORK, 1, 1)]
void plantCut(uint3 group : SV_GroupID, uint thread : SV_GroupThreadID) {
    uint batch = listSlot(CUT_LIST, group, 1);
    if (batch >= min(drawn[CUT_LIST], ROOM[CUT_LIST])) return;
    if (thread == 0) {
        s_cutWork = pairs[FIRST[CUT_LIST] + batch];
        s_cutSight = sightOf(placedAt(s_cutWork.x));
    }
    GroupMemoryBarrierWithGroupSync();

    uint2 totals = 0;
    uint first = s_cutWork.y & 0xFFFFFF, lastLane = s_cutWork.y >> 24;
    if (thread <= lastLane) listCluster(s_cutWork.x, s_cutSight, first + thread, totals);
    flushStats(totals);
}

// Draws what this frame's depth does not hide of the clusters that the first pass put off.
[shader("compute")]
[numthreads(WORK, 1, 1)]
void plantRetry(uint3 group : SV_GroupID, uint thread : SV_GroupThreadID) {
    uint slot = listSlot(HIDDEN_LIST, group, WORK) + thread;
    if (slot >= min(drawn[HIDDEN_LIST], ROOM[HIDDEN_LIST])) return;
    Box box = boxPutOff(HIDDEN_LIST, slot);
    if (hidden(box)) return;
    uint list = pairs[FIRST[HIDDEN_LIST] + 2 * slot + 1].x >> 29;
    if (list > TRI_LIST && list < LEAF_LIST) flagTiles(box);
    uint2 pair = pairs[FIRST[HIDDEN_LIST] + 2 * slot];
    appendPair(list, pair);
    uint snow = bits(pair.y, DRIFTS, 4);
    flushStats(list == MOSS_LIST ? 0 : snow != 0 ? uint2(countbits(snow) * DRIFT_FACES, 0)
                                               : contents(clusters[variants[placedAt(pair.x).variant].first + clusterIn(pair)]));
}

[shader("compute")]
[numthreads(1, 1, 1)]
void plantCount() {
    uint before = 0, added = 0;
    for (uint list = 0; list < LAYOUT_LISTS; list++) {
        uint count = min(drawn[list], ROOM[list]), begin = LAYOUT_LIST_BEGINS + list;
        // The first pass has drawn what it listed.
        if (plantList.stage == 1 && list < HELD_LIST) drawn[begin] = count;
        count -= drawn[begin];
        if (list <= LEAF_LIST) { before += drawn[begin]; added += count; }
        uint groups = count;
        if (list > TRI_LIST && list < LEAF_LIST) groups = (count * SLOTS[list] + 255) / 256;
        if (list == VIEW_LIST) groups = (count + VIEW_BATCH - 1) / VIEW_BATCH;
        if (list == MOSS_LIST) groups = count * MOSS_BATCHES;
        if (list >= HELD_LIST) groups = (count + WORK - 1) / WORK;
        uint base = DISPATCH_BASE + 3 * list;
        drawn[base] = min(groups, ROW);
        drawn[base + 1] = (groups + ROW - 1) / ROW;
        drawn[base + 2] = 1;
    }
    // The next frame looks for what is hidden behind what this one's first pass drew, unless the view has just opened.
    uint2 tiles = (uint2(g.screen) + LAYOUT_DEPTH_TILE - 1) / LAYOUT_DEPTH_TILE;
    drawn[DISPATCH_BASE + 3 * LAYOUT_LISTS] = tiles.x;
    drawn[DISPATCH_BASE + 3 * LAYOUT_LISTS + 1] = tiles.y;
    drawn[DISPATCH_BASE + 3 * LAYOUT_LISTS + 2] = added > before ? 1 : 0;
}

struct Numbered {
    uint triangle : SV_PrimitiveID;
};

struct Splat {
    float4 position : SV_Position;
    float size : SV_PointSize;
};

// What a voxel is drawn as: a solid square, a stem, leaves or upright blades. Leaves that are `thin` are needles, which lie level.
static const uint DRAWS_SOLID = 0, DRAWS_STEM = 1, DRAWS_LEAVES = 2, DRAWS_BLADES = 3;

struct Spray {
    uint draws;
    float share; // Of a wide cell that its leaves or its stem cover.
    uint seed;
    float across; // Leaves or blades.
    float2 turn;  // From pixels to leaves.
    bool thin;
};

// How far the leaves of a cell reach out of it.
static const float LEAF_SPREAD = 1.42;
static const float NEEDLE_LEAN = 0.9; // Radians, either way from level by half of it.

// A square wider than a pixel is no leaf. A turned spray of pointed ones stands in its place, thinning outwards.
// `off` runs from its middle in pixels, of which it is `size` wide.
bool covers(Spray s, float2 off, float size, uint2 pixel) {
    if (s.draws == DRAWS_SOLID) return true;
    // A stem carries on into the cells above and below.
    if (s.draws == DRAWS_STEM) return abs(off.x) <= 0.5 * size * s.share;
    if (s.draws == DRAWS_BLADES) {
        float2 place = 0.5 + off / size;
        float column = floor(place.x * s.across), up = 1 - place.y;
        uint own = hash(s.seed ^ uint(column) * GOLDEN_HASH);
        float tall = 0.4 + 0.6 * unit8(own), lean = 1.1 * (unit8(own >> 8) - 0.5) * up * up;
        float aside = abs(place.x * s.across - column - 0.5 - lean);
        return up <= tall && aside <= 0.5 - 0.42 * up / tall && unit8(own >> 16) <= 1.4 * s.share;
    }
    // Needles are finer than a pixel, so the margin of their shoot is not sharp.
    float margin = s.thin ? 0.75 * framePhase(interleavedNoise(pixel)) : 0;
    float2 grid = float2(dot(off, s.turn), dot(off, float2(-s.turn.y, s.turn.x)));
    if (s.across == 1) return 0.95 - 1.92 * grid.x * grid.x - 2 * abs(grid.y) >= margin && all(abs(off) < 0.5 * size);
    // Those of a spray are too small to show which way they point.
    float2 leaf = clamp(floor(grid + 0.5 * s.across), 0, s.across - 1) - 0.5 * s.across + 0.5;
    uint own = hash(s.seed ^ (uint(leaf.x + 8) << 4 | uint(leaf.y + 8)) * GOLDEN_HASH);
    float2 blade = grid - leaf;
    return unit16(own) < s.share * (1.5 - 3.2 * dot(leaf, leaf) / (s.across * s.across)) && 0.25 - dot(blade, blade) >= 0.25 * margin;
}

// Repacking a different species must not reroll depth ties, shadows or coverage.
uint modelElement(uint cluster, uint element) {
    return cluster << 8 | element;
}

float4 projected(Instance p, uint cluster, float3 at) {
    if (plantList.view != CAMERA) return float4(sunSpace(castLevel(), at), 1);
    float4 pos = project(at);
    pos.z *= 1 + (hash(p.hash ^ cluster * GOLDEN_HASH) & 1023) * 1.2e-7;
    return pos;
}

// A plant's id names its instance, then its cluster above the triangle or voxel within it, which is yet to be added.
uint2 plantId(uint2 pair, Variant v) {
    return surfaceId((v.flags & LAYOUT_FLAG_ROCK) != 0 ? STONE : PLANT, pair.x, pair.y << 8);
}

uint idElement(uint2 id) { return id.y & 255; }
uint idCluster(uint2 id) { return bits(id.y, 8, LAYOUT_CLUSTER_BITS); }

// What opened from that element: a needle, from one, with which of its copies above it, or none.
static const uint OPENED_SHIFT = 8 + LAYOUT_CLUSTER_BITS;
uint idOpened(uint2 id) { return id.y >> OPENED_SHIFT; }

struct ClusterDraw {
    uint2 pair;
    Cluster cluster;
    Instance plant;
    Variant variant;
    uint count, faces;
    uint first; // The triangle that the group begins with.
    uint snow;
    bool laden, tufts;
};

Vertex snowAt(ClusterDraw draw, uint i) {
    uint twig = driftTwig(draw.snow, i / DRIFT_VERTICES);
    return driftCorner(kiteOf(draw.cluster, twig * 4), i % DRIFT_VERTICES);
}

uint3 snowFace(uint i) { return i / DRIFT_FACES * DRIFT_VERTICES + driftFace(i % DRIFT_FACES); }

uint snowId(ClusterDraw draw, uint i) {
    return DRIFT_FIRST + driftTwig(draw.snow, i / DRIFT_FACES) * DRIFT_FACES + i % DRIFT_FACES;
}

// The cluster that a mesh group draws from a list. Sets the output counts.
ClusterDraw listedCluster(uint list, uint3 group) {
    ClusterDraw draw = (ClusterDraw)0;
    uint index = listSlot(list, group, 1);
    if (index < min(drawn[list], ROOM[list])) {
        draw.pair = pairs[FIRST[list] + index];
        draw.laden = (draw.pair.y & LADEN) != 0;
        draw.tufts = (draw.pair.y & TUFTS) != 0;
        draw.snow = bits(draw.pair.y, DRIFTS, 4);
        draw.pair.y = clusterIn(draw.pair);
        draw.plant = placedAt(draw.pair.x);
        draw.variant = variants[draw.plant.variant];
        draw.cluster = clusters[draw.variant.first + draw.pair.y];
        draw.faces = shownFaces(draw.cluster);
        draw.count = (draw.cluster.counts & LAYOUT_CLUSTER_LEAF) != 0 ? 2 * draw.faces : clusterSize(draw.cluster);
        draw.first = draw.tufts ? draw.faces : 0;
        if (draw.snow != 0) {
            draw.faces = DRIFT_FACES * countbits(draw.snow);
            draw.count = DRIFT_VERTICES * countbits(draw.snow);
        }
    }
    SetMeshOutputCounts(draw.count, draw.faces);
    return draw;
}

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void clusterMesh(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID,
                 out vertices Visible vertices[LAYOUT_MESH_VERTICES],
                 out indices uint3 triangles[LAYOUT_MESH_TRIANGLES],
                 out primitives Numbered numbered[LAYOUT_MESH_TRIANGLES]) {
    ClusterDraw draw = listedCluster(TRI_LIST, group);
    Cluster c = draw.cluster;
    if (draw.snow != 0) {
        for (uint i = thread; i < draw.count; i += 32) {
            float3 at = cornerAt(draw.plant, draw.variant, snowAt(draw, i), g.time);
            Visible vertex = { projected(draw.plant, draw.pair.y, at), plantId(draw.pair, draw.variant) };
            vertices[i] = vertex;
        }
        for (uint i = thread; i < draw.faces; i += 32) {
            triangles[i] = snowFace(i);
            numbered[i].triangle = snowId(draw, i);
        }
        return;
    }
    for (uint i = thread; i < draw.count; i += 32) {
        float3 at = cornerAt(draw.plant, draw.variant, cornerOf(c, i), g.time);
        Visible vertex = { projected(draw.plant, draw.pair.y, at), plantId(draw.pair, draw.variant) };
        vertices[i] = vertex;
    }
    for (uint i = thread; i < draw.faces; i += 32) {
        triangles[i] = cornersOf(c, i);
        numbered[i].triangle = i;
    }
}

[shader("fragment")]
uint2 clusterFragment(Visible v, uint triangle : SV_PrimitiveID) : SV_Target {
    return uint2(v.id.x, v.id.y | triangle);
}

static const uint SNOW_BITE = ~0u; // Of a lump of snow on a bough.

struct LeafVertex {
    float4 position : SV_Position;
    nointerpolation uint2 id : ID;
    float3 atlas : TEXCOORD0; // Its place in the cutout and the layer that holds it.
    float fade : TEXCOORD1; // How far its coverage has left the cutout for `merged`.
    nointerpolation float merged : TEXCOORD2; // Full cover on a leaf, more on a laden spray, none on one that thins out.
    nointerpolation uint bite : BITE; // Picks the leaves with a piece missing. A leaf's triangles share it.
};

LeafVertex leafPoint(Instance p, Variant v, Cluster c, uint2 pair, uint i, float merged) {
    bool oak = (v.flags & LAYOUT_FLAG_LOBED) != 0;
    bool needles = (v.flags & LAYOUT_FLAG_NEEDLES) != 0;
    Kite kite = kiteOf(c, i >> 2);
    Vertex leaf = kiteCorner(kite, i & 3);
    float3 at = cornerAt(p, v, leaf, g.time);
    if (!needles) {
        float nod = nodOf(p.hash, pair.y, i, at).x;
        if (nod != 0) at = nodded(at, cornerAt(p, v, kiteCorner(kite, 1), g.time), cornerAt(p, v, kiteCorner(kite, 3), g.time), nod);
    }
    LeafVertex vertex;
    vertex.position = projected(p, pair.y, at);
    // A re-streamed plant can move to a different slab. Keep its shadow samples fixed.
    vertex.id = plantList.view == CAMERA ? plantId(pair, v)
                                         : uint2(p.hash, modelElement(pair.y, 0));
    uint flags = leafFlags(c, i);
    bool worn = (flags & 2) != 0;
    float2 uv = needles ? sprigUV(flags, leaf) : leafUV(leaf.extra, (flags & 1) != 0);
    vertex.atlas = float3(uv, needles ? NEEDLES.layer : leafScan(oak, worn).layer);
    vertex.fade = needles ? smoothstep(0.62, 1, length(at) / leafRange()) : 0;
    vertex.merged = merged;
    vertex.bite = needles ? 0 : hash(p.hash ^ i * GOLDEN_HASH ^ pair.y * 73856093u);
    return vertex;
}

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void leafMesh(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID,
              out vertices LeafVertex vertices[LAYOUT_MESH_VERTICES],
              out indices uint3 triangles[LAYOUT_MESH_TRIANGLES],
              out primitives Numbered numbered[LAYOUT_MESH_TRIANGLES]) {
    ClusterDraw draw = listedCluster(LEAF_LIST, group);
    Cluster c = draw.cluster;
    Instance p = draw.plant;
    Variant v = draw.variant;
    if (draw.snow != 0) {
        for (uint i = thread; i < draw.count; i += 32) {
            Vertex snow = snowAt(draw, i);
            float3 at = cornerAt(p, v, snow, g.time);
            LeafVertex vertex;
            vertex.position = projected(p, draw.pair.y, at);
            vertex.id = plantId(draw.pair, v);
            vertex.atlas = (quad(v.cube).xyz + snow.grid * (v.cube[3] / LAYOUT_CORNER_MAX)) * p.height;
            vertex.fade = lerp(snow.normal.z, 1, smoothstep(0.25, 0.7, length(at) / leafRange()));
            vertex.bite = SNOW_BITE;
            vertex.merged = 0;
            vertices[i] = vertex;
        }
        for (uint j = thread; j < draw.faces; j += 32) {
            triangles[j] = snowFace(j);
            numbered[j].triangle = snowId(draw, j);
        }
        return;
    }
    for (uint own = thread; own < draw.count; own += 32) {
        uint i = 2 * draw.first + own;
        vertices[own] = leafPoint(p, v, c, draw.pair, i, draw.tufts ? 0 : draw.laden ? 3 : 1);
    }
    for (uint i = thread; i < draw.faces; i += 32) {
        triangles[i] = cornersOf(c, i);
        numbered[i].triangle = draw.first + i;
    }
}

static const float LEAF_LEVEL = 5; // The coarsest mip that still tells a leaf from the air beside it.

// Where caterpillars have fed on one leaf in five, in from its margin.
bool bitten(float2 atlas, uint bite) {
    float3 own = unpackSeed(bite);
    if (bite == 0 || own.x > 0.42) return false;
    // One leaf in five has holes instead.
    bool hole = own.x > 0.22;
    float2 off = atlas - float2(hole ? 0.28 + 0.44 * own.y : own.y < 0.5 ? 0.12 : 0.88, 0.25 + 0.6 * own.z);
    if (hole) off.y *= 0.6;
    float reach = (hole ? 0.03 + 0.25 * (own.x - 0.22) : 0.10 + 0.9 * own.x) + 0.18 * (hole ? 0.05 : 0.14) * sin(9 * atan2(off.y, off.x) + 40 * own.z);
    return dot(off, off) < reach * reach;
}

// Snow on a bough ends in rags where its sides fall away, for needles stand through it there.
bool torn(LeafVertex v) {
    float rag = grain(v.atlas, 0.4, 0).x - GRAIN.x + 0.9 * (grain(v.atlas, 0.08, 0).y - GRAIN.y);
    return v.fade < 0.45 + 2 * rag;
}

// Beyond its scan, a sprig is a twig with a rank of short shoots to either side, thin at the margin.
float sprigCover(float2 uv) {
    float across = 2 * abs(frac(4 * uv.x) - 0.5);
    float margin = across / max(min(uv.y / 0.36, (1 - uv.y) / 0.64), 0.02);
    float along = 6.5 * uv.y - 2.2 * across;
    float shoots = smoothstep(0.42, 0.18, abs(frac(along) - 0.5));
    shoots = lerp(shoots, 0.8, saturate(2 * fwidth(along) - 0.4));
    return max(smoothstep(0.26, 0.10, across), shoots * (1 - 0.5 * margin * margin));
}

// A kite's corners lie beside its scan, where the texture repeats.
float onScan(float u) { return abs(u - 0.5) < 0.5 ? 1 : 0; }

[shader("fragment")]
uint2 leafFragment(LeafVertex v, uint triangle : SV_PrimitiveID) : SV_Target {
    // Blurred to its mean cover, the scan of a small leaf would dither it to a veil. Keep its outline.
    float level = min(matSurface.CalculateLevelOfDetailUnclamped(v.atlas.xy), LEAF_LEVEL);
    // No two margins wave alike.
    if (v.bite != 0 && v.bite != SNOW_BITE) v.atlas.x += 0.045 * sin(11 * v.atlas.y + 6.3 * unit8(v.bite)) * (2 * v.atlas.x - 1);
    float alpha = matSurface.SampleLevel(v.atlas, level).y * onScan(v.atlas.x) > 0.5 ? 1 : 0;
    if (v.bite == SNOW_BITE ? torn(v) : bitten(v.atlas.xy, v.bite)) discard;
    if (v.bite == SNOW_BITE) return uint2(v.id.x, v.id.y | triangle);
    float coverage = lerp(alpha, saturate(v.merged * (v.fade > 0 ? sprigCover(v.atlas.xy) : 1)), v.fade);
    if (1 - coverage > framePhase(interleavedNoise(v.position.xy))) discard;
    return uint2(v.id.x, v.id.y | triangle);
}

[shader("fragment")]
void leafShadow(LeafVertex v) {
    float cover = matSurface.Sample(v.atlas).y * onScan(v.atlas.x);
    if (v.bite == SNOW_BITE ? torn(v) : cover < 0.5) discard;
}

float brickWidth(Instance p, Cluster c) {
    float3 centre = p.foot + turned(p, quad(c.fine).xyz) * p.height;
    float pixel = plantList.view != CAMERA
        ? castLevel().texel
        : g.pixelAngle * max(dot(centre, g.forward), LAYOUT_NEAR);
    return c.bounds[3] * p.height / pixel;
}

static const float COVER_STEPS = (1 << LAYOUT_VOXEL_COVER_BITS) - 1;

struct Speck {
    float3 grid, normal;
    uint cover; // In `COVER_STEPS` of the brick's cell.
    float bark, shoot, light;
    float extra; // Sway on a plant, hold of snow on a rock.
};

Speck unpackVoxel(Voxel voxel) {
    Speck speck;
    uint centre = LAYOUT_VOXEL_CENTRE_BITS;
    speck.grid = float3(bits(voxel.place, 0, centre), bits(voxel.place, centre, centre),
                        bits(voxel.place, 2 * centre, centre));
    speck.cover = bits(voxel.place, LAYOUT_VOXEL_COVER_SHIFT, LAYOUT_VOXEL_COVER_BITS);
    speck.normal = octahedral(voxel.shade, LAYOUT_VOXEL_NORMAL_BITS)
                 * share(voxel.place, LAYOUT_VOXEL_LENGTH_SHIFT, LAYOUT_VOXEL_LENGTH_BITS);
    speck.bark = share(voxel.shade, LAYOUT_VOXEL_BARK_SHIFT, LAYOUT_VOXEL_SHARE_BITS);
    speck.shoot = share(voxel.shade, LAYOUT_VOXEL_SHOOT_SHIFT, LAYOUT_VOXEL_SHARE_BITS);
    speck.light = share(voxel.shade, LAYOUT_VOXEL_LIGHT_SHIFT, LAYOUT_VOXEL_LIGHT_BITS);
    speck.extra = share(voxel.shade, LAYOUT_VOXEL_SWAY_SHIFT, LAYOUT_VOXEL_SWAY_BITS);
    return speck;
}

// A conifer's cell of wood is all bark. Any other keeps the share of snow in it and the load at which that falls.
static const float BOLE = 1 - 0.5 / ((1 << LAYOUT_VOXEL_SHARE_BITS) - 1);

// The part of that snow which still lies under a load.
float heldShare(float turn, float load) {
    return load > 0 ? smoothstep(turn - 0.12, turn + 0.12, load) : 0;
}

float heldSnow(Speck speck, float load) {
    return heldShare(speck.bark / (1 - 1.0 / ((1 << LAYOUT_VOXEL_SHARE_BITS) - 1)), load);
}

// A voxel's place in the space of the model.
float3 latticeAt(Cluster c, Speck speck) { return quad(c.bounds).xyz + speck.grid * (c.bounds[3] / (1 << LAYOUT_VOXEL_STEP_BITS)); }

float3 voxelAt(Instance p, Variant v, Cluster c, Speck speck) { return placed(p, v, latticeAt(c, speck), speck.extra, g.time); }

// A brick of voxels as its view draws it.
struct Brick {
    uint2 pair;
    Instance plant;
    Variant variant;
    Cluster cluster;
    float width; // Of a cell, in pixels.
    float area, closed, stem, woody, load;
    uint phase;
    bool leafy, cut, blades, needles, laden, bare;
};

static const float KEPT = 2; // Points drawn of a wide cell's leaves, against their mean cover.
static const float TWIGGED = 0.22; // How deep the twigs of a bare crown are to a ray, against its leaves.

Brick brickAt(uint2 pair) {
    Brick b;
    b.laden = (pair.y & LADEN) != 0;
    pair.y = clusterIn(pair);
    b.pair = pair;
    Instance p = b.plant = placedAt(pair.x);
    Variant v = b.variant = variants[p.variant];
    Cluster c = b.cluster = clusters[v.first + pair.y];
    b.width = brickWidth(p, c);
    b.leafy = plantList.view == CAMERA && (v.flags & LAYOUT_FLAG_ROCK) == 0;
    b.cut = b.leafy && b.width > 1.6;
    b.blades = (v.flags & (LAYOUT_FLAG_BROADLEAF | LAYOUT_FLAG_NEEDLES)) == 0 && p.form != Form.flowers; // Grass and reeds.
    b.needles = (v.flags & LAYOUT_FLAG_NEEDLES) != 0;
    // Some conifers are dense and some let the sky through.
    float thinned = b.leafy && b.needles ? 0.80 + 0.36 * unit8(p.hash >> 17) : 1;
    // Drop some of the sparse cells outright. Each of the others stands for one leaf.
    b.area = (b.cut ? KEPT : min(b.width * b.width, 1.0)) / COVER_STEPS * thinned;
    b.load = b.laden && b.needles ? boughLoad(p) : 0;
    b.bare = b.laden && !b.needles;
    b.laden = b.laden && b.needles;
    b.woody = b.needles ? BOLE : 0.5;
    // The leaves within a crown close up into one mass, and only its rim is lace. They hide most of a conifer's stem.
    float3 from = (quad(c.fine).xyz - float3(0, 0, 0.5 * (v.extent[1] + v.extent[2]))) / float3(v.extent[0], v.extent[0], 0.5 * (v.extent[2] - v.extent[1]));
    b.closed = b.cut && (v.flags & LAYOUT_FLAG_BROADLEAF) != 0 && p.size <= Size.canopy ? 1 + 0.5 * smoothstep(0.95, 0.55, length(from)) : 1;
    b.stem = b.leafy && !b.blades && from.z < 0.1 ? 8 : b.cut && (b.blades || !b.needles) ? 3 : 1;
    // Sample the coverage of cells far below a pixel over the eight projection offsets. A larger one comes
    // and goes whole, or it would blend to a veil. Cached sun maps keep theirs until the next refresh.
    b.phase = plantList.view != CAMERA || b.leafy && b.width > 0.6 ? 0 : uint(g.jitterIndex) * 0xA0000000u;
    return b;
}

bool drawsVoxel(Brick b, uint i) {
    Speck speck = unpackVoxel(voxels[b.cluster.first + i]);
    uint seed = b.plant.hash ^ modelElement(b.pair.y, i) * GOLDEN_HASH;
    float roll = (hash(seed) + b.phase) / 4294967296.0;
    // A limb or a blade thinner than its cells must not fall to pieces.
    float whole = b.blades || speck.bark > b.woody ? b.stem : b.closed;
    if (b.needles) whole *= 1 - speck.shoot * (1 - heldSnow(speck, b.load));
    float cover = b.bare ? COVER_STEPS * (1 - pow(1 - 0.98 * speck.cover / COVER_STEPS, TWIGGED)) : speck.cover;
    return roll < cover * b.area * whole;
}

Splat splatOf(Brick b, uint i, out Spray spray) {
    Instance p = b.plant;
    Speck speck = unpackVoxel(voxels[b.cluster.first + i]);
    float3 at = voxelAt(p, b.variant, b.cluster, speck);
    float cover = speck.cover / COVER_STEPS, width = b.width;
    bool wood = b.blades || speck.bark > b.woody;
    // Off their lattice, or its rows would show.
    if (b.cut && !wood && !b.laden) at += (unpackSeed(hash(b.pair.y << 8 ^ i ^ p.hash)) - 0.5) * (0.7 * b.cluster.bounds[3] * p.height);
    Splat splat = { projected(p, b.pair.y, at), max(width, 1.0) };
    spray = (Spray)0;
    if (!b.cut) return splat;
    // Not from the whole id, whose slab depends on the order in which tiles arrive.
    spray.seed = hash((b.pair.y << 8 | i) * 73856093u ^ (p.hash & 0x3FFFFFF));
    if (b.blades && speck.bark <= 0.5) {
        spray.across = clamp(floor(width / 1.2 + 0.5), 1, 9);
        spray.draws = DRAWS_BLADES;
        spray.share = max(cover, 0.45);
    } else if (wood) {
        spray.draws = DRAWS_STEM;
        spray.share = max(cover, 1.1 / width);
    } else {
        // Too small to show a spray, a cell of needles is one that shrinks to what it covers.
        bool single = cover < 1 / KEPT && width < 3.5 || b.needles && width < 2.5;
        spray.draws = DRAWS_LEAVES;
        spray.thin = b.needles;
        spray.across = single ? 1 : clamp(floor(width + 0.5), 1, 14);
        spray.share = saturate(b.closed * max(cover, 1 / KEPT));
        splat.size *= LEAF_SPREAD * (single ? sqrt(spray.share) : 1);
        spray.share *= b.needles ? 1.35 : 1;
        float lean = b.needles ? NEEDLE_LEAN : PI, angle = unit8(spray.seed) - 0.5;
        if (single) angle += unit8(hash(spray.seed) >> 16) - 0.5;
        spray.turn = unitVector(angle * lean) * (LEAF_SPREAD * spray.across / splat.size);
    }
    return splat;
}

// The voxels of a list that a lane tests: the slot of their brick, the first and the step to the next.
bool batchOf<let lanes : uint>(uint thread, uint3 group, out uint slot, out uint base, out uint stride) {
    uint list = plantList.list;
    uint bricks = LAYOUT_BRICK_VOXELS / SLOTS[list];
    stride = lanes / bricks;
    slot = listSlot(list, group, bricks) + thread / stride;
    base = thread % stride;
    bool full = slot < min(drawn[list], ROOM[list]);
    slot = FIRST[list] + (full ? slot : 0);
    return full;
}

[shader("mesh")]
[outputtopology("point")]
[numthreads(32, 1, 1)]
void brickMesh(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID,
               out vertices Splat vertices[LAYOUT_BRICK_VOXELS],
               out indices uint points[LAYOUT_BRICK_VOXELS]) {
    uint slot, base, stride, mask = 0;
    bool full = batchOf<32>(thread, group, slot, base, stride);
    Brick b = brickAt(pairs[slot]);
    uint count = full ? clusterSize(b.cluster) : 0;
    // Each lane tests eight voxels, then the wave reserves only the surviving points.
    [unroll]
    for (uint j = 0; j < 8; j++)
        if (base + j * stride < count && drawsVoxel(b, base + j * stride)) mask |= 1u << j;
    uint next = WavePrefixSum(countbits(mask));
    uint total = WaveActiveSum(countbits(mask));
    SetMeshOutputCounts(total, total);
    for (; mask != 0; mask &= mask - 1) {
        Spray spray;
        vertices[next] = splatOf(b, base + firstbitlow(mask) * stride, spray);
        points[next] = next;
        next++;
    }
}

// The camera's voxels are a pixel or a few wide, for which the rasterizer spends more on each than on its pixels. A compute
// pass draws them instead: each pixel holds the bits of the nearest depth above the name of its voxel, or none for the terrain.
[[vk::binding(BIND_SPLATS, 0)]]
[[vk::image_format("r64ui")]]
RWTexture2D<uint64_t> splats;

// A name counts from one: a voxel of a slot of the lists, for stone, a plant or a far one.
static const uint SPLAT_STONE = 0, SPLAT_PLANT = 1, SPLAT_FAR = 2, SPLAT_KINDS = 3;

[shader("compute")]
[numthreads(16, 16, 1)]
void clearSplats(uint3 id : SV_DispatchThreadID, uint3 group : SV_GroupID) {
    static const uint BLOCK = LAYOUT_DEPTH_TILE / 16;
    // The second cut has finished reading the counts, and classification has yet to add this frame.
    if (plantList.stage > 0) {
        uint2 grid = (uint2(g.screen) + LAYOUT_DEPTH_TILE - 1) / LAYOUT_DEPTH_TILE * 16;
        for (uint i = id.y * grid.x + id.x; i < 2 * LAYOUT_AREA_BINS; i += grid.x * grid.y)
            drawn[LAYOUT_DRAWN + i] >>= 1;
    }
    if (drawn[LAYOUT_BRICK_TILES + group.y * LAYOUT_BRICK_TILE_ROW + group.x] != 1 + plantList.stage) return;
    [unroll]
    for (uint i = 0; i < BLOCK * BLOCK; ++i) {
        uint2 p = group.xy * LAYOUT_DEPTH_TILE + (id.xy & 15) + 16 * uint2(i % BLOCK, i / BLOCK);
        if (any(p >= uint2(g.screen))) continue;
        splats[p] = uint64_t(asuint(sceneDepth.Load(int3(p, 0)))) << 32;
    }
}

// Metres from which a tree is a `FAR_POINT`.
float farTree() { return max(64, 0.055 / g.pixelAngle); }

static const uint SPLAT_LANES = 64;
groupshared uint s_kept[LAYOUT_BRICK_VOXELS];

[shader("compute")]
[numthreads(SPLAT_LANES, 1, 1)]
void splatBricks(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID) {
    static_assert(FIRST[3] + ROOM[3] - FIRST[1] < 0xFFFFFFFFu / (SPLAT_KINDS * LAYOUT_BRICK_VOXELS), "a name fits 32 bits");
    uint slot, base, stride, mask = 0;
    bool full = batchOf<SPLAT_LANES>(thread, group, slot, base, stride);
    Brick b = brickAt(pairs[slot]);
    uint count = full ? clusterSize(b.cluster) : 0;
    [unroll]
    for (uint j = 0; j < LAYOUT_BRICK_VOXELS / SPLAT_LANES; j++)
        if (base + j * stride < count && drawsVoxel(b, base + j * stride)) mask |= 1u << j;
    // A brick occupies consecutive lanes. Compact its voxels within each wave.
    uint span = min(stride, WaveGetLaneCount()), lane = WaveGetLaneIndex() & ~(span - 1);
    uint n = countbits(mask), rank = WavePrefixSum(n);
    uint start = WaveReadLaneAt(rank, lane);
    uint kept = WaveReadLaneAt(rank + n, lane + span - 1) - start;
    uint first = (thread & ~(span - 1)) * (LAYOUT_BRICK_VOXELS / SPLAT_LANES);
    uint next = rank - start;
    for (; mask != 0; mask &= mask - 1) s_kept[first + next++] = base + firstbitlow(mask) * stride;
    GroupMemoryBarrierWithGroupSync();
    for (uint k = base % span; k < kept; k += span) {
        uint i = s_kept[first + k];
        Spray spray;
        Splat splat = splatOf(b, i, spray);
        float w = splat.position.w;
        if (w <= LAYOUT_NEAR) continue;
        float2 centre = (splat.position.xy / w * float2(0.5, -0.5) + 0.5) * g.screen;
        uint kind = !b.leafy ? SPLAT_STONE : w > farTree() ? SPLAT_FAR : SPLAT_PLANT;
        uint name = ((slot - FIRST[1]) * SPLAT_KINDS + kind) * LAYOUT_BRICK_VOXELS + i + 1;
        uint64_t held = uint64_t(asuint(splat.position.z / w)) << 32 | name;
        int2 low = max(int2(ceil(centre - 0.5 * splat.size - 0.5)), 0);
        int2 high = min(int2(ceil(centre + 0.5 * splat.size - 0.5)), int2(g.screen));
        int2 p = low;
        while (p.y < high.y && low.x < high.x) {
            if (splats[p] < held && covers(spray, p + 0.5 - centre, splat.size, p)) InterlockedMax(splats[p], held);
            if (++p.x == high.x) p = int2(low.x, p.y + 1);
        }
    }
}

[shader("vertex")]
float4 splatVertex(uint vertex : SV_VertexID, uint tile : SV_InstanceID) : SV_Position {
    uint columns = (uint(g.screen.x) + LAYOUT_DEPTH_TILE - 1) / LAYOUT_DEPTH_TILE;
    uint2 at = uint2(tile % columns, tile / columns);
    if (drawn[LAYOUT_BRICK_TILES + at.y * LAYOUT_BRICK_TILE_ROW + at.x] != 1 + plantList.stage) return 0;
    uint corner = vertex < 3 ? vertex : vertex - 2; // 0 1 2, 1 2 3
    float2 pixel = (at + uint2(corner & 1, corner >> 1)) * LAYOUT_DEPTH_TILE;
    return float4(pixel / g.screen * float2(2, -2) + float2(-1, 1), 0, 1);
}

[shader("fragment")]
uint2 splatFragment(float4 position : SV_Position, out float depth : SV_Depth) : SV_Target {
    uint64_t held = splats[uint2(position.xy)];
    uint name = uint(held);
    if (name == 0) discard;
    depth = asfloat(uint(held >> 32));
    name--;
    uint slot = name / LAYOUT_BRICK_VOXELS, kind = slot % SPLAT_KINDS;
    uint2 pair = pairs[FIRST[1] + slot / SPLAT_KINDS];
    return surfaceId(kind == SPLAT_STONE ? STONE : PLANT, pair.x | (kind == SPLAT_FAR ? FAR_POINT : 0),
                     (pair.y & ~LADEN) << 8 | name % LAYOUT_BRICK_VOXELS);
}
