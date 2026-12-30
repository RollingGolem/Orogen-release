implementing orogen;

[[vk::binding(BIND_EXTINCTION, 0)]] RWStructuredBuffer<uint> crownExtinction;
[[vk::binding(BIND_RADIANCE_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture3D<float4> radianceOut;
[[vk::binding(BIND_RADIANCE, 0)]] Sampler3D<float4> radianceVolume;
[[vk::binding(BIND_IRRADIANCE_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture3D<float4> irradianceOut;
[[vk::binding(BIND_IRRADIANCE, 0)]] Sampler3D<float4> irradianceVolume;

static const int LIGHT_SIDE = LAYOUT_LIGHT_SIDE;
static const int3 VOLUME = int3(LIGHT_SIDE, LIGHT_SIDE, LIGHT_SIDE / 2);

// Snap the two-metre probe lattice to the metres that the eye has travelled, including across their wraps.
float3 volumeOrigin() {
    float3 offset = frac(driftAt(0) * 0.5) * 2;
    return float3(-LIGHT_SIDE / 2, -LIGHT_SIDE / 2, -LIGHT_SIDE / 4 + LAYOUT_LIGHT_LIFT) - offset;
}

// A cell counts leaves in its low bits, in 1/1024 m2, and bark in its high bits, in 1/32 m2.
static const uint BARK_SHIFT = 20;

void splat(float3 cell, float area, uint shift) {
    int3 low = int3(floor(cell));
    float3 f = frac(cell);
    [unroll] for (int k = 0; k < 8; k++) {
        int3 corner = (int3(k, k >> 1, k >> 2) & 1);
        int3 q = low + corner;
        float3 w = lerp(1 - f, f, float3(corner));
        uint amount = uint(round(w.x * w.y * w.z * area));
        if (amount > 0 && all(q >= 0) && all(q < VOLUME))
            InterlockedAdd(crownExtinction[lightIndex(q)], amount << shift);
    }
}

uint lightIndex(int3 p) { return p.x + LIGHT_SIDE * (p.y + LIGHT_SIDE * p.z); }

// Each subgroup splats one plant's metre-scale cut, including off-screen crowns.
[shader("compute")]
[numthreads(32, 1, 1)]
void scatterCrowns(uint3 group : SV_GroupID, uint thread : SV_GroupThreadID) {
    Chunk chunk = chunks[plantList.first + group.x];
    if (group.y >= chunk.count) return;
    Instance p = instanceAt(chunk.first + group.y);
    if (p.height < 0.8) return;
    Variant v = variants[p.variant];
    if ((v.flags & LAYOUT_FLAG_ROCK) != 0) return;
    float3 origin = volumeOrigin();
    float3 mid = p.foot + turned(p, quad(v.sphere).xyz) * p.height;
    float3 outside = max(0, abs(mid - origin - VOLUME * 0.5) - VOLUME * 0.5);
    if (length(outside) > v.sphere[3] * p.height + 1) return;
    // Groups share a tree of many clusters, or all others would wait for the one that walks through them.
    bool shared = v.count > WALK && clusters[v.first + WALK].error[1] * p.height > 1.3;
    if (!shared && group.z > 0) return;
    for (uint i = group.z; i < v.count; i += shared ? LAYOUT_CROWN_PARTS : 1) {
        Cluster c = clusters[v.first + i];
        if (c.error[1] * p.height <= 1.3) break;
        if (c.error[0] * p.height > 1.3) continue;
        // Only boles metres across still have triangles at this scale.
        for (uint j = thread; j < triangleCount(c); j += 32) {
            uint3 index = cornersOf(c, j);
            float3 a = cornerAt(p, v, cornerOf(c, index.x), g.time) - origin - 0.5;
            float3 ab = cornerAt(p, v, cornerOf(c, index.y), g.time) - origin - 0.5 - a;
            float3 ac = cornerAt(p, v, cornerOf(c, index.z), g.time) - origin - 0.5 - a;
            float area = 0.5 * length(cross(ab, ac));
            uint count = clamp(uint(ceil(area)), 1, 24);
            for (uint k = 0; k < count; k++) {
                float2 r = frac((k + 0.5) * float2(0.7549, 0.5698));
                if (r.x + r.y > 1) r = 1 - r;
                float3 cell = a + r.x * ab + r.y * ac;
                if (all(cell > -1) && all(cell < VOLUME)) splat(cell, 32 * area / count, BARK_SHIFT);
            }
        }
        if (triangleCount(c) > 0) continue;
        float width = c.bounds[3] * p.height;
        for (uint j = thread; j < clusterSize(c); j += 32) {
            Speck speck = unpackVoxel(voxels[c.first + j]);
            float3 cell = voxelAt(p, v, c, speck) - origin - 0.5;
            if (any(cell <= -1) || any(cell >= VOLUME)) continue;
            float area = speck.cover * (1024.0 / COVER_STEPS) * width * width;
            splat(cell, area, 0);
        }
    }
}

float probeSun(float3 at) {
    if (g.sun.z <= 0) return 0;
    [unroll] for (uint k = 1; k <= 2; k++) {
        SunLevel level = sunLevels[k];
        float3 q = sunSpace(level, at);
        if (level.texel > 0 && all(abs(q.xy) < SUN_EDGE))
            return sunPCF(level.layer, sunUV(q.xy), q.z + (0.42 / LAYOUT_SUN_DEPTH));
    }
    return 1;
}

// Store premultiplied outgoing diffuse light (pi times radiance) and opacity.
[shader("compute")]
[numthreads(LAYOUT_LIGHT_INJECT_GROUP, LAYOUT_LIGHT_INJECT_GROUP, 1)]
void injectRadiance(uint3 id : SV_DispatchThreadID) {
    float3 origin = volumeOrigin();
    float2 xy = origin.xy + id.xy + 0.5;
    Raster r = underfoot(float3(xy, 0));
    Footing land = footing(r);
    float3 at = float3(xy, land.z - g.eye.z - min(land.clearance, 0));
    Light light = lightAt(at, openAt(r.lattice, r.layer));
    float3 sky = light.sky * frameData[0].postScale;
    float3 beam = light.sun * frameData[0].postScale;
    Shares cover = sharesAt(r.lattice, r.layer);
    cover.snow = max(cover.snow, snowed(at));
    float3 pigment = groundBounce(nearbyForest(xy).density, cover);
    pigment = lerp(pigment, WATER_BODY, smoothstep(0, 0.35, -land.clearance));
    float3 normal = normalize(float3(-land.slope, 1));
    float lit = probeSun(at) * saturate(dot(normal, g.sun));
    float3 floorLight = pigment * (sky * skyAt(r).x + beam * lit);
    float3 tint = lerp(float3(0.118, 0.158, 0.072), float3(0.20, 0.21, 0.22), cover.snow);
    const float3 BOLES = float3(0.11, 0.09, 0.065);
    float gap = 1;
    for (int z = VOLUME.z - 1; z >= 0; z--) {
        int3 p = int3(id.xy, z);
        float height = origin.z + z + 0.5;
        float solid = saturate(at.z - height + 0.5);
        uint density = crownExtinction[lightIndex(p)];
        float4 value = 0;
        if (density > 0 && solid < 1) {
            // Bark is solid, where leaves of the same area leave gaps.
            float bark = (density >> BARK_SHIFT) / 8.0, leaf = (density & ((1u << BARK_SHIFT) - 1)) / 1024.0;
            float opacity = 1 - exp2(-1.04 * (bark + leaf));
            float sun = probeSun(float3(xy, height));
            float3 pigment = lerp(tint, BOLES, bark / (bark + leaf));
            float3 leaves = pigment * (sky * (0.65 + gap * 0.83) + beam * (0.12 + 0.67 * sun));
            value = float4(leaves * opacity, opacity);
            gap *= 1 - opacity;
        }
        radianceOut[p] = lerp(value, float4(floorLight * (0.68 + 0.32 * gap), 1), solid);
    }
}

// Cosine-weighted directions sample both hemispheres. Alpha carries the
// fraction that escaped the volume for the distant sky and ground solution.
float4 traceLight(float3 p, float3 dir) {
    float4 result = float4(0, 0, 0, 1);
    for (int k = 0; k < 11; k++) {
        p += dir * (k < 4 ? 1 : 2);
        if (any(p < 0.5) || any(p > VOLUME - 0.5)) break;
        float4 tap = radianceVolume.SampleLevel(p / VOLUME, 0);
        if (k >= 4) tap *= 2 - tap.a;
        result.rgb += result.a * tap.rgb;
        result.a *= 1 - tap.a;
        if (result.a < 0.015) break;
    }
    return result;
}

[shader("compute")]
[numthreads(LAYOUT_LIGHT_GATHER_GROUP, LAYOUT_LIGHT_GATHER_GROUP, LAYOUT_LIGHT_GATHER_GROUP)]
void gatherLight(uint3 id : SV_DispatchThreadID) {
    float3 p = 2 * id + 1;
    float3 origin = volumeOrigin();
    p.z = max(p.z, 0.85 - origin.z - overGround(float3(origin.xy + p.xy, 0)));
    float4 upper = 0, lower = 0;
    float2 axis = float2(1, 0);
    const int count = 8;
    for (int i = 0; i < count; i++) {
        float z2 = (i + 0.5) / count;
        float3 dir = float3(sqrt(1 - z2) * axis, sqrt(z2));
        upper += traceLight(p, dir);
        lower += traceLight(p, -dir);
        axis = goldenTurn(axis);
    }
    irradianceOut[id] = upper / count;
    irradianceOut[id + uint3(0, 0, LIGHT_SIDE / 4)] = lower / count;
}

// The gathered light lies in two slabs: from above and from below.
float volumeFade(float3 at) {
    float3 edge = 0.5 - abs((at - float3(0, 0, LAYOUT_LIGHT_LIFT)) / VOLUME);
    return g.localLight * smoothstep(0.08, 0.23, min(edge.x, min(edge.y, edge.z)));
}

float4 gathered(float3 at, int slab) {
    float3 uv = (at - volumeOrigin()) / VOLUME;
    return irradianceVolume.SampleLevel(float3(uv.xy, (uv.z + slab) / 2), 0);
}

void localLight(float3 at, float3 sky, inout Light light, inout float3 bounce) {
    if ((g.rays & LAYOUT_RAYS_CANOPY) != 0) {
        ProbeLight l = probesAt(at);
        light.sky = lerp(light.sky, onFace(l, float3(0, 0, 1)), l.weight);
        bounce = lerp(bounce, onFace(l, float3(0, 0, -1)), l.weight);
        if (s_around.weight == 0 && l.weight > 0) lookAround(l);
        return;
    }
    float fade = volumeFade(at);
    if (fade <= 0) return;
    float4 upper = gathered(at, 0), lower = gathered(at, 1);
    float scale = 1 / frameData[0].postScale;
    light.sky = lerp(light.sky, upper.a * sky + upper.rgb * scale, fade * 0.83);
    bounce = lerp(bounce, lower.a * bounce + lower.rgb * scale, fade);
}
