implementing orogen;

// The light of the sky and of all surfaces around a point. It stays where it falls: the world is cut into cells, about as wide as sixteen pixels
// where the eye sees them, and each keeps what its rays have found. One pixel of each square of eight speaks for its cell in a frame, and all
// others only read. A cell asks the same ways over and over, so that it has no noise to filter, and what a ray meets is a cell as well. Each ray
// counts for wider cells around its own too, which know the light sooner and better where nothing stands close.

// Four cells share a bucket, which fills a line of the device's cache: their names, the frames that they were last asked in, and what pixels read.
struct CellBucket { uint4 names, seen, light, lean; };
[[vk::binding(BIND_CELLS, 0)]] RWStructuredBuffer<CellBucket> cells;
[[vk::binding(BIND_CELLS, 0)]] globallycoherent RWStructuredBuffer<uint> cellWords;
// Of each cell the light of its rays and their number, then the ways that it came by its brightness and one over their lengths. All are sums.
[[vk::binding(BIND_CELL_SUMS, 0)]] RWStructuredBuffer<Atomic<float>> cellSums;
[[vk::binding(BIND_CELL_SUMS, 0)]] globallycoherent RWStructuredBuffer<float4> cellRays;

// Metres within which cells gather. Towards the end they fade over to the light that needs no rays.
static const float GATHER_FAR = 30000;

uint gatherKind() { return g.rays & ((1u << LAYOUT_GATHER_BITS) - 1); }
bool tracesPixels() { return gatherKind() != LAYOUT_GATHER_NONE; }

// The lux that cells and probes count light in.
float rayLux() { return frameData[0].rayLux; }

// Seeds that step through a low-discrepancy sequence from frame to frame.
struct Dice { uint seed; uint turn; };

float2 roll(inout Dice d) {
    uint h = hash(d.seed);
    d.seed = h + GOLDEN_HASH;
    // Fractions of the plastic number, counted in whole numbers so that they stay exact however long the game runs.
    return frac(float2(unit16(h), unit16(h >> 16)) + (d.turn * uint2(3242174889u, 2447445414u)) / 4294967296.0);
}

float3 around(float3 n, float3 local) {
    float s = n.z >= 0 ? 1 : -1, a = -1 / (s + n.z), b = n.x * n.y * a;
    return local.x * float3(1 + s * n.x * n.x * a, s * b, -s * n.x) + local.y * float3(b, s + n.y * n.y * a, -n.y) + local.z * n;
}

float3 cosineAround(float3 n, float2 r) { return around(n, float3(sqrt(r.x) * unitVector(2 * PI * r.y), sqrt(1 - r.x))); }

float3 sphere(float2 r) {
    float z = 1 - 2 * r.x;
    return float3(sqrt(saturate(1 - z * z)) * unitVector(2 * PI * r.y), z);
}

// The sky without the sun's disc. Below the horizon lies the haze over far land.
float3 skyLight(float3 at, float3 dir) {
    float3 up = normalize(float3(dir.xy, max(dir.z, 0.01)));
    return skyTowards(at, up) * lerp(1, 0.4, saturate(-8 * dir.z));
}

// Light from everywhere on a face that no ray and no cache tells more about.
float3 guessedLight(Hit h, Light light) {
    Raster r = underfoot(h.at);
    float3 below = reliefLight(light, reliefAt(r), h.normal);
    Forest wood = nearbyForest(h.at.xy);
    float gap = skyGap(wood);
    float under = smoothstep(wood.height, 0.3 * wood.height, g.eye.z + h.at.z - footing(r).z);
    float3 front = lerp(below, light.sky, 0.5 + 0.5 * h.normal.z), back = h.thin ? THROUGH_LEAF * lerp(light.sky, below, 0.5 + 0.5 * h.normal.z) : 0;
    return (front + back) * lerp(1, max(gap, 0.12), under);
}

// Cells

static const uint NOWHERE = ~0u, TAKEN = 2; // Names are odd.
static const uint SIDE_LEAFY = 6, SIDE_AIR = 7; // In place of a side: for leaves, and for all that rays meet.
static const float CELL_PIXELS = 16, LEAFY_PIXELS = 32;
static const float CELL_WAYS = 256; // That a cell asks in turn, and how many rays it remembers at least.
static const int WIDTHS = 3, WIDER = 2; // The cells that a ray counts for, each 2^WIDER times as wide as the last.
static const float ASIDE = 8.0 / 3; // From how light that leans aside falls on a face to what the face gets of it once it turns that way.

struct CellName { uint bucket, name; };

// A place counted in cells of 2^level metres. Small ones count from the origin of details, whose metres are exact.
float3 placeOf(float3 at, int level) { return (level < 0 ? localAt(at) : worldAt(at)) * exp2(-level); }

// The cell around a place.
CellName cellName(float3 at, int level, uint side) {
    int3 p = int3(floor(placeOf(at, level)));
    p.xy &= (1 << (level < 0 ? 10 : 15) - level) - 1;
    uint4 q = uint4(p, side | uint(level + 32) << 4), a = q * uint4(0x8da6b343, 0xd8163841, 0xcb1ab31f, 0x165667b1),
          b = q * uint4(0x9e3779b1, 0x85ebca77, 0xc2b2ae3d, 0x27d4eb2f);
    CellName name = { hash(a.x + a.y + a.z + a.w) & (LAYOUT_LIGHT_CELLS / 4 - 1), hash(b.x + b.y + b.z + b.w) | 1 };
    return name;
}

uint sideOf(float3 normal) {
    float3 m = abs(normal);
    uint axis = m.x > max(m.y, m.z) ? 0 : m.y > m.z ? 1 : 2;
    return 2 * axis + (normal[axis] < 0 ? 1 : 0);
}

// The width that a cell has where it is seen, as a power of two. Those of two widths take turns where they meet.
int cellLevel(float3 at, bool leafy, float chance) {
    return int(floor(log2((leafy ? LEAFY_PIXELS : CELL_PIXELS) * g.pixelAngle * length(at)) + 0.5 + 0.3 * (chance - 0.5)));
}

uint findCell(CellName n) {
    bool4 found = cells[n.bucket].names == n.name;
    return any(found) ? 4 * n.bucket + (found.x ? 0 : found.y ? 1 : found.z ? 2 : 3) : NOWHERE;
}

// Where in `cellWords` the name of a cell lies, or when it was last seen.
uint nameWord(uint i) { return 16 * (i / 4) + i % 4; }
uint seenWord(uint i) { return nameWord(i) + 4; }

// The cell of a name. If there is none, it takes the place of the one in its bucket that nobody has come to for longest. Others find it once nothing is
// left in it of the one before.
uint takeCell(CellName n) {
    uint i = findCell(n);
    [loop] for (uint tries = 0; tries < 2 && i == NOWHERE; tries++) {
        uint longest = 60, held = 0, was = 0;
        bool found = false, busy = false;
        for (uint k = 4 * n.bucket; k < 4 * n.bucket + 4 && !found; k++) {
            uint name = cellWords[nameWord(k)];
            found = name == n.name;
            busy = busy || name == TAKEN;
            uint past = found || name == 0 ? NOWHERE : framesSince(cellWords[seenWord(k)]);
            if (past > longest) { longest = past; i = k; held = name; }
        }
        if (found) break;
        if (i != NOWHERE && !busy) InterlockedCompareExchange(cellWords[nameWord(i)], held, TAKEN, was);
        if (i == NOWHERE || busy || was != held) { i = NOWHERE; continue; }
        openCell(i, n.name);
    }
    return i;
}

void openCell(uint i, uint name) {
    cellRays[2 * i] = 0;
    cellRays[2 * i + 1] = 0;
    cellWords[seenWord(i)] = frameData[0].cellClock - 1;
    cellWords[nameWord(i) + 12] = 0;
    DeviceMemoryBarrier();
    cellWords[nameWord(i)] = name;
}

uint framesSince(uint seen) { return frameData[0].cellClock - seen & (1u << LAYOUT_CLOCK_FRAMES) - 1; }

// The share of its rays that a cell still goes by. It forgets as the light changes, and slowly while nobody comes.
float keeps(uint seen) {
    uint way = (frameData[0].cellClock >> LAYOUT_CLOCK_FRAMES) - (seen >> LAYOUT_CLOCK_FRAMES) & 1023;
    return exp(-(way / 8.0 + framesSince(seen) / 1024.0));
}

// The rays of a cell that still count, and whether nobody else has come to it in this frame. Who comes first strikes out the others, and half of all
// once it knows `enough`. Where much is out of date the cell seems empty until that is done.
bool visit(uint i, float enough, out float4 light, out float4 lean) {
    const uint now = frameData[0].cellClock, busy = now ^ 1u << 31;
    uint was = cellWords[seenWord(i)], held = now;
    light = cellRays[2 * i];
    lean = cellRays[2 * i + 1];
    if (was == now) return false;
    float kept = was == busy ? 0 : keeps(was);
    const bool dated = kept < 0.9;
    if (was != busy) InterlockedCompareExchange(cellWords[seenWord(i)], was, dated ? busy : now, held);
    if (light.w >= 2 * enough) kept *= 0.5;
    const bool first = held == was;
    if (first) addRays(i, (kept - 1) * light, (kept - 1) * lean);
    light *= kept;
    lean *= kept;
    if (first && dated) {
        DeviceMemoryBarrier();
        cellWords[seenWord(i)] = now;
    }
    return first;
}

// Three colours of nine bits under one power of two, and the mean way of the light in three times ten.
uint2 packLight(float3 light, float3 lean) {
    int power = clamp(int(floor(log2(max(light.x, max(light.y, light.z))))) + 1, -15, 16);
    uint3 c = min(uint3(light * exp2(9 - power) + 0.5), 511), way = uint3(round(511 * lean / max(luma(light), 1e-9))) + 511;
    return uint2(c.x | c.y << 9 | c.z << 18 | uint(power + 15) << 27, 1u << 31 | way.x | way.y << 10 | way.z << 20);
}

void addRays(uint i, float4 light, float4 lean) {
    [unroll] for (uint k = 0; k < 4; k++) cellSums[8 * i + k].add(light[k]);
    [unroll] for (uint k = 0; k < 4; k++) cellSums[8 * i + 4 + k].add(lean[k]);
}

// The nth way that a cell asks. Any eight in a row already lie all around, and each cell turns them its own way.
float2 wayOf(uint n, uint seed) {
    n &= uint(CELL_WAYS) - 1;
    uint y = 0, v = 1u << 31;
    for (uint m = n; m != 0; m >>= 1, v ^= v >> 1) if ((m & 1) != 0) y ^= v;
    return frac(float2(reversebits(n), y) / 4294967296.0 + float2(unit16(seed), unit16(seed >> 16)));
}

// Rays

// The way on from what a ray has met, and the share of the light from there that goes back along it.
float3 onward(Hit h, inout float3 from, out float3 dir, inout Dice dice) {
    bool through = h.thin && roll(dice).x < LEAF_PASSES / (1 + LEAF_PASSES);
    float3 out = through ? -h.normal : h.normal;
    from = h.at + 0.03 * out;
    dir = cosineAround(out, roll(dice));
    return h.albedo * (h.thin ? (1 + LEAF_PASSES) * (through ? LEAF_SCATTER : float3(1)) : 1);
}

// What a ray meets that leaves something drawn. The model of that which rays meet may stand out from it a little, and the ray starts within.
Hit traceFrom(inout float3 from, float3 dir, float near) {
    Hit h = trace(from, dir, near, 5000);
    if (h.within) {
        from = h.at;
        h = trace(from, dir, 0.005, 5000);
    }
    return h;
}

// The light on a face, by the sums of the rays all around it.
float3 onFace(float4 light, float3 lean, float3 normal) {
    return light.rgb * (max(1 + 2 * dot(lean, normal) / max(luma(light.rgb), 1e-9), 0.1) * PI / light.w);
}

// What something that a ray has met sends back along it.
float3 sentBack(Hit h, float3 sun, float4 light, float3 lean) {
    float3 lit = onFace(light, lean, h.normal);
    if (h.thin) lit += THROUGH_LEAF * onFace(light, lean, -h.normal);
    return h.albedo / PI * (sun * beamOn(h) + lit);
}

// The light that comes along a ray, whose length is one over `closeness`. What it meets stands in the light of the air there, of which a cell knows
// how much comes from all around and how much of the sun. The cell is as wide as the ray's share of all ways has grown. One that is new, or that
// nobody has come to in this frame, sends a ray on.
float3 lightAlong(float3 from, float3 dir, float near, float least, out float closeness, inout Dice dice) {
    const uint MOST = 3;
    uint cells[MOST];
    Hit hits[MOST];
    float3 suns[MOST], ways[MOST], light;
    float4 lights[MOST];
    float3 leans[MOST];
    closeness = 0;
    uint n = 0;
    for (;; n++) {
        Hit h = traceFrom(from, dir, near);
        if (!h.found) { light = skyLight(from, dir) / rayLux(); break; }
        if (n == 0) closeness = 1 / (h.far + 0.01);
        Light own = lightOn(h);
        float3 sun = own.sun / rayLux();
        if (n == MOST) { light = h.albedo / PI * guessedLight(h, own) / rayLux(); break; }
        int level = int(floor(log2(max(max(h.far * 0.35, least), 0.5)) + 0.5));
        uint i = cells[n] = takeCell(cellName(h.at + (float3(roll(dice), roll(dice).x) - 0.5) * exp2(level), level, SIDE_AIR));
        float4 lean = 0;
        lights[n] = 0;
        if (i != NOWHERE) {
            bool first = visit(i, 128, lights[n], lean);
            if (lights[n].w >= 16 && (!first || lights[n].w >= 64 && (hash(i + g.frameIndex) & 7) != 0)) { light = sentBack(h, sun, lights[n], lean.xyz); break; }
        }
        leans[n] = lean.xyz;
        suns[n] = sun;
        hits[n] = h;
        dir = sphere(roll(dice));
        if (!h.thin && dot(dir, h.normal) < 0) dir = -dir;
        ways[n] = dir;
        from = h.at + (dot(dir, h.normal) < 0 ? -0.03 : 0.03) * h.normal;
        near = 0.02;
    }
    while (n-- > 0) {
        float4 a = float4(light, 1);
        float3 b = luma(light) * ways[n];
        light = sentBack(hits[n], suns[n], lights[n] + a, leans[n] + b);
        // From beside something solid half of all ways lead to that itself.
        if (!hits[n].thin) {
            a += float4(light, 1);
            b -= luma(light) * ways[n];
        }
        if (cells[n] != NOWHERE) addRays(cells[n], a, float4(b, 0));
    }
    return light;
}

// Follows a path until it leaves the world, and takes nothing from any cell. The sun is sampled at each of its corners, over the whole of its disc.
float3 pathLight(float3 from, float3 dir, float near, inout Dice dice) {
    float3 sum = 0, share = 1;
    for (uint k = 0;; k++) {
        Hit h = traceFrom(from, dir, near);
        if (!h.found) return sum + share * skyLight(from, dir) / rayLux();
        Raster r = underfoot(h.at);
        Light light = lightAt(h.at, openAt(r.lattice, r.layer));
        float3 beam = beamOn(h);
        if (any(beam > 0) && any(light.sun > 0)) {
            float2 disc = roll(dice);
            float3 sun = normalize(around(g.sun, float3(LAYOUT_SUN_ANGLE * sqrt(disc.x) * unitVector(2 * PI * disc.y), 1)));
            if (!blocked(h.at + (dot(h.normal, g.sun) < 0 ? -0.03 : 0.03) * h.normal, sun, 0.02, 3000)) sum += share * h.albedo / PI * light.sun * beam / rayLux();
        }
        if (k == 6) return sum + share * h.albedo / PI * guessedLight(h, light) / rayLux();
        share *= onward(h, from, dir, dice);
        near = 0.02;
    }
}

// Whether a plant shows its bark, which is as solid as stone.
bool showsBark(uint2 id) {
    if ((id.x & FAR_POINT) != 0 || idCluster(id) == PICTURED) return false;
    Cluster c = clusters[variants[placedAt(surfaceInstance(id)).variant].first + idCluster(id)];
    return triangleCount(c) > 0 && (c.counts & LAYOUT_CLUSTER_LEAF) == 0 && cornerOf(c, cornersOf(c, idElement(id)).x).part == LAYOUT_PART_BARK;
}

// A pixel that asks for light, and from where.
struct Asker {
    bool asks, leafy;
    float3 at, normal, from;
    float pixel, lift;
};

Asker askerAt(uint2 p) {
    Asker a = (Asker)0;
    if (any(p >= uint2(g.screen))) return a;
    uint2 shown = visible.Load(int3(p, 0));
    uint kind = surfaceKind(shown);
    // Grass and the open water of the deep sea do not read cells.
    if (kind == 0 || (shown.x & GRASS) != 0 || openOcean(shown) && frameData[0].icy == 0) return a;
    View ray = viewRay(float4(p + 0.5, 0, 1), 1);
    if (linearDepth(ray.rawDepth) > GATHER_FAR) return a;
    Shading x = kind == TERRAIN ? groundShadingAt(ray) : shadingAt(ray);
    a.asks = true;
    a.leafy = kind == PLANT && !showsBark(shown);
    a.at = a.from = x.at;
    a.normal = faceNormal(int2(p), ray);
    a.pixel = x.pixel;
    // What rays meet is coarser than what is drawn. The ground parts from it by a share of its cells, a crown by the size of its leaves.
    float cell = kind == TERRAIN || a.leafy ? LAYOUT_RAY_STRIDE * FINE_CELL * g.scale * exp2(LAYOUT_MAX_LEVEL - drawnLevel(ray.far)) : 0;
    float off = 0.015 + 1.5 * x.pixel + 0.05 * cell;
    if (a.leafy) {
        a.lift = overGround(x.at) - off;
        a.from.z -= min(a.lift, 0);
    } else a.from += a.normal * (off + (dicedStone(shown) ? STONE_RELIEF : 0));
    return a;
}

// What a ray tells of the way that light comes by: for a face how it leans aside, so that dot(that, n) tells how much more a face turned to n gets.
float3 leaning(Asker a, float3 dir) { return a.leafy ? dir : dir - a.normal * dot(dir, a.normal); }

float3 wayFrom(Asker a, float2 way) { return a.leafy ? sphere(way) : cosineAround(a.normal, way); }
float nearOf(Asker a, float3 dir, inout Dice dice) { return a.leafy ? startOver(a.lift, dir, 0.05 + 0.3 * roll(dice).x + a.pixel) : 0; }

// One bright leaf in the dark would stand out for many frames.
float3 tamed(float3 light) {
    float bright = luma(light);
    return bright >= 0 && bright < 1e9 ? light * min(1, 6 / (PI * max(bright, 1e-9))) : 0;
}

// One in frames that build the world anew. Cells that know their light rest in them, so that no frame has both to do.
[[vk::push_constant]] ConstantBuffer<uint> cellsRest;

[shader("compute")]
[numthreads(8, 8, 1)]
void lightCells(uint3 id : SV_DispatchThreadID) {
    const uint EACH = LAYOUT_CELL_SQUARE;
    uint seed = pixelSeed(id.xy);
    Asker a = (Asker)0;
    [loop] for (uint k = 0; k < 4 && !a.asks; k++)
        a = askerAt(EACH * id.xy + uint2(EACH * frac(float2(unit16(seed), unit16(seed >> 16)) + (g.frameIndex + 5 * k & 1023) * float2(0.7548777, 0.5698403))));
    int level = 0;
    vector<uint, WIDTHS> held = NOWHERE; // The cell, and the wider ones around it.
    uint side = 0, name = 0, rays = 0, turn = 0;
    bool first = false;
    if (a.asks) {
        level = cellLevel(a.at, a.leafy, unit16(hash(seed + g.frameIndex)));
        side = a.leafy ? SIDE_LEAFY : sideOf(a.normal);
        [unroll] for (int k = WIDTHS - 1; k >= 0; k--) {
            CellName n = cellName(a.at, level + WIDER * k, side);
            uint i = held[k] = takeCell(n);
            if (i == NOWHERE) continue;
            float4 light, lean;
            bool came = visit(i, CELL_WAYS * (1u << 2 * k), light, lean);
            if (k > 0) {
                if (came && light.w > 0) putLight(i, light.rgb / light.w, lean.xyz / light.w);
                continue;
            }
            name = n.name;
            first = came;
            rays = light.w < 16 ? 2 : cellsRest == 0 && (light.w < CELL_WAYS || first) ? 1 : 0;
            // Those that speak for one cell at once ask different ways.
            turn = uint(light.w) + rays * ((id.x & 1) + 2 * (id.y & 1));
        }
    }
    // The threads of a wave share out all of its rays, so that none waits for one whose cell is new.
    const uint lanes = WaveGetLaneCount(), own = WaveGetLaneIndex(), before = WavePrefixSum(rays), all = WaveActiveSum(rays);
    const float least = (a.leafy ? 4 : 8) * exp2(level);
    for (uint start = 0; start < all; start += lanes) {
        uint r = start + own, lane = 0;
        for (uint half = lanes / 2; half > 0; half /= 2) if (WaveReadLaneAt(before, lane + half) <= r) lane += half;
        Asker of;
        of.leafy = WaveReadLaneAt(a.leafy, lane);
        of.from = WaveReadLaneAt(a.from, lane);
        of.normal = WaveReadLaneAt(a.normal, lane);
        of.lift = WaveReadLaneAt(a.lift, lane);
        of.pixel = WaveReadLaneAt(a.pixel, lane);
        uint n = WaveReadLaneAt(turn - before, lane) + r, named = WaveReadLaneAt(name, lane);
        vector<uint, WIDTHS> heard = WaveReadLaneAt(held, lane);
        float wide = WaveReadLaneAt(least, lane);
        if (r >= all) continue;
        Dice dice = { hash(named + (n & uint(CELL_WAYS) - 1)), g.frameIndex };
        float3 dir = wayFrom(of, wayOf(n, named));
        float closeness;
        float3 found = tamed(lightAlong(of.from, dir, nearOf(of, dir, dice), wide, closeness, dice));
        [unroll] for (uint k = 0; k < WIDTHS; k++) if (heard[k] != NOWHERE) addRays(heard[k], float4(found, 1), float4(luma(found) * leaning(of, dir), closeness));
    }
    if (!first) return;
    DeviceMemoryBarrier();
    float4 light = cellRays[2 * held.x], lean = cellRays[2 * held.x + 1];
    if (light.w > 0) showCell(held.x, a, level, side, light, lean);
}

// What pixels see is the light of a cell and of the wider ones around it, which count for the more rays the farther all else stands off.
void showCell(uint i, Asker a, int level, uint side, float4 light, float4 lean) {
    const float near = lean.w / light.w, share = min(1, CELL_WAYS / light.w);
    light *= share;
    lean *= share;
    [loop] for (int k = 1; k < WIDTHS; k++) {
        // The light changes by the square of how far one goes towards what stands close, and so does what rays from there are worth.
        const float width = exp2(level + WIDER * k), away = max(width * near, 1e-3), worth = 30 / (away * away);
        if (worth < 0.5) break;
        float3 part = frac(placeOf(a.at, level + WIDER * k) - 0.5);
        [loop] for (uint c = 0; c < 8; c++) {
            uint3 up = uint3(c, c >> 1, c >> 2) & 1;
            float3 w = lerp(1 - part, part, float3(up)), aside = width * (float3(up) - 0.5);
            if (!a.leafy) {
                // Along the face.
                if (up[side / 2] != 0) continue;
                w[side / 2] = 1;
                aside -= a.normal * dot(aside, a.normal);
            }
            uint j = findCell(cellName(a.at + aside, level + WIDER * k, side));
            if (j == NOWHERE) continue;
            float4 other = cellRays[2 * j];
            float counts = w.x * w.y * w.z * keeps(cellWords[seenWord(j)]) * min(1, worth / max(other.w, 1));
            light += counts * other;
            lean += counts * cellRays[2 * j + 1];
        }
    }
    putLight(i, light.rgb / light.w, lean.xyz / light.w);
}

void putLight(uint i, float3 light, float3 lean) {
    uint2 code = packLight(light, lean);
    cellWords[nameWord(i) + 8] = code.x;
    cellWords[nameWord(i) + 12] = code.y;
}

// The reference for all other ways to light: paths from the pixels themselves, of which each square of four keeps the mean while the view stands still.
uint squareOf(uint2 pixel) { return min(pixel.x / 2 + pixel.y / 2 * ((uint(g.screen.x) + 1) / 2), LAYOUT_LIGHT_CELLS - 1); }

[shader("compute")]
[numthreads(8, 8, 1)]
void followPaths(uint3 id : SV_DispatchThreadID) {
    uint2 p = 2 * id.xy + uint2(g.frameIndex & 1, g.frameIndex >> 1 & 1);
    if (any(p >= uint2(g.screen))) return;
    uint i = squareOf(p);
    Asker a = askerAt(p);
    View ray = viewRay(float4(p + 0.5, 0, 1), 1);
    float3 old = previousScreen(ray.dir * ray.far, false);
    float4 light, lean;
    visit(i, 1e9, light, lean);
    if (g.history == 0 || any(abs(old.xy * g.screen + g.jitter - p - 0.5) > 0.1)) light = lean = 0;
    if (a.asks) {
        Dice dice = { pixelSeed(id.xy), g.frameIndex };
        float3 dir = wayFrom(a, roll(dice)), found = tamed(pathLight(a.from, dir, nearOf(a, dir, dice), dice));
        light += float4(found, 1);
        lean += float4(luma(found) * leaning(a, dir), 0);
    }
    cellRays[2 * i] = light;
    cellRays[2 * i + 1] = lean;
    if (light.w > 0) putLight(i, light.rgb / light.w, lean.xyz / light.w);
    else cellWords[nameWord(i) + 12] = 0;
}

// The light around the pixel being shaded, which `diffuseLight` reads in place of sky and bounce as far as `weight` goes.
struct Around {
    float weight;
    bool leafy;
    float3 tint, lean, face;
    float bright;
};
static Around s_around = {};
// The share of the sun that rays have found at the pixel being shaded, or below zero where the maps tell it.
static float s_sunTraced = -1;

// Illuminance on a face that turns off the one that was traced.
float3 lightAround(float3 normal) {
    float light;
    if (s_around.leafy) {
        light = 4 * s_around.bright * (PI / 4) + 2 * PI * dot(s_around.lean, normal);
    } else {
        light = PI * (s_around.bright * saturate(dot(normal, s_around.face)) + ASIDE * dot(s_around.lean, normal));
        // What a tilted detail turns away from the open it finds on the ground beside it.
        light = max(light, 0.12 * PI * s_around.bright);
    }
    return rayLux() * max(light, 0) * s_around.tint;
}

void lookAround(ProbeLight l) {
    float mean = luma(l.mean);
    s_around.weight = l.weight;
    s_around.leafy = true;
    s_around.bright = mean;
    s_around.lean = l.lean;
    s_around.tint = l.mean / max(mean, 1e-9);
}

// What the cell around a pixel knows of the light there. Each pixel reads the one that some place beside it lies in, which blends them all on the mean.
void lookAround(float2 pixel, View ray, float3 at, bool leafy) {
    s_sunTraced = (g.rays & LAYOUT_RAYS_SUN) != 0 ? tracedSun(int2(pixel)) : -1;
    if (!tracesPixels()) return;
    float3 normal = leafy ? 0 : faceNormal(int2(pixel), ray);
    uint i;
    if (gatherKind() == LAYOUT_GATHER_PATHS) i = squareOf(uint2(pixel));
    else {
        const float4 STEPS = float4(0.61803399, 0.7548777, 0.5698403, 0.8191725);
        float4 r;
        [unroll] for (uint k = 0; k < 4; k++) r[k] = frac(interleavedNoise(pixel + 5.588238 * k) + sampleTurn() * STEPS[k]);
        int level = cellLevel(at, leafy, r.w);
        float3 aside = (leafy ? r.xyz - 0.5 : around(normal, float3(r.xy - 0.5, 0))) * exp2(level);
        i = findCell(cellName(at + aside, level, leafy ? SIDE_LEAFY : sideOf(normal + 0.4 * (r.zxy - 0.5))));
        [loop] for (int k = 0; k < WIDTHS && i == NOWHERE; k++) i = findCell(cellName(at, level + WIDER * k, leafy ? SIDE_LEAFY : sideOf(normal)));
        if (i == NOWHERE) return;
    }
    uint light = cells[i / 4].light[i % 4], lean = cells[i / 4].lean[i % 4];
    if (lean == 0) return;
    float3 colour = float3(bits(light, 0, 9), bits(light, 9, 9), bits(light, 18, 9));
    float grey = luma(colour);
    s_around.weight = smoothstep(GATHER_FAR, 0.7 * GATHER_FAR, linearDepth(ray.rawDepth));
    s_around.leafy = leafy;
    s_around.bright = grey * exp2(int(light >> 27) - 24);
    s_around.lean = s_around.bright * (float3(bits(lean, 0, 10), bits(lean, 10, 10), bits(lean, 20, 10)) - 511) / 511;
    s_around.tint = colour / max(grey, 1e-9);
    s_around.face = normal;
}

// Rays of the sun

[[vk::binding(BIND_SUN_RAYS_OUT, 0)]]
[[vk::image_format("r8")]]
RWTexture2D<float> sunRaysOut;
[[vk::binding(BIND_SUN_RAYS, 0)]] Texture2D<float> sunRays;
// What a pixel holds that is left to the maps, whose ray met nothing, or that lies in the shade of something so near that the edge is sharp, in thirds.
static const uint TO_MAPS = 3, LIT = 2, SHARP = 1;

// The mean over the nine pixels around, whose rays share out the disc of the sun. It knows no grain.
float tracedSun(int2 pixel) {
    uint own = uint(3 * sunRays.Load(int3(pixel, 0)) + 0.5);
    if (own == TO_MAPS) return -1;
    if (own == SHARP) return 0;
    float lit = 0, all = 0;
    [unroll] for (int k = 0; k < 9; k++) {
        uint ray = uint(3 * sunRays.Load(int3(clamp(pixel + int2(k % 3, k / 3) - 1, 0, int2(g.screen) - 1), 0)) + 0.5);
        if (ray == LIT) lit++;
        if (ray == LIT || ray == 0) all++;
    }
    return lit / all;
}

// What the sun map says of a point: lit, in the shade, or too close to an edge to tell.
bool sunCertain(float3 at, float3 normal) {
    [unroll] for (uint k = 0; k <= 2; k++) {
        SunLevel level = sunLevels[k];
        if (level.texel == 0) continue;
        float3 q = sunSpace(level, at + normal * level.texel);
        float wide = 0.02 / (SUN_SIDE * level.texel) + 6.0 / SUN_SIDE;
        if (max(abs(q.x), abs(q.y)) + 2 * wide >= 1) continue;
        float2 uv = sunUV(q.xy);
        float sum = 0;
        float2 dir = float2(1, 0);
        // Penumbrae widen with the height of the crown above.
        float reach = wide + 0.5 * LAYOUT_SUN_ANGLE * 24 / (SUN_SIDE * level.texel);
        [unroll] for (int i = 0; i < 8; i++) sum += sunPCF(level.layer, uv + reach * vogel(dir, i, 8), q.z + 0.03 / LAYOUT_SUN_DEPTH);
        return sum == 0 || sum == 8;
    }
    return true;
}

// Traces the sun where the maps are in doubt. Plants stir in the wind as only the maps know, and keep their light for some frames.
[shader("compute")]
[numthreads(8, 8, 1)]
void traceSun(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= uint2(g.screen))) return;
    sunRaysOut[id.xy] = TO_MAPS / 3.0;
    uint2 shown = visible.Load(int3(id.xy, 0));
    uint kind = surfaceKind(shown);
    if (kind == 0 || kind == PLANT || (shown.x & GRASS) != 0 || openOcean(shown) || g.sun.z <= LAYOUT_MIN_SUN_Z) return;
    View ray = viewRay(float4(id.xy + 0.5, 0, 1), 1);
    if (ray.far > RAY_FINE) return;
    Shading x = kind == TERRAIN ? groundShadingAt(ray) : shadingAt(ray);
    float3 normal = faceNormal(int2(id.xy), ray);
    if (dot(normal, g.sun) <= 0) return;
    if (sunCertain(x.at, normal)) return;
    // Any three by three pixels take nine even steps out from its middle, and nine round it.
    float2 r = frac(float2(id.xy) / 3 + float2(id.yx) / 9 + (g.frameIndex & 1023) * float2(0.7548777, 0.5698403));
    float3 sun = normalize(around(g.sun, float3(LAYOUT_SUN_ANGLE * sqrt(r.x) * unitVector(2 * PI * r.y), 1)));
    // Rays meet stones as they are stored, not the relief that was cut into them.
    float relief = kind == TERRAIN ? 0.03 : dicedStone(shown) ? STONE_RELIEF : 0;
    float away = barrier(x.at + normal * (0.004 + 1.5 * x.pixel + relief), sun, 0.002, 400, FINE);
    sunRaysOut[id.xy] = (away == 0 ? LIT : 2 * LAYOUT_SUN_ANGLE * away < 1.5 * x.pixel ? SHARP : 0) / 3.0;
}
