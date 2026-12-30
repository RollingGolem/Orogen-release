implementing orogen;

// The world that rays meet, and the light that leaves it. Places are those of every other pass and directions run along the eye's axes. The
// structure stands in the straight space about the eye as it was some frames ago, when it was built.

[[vk::binding(BIND_WORLD, 0)]] RaytracingAccelerationStructure world;
[[vk::binding(BIND_RAY_MODELS, 0)]] StructuredBuffer<RayModel> rayModels;
[[vk::binding(BIND_RAY_FACES, 0)]] StructuredBuffer<uint> rayFaces;
// Four words of four for each instance, after a first that holds their count.
[[vk::binding(BIND_RAY_INSTANCES, 0)]] RWStructuredBuffer<uint4> rayInstances;

static const uint GROUND_HIT = 0xFFFFFF; // In place of a first face.
// Metres within which rays meet the finer models. Those that show leaves meet the finest, which the others would only find slow.
static const float RAY_NEAR = 45, RAY_FINE = 40;
// `SOLID` are the finest stones alone. `WALLS` hang from the edges of the ground: rays from under coarse ground must not meet them, but those of
// mirrors would slip under it.
static const uint ROUGH = 1, FINE = 2, SOLID = 4, WALLS = 8;

// Rays pass through the ground from below, as from the bed of a lake.
void placeInstance(uint at, float4 rows[3], uint name, uint first, uint2 structure, uint seen = ROUGH | FINE) {
    if (at >= LAYOUT_RAY_INSTANCES) return;
    const uint BOTH_SIDES = first == GROUND_HIT ? 0 : 1;
    [unroll] for (uint k = 0; k < 3; k++) rayInstances[4 * at + 4 + k] = asuint(rows[k]);
    rayInstances[4 * at + 7] = uint4(name | seen << 24, first | BOTH_SIDES << 24, structure);
}

uint reserveInstances(uint count) {
    uint base = 0, total = WaveActiveSum(count);
    if (WaveIsFirstLane()) InterlockedAdd(rayInstances[0].x, total, base);
    return WaveReadLaneFirst(base) + WavePrefixSum(count);
}

// A quarter of a tile lies flat on the sphere where its middle touches it.
[shader("compute")]
[numthreads(64, 1, 1)]
void rayTiles(uint3 id : SV_DispatchThreadID) {
    if (id.x >= plantList.part) return;
    TileInstance t = tiles[id.x];
    uint quarter = t.place & 3;
    uint2 parts[2];
    [unroll] for (uint p = 0; p < 2; p++) parts[p] = rayModels[LAYOUT_RAY_MODELS + 8 * t.layer + 2 * quarter + p].structure;
    if (all(parts[0] == 0)) return;
    // The middle on the eye's map, and the side of a cell there in metres of the ground. Heights count from the sea.
    float2 middle = t.terms[0], cell = t.terms[1] * (4.0 / N) / (1 + dot(middle, middle) / (4 * PLANET * PLANET));
    float3 x = upright(float3(cell, 0), -middle), y = upright(float3(-cell.y, cell.x, 0), -middle), z = upright(AXIS_Z, -middle);
    float2 lattice = N / 4 * (1 + 2 * float2(quarter & 1, quarter >> 1));
    float3 corner = ontoSphere(float3(middle, t.z)) - lattice.x * x - lattice.y * y;
    float4 rows[3];
    [unroll] for (uint k = 0; k < 3; k++) rows[k] = float4(x[k], y[k], z[k], corner[k]);
    uint at = reserveInstances(2);
    uint name = t.layer | tileLevel(t) << LAYOUT_SLAB_LAYER_BITS;
    placeInstance(at, rows, name, GROUND_HIT, parts[0]);
    placeInstance(at + 1, rows, name, GROUND_HIT, parts[1], WALLS);
}

// The wind bends a plant by the square of the height. The straight lean that comes closest to it is part of its place.
static const float LEAN = 0.828;

[shader("compute")]
[numthreads(LAYOUT_CHUNK, 1, 1)]
void rayPlants(uint3 group : SV_GroupID, uint thread : SV_GroupThreadID) {
    uint c = group.y * LAYOUT_CULL_ROW + group.x;
    if (c >= plantList.count) return;
    Chunk chunk = chunks[plantList.first + c];
    if (thread >= chunk.count) return;
    Instance p = instanceAt(chunk.first + thread);
    if (p.height <= 0.05) return;
    float dist = length(p.foot);
    RayModel m = rayModels[3 * p.variant + (dist > RAY_NEAR * (0.9 + 0.2 * unit8(p.hash >> 3)) ? 1 : 0)];
    RayModel fine = rayModels[3 * p.variant + 2];
    if (all(m.structure == 0)) return;
    Variant v = variants[p.variant];
    bool rock = (v.flags & LAYOUT_FLAG_ROCK) != 0;
    if (leafage(p).shed > 0.5) return; // The structures know no bare trees.
    uint solid = rock ? FINE | SOLID : FINE;
    bool both = (g.rays & (LAYOUT_RAYS_SUN | LAYOUT_RAYS_MIRROR)) != 0 && dist < RAY_FINE + 0.5 * p.height && any(fine.structure != 0);
    float spread = spreadOf(p, v);
    float3 x = turned(p, float3(spread, 0, 0)), y = turned(p, float3(0, spread, 0)), z = turned(p, float3(0, 0, 1));
    if (!rock) z.xy += LEAN * swayAt(p, 0, 0, g.time).xy;
    float3 foot = ontoSphere(p.foot);
    float4 rows[3];
    [unroll] for (uint k = 0; k < 3; k++) rows[k] = float4(float3(x[k], y[k], z[k]) * p.height, foot[k]);
    uint at = reserveInstances(both ? 2 : 1);
    placeInstance(at, rows, chunk.first + thread, m.first, m.structure, both ? ROUGH : ROUGH | solid);
    if (both) placeInstance(at + 1, rows, chunk.first + thread, fine.first, fine.structure, solid);
}

struct Hit {
    bool found, ground;
    bool thin; // A leaf, which passes light on.
    bool within; // The far side of something solid, in which the ray began.
    bool water;
    float far;
    float off; // Metres that it may lie beside what is drawn.
    float3 at, normal, albedo; // The normal faces the ray.
};

static const float3 WATER_BODY = float3(0.026, 0.066, 0.078);
static const float3 CROWNS = float3(0.075, 0.105, 0.045); // Of a far stand, with the shade between its leaves.

// The ground of a tile, by its name and the place on its lattice.
void groundFace(inout Hit h, uint name, float2 lattice) {
    const int layer = int(bits(name, 0, LAYOUT_SLAB_LAYER_BITS)), level = int(name >> LAYOUT_SLAB_LAYER_BITS);
    const float cell = FINE_CELL * (1 << LAYOUT_MAX_LEVEL - level) * g.scale;
    int2 i = int2(clamp(lattice, 0, N - 1)) + HALO;
    int2 a = heightTexel(i, layer), b, c;
    int step = 1;
    // The squares that rays meet are coarse. One that runs clear of the ground, before it or behind, is the face of a cliff, and bears what lies
    // on top of that. So is one that rises out of water, the foot of a bank.
    float over = g.eye.z + h.at.z - surfaceOf(a) * MM;
    bool face = abs(over) > cell || levelOf(a.y) > a.x && over > 0.05;
    if (face) {
        step = LAYOUT_RAY_STRIDE;
        i = (i - HALO) / step * step + HALO;
        a = heightTexel(i, layer);
    }
    b = heightTexel(i + int2(step, 0), layer);
    c = heightTexel(i + int2(0, step), layer);
    h.normal = normalize(float3(-float2(b.x - a.x, c.x - a.x) * (MM / (step * cell)), 1));
    if (face) {
        int d = heightTexel(i + step, layer).x, most = max(max(a.x, b.x), max(c.x, d));
        i += step * (most == a.x ? 0 : most == b.x ? int2(1, 0) : most == c.x ? int2(0, 1) : 1);
        a = heightTexel(i, layer);
    }
    h.off = face ? step * cell : 0.1;
    Forest wood = forestOf(canopy.Load(int4(stacked(i, layer, S), 0)));
    Shares cover = groundTexel(i, layer);
    cover.snow = max(cover.snow, snowed(h.at));
    h.albedo = lerp(groundBounce(wood.density, cover), CROWNS, wood.density * (1 - 0.5 * cover.snow));
    if (levelOf(a.y) > a.x) {
        h.albedo = WATER_BODY;
        h.normal = float3(0, 0, 1);
        h.water = true;
    }
}

void modelFace(inout Hit h, uint word, float3x4 place) {
    float3 colour = float3(bits(word, 0, 5) / 31.0, bits(word, 5, 6) / 63.0, bits(word, 11, 5) / 31.0);
    h.albedo = colour * colour;
    h.normal = normalize(mul((float3x3)place, octahedral(word >> 16, 7)));
    h.thin = (word >> 30 & 1) != 0;
    h.within = word >> 31 != 0;
    h.off = 0.6;
    float snow = lyingSnow(h.at);
    if (snow > 0) h.albedo = lerp(lerp(h.albedo, luma(h.albedo), snow), SNOW, snow * (h.thin ? 0.5 : smoothstep(0.55, 0.85, h.normal.z)));
}

// A ray from a straight place, in the space that the world was built in.
RayDesc rayFrom(float3 from, float3 dir, float near, float far) {
    float4 p = float4(from, 1);
    RayDesc ray = { float3(dot(g.world[0], p), dot(g.world[1], p), dot(g.world[2], p)), near,
                    float3(dot(g.world[0].xyz, dir), dot(g.world[1].xyz, dir), dot(g.world[2].xyz, dir)), far };
    return ray;
}

// What a ray from a point of the scene meets between two distances.
Hit trace(float3 from, float3 dir, float near, float far, uint mask = ROUGH) {
    from = ontoSphere(from);
    RayDesc ray = rayFrom(from, dir, near, far);
    RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_CULL_BACK_FACING_TRIANGLES> query;
    query.TraceRayInline(world, RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_CULL_BACK_FACING_TRIANGLES, mask, ray);
    query.Proceed();
    Hit h = (Hit)0;
    if (query.CommittedStatus() != COMMITTED_TRIANGLE_HIT) return h;
    h.found = true;
    h.far = query.CommittedRayT();
    h.at = offSphere(from + h.far * dir);
    uint first = query.CommittedInstanceContributionToHitGroupIndex();
    h.ground = first == GROUND_HIT;
    if (h.ground) groundFace(h, query.CommittedInstanceID(), (query.CommittedObjectRayOrigin() + h.far * query.CommittedObjectRayDirection()).xy);
    else modelFace(h, rayFaces[16 * first + query.CommittedPrimitiveIndex()], query.CommittedObjectToWorld3x4());
    bool behind = dot(h.normal, dir) > 0;
    if (behind) h.normal = -h.normal;
    h.within = h.within && behind;
    return h;
}

// How high a point stands over the ground or the water there.
float overGround(float3 at) {
    Footing land = footing(underfoot(at));
    return g.eye.z + at.z - land.z + min(0, land.clearance);
}

// Where a ray from that height starts, if not at `near`: the ground lets rays through from below, and one from under it would find the sky.
float startOver(float lift, float3 dir, float near) { return dir.z < 0 ? min(near, max(lift, 0) / -dir.z) : near; }

// Metres to something in the way, though not to the nearest, or zero.
float barrier(float3 from, float3 dir, float near, float far, uint mask = ROUGH) {
    RayDesc ray = rayFrom(ontoSphere(from), dir, near, far);
    RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_CULL_BACK_FACING_TRIANGLES | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> query;
    query.TraceRayInline(world, RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_CULL_BACK_FACING_TRIANGLES | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH, mask, ray);
    query.Proceed();
    return query.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? query.CommittedRayT() : 0;
}

bool blocked(float3 from, float3 dir, float near, float far, uint mask = ROUGH) { return barrier(from, dir, near, far, mask) > 0; }

// Light through a leaf, which it turns greener, as a share of what it reflects.
static const float LEAF_PASSES = 0.8;
static const float3 THROUGH_LEAF = LEAF_PASSES * LEAF_SCATTER;

// The share of the sun's beam that a face sends on towards the side it was seen from, before its colour.
float3 beamOn(Hit h) {
    float cosine = dot(h.normal, g.sun);
    return h.thin && cosine < 0 ? -cosine * THROUGH_LEAF : float3(saturate(cosine));
}

// Sun and sky over a point that a ray met, with the shade of the relief and of the sun maps.
Light lightOn(Hit h) {
    Raster r = underfoot(h.at);
    Light light = lightAt(h.at, openAt(r.lattice, r.layer));
    if (any(light.sun > 0) && any(beamOn(h) > 0)) light.sun *= sunlitFast(h.at + 0.05 * h.normal, 0.05, true);
    return light;
}

[shader("compute")]
[numthreads(LAYOUT_RESOLVE_SIDE, LAYOUT_RESOLVE_SIDE, 1)]
void rayCheck(uint3 at : SV_DispatchThreadID) {
    if (any(at.xy >= uint2(g.screen))) return;
    float3 dir = normalize(screenRay((at.xy + 0.5 - g.jitter) / g.screen));
    Hit h = trace(0, dir, 0.05, 1e8);
    float3 colour = skyTowards(0, dir);
    if (h.found) {
        Light light = lightOn(h);
        colour = h.albedo / PI * (light.sun * beamOn(h) + 0.5 * light.sky);
    }
    sceneOut[at.xy] = float4(colour, 0);
}

// What a mirror shows behind the air on the way, and whether that is anything but the sky. Where the frame shows the same place, once it is
// `resolved`, it has the better picture, which gives way towards its edges.
float4 mirrored<let resolved : bool>(float3 at, float3 dir, out float travel) {
    // The banks that rays meet are coarser than those drawn. A ray from under them would pass through.
    float3 from = at + float3(0, 0, 0.01 + 0.0025 * length(at));
    Hit h = trace(from, dir, 0.02, 20000, (length(at) < RAY_FINE ? FINE : ROUGH) | WALLS);
    travel = h.far;
    if (!h.found) return 0;
    float4 before = seenBefore(h.at, false);
    if (before.a == 1) return before;
    float4 clip = project(h.at), seen = 0;
    float2 uv = screenUV(clip);
    float inside = saturate(20 * min(min(uv.x, uv.y), 1 - max(uv.x, uv.y)));
    if (resolved && clip.w > LAYOUT_NEAR && inside > 0) {
        int3 p = int3(int2(uv * g.screen), 0);
        float4 shown = opaque.Load(p);
        if (taggedDepth(shown.a) <= 0 && abs(linearDepth(sceneDepth.Load(p)) - clip.w) < 0.004 * clip.w + h.off) seen = float4(shown.rgb, inside);
    }
    if (seen.a < 1) {
        Light light = lightOn(h);
        float3 round = (g.rays & LAYOUT_RAYS_CANOPY) != 0 ? lightOnHit(h, light) : guessedLight(h, light);
        float3 own = h.albedo / PI * (light.sun * beamOn(h) + round);
        if (h.water) {
            Forest wood = nearbyForest(h.at.xy);
            float open = skyGap(wood);
            float3 up = normalize(float3(dir.xy, max(abs(dir.z), 0.004)));
            own = lerp(own, skyTowards(h.at, up), open * waterFresnel(up.z));
        }
        seen.rgb = lerp(own, seen.rgb, seen.a);
    }
    float3 clear = exp(-HAZE_COLOUR * (hazeAt(g.eye.z + at.z) * travel));
    return float4(lerp(lerp(skyTowards(at, normalize(float3(flatDirection(dir), 0.05)), 0.2), seen.rgb, clear), before.rgb, before.a), 1);
}
