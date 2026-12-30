implementing orogen;

// Each lane covers 0.5 m of beach or 2 m of hillside. Both grids snap to whole tiles of stones.
static const float GRAVEL_RANGE[LAYOUT_GRAVEL_SIZES] = { LAYOUT_GRAVEL_RANGE, 9, 4.8 };
static const uint GRAVEL_SIDE[LAYOUT_GRAVEL_SIZES] = { 2, 6, 12 };
static const uint SCREE = 1u << 31;

uint stonesPerGroup(uint size) { return size == 0 ? 2 : 4; }
float stoneSpan() { return 0.25 * patchGrid.size; }

float stoneRange(uint size) {
    if (patchGrid.scree == 0) return GRAVEL_RANGE[size];
    return size == 0 ? patchGrid.range : size == 1 ? 39 : 15;
}

// Whether loose stones lie anywhere in the cell of a lane.
bool stony(Footing land) {
    return patchGrid.scree != 0 ? land.clearance > -0.6 && dot(land.slope, land.slope) > 0.028 : abs(land.clearance - 0.08) < 0.43;
}

struct GravelPatch {
    Raster raster;
    float2 corner;
    uint seed, size;
    uint ends[16];
};

groupshared GravelPatch s_gravel;

[shader("amplification")]
[numthreads(16, 1, 1)]
void gravelTask(uint3 group : SV_GroupID) {
    uint lane = WavePrefixCountBits(true);
    int2 patch = spiralTile(group.xy);
    int2 cell = patchGrid.baseCell + patch * patchGrid.patchCells;
    Raster raster = patchRaster(cell);
    float2 corner = patchGrid.snapOffset + patch * patchGrid.size;
    if (lane == 0) {
        s_gravel.raster = raster;
        s_gravel.corner = corner;
        s_gravel.seed = patchSeed(cell, group.z);
        s_gravel.size = group.z;
    }

    float span = stoneSpan();
    float2 offset = span * (float2(lane & 3, lane >> 2) + 0.5);
    uint count = 0;
    float limit = stoneRange(group.z) + 1.5 * span;
    if (raster.layer >= 0 && length(corner + offset) < limit) {
        Footing land = footing(offsetRaster(raster, offset));
        float3 at = float3(corner + offset, land.z - g.eye.z);
        bool visible = patchGrid.cast != 0 ? all(abs(grassSunSpace(at).xy) < 1.4) : sphereVisible(at, 1.8 * span);
        if (visible && stony(land) && length(at) < limit) {
            uint side = GRAVEL_SIDE[group.z];
            count = side * side / stonesPerGroup(group.z);
        }
    }
    s_gravel.ends[lane] = WavePrefixSum(count) + count;
    DispatchMesh(WaveActiveSum(count), 1, 1, s_gravel);
}

uint patchSeed(int2 cell, uint size) { return cellHash(cell) ^ hash(size + 7 + 41 * patchGrid.scree); }

// Half the length, half the width and the height of a stone. Its seed ends in its size, and `scale` is the side of its cell.
float3 looseSize(uint seed, bool scree, float scale) {
    float3 shape = unpackSeed(hash(seed));
    float wear = unpackSeed(hash(seed + 4)).y;
    float radius = scale * (scree ? 0.17 + 0.53 * shape.x * shape.x : 0.14 + 0.33 * shape.x), width = radius * (0.51 + 0.45 * shape.z);
    return float3(radius, width, width * (scree ? 0.58 + 0.86 * wear : 0.34 + 0.62 * wear));
}

struct Pebble {
    float3 center;
    float2 grade, axis;
    float width, length, height;
    uint seed;
};

Pebble pebbleAt(GravelPatch p, uint cell, uint index) {
    Pebble rock = (Pebble)0;
    uint seed = hash(p.seed ^ (cell << 12) ^ index);
    float3 r = unpackSeed(seed);
    uint side = GRAVEL_SIDE[p.size];
    float scale = stoneSpan() / side;
    float2 offset = stoneSpan() * float2(cell & 3, cell >> 2)
                  + (float2(index % side, index / side) + 0.09 + 0.82 * r.xy) * scale;
    Raster sample = offsetRaster(p.raster, offset);
    Footing land = footing(sample);
    float clearance = land.clearance;
    bool scree = patchGrid.scree != 0;
    if (scree ? clearance < 0 : clearance < -0.38 || clearance > 0.30) return rock;
    rock.grade = land.slope;
    rock.center = float3(p.corner + offset, land.z - g.eye.z);
    float2 local = localAt(rock.center).xy;
    float steep = length(rock.grade);
    Shares cover = sharesAt(sample.lattice, sample.layer);
    float mix, chance;
    if (scree) {
        // Talus gathers in tongues below the scarps, leaving chutes of bare stone.
        float mass = grain(float3(local, 0), 64, 0).x;
        float scatter = grain(float3(local, 0), 16, 0).x;
        mix = smoothstep(0.30, 0.77, 0.64 * mass + 0.36 * scatter);
        float apron = smoothstep(0.24, 0.68, steep) * (1 - smoothstep(1.12, 2.15, steep));
        float exposed = smoothstep(0.12, 0.65, cover.rock + 0.29 * steep);
        chance = (0.055 + mix) * apron * exposed * (0.71 + 0.36 * p.size);
        // Even a little sand buries whatever falls on it.
        chance *= (1 - cover.snow) * (1 - iced(cover.ice)) * (1 - smoothstep(0.02, 0.12, cover.sand));
        chance *= 1 - smoothstep(0.35, 0.86, cover.earth);
    } else {
        if (cover.salt == 0 && clearance == land.z) return rock;
        mix = shingleFraction(local, steep, cover.sand);
        float scatter = grain(float3(local, 0), 4, 0).y;
        chance = (0.015 + 0.82 * mix) * (0.49 + 0.37 * p.size) * (0.21 + 1.6 * scatter);
        chance *= smoothstep(-0.38, -0.06, clearance) * (1 - smoothstep(0.095, 0.30, clearance))
                * (1 - smoothstep(0.4, 0.75, steep)) * (1 - cover.snow) * (1 - iced(cover.ice));
    }
    if (r.z >= chance) return rock;
    seed = seed & ~(SCREE | CUSHION | FALLEN | 3) | p.size;
    float3 size = looseSize(seed, scree, scale);
    float width = g.pixelAngle * length(rock.center);
    float fade = detailWeight(width, size.x * 0.31, stoneRange(p.size), 0.53);
    if (fade <= 0) return rock;
    rock.seed = seed;
    float3 wear = unpackSeed(hash(seed + 4));
    rock.axis = unitVector(unpackSeed(hash(seed)).y * (2 * PI));
    // Flat stones tend to align with the strand. Let their long axes
    // converge without forcing all the pebbles into the same orientation.
    float2 shore = float2(-rock.grade.y, rock.grade.x);
    rock.axis = normalize(rock.axis + shore * dot(rock.axis, shore) * ((scree ? 1.6 : 90) * wear.x));
    rock.length = size.x;
    rock.width = size.y;
    rock.height = size.z;
    float burial = 0.08 + 0.43 * wear.z * wear.z + 0.16 * (1 - mix);
    rock.center.z -= rock.height * lerp(scree ? 1.52 : 1.04, burial, fade);
    return rock;
}

struct GravelVertex {
    float4 position : SV_Position;
    float4 normal : NORMAL;
    float3 at : TEXCOORD0;
    nointerpolation uint seed : ID;
};

struct LooseCorner {
    float3 at, normal;
    float height;
};

// Three rings of corners and a top. The buried skirt follows the exact triangle supporting the stone, including its uphill side.
LooseCorner looseCorner(Pebble rock, uint sides, uint sector, uint ring) {
    float2 across = float2(-rock.axis.y, rock.axis.x);
    float3 jitter = unpackSeed(hash(rock.seed + sector * 17 + 5)) - 0.5;
    float2 dir = unitVector((sector + 0.24 * jitter.x) * (2 * PI / sides));
    float3 shape = unpackSeed(hash(rock.seed + 83)) - 0.5;
    bool scree = patchGrid.scree != 0;
    float2 triple = dir * (4 * dir * dir - 3);
    float lobe = dot(shape.xy, triple) * 0.18;
    float2 radial = (rock.axis * (dir.x * rock.length) + across * (dir.y * rock.width))
                  * (1 + lobe + 0.12 * jitter.y);
    if (scree) {
        float joint = abs(dot(dir, sign(shape.xy))) * (0.69 + 0.32 * shape.z);
        radial *= (0.90 + 0.16 * jitter.z) / max(joint, max(abs(dir.x), abs(dir.y)));
    }
    float slope = dot(shape.xy, float2(triple.y, -triple.x)) * 0.54;
    dir -= float2(-dir.y, dir.x) * slope;
    float2 side = rock.axis * (dir.x * rock.height / rock.length) + across * (dir.y * rock.height / rock.width);
    float2 flat = radial * (ring == 0 ? 0.78 : ring == 1 ? 1 : ring == 2 ? 0.62 + 0.15 * jitter.x : 0);
    float h = ring == 0 ? -0.65 : ring == 1 ? 0.23 + 0.24 * jitter.z : ring == 2 ? 0.80 + 0.14 * jitter.z : 1;
    if (scree) {
        flat = radial * (ring == 0 ? 0.88 : ring == 1 ? 1 : ring == 2 ? 0.69 + 0.24 * jitter.y : 0);
        h = ring == 0 ? -1.04 : ring == 1 ? 0.44 + 0.46 * jitter.x
          : ring == 2 ? 0.85 + 0.54 * dot(dir, shape.xy) + 0.13 * jitter.x : 1;
    }
    flat += rock.axis * (0.29 * shape.z * h * rock.length);
    float grade = scree ? 1 - 0.35 * saturate(h) : 1;
    LooseCorner c = { rock.center + float3(flat, grade * dot(rock.grade, flat) + h * rock.height),
                      normalize(float3(side * (ring == 3 ? 0 : 1) - rock.grade * h, ring == 2 ? 1.32 : h)), h };
    return c;
}

uint looseSides(uint size) { return 32 / stonesPerGroup(size); }

// Close to the eye a stone is cut as bark is: its corners wear round, and scree breaks open in the relief of the cliff it fell from.
static const float LOOSE_OPENS = 48; // Pixels that half its length spans.
static const float LOOSE_CELLS = LAYOUT_LOOSE_CELLS;

// Share of its finer form that it has taken on so far off.
float looseOpen(uint seed, bool scree, float radius, float far) {
    float scale = (scree ? 2 : 0.5) / GRAVEL_SIDE[seed & 3];
    return smoothstep(LOOSE_OPENS, 2 * LOOSE_OPENS, reliefPixels(radius, far)) * smoothstep(LOOSE_CELLS - 1, 0.7 * LOOSE_CELLS, far / scale);
}
float looseOpen(Pebble rock) { return patchGrid.cast != 0 ? 0 : looseOpen(rock.seed, patchGrid.scree != 0, rock.length, length(rock.center)); }

float looseRelief(float height) { return STONE_RELIEF * saturate(height / 0.6); }
// Share of the relief that the mesh takes on.
float looseRaised(uint seed, float2 size, float far) {
    return saturate(size.y / 0.6) * looseOpen(seed, true, size.x, far) * smoothstep(DICES, 3 * DICES, reliefPixels(looseRelief(size.y), far));
}

float3 loosePigment(uint seed) { return unpackSeed(hash(seed + 2)); }
float looseRise(uint seed, float3 at, float3 normal, float width) {
    float3 own = localAt(at) + loosePigment(seed);
    return rockRise(normal, own, own, float2(1, 0), width);
}

// Two large or four small stones per workgroup.
[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void gravelMesh(uint3 group : SV_GroupID, in payload GravelPatch p,
                out vertices GravelVertex vertices[100], out indices uint3 triangles[160]) {
    uint lane = WaveGetLaneIndex();
    uint batch;
    uint slot = payloadSlot(p.ends, group.x, batch);
    uint stones = stonesPerGroup(p.size);
    uint sides = looseSides(p.size);
    uint sector = lane & (sides - 1);
    Pebble rock = (Pebble)0;
    if (sector == 0) rock = pebbleAt(p, slot, stones * batch + lane / sides);
    if (looseOpen(rock) > 0) rock.height = 0;
    uint source = lane - sector;
    rock.height = WaveReadLaneAt(rock.height, source);
    bool active = sector == 0 && rock.height > 0;
    uint index = WavePrefixCountBits(active);
    index = WaveReadLaneAt(index, source);
    uint count = WaveActiveCountBits(active);
    SetMeshOutputCounts((3 * sides + 1) * count, 5 * sides * count);
    if (rock.height <= 0) return;
    rock.center = WaveReadLaneAt(rock.center, source);
    rock.grade = WaveReadLaneAt(rock.grade, source);
    rock.axis = WaveReadLaneAt(rock.axis, source);
    rock.width = WaveReadLaneAt(rock.width, source);
    rock.length = WaveReadLaneAt(rock.length, source);
    rock.seed = WaveReadLaneAt(rock.seed, source);
    uint first = index * (3 * sides + 1);
    for (uint k = 0; k < (sector == 0 ? 4 : 3); k++) {
        LooseCorner c = looseCorner(rock, sides, sector, k);
        GravelVertex vertex = { patchPosition(c.at), float4(c.normal, c.height), c.at, rock.seed | (patchGrid.scree != 0 ? SCREE : 0) };
        vertices[first + sides * k + sector] = vertex;
    }
    uint a = first + sector, b = first + ((sector + 1) & (sides - 1));
    uint tri = (index * sides + sector) * 5;
    [unroll] for (uint j = 0; j < 2; j++) {
        triangles[tri + 2 * j] = uint3(a, b, a + sides);
        triangles[tri + 2 * j + 1] = uint3(a + sides, b, b + sides);
        a += sides;
        b += sides;
    }
    triangles[tri + 4] = uint3(a, b, first + 3 * sides);
}

// The stone of a cell around the eye, if there is one that opens.
Pebble nearStone(uint3 group) {
    int side = int(GRAVEL_SIDE[group.z]);
    int2 cell = int2(floor(-patchGrid.snapOffset * (4 * side) / patchGrid.size)) + spiralTile(group.xy);
    int2 patch = int2(floor(float2(cell) / (4 * side))), within = cell - patch * 4 * side, lane = within / side, own = within % side;
    int2 tile = patchGrid.baseCell + patch * patchGrid.patchCells;
    GravelPatch p = (GravelPatch)0;
    p.raster = patchRaster(tile);
    p.corner = patchGrid.snapOffset + patch * patchGrid.size;
    p.seed = patchSeed(tile, group.z);
    p.size = group.z;
    Pebble rock = (Pebble)0;
    if (p.raster.layer < 0 || !stony(footing(offsetRaster(p.raster, stoneSpan() * (float2(lane) + 0.5))))) return rock;
    rock = pebbleAt(p, lane.x + 4 * lane.y, own.x + own.y * side);
    if (looseOpen(rock) == 0) rock.height = 0;
    return rock;
}

// As it opens, a corner faces the way that its neighbours tell.
LooseCorner openedCorner(Pebble rock, uint sides, uint sector, uint ring, float open) {
    LooseCorner c = looseCorner(rock, sides, sector, ring);
    if (ring == 3) return c;
    float3 along = looseCorner(rock, sides, (sector + 1) & (sides - 1), ring).at - looseCorner(rock, sides, (sector - 1) & (sides - 1), ring).at;
    float3 up = looseCorner(rock, sides, sector, ring + 1).at - (ring == 0 ? c.at : looseCorner(rock, sides, sector, ring - 1).at);
    c.normal = normalize(lerp(c.normal, safeNormal(cross(along, up)), open));
    return c;
}

// A triangle of its coarse form, as `gravelMesh` orders them.
DiceFace looseFace(Pebble rock, uint triangle, float open, out LooseCorner corner[3]) {
    uint sides = looseSides(rock.seed & 3), sector = triangle / 5, next = (sector + 1) & (sides - 1), step = triangle % 5, ring = step / 2;
    corner[0] = openedCorner(rock, sides, sector, ring + (step & 1), open);
    corner[1] = openedCorner(rock, sides, next, ring, open);
    corner[2] = openedCorner(rock, sides, (step & 1) != 0 ? next : ring == 2 ? 0 : sector, ring + 1, open);
    float3 at[3] = { corner[0].at, corner[1].at, corner[2].at };
    return cutFace(at, 0);
}

[shader("amplification")]
[numthreads(32, 1, 1)]
void looseTask(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID) {
    if (lane == 0) {
        s_patches = 0;
        s_diced.pair = group.x | group.y << 8 | group.z << 16;
    }
    GroupMemoryBarrierWithGroupSync();
    Pebble rock = nearStone(group);
    if (rock.height > 0 && sphereVisible(rock.center, 1.6 * max(rock.length, rock.height))) for (uint i = lane; i < 5 * looseSides(group.z); i += 32) {
        LooseCorner corner[3];
        DiceFace f = looseFace(rock, i, looseOpen(rock), corner);
        float3 normal[3] = { corner[0].normal, corner[1].normal, corner[2].normal };
        dice(f, normal, 2 * bulge(f) + looseRelief(rock.height), i);
    }
    GroupMemoryBarrierWithGroupSync();
    DispatchMesh(min(s_patches, DICE_ROOM), 1, 1, s_diced);
}

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void looseMesh(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID, in payload Diced diced,
               out vertices GravelVertex vertices[(DICE_SIDE + 1) * (DICE_SIDE + 2) / 2], out indices uint3 triangles[DICE_SIDE * DICE_SIDE]) {
    uint patch = diced.patches[group.x], cell = diced.pair.x;
    bool scree = patchGrid.scree != 0;
    Pebble rock = nearStone(uint3(cell & 255, cell >> 8 & 255, cell >> 16));
    LooseCorner corner[3];
    float open = looseOpen(rock);
    DiceFace f = looseFace(rock, patch & 255, open, corner);
    uint2 count = diceCounts(f);
    SetMeshOutputCounts(count.x, count.y);
    float3 normals[3] = { corner[0].normal, corner[1].normal, corner[2].normal };
    float3 facet = normalize(cross(f.at[1] - f.at[0], f.at[2] - f.at[0]));
    for (uint i = lane; i < count.x; i += 32) {
        float3 share = dicePoint(f, patch >> 8, i), at = 0, normal = 0;
        float height = 0;
        [unroll] for (uint k = 0; k < 3; k++) {
            at += share[k] * f.at[k];
            normal += share[k] * normals[k];
            height += share[k] * corner[k].height;
        }
        normal = normalize(normal);
        float far = length(at);
        at += open * (scree ? WORN : 0.75) * rounding(f, normals, share, at);
        float raised = scree ? looseRaised(rock.seed, float2(rock.length, rock.height), far) : 0;
        if (raised > 0) at += normal * (raised * looseRise(rock.seed, at, normal, DICE_PIXELS * g.pixelAngle * far));
        if (scree) normal = lerp(normal, facet * sign(dot(normal, facet)), 0.46 - 0.36 * open);
        GravelVertex vertex = { project(at), float4(normal, height), at, rock.seed | (scree ? SCREE : 0) };
        vertices[i] = vertex;
    }
    for (uint i = lane; i < count.y; i += 32) triangles[i] = mossTriangle(i);
}

// Stones and moss share a 20-bit normal, eight bits of height and a tagged seed.
uint2 looseId(float3 normal, float height, uint seed) { return surfaceId(STONE, GRAVEL | packShare(height, 8, 20) | octahedralCode(normal, 10), seed); }

[shader("fragment")]
uint2 looseFragment(GravelVertex v) : SV_Target { return looseId(v.normal.xyz, v.normal.w, v.seed); }

[shader("fragment")]
uint2 gravelFragment(GravelVertex v) : SV_Target {
    float3 normal = v.normal.xyz;
    // A fallen leaf shows either side.
    if ((v.seed & (FALLEN | CUSHION | SCREE)) == FALLEN && dot(normal, v.at) > 0) normal = -normal;
    if ((v.seed & SCREE) != 0 || v.seed == CUSHION) {
        float3 facet = normalize(cross(ddx(v.at), ddy(v.at)));
        normal = lerp(normal, facet * sign(dot(normal, facet)), v.seed == CUSHION ? 0.35 : 0.46);
        if (v.seed == CUSHION) v.seed |= octahedralCode(abs(facet), 8);
    }
    return looseId(normal, v.normal.w, v.seed);
}

// Radiance and scene alpha of loose stones and their ground cover.
float4 gravelRadiance<let moss : bool>(uint2 id, Shading x, float contactLight, Ambient ambient) {
    float3 at = x.at;
    float pixel = x.pixel;
    float3 face = octahedral(id.x, 10);
    float height = (id.x >> 20 & 255) / 255.0;
    float3 local = localAt(at);
    bool scree = !moss && (id.y & SCREE) != 0, litter = !moss && !scree && (id.y & FALLEN) != 0;
    float3 pigment = loosePigment(moss || litter ? id.y : id.y & ~SCREE);
    float3 tint = lerp(float3(0.132, 0.145, 0.153), float3(0.32, 0.212, 0.134), pigment.x);
    tint = lerp(tint, float3(0.42, 0.42, 0.37), smoothstep(0.76, 0.98, pigment.z));
    tint *= 0.34 + 1.03 * pigment.y;
    if (!moss && !litter) {
        BiomeBlend own = biomeAt(at, GRAIN);
        if (scree) tint = lerp(own.rock.dark, own.rock.light, pigment.x) * (0.19 + 0.68 * pigment.y);
        else tint *= lerp(1, own.hue.rgb / float3(0.208, 0.169, 0.138), own.hue.a);
    }
    // The stone as the shadow maps have it.
    float3 stored = at;
    float raised = 0;
    if (scree) {
        raised = looseRaised(id.y & ~SCREE, looseSize(id.y & ~SCREE, true, 2.0 / GRAVEL_SIDE[id.y & 3]).xz, length(at));
        if (raised > 0) stored -= face * (raised * looseRise(id.y & ~SCREE, at, face, pixel));
    }
    Raster r = underfoot(at);
    Light light = lightAt(at, openAt(r.lattice, r.layer));
    float shadow = 0;
    if (any(light.sun > 0)) shadow = contactLight * sunlitFast(stored, 0.014) * grassSun(stored);
    if (shadow > 0 && x.toSun.z > 0) x.sun = x.toSun;
    Shading pattern = { localAt(stored) + pigment, x.view, x.sun, x.toSun, pixel };
    Material m;
    if (moss) m = mossMaterial(face, x, id.y, height);
    else if (litter) m = litterMaterial(face, x, id.y, height);
    else m = cobbleMaterial(face, tint, pattern, scree, raised);
    Footing land = footing(r);
    float depth = land.z - land.clearance - local.z;
    float immersion = lakeTagAt(at.xy, land, depth, 0);
    Climate climate = climateAt(at.xy, local.z);
    Precipitation fall = precipitation(at.xy, climate);
    wetten(m, max(fall.wet * (moss ? 0.32 : 1), spattered(at, m.height) * (moss ? 0.75 : 1)), depth, local, pixel);
    Forest wood = nearbyForest(at.xy);
    Shares cover = sharesAt(r.lattice, r.layer);
    float3 ground = groundBounce(wood.density, cover);
    float3 below = reliefLight(light, reliefAt(r), m.normal);
    float3 bounce = underCanopy(light, wood, 0, shadow, ambient, at, ground, below);
    float contact = 1 - smoothstep(0.04, moss ? 0.49 : 0.68, height);
    m.ao *= 1 - 0.56 * contact;
    m.albedo *= 1 - 0.34 * contact;
    float snow = max(settled(fall.snow), perennialSnow(climate.chill));
    if (snow > 0) {
        float drift = 0.40 * (0.5 - m.height) + 0.34 * (grain(local, 2, pixel).x - GRAIN.x);
        float up = lerp(face.z, m.normal.z, 0.26) + 0.19 * dot(face.xy, WIND_AXIS);
        snow *= smoothstep(0.42, 1.02, up + drift) * smoothstep(0.12, 0.60, height);
        snow = snowCap<true>(m, x, normalize(lerp(face, AXIS_Z, 0.20)), snow);
    }
    float lift = max(0, local.z - land.z);
    if (!moss && !scree && !litter && fall.wet > 0 && lift < 0.04 && land.clearance > 0)
        m.puddle = rainPool(m, x, groundAt(r), cover, -land.clearance, fall.wet * (1 - snow), lift);
    float3 colour = shade(m, x, light, bounce, snow);
    if (moss) {
        float rim = 1 - saturate(dot(face, x.view));
        colour += (light.sky + light.sun * saturate(dot(face, x.toSun))) * m.albedo
                * (0.68 * rim * rim * height * m.ao * (1 - snow) / PI);
    }
    return float4(colour, immersion);
}
