implementing orogen;

[[vk::binding(BIND_HEIGHTS, 0)]] Texture2DArray<int2> heights;
[[vk::binding(BIND_TILES, 0)]] StructuredBuffer<TileInstance> tiles;
[[vk::binding(BIND_DIRECTORY, 0)]] StructuredBuffer<Listing> directory;
[[vk::binding(BIND_FLOWS, 0)]] Texture2DArray<float4> flows;

static const int PATCH = 64;
static const int MESHLET = 8;
static const int THREADS = 32;
// Height texels hold the ground and the level of inland water in millimetres. DRY marks none, and leaves what lies below zero to the sea.
static const int DRY = int(0x80000000);
static const float MM = 1e-3;
static const int DRAINED = LAYOUT_DRAINED;
static const int TILE_BITS = LAYOUT_TILE_BITS;
static const float FINE_CELL = LAYOUT_FINE_CELL;
static const float SHARPER = LAYOUT_SHARPER;
static const float GRAZING = LAYOUT_GRAZING;

// Where the texel of a terrain layer with so many rows lies in an image that stacks them.
uint3 stacked(uint2 texel, uint layer, uint rows) {
    return uint3(texel.x, texel.y + layer % LAYOUT_STACK * rows, layer / LAYOUT_STACK);
}

int2 heightTexel(int2 texel, int layer) {
    return heights.Load(int4(stacked(texel, layer, S), 0));
}

int levelOf(int water) { return water == DRY ? 0 : water; }
// The ground or the water over it.
int surfaceOf(int2 texel) { return max(texel.x, levelOf(texel.y)); }

// `place` packs the level above the quarter of the tile that this instance draws.
int tileLevel(TileInstance t) { return (t.place & (LAYOUT_TILE_OCEAN - 1)) >> LAYOUT_TILE_QUARTER_BITS; }
int parentLayer(TileInstance t) { return t.place >> LAYOUT_TILE_PARENT_SHIFT; }
bool openOcean(TileInstance t) { return (t.place & LAYOUT_TILE_OCEAN) != 0; }
bool openOcean(uint2 id) { return surfaceKind(id) == TERRAIN && id.y == LAYOUT_TILE_OCEAN; }

uint layerOf(int level, int2 tile) {
    const int side = LAYOUT_DIRECTORY_SIDE;
    int2 cell = tile & (side - 1);
    Listing listing = directory[(level * side + cell.y) * side + cell.x];
    uint key = (tile.x & 0xFFFF) | ((tile.y & 0xFFFF) << 16);
    return listing.key == key ? listing.layer : ~0u;
}

float3 tileUV(float2 lattice, int layer) {
    // No sample may reach the tile above or below.
    float row = clamp(lattice.y + HALO + 0.5, 0.5, S - 0.5) + uint(layer) % LAYOUT_STACK * S;
    return float3((lattice.x + HALO + 0.5) / S, row / (S * LAYOUT_STACK), uint(layer) / LAYOUT_STACK);
}

// Keep global cell coordinates integral until the tile has been selected.
int2 worldCell(int2 start, float2 offset) {
    return clamp(start + int2(floor(offset)), 0, (1 << (LAYOUT_MAX_LEVEL + TILE_BITS)) - 1);
}

// Metres of the sheet to a cell. Tiles that meet agree on it, while the scale of the globe differs between them.
float sheetCell(TileInstance t) { return ldexp(FINE_CELL, LAYOUT_MAX_LEVEL - tileLevel(t)); }

int2 quarterCorner(TileInstance t) { return (int2(t.place, t.place >> 1) & 1) * (N / 2); }

// Where a lattice point lies on the eye's map.
float2 placeOf(TileInstance t, float2 lattice) {
    float2 z = (lattice - quarterCorner(t)) / (N / 4) - 1, at = t.terms[5];
    [unroll] for (int k = 4; k >= 0; k--) at = cmul(at, z) + t.terms[k];
    return at;
}

float2 over(float2 a, float2 b) { return cmul(a, b * float2(1, -1)) / dot(b, b); }

// Sheet metres and the eye's series agree to centimetres this far out.
static const float SERIES_REACH = 100000;

// The lattice point under a place, by Newton's steps. Far ground also pins `sheetOf` to it.
float2 latticeOf(TileInstance t, float2 xy) {
    float2 z = over(xy - t.terms[0], t.terms[1]), slope = 0;
    [unroll] for (int step = 0; step < 2; step++) {
        float2 at = t.terms[5];
        slope = 0;
        [unroll] for (int k = 4; k >= 0; k--) {
            slope = cmul(slope, z) + at;
            at = cmul(at, z) + t.terms[k];
        }
        z -= over(at - xy, slope);
    }
    float2 lattice = (z + 1) * (N / 4) + quarterCorner(t);
    if (dot(xy, xy) > SERIES_REACH * SERIES_REACH) {
        s_pivot = xy;
        s_pivotSheet = (t.tile * float(N) + lattice) * sheetCell(t) - g.rootUv * ROOT;
        s_pivotTurn = over(float2(sheetCell(t) * (N / 4), 0), slope);
    }
    return lattice;
}

// The way of the lattice's first axis on the eye's map there.
float2 latticeTurn(TileInstance t) { return normalize(any(s_pivotTurn != 0) ? s_pivotTurn * float2(1, -1) : t.terms[1]); }

float morphAt(float dist, TileInstance t) {
    if (tileLevel(t) == 0) return 0;
    return saturate((dist / (g.terrainRange * N * sheetCell(t)) - g.morphStart) * g.morphScale);
}

float distanceTo(float2 xy, float z) { return length(ontoSphere(float3(xy, z))); }

struct Patch {
    uint instance;
    int2 corner;
    uint meshlets[64];
};

groupshared Patch s_patch;

int2 meshletOrigin(int2 corner, uint meshlet) {
    return corner + int2(meshlet & 7, meshlet >> 3) * MESHLET;
}

// The low (negated) and high vertices of each meshlet, before and after morphing.
[[vk::binding(BIND_MESH_HEIGHTS, 0)]]
[[vk::image_format("rg32f")]]
RWTexture2DArray<float2> meshHeights;

// The span of the parent's meshlet over one of these.
float2 coarseSpan(TileInstance t, int2 origin) {
    return meshHeights[int3((origin / 2 + (t.tile & 1) * (N / 2)) / MESHLET, parentLayer(t))];
}

float2 meshSpan(TileInstance t, int2 origin, bool merged) {
    if (openOcean(t)) return t.z + float2(-1, 1) * max(t.cell, 5 * seaHeight());
    float2 span = meshHeights[int3(origin / MESHLET, t.layer)];
    if (tileLevel(t) > 0) {
        float2 coarse = coarseSpan(t, origin);
        span = merged ? coarse : max(span, coarse);
    }
    float margin = t.cell;
    if (span.x == 0 && g.eye.z < 240) margin = max(margin, 5 * seaHeight());
    if (tileLevel(t) >= RUNNEL_LEVEL) margin = max(margin, 1);
    return t.z + span * float2(-1, 1) + float2(-margin, margin);
}

// The disc of ground that holds a meshlet: its middle and its radius, with room for how the scale varies over it, and for vertices that have moved.
float3 meshletDisc(TileInstance t, int2 origin, int stride) {
    return float3(placeOf(t, origin + 0.5 * (MESHLET * stride)), 0.85 * MESHLET * stride * t.cell);
}

bool meshletVisible(float3 disc, float2 span, float4 planes[5]) {
    float half = 0.5 * (span.y - span.x) + disc.z * disc.z / (2 * PLANET);
    float3 middle = ontoSphere(float3(disc.xy, 0.5 * (span.x + span.y))), up = upright(float3(0, 0, 1), -disc.xy);
    bool seen = true;
    [unroll]
    for (int k = 0; k < 5; k++) {
        float3 n = planes[k].xyz;
        float rise = dot(n, up);
        seen = seen && dot(n, middle) + planes[k].w + disc.z * sqrt(max(dot(n, n) - rise * rise, 0)) + half * abs(rise) >= 0;
    }
    return seen;
}

// Ground hides behind ground: each texel holds the steepest rise from the eye to the terrain in one direction, as far as its ring.
[[vk::binding(BIND_SKYLINE, 0)]]
[[vk::image_format("r32f")]]
RWTexture2D<float> skyline;

static const uint SKYLINE_WAYS = LAYOUT_SKYLINE_WAYS, SKYLINE_RINGS = LAYOUT_SKYLINE_RINGS;
static const float OCTAVE_RINGS = 8; // Rings to each doubling of the distance.
// Metres to the first of them. The last then always lies past the horizon.
float firstRing() { return max(8, g.eye.z / 512); }
static const uint RING_STEPS = 4;
groupshared float s_rise[SKYLINE_RINGS / 32];

// The height of the lowest corner of the cell that holds a point.
float lowestCorner(int2 cell, float2 fraction, int level) {
    level = max(level, 0);
    Raster r = rasterOfCell(cell, fraction, level);
    int4 z;
    [unroll] for (int c = 0; c < 4; c++) z[c] = surfaceOf(heightTexel(int2(r.lattice) + HALO + int2(c & 1, c >> 1), r.layer));
    return min(min(z.x, z.y), min(z.z, z.w)) * MM;
}

int drawnLevel(float dist) { return clamp(int(ceil(log2(g.terrainRange * ROOT / max(2 * dist, 1)))), 0, LAYOUT_MAX_LEVEL); }

static const int WIDEST = 24; // Ways to either side of a meshlet that is worth a test.

// Whether a direction is in view, with room for the width of a meshlet.
bool facingWay(float2 way) {
    float2 ahead = normalize(g.forward.xy + 1e-6);
    float narrow = 1;
    [unroll]
    for (int c = 0; c < 4; c++) {
        float3 corner = g.forward + ((c & 1) != 0 ? g.right : -g.right) + ((c & 2) != 0 ? g.up : -g.up);
        narrow = min(narrow, dot(normalize(corner.xy), ahead));
    }
    return narrow <= 0 || acos(min(dot(way, ahead), 1)) < acos(narrow) + 2 * WIDEST * (2 * PI / SKYLINE_WAYS);
}

[shader("compute")]
[numthreads(SKYLINE_RINGS, 1, 1)]
void terrainSkyline(uint3 group : SV_GroupID, uint ring : SV_GroupIndex) {
    float2 way = unitVector(group.x * (2 * PI / SKYLINE_WAYS));
    float rise = -FAR;
    for (uint k = 0; k < RING_STEPS && facingWay(way); k++) {
        float dist = firstRing() * exp2((ring + (k + 0.5) / RING_STEPS) / OCTAVE_RINGS);
        float2 at = way * dist;
        float low = LAYOUT_LOWEST_GROUND;
        // Past the reach of the eye's series the globe itself still hides what lies behind it.
        if (dist < 3 * SERIES_REACH) {
            float2 place = g.rootUv * ROOT + sheetOf(at);
            if (any(place < 0) || any(place > ROOT)) break;
            float2 fraction;
            int2 cell = cameraCell(at, fraction);
            // The level that is drawn here, and the next one that it morphs into.
            int level = drawnLevel(distanceTo(at, lowestCorner(cell, fraction, drawnLevel(dist) - 1) - g.eye.z));
            low = min(lowestCorner(cell, fraction, level), lowestCorner(cell, fraction, level - 1));
        }
        float3 p = ontoSphere(float3(at, low - g.eye.z));
        rise = max(rise, p.z / length(p.xy) - g.pixelAngle);
    }
    uint lane = WaveGetLaneIndex(), width = WaveGetLaneCount(), wave = ring / width;
    for (uint step = 1; step < width; step *= 2)
        rise = max(rise, WaveReadLaneAt(rise, max(lane, step) - step));
    if (lane == width - 1) s_rise[wave] = rise;
    GroupMemoryBarrierWithGroupSync();
    for (uint i = 0; i < wave; i++) rise = max(rise, s_rise[i]);
    skyline[uint2(group.x, ring)] = rise;
}

// Whether nearer ground hides all of a meshlet.
bool behindGround(float3 disc, float top) {
    float dist = length(disc.xy), nearest = dist - disc.z;
    int ring = min(int(floor(OCTAVE_RINGS * log2(nearest / firstRing()))), int(SKYLINE_RINGS)) - 1;
    if (nearest <= firstRing() || ring < 0) return false;
    // The middle is rounded, and ground between two ways needs both.
    int span = int(ceil(asin(saturate(disc.z / dist)) * (SKYLINE_WAYS / (2 * PI)))) + 2;
    if (span > WIDEST) return false;
    float2 ahead = disc.xy / dist;
    float3 near = ontoSphere(float3(ahead * nearest, top)), far = ontoSphere(float3(ahead * (dist + disc.z), top));
    float rise = max(near.z / length(near.xy), far.z / length(far.xy));
    int way = int(round(atan2(disc.y, disc.x) * (SKYLINE_WAYS / (2 * PI))));
    for (int i = -span; i <= span; i++)
        if (skyline[uint2((way + i) & (SKYLINE_WAYS - 1), ring)] <= rise) return false;
    return true;
}

// Whether all vertices of a disc of four meshlets have reached the parent's grid.
bool fullyMorphed(TileInstance t, int2 block, float3 disc) {
    if (tileLevel(t) == 0) return false;
    float2 span = openOcean(t) ? 0 : coarseSpan(t, block);
    float middle = length(ontoSphere(float3(disc.xy, t.z + 0.5 * (span.y - span.x))));
    // The finer grid stands off the coarse one by some cells, a small part of so great a distance.
    return morphAt(0.99 * max(middle - disc.z - 0.5 * (span.x + span.y), 0), t) >= 1;
}

[shader("amplification")]
[numthreads(THREADS, 1, 1)]
void terrainTask(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID) {
    uint instance = group.x / LAYOUT_PATCHES_PER_QUARTER;
    TileInstance t = tiles[instance];
    int2 corner = quarterCorner(t) + (int2(group.x, group.x >> 1) & 1) * PATCH;
    uint count = 0;
    float4 planes[5];
    frustumPlanes(planes);
    for (int pass = 0; pass < 2; pass++) {
        uint meshlet = thread + pass * THREADS;
        int2 first = meshletOrigin(corner, meshlet);
        // After the final morph every other row and column has collapsed.
        // Emit one parent grid in place of four degenerate child grids.
        int2 block = first & ~(2 * MESHLET - 1);
        float3 pair = meshletDisc(t, block, 2);
        bool merged = fullyMorphed(t, block, pair);
        float2 span = meshSpan(t, first, merged);
        float3 disc = merged ? pair : meshletDisc(t, first, 1);
        bool seen = (!merged || all(first == block)) && meshletVisible(disc, span, planes);
        if (seen) seen = !behindGround(disc, span.y);
        // `cutTask` draws what lies near.
        seen = seen && !cutPatch(t, placeOf(t, first + MESHLET / 2));
        if (seen) s_patch.meshlets[count + WavePrefixCountBits(seen)] = meshlet | (merged ? 64 : 0);
        count += WaveActiveCountBits(seen);
    }
    if (thread == 0) {
        s_patch.instance = instance;
        s_patch.corner = corner;
    }
    DispatchMesh(count, 1, 1, s_patch);
}

struct Raster {
    int layer;
    float2 lattice;
    float cell; // Metres.
    int level;
};

// Metres to a sheet metre, for the rasters around the eye or, where a pass bakes a tile, for those around that.
static float s_scale = 0;
float groundScale() { return s_scale > 0 ? s_scale : g.scale; }

// Reconstruct the camera's integer cell before adding the sub-metre offset.
int2 cameraCell(float2 xy, out float2 fraction) {
    float2 local = (g.detailOrigin + sheetOf(xy)) / FINE_CELL;
    fraction = frac(local);
    int2 base = int2(round((g.rootUv * ROOT - g.detailOrigin) / LAYOUT_DETAIL_PERIOD)) * int(LAYOUT_DETAIL_PERIOD / FINE_CELL);
    return worldCell(base, local);
}

// The finest loaded raster holding a global cell, searching from `level` down to `lowest`. Its layer is -1 when even that is missing.
Raster rasterOfCell(int2 cell, float2 fraction, int level, int lowest = 0) {
    for (;; level--) {
        int shift = LAYOUT_MAX_LEVEL - level;
        int layer = int(layerOf(level, cell >> (shift + TILE_BITS)));
        if (layer < 0 && level > lowest) continue;
        float2 within = (float2(cell & ((1 << shift) - 1)) + fraction) / (1 << shift);
        Raster r = { layer, ((cell >> shift) & (N - 1)) + within, FINE_CELL * (1 << shift) * groundScale(), level };
        return r;
    }
}

Raster rasterUnder(float2 xy, int level, int lowest = 0) {
    float2 f;
    int2 cell = cameraCell(xy, f);
    return rasterOfCell(cell, f, level, lowest);
}

Raster underfoot(float3 p, out TileInstance t) {
    float2 f;
    int2 cell = cameraCell(p.xy, f);
    Raster r = rasterOfCell(cell, f, drawnLevel(length(p)));
    t = (TileInstance)0;
    t.layer = r.layer;
    t.tile = cell >> (LAYOUT_MAX_LEVEL - r.level + TILE_BITS);
    t.place = r.level << LAYOUT_TILE_QUARTER_BITS;
    t.cell = r.cell;
    t.terms[1] = float2(1, 0); // Near the eye its axes are those of the map.
    return r;
}

Raster offsetRaster(Raster r, float2 metres) {
    r.lattice += metres / r.cell;
    return r;
}

Raster underfoot(float3 p) {
    TileInstance t;
    return underfoot(p, t);
}

// The diagonal that splits a cell joins the corners that are nearer in height, so that the edge of a cliff runs straight across it.
bool splitAcross(float4 z) { return abs(z.y - z.z) < abs(z.x - z.w); }

// Grass, boulders and contact shading stand on the triangles that terrainMesh draws.
float triangleHeight(int4 z, float2 f, out float2 dz) {
    bool across = splitAcross(z);
    if (across) {
        z = z.yxwz;
        f.x = 1 - f.x;
    }
    dz = f.x > f.y ? float2(z.y - z.x, z.w - z.y) : float2(z.w - z.z, z.z - z.x);
    float height = (z.x + dot(f, dz)) * MM;
    if (across) dz.x = -dz.x;
    return height;
}

struct Footing {
    float z, clearance; // Height in metres, and above the standing water.
    float2 slope;
};

float waterLevel(int4 levels, float2 f) {
    return dot(float4(select(levels == DRY, 0, levels)), bilinearWeights(f)) * MM;
}

// How much of the ground around a place has a level of inland water.
float levelKnown(Raster r) { return dot(float4(waterPatch(r) != DRY), bilinearWeights(frac(r.lattice))); }

Footing footing(Raster r) {
    int2 i = int2(floor(r.lattice)) + HALO;
    int2 a = heightTexel(i, r.layer);
    int2 b = heightTexel(i + int2(1, 0), r.layer);
    int2 c = heightTexel(i + int2(0, 1), r.layer);
    int2 d = heightTexel(i + 1, r.layer);
    Footing land;
    land.z = triangleHeight(int4(a.x, b.x, c.x, d.x), frac(r.lattice), land.slope);
    land.slope *= MM / r.cell;
    land.clearance = land.z - waterLevel(int4(a.y, b.y, c.y, d.y), frac(r.lattice));
    return land;
}

float2 parentLattice(TileInstance t, float2 lattice, int up) {
    int scale = 1 << up;
    return (lattice + (t.tile & (scale - 1)) * N) / scale;
}

Raster rasterAt(TileInstance t, float2 lattice, int level) {
    for (;; level--) {
        int up = tileLevel(t) - level;
        int2 tile;
        float2 local;
        if (up < 0) {
            int scale = 1 << -up;
            float2 fine = lattice * scale;
            int2 child = clamp(int2(fine) / N, 0, scale - 1);
            tile = (t.tile << -up) + child;
            local = fine - child * N;
        } else {
            tile = t.tile >> up;
            local = parentLattice(t, lattice, up);
        }
        int layer = up == 0 ? t.layer : int(layerOf(level, tile));
        if (layer != -1 || level == 0) {
            Raster r = { layer, local, ldexp(t.cell, up), level };
            return r;
        }
    }
}

// Metres to either side of the current that a fall raises in wide water, which `rasters.rs` lays without banks. No stream is drawn as wide.
static const float UNBANKED = 200;

struct Channel {
    float distance, halfWidth;
    float2 velocity;
    float weight;
    float lip; // Metres to the lip of a fall in wide water, below zero down the river.
};

struct Run {
    float coverage, depth, bank;
    float2 flow;
    float fall, stir;
    bool wide; // Not a stream but the pool or the rapids of wide water.
    float boil; // And how a fall stirs it there.
};

bool channelsAt(Raster r, out Channel channels[4]) {
    float2 p = r.lattice / 4 + 0.5;
    int2 first = int2(floor(p));
    float4 samples[4];
    float weights[4];
    [unroll]
    for (int k = 0; k < 4; k++) {
        int2 corner = int2(k & 1, k >> 1);
        float4 packed = flows.Load(int4(stacked(first + corner, r.layer, LAYOUT_FLOW_SIDE), 0));
        float2 velocity = (packed.xy * 2 - 1) * LAYOUT_FLOW_SPEED;
        float2 offset = p - first - corner;
        float across = dot(offset, velocity.yx * float2(-1, 1)) / max(length(velocity), 1e-6);
        float2 root = float2(packed.z * 2 - 1, packed.w), texels = root * abs(root) * LAYOUT_FLOW_REACH;
        samples[k] = float4(texels.x - across, texels.y, velocity);
        weights[k] = (1 - abs(offset.x)) * (1 - abs(offset.y));
        channels[k] = (Channel)0;
    }
    if (samples[0].y + samples[1].y + samples[2].y + samples[3].y <= 0) return false;

    // Only blend similar widths so tributaries stay separate at confluences.
    [unroll]
    for (int i = 0; i < 4; i++) {
        float4 sum = 0;
        float total = 0;
        [unroll]
        for (int j = 0; j < 4; j++) {
            float width = samples[j].y;
            if (abs(width - samples[i].y) <= 0.2 * max(width, samples[i].y)) {
                sum += weights[j] * samples[j];
                total += weights[j];
            }
        }
        sum /= max(total, 1e-6);
        const bool wide = sum.y > 0.99 * LAYOUT_FLOW_REACH;
        sum.xy *= 4 * r.cell;
        channels[i] = { wide ? 0 : abs(sum.x), wide ? UNBANKED : sum.y, sum.zw, saturate(4 * total), sum.x };
    }
    return true;
}

// How a fall stirs up wide water.
float poolOf(Channel c) {
    return c.halfWidth == UNBANKED ? min(dot(c.velocity, c.velocity) / 36, 1) * c.weight : 0;
}

// The fall of the water that made its speed in `rasters.rs`.
float gradeOf(Channel c) {
    float quick = max(length(c.velocity) - 1, 0) / 6;
    return min(quick * quick, 1);
}

// Degrees of frost times days that a river holds out, `deep` as a share of midstream. The height that it loses warms it, so rapids stay open.
float stirOf(Channel c, float deep) { return 1100 * c.halfWidth * gradeOf(c) * pow(deep, 5.0 / 3) * c.weight; }

float stirAt(Raster r) {
    Channel channels[4];
    if (!channelsAt(r, channels)) return 0;
    float stir = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        float across = channels[k].distance / max(channels[k].halfWidth, 1e-3);
        stir = max(stir, stirOf(channels[k], saturate(1 - across * across)));
    }
    return stir;
}

static const float ICE_RANGE = 400; // Metres to where the ice of a lake still stands up out of its level.

float midstream(float halfWidth) {
    return 0.4 * pow(halfWidth / 3, 0.75);
}

Run runAt(Raster r, float pixel, float stretch, float2 sight, bool subcell = false) {
    Run run = (Run)0;
    Channel channels[4];
    if (!channelsAt(r, channels)) return run;

    float strongest = 0;
    [unroll]
    for (int k = 0; k < 4; k++) {
        Channel c = channels[k];
        if (c.halfWidth <= 0 || (subcell && 2 * c.halfWidth >= r.cell && r.level >= DRAINED)) continue;
        float across = dot(normalize(c.velocity), float2(-sight.y, sight.x));
        float width = min(stretchedWidth(pixel, stretch, across), 8 * r.cell);
        float right = min(c.halfWidth, c.distance + width / 2);
        float left = max(-c.halfWidth, c.distance - width / 2);
        float coverage = saturate((right - left) / width);
        float bank = saturate(1 - (c.distance - c.halfWidth) / 0.5);
        float strength = max(coverage, bank) * c.weight;
        if (strength > strongest) {
            strongest = strength;
            run.coverage = coverage * c.weight;
            run.bank = bank * c.weight;
            float depth = midstream(c.halfWidth);
            float radius = c.distance / c.halfWidth;
            float unresolved = saturate(width / (2 * c.halfWidth) - 0.5);
            float deep = lerp(saturate(1 - radius * radius), 0.67, unresolved);
            run.depth = depth * deep;
            run.flow = c.velocity * c.halfWidth / (12 * depth);
            run.fall = gradeOf(c);
            run.stir = stirOf(c, deep);
            run.wide = c.halfWidth == UNBANKED;
            run.boil = poolOf(c);
            if (run.wide) run.coverage *= saturate(8 * run.boil);
        }
    }
    return run;
}

// How much of its current shows on the water of a run.
float swept(Run run) { return run.coverage * smoothstep(0, 1.65, run.depth); }

struct Ground {
    float2 tilt; // Horizontal part of the unnormalised normal.
    float height, curvature;
    float level; // Water elevation, including sea level.
    float2 fall; // The tilt of the slope at large, down which its water runs.
    float fed; // How well its lie feeds a sward, as `feeding` has it.
};

// The rise per cell at a place between the middle two of four samples in a row. Where gentle ground breaks into steep, by `sharp`, the slopes on both
// sides run on until they meet, and `at` tells where that is.
struct Rise {
    float before, after, at, sharp;
};

// In millimetres a cell of so many.
Rise riseOf(int4 z, float cell) {
    Rise r = { z.y - z.x, z.w - z.z, 0, 0 };
    float turn = r.before - r.after;
    r.at = turn == 0 ? 0.5 : (z.z - z.y - r.after) / turn;
    r.sharp = smoothstep(1, 2, abs(turn) / cell) * smoothstep(1.5, 1, min(abs(r.before), abs(r.after)) / cell);
    return r;
}

// Between two such rows.
float brokenRise(Rise a, Rise b, float across, float along, float smooth) {
    float before = lerp(a.before, b.before, across), after = lerp(a.after, b.after, across), sharp = min(a.sharp, b.sharp);
    return sharp > 0 ? lerp(smooth, lerp(before, after, smoothstep(-0.08, 0.08, along - lerp(a.at, b.at, across))), sharp) : smooth;
}

Ground groundAt(Raster r) {
    float2 p = r.lattice + HALO;
    int2 origin = int2(floor(p));
    float2 f = p - origin;
    int2 h[4][4];
    [unroll]
    for (int k = 0; k < 16; k++) {
        int x = k & 3;
        int y = k >> 2;
        bool corner = (x == 0 || x == 3) && (y == 0 || y == 3);
        h[y][x] = corner ? int2(0, DRY) : heightTexel(origin + int2(x - 1, y - 1), r.layer);
    }
    float4 stencil[4];
    [unroll]
    for (int k = 0; k < 4; k++) {
        int x = 1 + (k & 1);
        int y = 1 + (k >> 1);
        int left = h[y][x - 1].x;
        int right = h[y][x + 1].x;
        int down = h[y - 1][x].x;
        int up = h[y + 1][x].x;
        int z = h[y][x].x;
        stencil[k] = float4(right - left, up - down, z, right + left + up + down - 4 * z);
    }
    float4 low = lerp(stencil[0], stencil[1], f.x);
    float4 high = lerp(stencil[2], stencil[3], f.x);
    float4 at = lerp(low, high, f.y);
    int4 levels = int4(h[1][1].y, h[1][2].y, h[2][1].y, h[2][2].y);
    float2 rise = 0.5 * at.xy;
    float cell = r.cell / MM;
    rise.x = brokenRise(riseOf(int4(h[1][0].x, h[1][1].x, h[1][2].x, h[1][3].x), cell), riseOf(int4(h[2][0].x, h[2][1].x, h[2][2].x, h[2][3].x), cell), f.y, f.x, rise.x);
    rise.y = brokenRise(riseOf(int4(h[0][1].x, h[1][1].x, h[2][1].x, h[3][1].x), cell), riseOf(int4(h[0][2].x, h[1][2].x, h[2][2].x, h[3][2].x), cell), f.x, f.y, rise.y);
    Ground ground;
    ground.tilt = rise * (-MM / r.cell);
    ground.height = at.z * MM;
    ground.curvature = at.w * (0.25 * MM / r.cell);
    ground.level = waterLevel(levels, f);
    ground.fall = ground.tilt;
    ground.fed = 0;
    return ground;
}

// Cells from a texel under water to the line where a cliff rises out of it, as steeply as it goes on past the next one. Zero where the shore is gentle.
float2 cliffward(int2 texel, int layer, int depth, float cell) {
    int ground = heightTexel(texel, layer).x;
    float2 inverse = 0, steep = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        int2 e = int2(1 - (k & 1), k & 1) * (1 - (k & 2));
        int first = heightTexel(texel + e, layer).x - ground;
        if (first <= depth) continue;
        float rise = max(first, heightTexel(texel + 2 * e, layer).x - ground - first);
        inverse += e / max(1 - (first - depth) / rise, 1e-3);
        steep += e * rise;
    }
    if (all(inverse == 0)) return 0;
    float2 way = inverse / dot(inverse, inverse);
    return dot(way, way) > 1 ? 0 : way * smoothstep(0.5, 1.5, length(steep) * MM / cell);
}

// Cells from a texel to the margin of ice that ends in water as a wall there, if that runs before the next one. The brink and the foot meet on it.
float2 toFront(int2 texel, int layer) {
    float inside = groundTexel(texel, layer).ice - 0.5;
    if (abs(inside) == 0.5) return 0;
    float2 inverse = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        int2 e = int2(1 - (k & 1), k & 1) * (1 - (k & 2));
        float next = groundTexel(texel + e, layer).ice - 0.5;
        if (next * inside >= 0) continue;
        int2 z = heightTexel(inside > 0 ? texel + e : texel, layer);
        if (levelOf(z.y) > z.x) inverse += e * (1 - next / inside);
    }
    float2 way = inverse / max(dot(inverse, inverse), 1e-6);
    return dot(way, way) > 1 ? 0 : way;
}

// Cells from a texel to the line where its own gentle slope breaks into a much steeper one, a brink or the foot of a cliff, if that runs before
// the next texel, and the metres that it climbs on the way.
float3 toBreak(int2 texel, int layer, int ground, float cell) {
    float2 inverse = 0, own = 0;
    [unroll] for (int axis = 0; axis < 2; axis++) {
        int2 e = axis == 0 ? int2(1, 0) : int2(0, 1);
        float4 z = (int4(heightTexel(texel + e, layer).x, heightTexel(texel - e, layer).x, heightTexel(texel + 2 * e, layer).x,
                         heightTexel(texel - 2 * e, layer).x) - ground) * MM;
        // Ahead of it, and behind it.
        float2 slope = -z.yx, first = z.xy, next = z.zw - z.xy;
        float2 steep = select(abs(next - slope) > abs(first - slope), next, first);
        float2 way = (first - steep) / select(slope == steep, 1, slope - steep);
        bool2 breaks = way > 0.02 && way < 1 && abs(slope) < 1.2 * cell && abs(steep) - abs(slope) > 1.5 * cell;
        if (breaks.x == breaks.y) continue;
        inverse[axis] = breaks.x ? 1 / way.x : -1 / way.y;
        own[axis] = breaks.x ? slope.x : -slope.y;
    }
    if (all(inverse == 0)) return 0;
    float2 way = inverse / dot(inverse, inverse);
    return float3(way, dot(way, own));
}

// A vertex of the grid: its place on the lattice, and its height.
float3 lifted(TileInstance t, int2 at, int up) {
    int layer = up == 0 ? t.layer : parentLayer(t);
    int2 texel = int2(parentLattice(t, at, up)) + HALO;
    int2 h = openOcean(t) ? int2(-1000 * LAYOUT_OCEAN_DEPTH, DRY) : heightTexel(texel, layer);
    float ground = h.x * MM, level = levelOf(h.y) * MM;
    int stride = 1 << up;
    float2 front = openOcean(t) ? 0 : toFront(texel, layer);
    if (level <= ground) {
        if (tileLevel(t) >= RUNNEL_LEVEL) ground -= runnelBy(float3(placeOf(t, at), t.z + ground), rasterAt(t, at, FOREST_LEVEL), rasterAt(t, at, RANGE_LEVEL)).deep;
        return float3(at, ground) + float3(stride, stride, 1) * (any(front != 0) ? float3(front, 0) : toBreak(texel, layer, h.x, t.cell * stride));
    }
    float2 place = at;
    if (!openOcean(t)) place += stride * (any(front != 0) ? front : cliffward(texel, layer, levelOf(h.y) - h.x, t.cell * stride));
    float2 rel = placeOf(t, at);
    if (h.y != DRY) {
        float window = lakeWindow(rel);
        if (dot(rel, rel) > ICE_RANGE * ICE_RANGE) return float3(place, level);
        Raster r = { layer, texel - HALO, t.cell * stride, tileLevel(t) - up };
        float ice = iceLift(freezeAt(rel, level, level - ground, stirAt(r), false), rel, t.cell * stride);
        return float3(place, ice >= 0 ? level + ice : max(ground, level - window));
    }
    if (g.eye.z < 240 && h.x < -200) {
        float blend = seaMesh(rel);
        if (blend > 0) {
            float sea = openOcean(t) ? 1 : groundTexel(texel, layer).salt;
            float rise = seaRise(driftAt(float3(rel, 0)).xy, reachOf(coastAt(rel, -ground), -ground), t.cell * stride);
            float ice = iceLift(freezeAt(rel, 0, -ground, 0, true), rel, t.cell * stride);
            return float3(place, blend * sea * (rise - frameData[0].swell + max(ice, 0)));
        }
    }
    return float3(place, level);
}

// A vertex of this grid, or of the parent's at an even place on this one, with the wood over it, and how far it has morphed.
float4 raised(TileInstance t, int2 at, int up) {
    float3 v = lifted(t, at, up);
    float dist = distanceTo(placeOf(t, at), t.z + v.z);
    if (!openOcean(t)) v.z += shellHeight(int2(parentLattice(t, at, up)), up == 0 ? t.layer : parentLayer(t), rangeFade(dist, g.treeRange));
    return float4(v, morphAt(dist, t));
}

float3 toEye(TileInstance t, float3 v) { return float3(placeOf(t, v.xy), t.z + v.z); }

static const int SIDE = MESHLET + 1, WIDE = MESHLET / 2 + 1;
groupshared float4 s_vertex[SIDE * SIDE];
groupshared float3 s_parent[WIDE * WIDE]; // The parent's vertices on a meshlet.
groupshared uint s_morphs;

// A vertex goes to that end of the parent's edge under it which is nearer to its height, so that brinks, crests and shores keep their line on the way.
float3 morphed(int2 at) {
    float4 v = s_vertex[at.x + SIDE * at.y];
    if (v.w <= 0) return v.xyz;
    int2 odd = at & 1;
    int a = at.x / 2 + WIDE * (at.y / 2), b = a + odd.x + WIDE * odd.y;
    if (all(odd == 1) && splitAcross(float4(s_parent[a].z, s_parent[a + 1].z, s_parent[b - 1].z, s_parent[b].z))) { a++; b--; }
    float3 end = s_parent[abs(s_parent[b].z - v.z) < abs(s_parent[a].z - v.z) ? b : a];
    return v.w >= 1 ? end : lerp(v.xyz, end, v.w);
}

groupshared float s_corner[SIDE * SIDE];

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(THREADS, 1, 1)]
void terrainMesh(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID, in payload Patch p,
                 out vertices Visible vertices[(MESHLET + 1) * (MESHLET + 1)],
                 out indices uint3 triangles[2 * MESHLET * MESHLET]) {
    SetMeshOutputCounts(SIDE * SIDE, 2 * MESHLET * MESHLET);
    TileInstance t = tiles[p.instance];
    uint meshlet = p.meshlets[group.x];
    bool merged = meshlet >= 64;
    int2 first = meshletOrigin(p.corner, meshlet & 63);
    if (!merged) {
        if (thread == 0) s_morphs = 0;
        GroupMemoryBarrierWithGroupSync();
        for (int i = thread; i < SIDE * SIDE; i += THREADS) {
            int2 at = int2(i % SIDE, i / SIDE);
            float4 v = raised(t, first + at, 0);
            if (v.w > 0) InterlockedOr(s_morphs, 1);
            s_vertex[i] = v;
        }
        GroupMemoryBarrierWithGroupSync();
        if (s_morphs != 0)
            for (int i = thread; i < WIDE * WIDE; i += THREADS) s_parent[i] = raised(t, first + 2 * int2(i % WIDE, i / WIDE), 1).xyz;
        GroupMemoryBarrierWithGroupSync();
    }
    for (uint i = thread; i < SIDE * SIDE; i += THREADS) {
        int2 offset = int2(i % SIDE, i / SIDE);
        float3 at = toEye(t, merged ? raised(t, first + 2 * offset, 1).xyz : morphed(offset));
        Visible vertex = { project(at), surfaceId(TERRAIN, p.instance, t.place & LAYOUT_TILE_OCEAN) };
        vertices[i] = vertex;
        s_corner[i] = at.z;
    }
    GroupMemoryBarrierWithGroupSync();
    for (uint i = thread; i < 2 * MESHLET * MESHLET; i += THREADS) {
        uint c = i / 2 / MESHLET * SIDE + i / 2 % MESHLET;
        uint4 q = uint4(c, c + 1, c + SIDE, c + SIDE + 1);
        bool across = splitAcross(float4(s_corner[q.x], s_corner[q.y], s_corner[q.z], s_corner[q.w]));
        triangles[i] = across ? (i % 2 == 0 ? q.xyz : q.ywz) : i % 2 == 0 ? q.xyw : q.xwz;
    }
}

// How far down its tongue a place on a glacier lies, from the line of lasting snow at 0. At 1 it ends, some 900 m below that, and twice as far where
// metres of snow fall in a year.
float downTongue(Climate climate) { return (climate.chill + 3) / lerp(5.5, 11, smoothstep(0.8, 3, climate.rain)); }

// How much ice ground so `steep` keeps, as cells so many metres wide tell it. No glacier clings to a
// wall, and the farther below the lasting snow one reaches the gentler are the slopes that hold it. Wide cells hide how steep the faces are.
float keptIce(float steep, float cell, Climate climate) {
    float holds = clamp(0.55 - 0.08 * (climate.chill + 3), 0.22, 1.1);
    return smoothstep(holds + 0.1, holds - 0.1, steep * (1 + 0.2 * max(log2(cell / 64), 0))) * smoothstep(1.06, 0.94, downTongue(climate));
}

static const int RANGE_LEVEL = LAYOUT_MAX_LEVEL - 8; // Cells of 64 m, which hold the lie of a mountain and none of its gullies.

// How much rubble the mountains about have shed on the tongue of a glacier, the more the farther down between them it lies and the less snow falls.
float strewnOver(TileInstance t, float2 lattice, Climate climate) {
    float from = lerp(0.05, 0.7, smoothstep(1.6, 2.4, climate.rain));
    return smoothstep(0.015, 0.07, groundAt(rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL - 4))).curvature) * smoothstep(from, from + 0.35, downTongue(climate));
}

struct TerrainLod {
    Raster fine, coarse;
    int level;
    float blend;
    bool mix;
};

// `steep` is the sine of the angle under which the ground is seen.
TerrainLod terrainLod(TileInstance t, float2 lattice, float steep, float dist) {
    float drawn = log2(g.terrainRange * ROOT / (2 * dist));
    float sharpen = log2(clamp(GRAZING * abs(steep) * SHARPER, 1, SHARPER));
    float level = clamp(min(drawn + sharpen, max(drawn, DRAINED)), 0, LAYOUT_MAX_LEVEL);
    TerrainLod lod;
    lod.level = int(ceil(level));
    lod.blend = lod.level - level;
    lod.fine = rasterAt(t, lattice, lod.level);
    lod.coarse = lod.blend > 0.01 && lod.level > 0 ? rasterAt(t, lattice, lod.level - 1) : lod.fine;
    lod.mix = lod.blend > 0.01 && lod.coarse.layer != lod.fine.layer;
    return lod;
}

void blendLand(inout Ground land, Ground coarse, float blend) {
    // A river too narrow for the coarse level keeps the depth that the fine one has.
    if (coarse.level == 0) coarse.level = land.level == 0 ? 0 : coarse.height + land.level - land.height;
    land.tilt = lerp(land.tilt, coarse.tilt, blend);
    land.height = lerp(land.height, coarse.height, blend);
    land.curvature = lerp(land.curvature, coarse.curvature, blend);
    land.level = lerp(land.level, coarse.level, blend);
}

Run blendedRun(TerrainLod lod, float pixel, float3 view, float3 normal) {
    float stretch = 1 / max(dot(view, normal), 0.05);
    float2 sight = flatDirection(view);
    Run run = runAt(lod.fine, pixel, stretch, sight, true);
    if (lod.mix) {
        Run coarse = runAt(lod.coarse, pixel, stretch, sight, true);
        run.coverage = lerp(run.coverage, coarse.coverage, lod.blend);
        run.depth = lerp(run.depth, coarse.depth, lod.blend);
        run.bank = lerp(run.bank, coarse.bank, lod.blend);
        run.flow = lerp(run.flow, coarse.flow, lod.blend);
        run.fall = lerp(run.fall, coarse.fall, lod.blend);
        run.stir = lerp(run.stir, coarse.stir, lod.blend);
    }
    run.depth += 0.03;
    return run;
}

// Silt hides a deep bed. Light it without contacts or bounce.
float3 siltBed(Shading x, float3 normal, TerrainLod lod, float open) {
    float3 world = worldAt(x.at);
    Material bed = (Material)0;
    bed.albedo = sediment(grain(world, 128, x.pixel).y, grain(world, 32, x.pixel).y);
    bed.normal = normal;
    bed.ao = 1;
    soak(bed, 1, 1);
    Light incident = lightAt(x.at, open);
    if (any(incident.sun > 0)) incident.sun *= sunlitFast(x.at, 0.02);
    float3 below = reliefLight(incident, reliefAt(lod), normal);
    return shade(bed, x, incident, below, 0);
}

// The lie of the land at a pixel, and what covers it.
struct Survey {
    Ground land;
    Shares shares;
};

static const int CLIFF_LEVEL = LAYOUT_MAX_LEVEL - 4; // Cells of 4 m, which hold the bends of a cliff and none of its blocks.
static const int COVE_LEVEL = LAYOUT_MAX_LEVEL - 6; // Cells of 16 m, which hold the bends of a coast.

// How sharply the contour bends into the land, in radians per metre.
float bendAt(Raster r) {
    float2 p = r.lattice + HALO;
    int2 origin = int2(floor(p));
    float h[4][4];
    [unroll] for (int k = 0; k < 16; k++) h[k >> 2][k & 3] = heightTexel(origin + int2((k & 3) - 1, (k >> 2) - 1), r.layer).x * MM;
    float4 bend;
    [unroll] for (int k = 0; k < 4; k++) {
        int x = 1 + (k & 1), y = 1 + (k >> 1);
        float2 rise = 0.5 * float2(h[y][x + 1] - h[y][x - 1], h[y + 1][x] - h[y - 1][x]);
        float2 bow = float2(h[y][x + 1] + h[y][x - 1], h[y + 1][x] + h[y - 1][x]) - 2 * h[y][x];
        float twist = 0.25 * (h[y + 1][x + 1] - h[y + 1][x - 1] - h[y - 1][x + 1] + h[y - 1][x - 1]), steep = max(length(rise), 0.3 * r.cell);
        bend[k] = (dot(rise.yx * rise.yx, bow) - 2 * rise.x * rise.y * twist) / (steep * steep * steep);
    }
    return dot(bend, bilinearWeights(p - origin)) / r.cell;
}

// How far a place `bent` on a sea cliff that looks along `face` lies inside a cave. Waves wear them along the great upright joints, most and widest
// where the coast bends in.
float caveAt(float3 bent, float2 face, float height, float bend) {
    Joints b = jointed(bent, 32, 4096, -1, 1);
    float2 gap = gapOf(b).xy, facing = float2(dot(face, normalize(BED_SETS[0].xy)), dot(face, normalize(BED_SETS[1].xy)));
    int k = abs(facing.x) < abs(facing.y) ? 0 : 1;
    float chance = 0.5 + 0.5 * (gap[k] == b.low[k] ? b.before[k] : b.after[k]);
    float cove = smoothstep(0.003, 0.014, bend);
    if (chance > lerp(0.10, 0.85, cove)) return 0;
    float high = 9 + 17 * frac(61 * chance), wide = high * (0.3 + 0.25 * frac(127 * chance)) * (1 + cove);
    return smoothstep(1, 0.75, length(float2(gap[k] * rsqrt(max(1 - facing[k] * facing[k], 0.1)) / wide, height / high)));
}

// The highest level of water over the samples around a place, or `DRY`, and the lowest ground under any.
int2 waterBeside(Raster r) {
    int2 found = int2(DRY, 0);
    [unroll] for (int k = 0; k < 4; k++) {
        int2 beside = heightTexel(int2(r.lattice) + HALO + int2(k & 1, k >> 1), r.layer);
        if (levelOf(beside.y) > beside.x) found = int2(max(found.x, levelOf(beside.y)), found.x == DRY ? beside.x : min(found.y, beside.x));
    }
    return found;
}

// `screen` is the pixel that shows the place, if the mesh itself does.
Survey surveyed(TileInstance t, float2 lattice, TerrainLod lod, float3 at, float pixel, float2 screen = -1) {
    Survey s;
    s.land = groundAt(lod.fine);
    if (lod.mix) blendLand(s.land, groundAt(lod.coarse), lod.blend);
    // The level of a stream ends a few metres beside it, on the cells of a coarser raster. There it sinks away under the bank.
    float bank = s.land.height - s.land.level;
    if (s.land.level != 0 && bank > 0 && bank < 1.2) s.land.level -= 1.2 * smoothstep(0.9, 0.2, levelKnown(rasterAt(t, lattice, max(lod.level - 3, 0))));
    // From the tile's axes to those of the map.
    float2 turn = latticeTurn(t);
    s.land.tilt = cmul(s.land.tilt, turn);
    if (screen.x >= 0 && pixel < 0.1 * lod.fine.cell && dot(s.land.tilt, s.land.tilt) > 1.4) {
        // Where a wall turns sharply, or stands on the ground, the slope between two samples is that of neither side. Near by the mesh tells which
        // way it faces, and what lies level. The triangles between wall and ground are no slopes of their own.
        float3 face = faceNormal(int2(screen), viewRay(float4(screen, 0, 1), 1));
        float across = max(length(face.xy), 1e-4), grade = across / max(face.z, 0.02);
        grade = lerp(grade, max(grade, length(s.land.tilt)), smoothstep(0.4, 0.8, grade));
        s.land.tilt = lerp(s.land.tilt, face.xy * (grade / across), smoothstep(0.85, 0.7, dot(face, normalize(float3(s.land.tilt, 1)))));
    }
    // A vertical return in a height survey can span hundreds of metres in a cell.
    // Use the strike across the face rather than the steps of the raster along it.
    float grade = length(s.land.tilt);
    float sheer = smoothstep(4, 14, grade);
    if (sheer > 0) {
        float2 wall = cmul(groundAt(rasterAt(t, lattice, min(lod.level, CLIFF_LEVEL - 1))).tilt, turn);
        float across = dot(wall, s.land.tilt) / grade;
        s.land.tilt = lerp(s.land.tilt, wall * (grade / max(length(wall), 1)), 0.92 * sheer * smoothstep(1, 3, across));
    }
    s.land.curvature /= 1 + 0.5 * grade * grade;
    Climate climate = onSlope(climateAt(at.xy, s.land.height), s.land.tilt, at.xy);
    s.shares = blendedShares(t, lattice, lod, s.land.tilt, clings(climate));
    if (s.shares.ice > 0 && s.shares.ice < 1) {
        // The front of a glacier in water is a wall of ice down to its level, along the margin between the samples around. The mesh tells it from its top.
        int2 water = waterBeside(lod.fine);
        if (water.x == DRY) water = waterBeside(rasterAt(t, lattice, max(lod.level - 1, 0)));
        bool clear = water.x != DRY && clearOfWater(at, water.x * MM, s.shares.salt, pixel) > 0;
        float3 face = screen.x < 0 ? 0 : faceNormal(int2(screen), viewRay(float4(screen, 0, 1), 1));
        if (clear) s.shares.ice = 1;
        // The water is as deep right before it as farther off.
        if (water.x != DRY) {
            s.land.level = water.x * MM;
            s.land.height = clear ? g.eye.z + at.z : water.y * MM;
        }
        if (face.z > 0.6 && (clear || dot(s.land.tilt, s.land.tilt) > 0.3)) {
            s.land.tilt = face.xy / face.z;
            s.land.curvature = 0;
        } else if (clear) {
            float2 out = 0;
            [unroll] for (int k = 0; k < 4; k++) {
                float2 e = float2(1 - (k & 1), k & 1) * (1 - (k & 2));
                out -= e * sharesAt(lod.fine.lattice + e, lod.fine.layer).ice;
            }
            s.land.tilt = cmul(out, turn) * (max(length(s.land.tilt), 2) / max(length(out), 1e-3));
            s.land.curvature = 0;
        }
    }
    // Broad cells carry the snow of a coast out over the sea.
    if (s.land.height < s.land.level) s.shares.snow *= saturate(1 - 2 * s.shares.salt);
    float cold = perennialSnow(climate.chill);
    Raster range = rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL));
    Ground broad = groundAt(range);
    s.land.fed = feeding(broad, s.land.height);
    if (s.shares.ice > 0) {
        // A slope too steep for ice still bears the snow of its height. Ice flows from sun to shade, and in hummocks along a level valley.
        Climate wide = onSlope(climateOfIce(g.rootUv + sheetOf(at.xy) / ROOT, s.land.height), cmul(broad.tilt, turn), at.xy);
        float most = 0.15 + 2 * length(groundAt(rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL - 2))).tilt), kept = keptIce(min(length(broad.tilt), most), range.cell, wide);
        if (kept > 0) {
            // Above the front of a glacier its ice lies gently, and above the foot of a mountain no such thing.
            Raster above = rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL + 2));
            above.lattice += normalize(broad.tilt + 1e-6) * (80 / above.cell);
            kept *= keptIce(min(length(groundAt(above).tilt), most), above.cell, wide);
            // At a rock spur it parts around the outcrop. Calving fronts at the waterline stand upright.
            kept *= 1 - smoothstep(55, 140, s.land.height - s.land.level) * smoothstep(0.80, 1.45, length(s.land.tilt));
        }
        s.shares.snow = max(s.shares.snow, s.shares.ice * (1 - kept) * cold * shedding(s.land.tilt / clings(climate)));
        float strewn = kept > 0 ? strewnOver(t, lattice, wide) : 0;
        if (strewn > 0) {
            // Under so much of it the glacier looks like the moraine beside it, but for its cliffs and a few windows.
            float3 p = worldAt(at);
            float ragged = 1.2 * (grain(p, 256, pixel).x - GRAIN.x) + 0.9 * (grain(p, 64, pixel).y - GRAIN.y) + 0.5 * (grain(p, 16, pixel).x - GRAIN.x);
            kept *= 1 - smoothstep(0.22, 0.42, strewn + ragged) * smoothstep(1.3, 0.9, length(s.land.tilt));
        }
        s.shares.ice *= kept;
    }
    cold *= 1 - iced(s.shares.ice);
    if (pixel < FOLDS_SEEN) s.land.fall = groundAt(rasterAt(t, lattice, min(tileLevel(t), FOREST_LEVEL))).tilt;
    if (cold > 0 && grade > 0.36) {
        float2 fall = lerp(s.land.fall, broad.tilt, smoothstep(0.5 * FOLDS_SEEN, FOLDS_SEEN, pixel));
        float3 gully = cold * smoothstep(0.36, 0.75, grade) * farGullies(worldAt(at), fall, lod.fine.cell * exp2(lod.blend), pixel);
        s.land.tilt += cmul(gully.xy, turn);
        // Snow lies in the beds, and the ribs stand clear of it.
        s.land.curvature -= 0.058 * gully.z;
        s.shares.snow *= 1 - 0.29 * smoothstep(0.08, 0.75, gully.z) * smoothstep(0.6, 1.25, grade);
    }
    if (dot(s.land.tilt, s.land.tilt) > 1.4 && tileLevel(t) >= COVE_LEVEL && s.shares.ice == 0) {
        // Little light reaches into a sharp bend, and the sea works its way in, the higher up the sharper that is. It gapes where blocks have
        // fallen out of its sides, and closes on others.
        float3 bent = amongJoints(worldAt(at), localAt(at), true);
        float gapes = 1 + (roll(jointed(bent, CHIP, CHIP).id, 90) - 0.5) * smoothstep(CHIP, 0.3 * CHIP, pixel);
        float bend = tileLevel(t) >= CLIFF_LEVEL ? gapes * bendAt(rasterAt(t, lattice, CLIFF_LEVEL)) : 0, cove = bendAt(rasterAt(t, lattice, COVE_LEVEL));
        s.shares.hollow = (0.45 * smoothstep(0.05, 0.30, bend) - smoothstep(0, -0.022, cove)) * (1 - 0.82 * sheer);
        if (s.shares.salt > 0) {
            float worn = max(smoothstep(0.06, 0.16, bend - 0.006 * s.land.height), caveAt(bent, normalize(s.land.tilt), s.land.height / lerp(1, gapes, 0.4), cove));
            // Where a cleft meets the waves they have widened it.
            if (tileLevel(t) >= CLIFF_LEVEL && s.land.height < 28) {
                float2 along = 1.25 * normalize(cmul(s.land.tilt.yx * float2(-1, 1), float2(turn.x, -turn.y)));
                [unroll] for (int side = -1; side < 2; side += 2) {
                    Raster beside = rasterAt(t, lattice, CLIFF_LEVEL);
                    beside.lattice += side * along;
                    worn = max(worn, smoothstep(0.1, 0.2, bendAt(beside) - 0.01 * s.land.height));
                }
            }
            // It undercuts sheer walls at the head of a cove.
            worn = max(worn, 0.75 * smoothstep(0.003, 0.012, cove) * smoothstep(32, 4, s.land.height) * smoothstep(2.5, 6, length(s.land.tilt)));
            if (worn > 0) s.shares.hollow = max(s.shares.hollow, 0.96 * saturate(4 * s.shares.salt) * worn);
        }
    }
    return s;
}

// `odds` other than a half round some up and some down, so that shares as coarse as these show no steps.
uint packShare(float share, uint bits, uint shift, float odds = 0.5) { return uint(floor(saturate(share) * ((1u << bits) - 1) + odds)) << shift; }

uint4 packSurvey(Survey s) {
    Shares c = s.shares;
    return uint4(packShare(0.5 * c.rock, 10, 0) | packShare(c.sand, 10, 10) | packShare(c.ice, 12, 20),
                 packShare(c.snow, 12, 0) | packShare(0.5 + 0.5 * s.land.fed, 8, 12) | packShare(c.salt, 8, 20) | packShare(c.cap, 4, 28), asuint(s.land.height), asuint(s.land.level));
}

// What of a survey needs its fractions.
float4 packLie(Survey s) { return float4(s.land.tilt, s.land.fall); }
float4 packCover(Survey s) { return float4(s.land.curvature, s.shares.earth, s.shares.damp, s.shares.hollow); }

Survey unpackSurvey(uint4 code, float4 lie, float4 cover) {
    Shares c = { 2 * share(code.x, 0, 10), share(code.x, 10, 10), share(code.y, 0, 12), cover.y, cover.z, share(code.y, 20, 8), share(code.x, 20, 12), share(code.y, 28, 4), cover.w };
    Ground land = { lie.xy, asfloat(code.z), cover.x, asfloat(code.w), lie.zw, 2 * share(code.y, 12, 8) - 1 };
    Survey s = { land, c };
    return s;
}

// Metres over standing water at which ground is dry, whatever the noise in the edge of a bank, and that waves run up a shore, or one as steep as this.
static const float DRY_LAND = 1.5, WASHED_LAND = 3, RUN_UP = 1, STEEP_SHORE = 1;
float runUp(float steep) { return steep > STEEP_SHORE ? WASHED_LAND : RUN_UP; }
// Rivers end this far under the level of a lake.
static const float INLAND = -0.3;

// How far water is that of the sea, by its salt and level: over some decimetres a river passes into it. Lagoons lie no higher, and banks sink the level.
float seaShare(float salt, float level) { return salt * saturate(1 - max(level, 0) / LAYOUT_TIDE); }

// The depth of a place that is near the level of a lake, by its own height where the lake is drawn over it.
float lakeDepth(float depth, float level, float3 at) {
    return depth < 0.4 ? lerp(depth, level - (g.eye.z + at.z), smoothstep(0.4, 1.0, lakeWindow(at.xy))) : depth;
}

// How high all but the highest crests of a sea stand.
float crestsAt(float3 at) { return 2.5 * seaHeight() * seaMesh(at.xy); }

// Metres that a place stands above water, and above all but the highest crests of a `sea`, less what its depth may be off by. A wall that is drawn
// over it does, whatever the raster holds beside it.
float clearOfWater(float3 at, float level, float sea, float pixel) {
    return g.eye.z + at.z - level - (sea > 0 ? crestsAt(at) : 0) - 0.01 * pixel;
}

// The same above the wave that stands there, for one place in a hundred on the sea lies higher than that. Before a wall the mesh runs up to
// it from its last corner on the sea, so over a `steep` bed even what stands lower is no water. There only crests count.
float clearOfWaves(float3 at, float level, float depth, float steep, float pixel) {
    float clear = clearOfWater(at, level, 1, pixel), most = crestsAt(at);
    bool wall = steep > STEEP_SHORE;
    if (clear <= (wall ? 0.2 - most : 0)) return clear;
    if (clear >= most) return wall ? clear + most + 0.2 : clear;
    if (!wall) depth = LAYOUT_OCEAN_DEPTH;
    float wave = seaMesh(at.xy) * (seaRise(driftAt(at).xy, reachOf(coastAt(at.xy, depth), depth), pixel) - frameData[0].swell + (wall ? 0 : 0.3));
    return wall ? clear + most + 0.2 - max(wave, 0) : clear - max(wave - most, 0);
}

// The ice on the water of a survey.
Freeze freezeOn(Survey s, TerrainLod lod, float3 at) {
    bool sea = seaShare(s.shares.salt, s.land.level) > 0;
    return freezeAt(at.xy, s.land.level, s.land.level - s.land.height, sea || lod.fine.layer < 0 ? 0 : stirAt(lod.fine), sea);
}

// The list to shade a pixel of the ground in: the smallest whose layers hold all that can show there. Each bound is that of
// `groundMaterial` with its noise at the worst.
uint groundList(Survey s, TerrainLod lod, float3 at, float3 view, float pixel) {
    float depth = s.land.level - s.land.height, steep = length(s.land.tilt);
    float sea = seaShare(s.shares.salt, s.land.level);
    bool seaward = sea > 0, none = !seaward && s.land.level == 0 && s.land.height > 0;
    if (!none && depth > 0 && iced(freezeOn(s, lod, at), at, view, pixel)) return LAYOUT_KIND_ICE;
    Climate climate = onSlope(climateAt(at.xy, s.land.height, true), s.land.tilt, at.xy);
    bool snowfall = g.weatherOn > 0 && frost(climate.air + warmerAt(at.xy)) > 0 || winterSnow(climate, at.xy) > 0;
    float ice = iced(s.shares.ice);
    if (!seaward && !none && depth >= SILT_DEPTH) return LAYOUT_KIND_SILT;
    if (sea > 0.98 && depth > OPEN_SEA && clearOfWaves(at, s.land.level, depth, steep, pixel) < 0.3) return LAYOUT_KIND_SEA;
    bool cold = s.shares.snow > 0 || ice > 0 || climate.chill < 1.5 || snowfall, wet = !none && depth > (seaward ? -WASHED_LAND : -DRY_LAND), waves = wet && seaward && depth > -runUp(steep);
    if (!waves && !(wet && depth > INLAND)) {
        Run run = blendedRun(lod, pixel, view, normalize(float3(s.land.tilt, 1)));
        waves = run.coverage > 0 || run.bank > 0;
    }
    if (wet || waves) return cold ? LAYOUT_KIND_FROZEN : waves ? LAYOUT_KIND_SHORE : LAYOUT_KIND_BANK;
    if (ice > 0) return ice < 1 ? LAYOUT_KIND_FROZEN : LAYOUT_KIND_SNOWFIELD;
    if (cold) {
        float doubt = 0.16 + (s.shares.snow < 0.98 ? 0.54 : 0);
        return snowBed(s.shares.snow, steep) - doubt > 0.27 ? LAYOUT_KIND_SNOWFIELD : LAYOUT_KIND_ALP;
    }
    // Deep sand lets through only a cliff.
    float sand = s.shares.sand / max(1 - s.shares.rock - s.shares.earth, 1.0 / 63);
    bool bare = sand > 0.61 ? sand < 0.76 && steep > 1.8 : s.shares.rock > 0 || steep > 0.45;
    return bare ? LAYOUT_KIND_CRAG : sand > 0.67 ? LAYOUT_KIND_SAND : LAYOUT_KIND_MEADOW;
}

// What outlasts a frame of a pixel of ground out of reach of waves.
struct Laid {
    Material m;
    float3 normal; // Of the land.
    float snow, shaded, open;
    float tag; // The scene alpha.
};

uint4 packLaid(Laid l) {
    return uint4(packSkin(l.m), packUnorm4x8(saturate(float4(l.snow, l.shaded, l.open, sqrt(l.m.puddle / DEEPEST_PUDDLE)))), octahedralCode(l.normal, 16));
}

Laid unpackLaid(uint4 code, float4 scene) {
    float4 site = unpackUnorm4x8ToFloat(code.z);
    Laid l = { unpackSkin(code.xy, scene.rgb, site.w * site.w * DEEPEST_PUDDLE), octahedral(code.w, 16), site.x, site.y, site.z, scene.a };
    return l;
}

Laid mixLaid(Laid a, Laid b, float t) {
    Laid l = { mixMaterial(a.m, b.m, t), a.normal, lerp(a.snow, b.snow, t), lerp(a.shaded, b.shaded, t), a.open, a.tag };
    l.m.normal = normalize(l.m.normal);
    return l;
}

// The ice at a place, told by cells of 16 m, which know nothing yet of how it tears, nor how it falls beside its margin. Where it calves no rubble
// gathers on it.
IceLie iceAt(uint instance, float3 at, Survey s) {
    IceLie lie = { iced(s.shares.ice), FAR, s.land.fall, s.land.height, 0, 0 };
    if (lie.share <= 0) return lie;
    TileInstance t = tiles[instance];
    float2 lattice = latticeOf(t, at.xy);
    Raster r = rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL));
    float share = sharesAt(r.lattice, r.layer).ice;
    if (share < 0.98 && waterBeside(rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL - 2))).x == DRY) lie.inside = 2 * LAYOUT_ICE_REACH * r.cell * (share - 0.5);
    r = rasterAt(t, lattice, min(tileLevel(t), FOREST_LEVEL - 1));
    Ground large = groundAt(r);
    lie.fall = cmul(large.tilt, latticeTurn(t)) * smoothstep(0.9, 0.98, sharesAt(r.lattice, r.layer).ice);
    lie.height = large.height;
    lie.run = cmul(groundAt(rasterAt(t, lattice, min(tileLevel(t), RANGE_LEVEL - 2))).tilt, latticeTurn(t));
    Climate climate = climateOfIce(g.rootUv + sheetOf(at.xy) / ROOT, s.land.height);
    lie.strewn = strewnOver(t, lattice, climate);
    return lie;
}

float openAt(TerrainLod lod) {
    float open = openAt(lod.fine.lattice, lod.fine.layer);
    return lod.mix ? lerp(open, openAt(lod.coarse.lattice, lod.coarse.layer), lod.blend) : open;
}

float sunlitGround(Shading x, float3 normal, Forest wood, float2 screen) {
    return sunlitUnder(x.at, normal, wood, x.view, contactShadow(screen, x.at + s_risen, x.pixel)) * grassSun(x.at);
}

// The scene alpha of ground that is laid.
float bankTag(uint list, float depth) { return list == LAYOUT_KIND_BANK && depth > -SURGE ? lakeTag(depth) : 0; }

// The deep sea has no rasters.
Survey surveyOf(TileInstance t, float2 lattice, TerrainLod lod, float3 at, float pixel, float2 screen) {
    if (!openOcean(t)) return surveyed(t, lattice, lod, at, pixel, screen);
    Survey s = (Survey)0;
    s.land.height = -LAYOUT_OCEAN_DEPTH;
    s.shares.salt = 1;
    return s;
}

// What the material of a pixel goes by: the lie of its land, its rock as hewn, and of ground that is laid its woods and what reaches it of the sky and the sun.
struct Site {
    Survey survey;
    Hewn hewn;
    float forest, open, shaded;
};

// Looks up the site of a pixel, and tells the list that it belongs to.
Site siteAt(uint instance, Shading x, float2 screen, out uint list) {
    float3 at = x.at;
    TileInstance t = tiles[instance];
    float dist = length(ontoSphere(at));
    float2 lattice = latticeOf(t, at.xy);
    TerrainLod lod = terrainLod(t, lattice, x.view.z, dist);
    Site s = {};
    s.survey = surveyOf(t, lattice, lod, at, x.pixel, screen);
    s.hewn = UNHEWN;
    list = groundList(s.survey, lod, at, x.view, x.pixel);
    if (list > LAYOUT_KIND_FROZEN) return s;
    BiomeBlend bio = biomeAt(at, grain(worldAt(at), 2048, x.pixel));
    Forest wood = forestOver(lod, at, lod.level == tileLevel(t) ? morphAt(dist, t) : lod.blend, x.pixel);
    s.forest = wood.density;
    if (list >= LAYOUT_KIND_CRAG && list != LAYOUT_KIND_ICE) s.hewn = hewnAt(x, s.survey.shares, s.survey.land, bio, s.forest);
    if (list > LAYOUT_KIND_ICE) return s;
    s.open = openAt(lod);
    if (list == LAYOUT_KIND_ICE) wood = (Forest)0;
    if (s.open > 0 && any(daylight(g.eye.z + at.z, x.toSun.z).sun > 0))
        s.shaded = sunlitGround(x, list == LAYOUT_KIND_ICE ? AXIS_Z : normalize(float3(s.survey.land.tilt, 1)), shading(wood, at, kindsOf(at, bio)), screen);
    return s;
}

// Lays the material of a pixel of some `list` out of reach of waves that holds no more than `layers`.
Laid layGround<let layers : uint>(uint list, uint instance, Shading x, Site site) {
    Ground land = site.survey.land;
    Laid l = {};
    l.normal = list == LAYOUT_KIND_ICE ? AXIS_Z : normalize(float3(land.tilt, 1));
    l.open = site.open;
    l.shaded = site.shaded;
    if (l.shaded > 0) x.sun = x.toSun;
    if (list == LAYOUT_KIND_ICE) {
        TileInstance t = tiles[instance];
        l.m = iceMaterial(x, freezeOn(site.survey, terrainLod(t, latticeOf(t, x.at.xy), x.view.z, length(ontoSphere(x.at))), x.at), l.snow);
        return l;
    }
    float depth = min(land.level - land.height, list == LAYOUT_KIND_BANK ? DEEP : -1);
    if (depth > INLAND) depth = lakeDepth(depth, land.level, x.at);
    IceLie ice = {};
    if ((layers & ICY) != 0) ice = iceAt(instance, x.at, site.survey);
    float2 wide = grain(worldAt(x.at), 2048, x.pixel);
    l.m = groundMaterial<layers>(x, site.survey.shares, land, ice, site.hewn, wide, biomeAt(x.at, wide), depth, 0, site.forest, l.snow);
    l.tag = bankTag(list, depth);
    return l;
}

// The sea over a bed that shows no more than the colour of its sand, or a mouth over silt.
float4 openWater(TerrainLod lod, Shading x, float depth, Waves waves, float sea = 1) {
    float open = openAt(lod);
    Light light = lightAt(x.at, open);
    reliefLight(light, reliefAt(lod), AXIS_Z);
    float3 bed = sea < 1 && depth < 7 ? siltBed(x, AXIS_Z, lod, open) : 0;
    return float4(waterRadiance<false>(bed, depth, sea, waves, x.at, x.view, light, biomeAt(x.at, grain(worldAt(x.at), 2048, x.pixel))).rgb, 0);
}

// Radiance and scene alpha of a pixel of the ground that is `LAID`, or that holds no more than `layers` in reach of waves.
float4 terrainRadiance<let layers : uint>(uint instance, Shading x, View ray, float2 screen, Site site, Laid laid) {
    const bool watery = (layers & WATERY) != 0, fresh = layers != LAID;
    float3 at = x.at, view = x.view;
    float pixel = x.pixel;
    TileInstance t = tiles[instance];
    float2 lattice = latticeOf(t, at.xy);
    float dist = length(ontoSphere(at));
    TerrainLod lod = terrainLod(t, lattice, view.z, dist);
    Ground terrain = site.survey.land;
    Shares shares = site.survey.shares;
    float3 normal = fresh ? normalize(float3(terrain.tilt, 1)) : laid.normal;

    float open = fresh ? openAt(lod) : laid.open;
    float depth = terrain.level - terrain.height;
    float sea = seaShare(shares.salt, terrain.level);
    if (sea == 0 && terrain.level == 0 && terrain.height > 0) depth = min(depth, -1);
    Freeze ice = (Freeze)0;
    if (layers == FROZEN && depth > 0) ice = freezeOn(site.survey, lod, at);
    const bool icy = layers == FROZEN && iced(ice, at, view, pixel);
    if (icy) {
        depth = -RUN_UP;
        normal = AXIS_Z;
        sea = 0;
    }
    bool inland = watery && sea == 0 && depth > INLAND;
    if (inland) depth = lakeDepth(depth, terrain.level, at);
    if (fresh && sea > 0) {
        float stands = clearOfWaves(at, terrain.level, depth, length(terrain.tilt), pixel);
        // Coarse cells hold no river. There its water is drawn over the land.
        if (stands > 0.3 && runAt(lod.fine, pixel, 1, view.xy).coverage == 0) depth = min(depth, -stands);
    }
    Run run = (Run)0;
    // Keep the analytic channel for streams too small for the terrain raster.
    if (watery && !inland && !icy) run = blendedRun(lod, pixel, view, normal);
    if (sea > 0) depth = lerp(depth, max(depth, run.depth), run.coverage);
    Waves waves = (Waves)0;
    if (watery && !inland && (depth > (sea > 0 ? -runUp(length(terrain.tilt)) : -RUN_UP) || run.coverage > 0)) {
        // The current of a river that the raster holds runs on into the sea.
        if (sea > 0 && sea < 1 && run.coverage == 0) {
            Run wide = runAt(lod.fine, pixel, 1 / max(view.z, WATER_GRAZING), flatDirection(view));
            run.flow = swept(wide) * wide.flow;
        }
        // The swell dies on its bar. The sea alone stands at zero.
        float swell = terrain.level == 0 ? 1 : smoothstep(0.92, 1, shares.salt);
        float over = run.coverage > 0 ? max(depth, run.depth) : depth;
        waves = wavesAt(at, view, over, run.flow * (1 - sea), run.fall, sea, pixel, false, swell, terrain.tilt);
        addWake(waves, at, pixel, over);
    }
    float soaked = depth + waves.rise;
    if (sea > 0 && depth < 0 && length(terrain.tilt) > STEEP_SHORE) soaked = min(soaked, 0.1); // Up a wall runs no more than a film.
    // Under so much sea, or under thick foam, nothing shows of the bed.
    if (watery && sea > 0 && soaked > (sea < 1 ? SILT_DEPTH : waves.foam > 0.97 ? 0 : SAND_SHOWS)) return openWater(lod, x, soaked, waves, sea);
    Ambient ambient = horizonLight<true>(screen, ray);
    lookAround(screen, ray, at, false);
    Forest wood = forestOver(lod, at, lod.level == tileLevel(t) ? morphAt(dist, t) : lod.blend, pixel);
    float forest = wood.density;

    float2 wide = GRAIN;
    BiomeBlend bio = (BiomeBlend)0;
    if (fresh) {
        wide = grain(worldAt(at), 2048, pixel);
        bio = biomeAt(at, wide);
    }
    Light light = lightAt(at, open);
    float3 below = reliefLight(light, reliefAt(lod), normal);
    // The ground keeps its shade for some frames, but not what rays find.
    float shaded = fresh ? 0 : s_sunTraced < 0 ? laid.shaded : s_sunTraced * grassSun(at) * contactShadow(screen, at + s_risen, pixel);
    if (fresh && any(light.sun > 0)) shaded = sunlitGround(x, normal, shading(wood, at, kindsOf(at, bio)), screen);
    Light under = light;
    light.sky *= ambient.visibility;

    float3 land = 0;
    float snow = laid.snow;
    bool bed = !watery || soaked < DEEP;
    Material m = laid.m;
    // Refraction stretches the footprint on a bed seen through shallow water.
    Shading wet = x;
    if (!inland) wet.pixel *= lerp(1, sqrt(1 / max(view.z, WATER_GRAZING)), saturate(soaked / 0.3));
    if (shaded > 0) wet.sun = x.toSun;
    if (icy) m = iceMaterial(wet, ice, snow);
    else if (fresh && bed) m = groundMaterial<layers>(wet, shares, terrain, iceAt(instance, at, site.survey), site.hewn, wide, bio, soaked, max(run.bank, waves.washed), forest, snow);
    float3 bounce = underCanopy(under, wood, 0, shaded, ambient, at, m.albedo, below);
    if (bed) land = shade(m, wet, under, bounce, snow);
    if (inland && snow < 0.01 && depth > -SURGE) return float4(land, lakeTag(depth));
    if (!fresh && laid.tag < 0) return float4(land, laid.tag);
    if (!watery || soaked <= 0) {
        if (undrawn(wood, dist).density > 0) land = wooded(land, wood, normal, x, light, fresh ? bio : biomeAt(at, grain(worldAt(at), 2048, pixel)));
        if (watery && run.coverage > 0) {
            float3 river = waterRadiance<false>(land, run.depth, 0, waves, at, view, under, bio).rgb;
            Freeze closed = freezeAt(at.xy, terrain.height, run.depth, run.stir, false);
            river = lerp(river, lerp(0.4, SNOW, closed.snow) / PI * levelLight(under), saturate(closed.cover));
            land = lerp(land, river, run.coverage * (1 - snow) * (1 - iced(shares.ice)));
        }
        return float4(land, 0);
    }
    if (sea > 0) {
        // The water lies level, however steep its bed is.
        under = lightAt(at, open);
        reliefLight(under, reliefAt(lod), AXIS_Z);
    }
    float3 water = waterRadiance<false>(land, soaked, sea, waves, at, view, under, bio).rgb;
    return float4(lerp(water, land, snow), 0);
}

float4 seaRadiance(uint instance, Shading x, float depth) {
    TileInstance t = tiles[instance];
    TerrainLod lod = terrainLod(t, latticeOf(t, x.at.xy), x.view.z, length(ontoSphere(x.at)));
    Waves waves = wavesAt(x.at, x.view, depth, 0, 0, 1, x.pixel);
    addWake(waves, x.at, x.pixel, depth);
    // The trough of a tall wave cannot lie under the bed.
    return openWater(lod, x, max(depth + waves.rise, SAND_SHOWS), waves);
}

// The bed of a lake too deep to tell what covers it. Less than 0.22% of green light returns from seven metres.
float4 siltRadiance(uint instance, Shading x, Survey survey) {
    TileInstance t = tiles[instance];
    TerrainLod lod = terrainLod(t, latticeOf(t, x.at.xy), x.view.z, length(ontoSphere(x.at)));
    float depth = survey.land.level - survey.land.height;
    float3 bed = depth >= 7 ? 0 : siltBed(x, normalize(float3(survey.land.tilt, 1)), lod, openAt(lod));
    return float4(bed, lakeTag(depth));
}
