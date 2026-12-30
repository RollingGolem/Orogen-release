implementing orogen;

// Four layers: fair clouds and dust, the low sheet and precipitation, wind and clearances, then the altitude of the low clouds, mist and scud.
[[vk::binding(BIND_WEATHER, 0)]]
Sampler2DArray<float4> weatherMap;
[[vk::binding(BIND_FOG_CEILING, 0)]]
Sampler2DArray<float4> fogCeiling; // And the rest that `reliefAbout` tells.

static const float DUST_DEEP = 1500.0;

struct Conditions {
    float cloud, rain; // The low sheet, and the share of a downpour that falls from it.
    float tower; // How much of it stands in thunderheads.
    float fallen; // Accumulated precipitation.
};

// They lie on the eye's map, around `weatherCentre`.
float4 weatherTexel(float2 rel, float layer) {
    return weatherMap.SampleLevel(float3(0.5 + (rel - g.weatherCentre) / g.weatherSide, layer), 0);
}

// A direction of the eye's axes in those of the Earth, which has turned under the stars.
float3 toEarth(float3 v) {
    float2 s = float2(dot(g.stars[0].xyz, v), dot(g.stars[1].xyz, v)), turn = unitVector(g.stars[2].w);
    return float3(turn.x * s.x + turn.y * s.y, turn.x * s.y - turn.y * s.x, dot(g.stars[2].xyz, v));
}

// A place in the Earth's own axes, in metres. Noise read there has no seams, however much of the globe is in sight.
float3 onEarth(float2 rel) { return PLANET * toEarth(upright(float3(0, 0, 1), -rel)); }

// From high up the texels of the maps are tens of kilometres wide. Noise frays the clouds, which would be as round, but not on the chart.
float2 frayed(float2 rel) {
    float cell = g.weatherSide / LAYOUT_WEATHER_MAP;
    if (cell < 10000 || g.chartScale > 0) return rel;
    float period = exp2(ceil(log2(8 * cell)));
    return rel + 3.6 * cell * smoothstep(10000, 16000, cell) * (noiseVolume.SampleLevel(oblique(onEarth(rel) / period), 0).xy - GRAIN);
}

// How far the eye's map draws out the ground at a place.
float stretchAt(float2 rel) { return 1 + dot(rel, rel) / (4 * PLANET * PLANET); }

// A lower bound on metres along a ray before low cloud and before rain, from the metres `dir` that it runs over the ground in one.
// Bilinear filtering can spread either by a texel on each axis. Allow for subtexel rounding too, and for a ray that turns against the axes.
float2 clearWeather(float2 rel, float2 dir) {
    float cell = g.weatherSide / LAYOUT_WEATHER_MAP;
    float2 gap = weatherTexel(rel, 2).zw * 255 - (cell < 10000 ? 2.25 : 4.5);
    return max(0, gap) * (cell / max(1.42 * length(dir) * stretchAt(rel), 1e-5));
}

Conditions weatherAt(float2 rel) {
    float4 texel = weatherTexel(frayed(rel), 1);
    Conditions conditions = { texel.x, texel.y * texel.y, texel.z, texel.w };
    return conditions;
}

struct Fair {
    float cumulus, dust, middle, high;
};

Fair fairAt(float2 rel) {
    float4 texel = weatherTexel(frayed(rel), 0);
    Fair fair = { texel.x, texel.y, texel.z, texel.w };
    return fair;
}

// How far a share of a downpour wets what it falls on. Most rain is light, and soon does.
float drenching(float rain) { return 1 - exp(-14 * rain); }

float sineLatitude(float2 rel) { return dot(g.stars[2].xyz, upright(AXIS_Z, -rel)); }

// How far a place is into its winter. The south has its seasons half a year from the north.
float northAt(float2 rel) { return smoothstep(-0.17, 0.17, sineLatitude(rel)); }
float winterAt(float2 rel) { return lerp(1 - g.winter, g.winter, northAt(rel)); }

// The sine of how high the sun stands at noon.
float noonAt(float2 rel) {
    float north = sineLatitude(rel), lean = dot(g.stars[2].xyz, g.sun);
    return north * lean + sqrt(saturate((1 - north * north) * (1 - lean * lean)));
}

// The leaves of trees that shed them: the share that has gone, and how far the others have turned.
struct Leafage {
    float shed, turned;
};

// °C of the air that tells plants the season, `altitude` metres up. Those that know only cool summers hold on for longer.
float growingAir(float2 rel, float altitude) {
    float4 place = climateTexel(g.rootUv + sheetOf(rel) / ROOT);
    float2 air = lerp(LAYOUT_COLDEST, LAYOUT_WARMEST, float2(place.z, lerp(place.z, place.w, winterAt(rel)))) - LAPSE * max(altitude, 0);
    return air.y - min(air.x - 16, 0);
}

// How far a place is into its autumn.
float coolingAt(float2 rel) { return lerp(1 - g.cooling, g.cooling, northAt(rel)); }

// By air so much `warmer` than that. Woods south of some 30° N are evergreen, however cold their heights.
Leafage leafageOf(float2 rel, float altitude, float warmer) {
    float air = growingAir(rel, altitude) + warmer, sheds = smoothstep(0.47, 0.55, sineLatitude(rel));
    Leafage l = { sheds * smoothstep(8.5, 5.5, air), sheds * smoothstep(13, 9, air) * smoothstep(0.3, 0.7, coolingAt(rel)) };
    return l;
}

// The grass that the year has cured: its share, how much of that thirst has, which wet ground is spared, how far the sun has bleached it since, and how
// much of it is the sedge and heath of cold summers, which cure russet.
struct Cured {
    float share, parched, bleached, russet;
};

Cured curedAt(float3 at) {
    float2 rootUv = g.rootUv + sheetOf(at.xy) / ROOT, rains = float2(climateTexel(rootUv).y, snowMap.SampleLevel(rootUv, 0).y);
    // °C of summer and of winter there, and metres that would fall in a year of either.
    float2 air = lerp(LAYOUT_COLDEST, LAYOUT_WARMEST, climateTexel(rootUv).zw) - LAPSE * max(g.eye.z + at.z, 0);
    rains *= rains * LAYOUT_WETTEST;
    rains.x = max(2 * rains.x - rains.y, 0);
    float winter = winterAt(at.xy), bleached = smoothstep(0.9, 0.4, coolingAt(at.xy)), now = lerp(air.x, air.y, winter);
    // The growth of a mild year ends as the days cool. Frost comes early to the heights.
    float cold = max(lerp(0.8, 0.95, bleached) * smoothstep(0, 0.6, winter) * smoothstep(12, 5, air.y), 0.95 * smoothstep(0, -4, now - min(6, air.x - 1)));
    // Where a season brings less rain than its warmth draws from the ground the hills turn golden.
    float thirst = 0.95 * smoothstep(0.50, 0.25, 14.4 * lerp(rains.x, rains.y, winter) / max(now - 4, 2)), more = max(thirst - cold, 0);
    Cured c = { cold + more, more, lerp(bleached, 0.6, more / max(cold + more, 1e-3)), smoothstep(13, 9, air.x) };
    return c;
}

// How many of the herbs flower. A few cold weeks end that, and none does in a sward that has cured.
float inFlower(float3 at) { return smoothstep(9, 12, growingAir(at.xy, g.eye.z + at.z)) * saturate(1 - 1.25 * curedAt(at).share); }

// °C that the hour and the weather over the eye add to the air of the season. Far places keep their own hour.
float warmerAt(float2 rel) { return g.warmer * exp(-length(rel) / 300000); }

// Share of water that is frozen at an air temperature.
float frost(float temperature) {
    return smoothstep(LAYOUT_SLEET, LAYOUT_SNOWFALL, temperature);
}

// Snow lies through the year where the `chill` of the climate is a few degrees colder than that.
float perennialSnow(float chill) {
    return smoothstep(-1.2, -4.2, chill);
}

struct Precipitation {
    float wet, snow;
};

static const float DAYS = 365 / (2 * PI); // Days to a radian of the year.

// The part of the year below freezing, and degree days of thaw since. Ice and snow melt by the same calendar.
struct Season { float now, half, mean, swing, thaw; };

Season freezeSeason(float2 year, bool north) {
    float phase = atan2(1 - 2 * g.cooling, 2 * g.winter - 1) + (north ? 0 : PI), mean = 0.5 * (year.x + year.y), swing = max((year.x - year.y) / 1.8, 0.01);
    // It freezes from so many radians before the coldest day until as many after it.
    float half = acos(clamp(mean / swing, -1, 1)), now = phase + half;
    now -= 2 * PI * floor(now / (2 * PI)) + half;
    float thaw = now < half ? 0 : DAYS * (mean * (now - half) - swing * (sin(now) - sin(half)));
    Season season = { now, half, mean, swing, thaw };
    return season;
}

// Thin winter snow and what is left of a deep pack in the spring, in metres of water.
float winterSnow(Climate climate, float2 rel) {
    float need = lerp(0.3, 0.015, climate.keeps) + climate.worn;
    float thin = smoothstep(0.5, -3.5, climate.air) * smoothstep(0.5 * need, need, climate.frost);
    if (thin == 1 || climate.frost <= 0.02 || climate.coldest >= 2 || climate.air > 9) return thin;
    Season s = freezeSeason(float2(climate.summer, climate.coldest), northAt(rel) > 0.5);
    float days = min(s.now + s.half, 2 * s.half) * DAYS;
    float deep = min(0.55 * climate.rain, max(climate.frost - 0.4 * climate.worn, 0) * days / 365);
    float melted = s.thaw * (0.0032 + 0.0024 * climate.worn);
    // By late summer the measured snow line, rather than a winter's precipitation, tells what stays.
    float spring = smoothstep(PI, 2.15, s.now) * smoothstep(2, 0, climate.coldest);
    return max(thin, spring * smoothstep(0.02, 0.22, deep - melted) * smoothstep(9, 6, climate.air));
}

// Rain saturation and accumulated snow share a single freezing transition.
Precipitation precipitation(float2 rel, Climate climate) {
    Precipitation fall = { 0, winterSnow(climate, rel) };
    if (g.weatherOn <= 0) return fall;
    Conditions state = weatherAt(rel);
    float ice = frost(climate.air + warmerAt(rel));
    // What has just fallen takes two hours to dry.
    fall.wet = max(drenching(state.rain), smoothstep(0.7, 1, state.fallen)) * (1 - max(ice, fall.snow));
    fall.snow = max(fall.snow, state.fallen * ice);
    return fall;
}

// Cover of the snow lying after a fall.
float settled(float snow) {
    return smoothstep(0.25, 0.75, snow);
}

float snowed(float3 at) {
    return settled(precipitation(at.xy, climateAt(at.xy, g.eye.z + at.z)).snow);
}

// The ceiling of the mist, how high the land lifts the air over a place, the highest ground within four kilometres and the mean of what lies
// around, from maps that lie on the sheet. The outer fifth of each blends into the next, which is four times as wide and as coarse.
float4 reliefAbout(float2 sheet) {
    float2 off = (sheet - g.fogCentre) / LAYOUT_FOG_SIDE, own = abs(sheet) / (0.75 * LAYOUT_FOG_SIDE);
    // They change over as far from the eye wherever it stands on them.
    float far = 2 * max(max(abs(off.x), abs(off.y)), max(own.x, own.y));
    int layer = clamp(int(ceil(0.5 * log2(max(far, 1e-3)))), 0, LAYOUT_FOG_LAYERS - 1);
    float wide = exp2(2 * layer), next = smoothstep(0.8, 1, far / wide);
    float4 relief = fogCeiling.SampleLevel(float3(0.5 + off / wide, layer), 0);
    if (next > 0 && layer + 1 < LAYOUT_FOG_LAYERS) relief = lerp(relief, fogCeiling.SampleLevel(float3(0.5 + off / (4 * wide), layer + 1), 0), next);
    return relief * LAYOUT_FOG_CEILING_RANGE - LAYOUT_FOG_CEILING_BIAS;
}

// Mist fills the hollows of the land: its extinction per metre where it is full, and how far a point lies under its ceiling, in units of
// FOG_THICK, the metres over which it thickens there. As far again beneath that it has thinned to FOG_LIFTED, for the ground has begun to warm.
struct Mist {
    float full, depth;
};
static const float FOG_THICK = 40, FOG_LIFTED = 0.4;

float mistDensity(Mist mist) { return mist.full * (saturate(mist.depth) - (1 - FOG_LIFTED) * saturate(mist.depth - 1)); }

// The mean between two depths.
float meanMist(float start, float end) { return meanFogDensity(start, end) - (1 - FOG_LIFTED) * meanFogDensity(start - 1, end - 1); }

Mist mistOver(float2 rel, float altitude, float pixel) {
    float damp = weatherTexel(rel, 3).y;
    Mist mist = { LAYOUT_FOG * damp, -1 };
    if (damp <= 0) return mist;
    float2 sheet = sheetOf(rel), off = abs(sheet - g.fogCentre) / LAYOUT_FOG_SIDE, field = g.eye.xy + sheet;
    // It thins out towards the end of the widest map and for an eye in space, which sees farther.
    mist.full *= smoothstep(1, 0.67, 2 * max(off.x, off.y) / exp2(2 * LAYOUT_FOG_LAYERS - 2)) * smoothstep(400000, 150000, g.eye.z);
    // Its top lies uneven over kilometres. Below that it billows and tears into wisps, and only the dampest nights fill a hollow from side to side. All
    // read the noise at another height from place to place, so that no repeat shows.
    float2 tract = noiseVolume.SampleLevel(float3(((g.rootUv - 0.5) * ROOT + sheet) / 131072, 0.29), 0).xy, blown = field - g.cloudDrift * 0.0625;
    float2 broad = bandFade(CLOUD_PERIOD / 3, pixel) * (noiseVolume.SampleLevel(float3(field * (3 / CLOUD_PERIOD), 4 * tract.x), 0).xy - GRAIN);
    float2 billow = bandFade(2048, pixel) * (noiseVolume.SampleLevel(float3(blown / 2048 + 0.3 * broad, 2 * broad.x + 3 * tract.y + altitude / 2048), 0).xy - GRAIN);
    float2 wisp = bandFade(512, pixel) * (noiseVolume.SampleLevel(float3(blown / 512 + 0.4 * billow, altitude / 256), 0).xy - GRAIN);
    float2 shred = bandFade(128, pixel) * (noiseVolume.SampleLevel(float3(blown / 128 + 0.5 * wisp, altitude / 64), 0).xy - GRAIN);
    float uneven = 70 * (tract.y - GRAIN.y) + dot(broad, float2(60, 30)) + dot(billow, float2(200, 100)) + dot(wisp, float2(90, 50)) + dot(shred, float2(26, 14));
    mist.depth = (reliefAbout(sheet).x - 110 * smoothstep(1, 0.2, damp) + uneven - altitude) / FOG_THICK;
    return mist;
}

// The optical depth of the mist over a point.
float mistAbove(Mist mist) { return mist.full * FOG_THICK * (fogIntegral(mist.depth) - (1 - FOG_LIFTED) * fogIntegral(mist.depth - 1)); }

// How deep that lies towards the sun for its light, of which droplets only nudge the most.
float mistSunward(float above, float rise) { return 0.28 * above / max(rise, 0.05); }

// The light that mist sends towards the eye as shares of that of the sun, of the sky and of the ground, as a slab as deep as its hollow.
float3 mistGlow(Mist mist, float rise, float cosSun, float climb) {
    Mist hollow = { mist.full, max(mist.depth, LAYOUT_FOG_DEEP / FOG_THICK) };
    float up = mistAbove(mist), whole = mistAbove(hollow);
    return scatteredOften(mistSunward(up, rise), up, whole - up, whole, rise, cosSun, climb);
}

float fogIntegral(float depth) {
    return depth < 0 ? 0 : depth < 1 ? depth * depth / 2 : depth - 0.5;
}

// Integrate saturate(depth) assuming a linear change in depth across the step.
float meanFogDensity(float start, float end) {
    return abs(end - start) > 1e-4 ? (fogIntegral(end) - fogIntegral(start)) / (end - start) : saturate(end);
}

struct Drop {
    float4 position : SV_Position;
    float3 across; // Quad coordinates and ice.
    nointerpolation float4 light;
};

[shader("vertex")]
Drop rainVertex(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    float2 corner = QUAD[vertex];
    float3 seed = unpackSeed(hash(instance));
    // Sleet is a mix of two populations. Each trajectory closes at both the clock and wind wraps.
    float rank = unit16(hash(instance ^ GOLDEN_HASH));
    float flakes = LAYOUT_FLAKES_PER_DROP * g.snow / (1 + (LAYOUT_FLAKES_PER_DROP - 1) * g.snow);
    bool snow = rank < flakes;
    const float CUBE = 32;
    float trips = round((snow ? 1.2 + 0.6 * seed.x : 7 + 2 * seed.x) * ANIMATION_PERIOD / CUBE);
    float carried = snow ? 0.875 : 0.1875;
    float3 fall = float3(carried * g.wind, -trips * CUBE / ANIMATION_PERIOD);
    float3 travel = float3(carried * g.cloudDrift, fall.z * g.time);
    float3 p = frac(seed + (travel - driftAt(0)) / CUBE) * CUBE - CUBE / 2;
    if (snow) {
        float2 flutter = round((1 + seed.yz) * ANIMATION_PERIOD / (2 * PI));
        p.xy += 0.25 * sin(float2(phaseAt(g.time, flutter.x), phaseAt(g.time, flutter.y)) + 2 * PI * seed.zx);
    }
    float d = length(p);
    float fade = smoothstep(0.55, 2, d) * (1 - smoothstep(snow ? 12 : 5, snow ? 16 : 11, d));
    if (flakes > 0 && flakes < 1) fade *= smoothstep(0, 0.015, abs(flakes - rank));
    Drop drop = { float4(2, 2, 0, 1), 0, 0 };
    float4 clip = project(p);
    float2 margin = 0.16 * (1 + float2(length(g.viewProj[0].xyz), length(g.viewProj[1].xyz)));
    if (fade <= 0 || any(abs(clip.xy) > clip.w + margin)) return drop;

    // The visibility buffer can hold the lake bed. Stop the fall at the water above it.
    if (g.localLight > 0) {
        Footing land = footing(underfoot(p));
        float lift = g.eye.z + p.z - land.z;
        fade *= smoothstep(-0.005, 0.065, lift + min(0, land.clearance));
        if (fade <= 0) return drop;
        Forest wood = nearbyForest(p.xy);
        fade *= 1 - 0.70 * wood.density * smoothstep(0, 5, wood.height - lift) * g.localLight;
    }

    float3 dir = p / d;
    float3 side, along, light;
    if (snow) {
        float radius = max(0.004 + 0.007 * seed.y, 0.6 * g.pixelAngle * d);
        side = normalize(g.right) * radius;
        along = normalize(g.up) * radius;
        light = 0.6 * levelLight(cameraLight());
    } else {
        float radius = max(0.004, 1.2 * g.pixelAngle * d);
        float3 axis = cross(fall, dir);
        float speed = length(axis);
        side = speed > 1e-5 ? axis / speed : normalize(g.right);
        along = cross(dir, side) * max(radius, speed * (0.004 + 0.003 * seed.y));
        side *= radius;
        light = frameData[0].camSky * float3(0.50, 0.56, 0.62)
              + frameData[0].camSun * (0.025 + 0.48 * pow(saturate(dot(dir, g.sun)), 12));
    }
    drop.position = project(p + along * corner.y + side * corner.x);
    drop.across = float3(corner, snow ? 1 : 0);
    drop.light = float4(light / PI, 1) * fade;
    return drop;
}

[shader("fragment")]
float4 rainFragment(Drop drop) : SV_Target {
    float depth = sceneDepth.Load(int3(int2(drop.position.xy), 0));
    if (drop.position.z < depth) discard;
    float shape = drop.across.z > 0 ? 0.6 * saturate(2 - 2 * length(drop.across.xy))
                                    : 0.071 * exp2(-dot(drop.across.xy * drop.across.xy, float2(5, 2.6)));
    return drop.light * (shape * saturate((linearDepth(depth) - linearDepth(drop.position.z)) / 0.06));
}

// Lightning that comes down from the clouds. Its path is halved again and again, each time bent half as far, which noise of doubling
// frequency does for any point by itself: nothing is stored.
float2 crooked(uint seed, float t) {
    float2 sum = 0;
    float bend = 1;
    for (uint octave = 0; octave < 7; octave++) {
        float p = t * (3u << octave);
        uint cell = uint(p);
        sum += bend * (lerp(unpackSeed(hash(seed + octave * 977 + cell)).xy, unpackSeed(hash(seed + octave * 977 + cell + 1)).xy, frac(p)) - 0.5);
        bend *= 0.505;
    }
    return sum;
}

float3 boltTrunk(uint seed, float t) {
    float high = cloudBase() + 400 - g.landLevel;
    float2 lean = 0.35 * high * (unpackSeed(hash(seed)).xy - 0.5);
    float2 xy = g.bolt.xy + lean * (1 - t) + 0.30 * high * smoothstep(1, 0.75, t) * crooked(seed, t);
    // It ends below the lowest ground around, and the land hides the rest.
    return float3(xy, lerp(cloudBase() + 400, g.landLevel - 250, t) - g.eye.z);
}

float3 boltBranch(uint seed, uint branch, float t, out float power) {
    uint own = hash(seed + 31 * branch);
    float3 r = unpackSeed(own), q = unpackSeed(hash(own));
    float from = 0.08 + 0.80 * (branch + r.x) / LAYOUT_BOLT_BRANCHES;
    float high = cloudBase() - g.landLevel, left = high * (1 - from);
    // The first few reach far, the others are twigs.
    bool major = branch % 6 == 0;
    float reach = high * (major ? 0.16 + 0.30 * r.y : 0.02 + 0.09 * r.y), drop = left * (major ? 0.45 + 0.45 * r.z : 0.10 + 0.25 * r.z);
    float2 way = reach * unitVector(2 * PI * q.x);
    power = (major ? 0.30 : 0.10) * exp(-2.35 * t * t);
    return boltTrunk(seed, from) + float3(way * t + 0.55 * (reach + 0.3 * drop) * (crooked(own, 0.6 * t) - crooked(own, 0)), -drop * t);
}

struct Spark {
    float4 position : SV_Position;
    float across : TEXCOORD0;
    float3 light : TEXCOORD1;
};

[shader("vertex")]
Spark boltVertex(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    static const float2 QUAD[LAYOUT_DROP_VERTICES] = { float2(-1, 0), float2(1, 0), float2(1, 1), float2(-1, 0), float2(1, 1), float2(-1, 1) };
    uint seed = uint(g.bolt.z);
    float age = frac(g.bolt.z);
    float power = 1, unused;
    float3 a, b;
    if (instance < LAYOUT_BOLT_TRUNK) {
        a = boltTrunk(seed, float(instance) / LAYOUT_BOLT_TRUNK);
        b = boltTrunk(seed, float(instance + 1) / LAYOUT_BOLT_TRUNK);
    } else {
        uint piece = instance - LAYOUT_BOLT_TRUNK, branch = piece / LAYOUT_BOLT_TWIG, k = piece % LAYOUT_BOLT_TWIG;
        a = boltBranch(seed, branch, float(k) / LAYOUT_BOLT_TWIG, power);
        b = boltBranch(seed, branch, float(k + 1) / LAYOUT_BOLT_TWIG, unused);
    }
    float2 corner = QUAD[vertex];
    float3 at = lerp(a, b, corner.y);
    float dist = length(at);
    // The leader descends, the bright return climbs, and the forks cool before the trunk.
    float progress = saturate((cloudBase() + 400 - g.eye.z - at.z) / (cloudRise() + 650));
    float charge = age < 0.10 ? smoothstep(0, 0.06, age * 10 - progress)
                              : lerp(0.04, 1, smoothstep(0, 0.004, age - 0.10 - 0.014 * (1 - progress)));
    if (instance >= LAYOUT_BOLT_TRUNK) charge *= 0.12 + 0.88 * exp(-8.6 * max(age - 0.10, 0));
    // Overlap the elbows. Below a pixel, dim the channel instead of thinning it.
    float radius = 1.2 * sqrt(power), wide = max(radius, 1.5 * g.pixelAngle * dist);
    float3 axis = normalize(b - a), side = cross(axis, at);
    at += wide * (side * (corner.x / max(length(side), 1e-5)) + 0.7 * (corner.y - 0.5) * axis);
    float inside = smoothstep(cloudBase() + 150, cloudBase() - 150, g.eye.z + at.z);
    float clear = exp(-dist * (1.0 / 14000 + g.precipitation / 6000));
    float energy = 2.5e5 * power * (radius / wide) * charge * g.bolt.w * inside * clear;
    Spark spark = { project(at), corner.x, float3(0.72, 0.80, 1) * (energy * frameData[0].postScale) };
    return spark;
}

[shader("fragment")]
float4 boltFragment(Spark spark) : SV_Target {
    if (spark.position.z < sceneDepth.Load(int3(int2(spark.position.xy), 0))) discard;
    float core = exp2(-6 * spark.across * spark.across);
    return float4(min(spark.light, 100) * core, 0);
}

// How high trees grow, rain, summer and winter; and from which height on snow lies through the summer, and the rain of winter.
[[vk::binding(BIND_CLIMATE, 0)]] Sampler2D<float4> climateMap;
[[vk::binding(BIND_SNOWS, 0)]] Sampler2D<float2> snowMap;
float4 climateTexel(float2 rootUv) { return climateMap.SampleLevel(rootUv, 0); }

struct Climate {
    float temperature; // °C by which plants fare: that of the season in which they grow, less some degrees. Trees end at 1.5.
    float chill; // °C by which snow does. It lasts through the summer below -3.
    float air, coldest, summer; // °C of this season and of the coldest and warmest quarters of the year.
    float keeps; // How well a thin cover of snow lasts: where winters are bitter cold, until the sun of summer stands high.
    float worn; // Metres a year of winter's rain, as snow, that a high sun and the wind take up though the air is somewhat below freezing.
    float rain, frost; // Metres that fall in a year, and that would if all of it were winter. Only told where that is cold.
};

// Summer and winter, how high snow lies and the rain of winter, and the same through a quadratic spline, which bends evenly from pixel to pixel.
float4 coldTexel(float2 rootUv) { return float4(climateTexel(rootUv).zw, snowMap.SampleLevel(rootUv, 0)); }
float4 coldSpline(float2 rootUv) {
    float2 at = rootUv * LAYOUT_MAP, whole = floor(at), f = at - whole;
    // Of three pixels in a row the first two in one tap, then the last.
    float2 after = 0.5 * f * f, before = 1 - after;
    float2 first = (whole - 0.5 + (0.75 - (f - 0.5) * (f - 0.5)) / before) / LAYOUT_MAP, last = (whole + 1.5) / LAYOUT_MAP;
    return before.y * (before.x * coldTexel(first) + after.x * coldTexel(float2(last.x, first.y)))
         + after.y * (before.x * coldTexel(float2(first.x, last.y)) + after.x * coldTexel(last));
}

// How much steeper than elsewhere faces hold their snow. Above the line of lasting snow that of a summer's rains falls wet and freezes on, as
// `Patch::clings` in worldgen.
float clings(Climate c) { return 1 + LAYOUT_CLINGS * saturate((-0.5 - c.chill) / 3.5) * saturate((c.rain - 1) / 1.4) * saturate((0.9 - c.frost / max(c.rain, 0.01)) / 0.5); }

// The climate that snow meets on a slope, which is the colder and the less worn the more it faces away from the sun.
Climate onSlope(Climate c, float2 tilt, float2 rel) {
    float shaded = dot(tilt, shadeward(rel)) / (0.13 + length(tilt));
    c.chill -= LAYOUT_SHADE_COOLS * (shaded + max(shaded, 0) * min(length(tilt), 2));
    c.worn *= saturate(1 - 1.2 * shaded);
    return c;
}

// The `chill` of a height where snow lasts from `line`, as the map holds it.
float chillUnder(float line, float altitude) { return LAPSE * (lerp(LAYOUT_LOWEST, LAYOUT_HIGHEST, line) - altitude) - 3; }

// The climate at a place of the root tile, `altitude` metres up and `winter` into its winter. As `Heights` in worldgen. Where it is `even` the edge
// of snow shows no steps of the maps.
Climate climateOn(float2 rootUv, float altitude, float winter, bool even = false) {
    float4 texel = climateTexel(rootUv);
    float2 sea = lerp(LAYOUT_COLDEST, LAYOUT_WARMEST, texel.zw);
    float up = max(altitude, LAYOUT_LOWEST_GROUND), year = sea.x - sea.y, under = LAPSE * (lerp(LAYOUT_LOWEST, LAYOUT_HIGHEST, texel.x) - up), edge = 1.5 + under;
    float mild = sea.x + 0.05 * year - 3.5 - 2.5 * min(0.044 * year, 1) - LAPSE * up, summer = sea.x - LAPSE * up;
    if (under < 0) edge = min(1.5 + 3 * under / max(summer - under - 3.5, 2), 1.75 * (summer - 3.5) - 1.5);
    Climate result = { lerp(edge, mild, saturate((edge - 4.5) / 6)), 10, lerp(sea.x, sea.y, winter) - LAPSE * up, sea.y - LAPSE * up, summer, smoothstep(-2, -22, sea.y - LAPSE * up) * smoothstep(0, 0.25, winter), 0, texel.y * texel.y * LAYOUT_WETTEST, 0 };
    if (edge < 1.5 || result.air < 9.5 && result.coldest < 2.5) {
        float4 cold = even ? coldSpline(rootUv) : coldTexel(rootUv);
        if (even) {
            float2 year = lerp(LAYOUT_COLDEST, LAYOUT_WARMEST, cold.xy) - LAPSE * up;
            result.air = lerp(year.x, year.y, winter);
            result.coldest = year.y;
            result.summer = year.x;
        }
        if (edge < 1.5) result.chill = chillUnder(cold.z, up); // None lasts among trees.
        result.frost = cold.w * cold.w * LAYOUT_WETTEST;
    }
    return result;
}

// The climate that ice meets, which flows down among trees.
Climate climateOfIce(float2 rootUv, float altitude) {
    Climate climate = climateOn(rootUv, altitude, 0);
    climate.chill = chillUnder(snowMap.SampleLevel(rootUv, 0).x, altitude);
    return climate;
}

Climate climateAt(float2 rel, float altitude, bool even = false) {
    Climate climate = climateOn(g.rootUv + sheetOf(rel) / ROOT, altitude, winterAt(rel), even);
    float noon = noonAt(rel);
    climate.keeps *= smoothstep(0.72, 0.64, noon);
    climate.worn = 0.6 * smoothstep(0.5, 0.72, noon) * smoothstep(-12, -4, climate.air);
    return climate;
}

// Snow lying where nothing sheds it, fallen lately or through the year.
float lyingSnow(float3 at) {
    Climate climate = climateAt(at.xy, g.eye.z + at.z);
    return max(settled(precipitation(at.xy, climate).snow), perennialSnow(climate.chill));
}
