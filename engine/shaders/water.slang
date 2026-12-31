implementing orogen;

// The opaque scene of this frame, resolved into the history slot that later holds the stable frame.
[[vk::binding(BIND_STABLE, 0)]] Sampler2D<float4> opaque;

// What the waters of a place carry, as earth/waters.rs bakes it.
[[vk::binding(BIND_WATERS, 0)]] Sampler2D<float2> waters;

// What a metre of water takes of the light, with plankton in it and without, and a quarter of what it scatters back. The two settle how much
// comes back out.
static const float3 COLD_LOSS = float3(0.44, 0.115, 0.095), WARM_LOSS = float3(0.36, 0.060, 0.030);
static const float3 COLD_HAZE = float3(0.0013, 0.0021, 0.0028), WARM_HAZE = float3(0.0003, 0.0005, 0.0010);
// What a milligram of mud in the litre adds to both, one of the flour that glaciers grind, and tannin by the blue light that it takes.
static const float3 MUD_LOSS = float3(0.0055, 0.0073, 0.0109), FLOUR_LOSS = float3(0.0017, 0.0020, 0.0031), TANNIN_LOSS = float3(0.10, 0.30, 1);
static const float3 MUD_HAZE = float3(0.00100, 0.00095, 0.00085);
static const float3 FLOUR_HAZE = float3(0.00122, 0.00355, 0.00435);
// What is white in water scatters all colours alike: what rivers feed in bays that the ocean does not flush, and the silt of shoals. Of
// bubbles most lie under a metre of water, which turns them turquoise.
static const float BAY_SILT = 0.004, SHOAL_SILT = 0.008;
static const float3 BUBBLES = float3(0.018, 0.045, 0.045);
static const float3 CORAL_SAND = float3(0.62, 0.57, 0.47);
static const float INV_WATER_IOR = 0.75;
static const float DEEP = 20.0;
static const float SAND_SHOWS = 0.24, OPEN_SEA = 0.4; // Metres of water from which the bed is plain sand, and which at rest keep so much in a trough.
static const float WATER_GRAZING = 0.02; // Lowest view cosine that still stretches a footprint on water.
static const float BANK_RANGE = 3200, MIRROR_RANGE = 20000; // Metres to water that mirrors its banks on the screen, and by rays.

struct Waves {
    float2 slope;
    float rise, rough, foam, focus;
    float crest; // How far a wave of the sea stands up.
    float air, bay; // Bubbles that surf and rapids have driven under, and how little the sea flushes a bay.
    float washed; // How wet the wash has left ground above the water.
    float sway, stray; // Root mean square of the slopes that focus light on the bed, and the variance of those too short to, which scatter it.
    float rock; // How far the bed is too steep for sand to lie on.
};

struct RippleBand {
    float period, weight, drift, speed;
    float2 heading; // Against the wind's.
};

static const RippleBand RIPPLES[4] = {
    { 0.5, 0.4, 0.0625, 0.25, float2(0.94, -0.34) },
    { 2,   0.3, 0.125,  0.5,  float2(0.91, 0.42) },
    { 8,   0.2, 0.125,  1,    float2(0.97, -0.26) },
    { 32,  0.1, 0.25,   1.6,  float2(0.98, 0.17) }
};

// Unresolved waves contribute slope variance to the specular lobe.
float rippleRoughness(float variance, float pixel) {
    float roughness = 0;
    [unroll]
    for (int i = 0; i < 4; i++) {
        float fade = bandFade(RIPPLES[i].period, pixel);
        roughness += variance * RIPPLES[i].weight * (1 - fade * fade);
    }
    return roughness;
}

float2 ripples(float2 p, float variance, float pixel) {
    float2 slope = 0;
    [unroll]
    for (int i = 0; i < 4; i++) {
        RippleBand band = RIPPLES[i];
        float fade = bandFade(band.period, pixel);
        if (fade > 0) {
            // They cut slantwise through the volume, so that no tile stands beside its like. Whole parts of 32 keep the wrap of `p`.
            float2 q = p - g.cloudDrift * band.drift, way = cmul(g.gustWay, band.heading);
            float2 along = round(32 * way) / 32, across = round(32 * 0.4 * float2(-way.y, way.x)) / 32;
            float3 uv = float3(dot(q, along), dot(q, across), dot(q, float2(9, 13) / 32) + g.time * band.speed);
            float2 n = (noiseVolume.SampleLevel(uv / band.period, 0).xy - GRAIN) * fade;
            slope += sqrt(variance * band.weight / 0.019) * (n.x * along + n.y * across);
        }
    }
    return slope * lerp(0.3, 1, g.gusts);
}

float froth(float2 p, float2 direction, float pixel) {
    float2 wake = grain(float3(p, 0), 64, pixel) - GRAIN;
    float2 curl = grain(float3(p + 5 * wake, 0), 16, pixel) - GRAIN;
    float foam = 0.79 * wake.x + 0.90 * curl.y;
    if (bandFade(8, pixel) <= 0) return foam;
    float2 sheet = p + 5 * wake + 1.8 * curl;
    float2 lace = noiseVolume.SampleLevel(float3(sheet / 4, g.time * 0.10), 0).xy - GRAIN;
    foam += 0.94 * dot(direction, lace) * bandFade(8, pixel);
    if (bandFade(2, pixel) > 0)
        foam += 0.94 * (noiseVolume.SampleLevel(float3(sheet + lace * 0.32, g.time * 0.7), 0).y - GRAIN.y) * bandFade(2, pixel);
    return foam;
}

float riverWaves(inout Waves w, float3 at, float2 flow, float variance, float pixel, float rapid, float fall, float depth) {
    // Neighbouring reaches hand over at different times. Unit length weights preserve slope variance.
    const float RUN = 2.5;
    float2 p = driftAt(at).xy;
    float3 bed = noiseVolume.SampleLevel(float3(localAt(at).xy / 32, 0.28), 0).xyz - float3(GRAIN, 0.5);
    float2 phase = frac(g.time / RUN + 0.8 * bed.z + float2(0, 0.5));
    float2 gain = normalize(smoothstep(0, 1, 1 - abs(2 * phase - 1)));
    float2 first = p - flow * RUN * (phase.x - 0.5);
    float2 second = p - flow * RUN * (phase.y - 0.5) + 13.7;
    w.slope += gain.x * ripples(first, variance, pixel) + gain.y * ripples(second, variance, pixel);
    if (rapid <= 0) return 0;
    float2 direction = normalize(flow);
    // Standing waves stay over the shoals as the froth runs through them.
    float shallow = rapid * (1 - smoothstep(0.25, 2.5, depth)) * bandFade(32, pixel);
    w.slope += shallow * (0.65 * bed.x * direction + 0.32 * bed.y * float2(-direction.y, direction.x));
    w.slope -= direction * min(fall, 0.4);
    float foam = gain.x * froth(first, direction, pixel) + gain.y * froth(second, direction, pixel);
    float crest = dot(w.slope, direction);
    float bubbles = smoothstep(-0.06, 0.33, foam + crest * 0.57 + 0.10 * smoothstep(0.025, 0.21, fall));
    return rapid * smoothstep(0.004, 0.03, depth) * (0.025 + 0.75 * bubbles);
}

// The swell as a train of waves: half the height of the one at hand, in root mean squares, and the seconds since its crest went by. The slope
// runs a quarter of a wave ahead of the height, and the two together give both.
struct Train { float high, ago; };

Train trainAt(float2 p, float lag) {
    Swell s = swellOf();
    float2 at = (p + s.way * lag) / SEA_TILES[SWELL];
    float2 wave = float2(seaLift.SampleLevel(float3(at, SWELL), 0), dot(seaMap.SampleLevel(float3(at, SWELL), 0).xy, s.way) / s.q);
    // Water rises until the crest is there, so behind it the surface falls against the way.
    float turn = atan2(wave.y, wave.x) / (2 * PI);
    Train t = { length(wave) / s.high, frac(turn + 0.06) * 2 * PI / sqrt(GRAVITY * s.q) };
    return t;
}

// Two smooth noises about zero with features of so many metres, four of which go evenly into the period of the place. They are cut slantwise, so
// that no tile stands beside its like.
float2 swirls(float2 p, float2 size, float slice, float cycles) {
    return noiseVolume.SampleLevel(float3(p / (4 * size), slice + dot(p, float2(3, 5)) / 1024 + cycles * g.time / ANIMATION_PERIOD), 0).zx - float2(0.5, GRAIN.x);
}
float swirl(float2 p, float2 size, float slice, float cycles) { return swirls(p, size, slice, cycles).x; }

// A sheet of foam that repeats so many times on each side of a tile, whose first side lies as nearly along a way as lets it join where the place wraps.
float2 sheetAlong(uint sheet, float2 p, float2 way, float tile, float2 repeats, float2 dx, float2 dy) {
    way = round(way * (LAYOUT_DETAIL_PERIOD / tile)) * (tile / LAYOUT_DETAIL_PERIOD);
    float2x2 turn = float2x2(way, quarter(way));
    float2 size = tile / repeats;
    return foamSheets.SampleGrad(float3(mul(turn, p) / size, sheet), mul(turn, dx) / size, mul(turn, dy) / size);
}

// What waves do on a coast: how thick foam lies on the water, from none to a full raft, and how many bubbles are driven down.
struct Surf { float foam, air; };
static const float SURF_REACH = 450; // Metres off land that its foam strays. Under an arch the map has land, and the shore about as near.

Surf surfAt(float3 at, float2 p, Coast c, float depth, float2 dx, float2 dy) {
    Surf surf = (Surf)0;
    Swell s = swellOf();
    float grown = s.high * c.swell, high = heightOnShore(c), off = abs(c.off), pixel = length(dx);
    if (high < 0.03 || off > SURF_REACH || pixel > 12) return surf;

    // How far a wave of the mean height would top what the bed holds up. Where that falls off steeply it strikes the shore instead.
    float shallow = workedDepth(depth, c.off), over = 2 * grown * max(1, 0.7 * pow(s.q * shallow, -0.25)) / (0.75 * shallow);
    over *= smoothstep(0.7, 0.25, depth / (off + 0.5)) * smoothstep(SURF_REACH, 0.7 * SURF_REACH, off);
    float strikes = max(c.struck, c.strewn);
    if (strikes == 0 && over < 0.13) return surf;
    Train here = trainAt(p, c.lag);

    // Swell that strikes a shore is thrown back in a white collar with a torn rim, but hardly from a wall in deep water.
    if (strikes > 0) {
        float2 local = localAt(at).xy, along = round(3 * s.way);
        float fresh = here.high * smoothstep(0, 1.5, here.ago) * exp(-here.ago / 4);
        float run = high * 170 * c.struck * smoothstep(55, 22, depth) * (0.8 + 0.5 * fresh), far = off / max(run, 0.3);
        if (far < 4 || c.strewn > 0.3 && off < 95) {
            float strays = smoothstep(0.3, 1, c.strewn);
            float2 wide = swirls(local, 1024.0 / 32, 0.21, 5), small = swirls(mul(float2x2(along, quarter(along)), local), 256.0 / float2(5, 19), 0.57, 9);
            far /= max(1 + 1.4 * wide.x + 1.7 * small.x, 0.1);
            // It lies thicker here and thinner there. Past its rim lie rags.
            float uneven = 1.3 * (wide.y + small.y), lies = lerp(0.65, 0.9, smoothstep(4, 20, run)) + 0.3 * fresh - 0.15 * far + uneven;
            float rags = max(0.42 * smoothstep(3, 15, run) * smoothstep(2, 1, far), 0.6 * strays * smoothstep(70, 10, off));
            rags *= smoothstep(-0.15, 0.15, swirl(local, 1024.0 / 40, 0.33, 4));
            surf.foam = max(rags, smoothstep(0, 2, run) * min(lies, 2.5 * (1.1 - far)));
            // Bubbles rise out within seconds, but for the finest, which take minutes and drift off.
            surf.air = max(0.5 * smoothstep(0, 25, run) * smoothstep(1.6, 0.6, far), 0.14 * strays * smoothstep(95, 35, off) * (1 + 2.5 * wide.y));
        }
        // Old foam strays from there in threads, fewer the farther out.
        float strewn = smoothstep(0, 0.6, c.strewn) * smoothstep(0.9, 1.3, far) * smoothstep(260, 60, off) * smoothstep(0.1, 0.7, high);
        if (strewn > 0.02) {
            float2 found = strewn * sheetAlong(FOAM_THREADS, local - g.cloudDrift * FOAM_DRIFT, s.way, THREADS_TILE, 1, dx, dy);
            surf.foam = max(surf.foam, found.x);
            surf.air = max(surf.air, 0.25 * found.y);
        }
    }

    // Over a shoal a wave topples. Its front runs on white, and the foam behind it parts and fades.
    over *= here.high;
    if (over > 0.4) {
        float torn = 2.6 * swirl(p, 1024.0 / 88, 0.13, 4) + 1.4 * swirl(p, 1024.0 / 256, 0.71, 13);
        float broken = smoothstep(0.85, 1.25, over + 0.35 * torn), trail = exp(-here.ago / 3.2);
        // Ripples a foot high leave hardly any, and low waves break here and there along a shore.
        broken *= smoothstep(0.1, 0.7, 2 * here.high * grown);
        if (grown < 0.4) broken *= lerp(smoothstep(0, 0.12, swirl(localAt(at).xy, 1024.0 / 16, 0.77, 0)), 1, smoothstep(0.2, 0.4, grown));
        surf.foam = max(surf.foam, broken * (trail * (1.5 + 0.35 * torn) + 0.18 * (1 - trail) * saturate(1 + 1.4 * torn)));
        surf.air = max(surf.air, 0.6 * broken * exp(-here.ago / 6));
    }
    return surf;
}

// The net into which foam parts: how much more or less than half the water foam still covers where a thread gives way, and how far that strays
// within a pixel. Of meshes too fine to see only the share is left.
float2 netAlong(float2 p, float2 way, float tile, float2 repeats, float2 dx, float2 dy) {
    if (length(dx) > tile / max(repeats.x, repeats.y) / 16) return float2(0, 1);
    float2 found = sheetAlong(FOAM_NET, p, way, tile, repeats, dx, dy);
    return float2(found.x - 0.5, 12 * max(found.y - found.x * found.x, 0));
}

// The share of the water that foam covers where it lies so thick. As it thins, holes open in it, then only threads are left. The swell draws
// them out as it runs to and fro, and a gale into streaks once it has let go of the crest.
float laced(float2 p, float thick, float2 dx, float2 dy) {
    if (thick <= 0.004) return 0;
    // What still lies thick neither has drawn out yet.
    float raft = smoothstep(0.35, 0.65, thick), gale = smoothstep(12, 18, seaWind()) * smoothstep(0.9, 0.6, thick);
    // Near the eye the film takes the mean of its frames, so there it may be read finer than a pixel.
    float sharp = lerp(0.5, 1, max(gale, smoothstep(0.05, 0.3, length(dx))));
    dx *= sharp;
    dy *= sharp;
    float far = smoothstep(0.3, 1, length(dx));
    p += 4 * swirls(p, 1024.0 / 44, 0.29, 5);
    float2 along = swellOf().way, broad = far > 0 && gale < 1 ? netAlong(p, along, 512, float2(1, 2), dx, dy) : 0;
    float2 wide = gale < 1 && raft < 1 ? netAlong(p, along, 128, float2(1, 2), dx, dy) : 0;
    if (gale < 1 && raft > 0) wide = lerp(wide, netAlong(p, along, 128, float2(3, 5), dx, dy), raft);
    if (gale > 0) wide = lerp(wide, netAlong(p, g.gustWay, 256, float2(1, 9), dx, dy), gale);
    float2 fine = netAlong(p, along, 128, float2(13, 23), dx, dy), bubbles = netAlong(p, float2(1, 0), 128, 139, dx, dy);
    float4 nets = float4(broad.x, wide.x, fine.x, bubbles.x), strays = float4(broad.y, wide.y, fine.y, bubbles.y);
    // From afar the wide meshes stand for those too fine to see. The squares of the weights add up to one.
    float4 weights = float4(0.65 * far * (1 - gale), 0, float2(0.50, 0.33) * (1 - 0.25 * far));
    weights.y = sqrt(1 - dot(weights, weights));
    float lies = thick + dot(weights, nets) - 0.5, cover = saturate(0.5 + lies / max(sqrt(dot(weights * weights, strays)), 0.06));
    // Water shows through a film of it, not through a raft.
    return cover * lerp(lerp(0.4, 0.8, gale), 1, smoothstep(0, lerp(0.2, 0.9, raft), lies));
}

// Waves of the open sea over so many metres of water, and what of them has broken. So much of the `swell` runs on into a river. Ground that
// stands out of the water has a `tilt`.
void oceanSwell(inout Waves w, float3 at, float3 view, float sea, float depth, float across, float stretch, float swell = 1, float2 tilt = 0) {
    float blows = windOver(at.xy, across), wind = max(blows, 1.5), calm = smoothstep(0.2, 1.5, blows); // A fainter air leaves the sea like glass.
    float2 p = driftAt(at).xy;
    Coast c = coastAt(at.xy, depth);
    c.swell *= swell;
    c.struck *= swell;
    c.strewn *= swell;
    Reach r = reachOf(c, depth);
    float3 met = seaMet(p, view, r, sea * (1 - seaMesh(at.xy)), across);
    float2 dx, dy;
    footprintOn(view, across, stretch, dx, dy);
    // Short waves grow within a short way and cross even the lee of a beach, but not that of a mountain.
    float held = saturate(max(0.5 * depth, 0.1) / 0.6) * calm;
    float share[SEA_BANDS] = { sea * r.swell, sea * r.wind * smoothstep(0.1, 0.7, c.wind) * calm, sea * held * smoothstep(0.08, 0.5, c.wind) * c.breeze,
                               sea * held * smoothstep(0, 0.13, c.wind) * c.breeze, sea * lerp(held, calm, 0.5) * c.breeze };
    Sea found = seaAt(met.xy, r, share, dx, dy, across, wind);
    w.slope += found.slope;
    w.rough += found.rough;
    float open = smoothstep(0.8, 4, depth), lift = open < 1 ? seaRise(met.xy, r, across * lerp(sqrt(stretch), 1, open)) : met.z;
    w.rise += sea * lift * saturate(1 + depth / 0.3);
    Swell s = swellOf();
    float climb = 0;
    if (depth < 1.2 && s.high * c.swell > 0.002) {
        // The sea stands higher against a shore that waves beat, and the last of them runs on up, quickly, and slowly back.
        climb = sqrt(s.high * c.swell) * lerp(0.9, 3.2, saturate(3 * c.struck)) * max(1 + 3 * swirl(p, 8, 0.47, 6) + 1.5 * swirl(p, 2, 0.77, 9), 0.1);
        Train last = trainAt(p, c.lag);
        float turn = last.ago * sqrt(GRAVITY * s.q) / (2 * PI), up = smoothstep(0, 0.2, turn) * smoothstep(0.9, 0.2, turn);
        w.rise = max(w.rise, sea * climb * (0.3 + 0.7 * min(0.8 * last.high, 1) * up) * smoothstep(1.2, 0.2, depth));
    }
    // Where no wave gets, the tide does.
    w.washed = sea * smoothstep(-1.1, -0.7, depth / max(climb, 1));
    w.crest = sea * saturate(0.35 * length(float2(c.swell, c.wind)) + 0.4 * lift / seaHeight()) * open;
    // Short waves topple on a long crest. Their compressed faces and unresolved slopes both carry air.
    float gale = smoothstep(10, 26, wind) * c.wind;
    float face = smoothstep(0.004, 0.14, dot(found.slope, found.slope) + 2 * found.rough);
    // Only here and there does one break at a time, the more of them the harder it blows, and streaks of what broke before lie all over the sea.
    float over = wind * c.wind - 12, least = 1 - min(0.035 * over, 0.25 * over);
    float breaks = least < 1.3 ? w.crest + 2 * swirl(p, 1024.0 / 256, 0.37, 7) + swirl(p, 1024.0 / 88, 0.61, 11) : 0;
    float froth = lerp(gale * (0.1 + 0.2 * face), 0.8, smoothstep(least, least + 0.9, breaks));
    // What lies too thin to hold together is gone.
    float broken = saturate(1.1 * lerp(found.foam * c.wind, 1, froth) - 0.1) * smoothstep(1, 5, depth);
    w.bay = c.bay;
    w.rock = smoothstep(0.15, 0.45, depth / (abs(c.off) + 2));
    w.sway = 0.6 * sqrt(0.003 + 0.0051 * wind) * held;
    w.stray = 0.0006 + (0.0008 * wind + 0.0022 * sqrt(wind)) * share[SEA_BANDS - 1] * share[SEA_BANDS - 1];
    // As many as whitecaps drive down by the speed of the wind.
    w.air = lerp(w.air, c.wind * 0.08 * pow(wind / 20, 3.4), sea);
    if (broken == 0 && c.off > SURF_REACH) return;
    Surf surf = surfAt(at, p, c, depth, dx, dy);
    // Up a wall the wash thins out, and its lace hangs on the face.
    float2 lies = met.xy - g.cloudDrift * FOAM_DRIFT;
    float thick = max(surf.foam, broken), steep = dot(tilt, tilt);
    if (depth < 0) {
        footprintOn(view, across, 1 / max(dot(view, normalize(float3(tilt, 1))), WATER_GRAZING), dx, dy);
        lies += tilt * (depth * (sqrt(1 + steep) - 1) / max(steep, 1e-4));
        thick *= lerp(1, smoothstep(0, 0.7, 1 + depth / max(w.rise, 0.01)), smoothstep(0.1, 1, steep));
        w.slope = lerp(w.slope, -tilt, smoothstep(0, -0.5, depth));
    }
    w.foam = sea * laced(lies, thick, dx, dy);
    w.air = max(w.air, sea * surf.air);
}

// Waves of the sea and of streams, or of a current alone where the wind's have been told. In a mouth those of lakes pass into those of the sea.
Waves wavesAt(float3 at, float3 view, float depth, float2 flow, float fall, float sea, float across, bool alone = false, float swell = 1, float2 tilt = 0) {
    float stretch = 1 / max(view.z, WATER_GRAZING);
    float pixel = across * sqrt(stretch);
    float speed = length(flow);
    float rapid = smoothstep(0.009, 0.092, fall);
    Waves w = (Waves)0;
    if (sea > 0 && sea < 1) w = lakeWaves(at, view, depth, across);
    // A current roughens water by its Froude number: a deep river runs smooth.
    float variance = min((alone || sea > 0 ? 0 : 0.0001 + 0.0002 * length(g.wind)) + 0.012 * speed * speed / (GRAVITY * max(depth, 0.5)) + 0.055 * rapid, 0.14);
    w.air = 0.3 * rapid;
    float white = 0;
    w.rough += rippleRoughness(variance, pixel);
    if (speed > 0) white = riverWaves(w, at, flow, variance, pixel, rapid, fall, depth);

    if (sea > 0) {
        // Where waters mingle the squares of their waves add up.
        w.slope *= sqrt(1 - sea);
        w.rise *= sqrt(1 - sea);
        w.rough *= 1 - sea;
        oceanSwell(w, at, view, sqrt(sea), depth, across, stretch, swell, tilt);
        white = max(white * (1 - sea), w.foam);
    }
    w.foam = white;
    return w;
}

float waterMask(float cosine, float alpha) {
    return 1 + sqrt(1 + alpha * (1 / (cosine * cosine) - 1));
}

float transmittedCosine(float cosine) {
    return sqrt(1 - INV_WATER_IOR * INV_WATER_IOR * (1 - cosine * cosine));
}

float waterFresnel(float seen) {
    float through = transmittedCosine(seen);
    float2 ratio = float2(seen, through) * INV_WATER_IOR;
    float2 c = float2(through, seen);
    float2 r = (c - ratio) / (c + ratio);
    return 0.5 * dot(r, r);
}

// The mean cosine to the eye of the facets that mirror light to it, where the water as a whole has `facing`. Fresnel's share favours those that
// lean away, but at grazing sight they turn their backs. Fitted, as is the share in `waterRadiance`, to the integral over Gaussian slopes.
float mirroringCosine(float facing, float rough) {
    float lean = facing - 8.7 * (1 - facing) * rough;
    return 0.4 * lean + sqrt(0.36 * lean * lean + 1.7 * rough);
}

float waterGlint(float3 normal, float3 view, float3 sun, float seen, float roughness) {
    float3 halfVector = normalize(view + sun);
    float alpha = max(2 * roughness, 0.0006), lean = max(dot(normal, halfVector), 0.1);
    float lit = max(dot(normal, sun), 1e-3);
    float mask = 4 / (waterMask(seen, alpha) * waterMask(lit, alpha));
    lean *= lean;
    // The slopes of waves are spread normally (Cox and Munk), without the long tails of rubbed surfaces.
    float lobe = exp((lean - 1) / (lean * alpha)) / (PI * alpha * lean * lean);
    return lobe * waterFresnel(saturate(dot(view, halfVector))) * mask / (4 * seen);
}

// Bilinear filtering across a silhouette would mix unrelated depths before we could reject them.
float4 filteredWaterTap(Sampler2D<float4> source, float2 uv, float4 keep) {
    if (all(keep == 1)) return float4(source.SampleLevel(uv, 0).rgb, 1);
    // Gather starts at the lower left and runs counterclockwise.
    float4 weights = bilinearWeights(frac(uv * g.screen - 0.5)).zwyx * keep;
    float total = dot(weights, 1);
    if (total < 0.001) return 0;
    float3 rgb = float3(dot(weights, source.GatherRed(uv)), dot(weights, source.GatherGreen(uv)), dot(weights, source.GatherBlue(uv)));
    return float4(rgb / total, smoothstep(0, 0.25, total));
}

// What the last frame showed of a place, or of the sky along a way, air and clouds and all, and how surely.
float4 seenBefore(float3 at, bool sky) {
    if (g.history == 0) return 0;
    float3 old = previousScreen(at, sky);
    float2 edge = min(old.xy, 1 - old.xy);
    if (old.z <= 0 || any(edge <= 0)) return 0;
    float4 seen = filteredWaterTap(history, old.xy, 1 - smoothstep(0.025, 0.12, abs(history.GatherAlpha(old.xy) - (sky ? SKY_DEPTH : log2(old.z)))));
    return float4(seen.rgb / frameData[0].postScale, seen.a * smoothstep(0, sky ? 0.2 : 0.06, min(edge.x, edge.y)));
}

// How a metre along a way of straight space moves a projected place.
float4 projectWay(float3 way) {
    float3 clip = float3(dot(g.viewProj[0].xyz, way), dot(g.viewProj[1].xyz, way), dot(g.viewProj[3].xyz, way));
    return float4(clip.xy + g.jitter * float2(2, -2) / g.screen * clip.z, 0, clip.z);
}

// Resolved inland water reflects this frame. Subpixel streams in the material pass can only see the previous frame.
float4 bankReflection<let lake : bool>(float3 at, float3 dir, out float travel) {
    travel = 0;
    float4 origin = project(at);
    float z = origin.w;
    float reach = 1 - smoothstep(1500, BANK_RANGE, z);
    if ((!lake && g.history == 0) || reach == 0 || dir.z <= 0) return 0;
    float4 delta = projectWay(upright(dir, -at.xy));
    float near = 0, far = max(0.04, 1.5 * z * g.pixelAngle / max(0.015, dir.z - at.z / length(at)));
    float hit = 0, gap = 0;
    float2 hitUV = 0;
    // Far from the eye a doubling step leaps over a whole belt of trees.
    float stride = lerp(2.12, 1.38, smoothstep(30, 160, z));
    [loop] for (int i = 0; i < 30; ++i) {
        float t = hit > 0 ? (near + far) * 0.5 : far;
        float4 clip = origin + t * delta;
        float2 uv = screenUV(clip);
        if (clip.w < LAYOUT_NEAR || any(uv <= 0) || any(uv >= 1)) break;
        int3 pixel = int3(int2(uv * g.screen), 0);
        float raw = sceneDepth.Load(pixel);
        bool crossed = raw * clip.w > LAYOUT_NEAR;
        // A grazing ray can stay in the same water pixel for several steps.
        if (lake && crossed) crossed = taggedDepth(opaque.Load(pixel).a) <= 0;
        if (crossed) {
            if (raw * (z * 0.98) > LAYOUT_NEAR) return 0;
            far = t;
            hit = linearDepth(raw);
            gap = clip.w - hit;
            hitUV = uv;
        } else {
            near = t;
            if (hit == 0) far = t * stride + 0.12;
        }
        if (hit > 0 && far - near < max(0.015, 0.007 * far)) break;
        if (near > 850) break;
    }
    if (hit == 0 || far - near >= max(0.015, 0.007 * far)) return 0;
    float3 sample = hit * screenRay(hitUV - g.jitter / g.screen);
    if (offSphere(sample).z < at.z + 0.006) return 0;
    reach *= 1 - smoothstep(0.025, 0.14, gap / max(hit, 2));
    if (reach <= 0) return 0;
    float4 bank;
    if (lake) {
        float4 error = abs(sceneDepth.GatherRed(hitUV) * (hit / LAYOUT_NEAR) - 1);
        float4 keep = select(opaque.GatherAlpha(hitUV) >= -SURGE, 1 - smoothstep(0.005, 0.04, error), float4(0));
        bank = filteredWaterTap(opaque, hitUV, keep);
    } else {
        bank = seenBefore(sample, false);
    }
    float2 edge = min(hitUV, 1 - hitUV);
    bank.a *= (lake ? smoothstep(0, 0.044, min(edge.x, edge.y)) : 1) * reach;
    if (bank.a > 0.5) travel = far;
    return bank;
}

// Continue rays leaving the frame through the streamed eight-metre height
// field. Integrate crown opacity separately from the solid shoreline.
float3 bankHorizon(float3 at, float3 dir, float3 sky, Palette pal, inout float travel) {
    float range = 1 - smoothstep(5000, 8000, length(at));
    if (range == 0 || dir.z >= 0.58) return sky;
    float cover = 0, trees = 0, reach = 0, exposure = 0;
    float surface = g.eye.z + at.z;
    [loop] for (float d = 6; d < 680 && cover < 0.99; d = d * 1.31 + 6) {
        Raster r = forestRaster(at.xy + d * dir.xy);
        Footing land = footing(r);
        float above = surface + d * dir.z - land.z;
        float solid = smoothstep(-0.4, 1.1 + 0.007 * d, -above);
        float crown = above / max(forestTop(r.lattice, r.layer), 1);
        float opacity = saturate(forestAt(r.lattice, r.layer).density * 2.8) * (1 - smoothstep(0.68, 1.16, crown));
        float leaf = (1 - cover) * opacity;
        float ground = (1 - cover - leaf) * solid;
        trees += leaf;
        exposure += leaf * saturate(crown) + ground * saturate(dot(float3(-land.slope, 1), g.sun));
        reach += (leaf + ground) * d;
        cover += leaf + ground;
    }
    if (cover < 0.001) return sky;
    // Shade the centre of opacity once. Its sun map includes the actual
    // off-camera trees, even where the reflected view runs past the screen.
    float distance = reach / cover;
    float3 hit = at + dir * distance;
    float3 p = localAt(hit);
    float2 patch = noiseVolume.SampleLevel(p / 32, 0).xy - GRAIN;
    float2 sprays = noiseVolume.SampleLevel(p / 4, 0).xy - GRAIN;
    float open = saturate(exposure / cover + 1.8 * patch.x + 1.3 * sprays.y);
    float3 foliage = lerp(pal.canopyA, pal.canopyB, saturate(0.4 + 1.9 * patch.y + sprays.x));
    float3 earth = lerp(pal.turfTint, 0.13, 0.23);
    float3 pigment = lerp(earth, foliage, trees / cover);
    float facing = saturate(0.40 - 0.43 * dot(g.sun.xy, dir.xy) + 0.34 * g.sun.z);
    float beam = facing * (0.09 + 0.61 * probeSun(hit)) * open;
    float3 bank = pigment / PI * ((0.27 + 0.57 * open) * frameData[0].camSky + beam * frameData[0].camSun);
    cover *= 1 - 0.78 * trees * smoothstep(0.61, 1, exposure / cover - patch.x - 1.3 * sprays.x);
    float share = range * cover * (1 - smoothstep(0.40, 0.58, dir.z));
    if (travel == 0 && share > 0.5) travel = distance;
    return lerp(sky, bank, share);
}

// Two numbers that go evenly round neighbours, the first above all, and round frames.
float2 oddsAt(float3 at) {
    float2 pixel = screenUV(project(at)) * g.screen;
    return float2(framePhase(interleavedNoise(pixel)), goldenPhase(pixelSeed(uint2(pixel))));
}

// The normal of one facet too fine to see, on water whose own leans by `lean`: another in each frame. How far it tips along the sight decides
// whether it mirrors land or sky.
float3 facetOf(float2 lean, float rough, float3 at, float3 view) {
    float2 sight = flatDirection(view), odds = clamp(oddsAt(at), 0.01, 0.99);
    float2 tip = float2(quantile(odds.x), quantile(odds.y)) * sqrt(0.5 * rough);
    return normalize(float3(lean + tip.x * sight + tip.y * float2(-sight.y, sight.x), 1));
}

struct Load { float rich; float3 loss, haze; }; // How well it feeds plankton.

// It lies in tongues and patches. Where rivers meet each keeps to its side for a while, but in the sea all fades evenly.
Load carriedAt(float3 at, float sea, float still) {
    if (offSheet(at.xy)) return (Load)0;
    float2 sheet = g.rootUv * ROOT + sheetOf(at.xy);
    float3 q = oblique(float3(sheet, 0)) / 2048;
    float2 fray = 6000 * noiseVolume.SampleLevel(q / 8, 0).xy + 1500 * bandFade(2048, g.pixelAngle * length(at)) * (noiseVolume.SampleLevel(q, 0).xy - GRAIN);
    float2 p = (sheet + fray - 6000 * GRAIN) * (LAYOUT_MAP / ROOT) - 0.5, whole = floor(p), part = p - whole;
    float2 code = waters.SampleLevel((whole + 0.5 + lerp(smoothstep(0.3, 0.7, part), part, sea)) / LAYOUT_MAP, 0);
    float stain = code.y * 255 / 127 - 1, mud = exp2(13 * code.x) - 1, tannin = exp2(5 * max(stain, 0)) - 1, flour = exp2(9 * max(-stain, 0)) - 1;
    // A river and its lake can occupy the same 8 km pixel. Heavy silt settles first in still meltwater, but where a river
    // brings much more mud than flour its pools stay brown.
    float melt = smoothstep(0.65, 3.25, flour) * smoothstep(0.003, 0.006, flour * pow(mud + 1, -1.5)) * still;
    mud /= 1 + melt * (1 + 0.85 * mud);
    flour /= 1 + melt * 0.145 * flour;
    // In a heavy suspension multiple scattering washes the blue out of the milk.
    float3 milk = lerp(FLOUR_HAZE, float3(0.0031, 0.0033, 0.0035), smoothstep(6, 94, flour));
    Load load = { mud + 3 * tannin, mud * MUD_LOSS + flour * FLOUR_LOSS + tannin * TANNIN_LOSS, mud * MUD_HAZE + flour * milk };
    return load;
}

// Alpha is the length of the reflected ray, zero when it escapes to the sky.
float4 waterRadiance<let fresh : bool>(float3 bed, float depth, float sea, Waves w, float3 at, float3 view, Light light, BiomeBlend biome, float still = 0) {
    float3 sun = sunAt(at.xy), normal = normalize(float3(-w.slope, 1)), foam = 0;
    if (w.foam > 0) {
        // A thin film of bubbles is greyer than a raft, under which nothing shows of the water. Light wanders through to the side away from the sun.
        float turned = dot(sun, normal) - sun.z;
        foam = lerp(sea > 0 ? 0.50 : 0.45, sea > 0 ? 0.80 : 0.74, w.foam) / PI * (light.sky * (0.5 + 0.5 * normal.z) + light.sun * saturate(sun.z + (turned > 0 ? 0.85 : 0.5) * turned));
        if (w.foam == 1) return float4(foam, 0);
    }
    float facing = dot(normal, view), seen = max(facing, 0.03), glint = waterGlint(normal, view, sun, seen, w.rough) * smoothstep(0, 0.1, facing);
    seen = clamp(mirroringCosine(facing, w.rough), 0.03, 1);
    // Of rough water one sees the faces that lean towards the eye.
    float ruffled = max(sea, smoothstep(0.002, 0.014, w.rough));
    if (ruffled > 0) {
        float tipped = lerp(facing, seen, ruffled);
        normal = tipped * view + (normal - facing * view) * sqrt((1 - tipped * tipped) / max(1 - facing * facing, 1e-4));
    }
    float mirror = waterFresnel(min(seen + 0.14 * sqrt(w.rough), 1));
    float3 reflected = reflect(-view, normal);
    reflected.z = max(abs(reflected.z), 0.004);

    float path = depth / transmittedCosine(seen);
    float warm = sea > 0 ? smoothstep(13, 24, seasonsOver(globeAt(at.xy)).x) : 0;
    Load load = carriedAt(at, biomeShare(biome, BIOME_SEA), still);
    // Plankton clouds cold seas, warm ones where rivers feed it, and the shallows of lakes.
    float clear = lerp(0.5 * max(smoothstep(4, 14, depth), still * smoothstep(0.004, 0.012, load.haze.b - load.haze.r)), warm * smoothstep(3, 0.3, load.rich), sea);
    float3 incident = levelLight(light), loss = lerp(COLD_LOSS, WARM_LOSS, clear) + load.loss, haze = lerp(COLD_HAZE, WARM_HAZE, clear) + load.haze;
    float3 absorption = loss + 2.5 * load.haze;
    haze += BUBBLES * w.air + sea * (1 - 0.9 * clear) * max(BAY_SILT * w.bay, SHOAL_SILT * saturate(1 - depth / 12) * (1 - w.rock));
    float3 body = haze / (loss + 2.5 * haze);
    if (sea > 0 && depth < 90) { // No clear water shows a bed below.
        // Past the wash the bed is sand, white where corals grow, and weed takes hold where no swell stirs it and on the rock of cold seas.
        float weed = w.bay > 0 ? w.bay * smoothstep(0.55, 0.7, grain(float3(worldAt(at).xy, 0), 128, g.pixelAngle * length(at)).x) : 0;
        float3 sand = lerp(0.32 * biome.pal.sandTint, CORAL_SAND, clear) * lerp(1, 0.4, weed) * lerp(1, 0.2, w.rock * (1 - clear));
        // What makes the water turbid has buried it.
        sand = lerp(sand, load.haze / max(load.loss + 2.5 * load.haze, 1e-6), saturate(20 * load.haze.g));
        bed = lerp(bed, sand / PI * incident, sea * smoothstep(0, SAND_SHOWS, depth));
    }
    float sunPath = depth / transmittedCosine(saturate(sun.z));
    // Over a shoal a cloud of bubbles stands before it, as pale as wet sand.
    float veiled = (1 - exp(-1.5 * w.air * depth)) * smoothstep(8, 3, depth);
    if (sea > 0 && w.sway > 0 && depth > 0 && depth < 9 && any(bed > 0)) {
        // The eye sees them through the same waves, of which those too fine to see blur the sight.
        float direct = luma(levelSun(light)), through = transmittedCosine(view.z);
        float3 dir = refract(-view, normalize(float3(-w.slope, 1)), INV_WATER_IOR);
        float2 blur = float2(1 - INV_WATER_IOR, (1 - INV_WATER_IOR * view.z / through) / through) * sqrt(float2(w.stray, w.rough));
        float spot = caustics(at - dir * (depth / dir.z), depth, w.sway, SEA_TILES[CAUSTIC_BAND], max(g.pixelAngle * length(at), 2 * depth * length(blur)));
        bed *= 1 + sea * (spot - 1) * direct / max(1, direct + luma(light.sky));
    }
    bed = lerp(bed, 0.25 / PI * incident, veiled);
    float3 below = bed * exp(-absorption * (sunPath + path)) * lerp(1.0, 0.64, smoothstep(0, 0.06, depth))
                 + body / PI * incident * (1 - exp(-absorption * (path + 0.5 * sunPath)));
    if (sea > 0) {
        // The sun shines green through a crest that stands between it and the eye, and a little through every face.
        float ahead = saturate(-dot(view, sun)), steep = 0.5 - 0.5 * dot(sun, normal);
        float glow = sea * w.crest * (2.6 * pow(ahead, 4) * steep * steep * steep * 8 + 0.35 * seen * seen);
        below += light.sun * float3(0.0035, 0.0165, 0.0150) * glow * smoothstep(-0.02, 0.1, sun.z);
    }
    float4 bank = 0;
    float travel = 0;
    // What still water mirrors of the sky mostly stands on the screen.
    float smoothWater = smoothstep(0.012, 0.002, w.rough);
    float3 way = reflected;
    const bool mirrors = (g.rays & LAYOUT_RAYS_MIRROR) != 0, traced = mirrors && (fresh || sea > 0);
    if (sea > 0) {
        // Cliffs darken the water at their feet, by the share of its faces that lean to them. What rough water shows of land is no more than
        // that. Rays find the picture in smooth water, and in a river before it is the sea.
        float2 level = normalize(reflected.xy);
        float steep = reflected.z / length(reflected.xy), blur = max(2.1 * sqrt(sea * w.rough) * (1 + steep * steep), 1e-3), rough = smoothstep(0.03, 0.15, blur);
        float skyline = mirrors ? riseAt(at.xy, level, oddsAt(at) - 0.5) : 0;
        if (skyline > 0 || mirrors && sea < 1) {
            float2 under = smoothstep(-1.7, 1.7, (float2(0, skyline) - steep) / blur);
            float turned = rough * (under.y - under.x) / (1 - under.x);
            float3 land = 0.10 / PI * (frameData[0].camSun * saturate(-dot(sun.xy, level)) + 0.5 * frameData[0].camSky);
            if (rough < 1) {
                way = reflect(-view, facetOf(normal.xy / normal.z, sea * w.rough, at, view));
                way.z = max(abs(way.z), 0.004);
                // Rays meet a level sea and the walls below its tile edges, even in a trough.
                float3 crest = float3(at.xy, max(at.z, -g.eye.z));
                bank = (1 - rough) * mirrored<false>(crest, upright(way, -at.xy), travel);
            }
            bank = float4((bank.rgb + turned * land) / max(bank.a + turned, 1e-4), bank.a + turned);
        }
    } else if (traced) {
        // Each ray leaves by another of the waves too fine to see.
        if (w.rough > 0.001 && g.history > 0) {
            way = reflected = reflect(-view, facetOf(normal.xy / normal.z, min(w.rough, 0.004), at, view));
            way.z = reflected.z = max(abs(reflected.z), 0.004);
        }
        // To rays, distant ground is coarse and flat.
        float near = smoothstep(MIRROR_RANGE, 0.6 * MIRROR_RANGE, length(at));
        if (near > 0) bank = mirrored<true>(at, upright(reflected, -at.xy), travel);
        bank.a *= near;
    } else if (sea == 0 && mirror > 0.023) {
        if (w.rough > 1e-6 && g.history > 0) {
            reflected = reflect(-view, facetOf(normal.xy / normal.z, min(w.rough, 0.004), at, view));
            reflected.z = max(abs(reflected.z), 0.004);
        }
        bank = bankReflection<fresh>(at, reflected, travel);
    }
    if (bank.a < 1) {
        float3 sky = skyTowards(at, normalize(reflected), sqrt(2 * w.rough));
        if (smoothWater > 0) {
            float4 seen = seenBefore(upright(way, -at.xy), true);
            sky = lerp(sky, seen.rgb, seen.a * smoothWater);
        }
        // Of far woods rays meet only the tallest trees.
        float woods = (1 - sea) * (traced ? smoothstep(250, 500, length(at)) : 1);
        if (woods > 0) sky = lerp(sky, bankHorizon(at, reflected, sky, biome.pal, travel), woods);
        bank.rgb = lerp(sky, bank.rgb, bank.a);
    }
    float3 water = lerp(below, bank.rgb, mirror) + light.sun * min(glint, 100);
    return float4(lerp(water, foam, w.foam), travel);
}

// Keep the real bed and everything growing out of it in visibility near the
// camera. Gradually return to the lifted surface before the far terrain LOD.
static const float SILT_DEPTH = 1.25;

float lakeWindow(float2 at) {
    return SILT_DEPTH * (1 - smoothstep(20, 48, length(at)));
}

// Motion is always non-negative. Reserve negative alpha for metres below
// still water, including a small strip where waves can climb the beach.
static const float SURGE = 0.045;

float lakeTag(float depth) {
    return -clamp(depth + SURGE, 0, DEEP + SURGE);
}

float taggedDepth(float alpha) {
    return -alpha - SURGE;
}

// Water is shaded on every other pixel, in turn, and on one in four while frames take far too long. Those that rest take the mean of the four nearest
// that do not, where all of these hold water as well.

// How many pixels away from one that is due it lies to the east and the north. The turns shift against the eight offsets of the projection, all of
// which a pixel meets in time.
int2 restsBy(uint2 at) {
    uint frame = uint(g.jitterIndex), turn = (frame + frame / 8) & 3;
    if (g.history == 0) return 0;
    if (g.ease > LAYOUT_LATE) return int2(at + uint2((turn + 1) >> 1, turn)) & 1;
    return int2((at.x + at.y + frame - frame / 8) & 1, 0);
}
bool restsAt(uint2 at) { return any(restsBy(at) != 0); }

// The four due pixels about one that rests.
int2 dueBeside(uint2 at, uint k) {
    int2 by = restsBy(at), side = int2(k & 1, k >> 1) * 2 - 1;
    if (g.ease <= LAYOUT_LATE) return int2(at) + (k < 2 ? int2(side.x, 0) : int2(0, side.x));
    return int2(at) + by * (all(by == 1) ? side : side.x);
}

bool waterRests(uint2 at) {
    if (!restsAt(at) || taggedDepth(opaque.Load(int3(at, 0)).a) < (g.ease > LAYOUT_LATE ? 0.02 : 0.1)) return false;
    bool all = true;
    [unroll] for (uint k = 0; k < 4; k++) all = all && opaque.Load(int3(dueBeside(at, k), 0)).a < 0;
    return all;
}

// Tag a surface near enough to refract through the lake above it. The sea stands at zero.
float lakeTagAt(float2 at, Footing land, float depth, float otherwise) {
    return depth > -SURGE && land.clearance != land.z && lakeWindow(at) > 0 ? lakeTag(depth) : otherwise;
}

static const float LAKE_CAUSTIC = 1024.0 / 401; // Metres across a tile of the light on a lake's bed.

struct LakeBand {
    float period, cycles, share;
};

// Phase velocities follow gravity-capillary dispersion. Whole cycles in the
// animation loop and integer tile counts across the floating origin.
static const LakeBand FETCH[5] = {
    { 32, 33, 0.23 }, { 8, 66, 0.35 }, { 2, 134, 0.26 }, { 0.5, 302, 0.12 }, { 0.125, 1276, 0.04 }
};

// Expanding capillary rings. At most four impacts can reach this point.
float2 rainRings(float2 p, float amount) {
    float2 point = p * 4;
    int2 low = int2(floor(point - 0.5));
    float2 slope = 0;
    [unroll] for (int i = 0; i < 4; i++) {
        int2 cell = low + int2(i & 1, i >> 1);
        uint key = cellHash(cell, 12);
        float t = 2 * g.time + unit8(key);
        float3 impact = unpackSeed(hash(key + uint(t) % uint(2 * ANIMATION_PERIOD)));
        if (impact.z > amount) continue;
        float age = frac(t);
        float2 radial = point - cell - 0.15 - 0.70 * impact.xy;
        float r = length(radial);
        float wave = (r - 0.52 * age) * 12.5;
        float envelope = smoothstep(0, 0.09, age) * (1 - age) * (0.43 + 0.72 * impact.z);
        slope += radial * (0.10 * envelope * sin(4.4 * wave) * exp2(-wave * wave) / max(r, 0.036));
    }
    return slope;
}

// Fill shallow hollows in the relief without raising the terrain's water table.
float standingWater(Material m, Shading x, float slope, float curvature, float supply, float lift = 0) {
    float reach = detailWeight(x.pixel, 0.035, 46);
    if (reach == 0 || slope >= 0.24 || supply <= 0.10) return 0;
    float3 p = localAt(x.at);
    p.z -= lift;
    float2 basin = grain(p, 16, x.pixel) - GRAIN;
    float rim = grain(p, 4, x.pixel).x - GRAIN.x;
    float hollow = 0.76 * basin.x + 0.32 * basin.y + 0.39 * rim + clamp(6 * curvature, -0.23, 0.17);
    float head = hollow + 0.41 * supply - 0.242 - 0.95 * slope;
    float depth = min(0.029, 0.080 * head) - 0.013 * (m.height - 0.5);
    return reach * smoothstep(0.10, 0.53, supply) * (1 - smoothstep(0.09, 0.24, slope))
         * max(0, depth - lift);
}

// A stone rising through a pool samples the same hollow as the ground underneath.
float rainPool(Material m, Shading x, Ground land, Shares cover, float depth, float rain, float lift = 0) {
    float bank = saturate(1 + depth / 0.30);
    float retention = saturate(0.54 + 0.29 * max(bank, cover.earth) + 0.30 * cover.rock - 0.20 * cover.sand);
    return standingWater(m, x, length(land.tilt), land.curvature, retention * rain, lift)
         * smoothstep(0.003, 0.019, -depth);
}

float3 puddleLight(Material m, Shading x, Light light) {
    float rain = g.precipitation * (1 - g.snow);
    float2 rings = rainRings(driftAt(x.at).xy, rain) * detailWeight(x.pixel, 0.009, 12);
    rings -= wakeAt(x.at, x.pixel).slope;
    // Capillary rise around stones bends the reflection away from the contact.
    float lip = (1 - smoothstep(0.0006, 0.0038, m.puddle)) * (1 - saturate(m.normal.z))
              * detailWeight(x.pixel, 0.006, 9);
    float3 normal = normalize(float3(0.22 * lip * m.normal.xy - 0.92 * rings, 1));
    float seen = max(dot(x.view, normal), 0.035);
    float3 dir = reflect(-x.view, normal);
    dir.z = max(0.005, abs(dir.z));
    float unused;
    float4 hit = bankReflection<false>(x.at, dir, unused);
    float3 sky = underCrowns(x.at, dir, skyTowards(x.at, dir));
    float3 mirror = lerp(sky, hit.rgb, hit.a) * (1 - 0.71 * lip);
    float3 bottom = m.albedo * (m.ao * 0.57 / PI) * levelLight(light);
    float glint = waterGlint(normal, x.view, x.toSun, seen, 0.0004);
    return lerp(bottom, mirror, waterFresnel(seen)) + light.sun * min(glint, 24);
}

// How far the wind has run over the water of a lake: a pond in the lee of its banks hardly stirs. Coarse tiles blur the lee of an island.
float fetchOver(float2 xy) {
    float near = levelKnown(rasterUnder(xy - 150 * g.gustWay, DRAINED - 2)), far = levelKnown(rasterUnder(xy - 600 * g.gustWay, DRAINED - 3));
    return near * (0.35 + 0.65 * far);
}

Waves lakeWaves(float3 at, float3 view, float depth, float pixel) {
    Waves w = (Waves)0;
    float wind = windOver(at.xy, pixel);
    float2 along = g.gustWay;
    float2 crosswind = float2(-along.y, along.x);
    float2 p = driftAt(at).xy;
    float2 uv = float2(dot(p, along), dot(p, crosswind));
    float stretch = rsqrt(max(view.z, 0.025));
    // Paws of the wind run over the water in fields of all sizes.
    float3 blown = oblique(float3(worldAt(at).xy - g.cloudDrift, 0));
    float2 field = 0.7 * (noiseVolume.SampleLevel(blown / 4096 + 0.36, 0).xy + noiseVolume.SampleLevel(blown / 512 + 0.71, 0).xy - 2 * GRAIN) * bandFade(512, pixel);
    float2 gust = (noiseVolume.SampleLevel(blown / 64 + 0.6 * field.x, 0).xy - GRAIN) * bandFade(64, pixel);
    float2 eddy = noiseVolume.SampleLevel(float3(p / 8, 0.65 + g.time / 60), 0).xy - GRAIN;
    float2 diagonal = round(32 * (0.5 * along - 0.79 * crosswind)) / 32;
    float2 lateral = float2(-diagonal.y, diagonal.x);
    float2 second = float2(dot(p, diagonal), dot(p, lateral));
    float variance = (0.00015 + 0.00024 * wind + 0.0055 * max(wind - 1.5, 0) * fetchOver(at.xy)) * clamp(0.8 + 1.4 * gust.x + 0.8 * gust.y + 1.6 * field.x, 0.17, 1.8);
    float amplitude = lerp(0.64, 1, smoothstep(-0.08, 0.35, depth));
    float2 slope = 0;
    [unroll] for (uint i = 0; i < 5; i++) {
        LakeBand band = FETCH[i];
        float k = 32 * PI / band.period;
        float fade = 1 - smoothstep(0.45, 2.1, k * pixel * min(stretch, 3));
        float weight = variance * band.share;
        w.rough += weight * (1 - fade * fade);
        if (fade <= 0) continue;
        float2 q = uv / band.period + float2(0.17 * i - band.cycles * g.time / ANIMATION_PERIOD, 0.31 * i)
                 + gust * 0.18 + eddy * (0.034 + 0.065 * i);
        float3 wave = windBand(q);
        float2 drift = float2(1, 0.25) * floor(band.cycles * 0.25) * 4 * g.time / ANIMATION_PERIOD;
        float3 chop = windBand(second / band.period + float2(0.09, 0.42) - drift - 0.21 * eddy);
        float strength = sqrt(weight) * fade;
        slope += strength * (0.85 * (along * wave.x + crosswind * wave.y) * (1 + 0.11 * wave.z)
                           + 0.46 * (diagonal * chop.x + lateral * chop.y));
        w.rise += strength * (0.85 * wave.z + 0.46 * chop.z) / k;
    }
    float rain = g.precipitation * (1 - g.snow);
    if (rain > 0) {
        float resolved = detailWeight(pixel * stretch, 0.009, 12);
        if (resolved > 0) slope += resolved * rainRings(p, rain);
        w.rough += rain * (0.00042 - 0.00031 * resolved);
    }
    w.slope = amplitude * slope;
    w.rough *= amplitude * amplitude;
    w.rise = clamp(w.rise * amplitude, -SURGE, SURGE);
    w.sway = sqrt(variance) * amplitude;
    return w;
}

// Walk the transmitted ray in metres below the surface. Bracket the first
// crossing so a ray at a stone's silhouette cannot oscillate between it and sand.
float3 refractedBed(float3 bed, inout float depth, inout float3 below, float3 at, float3 dir, float window) {
    if (depth < 0.001 || window <= 0 || dir.z >= -0.1) return bed;
    float weight = smoothstep(0, 0.45, window) * (1 - smoothstep(0.55, 1.0, depth / window));
    if (weight <= 0) return bed;
    float4 origin = project(at);
    float3 step = -dir / dir.z;
    float4 delta = projectWay(step);
    float2 front = float2(0, depth), back = 0;
    float3 nearColour = bed, farColour = bed;
    float stride = 0.36 * depth;
    float d = stride;
    [loop] for (int i = 0; i < 8; ++i) {
        float4 clip = origin + delta * d;
        float2 uv = screenUV(clip);
        float2 edge = min(uv, 1 - uv);
        if (clip.w <= 0 || any(edge <= 0)) return bed;
        float4 tap = opaque.Load(int3(int2(uv * g.screen), 0));
        weight = min(weight, smoothstep(0.0, 0.035, min(edge.x, edge.y)));
        float z = max(0, taggedDepth(tap.a));
        float gap = z - d;
        if (gap > 0) {
            front = float2(d, gap);
            nearColour = tap.rgb;
        } else {
            back = float2(d, gap);
            farColour = tap.rgb;
        }
        if (abs(gap) < 0.0007 && z > 0) {
            depth = lerp(depth, z, weight);
            below = lerp(below, at + step * z, weight);
            return lerp(bed, tap.rgb, weight);
        }
        if (back.x > 0) {
            float t = clamp(front.y / (front.y - back.y), 0.24, 0.76);
            d = lerp(front.x, back.x, t);
        } else {
            d = min(d + stride, z);
            if (d > window) break;
        }
    }
    // An exposed stone can bracket the ray, but cannot supply the bed, its depth or its light.
    if (back.x + back.y <= 0) return bed;
    // A silhouette hides the back of a stone. Continue its visible texture
    // around the edge, rejecting taps that fall on a different depth layer.
    float t = front.y / (front.y - back.y);
    float hit = lerp(front.x, back.x, t);
    depth = lerp(depth, hit, weight);
    below = lerp(below, at + step * hit, weight);
    float gap = front.y - back.y;
    float side = smoothstep(0.003, 0.016, gap);
    if (side > 0) {
        float4 probe = origin + delta * (back.x - 0.77 * back.y);
        float2 uv = screenUV(probe);
        if (probe.w > 0 && all(uv > 0) && all(uv < 1)) {
            float4 depths = -opaque.GatherAlpha(uv) - SURGE;
            float4 error = abs(depths - (back.x + back.y)) / gap;
            float4 tap = filteredWaterTap(opaque, uv, select(depths > 0, 1 - smoothstep(0.2, 0.65, error), float4(0)));
            farColour = lerp(farColour, tap.rgb, side * tap.a);
        }
    }
    float blend = lerp(t, smoothstep(0, 0.14, t), side);
    return lerp(bed, lerp(nearColour, farColour, blend), weight);
}

float waterEdge(float3 at) {
    return min(0, opaque.SampleLevel(screenUV(project(at)), 0).a);
}

// Approximate the capillary rise at a solid boundary. Sample immersion on
// the water plane so the width of the curved lip stays fixed in metres.
void meniscus(inout Waves w, float3 at, float depth, float pixel) {
    float d = depth + w.rise;
    float detail = detailWeight(pixel, 0.005, 7) * (1 - smoothstep(0.009, 0.029, abs(d)));
    if (detail <= 0) return;
    float3 nudge = float3(0.0035, 0, 0);
    float2 gradient = float2(waterEdge(at + nudge) - waterEdge(at - nudge),
                             waterEdge(at + nudge.yxz) - waterEdge(at - nudge.yxz)) / (2 * nudge.x);
    float grade = length(gradient);
    float edge = smoothstep(0.08, 0.78, grade) * detail;
    float rise = edge * exp(-max(d, 0) / (0.0027 * clamp(grade, 0.12, 2.5)));
    w.slope += gradient * (0.46 * rise / max(grade, 0.08));
    w.rise += 0.00124 * rise;
}

int4 waterPatch(Raster r) {
    int2 i = int2(floor(r.lattice)) + HALO;
    return int4(heightTexel(i, r.layer).y, heightTexel(i + int2(1, 0), r.layer).y,
                heightTexel(i + int2(0, 1), r.layer).y, heightTexel(i + 1, r.layer).y);
}

// Whether a cell has a level of inland water at every corner. That of dry basins below the sea lies a kilometre down.
bool4 wetCorners(int4 levels) { return levels > -1000000; }
bool watered(int4 levels) { return all(wetCorners(levels)); }

// How the level of the water climbs, the same on both sides of the edge of a cell.
float2 waterTilt(Raster r) {
    int2 first = int2(floor(r.lattice)) + HALO - 1;
    float z[4][4];
    [unroll] for (int k = 0; k < 16; k++) {
        int2 at = int2(k & 3, k >> 2);
        bool corner = (at.x == 0 || at.x == 3) && (at.y == 0 || at.y == 3);
        int level = corner ? DRY : heightTexel(first + at, r.layer).y;
        z[at.y][at.x] = wetCorners(level).x ? level * MM : FAR;
    }
    float2 tilt[4];
    [unroll] for (int k = 0; k < 4; k++) {
        int x = 1 + (k & 1), y = 1 + (k >> 1);
        float here = z[y][x];
        float4 beside = float4(z[y][x + 1], z[y][x - 1], z[y + 1][x], z[y - 1][x]);
        bool4 wet = beside < FAR && here < FAR;
        float4 climb = select(wet, beside - here, 0) * float4(1, -1, 1, -1);
        tilt[k] = float2(climb.x + climb.y, climb.z + climb.w) / max(float2(int2(wet.xz) + int2(wet.yw)), 1);
    }
    float2 f = frac(r.lattice);
    return lerp(lerp(tilt[0], tilt[1], f.x), lerp(tilt[2], tilt[3], f.x), f.y) / r.cell;
}

// White water, where a stream runs steeply or spills over its sides, and the curtain of a great fall, whose water breaks up into strands on its way
// down. `pool` comes to lie at the foot of that.
void cascade(inout Waves w, inout Raster pool, float3 at, TileInstance tile, float pixel, float depth) {
    Raster r = pool;
    Channel channels[4];
    if (!channelsAt(r, channels)) return;
    float runs = 0, lip = 0;
    float2 way = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        Channel c = channels[k];
        if (c.halfWidth == UNBANKED) {
            way = c.velocity;
            lip = c.lip;
        } else if (c.halfWidth > 0) runs = max(runs, c.weight * saturate(2 - c.distance / (c.halfWidth + 8)));
    }
    const bool leaps = lip < r.cell && any(way != 0);
    if (!leaps && runs <= 0) return;
    float2 slope = waterTilt(r);
    // Water that falls freely is a cloud of drops.
    float height = g.eye.z + at.z, broken = smoothstep(0.7, 2, length(slope)), left = 0;
    if (leaps) {
        // The curtain spans no more than two of these cells.
        Raster wide = rasterAt(tile, r.lattice, min(tileLevel(tile), DRAINED + 1));
        way = normalize(way);
        int4 above = waterPatch(offsetRaster(wide, way * (lip - wide.cell))), below = waterPatch(offsetRaster(wide, way * (max(lip, -3 * wide.cell) + 2.8 * wide.cell)));
        float top = max(max(above.x, above.y), max(above.z, above.w)) * MM, low = min(min(below.x, below.y), min(below.z, below.w)) * MM, drop = top - low;
        if (watered(above) && watered(below) && drop > 3) {
            runs = smoothstep(3, 6, drop);
            broken = smoothstep(0.3, min(12, 0.5 * drop), top - height);
            left = height - low;
            // It shows no facets, but faces as the curtain does at large, and catches light from above.
            slope = lerp(slope, -min(length(slope), 2) * way, runs);
            pool = offsetRaster(wide, way * (max(lip, -3 * wide.cell) + 2.5 * wide.cell));
        }
    }
    float chute = smoothstep(0.09, 0.52, length(slope)) * smoothstep(0.0, 0.14, depth) * runs;
    if (chute <= 0) return;
    float3 p = localAt(at);
    float2 veins = grain(float3(p.xy, 0), 16, pixel) - GRAIN, down = normalize(slope);
    float3 fall = float3(p.xy, p.z + g.time * 8);
    float2 sheet = (noiseVolume.SampleLevel(fall / float3(8, 8, 16), 0).xy - GRAIN) * bandFade(16, pixel);
    fall.xy += 1.4 * veins + 0.16 * sheet;
    float2 threads = 0;
    [unroll] for (int k = 0; k < 3; k++) {
        // Strands of 2, 8 and 32 m across, the wider ones longer and faster.
        float wide = 2 << 2 * k, shown = bandFade(4 * wide, pixel);
        if (shown <= 0 || k > 0 && broken <= 0) continue;
        float3 q = float3(fall.xy, p.z + g.time * (k == 0 ? 8 : k == 1 ? 12.8 : 19.2)) / float2(wide, (k == 0 ? 8 : 4) * wide).xxy;
        threads += shown * (lerp(noiseVolume.SampleLevel(q * float3(1, 1.0 / 16, 1), 0).xy, noiseVolume.SampleLevel(q * float3(1.0 / 16, 1, 1), 0).xy, down.x * down.x) - GRAIN) * (k == 0 ? 0.4 + 0.6 * broken : broken);
    }
    float2 spray = grain(fall, 1, pixel) - GRAIN;
    float lace = 0.86 * veins.x + 0.67 * sheet.y + 1.08 * threads.x + 0.47 * spray.x;
    w.slope += chute * (slope + (1 + broken) * (sheet + threads + spray));
    w.rough += chute * 0.043;
    w.foam = lerp(w.foam, lerp(0.046 + 0.87 * smoothstep(-0.25, 0.39, lace), 0.5 + 0.48 * smoothstep(-0.5, 0.45, lace), broken), chute);
    // Its foot is lost in spray.
    if (left > 0) w.foam = lerp(w.foam, 0.96, chute * broken * 0.8 * exp(-left / 10));
}

float lakeDistance(View ray, float depth) {
    float lift = min(max(depth, 0), lakeWindow(ray.far * ray.dir.xy));
    if (lift <= 0) return ray.far;
    // Intersect the water over the exposed bed. At a fall the crossing and
    // the bed may be on different slopes, so bracket each tangent step.
    float lo = 0.1, hi = ray.far, d = hi;
    [loop] for (uint k = 0; k < 6; k++) {
        Raster r = underfoot(d * ray.dir);
        int4 z = waterPatch(r);
        if (k == 0 && (all(z == z.x) || !watered(z)))
            return max(lo, hi - lift / max(-ray.dir.z, 0.01));
        if (!watered(z)) break;
        float2 slope;
        float level = triangleHeight(z, frac(r.lattice), slope);
        float gap = level - (g.eye.z + d * ray.dir.z);
        if (abs(gap) < 0.0005) break;
        if (gap > 0) hi = d;
        else lo = d;
        float cosine = dot(slope * (MM / r.cell), ray.dir.xy) - ray.dir.z;
        float t = d - gap / max(cosine, 0.01);
        d = t > lo && t < hi ? t : (lo + hi) * 0.5;
    }
    return d;
}

// The water table rounds a rapid over several reaches. Follow the head loss
// along the current instead of painting the slope of each straight segment.
float riverGrade(TileInstance tile, Raster r, Run run) {
    Raster bed = rasterAt(tile, r.lattice, min(tileLevel(tile), DRAINED + 1));
    float2 delta = run.flow * (1.5 * bed.cell / max(length(run.flow), 1e-5));
    float2 levels;
    [unroll] for (uint k = 0; k < 2; k++) {
        Raster p = offsetRaster(bed, k == 0 ? -delta : delta);
        int4 z = waterPatch(p);
        // Beside a bank only some of the corners know the level.
        float4 share = bilinearWeights(frac(p.lattice)) * float4(wetCorners(z));
        float known = dot(share, 1);
        if (known <= 0.01) return run.fall;
        levels[k] = dot(share, float4(select(wetCorners(z), z, 0))) * MM / known;
    }
    return saturate((levels.x - levels.y) / (3 * bed.cell));
}

// How much of what a river carries is still afloat here: all along its margins, and for a way into the lake that it enters. Brooks clear at once.
float afloat(TileInstance tile, Raster r) {
    Channel channels[4];
    if (!channelsAt(rasterAt(tile, r.lattice, min(tileLevel(tile), DRAINED + 1)), channels)) return 0;
    float most = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        Channel c = channels[k];
        most = max(most, c.weight * smoothstep(4, 6, c.halfWidth) * smoothstep(90, 35, c.distance - c.halfWidth));
    }
    return most;
}

float4 lakeSurface(float4 bed, inout View ray, out float virtualDepth) {
    virtualDepth = 0;
    float3 below = ray.far * ray.dir;
    float window = lakeWindow(below.xy);
    float depth = taggedDepth(bed.a);
    float dist = lakeDistance(ray, depth);
    float3 at = offSphere(ray.dir * dist), view = upright(-ray.dir, at.xy);
    s_pivot = at.xy;
    float pixel = g.pixelAngle * dist;
    // The tile that shows far water knows where on the sheet it lies.
    if (dist > SERIES_REACH) latticeOf(tiles[surfaceInstance(visible.Load(int3(int2(screenUV(project(at)) * g.screen), 0)))], at.xy);
    TileInstance tile;
    Raster r = underfoot(at, tile);
    Run run = runAt(r, pixel, 1 / max(view.z, WATER_GRAZING), flatDirection(view));
    // The current carries shorter disturbances across the wind waves and rain rings.
    float current = swept(run);
    Waves w = lakeWaves(at, view, depth, pixel);
    if (current > 0) {
        float fall = max(riverGrade(tile, r, run), run.boil);
        Waves river = wavesAt(at, view, depth, run.flow, fall, 0, pixel, true);
        w.slope += current * river.slope;
        w.rough += current * current * river.rough;
        w.foam = river.foam;
        if (run.wide) {
            // A fall stirs up air, not silt. Its lace stands on dark water and closes the more, the harder it falls.
            float3 p = worldAt(at);
            float stirred = sqrt(run.boil), closed = smoothstep(-0.3, 0.3, grain(p, 32, pixel).x + 0.5 * grain(p, 128, pixel).x - 1.5 * GRAIN.x + 0.67 * stirred - 0.57);
            w.foam = lerp(min(1.6 * river.foam * river.foam, 0.95), 0.7 + 0.35 * river.foam, stirred * closed);
        } else w.air = current * river.air;
        w.foam *= current;
    }
    Raster pool = r;
    if (depth > 0) cascade(w, pool, at, tile, pixel, depth);
    addWake(w, at, pixel, depth);
    meniscus(w, at, depth, pixel);
    float edge = min(pixel, 0.018);
    float film = smoothstep(-edge, 2 * edge + 0.002, depth + w.rise);
    if (film <= 0) return float4(bed.rgb, 0);
    float3 dir = refract(-view, normalize(float3(-w.slope, 1)), INV_WATER_IOR);
    float3 bottom = refractedBed(bed.rgb, depth, below, at, dir, window);
    // Whatever shades the pool only reaches so high up a curtain.
    float open = openAt(pool.lattice, pool.layer);
    if (any(pool.lattice != r.lattice)) open = raisedSun(pool, g.eye.z + at.z - waterLevel(waterPatch(pool), frac(pool.lattice)), open);
    Light light = lightAt(at, open);
    if (any(light.sun > 0)) light.sun *= sunlitFast(at, 0.02) * grassSun(at);
    float direct = luma(levelSun(light));
    float focus = clamp(rcp(max(0.45, 1 - w.focus)), 0.56, 1.84);
    if (direct > 0 && current < 1 && depth > 0 && depth < 4)
        focus *= lerp(caustics(below, depth, w.sway, LAKE_CAUSTIC, pixel), 1, max(current, smoothstep(2, 4, depth)));
    bottom *= 1 + (focus - 1) * direct / max(1, direct + luma(light.sky));
    float4 water = waterRadiance<true>(bottom, max(0, depth + w.rise), 0, w, at, view, light, biomeAt(at, GRAIN), 1 - max(current, current < 1 ? afloat(tile, r) : 0));
    ray.far = lerp(ray.far, dist, film);
    float cosine = dot(ray.dir, g.forward);
    float z = ray.far * cosine;
    if (water.a > 0) virtualDepth = z + water.a * cosine;
    // Reflections need their own reprojection even beyond the last visible stone on the bed.
    return float4(lerp(bed.rgb, water.rgb, film), depth > 0 && z < BANK_RANGE ? -z : 0);
}
