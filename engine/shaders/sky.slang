implementing orogen;

// The sky that a surface at `at` mirrors along `dir`, which has the axes of that place, and which strays by `blur` radians.
float3 skyDome(float3 clear, float3 at, float3 dir, float blur = 0) {
    float away = smoothstep(10000, 60000, length(at));
    float3 gain = lerp(1, frameData[0].domeGain, smoothstep(0.02, 0.34, dir.z) * (1 - away));
    float3 sky = reflectedSky(clear, at, dir, blur) * gain;
    // Far off other clouds hang over it than over the eye.
    float veil = away > 0 && g.weatherOn > 0 ? away * weatherAt(at.xy).cloud : 0;
    return veil > 0 ? lerp(sky, lightAt(at, 1).sky * ((1 + 1.5 * dir.z) / (2 * PI)), veil) : sky;
}

// The same for water, which can lie far below the air that the eye looks through.
float3 skyTowards(float3 at, float3 dir, float blur = 0) {
    float below = smoothstep(3000, 8000, -at.z);
    float3 sky = below < 1 ? sampleSkyView(dir).rgb : 0;
    if (below > 0) {
        float3 sun = sunAt(at.xy);
        sky = lerp(sky, airRadiance(air(max(g.eye.z + at.z, 1), dir.z, FAR, sun.z, dot(dir, sun), 6)), below);
    }
    return skyDome(sky, at, dir, blur);
}

// The sea where no tile is drawn, as far as the limb of the globe.
float3 distantSea(float3 dir, float dist) {
    float3 at = float3(offSphere(dir * dist).xy, -g.eye.z), view = upright(-dir, at.xy);
    Waves waves = wavesAt(at, view, LAYOUT_OCEAN_DEPTH, 0, 0, 1, g.pixelAngle * dist);
    Light light = lightAt(at, 1);
    return farIce(waterRadiance<false>(0, LAYOUT_OCEAN_DEPTH, 1, waves, at, view, light, (BiomeBlend)0).rgb, at, view, g.pixelAngle * dist, light);
}

void drawSky(inout Aerial path, float2 uv, float3 dir, float cosSun, float cloudAlpha) {
    // From above the air its glow shows as a rim.
    if (g.eye.z > TOP) path.radiance += (1 - path.through) * airglow(0);
    path.radiance += path.through * beyondAir(dir, path.radiance);
    float4 ice = 0, cumulus = 0;
    if (dir.z > FAIR_HORIZON.x) ice = upperClouds<false>(dir, cosSun);
    if (cloudy(dir)) cumulus = cumuliOut[int2(uv * g.screen)];
    // The narrow solar disc sees the full extinction, including forward scattering.
    if (dot(dir, g.day.xyz) > 0.9999) {
        float r = length(dir - g.day.xyz) / LAYOUT_SUN_ANGLE;
        float edge = 0.6 * g.pixelAngle / LAYOUT_SUN_ANGLE;
        float disc = 1 - smoothstep(1 - edge, 1 + edge, r);
        float limb = (0.4 + 0.6 * sqrt(saturate(1 - r * r))) / 0.8;
        float3 sun = SUN * (disc * limb / (PI * LAYOUT_SUN_ANGLE * LAYOUT_SUN_ANGLE));
        float3 beam = dir.z < 0 && g.eye.z <= TOP ? sunlight(g.eye.z, dir.z) : path.through;
        path.radiance += beam * sun * pow(saturate(1 - cloudAlpha), 3) * (1 - ice.a) * pow(saturate(1 - cumulus.a), 4);
    }
    float4 clouds = compositeOver(cumulus, ice);
    path.radiance = clouds.rgb + (1 - clouds.a) * path.radiance;
}

float4 compositeOver(float4 front, float4 back) {
    return front + (1 - front.a) * back;
}

float4 dustVeil(View ray) {
    float top = g.landLevel + DUST_DEEP - g.eye.z;
    float enter = top > 0 ? 0 : ray.dir.z < 0 ? top / ray.dir.z : FAR;
    float leave = top > 0 && ray.dir.z > 0 ? top / ray.dir.z : ray.far;
    float dusty = clamp(min(leave, ray.far) - enter, 0, 20000);
    float alpha = exp(min(top, 0) / 3200) * (1 - exp(-dusty * g.dust / 700));
    return alpha * float4(float3(0.60, 0.47, 0.30) * levelLight(cameraLight()) / PI, 1);
}

[[vk::binding(BIND_AIR_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> airOut;

// The clouds, dust and fog in front of whatever ends a ray.
float4 airInFront(View ray, float2 pixel, float4 cloudLayer) {
    float4 veil = sampleGroundFog(pixel, ray.far);
    if (g.dust > 0) veil = compositeOver(veil, dustVeil(ray));
    return lerp(compositeOver(veil, cloudLayer), compositeOver(cloudLayer, veil), cloudImmersion());
}

// The host draws the cloud map while there is weather, and over the base of the low clouds.
float4 cloudsInFront(View ray, float2 pixel) {
    if (g.eye.z <= cloudBase()) {
        // Before ground that lies beneath them there are none.
        float low = ragFloor(cloudBase() + min(hangs(ray.dir.xy * min(ray.far, 200000)), 0));
        if (g.weatherOn <= 0 || ray.rawDepth != 0 && max(g.eye.z, rayAltitude(g.eye.z, ray.far, ray.dir.z)) <= low) return 0;
    }
    return closing(sampleClouds(pixel, ray.rawDepth));
}

float4 surfaceInAir(float4 surface, View ray, float2 pixel) {
    Aerial path = cameraAir(pixel / g.screen, ray.dir, ray.far, dot(ray.dir, g.sun), 12);
    float4 front = airInFront(ray, pixel, cloudsInFront(ray, pixel));
    return float4(front.rgb + (1 - front.a) * (path.radiance + path.through * surface.rgb), surface.a);
}

// Each pixel gets its air from one of three passes: those of a lake and of the sky have lists.
[shader("compute")]
[numthreads(LAYOUT_RESOLVE_SIDE, LAYOUT_RESOLVE_SIDE, 1)]
void airLand(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= uint2(g.screen))) return;
    float2 pixel = id.xy + 0.5;
    View ray = viewRay(float4(pixel, 0, 1), 1);
    float4 surface = opaque.Load(int3(id.xy, 0));
    if (ray.far < FAR && surface.a >= 0) airOut[id.xy] = surfaceInAir(surface, ray, pixel);
}

// Where the bit of a word stands that has `n` below it.
uint bitAt(uint mask, uint n) {
    uint at = 0;
    [unroll] for (uint half = 16; half > 0; half /= 2) {
        uint low = countbits(mask >> at & (1u << half) - 1);
        if (n >= low) n -= low, at += half;
    }
    return at;
}

// A wave takes as long for one pixel as for one on each lane. So it looks through nearly two for each, of which about half rest, and shares out
// those that are due. What is left by the shores, or before there is a history, has a second pass, for a loop makes rays twice as slow.
void airLake<let pass : uint>(uint3 id) {
    static const uint LANES = 32, BUSY = 30;
    uint slot = slotOf(id), n = WaveGetLaneIndex() + pass * LANES;
    uint2 two[2] = { 0, 0 };
    bool due[2] = { false, false };
    if (slot % LANES < BUSY) {
        [unroll] for (uint k = 0; k < 2; k++)
            due[k] = listed(2 * (slot / LANES * BUSY + slot % LANES) + k, LAYOUT_KIND_LAKE, two[k]) && !waterRests(two[k]);
    }
    uint first = WaveActiveBallot(due[0]).x, second = WaveActiveBallot(due[1]).x, before = countbits(first);
    uint2 early = WaveReadLaneAt(two[0], bitAt(first, n) & 31), late = WaveReadLaneAt(two[1], bitAt(second, n - before) & 31);
    if (n >= before + countbits(second)) return;
    uint2 at = n < before ? early : late;
    float2 pixel = at + 0.5;
    View ray = viewRay(float4(pixel, 0, 1), 1);
    float virtualDepth;
    float4 surface = lakeSurface(opaque.Load(int3(at, 0)), ray, virtualDepth);
    if (surface.a < 0) pixels[mirrorSlot(at)] = asuint(virtualDepth);
    airOut[at] = surfaceInAir(surface, ray, pixel);
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void airLakes(uint3 id : SV_DispatchThreadID) { airLake<0>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void airShores(uint3 id : SV_DispatchThreadID) { airLake<1>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void restLakes(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, LAYOUT_KIND_LAKE, at) || !waterRests(at)) return;
    float4 mean = 0;
    bool near = true;
    [unroll] for (uint k = 0; k < 4; k++) {
        float4 one = airOut[int2(at) + BESIDE[k]];
        mean += one / 4;
        near = near && one.a < 0;
    }
    airOut[at] = float4(mean.rgb, near ? mean.a : 0);
    pixels[mirrorSlot(at)] = pixels[mirrorSlot(int2(at) + BESIDE[0])];
}

// Lists the sky's pixels that are due a march through the cumuli, or have nothing to go by.
[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void recallClouds(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, LAYOUT_KIND_SKY, at)) return;
    float3 dir = viewRay(float4(at + 0.5, 0, 1), 1).dir;
    if (!cloudy(dir) || (g.weatherOn > 0 && fairAt(placeAlong(dir, g.eye.z, cumuliAway(dir)).xy).cumulus <= 0)) {
        cumuliOut[at] = 0;
        return;
    }
    float4 seen;
    bool due = all(int2(at & 1) == cloudTurn());
    if (due || !rememberedCumuli(dir, seen)) enlist(LAYOUT_KIND_CLOUD, at);
    else cumuliOut[at] = seen;
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void marchClouds(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, LAYOUT_KIND_CLOUD, at)) return;
    float3 dir = viewRay(float4(at + 0.5, 0, 1), 1).dir;
    float4 seen;
    bool known = rememberedCumuli(dir, seen);
    if (known) s_turn = floor(g.jitterIndex / 4);
    float away, cosSun = dot(dir, g.sun);
    float4 fresh = cumuli<false>(dir, cosSun, at + 0.5, away);
    if (fresh.a > 0) fresh = behindAir(fresh, (at + 0.5) / g.screen, dir, away, cosSun);
    if (known) {
        float keep = 0.5 * (1 - smoothstep(0.18, 0.80, abs(fresh.a - seen.a)));
        fresh = lerp(fresh, seen, keep);
    }
    cumuliOut[at] = fresh;
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void airSky(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, LAYOUT_KIND_SKY, at)) return;
    float2 pixel = at + 0.5, uv = pixel / g.screen;
    View ray = toSea(viewRay(float4(pixel, 0, 1), 1));
    float4 cloudLayer = cloudsInFront(ray, pixel);
    float4 front = airInFront(ray, pixel, cloudLayer);
    if (front.a >= 1) {
        airOut[at] = float4(front.rgb, 0);
        return;
    }
    float cosSun = dot(ray.dir, g.sun);
    Aerial path;
    if (ray.far < FAR) {
        path = cameraAir(uv, ray.dir, ray.far, cosSun, 12);
        path.radiance += path.through * distantSea(ray.dir, ray.far);
    } else if (g.eye.z <= TOP) {
        float4 lookup = sampleSkyView(ray.dir);
        path.radiance = lookup.rgb * polarized(cosSun);
        path.through = ray.dir.z >= 0 ? sunlight(g.eye.z, ray.dir.z) : lookup.a;
    } else {
        path = cameraAir(uv, ray.dir, ray.far, cosSun, 20);
    }
    if (ray.far == FAR) drawSky(path, uv, ray.dir, cosSun, cloudLayer.a);
    airOut[at] = float4(front.rgb + (1 - front.a) * path.radiance, 0);
}
