implementing orogen;

static const uint GRASS_BLADES = 32;
static const uint GRASS_BATCHES = 70;
static const uint BLOOM_BATCHES = 4;
static const uint STEM_BATCHES = BLOOM_BATCHES + 5;
static const uint STEM_SEGMENTS = 3;
static const float FAINTEST = 0.04; // Tufts that have faded further are not drawn.
static const float GRASS_DETAIL = 12; // Metres to which blades cast shadows and show their leaf scan.

// Shadows of the blades and pebbles near the camera.
[[vk::binding(BIND_GRASS_DEPTH, 0)]] Sampler2DShadow grassDepth;

// The projected origin stays snapped to the same patch between shadow updates.
float3 grassSunSpace(float3 at) {
    float3 local = at + g.grassShadowEye;
    float2 uv = local.xy - g.sun.xy * (local.z / max(0.1, g.sun.z));
    return float3(uv * (2 / LAYOUT_GRASS_SHADOW_WIDTH), 0.5 + local.z / 32);
}

float grassSun(float3 at) {
    if (g.grassShadowStrength == 0 || dot(at.xy, at.xy) > GRASS_DETAIL * GRASS_DETAIL) return 1;
    float3 q = grassSunSpace(at);
    float fade = 1 - smoothstep(0.68, 0.98, max(abs(q.x), abs(q.y)));
    if (fade == 0) return 1;
    float2 uv = sunUV(q.xy);
    float2 taps = float2(0.79, 0.31) / LAYOUT_GRASS_SHADOW_SIDE;
    float z = q.z + 0.012 / 32;
    float visibility = 0.25 * (grassDepth.SampleCmpLevelZero(uv + taps, z)
                            + grassDepth.SampleCmpLevelZero(uv - taps, z)
                            + grassDepth.SampleCmpLevelZero(uv + float2(taps.y, -taps.x), z)
                            + grassDepth.SampleCmpLevelZero(uv + float2(-taps.y, taps.x), z));
    return lerp(1.0, visibility, 0.81 * g.grassShadowStrength * fade);
}

struct GrassSample {
    Footing land;
    float cover, damp;
};

GrassSample grassGround(Raster r, float2 offset) {
    r = offsetRaster(r, offset);
    GrassSample s;
    s.land = footing(r);
    s.damp = 0;
    s.cover = 1 - smoothstep(0.75, 1.15, length(s.land.slope));
    if (s.cover > 0) {
        Shares bare = sharesAt(r.lattice, r.layer);
        s.damp = bare.damp;
        if (s.land.clearance == s.land.z && bare.salt == 0 && s.land.z > 0) s.land.clearance = 2;
        s.cover *= smoothstep(0.065, 0.29, s.land.clearance + 0.015)
                 * (1 - bare.salt * (1 - smoothstep(0.35, 1.5, s.land.z)));
        // Soil lies on level rock.
        float rock = bare.rock * smoothstep(0.65, 1.05, length(s.land.slope));
        s.cover *= saturate(1.0 - 1.30 * (rock + bare.sand + bare.snow + bare.earth + bare.ice));
    }
    return s;
}

struct GrassPatch {
    Raster terrain;
    int2 patchId;
    float density, tallScale, forest;
    float heads; // Share of its blades that bear seed.
    float needled; // How much of the litter is needles.
    float cured; // How far its blades are dead.
    float3 colBase;
    float flowerChance;
    float3 colTip;
    float snow;
    float3 sunLit;
    uint flowerSet; // The tint id whose petals the patch grows.
    float3 skyLit, bounce;
};

struct GrassPayload {
    GrassPatch patches[16];
    uint ends[16];
};

groupshared GrassPayload s_grass;

// Limit work on foreshortened ground. Even at grazing angles the tips break the skyline.
float grassBudget(float dist, float altitude, float shade) {
    float cosine = max(0.18, altitude / max(1, dist));
    float area = clamp(0.025 * cosine / (g.pixelAngle * g.pixelAngle), 8600, 14400);
    float budget = lerp(14400, area, smoothstep(14, 26, dist)) / max(1.0, dist * dist);
    return clamp(budget, 3.0, GRASS_BATCHES) * (1 - lerp(0.62, 0.85, smoothstep(6, 16, dist)) * shade);
}

void meadowPalette(inout GrassPatch p, BiomeBlend b, float temp, float rain, float damp, float2 fed, float2 broad, float2 mid) {
    Sward sward = swardAt(b, temp, rain, damp, fed);
    p.colBase = sward.colours.base;
    p.colTip = sward.colours.tip;
    p.tallScale = sward.tall;
    p.density = sward.close;
    p.cured = b.cured.share;
    // Each patch bears the flowers of one of the biomes around it.
    float pick = 0.01 + 0.98 * smoothstep(0.23, 0.77, mid.y);
    p.flowerChance = 0.92 * smoothstep(0.44, 0.95, rain) * smoothstep(-2.0, 4.0, temp);
    for (uint i = 0; i < 4 && b.biomes.weight[i] > 0; i++) {
        float w = b.biomes.weight[i];
        p.flowerChance *= lerp(1.0, looks[b.biomes.id[i]].grass.flowers, w);
        if (pick >= 0 && pick < w) p.flowerSet = b.biomes.id[i];
        pick -= w;
    }
    // Buttercups stand in drifts of their own.
    if (p.flowerSet == BIOME_BROADLEAF && broad.y + 0.28 * (mid.x - GRAIN.x) > 0.54) p.flowerSet = TINT_SPRING;
    if (temp < -1) p.flowerSet = BIOME_TUNDRA;
}

uint prepareGrassPatch(int2 patchId, out GrassPatch p) {
    p = (GrassPatch)0;
    float size = patchGrid.size;
    float2 xy = patchGrid.snapOffset + (float2(patchId) + 0.5) * size;
    if (dot(xy, xy) > patchGrid.range * patchGrid.range) return 0;
    p.terrain = patchRaster(patchGrid.baseCell + patchId * patchGrid.patchCells);
    if (p.terrain.layer < 0) return 0;
    GrassSample ground = grassGround(p.terrain, 0.5 * size);
    float3 center = float3(xy, ground.land.z - g.eye.z);
    float dist = length(center);
    if (dist > patchGrid.range) return 0;
    if (patchGrid.cast != 0) {
        if (any(abs(grassSunSpace(center).xy) > 1.55)) return 0;
    } else if (!sphereVisible(center, 2.6)) return 0;

    // A wet centre doesn't rule out a dry bank crossing the patch.
    if (ground.cover == 0 && dist > 14) {
        if (ground.land.clearance < -1.5) return 0;
        float cover = 0;
        [unroll] for (uint i = 0; i < 4; i++) {
            float2 corner = 0.125 + 0.75 * float2(i & 1, i >> 1);
            cover += grassGround(p.terrain, corner * size).cover;
        }
        if (cover == 0) return 0;
    }

    float3 world = worldAt(center);
    BiomeBlend bio = biomeAt(center, grain(world, 2048, 0));
    GroundLook look = groundLook(bio);
    p.patchId = patchId;
    Climate climate = climateAt(center.xy, world.z);
    int2 cell = patchGrid.baseCell + patchId * patchGrid.patchCells;
    Ground land = groundAt(rasterOfCell(cell, 0, RANGE_LEVEL));
    land.fed = feeding(land, world.z);
    land.height = world.z;
    land.fall = groundAt(rasterOfCell(cell, 0, FOREST_LEVEL)).tilt;
    float2 broad = grain(world, 512, 0), mid = grain(world, 128, 0);
    meadowPalette(p, bio, climate.temperature, keptRain(climate, look), ground.damp, fedAt(land, climate.temperature, look, fedDrift(world, 0)), broad, mid);
    if (p.density < 0.04) return 0;
    Forest wood = nearbyForest(center.xy);
    p.forest = smoothstep(0.09, 0.77, wood.density);
    p.needled = needleShare(look.needles, center.xy, climate.temperature);
    float wet = smoothstep(0.37, 0.82, ground.damp);
    p.tallScale *= (0.69 + 0.71 * ground.damp) * (1 - 0.61 * p.forest);
    p.colTip *= lerp(float3(1.12, 1.03, 0.88), float3(0.92, 0.94, 0.76), wet);
    p.density *= 0.43 + 0.57 * smoothstep(0.06, 0.45, ground.damp);
    p.density *= 1 - 0.8 * matsOf(world.xy, (1 - p.forest) * max(heath(climate, look), garrigue(bio, climate, look)), length(land.tilt), 0, 0);
    p.heads = 0.07 * smoothstep(0.3, 0, p.forest) * (1 - 0.8 * look.swept);
    p.flowerChance *= (1 - smoothstep(0.04, 0.47, wood.density)) * (1 - 0.65 * wet) * inFlower(center);
    if (dist > 28 || p.flowerChance < 0.02) p.flowerChance = 0;
    if (patchGrid.cast == 0) {
        Light light = lightAt(center, 1);
        Precipitation fall = precipitation(center.xy, climate);
        p.snow = 0.55 * settled(fall.snow);
        p.colBase *= 1 - 0.38 * fall.wet;
        p.colTip *= 1 - 0.23 * fall.wet;
        p.sunLit = light.sun;
        float3 below = reliefLight(light, reliefAt(underfoot(center)), float3(0, 0, 1));
        Ambient ambient = { 1, 0 };
        p.bounce = underCanopy(light, wood, 0, 1, ambient, center, forestFloor(wood.density), below);
        p.skyLit = light.sky;
    }
    uint batches = uint(ceil(grassBudget(max(0.0, dist - size), abs(center.z) + size, p.forest)));
    return batches + (p.flowerChance > 0 ? STEM_BATCHES : 0);
}

[shader("amplification")]
[numthreads(16, 1, 1)]
void grassTask(uint3 group : SV_GroupID) {
    uint thread = WavePrefixCountBits(true);
    int2 patchId = spiralTile(group.xy) * 4 + int2(thread & 3, thread >> 2) - 2;
    GrassPatch patch;
    uint count = prepareGrassPatch(patchId, patch);
    s_grass.patches[thread] = patch;
    // Store cumulative ends, independent of how many meshlets each patch emits.
    s_grass.ends[thread] = WavePrefixSum(count) + count;
    DispatchMesh(WaveActiveSum(count), 1, 1, s_grass);
}

struct GrassVertex {
    float4 position : SV_Position;
    float3 rel : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float3 colour : TEXCOORD2;
    float2 uv : TEXCOORD3; // Across the strip, and its height on the plant.
    nointerpolation float3 sunLit : TEXCOORD4;
    nointerpolation float3 skyLit : TEXCOORD5;
    float2 moved : TEXCOORD6; // Pixels to where the frame before had it.
    nointerpolation float3 bounce : TEXCOORD7;
    nointerpolation float snow : TEXCOORD8;
    nointerpolation float translucency : TEXCOORD9;
    nointerpolation uint lamina : TEXCOORD10; // `BROAD` and its scan on a broad leaf, and two on a head of seed.
    nointerpolation float laid : TEXCOORD11; // How far the wind lays the sward.
};

// The head of a flowering stem. The first three index a tint's petal colours.
enum Head { daisy, cup, star, oat, timothy }

uint petalCount(Head head) {
    switch (head) {
    case Head.daisy: return 11;
    case Head.cup: return 4;
    case Head.star: return 8;
    default: return 0;
    }
}

struct Tuft {
    float3 foot, stand;
    float2 slope;
    float3 lee, up; // The plane in which the wind turns it: along the ground, and away from it.
    float2 laid; // How far it does, now and in the frame before.
    float distance, fade, bank, open;
    float litter; // Share of the tufts that are fallen leaves.
    float low; // How far a steep or dry place keeps the sward down to a mat.
    float core, pressed; // Height of the tussock, and pressure from a footfall.
    float2 splay; // Away from the middle of the clump it grows in.
    uint seed;
    Head head;
};

// How far the wind lays a tuft now and laid it in the frame before. Each answers a little late, and swings back past its rest
// once the gust lets go of it.
float2 tuftLaid(float2 p, float exposure, float flex, uint seed) {
    if (dot(g.wind, g.wind) < 1e-8) return 0;
    float lag = 0.05 + 0.21 * flex + 0.15 * unit8(seed);
    float cycles = 1130 + (seed >> 16 & 255) - round(510 * flex), phase = unit8(seed >> 24) * (2 * PI);
    float2 travel = downwind(g.wind) * GUST_PACE;
    float2 q = onTheWind(p) + lag * travel;
    float3 tract = windTract(q);
    exposure *= (0.75 + 0.5 * unit8(seed >> 8)) * (0.54 + 0.61 * flex);
    float2 rest = laidBy(exposure * windLoad(gustAt(q, tract, g.time)));
    bool moving = patchGrid.cast == 0 && g.history != 0 && g.timeStep > 0;
    if (moving)
        rest.y = laidBy(exposure * windLoad(gustAt(q + g.timeStep * travel, tract, g.previousTime)));
    // The change of load over half a swing drives the rebound, even when the clock is scrubbed.
    float halfSwing = (0.5 * ANIMATION_PERIOD) / cycles;
    float earlier = laidBy(exposure * windLoad(gustAt(q + halfSwing * travel, tract, g.time - halfSwing)));
    float2 swing = sin(float2(phaseAt(g.time, cycles), phaseAt(moving ? g.previousTime : g.time, cycles)) + phase);
    return rest + (rest - earlier) * (0.10 + 0.18 * swing) + 0.09 * rest * swing;
}

Tuft grassTuft(GrassPatch patch, uint batch, uint lane, bool flower) {
    Tuft t = (Tuft)0;
    uint root = lane & (flower ? ~15u : ~3u);
    int2 cell = patchGrid.baseCell + patch.patchId * patchGrid.patchCells;
    uint key = uint(cell.x) * 73856093u ^ uint(cell.y) * 19349663u;
    uint id = batch * GRASS_BLADES + root;
    t.seed = hash(key ^ ((flower ? id / 2 + 1 : id) * 83492791u));
    float size = patchGrid.size;
    float2 offset = float2(unit16(t.seed), unit16(t.seed >> 16));
    if (!flower) {
        // A shifted, jittered R2 sequence spreads even the shortest prefix over the patch.
        float3 shift = unpackSeed(hash(key ^ GOLDEN_HASH));
        float2 step = float2(0.754877666, shift.z < 0.5 ? 0.569840291 : -0.569840291);
        offset = frac(shift.xy + (id / 4) * step + (offset - 0.5) * 0.018);
    }
    offset *= size;
    // Sheet metres, as those of the noise and the tussocks.
    float2 origin = float2(cell & (int(LAYOUT_DETAIL_PERIOD / FINE_CELL) - 1)) * FINE_CELL;
    GrassSample ground = (GrassSample)0;
    if (lane == root) {
        float2 world = origin + offset / g.scale;
        float3 broad = noiseVolume.SampleLevel(float3(world / 16, dot(world, float2(3, 7)) / LAYOUT_DETAIL_PERIOD), 0).xyz;
        if (!flower) {
            // Broad drifts gather into the same half-metre tussocks as the turf. Sample the soil after both pulls.
            float2 drift = broad.xz - float2(GRAIN.x, 0.5);
            offset += 0.34 * drift;
            Tussocks tussock = tussocks(origin + offset / g.scale, 11, 1, 0, 0);
            offset -= 0.043 * tussock.slope;
            t.splay = 0.34 * tussock.slope - 0.40 * drift;
            t.core = tussock.rise;
        }
        ground = grassGround(patch.terrain, offset);
        float3 local = float3(origin + offset / g.scale, ground.land.z);
        t.stand = noiseVolume.SampleLevel(local / 8 + broad * 0.24, 0).xyz;
        t.open = openAt(patch.terrain.lattice + offset / patch.terrain.cell, patch.terrain.layer);
        float2 steps = offset / (FINE_CELL * g.scale);
        int2 there = cell + int2(floor(steps));
        float3 at = float3(patchGrid.snapOffset + patch.patchId * size + offset, ground.land.z - g.eye.z);
        ground.cover *= 1 - smoothstep(0.2, 0.7, runnelBy(at, rasterOfCell(there, frac(steps), FOREST_LEVEL), rasterOfCell(there, frac(steps), RANGE_LEVEL)).cut);
    }
    offset = WaveReadLaneAt(offset, root);
    t.splay = WaveReadLaneAt(t.splay, root);
    t.core = WaveReadLaneAt(t.core, root);
    float2 xy = patchGrid.snapOffset + patch.patchId * size + offset;
    float4 surface = WaveReadLaneAt(float4(ground.land.slope, ground.land.z, ground.cover), root);
    t.stand = WaveReadLaneAt(t.stand, root);
    t.open = WaveReadLaneAt(t.open, root);
    float damp = WaveReadLaneAt(ground.damp, root);
    t.bank = smoothstep(0.61, 0.94, damp);
    t.slope = surface.xy;
    t.up = normalize(float3(-t.slope, 1));
    t.low = smoothstep(-0.10, 0.25, 0.9 * length(t.slope) - 0.7 * damp + 0.6 * (t.stand.y - 0.5));
    t.foot = float3(xy, surface.z - g.eye.z - 0.018);
    t.distance = length(t.foot);
    float density = surface.w * patch.density;
    t.litter = 0.87 * patch.forest;
    uint random = hash(t.seed);
    if (flower) {
        bool seedHead = batch >= BLOOM_BATCHES;
        float cluster = seedHead ? t.stand.y : t.stand.z;
        density *= patch.flowerChance * (seedHead ? 0.09 + 0.91 * smoothstep(0.30, 0.66, cluster) : 1.7 * smoothstep(0.46, 0.62, cluster));
        t.fade = 1 - smoothstep(17, 26, t.distance);
        // Each drift is mostly of one kind.
        float form = t.stand.x + 0.14 * (unit8(random) - 0.5);
        if (seedHead) t.head = form < 0.52 ? Head.oat : Head.timothy;
        else t.head = form < 0.39 ? Head.star : form < 0.57 ? Head.daisy : Head.cup;
        if (!seedHead && lane - root >= petalCount(t.head) + 4) t.fade = 0;
    } else {
        // Keep a stable prefix of the same tufts. Fade each outgoing tuft before dropping its meshlet.
        float budget = grassBudget(t.distance, abs(t.foot.z), patch.forest);
        float rank = batch + unit16(random);
        t.fade = batch == 0 ? 1 : saturate(6 * (1 - rank / budget));
        t.fade *= 1 - smoothstep(patchGrid.range - 20, patchGrid.range, t.distance);
        density *= lerp(0.21 + 0.79 * smoothstep(0.19, 0.51, t.stand.x), 1.5, t.low);
    }
    if (unit16(random >> 16) >= density) t.fade = 0;
    if (lane == root && t.fade > FAINTEST) {
        // The wind leans on a slope that faces it, and trees break it.
        float2 wind = windward();
        float exposure = (1 - 0.7 * patch.forest) * clamp(1 + 1.2 * dot(t.slope, wind), 0.4, 1.8);
        float flex = flower ? 1 : saturate(patch.tallScale * (0.50 + 0.48 * t.stand.x + 0.24 * t.core) * (1 - 0.72 * t.low));
        float2 weather = float2(cell & (int(LAYOUT_CLOUD_PERIOD / FINE_CELL) - 1)) * FINE_CELL + offset / g.scale;
        t.laid = tuftLaid(weather, exposure, flex, hash(t.seed ^ 0x2545f491u));
        if ((g.splashing & LAYOUT_SPLASH_TRACKS) != 0 && t.distance < 0.48 * LAYOUT_WET_SPAN) {
            Track track = trackAt(t.foot, t.distance * g.pixelAngle);
            t.pressed = smoothstep(0.002, 0.064, track.deep) * (1 - smoothstep(0.38, 0.48, t.distance / LAYOUT_WET_SPAN));
            // The rim of a boot pushes blades out to either side.
            float2 push = lerp(wind, track.slope + t.stand.xy - GRAIN, t.pressed);
            if (dot(push, push) > 1e-6) wind = push;
        }
        t.lee = normalize(float3(wind, dot(wind, t.slope)));
    }
    t.lee = WaveReadLaneAt(t.lee, root);
    t.laid = WaveReadLaneAt(t.laid, root);
    t.pressed = WaveReadLaneAt(t.pressed, root);
    return t;
}

struct GrassStrip {
    float3 root, rise, bend;
    float3 side, twist;
    float3 normal, tipNormal;
    float3 base, tip;
    float give; // How far it yields to the wind, against a blade.
    float translucency;
    float attachment; // Where along a stem it sits, whose `stem` and `stoop` are as `rise` and `bend`.
    float3 stem, stoop, offset;
    bool lamina, head;
};

GrassStrip meadowBlade(GrassPatch p, Tuft t, uint blade) {
    uint seed = hash(t.seed ^ ((blade + 1) * GOLDEN_HASH));
    float3 r = unpackSeed(seed);
    float3 tuft = unpackSeed(hash(t.seed ^ 0x514e3d5bu));
    float lush = smoothstep(0.24, 0.74, t.stand.x);
    float sedge = smoothstep(0.30, 0.72, t.stand.z + t.bank * 0.21 + 0.35 * (tuft.x - 0.5));
    float cure = max(smoothstep(0.49, 0.77, t.stand.y + (0.5 - lush) * 0.23), 0.9 * t.low);
    bool litter = tuft.y < t.litter;
    bool needles = litter && r.x < p.needled;
    bool leaf = litter || tuft.y > 0.92 - 0.20 * smoothstep(0.35, 0.74, t.stand.y);
    bool straw = !leaf && r.z < 0.044 + 0.21 * cure + 0.055 * (1 - tuft.x) + 0.08 * t.bank;
    bool head = !leaf && !straw && unit8(seed >> 21) < p.heads * (0.5 + t.stand.z) * (1 - 0.85 * t.low);
    bool fallen = litter || (straw && r.x < 0.72);
    float angle = tuft.z * (2 * PI) + blade * 2.4 + 0.85 * (r.y - 0.5);
    float2 dir = unitVector(angle);
    dir = normalize(dir + 1.5 * t.splay + 1e-4);
    float2 side = float2(-dir.y, dir.x);
    // Young blades stand inside the fan. The old outer leaves arch down and cure first.
    float age = (blade + r.x) * 0.25;
    float2 spread = dir * (leaf ? 0.008 : 0.005 + 0.031 * age) * (1 - 0.48 * t.bank);
    if (litter) spread = dir * (0.018 + 0.138 * r.z);
    float tall = p.tallScale * (0.49 + 0.60 * lush) * (0.74 + 0.53 * tuft.x) * (0.94 + 0.41 * t.core);
    float h = lerp(0.15 + 0.26 * r.x, 0.26 + 0.36 * r.x, sedge);
    float width = lerp(0.0030, 0.0058, sedge) * (0.52 + 1.15 * r.y * r.y);
    // The blades of a mat spread close to the ground.
    width *= 1 + 0.5 * t.low;
    float lean = lerp(0.58, 0.19, sedge) + 0.63 * r.y + 0.35 * t.low;
    float3 tip = p.colTip * lerp(float3(1.17, 1.04, 0.86), float3(0.87, 0.98, 0.96), sedge);
    // Neighbouring tufts are seldom of one species.
    tip *= lerp(float3(1.13, 1.03, 0.82), float3(0.82, 0.98, 1.04), tuft.x);
    float3 base = p.colBase;
    if (leaf) {
        // Whole leaves lie among fragments and twigs.
        bool twig = litter && tuft.y < 0.10, scrap = litter && r.y < 0.42;
        h = litter ? (twig ? 0.13 + 0.16 * r.x : 0.052 + 0.058 * r.x) * (scrap ? 0.55 : 1) : 0.11 + 0.13 * r.x;
        width = twig ? 0.0022 : litter ? 0.011 + 0.011 * tuft.x : 0.012 + 0.015 * tuft.x;
        lean = 0.61 + 0.56 * r.y;
        // Broad leaves stay greener than the blades, until they wither.
        base *= lerp(float3(0.62, 0.88, 0.86), float3(0.72, 0.62, 0.56), p.cured);
        tip *= lerp(float3(0.60, 0.84, 0.82), float3(0.70, 0.60, 0.54), p.cured) * (1 - 0.45 * p.forest);
        if (litter) {
            tip = lerp(float3(0.042, 0.030, 0.019), lerp(float3(0.150, 0.092, 0.044), float3(0.190, 0.152, 0.092), unit8(seed >> 11)), r.z * r.z);
            if (twig) tip = float3(0.062, 0.050, 0.038);
            base = tip * 0.68;
            if (needles) {
                width *= 0.15;
                h *= 0.71;
                lean = 1;
            }
        }
    } else if (straw) {
        h = fallen ? 0.20 + 0.27 * r.x : 0.48 + 0.22 * r.y;
        lean = fallen ? 0.95 + 0.15 * r.y : 0.30 + 0.55 * r.x;
        width *= fallen ? 1.46 : 0.86;
        base = float3(0.100, 0.076, 0.034);
        tip = lerp(float3(0.170, 0.128, 0.062), float3(0.36, 0.285, 0.155), tuft.z);
    } else {
        h *= 0.72 + 1.65 * age * (1 - age);
        lean = min(1.40, lean * (0.48 + 0.94 * age) + 0.10 * age);
        tip = lerp(tip, float3(0.250, 0.214, 0.130), cure * (0.10 + 0.54 * age));
    }

    float headWidth = 0;
    if (head) {
        // Fog, foxtail, meadow grass and bent. Each tuft bears one kind.
        static const float3 SEED[4] = { float3(0.42, 0.335, 0.30), float3(0.25, 0.28, 0.165), float3(0.47, 0.41, 0.26), float3(0.35, 0.235, 0.20) };
        static const float2 FORM[4] = { float2(0.0034, 0.66), float2(0.0021, 0.74), float2(0.0040, 0.80), float2(0.0027, 0.58) };
        uint kind = uint(3.99 * saturate(0.5 + 1.6 * (t.stand.y - 0.5) + 0.5 * (tuft.y - 0.5)));
        h = FORM[kind].y * (0.84 + 0.40 * r.x);
        lean = 0.10 + 0.30 * r.y;
        width = 0.0011;
        headWidth = (FORM[kind].x * (0.75 + 0.5 * r.x) + 0.00030 * t.distance) * t.fade;
        base = p.colBase;
        tip = lerp(SEED[kind], tip, 0.12) * (0.80 + 0.35 * r.z);
    }

    float fade = t.fade;
    h *= (litter ? 0.86 : head ? tall : tall * lerp(1, 0.28, t.low)) * fade;
    float distant = smoothstep(12, 40, t.distance);
    // As ribbons thin to one triangle, turn their widths part way across the view. Roots stay put.
    float2 sight = t.foot.xy / max(1, t.distance);
    side = normalize(side - sight * (0.70 * distant * dot(side, sight)));
    width = (width + min(0.00038, 0.51 * g.pixelAngle) * t.distance * distant) * fade;
    float2 sway = dir * lean;
    float3 up = normalize(float3(-t.slope * 0.35, 1));
    float splay = fallen ? 0.82 : leaf ? 0.38 : 0.10;
    float lift = litter ? 0.10 + 0.34 * r.x * r.x : fallen ? 0.23 + 0.36 * r.y : 1;
    float drop = fallen ? lift * (0.70 + 0.29 * r.z) : lean * lean * (leaf ? 0.63 : 0.46);
    float3 along = float3(sway, dot(sway, t.slope) * (fallen ? 1 : 0.55));
    float3 across = float3(side, dot(side, t.slope)) * width;
    float tint = (0.78 + 0.37 * tuft.y) * (0.83 + 0.31 * r.x) * (0.83 + 0.36 * t.stand.y);

    GrassStrip s = (GrassStrip)0;
    s.lamina = leaf && !needles;
    s.head = head;
    s.root = t.foot + float3(spread, dot(spread, t.slope) + (litter ? 0.017 : fallen ? 0.012 : 0));
    s.rise = h * (up * lift + along * splay);
    s.bend = h * (along * (1 - splay) - up * drop);
    s.side = across;
    float twist = (r.y - 0.5) * (leaf ? 0.76 : 1.24);
    s.twist = across * (leaf ? 1.12 : straw && !fallen ? 0.76 : 0.46)
            + float3(dir, dot(dir, t.slope) - lean) * (twist * width);
    if (head) s.twist = float3(side, dot(side, t.slope)) * headWidth;
    s.normal = normalize(float3(-dir * (fallen ? 0.22 : 0.78) - t.slope * 0.35, 0.59));
    float3 face = cross(s.rise + 2 * s.bend, s.twist);
    s.tipNormal = normalize(face * rsqrt(max(dot(face, face), 1e-18)) + t.up * 0.65);
    s.base = base * tint;
    s.tip = tip * tint;
    s.give = litter ? 0 : fallen ? 0.08 : (leaf ? 0.5 : head ? 1.15 : 0.8 + 0.32 * age) * lerp(0.84, 1.12, r.z);
    s.translucency = fallen ? 0.12 : straw || unit8(seed >> 13) < p.cured ? 0.20 : leaf ? 0.34 : 0.57;
    if (!litter) {
        // Single blades sink into the tone of their sward before they are few enough to count.
        float merged = 0.85 * smoothstep(20, 62, t.distance);
        // Seed heads veil it in a pale haze.
        float3 sward = lerp(0.5 * (p.colBase + p.colTip), float3(0.24, 0.20, 0.135), 0.7 * p.heads);
        s.base = lerp(s.base, sward, merged);
        s.tip = lerp(s.tip, sward, merged);
    }
    return s;
}

// Each half-wave grows one flowering stem or seed head, whose parts sit along the same quadratic stalk.
GrassStrip meadowFlower(GrassPatch p, Tuft t, uint part) {
    float3 r = unpackSeed(hash(t.seed ^ 0x51363dabu));
    float2 dir = unitVector(r.x * (2 * PI));
    float2 side = float2(-dir.y, dir.x);
    uint petals = petalCount(t.head);
    bool grainHead = petals == 0;
    float h = (0.43 + 0.29 * r.y + (grainHead ? 0.11 : 0)) * p.tallScale * (0.79 + 0.32 * t.stand.x) * t.fade;
    float3 rise = float3(dir * 0.09 - t.slope * 0.22, 1) * h;
    float3 bend = float3(dir * (0.08 + 0.17 * r.z) , -0.035) * h;
    GrassStrip s = (GrassStrip)0;
    s.root = t.foot;
    s.give = 0.9;
    if (part == 0) {
        s.rise = rise;
        s.bend = bend;
        s.side = float3(side * (0.0024 + 0.00019 * t.distance) * t.fade, 0);
        s.twist = s.side * 0.80 + float3(dir * (0.001 * t.fade), 0);
        s.normal = normalize(float3(-dir, 0.4));
        s.tipNormal = normalize(float3(-dir * 0.55, 1));
        s.base = p.colBase;
        s.tip = p.colTip * 0.75;
        s.translucency = 0.32;
        return s;
    }

    s.stem = rise;
    s.stoop = bend;
    bool flag = part >= (grainHead ? 14 : petals + 2);
    if (flag || grainHead) {
        float jitter = unit8(hash(t.seed + part));
        float2 radial = unitVector(2.40 * part + 6.28 * r.x);
        float3 transverse = float3(-radial.y, radial.x, 0);
        bool oat = t.head == Head.oat;
        float f = (part - 1 + 0.32 * jitter) / 13.0;
        float at = flag ? (1.0 + (part & 1)) / STEM_SEGMENTS : 1 - (1 - f) * (oat ? 0.28 : 0.16);
        float3 axis = normalize(rise + 2 * at * bend);
        s.attachment = at;
        s.normal = normalize(float3(-radial, 0.65));
        s.tipNormal = normalize(s.normal + float3(0, 0, 1.3));
        if (flag) {
            float size = h * (0.13 + 0.10 * jitter);
            s.rise = (axis * 0.85 + float3(radial, 0) * 0.52) * size;
            s.bend = (float3(radial * 0.48, -0.69)) * size;
            s.side = transverse * (size * 0.023);
            s.twist = transverse * (size * (grainHead ? 0.035 : 0.067));
            s.base = p.colBase * 1.6;
            s.tip = p.colTip;
            s.translucency = 0.43;
        } else {
            // Open oat panicles droop under grain. Timothy spikelets hug their axis.
            float size = h * (0.80 + 0.36 * jitter) * (oat ? 0.12 - 0.07 * f : 0.046);
            float width = t.fade * (0.001 + t.distance * 0.00014);
            s.rise = (axis + float3(radial * (oat ? 0.31 : 0.10), 0)) * size;
            s.bend = float3(radial * (oat ? 0.42 : 0.13), oat ? -0.72 : -0.08) * size;
            s.side = transverse * width * (oat ? 0.46 : 2.0);
            s.twist = transverse * width * (oat ? 4.9 : 2.9);
            s.base = lerp(p.colTip, float3(0.24, 0.13, 0.024), 0.45);
            s.tip = lerp(float3(0.32, 0.27, 0.084), float3(0.62, 0.44, 0.16), jitter);
            s.translucency = 0.48;
        }
        return s;
    }
    s.attachment = 1;
    float radius = (0.020 + 0.017 * r.z) * (t.head == Head.cup ? 0.82 : 1) * t.fade;
    float3 normal = normalize(float3(dir * (0.32 + 0.66 * r.z), 1));
    float3 u = float3(side, 0);
    float3 v = cross(normal, u);
    s.normal = normal;
    s.translucency = 0.94;
    float3 petal = looks[TINTS + p.flowerSet].petals[t.head];
    // A poppy is black at its heart.
    bool poppy = petal.r > 8 * petal.g;
    if (part == 1) {
        s.offset = u * (-0.25 * radius);
        s.rise = (u * 0.56 + normal * 0.53) * radius;
        s.bend = normal * (-0.53 * radius);
        s.side = v * (0.16 * radius);
        s.twist = v * (0.34 * radius);
        s.tipNormal = normal + 0.25 * u;
        s.base = poppy ? float3(0.16, 0.042, 0.005) : float3(0.74, 0.26, 0.009);
        s.tip = s.base * 1.37;
    } else {
        float jitter = unit8(hash(t.seed + part));
        float2 turn = unitVector(part * (2 * PI / petals) + 0.14 * jitter);
        float3 radial = u * turn.x + v * turn.y;
        float3 across = (v * turn.x - u * turn.y) * radius;
        // Two petals of a cup stand inside the other two.
        float cup = t.head == Head.cup ? 0.78 + 0.5 * (part & 1) : t.head == Head.daisy ? 0.16 : 0.34;
        s.rise = radius * (radial * (0.80 + 0.38 * jitter) - normal * 0.07);
        s.bend = normal * (radius * (cup + 0.20 * jitter));
        s.side = across * 0.07;
        s.twist = across * (t.head == Head.cup ? 0.74 + 0.3 * jitter : t.head == Head.daisy ? 0.23 : 0.34);
        s.tipNormal = normal - radial * (cup + 0.12);
        s.tip = petal * (0.66 + 0.24 * jitter);
        s.base = s.tip * (poppy ? float3(0.10, 0.03, 0.03) : float3(0.73, 0.62, 0.52));
    }
    return s;
}

// The turn that the wind gives a piece of stem, and by how many radians more for each unit that it lays it further.
struct Turn { float cs, sn, rate; };

// Full of wind, all stream towards the lee close to the ground. `way` is where the piece points without any.
Turn leeTurn(Tuft t, float3 way, float laid, float share) {
    Turn turn;
    // A footfall creases even the stiff sheath at the base.
    turn.rate = lerp(share, 1, 0.90 * t.pressed) * (1.45 + 0.06 * t.pressed - atan2(dot(way, t.lee), dot(way, t.up) + 1e-9));
    sincos(laid * turn.rate, turn.sn, turn.cs);
    return turn;
}

// A vector so turned, and how it changes as the wind lays it further.
struct Leaned { float3 now, change; };

Leaned leaned(Tuft t, float3 v, Turn turn) {
    float a = dot(v, t.lee), b = dot(v, t.up);
    float along = a * turn.cs + b * turn.sn, high = b * turn.cs - a * turn.sn;
    Leaned l = { v + t.lee * (along - a) + t.up * (high - b), turn.rate * (t.lee * high - t.up * along) };
    return l;
}

// Stems yield most at the foot, and pass on what they yield.
float yielded(float t) { return t * (2 - t); }

// From the foot of a stem to a share `end` of its length. Its pieces turn and never stretch, so it goes down as it goes along.
Leaned stemTo(Tuft t, float3 rise, float3 bend, float laid, float end) {
    Leaned sum = {};
    [unroll] for (int k = -1; k <= 1; k += 2) {
        float u = end * (0.5 + 0.288675 * k);
        float3 way = rise + 2 * u * bend;
        Leaned l = leaned(t, way, leeTurn(t, way, laid, yielded(u)));
        sum.now += 0.5 * end * l.now;
        sum.change += 0.5 * end * l.change;
    }
    return sum;
}

Leaned mixed(Leaned a, Leaned b, float t) {
    Leaned l = { lerp(a.now, b.now, t), lerp(a.change, b.change, t) };
    return l;
}

// The top of a stem, or the point between two of its drawn knots that carries a petal or grain.
struct Blown { Leaned at; Turn turn; };

Blown stemAnchor(Tuft t, GrassStrip s, float laid) {
    Blown b = {};
    if (s.attachment == 0) {
        b.at = stemTo(t, s.rise, s.bend, laid, 1);
        return b;
    }
    float knot = s.attachment * STEM_SEGMENTS, first = floor(knot);
    b.at = stemTo(t, s.stem, s.stoop, laid, first / STEM_SEGMENTS);
    if (first < knot) b.at = mixed(b.at, stemTo(t, s.stem, s.stoop, laid, (first + 1) / STEM_SEGMENTS), knot - first);
    b.turn = leeTurn(t, s.stem + 2 * s.attachment * s.stoop, laid, yielded(s.attachment));
    return b;
}

Blown blownTo(Tuft t, GrassStrip s, Blown anchor, float v, float straight, float laid) {
    Blown b = {};
    b.turn.cs = 1;
    if (s.attachment > 0) {
        b = anchor;
        Leaned own = leaned(t, s.offset + v * s.rise + v * v * s.bend, b.turn);
        b.at.now += own.now;
        b.at.change += own.change;
    } else if (v > 0) {
        b.turn = leeTurn(t, s.rise + 2 * v * s.bend, laid, yielded(v));
        b.at.now = v * anchor.at.now;
        b.at.change = v * anchor.at.change;
        if (straight < 1 && v < 1) b.at = mixed(stemTo(t, s.rise, s.bend, laid, v), b.at, straight);
    }
    b.at.now += s.root;
    return b;
}

// Marks a strip that bears a scanned leaf, whose number follows.
static const uint BROAD = 4;

// How wide a strip of three pieces is for such a leaf.
float broadness(float t) { return min(min(0.10 + 2.6 * t, 0.967), 2.9 * (1 - t)); }

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(GRASS_BLADES, 1, 1)]
void grassMesh(uint3 group : SV_GroupID, in payload GrassPayload p,
               out vertices GrassVertex vertices[GRASS_BLADES * 7],
               out indices uint3 triangles[GRASS_BLADES * 5]) {
    uint lane = WaveGetLaneIndex();
    uint batch;
    GrassPatch patch = p.patches[payloadSlot(p.ends, group.x, batch)];
    bool flower = patch.flowerChance > 0 && batch < STEM_BATCHES;
    if (!flower && patch.flowerChance > 0) batch -= STEM_BATCHES;
    Tuft tuft = grassTuft(patch, batch, lane, flower);
    bool alive = tuft.fade > FAINTEST;
    uint index = WavePrefixCountBits(alive);
    uint live = WaveActiveCountBits(alive);
    float lod = WaveReadLaneFirst(tuft.distance * (0.84 + 0.32 * unit8(tuft.seed)));
    uint segments = flower ? STEM_SEGMENTS : lod < 9 ? 3 : lod < 27 ? 2 : 1;
    uint vertexCount = 2 * segments + 1;
    uint faceCount = vertexCount - 2;
    SetMeshOutputCounts(live * vertexCount, live * faceCount);
    if (!alive) return;

    GrassStrip s = flower ? meadowFlower(patch, tuft, lane & 15) : meadowBlade(patch, tuft, lane & 3);
    bool petal = s.translucency > 0.8;
    GrassVertex vertex = (GrassVertex)0;
    float3 fold = 0;
    if (patchGrid.cast == 0) {
        fold = normalize(s.side) * (petal ? -0.36 : s.lamina ? 0.24 : 0.39);
        vertex.sunLit = patch.sunLit * tuft.open;
        vertex.skyLit = patch.skyLit;
        vertex.laid = saturate(tuft.laid.x);
        vertex.bounce = patch.bounce;
        vertex.snow = patch.snow;
        vertex.translucency = s.translucency;
        // Living leaves are ovate, and some of the fallen ones are of oak.
        uint own = tuft.seed >> 13 & 3;
        vertex.lamina = s.lamina ? BROAD + (s.translucency < 0.3 ? own : 2 + (own & 1)) : s.head ? 2 : 0;
    }
    float merge = flower ? 0 : smoothstep(6, 9, lod);
    float straight = flower ? 0 : smoothstep(17, 27, lod);
    uint first = index * vertexCount;
    float2 lay = lerp(clamp(s.give * tuft.laid, -0.12, 0.98), 0.98, tuft.pressed * saturate(4 * s.give));
    float laid = lay.x, since = lay.y - laid;
    Blown anchor = stemAnchor(tuft, s, laid);
    for (uint k = 0; k <= segments; ++k) {
        float t = float(k) / segments;
        if (petal) t += 1.35 * t * (1 - t); // Blunt at the end.
        // Bring the two inner knots together before shedding a segment.
        if (t > 0 && t < 1) t = s.head ? lerp(k == 1 ? 0.78 : 0.90, 0.88, merge) : lerp(t, 0.5, merge);
        float3 side = lerp(s.side, s.twist * (1 - straight), t);
        if (s.head) {
            // In the last triangle the two upper corners carry the ear and the point stays rooted.
            if (segments == 1) t = k == 0 ? 0.98 : 0;
            else if (k != 0) t = lerp(t, 0.98, straight);
            float width = segments == 3 && k == 1 ? lerp(0.35, 1, merge) : 1;
            side = t == 0 ? s.side * (1 - straight) : s.twist * lerp(width, 0.42, straight);
        }
        if (tuft.head == Head.cup && petal) side *= 1.45 * sqrt(1 - min(t * t, 0.96)); // Round at the lip.
        if (s.lamina) side *= lerp(1.15 * broadness(t), 1.0, straight);
        Blown middle = blownTo(tuft, s, anchor, t, straight, laid);
        Leaned aside = leaned(tuft, side, middle.turn);
        if (patchGrid.cast == 0) {
            vertex.colour = lerp(s.base, s.tip, s.head ? smoothstep(0.55, 0.80, t) : t);
            // The crowded sheaths occlude each other. A fallen tip returns to that shade.
            float clearance = dot(middle.at.now - tuft.foot, tuft.up) - 0.018 * tuft.up.z;
            float shade = (1 - smoothstep(0, 0.09 + 0.09 * tuft.core, clearance)) * (1 - straight);
            vertex.colour *= 1 - (0.26 + 0.22 * tuft.core) * shade;
            vertex.uv.y = max(s.attachment, t);
        }
        bool tip = k == segments;
        for (uint i = 0; i < (tip ? 1 : 2); ++i) {
            float edge = tip ? 0 : i == 0 ? -1 : 1;
            float3 at = middle.at.now + edge * aside.now;
            vertex.position = patchPosition(at);
            if (patchGrid.cast == 0) {
                vertex.rel = at;
                vertex.uv.x = 0.5 + 0.5 * edge;
                vertex.normal = leaned(tuft, lerp(s.normal, s.tipNormal, t) + fold * (edge * (1 - straight * t)), middle.turn).now;
                vertex.moved = windPixels(at, since * (middle.at.change + edge * aside.change));
            }
            vertices[first + 2 * k + i] = vertex;
        }
    }
    for (uint j = 0; j < faceCount; ++j) {
        uint a = first + j;
        triangles[index * faceCount + j] = uint3(a + (j & 1), a + 1 - (j & 1), a + 2);
    }
}

[shader("fragment")]
uint2 grassFragment(GrassVertex v) : SV_Target {
    float3 view = normalize(-v.rel);
    float3 normal = normalize(v.normal);
    Light light = { v.sunLit, v.skyLit, g.sun.z };
    if (any(light.sun > 0)) light.sun *= sunlitFast(v.rel, 0.08) * grassSun(v.rel);
    float height = v.uv.y;
    float translucent = v.translucency;
    bool petal = translucent > 0.8;
    float3 colour = lerp(v.colour, SNOW, v.snow * height);
    bool broad = v.lamina >= BROAD;
    if (v.lamina == 2 && height > 0.7) {
        // Spikelets stand out in pale and shaded rows.
        float row = floor(110 * height + 2 * abs(v.uv.x - 0.5));
        colour *= lerp(0.62 + 0.76 * unit8(hash(uint(row) * 7 + (v.uv.x > 0.5 ? 1 : 0))), 1, smoothstep(3, 9, length(v.rel)));
    }
    float2 uv = v.uv;
    float2 dx = ddx(uv), dy = ddy(uv);
    float span = abs(dx.x) + abs(dy.x);
    float transmission = (0.15 + 0.69 * translucent) * (0.74 + 0.36 * height);
    if (broad && dot(v.rel, v.rel) < GRASS_DETAIL * GRASS_DETAIL) {
        // The strip holds the whole scan, whose outline cuts it.
        float2 scale = float2(broadness(height), 0.94);
        uv = float2(0.5, 0.05) + float2(uv.x - 0.5, uv.y) * scale;
        uint own = v.lamina - BROAD;
        Scan scan = leafScan(own < 2, (own & 1) != 0);
        float4 sample = matColor.SampleGrad(float3(uv, scan.layer), dx * scale, dy * scale);
        float3 pigment = sample.rgb / scan.mean;
        float vein = 1 - smoothstep(0.0, 0.055, abs(uv.x - 0.5));
        float detail = 1 - smoothstep(5, 12, length(v.rel));
        if (matSurface.SampleGrad(float3(uv, scan.layer), dx * scale, dy * scale).y < 0.5 * detail) discard;
        colour *= lerp(1.0, pigment + vein * 0.36, detail);
        transmission *= lerp(1, sample.a / scan.mid * (1 - 0.26 * vein), detail);
    } else if (!broad && !petal && span < 0.42) {
        // Resolve the two sides of a folded blade only while they cover separate pixels.
        float detail = 1 - smoothstep(0.08, 0.42, span);
        float u = 2 * uv.x - 1;
        float vein = 1 - smoothstep(0.0, 0.18 + span, abs(u));
        float fibres = cos(6 * PI * u) * (1 - smoothstep(0.045, 0.14, span));
        float3 side = cross(normal, AXIS_Z);
        normal = normalize(normal + side * (detail * u * (0.32 - 0.60 * vein)));
        colour *= 1 + detail * (0.085 * fibres + 0.20 * vein + 0.26 * u * u - 0.13);
        transmission *= 1 + detail * (0.21 * u * u - 0.42 * vein);
    }
    float merged = petal ? 0 : 0.85 * smoothstep(20, 62, length(v.rel));
    // The faces of a laid sward lean back a little against the wind.
    normal = normalize(lerp(normal, normalize(float3(-0.5 * v.laid * windward(), 1)), 0.9 * merged));
    bool underside = dot(normal, view) < 0;
    if (underside) normal = -normal;
    float shown = lerp(1, swardTone(v.laid), petal ? 0 : 0.6 + 0.4 * merged);
    Foliage leaf;
    leaf.order = 1;
    leaf.through = 0;
    leaf.gloss = 0;
    leaf.scatterTint = petal ? float3(1.0, 1.0, 0.95) : (v.lamina == 2 || translucent < 0.3) ? float3(1.12, 1.02, 0.65) : LEAF_SCATTER;
    leaf.wrapBias = 0.42;
    leaf.transmission = transmission;
    leaf.roughness = petal ? 0.66 : lerp(0.50, 0.38, v.laid);
    leaf.specular = height * translucent * (underside ? 0.24 : 0.42) * (1 + 1.6 * v.laid);
    leaf.rim = pow(1.0 - saturate(dot(normal, view)), 4.0) * height * translucent * 0.09;
    leaf.directAO = lerp(lerp(0.12, 1.0, height * (0.55 + 0.45 * height)), 0.94, merged) * shown;
    leaf.skyAO = lerp(lerp(0.40, 1.0, sqrt(height)), 0.94, merged) * shown;
    float beaded = petal || dot(v.rel.xy, v.rel.xy) > 0.25 * LAYOUT_WET_SPAN * LAYOUT_WET_SPAN ? 0 : spattered(v.rel, 0.5);
    colour *= 1 - 0.35 * beaded;
    leaf.film = max(0.42 * height * drenching(g.precipitation) * (1 - g.snow), 0.55 * beaded);
    Shading x = { v.rel, view, g.sun, g.sun, g.pixelAngle * length(v.rel) };
    float3 radiance = shadeFoliage(colour, normal, normal, x, light, leaf, v.bounce);
    // Use the positive motion half's sign bit to tag pre-shaded fragments.
    float motion = packMotion(v.moved);
    return uint2(GRASS | packHalf2x16(float2(radiance.x, motion)), packHalf2x16(radiance.yz));
}
