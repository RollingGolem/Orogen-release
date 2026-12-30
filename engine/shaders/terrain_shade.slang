implementing orogen;

// Each tile bakes how much sun and sky its terrain sees past the surrounding relief.

[[vk::binding(BIND_SHADING, 0)]]
[[vk::image_format("rg8")]]
RWTexture2DArray<float2> terrainShadeOut;
[[vk::binding(BIND_SHADE, 0)]] Sampler2DArray<float2> terrainShade;

// What a probe on every eighth lattice point sees, in three images side by side: the mean over the sphere
// of the ground's diffuse exitance in units of the sun's constant, the first moment of its brightness
// along X, Y and Z, then the visible share of the sky and which way it opens. Their alphas hold along X, Y
// and Z the brightness of the ground that stands above the horizontal, as the light it sends a facing surface.
[[vk::binding(BIND_VALLEY_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2DArray<float4> valleyOut;
[[vk::binding(BIND_VALLEY, 0)]] Sampler2DArray<float4> valley;
static const int PROBES = LAYOUT_SHADE_PROBES;

[[vk::push_constant]] ConstantBuffer<Shade> shadeTile;

// The sun or the pole of the tile as a point of its lattice has it. A wide tile spans many degrees.
float3 overTile(float3 way, int2 at) { return upright(way, (at - N / 2) * shadeTile.cell); }

// The finest level whose cells are as wide as a step along a ray.
int levelFor(float reach) { return max(int(shadeTile.level - log2(reach / shadeTile.cell)), 0); }

// The sun and the sky reach a bed through its water, which takes their light where it lies.
float surfaceHeight(int2 texel, int layer) { return surfaceOf(heightTexel(texel, layer)) * MM; }

float surfaceHeight(Raster r) {
    int2 at = int2(floor(r.lattice)) + HALO;
    float4 z = float4(surfaceHeight(at, r.layer), surfaceHeight(at + int2(1, 0), r.layer), surfaceHeight(at + int2(0, 1), r.layer), surfaceHeight(at + 1, r.layer));
    return dot(z, bilinearWeights(frac(r.lattice)));
}

float terrainAlongRay(int2 start, float2 offset, int level) {
    int shift = LAYOUT_MAX_LEVEL - shadeTile.level;
    float2 aside = offset / shadeTile.cell;
    if (level == shadeTile.level) {
        // The tile's own border is exact even while the adjoining tile is still streaming.
        float2 local = ((start >> shift) - shadeTile.tile * N) + aside;
        if (all(local >= -HALO) && all(local < N + HALO)) {
            Raster r = { int(shadeTile.layer), local, shadeTile.cell, level };
            return surfaceHeight(r);
        }
    }
    float2 cells = aside * (1 << shift);
    return surfaceHeight(rasterOfCell(worldCell(start, cells), frac(cells), level));
}

// Metres of the sheet from the eye to one of the finest cells.
float2 sheetOfCell(int2 cell) {
    float2 part;
    int2 middle = cameraCell(0, part);
    return sheetOf(0) + (float2(cell - middle) - part) * FINE_CELL;
}

// The colours of the land at a cell of the tile. From then on `sheetOf` and the cells of rasters are those of its place.
BiomeBlend landAt(int2 cell) {
    s_pivotSheet = sheetOfCell(cell);
    s_pivotTurn = float2(1, 0);
    s_scale = shadeTile.cell / ldexp(FINE_CELL, LAYOUT_MAX_LEVEL - int(shadeTile.level));
    return biomeAt(0, GRAIN);
}

// Green interleaves distant sun (odd/odd) and blocker height (2 mod 4). Each grid has a half-step offset.
// Blocker heights are stored as the square root of their share of BLOCKER_RANGE metres.
static const float BLOCKER_RANGE = 512;

float blockerCode(float rise) { return sqrt(saturate(rise / BLOCKER_RANGE)); }
float blockerRise(float code) { return BLOCKER_RANGE * code * code; }

float parentShadow(float2 texel, uint spacing) {
    float2 at = texel / spacing - 0.5;
    uint3 p = stacked(spacing * uint2(at) + spacing / 2, shadeTile.parent, S);
    float4 taps = float4(terrainShadeOut[p].y, terrainShadeOut[p + uint3(spacing, 0, 0)].y,
                            terrainShadeOut[p + uint3(0, spacing, 0)].y, terrainShadeOut[p + uint3(spacing, spacing, 0)].y);
    return dot(taps, bilinearWeights(frac(at)));
}

// Lux per unit of the light that probes store. Both noon and starlight fit half floats.
static const float VALLEY_LUX = 16;

// Light on a surface from the ground above the horizontal. A slope sees none of its own plane, which
// the vector counts against it.
float3 risingLight(float3 ground, float3 rising, float3 normal) {
    float mean = luma(ground);
    float light = dot(rising, normal) + 0.5 * mean * dot(normal.xy, normal.xy);
    return ground * (max(0, light) / max(mean, 1e-9));
}

static const float3 POOL = float3(0.02, 0.04, 0.04); // What water gives back of the light from above.

// The colour of the ground at a raster cell, with the trees on it, and how it lies.
float3 groundPigment(Raster r, int2 cell, BiomeBlend land, out float3 normal) {
    int2 i = int2(r.lattice) + HALO;
    int2 a = heightTexel(i, r.layer);
    float2 dz = float2(heightTexel(i + int2(1, 0), r.layer).x, heightTexel(i + int2(0, 1), r.layer).x) - a.x;
    normal = normalize(float3(-dz * (MM / r.cell), 1));
    Shares cover = groundTexel(i, r.layer);
    if (cover.ice > 0) cover.ice *= keptIce(length(dz) * (MM / r.cell), r.cell, climateOfIce(g.rootUv + sheetOfCell(cell) / ROOT, a.x * MM));
    Raster stand = rasterOfCell(cell, 0, min(r.level, FOREST_LEVEL));
    float wood = canopy.Load(int4(stacked(int2(stand.lattice) + HALO, stand.layer, S), 0)).x;
    float3 pigment = lerp(land.pal.turfTint, pavement(land, 0.55), biomeShare(land, BIOME_DESERT));
    pigment = lerp(pigment, 0.5 * (land.rock.dark + land.rock.light), cover.rock);
    pigment = lerp(pigment, TRODDEN, cover.earth);
    pigment = lerp(pigment, land.pal.sandTint, cover.sand);
    pigment = lerp(pigment, 0.5 * (land.pal.canopyA + land.pal.canopyB), wood);
    pigment = lerp(pigment, iceColour(0.3), saturate(3 * cover.ice - 1));
    // Trees leave less than half of the snow below them in view.
    pigment = lerp(pigment, SNOW, cover.snow * (1 - 0.6 * wood));
    return levelOf(a.y) > a.x ? POOL : pigment;
}

// What the ground at a raster cell gives back of the light it receives, and of the light that its
// own surroundings returned when it was last shaded.
float3 groundExitance(Raster r, int2 cell, BiomeBlend land, float3 sun) {
    float3 normal, pigment = groundPigment(r, cell, land, normal);
    int lit = min(r.level, int(shadeTile.level) - 1);
    float open = 1;
    float3 returned = 0;
    if (lit >= 0) {
        Raster shade = rasterOfCell(cell, 0, lit);
        open = terrainShadeOut[stacked(int2(shade.lattice) + HALO, shade.layer, S)].x;
        uint3 probe = stacked(int2(shade.lattice) / LAYOUT_SHADE_GROUP, shade.layer, PROBES);
        float4 ground = valleyOut[probe];
        float3 rising = float3(ground.a, valleyOut[probe + uint3(PROBES, 0, 0)].a, valleyOut[probe + uint3(2 * PROBES, 0, 0)].a);
        returned = risingLight(ground.rgb, rising, normal);
    }
    Light light = daylight(heightTexel(int2(r.lattice) + HALO, r.layer).x * MM, sun.z);
    return pigment * (light.sun * (open * saturate(dot(normal, sun))) + 0.8 * light.sky) / VALLEY_LUX + pigment * returned;
}
static const int RINGS = 2 * LAYOUT_SHADE_GROUP;
groupshared float s_slopes[RINGS][LAYOUT_SHADE_GROUP];
groupshared float3 s_glow[RINGS][LAYOUT_SHADE_GROUP];
groupshared float3 s_horizon[LAYOUT_SHADE_GROUP];
groupshared float3 s_ground[LAYOUT_SHADE_GROUP];
groupshared float3 s_lean[LAYOUT_SHADE_GROUP];
groupshared float3 s_rising[LAYOUT_SHADE_GROUP];

// Bound all 81 vertices, including the far edges shared with the next patch. The lake bed can show through the water.
groupshared float2 s_height[2];
void boundMesh(int2 origin, uint lane) {
    static_assert(MESHLET == LAYOUT_SHADE_GROUP && MESHLET == 8, "one workgroup per terrain meshlet");
    float2 span = -FAR;
    for (uint k = lane; k < 81; k += 64) {
        int2 at = origin + int2(k % 9, k / 9);
        int2 h = heightTexel(at + HALO, shadeTile.layer);
        int top = surfaceOf(h);
        float shell = shadeTile.level <= FOREST_LEVEL ? shellHeight(at, shadeTile.layer, 1) : 0;
        span = max(span, float2(h.y == DRY ? -top : -h.x, top) * MM + float2(0, shell));
    }
    span = WaveActiveMax(span);
    if (WaveIsFirstLane()) s_height[lane / WaveGetLaneCount()] = span;
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0) meshHeights[int3(origin / MESHLET, shadeTile.layer)] = WaveGetLaneCount() >= 64 ? span : max(span, s_height[1]);
}

void reliefProbe(int2 origin, int shift, uint2 lane) {
    float2 dir = unitVector(lane.x * (2 * PI / LAYOUT_SHADE_GROUP));
    int2 start = (shadeTile.tile * N + origin) << shift;
    float z = surfaceHeight(origin + HALO, shadeTile.layer);
    float3 sun = overTile(shadeTile.sun, origin);
    BiomeBlend land = landAt(start);
    // Match the same radial samples across successive terrain levels.
    [unroll] for (int band = 0; band < 2; band++) {
        int octave = int(lane.y) + band * LAYOUT_SHADE_GROUP;
        float radius = 6 * shadeTile.cell * (1 << octave);
        int level = max(0, int(shadeTile.level) - octave);
        float2 cells = dir * (6.0 * (1 << octave) * (1 << shift));
        int2 there = worldCell(start, cells);
        Raster r = rasterOfCell(there, frac(cells), level);
        s_slopes[octave][lane.x] = (surfaceHeight(r) - z) / radius - radius / (2 * PLANET);
        s_glow[octave][lane.x] = groundExitance(r, there, land, sun);
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane.y == 0) {
        // Climb from the nadir to the horizon. Each ring shows the ground that rises above the last.
        float covered = -1, turned = -PI / 2;
        float3 ground = 0, lean = 0, rising = 0;
        [unroll] for (int i = 0; i < RINGS; i++) {
            float slope = s_slopes[i][lane.x];
            float sine = slope * rsqrt(1 + slope * slope);
            if (sine <= covered) continue;
            float turn = atan(slope) + slope / (1 + slope * slope);
            float3 glow = s_glow[i][lane.x];
            ground += 0.5 * (sine - covered) * glow;
            lean += 0.25 * luma(glow) * float3(dir * (turn - turned), sine * sine - covered * covered);
            if (sine > 0) {
                float low = max(covered, 0);
                rising += luma(glow) * float3(dir * (turn - max(turned, 0)), sine * sine - low * low);
            }
            covered = sine;
            turned = turn;
        }
        covered = max(covered, 0);
        s_horizon[lane.x] = float3(1 - covered, -dir * covered);
        s_ground[lane.x] = ground;
        s_lean[lane.x] = lean;
        s_rising[lane.x] = rising;
    }
    GroupMemoryBarrierWithGroupSync();
    if (all(lane == 0)) {
        float3 ground = 0, lean = 0, sky = 0, rising = 0;
        [unroll] for (int i = 0; i < LAYOUT_SHADE_GROUP; i++) {
            sky += s_horizon[i] / LAYOUT_SHADE_GROUP;
            ground += s_ground[i] / LAYOUT_SHADE_GROUP;
            lean += s_lean[i] / LAYOUT_SHADE_GROUP;
            rising += s_rising[i] / LAYOUT_SHADE_GROUP;
        }
        uint3 probe = stacked(origin / LAYOUT_SHADE_GROUP, shadeTile.layer, PROBES);
        valleyOut[probe] = float4(ground, rising.x);
        valleyOut[probe + uint3(PROBES, 0, 0)] = float4(lean, rising.y);
        valleyOut[probe + uint3(2 * PROBES, 0, 0)] = float4(sky, rising.z);
    }
}

[shader("compute")]
[numthreads(LAYOUT_SHADE_GROUP, LAYOUT_SHADE_GROUP, 1)]
void shadeCompute(uint3 group : SV_GroupID, uint3 lane : SV_GroupThreadID) {
    int shift = LAYOUT_MAX_LEVEL - shadeTile.level;
    float cell = shadeTile.cell;
    int2 origin = int2(group.xy) * LAYOUT_SHADE_GROUP;
    uint2 id = group.xy * LAYOUT_SHADE_GROUP + lane.xy;
    if (shadeTile.fresh != 0 && all(origin < N)) boundMesh(origin, lane.y * LAYOUT_SHADE_GROUP + lane.x);
    if (all(origin <= N)) reliefProbe(origin, shift, lane.xy);
    if (any(id >= S)) return;
    int2 start = (shadeTile.tile << (shift + TILE_BITS)) + ((int2(id) - HALO) << shift);
    float z = surfaceHeight(id, shadeTile.layer);
    float3 sun = overTile(shadeTile.sun, int2(id) - HALO);
    float flat = max(length(sun.xy), 1e-4);
    float2 sunDir = sun.xy / flat;

    // Clearance changes this much between lattice points. A sharper edge would show their steps.
    int2 inner = clamp(int2(id), 1, S - 2);
    float2 grade = float2(surfaceHeight(inner + int2(1, 0), shadeTile.layer) - surfaceHeight(inner - int2(1, 0), shadeTile.layer),
                          surfaceHeight(inner + int2(0, 1), shadeTile.layer) - surfaceHeight(inner - int2(0, 1), shadeTile.layer)) * 0.5;
    float step = length(grade - sunDir * (cell * sun.z / flat));

    bool probe = all((id & 3) == 2);
    float rise = 0;
    float2 open = 1;
    for (float s = cell; s < 128 * cell;) {
        float reach = max(cell, s / 12);
        float rayHeight = z + s * sun.z / flat + s * s / (2 * PLANET);
        if (rayHeight > shadeTile.top) break;
        float clearance = rayHeight - terrainAlongRay(start, sunDir * s, levelFor(reach));
        rise = max(rise, -clearance);
        float penumbra = 2 * LAYOUT_SUN_ANGLE * s + 0.5 * (reach - cell) + 1.4 * step;
        float seen = saturate(0.5 + clearance * flat * flat / penumbra);
        open = min(open, float2(seen, s < 64 * cell ? 1 : seen));
        if (open.y == 0 && !probe) break;
        s += reach;
    }
    if (shadeTile.parent != ~0u) {
        float2 parent = (float2(id) - HALO) / 2 + (shadeTile.tile & 1) * (N / 2) + HALO;
        float farSun = parentShadow(parent, 2);
        open = min(open, farSun);
        if (probe && farSun < 1) {
            float base = surfaceHeight(int2(parent), shadeTile.parent);
            rise = max(rise, base - z + blockerRise(parentShadow(parent, 4)));
        }
    }
    if (probe) open.y = blockerCode(rise);
    terrainShadeOut[stacked(id, shadeTile.layer, S)] = open;
}

// How much of the sun's disc stands over the relief, as last shaded. Its soft edges do for air.
float softlyOpenAt(float2 lattice, int layer) { return terrainShade.SampleLevel(tileUV(lattice, layer), 0).x; }

// The same with the sharp edges that a surface shows.
float openAt(float2 lattice, int layer) {
    if ((g.rays & LAYOUT_RAYS_STREAMED) != 0) {
        float open = openByDay(lattice, layer);
        if (open >= 0) return open;
    }
    return softlyOpenAt(lattice, layer);
}

// A protruding rock can be lit even when the ground below it is in shadow.
float raisedSun(Raster r, float height, float open) {
    if (open >= 1 || height <= 0) return open;
    float2 pos = (r.lattice + HALO - 2) * 0.25;
    int4 p = int4(stacked(int2(pos) * 4 + 2, r.layer, S), 0);
    float4 taps = float4(terrainShade.Load(p).y, terrainShade.Load(p + int4(4, 0, 0, 0)).y,
                            terrainShade.Load(p + int4(0, 4, 0, 0)).y, terrainShade.Load(p + int4(4, 4, 0, 0)).y);
    float rise = blockerRise(dot(taps, bilinearWeights(frac(pos))));
    float penumbra = 0.74 * r.cell + 0.09 * rise;
    return max(open, smoothstep(max(0, rise - penumbra), rise + penumbra, height));
}

float4 readProbe(Raster r, int image) {
    float2 uv = (clamp(r.lattice, 0, N) / LAYOUT_SHADE_GROUP + 0.5) / PROBES;
    return valley.SampleLevel(float3((uv.x + image) / 3, (uv.y + uint(r.layer) % LAYOUT_STACK) / LAYOUT_STACK, uint(r.layer) / LAYOUT_STACK), 0);
}

// The visible share of the sky and which way it opens.
float3 skyAt(Raster r) { return readProbe(r, 2).xyz; }

// Sky and sunlit ground around a point of the terrain.
struct Relief {
    float3 sky; // Visible share, and which way it opens.
    float3 ground, lean, rising;
};

Relief reliefAt(Raster r) {
    float4 ground = readProbe(r, 0), lean = readProbe(r, 1), sky = readProbe(r, 2);
    Relief relief = { sky.xyz, ground.rgb, lean.xyz, float3(ground.a, lean.a, sky.a) };
    return relief;
}

Relief reliefAt(TerrainLod lod) {
    Relief relief = reliefAt(lod.fine);
    if (lod.mix) {
        Relief coarse = reliefAt(lod.coarse);
        relief.sky = lerp(relief.sky, coarse.sky, lod.blend);
        relief.ground = lerp(relief.ground, coarse.ground, lod.blend);
        relief.lean = lerp(relief.lean, coarse.lean, lod.blend);
        relief.rising = lerp(relief.rising, coarse.rising, lod.blend);
    }
    return relief;
}

// Level ground takes most of the sky's light from high up, which a horizon hides last: from the mean of its sines and the way it leans follows that
// of their squares.
float skyVisibility(Relief relief, float3 normal) {
    float hidden = 1 - relief.sky.x, level = 1 - hidden * hidden - 2 * dot(relief.sky.yz, relief.sky.yz);
    return saturate(lerp(relief.sky.x, level, saturate(normal.z)) + dot(relief.sky.yz, normal.xy));
}

// Hides the sky behind the relief and lights the surface with that relief instead. `light.sky` takes
// the part from above the horizontal. Returns the part from below it.
float3 reliefLight(inout Light light, Relief relief, float3 normal) {
    light.sky *= skyVisibility(relief, normal);
    float3 colour = relief.ground / max(luma(relief.ground), 1e-9);
    float side = dot(relief.lean.xy, normal.xy);
    float3 gain = VALLEY_LUX * frameData[0].valleyGain;
    // `diffuseLight` gives a tilted surface only this share of it.
    float share = max(0.5 + 0.5 * normal.z, 0.25);
    light.sky += risingLight(relief.ground, relief.rising, normal) / share * gain;
    return max(0, relief.ground + 2 * colour * (side - relief.lean.z)) * gain;
}
