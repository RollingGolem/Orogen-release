implementing orogen;

// The relief of the ground near the eye, cut into its mesh as that of bark and stone is. Its own material tells how high it stands. Two maps
// around the eye hold that, laid afresh where the eye comes into reach of ground, and now and then for the weather's sake. They wrap where they
// stand in the world, whose detail period their widths divide.
[[vk::binding(BIND_RELIEF_OUT, 0)]]
[[vk::image_format("r16f")]]
RWTexture2DArray<float> reliefOut;
[[vk::binding(BIND_RELIEF, 0)]] Sampler2DArray<float> reliefMap;
[[vk::binding(BIND_RELIEF_KEYS, 0)]]
[[vk::image_format("r32ui")]]
RWTexture2DArray<uint> reliefKeys; // What each group of texels was laid for.

static const float RELIEF_SPANS[2] = { 4, 16 }; // Metres.
static const uint RELIEF_SIDE = LAYOUT_RELIEF_SIDE, RELIEF_GROUP = 8;
static const float RELIEF_RANGE = 7.5; // Within the wider map.
static const float GROUND_RELIEF = 0.036, GROUND_MOST = 0.06; // Metres, of a common scan, and either way at most.

// Relief leaves steep faces to rays, for its maps lie flat, and ends at the water.
float reliefShare(float steep, float clearance) { return smoothstep(1.3, 0.8, steep) * smoothstep(0, 0.12, clearance); }

// Share of the relief that the mesh takes on so far off.
float groundRaised(float far) { return smoothstep(DICES, 3 * DICES, reliefPixels(GROUND_RELIEF, far)) * smoothstep(RELIEF_RANGE, 0.7 * RELIEF_RANGE, far); }

// Metres that the mesh stands off its cells for that.
float groundRise(float3 at) {
    float raised = groundRaised(length(at)), away = max(abs(at.x), abs(at.y));
    if (raised <= 0) return 0;
    float2 local = g.detailOrigin + sheetOf(at.xy);
    float near = smoothstep(0.48, 0.38, away / RELIEF_SPANS[0]), rise = 0;
    if (near < 1) rise = reliefMap.SampleLevel(float3(local / RELIEF_SPANS[1], 1), 0);
    if (near > 0) rise = lerp(rise, reliefMap.SampleLevel(float3(local / RELIEF_SPANS[0], 0), 0), near);
    return raised * rise;
}

float riseOfGround(float2 xy, float width) {
    TileInstance t;
    Raster r = underfoot(float3(xy, 0), t);
    if (tileLevel(t) < LAYOUT_MAX_LEVEL) return 0;
    Footing land = footing(r);
    float3 at = float3(xy, land.z - g.eye.z);
    Survey s = surveyed(t, r.lattice, terrainLod(t, r.lattice, 1, length(at)), at, width);
    // Dry land below the sea has no level.
    float clearance = land.clearance == land.z && s.shares.salt == 0 ? 1 : land.clearance, share = reliefShare(length(s.land.tilt), clearance);
    if (share <= 0) return 0;
    float3 face = normalize(float3(s.land.tilt, 1));
    Shading x = { at, face, 0, sunAt(xy), width };
    float2 wide = grain(worldAt(at), 2048, width);
    BiomeBlend bio = biomeAt(at, wide);
    float forest = nearbyForest(xy).density, lying;
    Material m = groundMaterial<ANYTHING>(x, s.shares, s.land, {}, hewnAt(x, s.shares, s.land, bio, forest), wide, bio, -clearance, 0, forest, lying);
    return clamp(m.rise / face.z, -GROUND_MOST, GROUND_MOST) * share * (1 - runAt(r, width, 1, 0).coverage);
}

[shader("compute")]
[numthreads(RELIEF_GROUP, RELIEF_GROUP, 1)]
void layRelief(uint3 id : SV_DispatchThreadID, uint3 group : SV_GroupID) {
    uint held = reliefKeys[group];
    AllMemoryBarrierWithGroupSync();
    float span = RELIEF_SPANS[id.z];
    bool kept;
    float2 middle = mapOf(texelPlace(group.xy, RELIEF_SIDE / RELIEF_GROUP, span, g.detailOrigin, 0, kept)), part;
    int2 cell = cameraCell(middle, part);
    uint key = hash(cellHash(cell) ^ rasterOfCell(cell, part, LAYOUT_MAX_LEVEL).level);
    if (held == key && g.history > 0 && ((hash(group.x | group.y << 8 | group.z << 16) + g.frameIndex) & 255) != 0) return;
    reliefKeys[group] = key;
    reliefOut[id] = riseOfGround(mapOf(texelPlace(id.xy, RELIEF_SIDE, span, g.detailOrigin, 0, kept)), span / RELIEF_SIDE);
}

// Near the eye the mesh of the ground is cut as finely as its relief, its snow and the tracks in that show.
float cutRange() { return snowSeason() > 0 ? SNOW_RANGE : RELIEF_RANGE; }

// The corners of a meshlet beyond the range lie farther off than that, and none of its edges are cut.
bool cutPatch(TileInstance t, float2 middle) {
    float range = cutRange();
    return !openOcean(t) && tileLevel(t) == LAYOUT_MAX_LEVEL && g.eye.z - g.floorHeight < 1.5 * range && dot(middle, middle) < (range + 1.5) * (range + 1.5);
}

[[vk::push_constant]] ConstantBuffer<uint> cutTile;

// A vertex of the grid by the eye, and whether anything there is cut.
float4 cutCorner(TileInstance t, int2 at) {
    float3 place = toEye(t, raised(t, at, 0).xyz);
    int2 h = heightTexel(at + HALO, t.layer);
    return float4(place, levelOf(h.y) <= h.x && dot(place, place) < cutRange() * cutRange() ? 1 : 0);
}

DiceFace groundFace(float4 a, float4 b, float4 c) {
    float3 at[3] = { a.xyz, b.xyz, c.xyz };
    DiceFace f = cutFace(at, 0);
    f.cuts = select(float3(b.w + c.w, c.w + a.w, a.w + b.w) == 0, 0, f.cuts);
    f.cut = max(max(f.cuts.x, f.cuts.y), f.cuts.z);
    return f;
}

// The corners of a triangle within the four of its cell, as `terrainMesh` orders them.
uint3 cellTriangle(uint half, float4 z) {
    return splitAcross(z) ? (half == 0 ? uint3(0, 1, 2) : uint3(1, 3, 2)) : half == 0 ? uint3(0, 1, 3) : uint3(0, 3, 2);
}

[shader("amplification")]
[numthreads(32, 1, 1)]
void cutTask(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID) {
    TileInstance t = tiles[cutTile];
    int2 first = quarterCorner(t) + int2(group.x % (N / 2 / MESHLET), group.x / (N / 2 / MESHLET)) * MESHLET;
    bool near = cutPatch(t, placeOf(t, first + MESHLET / 2));
    if (lane == 0) {
        s_patches = 0;
        s_diced.pair = uint2(cutTile, group.x);
    }
    if (near) for (uint i = lane; i < SIDE * SIDE; i += 32) s_diced.ground[i] = cutCorner(t, first + int2(i % SIDE, i / SIDE));
    GroupMemoryBarrierWithGroupSync();
    if (near) for (uint i = lane; i < 2 * MESHLET * MESHLET; i += 32) {
        uint c = i / 2 / MESHLET * SIDE + i / 2 % MESHLET;
        float4 q[4] = { s_diced.ground[c], s_diced.ground[c + 1], s_diced.ground[c + SIDE], s_diced.ground[c + SIDE + 1] };
        uint3 k = cellTriangle(i & 1, float4(q[0].z, q[1].z, q[2].z, q[3].z));
        DiceFace f = groundFace(q[k.x], q[k.y], q[k.z]);
        float3 face = normalize(cross(f.at[1] - f.at[0], f.at[2] - f.at[0])), normal[3] = { face, face, face };
        dice(f, normal, GROUND_MOST + (snowSeason() > 0 ? SNOW_BOUND : 0), i);
    }
    static_assert(2 * MESHLET * MESHLET << 2 * (DICE_FINEST - DICE_HALVED) <= DICE_ROOM, "all patches of a meshlet fit");
    GroupMemoryBarrierWithGroupSync();
    DispatchMesh(min(s_patches, DICE_ROOM), 1, 1, s_diced);
}

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void cutMesh(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID, in payload Diced diced,
             out vertices Visible vertices[(DICE_SIDE + 1) * (DICE_SIDE + 2) / 2], out indices uint3 triangles[DICE_SIDE * DICE_SIDE]) {
    uint patch = diced.patches[group.x], half = patch & 1, c = (patch & 255) / 2, meshlet = diced.pair.y;
    TileInstance t = tiles[diced.pair.x];
    int2 first = quarterCorner(t) + int2(meshlet % (N / 2 / MESHLET), meshlet / (N / 2 / MESHLET)) * MESHLET + int2(c % MESHLET, c / MESHLET);
    uint corner = c / MESHLET * SIDE + c % MESHLET;
    float4 q[4] = { diced.ground[corner], diced.ground[corner + 1], diced.ground[corner + SIDE], diced.ground[corner + SIDE + 1] };
    uint3 k = cellTriangle(half, float4(q[0].z, q[1].z, q[2].z, q[3].z));
    DiceFace f = groundFace(q[k.x], q[k.y], q[k.z]);
    uint2 count = diceCounts(f);
    SetMeshOutputCounts(count.x, count.y);
    for (uint i = lane; i < count.x; i += 32) {
        float3 share = dicePoint(f, patch >> 8, i), at = share.x * f.at[0] + share.y * f.at[1] + share.z * f.at[2];
        Raster r = { t.layer, first + share.x * float2(k.x & 1, k.x >> 1) + share.y * float2(k.y & 1, k.y >> 1) + share.z * float2(k.z & 1, k.z >> 1), t.cell, tileLevel(t) };
        at.z += groundRise(at) + (snowSeason() > 0 ? snowLift(r, at) : 0);
        Visible vertex = { project(at), surfaceId(TERRAIN, diced.pair.x, 0) };
        vertices[i] = vertex;
    }
    for (uint i = lane; i < count.y; i += 32) triangles[i] = mossTriangle(i);
}
