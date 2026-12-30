implementing orogen;

// The frame pass: what the camera's place does to its light, air and exposure.

// How far the eye has the globe under it in place of a land around it.
float aloft() { return smoothstep(4000, 30000, g.eye.z); }

// The eye leaves what the air of a place adds to that of the globe behind as it climbs over the weather.
float nearLand() { return exp(-max(g.eye.z - g.landLevel - 3000, 0) / 4000); }

// How far the season at the foot of the eye is from cold to warm.
float mildness() { return smoothstep(-2, 18, climateAt(0, max(g.landLevel, 0)).air); }

// Dry air that nobody has soiled lets one see a hundred and sixty kilometres. What a biome adds stays below the weather. Plants, dust and damp feed
// it, so that a cold season is the clearest.
Haze hazeHere() {
    Haze haze = { 0.000006, 1 };
    float low = nearLand();
    float4 shares;
    uint4 ids = biomesAround(g.rootUv * ROOT + sheetOf(0), shares) & 15;
    for (uint i = 0; i < 4; i++) {
        Haze own = looks[ids[i]].haze;
        haze.density += low * shares[i] * own.density;
        haze.tint += low * shares[i] * (own.tint - 1);
    }
    haze.density *= lerp(1, lerp(0.40, 1, mildness()), low);
    // Above the forests, vapour hangs in the large valleys even in clear air.
    haze.density += 0.000019 * low * smoothstep(0.36, 0.66, g.humidity) * smoothstep(1500, 3700, g.landLevel);
    return haze;
}

// Keep the storm dome's directional variation at the brightness of the ambient light: `level` is what the sky as it is mirrored sheds on level ground.
float3 domeGain(float3 level, float3 irradiance) {
    if (g.weatherOn == 0) return 1;
    float cover = weatherAt(0).cloud * smoothstep(0, 420, cloudBase() - g.eye.z);
    float3 gain = irradiance / max(level, 1e-5);
    float white = luma(irradiance) / max(luma(level), 1e-5);
    return lerp(1, clamp(lerp(gain, white, 0.46), 0.48, 3.5), cover);
}

// The sky's light on level ground, and how far it leans east and north as shares of that.
float3 skyLean(uint lane, out float3 east, out float3 north) {
    float3 level = 0;
    east = north = 0;
    [loop] for (uint i = lane; i < 256; i += 32) {
        float up = (i + 0.5) / 256;
        float3 dir = float3(unitVector(i * (GOLDEN * 2 * PI)) * sqrt(1 - up * up), up);
        float3 sky = g.weatherOn > 0 ? reflectedSky(sampleSkyView(dir).rgb, 0, dir) : sampleSkyView(dir).rgb;
        level += sky * up;
        east += 0.5 * sky * dir.x;
        north += 0.5 * sky * dir.y;
    }
    level = max(WaveActiveSum(level), 1e-6);
    east = WaveActiveSum(east) / level;
    north = WaveActiveSum(north) / level;
    return level * (2 * PI / 256);
}

// In the shade of a wood the sky lights what the sun does not, and all turns blue. A camera there follows the light from blue to amber,
// and leaves its green alone.
float3 shadeBalance(float3 incident, Light local) {
    if ((g.rays & LAYOUT_RAYS_CANOPY) == 0) return 1;
    if (g.history == 0) return 1;
    ProbeLight l = probesAt(0);
    float3 around = onFace(l, float3(0, 0, 1));
    float shade = g.localLight * l.weight * smoothstep(0.7, 0.2, luma(around) / max(luma(local.sky), 1e-3));
    if (shade <= 0) return 1;
    float bluer = (around.b * incident.r) / max(around.r * incident.b, 1e-6);
    float gain = pow(clamp(bluer, 0.5, 3), 0.4 * shade);
    return float3(gain, 1, 1 / gain);
}

// Whether ice can lie on the sea in sight, however far eddies carry it, and whether a great fall is so near that `plumeAlong` meets its spray.
bool2 nearby(uint lane) {
    float high = max(g.eye.z, 2), horizon = 2 * PLANET * sqrt(high / (2 * PLANET + high)); // Its distance on the eye's map.
    bool2 found = false;
    for (uint k = lane; k < 128; k += 32) {
        // A spiral covers the disc evenly. Pools are some 400 m wide.
        float2 spot = sqrt(k / 128.0) * unitVector(2.39996 * k);
        Winter w = winterOf(seasonsOver(globeAt(horizon * spot)) + 1.8 - EDDIES, northAt(horizon * spot) > 0.5, 15, 0, SEA_MELTS);
        Raster r;
        found = found || bool2(max(w.closed, w.kept) > 0 && w.thick > 0 || brashOf(horizon * spot, 0) > 0, boilUnder(float3(SPRAY_RANGE * spot, 0), DRAINED, r) > 0);
    }
    return bool2(WaveActiveAnyTrue(found.x), WaveActiveAnyTrue(found.y));
}

// How far the film opens for so much light. A dim land stays dimmer than one by day.
float filmScale(float lux) { return 1.42 * PI / max(lux, 1e-6) * pow(min(lux / 3000.0, 1.0), 0.25); }

[shader("compute")]
[numthreads(32, 1, 1)]
void frameCompute(uint lane : SV_GroupIndex) {
    Light local = lightAt(0, 1);
    float3 east, north, gain = domeGain(skyLean(lane, east, north), local.sky);
    bool2 near = nearby(lane);
    if (lane != 0) return;
    Light clear = daylight(max(g.eye.z, 1.0), g.sun.z);
    // The land in view lies in the sun while the shadow of a single cloud passes over the eye.
    float overcast = g.weatherOn > 0 ? weatherAt(0).cloud * (1 - cloudImmersion()) : 0;
    Light around = lightAt(0, 1, overcast);
    float localLux = luma(around.sun + around.sky);
    float clearLux = luma(clear.sun + clear.sky);
    // From high up the film is set for the best lit ground in sight, which may lie far from the eye, or for the air past it, which stays
    // lit some degrees longer.
    float high = aloft();
    float best = cos(max(acos(clamp(g.sun.z, -1, 1)) + asin(horizonCosine(max(g.eye.z, 0))) - 0.08, 0));
    Light far = daylight(max(g.landLevel, 0), best);
    float lux = lerp(sqrt(localLux * clearLux), luma(far.sun + far.sky), high);

    FrameData frame = (FrameData)0;
    frame.rayLux = max(luma(levelLight(clear)), 1e-4);
    // Light is out of date by a factor of e once the sun has moved by 0.05 radians, or the clouds over the region let a quarter more or less through.
    const FrameData last = frameOut[0];
    frame.lampWay = g.sun;
    frame.through = g.weatherOn > 0 ? skyThrough(sheetColumn(weatherAt(0))) : 1;
    const float moved = distance(frame.lampWay, last.lampWay) / 0.05 + 4 * abs(log(frame.through / max(last.through, 1e-3)));
    frame.lightWay = fmod(last.lightWay + moved, 128);
    frame.cellClock = g.frameIndex & (1u << LAYOUT_CLOCK_FRAMES) - 1 | uint(8 * frame.lightWay) << LAYOUT_CLOCK_FRAMES;
    // Let a swimmer ride the long waves, including their horizontal drift, with no readback.
    if (g.eye.z < 2 && abs(g.floorHeight) < 0.001) {
        float depth = -footing(underfoot(0)).z;
        frame.swell = seaRise(g.travelled, reachOf(coastAt(0, depth), depth), 0.55) * (1 - smoothstep(0.36, 2, g.eye.z));
    }
    frame.icy = near.x ? 1 : 0;
    frame.falls = near.y ? 1 : 0;
    frame.camSun = local.sun;
    Haze haze = hazeHere();
    frame.haze = haze.density;
    frame.hazeTint = haze.tint;
    frame.salt = saltOver(coastAt(0), 1);
    frame.valleyGain = levelLight(around) / max(levelLight(clear), 1e-4);
    if (g.localLight > 0) {
        Forest trees = nearbyForest(0);
        float under = (g.eye.z - g.floorHeight) / max(1, trees.height);
        if (g.sun.z > LAYOUT_MIN_SUN_Z) {
            float cover = smoothstep(0.04, 0.36, trees.density) * (1 - smoothstep(0.45, 1.2, under));
            frame.aerosol = cover * (0.000044 + 0.00036 * g.humidity * g.humidity + 0.068 * g.fog);
        }
    }
    frame.camSky = local.sky;
    frame.skyEast = east * (1 - high);
    frame.skyNorth = north * (1 - high);
    frame.domeGain = gain;
    float rain = drenching(g.precipitation * (1 - g.snow));
    // A camera balances partway to the colour of the light that falls on the scene, less so in twilight, and leaves night blue.
    float3 incident = lerp(clear.sun * max(g.sun.z, 0.3) + clear.sky, levelLight(around) * (clearLux / max(localLux, 1e-6)), overcast);
    float3 balance = pow(luma(incident) / incident, lerp(0.3, 0.55, smoothstep(-0.02, 0.08, g.day.z)) * smoothstep(-0.25, -0.1, g.day.z));
    balance *= luma(incident) / luma(incident * balance);
    balance *= shadeBalance(incident, local);
    // While the sun is low photographers lean to magenta, which takes the green out of the sky. The light under a grey one is cool, and
    // photographs keep it so, most of all where it is cold.
    float3 leaning = lerp(1, float3(1.03, 0.945, 1.05), smoothstep(0.42, 0.12, g.day.z) * smoothstep(-0.25, -0.1, g.day.z));
    frame.postGain = balance * lerp(leaning, lerp(float3(0.84, 0.99, 1.19), float3(0.93, 0.99, 1.09), mildness()), max(overcast, rain));
    frame.postScale = filmScale(lux);
    frame.key = 0.095 * clamp(log2(lux) - 13, -4, 4);
    // Once the sun is down the sky outshines the land that it lights, and the film has to hold its colours.
    float day = luma(levelSun(clear)) / max(luma(clear.sky), 1e-6);
    frame.postScale = min(frame.postScale, 0.4 * PI * (1 + 3 * day) / max(luma(local.sky), 1e-6));
    // Prints of the Earth from space are hard ones, which take the veil of its air away.
    frame.postContrast = 1 + 0.045 * rain + 0.25 * high;
    frameOut[0] = frame;
}
