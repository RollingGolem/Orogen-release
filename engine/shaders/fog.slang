implementing orogen;

[[vk::binding(BIND_GROUND_FOG, 0)]] Sampler2D<float4> groundFog;
[[vk::binding(BIND_FOG_DEPTH, 0)]] Sampler2D<float> fogDistance;
[[vk::binding(BIND_GROUND_FOG_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> groundFogOut;
[[vk::binding(BIND_FOG_DEPTH_OUT, 0)]]
[[vk::image_format("r32f")]]
RWTexture2D<float> fogDepthOut;

static const float SHAFT_END = 3600;
static const float MIST_END = LAYOUT_FOG_SIDE * (1u << (2 * LAYOUT_FOG_LAYERS - 3)); // The rim of the widest map.

// Drops turn the sun back at 42 degrees from the point across from it, and once more at 51 with the colours the other way round.
float3 rainbow(float antisolar) {
    if (g.sun.z <= 0 || antisolar < 0.5) return 0;
    float turn = degrees(acos(clamp(antisolar, -1, 1)));
    float3 first = (turn - float3(42.2, 41.5, 40.7)) / 0.75, second = (turn - float3(50.6, 51.8, 53.3)) / 1.1;
    // It is brighter within the bow than between the two.
    return 1.0 * exp(-first * first) + 0.28 * exp(-second * second) + 0.10 * smoothstep(42, 39, turn);
}

// What falls at a place, in shafts from where the sheet is thick: its extinction per metre, and how much of it is snow.
float2 falling(float2 rel, float z, float rate) {
    // Snow that falls through the base of the clouds melts in warm valleys.
    float deep = (cloudBase() + hangs(rel) + 620 - z) / 1080;
    if (deep <= 0 || rate <= 0) return 0;
    float ice = frost(climateAt(rel, z).air + warmerAt(rel));
    float flake = 1 - 0.67 * smoothstep(0, cloudRise(), z - g.landLevel), scud = 0.00027 * smoothstep(0.78, 0.38, deep);
    float2 flow = worldAt(float3(rel, 0)).xy - g.cloudDrift * 0.5 + (z - g.landLevel) * g.wind * lerp(0.023, 0.25, ice);
    float band = noiseVolume.SampleLevel(float3(flow / 4096, z / 1600), 0).x;
    float shaft = smoothstep(-0.10, 0.14, broadRolls(spotAt(rel - (cloudBase() - z) * 0.1 * g.wind, 0)).x);
    float density = pow(rate, 0.63) * (0.00025 * (1 - ice) + scud) + rate * 0.00116 * flake * ice;
    return float2(saturate(deep) * density * (0.39 + 1.28 * smoothstep(0.2, 0.8, band)) * lerp(0.35, 2, shaft), ice);
}

// The bow that sunlit rain along a ray turns back. The rain itself is part of the air.
float3 bowAlong(View ray, uint2 pixel) {
    float3 bow = rainbow(-dot(ray.dir, g.sun));
    if (all(bow <= 0.001)) return 0;
    float end = min(ray.far, AERIAL_MAX), start = 0, depth = 0, phase = 0.26 + 0.48 * framePhase(interleavedNoise(pixel));
    if (g.eye.z < cloudBase() && ray.dir.z > 0) end = min(end, reachAltitude(g.eye.z, ray.dir.z, cloudBase() + 60));
    float first = clearWeather(0, ray.dir.xy).y;
    float3 sum = 0;
    [loop] while (start < end && depth < 4) {
        float next = min(end, start * 1.38 + 121), d = lerp(start, next, phase), z = rayAltitude(g.eye.z, d, ray.dir.z);
        float2 rel = ray.dir.xy * d, fall = d < first ? 0 : falling(rel, z, weatherAt(rel).rain);
        float held = fall.x * (next - start), column = held > 0 ? cloudDepth(rel, z) : 0;
        if (held > 0 && column < OPAQUE_CLOUD) sum += exp(-depth - column) * (1 - exp(-held)) * (1 - fall.y) * daylight(z, g.sun.z).sun;
        depth += held;
        start = next;
    }
    return bow * sum / PI;
}

float fogShadow(float3 at, float d) {
    uint level = d < 28 ? 1 : d < 113 ? 2 : 3;
    SunLevel sun = sunLevels[level];
    if (sun.texel == 0) return 1;
    float3 q = sunSpace(sun, at);
    float edge = max(abs(q.x), abs(q.y));
    if (edge >= SUN_EDGE) return 1;
    float beam = sunPCF(sun.layer, sunUV(q.xy), q.z + 1.4 * sun.texel / LAYOUT_SUN_DEPTH);
    return lerp(beam, 1, smoothstep(0.84, SUN_EDGE, edge));
}

// The mist of the land close by, and the tatters of vapour over the ground. Wind stretches condensing vapour into narrow strands. All scales
// tile through the eye and wind wraps, and follow the surface of standing water.
float2 groundMist(float3 p, Mist mist, float lift, float water, float shelter, float rain, float d) {
    float valley = mistDensity(mist);
    if (lift > 30) return float2(valley, 0);
    float3 world = worldAt(p);
    float2 flow = world.xy - g.cloudDrift * 0.0625;
    float2 axis = 3 * downwind(flow);
    float3 puffs = float3(axis / float2(1024, 512), world.z / 78);
    float3 broad = noiseVolume.SampleLevel(puffs, 0).xyz - 0.5;
    float3 curl = float3(axis / float2(256, 64), world.z / 13) + 0.31 * broad;
    float3 fine = noiseVolume.SampleLevel(curl, 0).xyz - 0.5;
    float clump = broad.x + 0.57 * broad.y + 0.56 * fine.x + 0.45 * fine.y;
    float body = smoothstep(0.02, 0.43, clump + 0.07 * water + 0.17 * shelter);
    float reach = 1 - smoothstep(16, 30, lift);
    valley *= lerp(1, 0.8 + 1.4 * body, reach); // One on average.
    if (body <= 0) return float2(valley, 0);
    float thread = noiseVolume.SampleLevel(curl * float3(2, 4, 3) + fine * 0.27, 0).x - 0.5;
    float rise = 0.78 + 0.7 * water + 4.1 * shelter + 2.9 * broad.z + 1.8 * fine.y;
    float thickness = max(0.32, 0.43 + 1.52 * body + 1.8 * shelter + fine.z);
    float offset = (lift - rise - 0.66 * thread) / thickness;
    float band = exp2(-offset * offset) * saturate(0.55 + 0.84 * fine.x + 0.87 * thread);
    float damp = 0.013 * rain + 0.26 * mist.full;
    float tatters = body * (band + 0.087 * exp(-lift / 6));
    return float2(valley, damp * tatters * smoothstep(0.6, 4, d) * (1 + 0.24 * water + 0.8 * shelter) * reach);
}

// How readily this air condenses where the wind is driven up over a crest. The sea lends its shores what dry air lacks.
float spindrift(float salt) {
    return smoothstep(13, 24, length(g.wind)) * smoothstep(0.55, 0.92, g.humidity + 0.35 * salt) * (1 - saturate(2 * g.dust));
}

struct Spindrift {
    float density; // Extinction at the ground.
    float depth;   // Metres over which it thins with height.
};

// Mist that gusts strip off a crest and draw out in ribbons down its lee.
Spindrift spindriftAt(float3 at, Raster r, float z) {
    Spindrift s = { 0, 1 };
    float amount = spindrift(sharesAt(r.lattice, r.layer).salt);
    if (amount <= 0) return s;
    const float REACH = 32;
    float2 away = REACH * windward();
    float before = footing(underfoot(at - float3(away, 0))).z, after = footing(underfoot(at + float3(away, 0))).z;
    float further = footing(underfoot(at - float3(2 * away, 0))).z;
    float crest = max(z - 0.5 * (before + after), 0.85 * (before - 0.5 * (further + z)));
    crest = smoothstep(0.1, 3.2, crest);
    if (crest <= 0) return s;
    float2 p = worldAt(at).xy;
    float gust = gustNow(p);
    float2 q = onTheWind(p);
    // Two widths of strand, bent out of step, so that no row of them shows from above.
    float2 curl = noiseVolume.SampleLevel(float3(q / 256, g.time * (12 / ANIMATION_PERIOD)), 0).xy - GRAIN;
    float strand = noiseVolume.SampleLevel(float3(q / float2(512, 128) + 0.7 * curl, 0.3 + g.time * (24 / ANIMATION_PERIOD)), 0).x
                 + 0.7 * noiseVolume.SampleLevel(float3(q / float2(256, 64) - 0.9 * curl.yx, 0.7 + g.time * (40 / ANIMATION_PERIOD)), 0).y - GRAIN.x - 0.7 * GRAIN.y;
    float ribbon = smoothstep(-0.10, 0.34, strand + 0.5 * curl.y + 0.35 * (gust - 0.55));
    s.density = 0.11 * amount * crest * ribbon * smoothstep(0.15, 0.8, gust);
    s.depth = 0.7 + 1.9 * crest * gust;
    return s;
}

float shaftLight(float optical) {
    float direct = exp(-optical);
    // A thin cloud also passes a broader, weaker forward lobe.
    return direct + 0.26 * (1 - direct) * exp(-0.28 * optical);
}

static const float SPREAD = 200; // Metres.

// The mist of the land along a ray from `start` on. Over it steps grow with the distance, or leap most of the way down to its ceiling, and
// within it they are as short as it takes to follow how deep the ray lies.
float4 valleyFog(View ray, float2 uv, float start, float pick) {
    float end = min(ray.far, MIST_END), cosSun = dot(ray.dir, g.sun);
    if (end <= start) return 0;
    float height = rayAltitude(g.eye.z, start, ray.dir.z), through = 1, reach = 0, spot = 0;
    Mist here = mistOver(offSphere(ray.dir * start).xy, height, g.pixelAngle * start);
    float3 glow = 0;
    [loop] for (int i = 0; i < 64 && start < end && through > 0.003; i++) {
        float sinks = -ray.dir.z - start / PLANET, over = -here.depth * FOG_THICK;
        if (sinks <= 0 && over > 120 && ray.far == FAR) break;
        float stride = over > 60 ? 110 + 0.155 * start : 40 + 0.04 * start, down = over / max(sinks, 1e-4);
        stride = over <= 0 ? min(stride, 0.3 * FOG_THICK / max(abs(sinks), 1e-4)) : sinks > 0 ? max(min(stride, down + 1), 0.6 * down) : stride;
        float next = min(end, start + stride);
        float beyond = rayAltitude(g.eye.z, next, ray.dir.z);
        Mist there = mistOver(offSphere(ray.dir * next).xy, beyond, g.pixelAngle * next);
        Mist between = { 0.5 * (here.full + there.full), 0.5 * (max(here.depth, 0) + max(there.depth, 0)) };
        float hidden = 1 - exp(-between.full * (next - start) * meanMist(here.depth, there.depth));
        if (hidden > 0) {
            float enters = here.depth < 0 ? lerp(start, next, -here.depth / (there.depth - here.depth)) : start, d = 0.5 * (enters + next);
            glow += through * hidden * mistGlow(between, sunAlong(g.eye.z, g.sun.z, cosSun, d, height), cosSun, ray.dir.z);
            reach += through * hidden * d;
            // The shade of the relief at one place stands for them all, taken as often as it hides what lies behind.
            float share = through * hidden / (1 - through * (1 - hidden));
            if (pick < share) {
                pick /= share;
                spot = lerp(enters, next, pick);
            } else pick = (pick - share) / (1 - share);
            through *= 1 - hidden;
        }
        here = there;
        height = beyond;
        start = next;
    }
    if (through >= 1) return 0;
    // It is lit as the place is where most of it lies, above it, and seen through the air before that.
    reach /= 1 - through;
    float3 at = offSphere(ray.dir * reach);
    const float BESIDE = 160;
    float deep = mistOver(at.xy, g.eye.z + at.z, 0).depth, towards = mistOver(at.xy + BESIDE * flatDirection(g.sun), g.eye.z + at.z, 0).depth;
    at.z += FOG_THICK * max(deep, 0);
    // Droplets carry light past the edge of a shadow as far as it takes to turn about.
    float2 aside = SPREAD * sqrt(frac(13.7 * pick)) * float2(cos(2 * PI * pick), sin(2 * PI * pick));
    Light light = lightAt(at, reliefSun(offSphere(ray.dir * spot).xy + aside, g.eye.z + at.z));
    // The sides of its billows that face a low sun shine, and the others lie in shade.
    glow.x *= clamp(1 + (deep - towards) * (FOG_THICK / BESIDE) / max(light.rise, 0.15), 0.4, 1.8);
    Aerial air = cameraAir(uv, ray.dir, reach, cosSun, 6);
    return float4(air.radiance * (1 - through) + air.through * (glow.x * light.sun + glow.y * light.sky + glow.z * 0.12 * levelLight(light)), 1 - through);
}

// How a great fall stirs the water under a place, and the raster that tells.
float boilUnder(float3 at, int level, out Raster r) {
    r = rasterUnder(at.xy, level, DRAINED);
    Channel channels[4];
    float boil = 0;
    if (r.layer < 0 || !channelsAt(r, channels)) return 0;
    [unroll] for (int k = 0; k < 4; k++) boil = max(boil, poolOf(channels[k]));
    return boil;
}

static const float SPRAY_RANGE = 1500; // Metres.

// The spray of a great fall along a ray: it stands over the pool and climbs far above the lip, in billows that the wind carries off.
float4 plumeAlong(View ray, uint2 pixel) {
    static const int STEPS = 32;
    float reach = min(ray.far, SPRAY_RANGE), phase = framePhase(interleavedNoise(pixel)), through = 1, start = 0;
    float3 sky = 0.9 * frameData[0].camSky / PI, glow = 0;
    // Light that leaves so thick a cloud has met many drops.
    float3 sun = daylight(g.eye.z, g.sun.z).sun * min(0.54, 0.05 + hgPhase(dot(ray.dir, g.sun), 0.66));
    [loop] for (int i = 0; i < STEPS && through > 0.01; i++) {
        float end = reach * pow((i + 1.0) / STEPS, 1.5), stride = end - start;
        float3 at = offSphere(ray.dir * (start + phase * stride));
        start = end;
        Raster r;
        float boil = boilUnder(at, DRAINED + 2, r);
        if (boil <= 0) continue;
        float lift = max(0, g.eye.z + at.z - waterLevel(waterPatch(r), frac(r.lattice)));
        float3 p = worldAt(at) - float3(g.cloudDrift, g.time * (4096 / ANIMATION_PERIOD));
        float2 billow = grain(p, 128, 0) + 0.5 * grain(p, 32, 0) - 1.5 * GRAIN;
        float density = 0.03 * boil * boil * saturate(0.4 + 3 * billow.x + 1.8 * billow.y) * exp(-lift / 50) * smoothstep(SPRAY_RANGE, 0.7 * SPRAY_RANGE, start);
        float passed = exp(-density * stride);
        glow += through * (1 - passed) * (sky + sun * raisedSun(r, lift, openAt(r.lattice, r.layer)));
        through *= passed;
    }
    return float4(glow, 1 - through);
}

// Spray hangs over the plunge pool, where the resolved surface falls below
// the reach-averaged water level. The two grids agree over still water.
float riverSpray(float3 at) {
    Raster reach = rasterUnder(at.xy, DRAINED + 2, DRAINED + 2);
    if (reach.layer < 0) return 0;
    int4 h = waterPatch(reach);
    if (any(h == DRY) || all(h == h.x)) return 0;
    float head = waterLevel(h, frac(reach.lattice));
    float3 p = localAt(at);
    if (abs(p.z - head) > 6) return 0;
    Raster pool = rasterUnder(at.xy, DRAINED + 5, DRAINED + 3);
    if (pool.layer < 0) return 0;
    h = waterPatch(pool);
    if (any(h == DRY)) return 0;
    float stage = waterLevel(h, frac(pool.lattice));
    float drop = smoothstep(0.44, 1.87, head - stage);
    if (drop <= 0) return 0;
    p.xy -= g.cloudDrift / 16;
    p.z -= g.time * (768 / ANIMATION_PERIOD);
    float2 curl = grain(p, 8, 0) - GRAIN;
    float lift = max(0, g.eye.z + at.z - stage - 0.52 - 1.8 * curl.x);
    return drop * max(0, 0.10 + 0.17 * curl.y) * exp2(-0.34 * lift * lift);
}

float4 marchFog(View ray, uint2 pixel, float local, float span) {
    FrameData frame = frameData[0];
    float rain = g.precipitation * (1 - g.snow);
    float cosine = dot(ray.dir, g.sun);
    bool lit = g.sun.z > LAYOUT_MIN_SUN_Z;
    float shafts = lit ? saturate(g.humidity * 0.6 + 0.48 * rain) : 0;
    bool drifting = spindrift(1) > 0;
    if (ray.far <= 0.2 || local <= 0 || (g.fog + rain + frame.aerosol <= 0 && shafts <= 0 && !drifting)) return 0;

    float3 incident = frame.camSky;
    float3 direction = normalize(float3(ray.dir.xy, 0.38 + abs(ray.dir.z)));
    float3 sky = reflectedSky(sampleSkyView(direction).rgb, 0, direction) * frame.domeGain;
    float3 diffuse = lerp(incident / PI, min(sky, 1.5 * incident / PI), 0.32);
    diffuse = lerp(luma(diffuse), diffuse, 0.79);
    float3 sun = daylight(g.eye.z, g.sun.z).sun;
    float3 beam = sun * min(0.54, hgPhase(cosine, 0.66));
    float phase = framePhase(interleavedNoise(pixel));
    float steps = min(g.fog + rain > 0 || drifting ? 21 : 9, 6 + 2.5 * log2(1 + span * 0.13));
    float3 radiance = 0;
    float through = 1;
    float stepStart = 0;
    float2 last = float2(0, g.eye.z - g.floorHeight); // The sample before: its distance, and its height over the ground.
    [loop] for (int i = 0; i < steps && through > 0.012; i++) {
        // Short steps at both ends catch the film against a distant riverbank.
        float end = span * smoothstep(0, steps, i + 1);
        float dt = end - stepStart;
        float d = stepStart + phase * dt;
        stepStart = end;
        float3 at = offSphere(ray.dir * d);
        float skyGap = 1;
        float open = 1;
        float valley = 0;
        Mist mist = { 0, -1 };
        float density = frame.aerosol * (1 - smoothstep(16, 25, d));
        if (d < 260) density += riverSpray(at) * (1 - smoothstep(150, 260, d));
        if (g.fog + rain > 0 || drifting) {
            Raster r = underfoot(at);
            Footing land = footing(r);
            float water = smoothstep(-0.26, 0.41, -land.clearance);
            float lift = g.eye.z + at.z - land.z + min(0, land.clearance);
            if (lift < -r.cell) continue;
            if (lift < 30) skyGap = saturate(skyAt(r).x);
            float shelter = saturate(2.7 * (1 - skyGap));
            if (g.fog + rain > 0) {
                mist = mistOver(at.xy, g.eye.z + at.z, 0);
                float2 vapour = groundMist(at, mist, max(0, lift), water, shelter, rain, d);
                valley = vapour.x;
                density += vapour.x + vapour.y;
            }
            // The ribbons are thinner than a step, so take their mean over it.
            float climb = (lift - last.y) / max(d - last.x, 0.01), low = max(0, lift - abs(climb) * dt * 0.5);
            last = float2(d, lift);
            if (drifting && low < 8) {
                Spindrift drift = spindriftAt(at, r, land.z);
                float high = low + abs(climb) * dt;
                density += drift.density * meanExponential(low / drift.depth, high / drift.depth);
            }
            if (lit && lift < BLOCKER_RANGE) open = raisedSun(r, lift, softlyOpenAt(r.lattice, r.layer));
            if (rain > 0) {
                float2 sheet = worldAt(at).xy - g.cloudDrift * 0.1875 + (g.eye.z + at.z) * (g.wind * 0.023);
                float curtain = noiseVolume.SampleLevel(float3(sheet / 256, 0.43), 0).x;
                density += rain * (0.000038 + 0.00058 * smoothstep(0.48, 0.79, curtain));
            }
        }
        density += shafts * 0.000012;
        if (density <= 0) continue;

        float visible = 0;
        if (lit && open > 0) {
            visible = open * shaftLight(cloudDepth(at.xy, g.eye.z + at.z));
            if (d < 375 && visible > 0.001) visible *= fogShadow(at, d);
        }
        float3 dome = diffuse * (0.49 + 0.39 * skyGap);
        ProbeLight l = {};
        if ((g.rays & LAYOUT_RAYS_CANOPY) != 0) {
            // Mist in a wood takes the light of the wood.
            l = probesAt(at);
            dome = lerp(dome, rayLux() * l.mean, l.weight);
        }
        float3 scatter = dome + beam * (visible * exp(-mistSunward(mistAbove(mist), g.sun.z)));
        if (valley > 0) {
            float3 glow = mistGlow(mist, g.sun.z, cosine, ray.dir.z);
            float3 round = skyGap * (glow.y * incident + glow.z * 0.12 * (incident + sun * saturate(g.sun.z)));
            round = lerp(round, (glow.y + glow.z) * PI * rayLux() * l.mean, l.weight);
            scatter = lerp(scatter, glow.x * visible * sun + round, valley / density);
        }
        float transmission = exp(-density * dt);
        radiance += through * (1 - transmission) * scatter;
        through *= transmission;
    }
    // Beyond the steps the ribbons are a film over what the ray meets.
    if (drifting && ray.far > span && ray.far < 4000 && through > 0.01) {
        float3 at = offSphere(ray.dir * ray.far);
        Raster r = underfoot(at);
        Footing land = footing(r);
        Spindrift drift = spindriftAt(at, r, land.z);
        if (drift.density > 0) {
            float facing = dot(-ray.dir, normalize(float3(-land.slope, 1)));
            float veil = through * (1 - exp(-0.45 * drift.density * drift.depth / max(facing, 0.2))) * smoothstep(4000, 1500, ray.far);
            radiance += veil * (0.88 * diffuse + beam * shaftLight(cloudDepth(at.xy, g.eye.z + at.z)) * softlyOpenAt(r.lattice, r.layer));
            through -= veil;
        }
    }
    // Above the ground layer only the cloud columns shape the long rays.
    if (shafts > 0 && ray.far > span && through > 0.01) {
        float end = min(ray.far, SHAFT_END);
        if (ray.dir.z > 0) end = min(end, (cloudBase() - g.eye.z) / ray.dir.z);
        float dt = max(0, end - span) / 16;
        float energy = 0;
        [loop] for (int j = 0; j < 16 && dt > 0; j++) {
            float d = span + (j + phase) * dt;
            float3 p = ray.dir * d;
            energy += shaftLight(cloudDepth(p.xy, g.eye.z + p.z));
        }
        radiance += through * beam * (energy * dt * shafts * (0.000004 + 0.000147 * rain));
    }
    return float4(radiance, 1 - through) * local;
}

float logDistance(float far) {
    return log2(clamp(far, 0.05, g.mist > 0 ? MIST_END : g.weatherOn > 0 ? AERIAL_MAX : SHAFT_END));
}

[shader("compute")]
[numthreads(LAYOUT_SKY_GROUP, LAYOUT_SKY_GROUP, 1)]
void groundFogCompute(uint3 id : SV_DispatchThreadID) {
    uint2 size = (uint2(g.screen) + LAYOUT_FOG_SCALE - 1) / LAYOUT_FOG_SCALE;
    if (any(id.xy >= size)) return;
    int2 pixel = min(int2(g.screen) - 1, int2(id.xy) * LAYOUT_FOG_SCALE + LAYOUT_FOG_SCALE / 2);
    View ray = toSea(viewRay(float4(pixel + 0.5, 0, 0), 1));
    float tag = opaque.Load(int3(pixel, 0)).a;
    if (tag < 0) ray.far = lakeDistance(ray, taggedDepth(tag));
    fogDepthOut[id.xy] = logDistance(ray.far);
    float local = 1 - smoothstep(360, 930, g.eye.z - g.floorHeight);
    float span = min(ray.far, 600 * local);
    float4 mist = marchFog(ray, id.xy, local, span);
    if (frameData[0].falls > 0) mist = compositeOver(plumeAlong(ray, id.xy), mist);
    if (g.mist > 0 && mist.a < 0.999) mist = compositeOver(mist, valleyFog(ray, (pixel + 0.5) / g.screen, span, framePhase(interleavedNoise(id.xy))));
    if (g.weatherOn > 0) mist.rgb += (1 - mist.a) * bowAlong(ray, id.xy);
    groundFogOut[id.xy] = mist;
}

// Filter the jittered steps spatially. Weight by relative depth to keep
// shafts behind branches, scaling the mist back over thin silhouettes.
float4 sampleGroundFog(float2 pixel, float far) {
    int2 size = (int2(g.screen) + LAYOUT_FOG_SCALE - 1) / LAYOUT_FOG_SCALE;
    float2 p = pixel / LAYOUT_FOG_SCALE;
    int2 centre = int2(floor(p));
    float depth = logDistance(far);
    float total = 0;
    float4 result = 0;
    [unroll] for (int j = -1; j <= 1; ++j) {
        [unroll] for (int i = -1; i <= 1; ++i) {
            int2 xy = clamp(centre + int2(i, j), 0, size - 1);
            float delta = depth - fogDistance.Load(int3(xy, 0));
            float2 offset = frac(p) - 0.5 - float2(i, j);
            float w = exp2(-1.48 * dot(offset, offset) - 13 * min(abs(delta), 7));
            result += w * exp2(min(0, delta + 0.065)) * groundFog.Load(int3(xy, 0));
            total += w;
        }
    }
    return result / total;
}
