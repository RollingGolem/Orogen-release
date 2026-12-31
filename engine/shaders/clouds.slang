implementing orogen;

// The low sheet and its thunderheads follow the weather map. So do cumulus, altocumulus and cirrus, each at a height of its own.
[[vk::binding(BIND_CLOUDS, 0)]] Sampler2D<float4> cloudMap;
[[vk::binding(BIND_CLOUD_SHADOW, 0)]]
Sampler2D<float4> cloudShadowMap;
[[vk::binding(BIND_DOME, 0)]] Sampler2D<float4> dome;
[[vk::binding(BIND_DOME_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> domeOut;

static const float CLOUD_RANGE = 80000;
static const float CLOUD_PERIOD = LAYOUT_CLOUD_PERIOD; // The host wraps the eye and the cloud drift at this distance.

float cloudBase() { return g.cloudBase; }
// Low clouds follow the land of each region: how much higher than over the eye they hang at a place.
float hangs(float2 rel) { return LAYOUT_WEATHER_BASE * (weatherTexel(rel, 3).x - weatherTexel(0, 3).x); }
float cloudRise() { return g.cloudBase - g.landLevel; } // Over the land.

// How far the eye stands over the base of the low clouds, whose near billows then hide the fog beneath.
float cloudImmersion() {
    return smoothstep(0, 240, g.eye.z - cloudBase());
}

// The place that a ray from `altitude` above or below the eye reaches.
float3 placeAlong(float3 dir, float altitude, float dist) { return offSphere(float3(dir.xy * dist, dir.z * dist + altitude - g.eye.z)); }

// Where the air over a place lies in the noise that the wind carries along, wrapped with the eye, and a way over the ground in that.
float2 cloudField(float2 rel) { return g.cloudAxes.xy + cmul(g.cloudAxes.zw, sheetOf(rel)); }
float2 cloudWay(float2 way) { return cmul(g.cloudAxes.zw, way / g.scale); }

// Metres of the sheet's own, from its middle.
float2 onSheet(float2 rel) { return (g.rootUv - 0.5) * ROOT + sheetOf(rel); }

// A place in the noise volume, in metres. The field above repeats itself after some kilometres, so the height at which it is read swings from
// place to place, and no eye finds the repeats. It ends with the reach of the sheet's series: where a pixel is wide, places on the globe
// itself take over by the share `afar`.
struct CloudSpot {
    float3 near, far;
    float afar;
    float high; // How far the eye takes in a whole deck at once.
};
static const float2 AT_REST = float2(5012216, 2184532); // The swing's, over the Faroes, whose sky was matched with a photograph.

CloudSpot spotAt(float2 rel, float pixel) {
    float reach = 2.5 * length(rel) * pow(g.scale * length(g.lattice[1].zw), 1.0 / 3);
    float2 off = onSheet(rel) - AT_REST;
    float swing = 16000 * (2 - cos(dot(off, float2(4.0e-5, 1.9e-5))) - cos(dot(off, float2(-2.6e-5, 4.7e-5))));
    CloudSpot s = { float3(cloudField(rel), swing), 0, saturate(max(pixel / 90 - 0.7, 2 * reach - 1)), smoothstep(12, 90, pixel) };
    // From beneath, the wind carries those along the axes of the noise, which join where the drift wraps.
    if (max(s.afar, s.high) > 0) s.far = oblique(onEarth(rel)) - (pixel > 0 ? 0 : float3(g.cloudDrift, 0));
    return s;
}

// The volume there, as noise that tiles over `period` metres, moved on by `shift` tiles.
float3 skyNoise(CloudSpot s, float period, float3 shift) {
    const float3 MEAN = float3(GRAIN, 0.5);
    float3 noise = s.afar < 1 ? noiseVolume.SampleLevel(s.near / period + shift, 0).xyz : 0;
    if (s.afar <= 0) return noise;
    noise = lerp(noise, noiseVolume.SampleLevel(s.far / period + shift, 0).xyz, s.afar);
    return MEAN + (noise - MEAN) * rsqrt(1 - 2 * s.afar * (1 - s.afar));
}

// Whole banks of cloud, tens to hundreds of kilometres wide, that show once a pixel is too wide for billows. Zero on average.
float banks(CloudSpot s, float pixel) {
    float shown = s.afar * smoothstep(60, 600, pixel), sum = 0;
    if (shown <= 0) return 0;
    float3 bend = 0;
    [unroll] for (int k = 2; k >= 0; k--) {
        float period = 131072 << (k + k / 2), kept = bandFade(period, pixel);
        if (kept <= 0) break;
        // The broad ones draw the fine ones out along their edges.
        float3 noise = noiseVolume.SampleLevel(s.far / period + 0.31 * k + 0.5 * bend, 0).xyz - GRAINS;
        sum += kept * noise.x;
        bend = noise;
    }
    return shown * sum;
}

// The cover of the low sheet with the gaps between such banks.
float bankedCover(float cloud, CloudSpot s, float pixel) { return saturate(cloud + 3 * cloud * (1 - 0.6 * cloud) * banks(s, pixel)); }

// The low sheet is a slab of cloud between two uneven faces, which hides what is behind it by SHEET_EXTINCTION per metre. Droplets only
// nudge most of the light that they meet. They take the rest by SHEET_WATER times the square of the depth of the slab, for a cloud holds
// more water the higher one climbs in it.
struct Sheet {
    float base, top; // Altitudes.
    float2 skin; // Metres over which it thickens behind its faces: slowly over its base, and at once under the still air on its top.
    float about; // The optical depth that lets the light through: that of the cloud some way around, for light spreads as far as a cloud is deep.
    float holds; // How much of the place it covers.
    float2 lacks; // How much it would have to rise for its top to come up to the place: in units of the spread of its noise, and in metres.
};
static const float SHEET_EXTINCTION = 0.015, SHEET_WATER = 1.6e-5, THICKEST = 1.7;

// Stratus is a few hundred metres deep. Rain comes from deeper sheets, and most from towers.
float sheetDepth(Conditions c) { return 700 + 1100 * saturate(1.25 * sqrt(c.rain)); }

// How far the noise may fall short of its mean before the sheet opens, and what each unit over that adds to its depth.
float2 sheetRise(float cloud) {
    float share = clamp(cloud, 0.01, 0.985), closed = 4.91 * (pow(share, 0.14) - pow(1 - share, 0.14));
    return float2(closed, smoothstep(0, 0.08, cloud) / (1 + max(closed, 0)));
}

// What the sheet has of that depth where noise of unit variance stands at `noise`, the square of what an even one has that lets as much
// light through, and how much of the place it covers. It leaves gaps where the noise is lower than in the share `cloud` of all places, and
// a closed sheet thin spots. Noise too fine to show, whose variance is `hidden`, still opens some of them and fills others.
float3 sheetShare(float cloud, float noise, float hidden) {
    float2 rise = sheetRise(cloud);
    float deep = noise + rise.x, covers = 1 / (1 + exp(-deep / (0.6 * sqrt(hidden) + 1e-3)));
    float whole = min(0.5 * (deep + sqrt(deep * deep + 0.64 * hidden)) * rise.y, THICKEST), least = smoothstep(0.96, 1, cloud);
    whole = sqrt(whole * whole + 0.05 * least * least);
    return float3(whole, whole * whole * (1 - 0.2 * hidden), lerp(covers, 1, least));
}

// Metres over its base that no sheet reaches.
float sheetLid(Conditions c) { return THICKEST * sheetDepth(c) + 200; }

// The optical depth of a sheet and of the thunderheads in it, on the whole.
static const float TOWER_COLUMN = 14;
float sheetColumn(Conditions c) {
    float most = sheetDepth(c);
    return SHEET_WATER * most * most * sheetShare(c.cloud, 0, 1).y + TOWER_COLUMN * c.tower;
}

// That of its broad rolls about a place, under whose thin parts pools of light lie. Too far off to show those it is the mean.
float sheetAbout(float2 xy, float altitude, Conditions c) {
    float pools = saturate(2 - length(xy) / 16000);
    return lerp(sheetColumn(c), pools > 0 ? curled(rollsAt(spotAt(xy, 0), altitude, 256, c), 256).about + TOWER_COLUMN * c.tower : 0, pools);
}

// The even optical depth that would let through as much light as this one does, if all of it lies in a share of the place.
float evenDepth(float depth, float holds) { return -log(1 - holds * (1 - exp(-depth / holds))); }

// A broken sheet gathers into denser heaps, which turn about a quarter of the light they hide.
float torn(float cloud) { return 1 - smoothstep(0.7, 0.96, cloud); }
static const float HEAP_DENSITY = 1.48, HEAP_SHADE = 0.26 * HEAP_DENSITY;

// The broad rolls of the low sheet, which is deepest where the first part of them is high.
float3 broadRolls(CloudSpot s) { return skyNoise(s, 32768, 0.37) - GRAINS; }

// What shapes the sheet at a place, but for the curls on its faces. It changes little within some hundred metres, so a ray that knows it at two
// places can look for the curls between them.
struct Rolls {
    float3 at; // In the noise, and the altitude.
    float3 fine;
    float wide, cloud, most;
};

// Seen from high above, a deck parts on every scale at once, from banks down to shreds, and the broad swirls draw the finer ones out. It strays as far
// from its mean as the broad rolls do.
float parted(CloudSpot s, float footprint) {
    float3 bend = 0;
    float sum = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        float period = 170000 / pow(2.6, k), kept = bandFade(period, footprint);
        if (kept <= 0) break;
        bend = noiseVolume.SampleLevel(s.far / period + 0.37 * k + 0.5 * bend, 0).xyz - GRAINS;
        sum += kept * (0.6 - 0.08 * k) * bend.x;
    }
    return sum;
}

Rolls rollsAt(CloudSpot s, float altitude, float footprint, Conditions c) {
    float3 broad = broadRolls(s);
    float wide = bandFade(32768, footprint) * broad.x;
    if (s.high > 0) wide = lerp(wide, parted(s, footprint), s.high) * rsqrt(1 - 2 * s.high * (1 - s.high));
    Rolls r = { float3(s.near.xy, altitude), skyNoise(s, 4096, float3(0.6 * broad.xy, 0.11)) - GRAINS, 7 * wide, c.cloud, sheetDepth(c) };
    return r;
}

Rolls between(Rolls a, Rolls b, float share) {
    float3 whole = lerp(float3(a.wide, a.cloud, a.most), float3(b.wide, b.cloud, b.most), share);
    Rolls r = { lerp(a.at, b.at, share), lerp(a.fine, b.fine, share), whole.x, whole.y, whole.z };
    return r;
}

Sheet curled(Rolls r, float footprint) {
    float2 shown = float2(bandFade(32768, footprint), bandFade(4096, footprint));
    float noise = r.wide + 3 * shown.y * r.fine.x, curl = 0, rent = torn(r.cloud);
    if (footprint < 64) {
        float3 p = r.at / 1024 + 0.3 * r.fine;
        curl = bandFade(1024, footprint) * (noiseVolume.SampleLevel(p, 0).x - GRAIN.x);
        if (footprint < 16) curl += 0.4 * bandFade(256, footprint) * (noiseVolume.SampleLevel(4 * p + curl, 0).y - GRAIN.y);
        noise += lerp(0.95, 2.2, rent) * curl;
    }
    float2 told = shown * shown * float2(0.9, 0.1), rise = sheetRise(r.cloud);
    float3 share = sheetShare(r.cloud, noise, saturate(1 - told.x - told.y));
    float deep = r.most * share.x;
    Sheet sheet;
    // Half of the finer rolls still tell in it.
    sheet.about = SHEET_WATER * r.most * r.most * sheetShare(r.cloud, r.wide + 1.94 * shown.y * r.fine.x + 0.52 * curl, saturate(1 - told.x - 0.25 * told.y)).y;
    sheet.holds = clamp(share.z, 0.01, 0.999);
    // Where it is thick it hangs low.
    sheet.base = cloudBase() + clamp(140 - 90 * noise, 0, 320) + 60 * curl;
    sheet.lacks = max((r.at.z - sheet.base) / max(r.most * rise.y, 1) - noise - rise.x, 0) * float2(1, r.most * rise.y);
    deep += saturate(deep / 300) * (260 * shown.y * r.fine.y + 200 * curl);
    // The skins of a thin one are alike, or they would cross.
    sheet.skin = lerp(float2(90, 40), float2(115, 85), rent);
    sheet.skin.y = max(sheet.skin.y, sheet.skin.x - 2 * deep);
    sheet.top = sheet.base + deep + 0.5 * (sheet.skin.x - sheet.skin.y);
    return sheet;
}

// Its optical depth, that from below up to an altitude, and its mean extinction between two.
float sheetWhole(Sheet s) { return SHEET_EXTINCTION * (s.top - s.base - 0.5 * (s.skin.x - s.skin.y)); }
float sheetBelow(Sheet s, float z) {
    return SHEET_EXTINCTION * (s.skin.x * fogIntegral((z - s.base) / s.skin.x) - s.skin.y * fogIntegral((z - s.top) / s.skin.y));
}
float sheetBetween(Sheet s, float from, float to) {
    return SHEET_EXTINCTION * (meanFogDensity((from - s.base) / s.skin.x, (to - s.base) / s.skin.x) - meanFogDensity((from - s.top) / s.skin.y, (to - s.top) / s.skin.y));
}

// Thunderheads stand kilometres apart, from 0 between them to 1 in their cores. They narrow as they climb and spread out under the
// tropopause. How far inside of one a place lies, if above zero, and the same for one that no tropopause ends.
static const float TOWER_DEPTH = 7500, TOWER_EXTINCTION = 0.02;
float2 towerDepth(CloudSpot s, float altitude, float height, float footprint, float share) {
    float2 bend = skyNoise(s, 16384, float3(0, 0, 0.21)).xy - GRAIN;
    // The wind aloft leans it over.
    float2 lean = height * height * 3200 * cmul(g.cloudAxes.zw, g.gustWay);
    float stand = skyNoise(s, CLOUD_PERIOD, float3(0.05 * bend - lean / CLOUD_PERIOD, 0.87)).z;
    // From high above one sees them crowd together in clusters, with none between, and their domes in place of single anvils.
    if (s.high > 0) stand += s.high * (0.8 * (noiseVolume.SampleLevel(s.far / 190000 + 0.13, 0).z - 0.5) + 0.7 * (noiseVolume.SampleLevel(s.far / 71000 + 0.57, 0).z - 0.5) - 0.3 * (stand - 0.5));
    float core = smoothstep(0.34, 0.86, stand);
    float ends = 1.3 * smoothstep(0.90, 1, height), least = 0.30 + 0.34 * height - lerp(0.42, 0.08, s.high) * smoothstep(0.66, 0.90, height);
    // The fewer there are the thinner they stand, down to none.
    float depth = core - least - 0.5 * (1 - share) - 0.8 * smoothstep(0.3, 0, share);
    // Farther out than its billows reach.
    if (depth < -0.35) return float2(depth - ends, depth);
    float swell = skyNoise(s, 16384, float3(-lean / 16384, 1.3 * height)).y - GRAIN.y;
    // Billows are round: a steep swing of the height at which they are read, or a slant to it, would draw them out into strokes.
    s.near.z = 0.2 * s.near.z + altitude;
    if (s.afar > 0) s.far += altitude * oblique(toEarth(AXIS_Z));
    float3 billow = skyNoise(s, 4096, 0);
    if (footprint < 600) billow = lerp(billow, noiseVolume.SampleLevel(s.near / 1024 + 0.3 * billow, 0).xyz, 0.36 * (1 - s.afar));
    depth += 0.46 * swell + 0.34 * (billow.y - GRAIN.y) * smoothstep(1, 0.8, height);
    return float2(depth - ends, depth);
}

// What a ray meets of the low clouds between two altitudes: the sheet as its mean, and thunderheads as they are at the one asked for.
struct Met {
    float extinction; // The mean, per metre.
    float shade; // The same for light.
    float stands; // How much of it is a thunderhead's.
    float clear; // Metres that a ray can go on before it is likely to meet a thunderhead, whichever way it runs.
    Rolls rolls;
    Sheet sheet;
};

Met meet(CloudSpot s, float altitude, float from, float to, float footprint, Conditions conditions) {
    Met met = (Met)0;
    met.clear = FAR;
    met.sheet.base = cloudBase();
    float above = altitude - cloudBase();
    if (max(from, to) <= cloudBase()) return met;
    met.sheet.lacks = float2(1e3, 1e6);
    if (conditions.cloud <= 0 || above >= g.cloudDeep) return met;
    // Where thunderheads are too small to tell apart the sheet stands for them.
    conditions.tower *= smoothstep(3000, 1000, footprint);
    float foot = 0;
    if (conditions.tower > 0 && above > 0) {
        float height = above / (sheetDepth(conditions) + TOWER_DEPTH), spreads = smoothstep(0.66, 0.90, height);
        float2 depth = towerDepth(s, altitude, height, footprint, conditions.tower);
        // The nearer one stands the finer the billows that may reach out.
        float off = max(-depth.y, 0);
        met.clear = off * (700 + 2200 * off);
        // Where it spreads out it thins to a veil of ice.
        met.stands = pow(smoothstep(0, 0.10 + saturate(footprint / 4000) * 0.2 + 0.4 * max(spreads, 0.6 * s.high), depth.x), 1 + 2 * spreads) * smoothstep(0, 300, above);
        // Between those that do not rain yet the sky shows. The sheet closes under each.
        foot = conditions.tower * smoothstep(-0.2, 0.05, depth.y);
        conditions.cloud = lerp(conditions.cloud * lerp(1, 0.4, conditions.tower * saturate(1 - 8 * conditions.rain)), 1, foot);
    }
    met.sheet.top = cloudBase() + sheetLid(conditions);
    met.sheet.lacks.y = altitude - met.sheet.top;
    if (met.stands <= 0 && min(from, to) >= met.sheet.top) return met;
    met.rolls = rollsAt(s, altitude, footprint, conditions);
    met.sheet = curled(met.rolls, s.afar < 1 ? footprint : max(footprint, 64));
    float slab = sheetBetween(met.sheet, from, to), heap = HEAP_SHADE * torn(conditions.cloud);
    met.sheet.about = max(met.sheet.about, heap * sheetWhole(met.sheet)) + TOWER_COLUMN * foot;
    met.extinction = lerp(slab, TOWER_EXTINCTION, met.stands);
    met.shade = lerp(slab * max(SHEET_WATER / SHEET_EXTINCTION * (met.sheet.top - met.sheet.base), heap), TOWER_EXTINCTION, met.stands);
    return met;
}

// What shows single clouds and tiles, the simulated cumulus and the cirrus, is parted into tracts about as wide as a tile, between winding lanes
// of clear air. Each shows another part of it, half of them its mirror image. They stay over the land, and clouds that drift into a lane
// dissolve.
struct Tract {
    float2 shift;
    float mirror;
    float inside; // Metres to the nearest lane.
    float dry; // Broad noise.
};

Tract tractAt(float2 rel, float period, float slice) {
    float2 place = onSheet(rel);
    float3 bend = noiseVolume.SampleLevel(float3(place / 131072, slice), 0).xyz;
    float2 q = place / period + 39000 / period * (bend.xy - GRAIN), cell = floor(q), rim = min(q - cell, 1 - q + cell);
    uint seed = cellHash(int2(cell));
    Tract t = { period * unpackSeed(seed).xy, (seed >> 31) != 0 ? -1 : 1, period * min(rim.x, rim.y), bend.z };
    return t;
}

// A way over a tile, and a place on it, as a tract shows them.
float2 wayIn(Tract t, float2 way) { return float2(way.x, t.mirror * way.y); }
float2 placeIn(Tract t, float2 field) { return wayIn(t, field) + t.shift; }

// The sheets of fair weather fade out towards the horizon, between these elevations. Cumuli stand upright and show farther off.
static const float2 FAIR_HORIZON = float2(0.03, 0.09);
static const float CUMULI_FAR = 120000; // Metres, past which haze hides them.

// A simulated field of cumulus that tiles: vapour above saturation, and the open sky each point sees.
[[vk::binding(BIND_CUMULUS, 0)]] Sampler3D<float2> cumulus;
static const float FAIR_PERIOD = CLOUD_PERIOD / 2;
static const float FAIR_BASE = 460;
static const float FAIR_DEPTH = 0.62 * FAIR_PERIOD / LAYOUT_CUMULUS_SIDE * LAYOUT_CUMULUS_LAYERS; // Flatter than over the tropical sea.
static const float FAIR_EXTINCTION = 0.027;
static const float3 FAIR_SCALE = 1 / float3(FAIR_PERIOD, FAIR_PERIOD, FAIR_DEPTH);

// Dryness, metres from the clear lane and vertical compression. Strong convection grows turrets above a shallow layer of scattered clouds.
float3 fairDryness(Tract t, float share) {
    float dry = smoothstep(0.39, 0.78, t.dry);
    float top = lerp(2.56, 1, smoothstep(0.20, 0.95, share)) * (1 + 0.27 * dry);
    return float3(0.59 * dry - 0.23 + 0.68 * (0.5 - share), t.inside, top);
}

// Wind is stronger aloft and leans them over: metres that they stray over the ground of a tract for each that they climb.
float2 fairLean(Tract t) { return wayIn(t, cloudWay(g.wind * min(0.045, 0.5 / max(length(g.wind), 0.01)))); }

// The place in the volume of one in the field of a tract, `rise` metres over their base.
float3 fairPlace(float2 field, float rise, float2 lean) { return float3(field - lean * rise, rise) * FAIR_SCALE; }

// Cloud water where above zero, and the open sky there. The dry air of the lanes reaches the farther the higher the clouds climb, so that they
// narrow towards their tops.
float fairWater(float3 p, float3 dry, out float open) {
    p.z *= dry.z;
    open = 1;
    if (p.z >= 1) return -1;
    float2 cell = cumulus.SampleLevel(p, 0);
    open = cell.y;
    // Moist air gathers beneath the updrafts and spreads along the base.
    float dew = (1 - open) * (1 - smoothstep(0.10, 0.36, p.z));
    float dryAir = dry.x + 0.40 * smoothstep(0.41, 0.80, p.z) - 0.40 * dew;
    return 2 * cell.x - 1 - dryAir * saturate(14 * p.z) - 1.2 * smoothstep(lerp(900, 2400, p.z), 0, dry.y);
}

// Its density in 0..1. Below the cells of the simulation, mixing with the dry air frays the edge.
static const float FRAY = 0.27; // The most that mixing adds or takes.
float fairDensity<let fine : bool>(float3 p, float3 dry, out float open, float near = 0) {
    open = 0;
    if (p.z <= 0 || p.z >= 1) return 0;
    float wet = fairWater(p, dry, open);
    if (wet < -FRAY) return 0;
    if (fine && wet < 0.40 + FRAY) {
        float3 q = p * float3(1, 1, FAIR_DEPTH / FAIR_PERIOD) * 27;
        float3 lobe = noiseVolume.SampleLevel(q, 0).xyz;
        float3 curl = noiseVolume.SampleLevel(q * 5 + 0.4 * lobe, 0).xyz;
        // Billows bulge between narrow creases above a base that lies flat.
        float ragged = saturate(0.15 + 7 * p.z);
        wet += ragged * (0.20 * (abs(2 * lobe.y - 1) - 0.40) + 0.13 * (abs(2 * curl.x - 1) - 0.40));
        // An eye beside a cloud tells curls of a few metres.
        if (near > 0) wet += ragged * near * 0.12 * (abs(2 * noiseVolume.SampleLevel(oblique(q * 24) + 0.5 * curl, 0).x - 1) - 0.40);
    }
    return smoothstep(0, 0.9, wet);
}

// What the clouds take from the sun is drawn as a map of the columns that sun rays follow through them: their optical depths from the base up,
// and from 750, 1500 and 2500 m above it. Its texels grow with the distance from the place under the eye as the pixels of a view do.
float2 sunSlope() { return g.sun.xy / max(g.sun.z, LOW_SUN); }

// Metres at which they are four times as wide as in the middle, and the share of the way to its rim up to which the map serves.
float shadeWide() { return clamp(g.eye.z - g.landLevel, 4000, 60000); }
static const float SHADE_ENDS = 0.875;

struct Column {
    bool read; // Whether anything asks for it.
    float2 at; // Where it starts from the base.
    float wide; // Metres to a texel there.
    float seen; // As wide as a pixel of the clouds there, for an eye over them.
};

// The map holds optical depths so that its filter mixes them about as it would the beams that they let through, or the rim of a gap would show
// its texels.
float4 beamOf(float4 depth) { return 1 / ((1 + depth) * (1 + depth)); }
float4 depthOf(float4 beam) { return rsqrt(max(beam, 1e-6)) - 1; }

Column columnOf(float4 position, float side) {
    float2 q = 2 * position.xy / side - 1;
    float left = max(1 - length(q), 0.02), wide = shadeWide(), above = g.eye.z - cloudBase();
    float2 off = q * (wide / left);
    Column c = { left > 0.98 - SHADE_ENDS, sunSlope() * cloudRise() + off, 2 * wide / (side * left * left), above > 0 ? 2 * g.pixelAngle * length(float3(off, above)) : 0 };
    return c;
}

static const float4 SHADE_LEVELS = float4(0, 750, 1500, 2500);

// The sheets' part of it, which is broad.
[[vk::binding(BIND_SHEET_SHADOW, 0)]] Sampler2D<float4> sheetShadowMap;
[shader("fragment")]
float4 sheetShadowFragment(float4 position : SV_Position) : SV_Target {
    Column c = columnOf(position, LAYOUT_SHEET_SHADOW_SIDE);
    if (!c.read) return 1;
    float sunHeight = max(g.sun.z, LOW_SUN);
    float2 slope = sunSlope();
    float4 optical = 0;
    if (g.weatherOn > 0) {
        float stride = g.cloudDeep / 14;
        float clear = clearWeather(c.at, slope).x;
        [loop] for (int k = int(min(14, clear / stride)); k < 14; k++) {
            float h = (k + 0.5) * stride;
            float2 rel = c.at + slope * h;
            CloudSpot spot = spotAt(rel, c.seen);
            Conditions conditions = weatherAt(rel);
            conditions.cloud = bankedCover(conditions.cloud, spot, c.seen);
            float z = cloudBase() + h;
            float tau = meet(spot, z, z - 0.5 * stride, z + 0.5 * stride, 3.4 * c.wide, conditions).shade * (stride / sunHeight);
            optical += tau * saturate((h - SHADE_LEVELS) / stride + 0.5);
        }
    }
    float low = smoothstep(FAIR_HORIZON.x, FAIR_HORIZON.y, g.sun.z);
    if (low <= 0) return beamOf(optical);
    // Intersect each sheet at the same height and weather coordinates as the view.
    float2 aloft = c.at + slope * (MIDDLE - cloudRise()), ice = c.at + slope * (CIRRUS - cloudBase());
    return beamOf(optical + low * (0.8 * middleDepth(spotAt(aloft, c.seen), fairAt(aloft).middle, max(c.seen, 60)) + 0.6 * iceSheet(fairAt(ice).high)));
}

// All of it.
[shader("fragment")]
float4 cloudShadowFragment(float4 position : SV_Position) : SV_Target {
    Column c = columnOf(position, LAYOUT_CLOUD_SHADOW_SIDE);
    if (!c.read) return 1;
    float4 beam = sheetShadowMap.SampleLevel(position.xy / LAYOUT_CLOUD_SHADOW_SIDE, 0);
    float2 slope = sunSlope(), start = c.at + slope * FAIR_BASE;
    float share = fairAt(start).cumulus;
    // They end where single clouds run together in the view.
    float fair = 0.82 * smoothstep(FAIR_HORIZON.x, FAIR_HORIZON.y, g.sun.z) * smoothstep(0, 0.12, share) * smoothstep(250, 80, c.seen);
    if (fair <= 0) return beam;
    Tract tract = tractAt(start + 400 * slope, FAIR_PERIOD, 0.62);
    float2 field = placeIn(tract, cloudField(start)), way = wayIn(tract, cloudWay(slope)), lean = fairLean(tract);
    float3 dry = fairDryness(tract, share);
    float open;
    float3 column = 0;
    float2 dir = float2(1, 0);
    // A slanting ray goes on for kilometres: steps wider than a turret would throw its shadow as a row of spots. They lie strewn over the
    // texel, for the mean of what a wide one covers.
    int steps = int(clamp(24 * length(slope), 8, 160));
    [loop] for (int j = 0; j < steps; j++) {
        float rise = (j + 0.5) / steps * FAIR_DEPTH;
        float3 p = fairPlace(field + way * rise + 0.5 * c.wide * vogel(dir, 3 * j & 7, 8), rise, lean);
        column += fairDensity<false>(p, dry, open) * saturate((rise + FAIR_BASE - SHADE_LEVELS.xyz) * (steps / FAIR_DEPTH) + 0.5);
    }
    float3 through = exp(-column * (0.4 * FAIR_EXTINCTION * FAIR_DEPTH / (steps * max(g.sun.z, LOW_SUN))));
    float4 optical = depthOf(beam);
    optical.xyz -= log(lerp(1, through, fair));
    return beamOf(optical);
}

// At eight optical depths only 0.034% of the beam remains.
static const float OPAQUE_CLOUD = 8;

// The optical depth of the clouds between a place and the sun: past the reach of the map the mean of the sheet.
float cloudDepth(float2 rel, float altitude, float ends = SHADE_ENDS) {
    float h = altitude - cloudBase() - hangs(rel);
    if (sunAt(rel).z <= 0 || h >= g.cloudDeep) return 0;
    float2 off = rel - sunSlope() * (h + cloudRise());
    float out = length(off) / (shadeWide() + length(off)), fade = smoothstep(0.8 * ends, ends, out);
    float depth = 0;
    if (fade < 1) {
        float4 tau = depthOf(cloudShadowMap.SampleLevel(0.5 + 0.5 * off / (shadeWide() + length(off)), 0));
        depth = tau.x + dot(saturate((h - SHADE_LEVELS.xyz) / (SHADE_LEVELS.yzw - SHADE_LEVELS.xyz)), tau.yzw - tau.xyz);
        if (h > SHADE_LEVELS.w) depth *= (g.cloudDeep - h) / (g.cloudDeep - SHADE_LEVELS.w);
    }
    if (fade > 0 && g.weatherOn > 0) {
        Conditions c = weatherAt(rel);
        float pixel = g.eye.z > cloudBase() ? 2 * g.pixelAngle * length(float3(rel, altitude - g.eye.z)) : 0;
        if (pixel > 0) {
            CloudSpot spot = spotAt(rel, pixel);
            c.cloud = bankedCover(c.cloud, spot, pixel);
        }
        float mean = sheetColumn(c) * saturate(1 - h / sheetDepth(c)) / max(g.sun.z, LOW_SUN);
        return lerp(depth, evenDepth(mean, clamp(c.cloud, 0.01, 0.9999)), fade);
    }
    return depth * (1 - fade);
}

// Entry and exit distances through a layer of clouds, seen from under it, within it or over it. A ray that sinks through its base without
// coming to the sea rises into it again farther off.
float2 layerSpan(float altitude, float mu, float low, float high) {
    bool ends = mu < horizonCosine(max(0, altitude));
    if (altitude < low && ends) return -1;
    float base = reachAltitude(altitude, mu, low), top = reachAltitude(altitude, mu, high);
    if (altitude < low) return float2(base, top);
    if (altitude < high) return float2(0, ends ? base : top);
    return float2(top, top < 0 ? -1 : ends ? base : 2 * lowestPoint(altitude, mu) - top);
}

// Clouds hang at another altitude over each land. A steep ray meets them about where it would meet those here, but a level one may come to
// others first. Metres to where it comes to the face that lies `height` over their base, looked for from place to place, or -1.
float faceAhead(float altitude, float3 dir, float height, float far) {
    float before = 0, off = altitude - cloudBase() - height;
    for (int k = 1; k <= 10 && before < far; k++) {
        float dist = min(2 * CLOUD_RANGE * exp2(0.75 * (k - 8)), far);
        float now = rayAltitude(altitude, dist, dir.z) - cloudBase() - height - hangs(placeAlong(dir, altitude, dist).xy);
        if (now * off <= 0) return lerp(before, dist, off / (off - now));
        before = dist;
        off = now;
    }
    return -1;
}
static const float STEEP = 0.05;

// Where a ray meets the low clouds and where it leaves them.
float2 cloudSpan(float altitude, float3 dir, float far) {
    float above = altitude - cloudBase(), lift = 0;
    if (above <= 0 ? dir.z < STEEP : above > g.cloudDeep && dir.z > 0) {
        float first = faceAhead(altitude, dir, above > 0 ? g.cloudDeep : 0, far), last = first + CLOUD_RANGE;
        if (first >= 0 && above <= 0) last = min(last, reachAltitude(altitude, dir.z, cloudBase() + hangs(placeAlong(dir, altitude, first).xy) + g.cloudDeep));
        return first < 0 ? -1 : float2(first, last);
    }
    float2 span = -1;
    for (int k = 0; k < 3; k++) {
        span = layerSpan(altitude, dir.z, cloudBase() + lift, cloudBase() + lift + g.cloudDeep);
        if (span.x < 0) return span;
        lift = hangs(placeAlong(dir, altitude, span.x).xy);
    }
    float low = hangs(placeAlong(dir, altitude, min(span.y, far)).xy);
    return float2(span.x, max(span.y, layerSpan(altitude, dir.z, cloudBase() + low, cloudBase() + low + g.cloudDeep).y));
}

float hgPhase(float cosine, float asymmetry) {
    float denominator = 1 + asymmetry * asymmetry - 2 * asymmetry * cosine;
    return (1 - asymmetry * asymmetry) / (4 * PI * pow(denominator, 1.5));
}

float cloudSunDepth(CloudSpot s, float altitude, float footprint, Conditions conditions, float3 sun) {
    // The steps widen into the bank. All of them count: a sum that stopped once it was dark would leave a rim about each place where it did.
    float end = (cloudBase() + g.cloudDeep - altitude) / max(sun.z, 1e-3);
    float opticalDepth = 0, start = 0, stride = 100;
    float3 sunward = max(s.afar, s.high) > 0 ? oblique(toEarth(g.sun)) : 0;
    [loop] for (int k = 0; k < 4 && start < end; k++) {
        float span = min(stride, end - start), dist = start + 0.5 * span;
        CloudSpot spot = { s.near + float3(cloudWay(sun.xy * dist), 0), s.far + sunward * dist, s.afar, s.high };
        opticalDepth += span * meet(spot, altitude + sun.z * dist, altitude + sun.z * start, altitude + sun.z * (start + span), max(footprint, 0.25 * span), conditions).shade;
        start += stride;
        stride *= 2.6;
    }
    return opticalDepth;
}

// The shares of the light of the sun and of the sky that cross a slab of droplets, by its optical depth and how high the sun stands. This
// and what follows are the two-stream solution with Eddington's boundaries. Photons traced through such slabs agree within a tenth.
float sunThrough(float rise, float depth) { return (0.667 + rise + (0.667 - rise) * exp(-depth / max(rise, 0.02))) / (1.333 + 0.54 * depth); }
float skyThrough(float depth) { return 1 / (1 + 0.405 * depth); }

// Light that has been scattered often, on its way in through one face of a slab, per steradian, where so much lies between a place and the other
// face and the ray leaves that one so steeply.
float inwards(float behind, float climb) { return (1 + 0.81 * behind + 0.69 * climb) / (2 * PI); }

// Light that the droplets in a slab send towards the eye, per steradian: from the sun, from the sky and from the ground, by the optical
// depths towards the sun, up, down and of the slab about, how high the sun stands, the cosine from it to the ray and how steeply the ray
// climbs.
float3 scatteredOften(float sunward, float up, float down, float about, float rise, float cosSun, float climb) {
    // The sun's light has yet to spread near the face that it meets, and a thin cloud never spreads it.
    float high = saturate(rise), spread = (1 - 1.5 * high / (1 + 1.5 * high) * exp(-sunward)) * (1 - exp(-1.24 * (up + down)));
    float glow = hgPhase(cosSun, 0.46) * exp(-0.8 * sunward) * saturate(1 + 20 * rise);
    return float3(high * sunThrough(high, about) * inwards(down, climb) * spread + glow, skyThrough(about) * float2(inwards(down, climb), inwards(up, -climb)));
}

// How much of the sun's light the banks of a field of heaps send on, by how high it stands.
float heapSun(float rise) { return 0.40 + 0.60 * saturate(rise); }

// The first two of these from the face of a heap of clouds that is `about` as deep, at `bare` behind it. The heap is a slab across the way of the
// sun, whose flanks shine as its top does, but for what stands in the shade of others and in creases, where the light spreads on. As much of the
// sky lights a face as it looks up.
float2 heapOften(float sunward, float bare, float about, float rise, float cosSun, float climb) {
    float whole = max(about, sunward), direct = exp(-0.33 * sunward), lit = saturate(1 + 14 * rise);
    float sun = sunThrough(1, whole) * inwards(whole - sunward, cosSun) * (1 - exp(-1.24 * whole)) * (0.35 + 0.35 * direct) + hgPhase(cosSun, 0.46) * direct;
    return float2(lit * sun * lerp(0.17, 0.80, smoothstep(0.0, 0.32, rise)), (0.54 - 0.33 * climb) * skyThrough(whole) * inwards(whole - min(bare, whole), 0));
}

// The low clouds along a ray, and their distances weighted by what each hides.
float4 marchStorm(float3 dir, float eye, float2 span, float offset, float cone, out float reach) {
    reach = 0;
    if (span.y <= span.x || span.x < 0) return 0;
    float2 entry = placeAlong(dir, eye, span.x).xy;
    float3 run = upright(dir, entry);
    float start = span.x + clearWeather(entry, run.xy).x;
    if (start >= span.y) return 0;
    float cosSun = dot(dir, g.sun);
    float2 door = placeAlong(dir, eye, start).xy;
    float3 sun = sunAt(door);
    Light light = daylight(cloudBase() + 800, sun.z);
    // What reaches the ground beneath, and comes back up from it.
    float3 ground = 0.12 * underSheet(light, sheetColumn(weatherAt(door)));
    // The first and last light crosses the cloud almost level. Warm edges still catch it after the land goes into shadow.
    float dusk = smoothstep(0.16, 0.0, sun.z);
    float3 beam = light.sun * lerp(1, float3(1.22, 0.80, 0.71), dusk);
    // From above, a pixel spans this much of a whole bank for each metre of its distance. From beneath, the face of a closed sheet is too dim and
    // even to show its curls.
    bool over = eye > cloudBase();
    float under = saturate(1 - (eye - cloudBase()) / 300);
    float wide = over ? cone * rsqrt(max(abs(run.z), 0.05)) : 0;
    // As far as the weather lasts, half a texel of its map.
    float lasts = 0.5 * g.weatherSide / LAYOUT_WEATHER_MAP;
    const int steps = 112;
    float through = 1, shaded = 0, shadier = 0, asked = FAR, thin = 0, before = start;
    float3 radiance = 0;
    Rolls last = {}; // At `before`, the last place outside the clouds.
    int deep = 0; // Steps since the ray came into a cloud.
    [loop] for (int i = 0; i < steps && through > 0.01 && start < span.y; i++) {
        // Outside, steps as long as the rolls that show at their distance, or as a steep ray takes through some of the sheet. Behind the face of a
        // cloud as short as it takes to follow the light into it. The last of them lead on to the end of the ray.
        float sinks = -((PLANET + eye) * dir.z + start) / PLANET, falls = max(sinks, 1e-3);
        float fine = max(min(16 + 0.025 * start, 250 / max(abs(sinks), 1e-3)), cone * start);
        float even = (220 + start) * (pow((220 + span.y) / (220 + start), 1.0 / (steps - i)) - 1);
        float dt = max(deep > 0 ? clamp(thin * exp2(0.6 * deep), cone * start, fine) : fine, even * smoothstep(0.5, 1, float(i) / steps));
        dt = min(dt, span.y - start);
        float t = start + (deep > 0 || i == 0 ? offset : 1) * dt, end = deep > 0 ? start + dt : t;
        // All altitudes from here on are as if the clouds hung where they do over the eye.
        float3 at = placeAlong(dir, eye, t);
        float lift = hangs(at.xy), altitude = g.eye.z + at.z - lift;
        float2 heights = float2(rayAltitude(eye, start, dir.z), rayAltitude(eye, end, dir.z)) - lift;
        Conditions weather = weatherAt(at.xy), conditions = weather;
        CloudSpot spot = spotAt(at.xy, wide * t);
        conditions.cloud = bankedCover(conditions.cloud, spot, wide * t);
        float rent = torn(conditions.cloud), footprint = max(cone * t, lerp(0.05 * fine, 0.004 * (220 + t), under * (1 - rent)));
        Met met = meet(spot, altitude, heights.x, heights.y, footprint, conditions);
        bool heaped = met.stands > 0 || rent > 0;
        if (deep == 0) {
            float found = met.extinction > 0 ? t : FAR, outside = start, z = heights.x;
            if (rent > 0 && last.most > 0 && met.rolls.most > 0) {
                // The curls that tear a broken sheet are finer than a step.
                [loop] for (int k = 1; k < 4; k++) {
                    float middle = lerp(start, t, 0.25 * k);
                    Rolls rolls = between(last, met.rolls, (middle - before) / (t - before));
                    if (sheetBetween(curled(rolls, footprint), z, rolls.at.z) > 0) {
                        found = middle;
                        break;
                    }
                    outside = middle;
                    z = rolls.at.z;
                }
            }
            if (found < FAR) {
                // Close in on the face, or steps that overshoot it show as grain and lose its sunlit skin.
                [loop] for (int k = 0; k < 4 && found - outside > max(4, 0.06 * fine); k++) {
                    float middle = 0.5 * (outside + found);
                    float3 q = placeAlong(dir, eye, middle);
                    float reached = g.eye.z + q.z - lift;
                    if (meet(spotAt(q.xy, wide * middle), reached, z, reached, footprint, conditions).extinction > 0) found = middle;
                    else outside = middle;
                }
                start = outside;
                deep = 1;
                thin = 0.5 / (SHEET_EXTINCTION * lerp(1, HEAP_DENSITY, rent));
                continue;
            }
        } else {
            start = end;
            deep++;
        }
        if (met.extinction <= 0) {
            // On to where the next cloud may be, down to the lid of them all at once, and past lands without any. The faces of the sheet climb the
            // steeper the finer the noise that shapes them, which reaches the less far.
            float clear = clearWeather(at.xy, run.xy).x;
            if (weather.cloud > 0) {
                float2 lacks = met.sheet.lacks;
                float sheet = max((met.sheet.base - altitude) / (0.3 + abs(sinks)), min(lacks.x * (30 + 90 * lacks.x), 0.8 * lacks.y / falls));
                float lid = cloudBase() + sheetLid(weather) + (weather.tower > 0 ? TOWER_DEPTH : 0);
                clear = min(max(min(met.clear, sheet), (altitude - lid) / falls), lasts);
            }
            start = max(start, t + max(clear, 0));
            last = met.rolls;
            before = t;
            asked = FAR;
            deep = 0;
            continue;
        }

        // The thunderhead's share of what hides the light, and how deep in the step lies what shows of it all, with what lies over and under that.
        float stands = min(met.stands * TOWER_EXTINCTION / met.extinction, 1), holds = max(lerp(met.sheet.holds, 1, stands), 0.01);
        float depth = met.extinction * dt * lerp(1, HEAP_DENSITY, rent) / holds, held = 1 - exp(-depth), opacity = holds * held;
        float inner = depth > 0.01 ? 1 / depth - (1 - held) / held : 0.5;
        float down = lerp(sheetBelow(met.sheet, heights.x), sheetBelow(met.sheet, heights.y), inner);
        float about = met.sheet.about / holds, up = min((sheetWhole(met.sheet) - down) / holds, about);
        down = min(down / holds, about);
        // From under it a closed sheet is as deep towards the sun as over the eye. From over it each billow shades the next, as heaps do.
        float sunward = up / max(sun.z, 0.05 + 0.35 * max(rent, stands));
        if ((over || heaped) && sun.z > horizonCosine(max(1, cloudBase() + 800))) {
            // Each place so shaded speaks for those behind it, down to where they show half as well.
            if (through < 0.5 * asked) {
                shaded = cloudSunDepth(spot, altitude, footprint, conditions, sun);
                shadier = shaded - sunward;
                asked = through;
            }
            sunward = lerp(max(sunward + shadier, 0), shaded, stands);
        }
        if (stands > 0) {
            // Most thunderheads end far below the highest.
            float above = max(altitude - cloudBase(), 0);
            down = lerp(down, 0.5 * TOWER_EXTINCTION * above, stands);
            up = lerp(up, min(0.5 * TOWER_EXTINCTION * max(sheetDepth(conditions) + TOWER_DEPTH - above, 0), sunward), stands);
            about = lerp(about, up + down, stands);
        }
        float3 often = scatteredOften(sunward, up, down, about, sun.z, cosSun, run.z);
        if (heaped) {
            // Beneath a closed sheet no flank sees the sky.
            float2 face = heapOften(sunward, -log(through), about, sun.z, cosSun, run.z);
            often.xy = lerp(often.xy, float2(face.x, lerp(face.y, often.y, under * weather.cloud)), max(stands, rent));
        }
        float weight = through * opacity;
        radiance += weight * (beam * often.x + light.sky * often.y + ground * often.z + flashAt(at.xy) * conditions.tower * LIGHTNING);
        reach += weight * t;
        through *= 1 - opacity;
    }
    // The sky behind can be so much brighter than the cloud that a trace of it would show.
    float whole = through <= 0.01 ? 1 / (1 - through) : 1;
    reach *= whole;
    return whole * float4(radiance, 1 - through);
}

// Damp air that the wind drives over a mountain condenses before it comes to the base of the low clouds, as far beneath that as LIFT_DEEP. It hangs
// about the ground and the air that climbs before it or trails off behind, and thins by a factor of e in LIFT_THICK metres over those. Only scud
// hangs lower than RAG_DEEP. Both fade out towards RAG_REACH.
static const float LIFT_DEEP = 350, LIFT_THICK = 100, TRAILS = 320, RAG_DEEP = 380, RAG_TOP = 1500;
float ragFloor(float base) { return g.scud > 0 ? 0 : base - RAG_DEEP; }

// Moist air lies in tracts a kilometre wide, which drift with half the wind and whose tops that leans over: by how much more of it than the mean.
// Where they and the lumps of these clouds lie is free, and was matched with a photograph of the Faroes.
float dampTract(float3 p) {
    float3 q = float3(p.xy - 0.5 * g.cloudDrift - 0.6 * p.z * windward(), 0.6 * p.z);
    return noiseVolume.SampleLevel(q / 4096 + float3(0.899, 0.288, 0.397), 0).z - GRAINS.z;
}
// How surely land that rises so many metres towards them lifts the air enough.
float liftedBy(float rise) { return smoothstep(80, 360, rise); }

// The base of the low clouds, moisture, sheet cover and scud.
float4 airOver(float2 xy) {
    float sheet = smoothstep(0, 0.5, weatherAt(xy).cloud);
    return float4(cloudBase() + hangs(xy), sheet < 1 ? max(sheet, smoothstep(0.1, 0.6, fairAt(xy).cumulus)) : 1, sheet, weatherTexel(xy, 3).z);
}

// Its extinction per metre at a place, by the relief there and by the air about, and how many metres around that hold none. It reads no more of
// the noise than it takes to tell.
float clinging(float3 at, float4 about, float3 air, float footprint, out float clear) {
    const float HULL = 2.3 * LIFT_THICK;
    float altitude = g.eye.z + at.z, under = air.x - altitude;
    clear = max((altitude - about.y - LAYOUT_CLIMBS * TRAILS - HULL) / LAYOUT_CLIMBS, under - RAG_DEEP);
    if (clear > 0) return 0;
    float before = reliefAbout(sheetOf(at.xy - TRAILS * windward())).y, lifted = max(about.y, before - 0.25 * TRAILS);
    // Low hills lift it too little.
    float over = max(altitude - lifted, 0), rise = lifted - about.x + LAYOUT_FOG_DEEP;
    clear = max(over - HULL, 110 - rise) / LAYOUT_CLIMBS;
    if (clear > 0) return 0;
    float climbs = saturate((about.y - before) / (LAYOUT_CLIMBS * TRAILS)), heaped = 1 - air.z;
    float left = air.y * liftedBy(rise) * exp(-over / LIFT_THICK), whole = saturate(4 * left);
    // Metres by which it is past condensing, at the most: fewer beneath the base, and fewer over it, where a sheet goes on from there.
    float bank = left * LIFT_DEEP + 75 * whole - 25 - max(under, (1.8 * heaped - 2) * under);
    // Where it does not climb steeply a thin veil lies half way down to the last of it, and scraps stand on that.
    float calm = left * saturate(2.5 * (0.9 - climbs)), hung = calm * smoothstep(30, 150, under) * smoothstep(230, 180, under), torn = saturate(4 * hung);
    float veil = 0.00053 * calm * saturate(2.5 * climbs) * smoothstep(155, 195, under) * smoothstep(RAG_DEEP, 200, under), scrap = 170 * hung + 260 * torn - 160;
    float3 p = worldAt(at);
    if (bank > 0) bank -= left * LIFT_DEEP * saturate(0.75 - 0.45 * climbs - 3.75 * dampTract(p));
    clear = min(veil > 5e-5 ? 100 : FAR, min(-bank / 2, max(-scrap / 5, abs(under - 130) - 100)));
    if (max(bank, scrap) <= 0) return veil;
    // Lumps shape both, and curls of those, which the wind tears.
    float3 q = float3(p.xy - 0.5 * g.cloudDrift, p.z) / 1024 + float3(0.386, 0.030, 0.726);
    float3 lump = noiseVolume.SampleLevel(q, 0).xyz - GRAINS;
    float fray = whole * (90 + 60 * heaped) * min(0.1 * length(g.wind), 2.5);
    bank += whole * (280 * lump.z - 75);
    scrap += torn * (500 * lump.x - 125);
    if (max(bank + 0.3 * fray + 80 * heaped, scrap) > 0) {
        float shown = bandFade(256, footprint);
        float2 curl = noiseVolume.SampleLevel(4 * q + 0.35 * lump, 0).xy;
        // In the open they boil up in billows between narrow creases, as other heaps do.
        float swell = 190 * shown * (abs(2 * curl.x - 1) - 0.52);
        if (heaped > 0 && footprint < 3) swell += 60 * bandFade(48, footprint) * (abs(2 * noiseVolume.SampleLevel(oblique(21 * q) + 0.5 * curl.xyx, 0).x - 1) - 0.52);
        curl = shown * (curl - GRAIN);
        bank += fray * curl.y + whole * heaped * swell;
        scrap += torn * (450 * curl.x - 135);
    }
    return veil + (0.02 + 0.06 * heaped) * smoothstep(0, 300 - 160 * heaped, bank) + 0.002 * smoothstep(0, 35, scrap);
}

// Under the deck, evaporation from wet ground feeds a broken layer. It rises against valley walls and trails across the hollows.
float ragDensity(float3 at, float4 about, float4 air, float pixel, out float clear) {
    float density = clinging(at, about, air.xyz, pixel, clear);
    if (air.w <= 0) return density;
    float floor = about.x - LAYOUT_FOG_DEEP, steep = smoothstep(120, 850, about.z - floor);
    float wall = smoothstep(0, 610, about.w - floor), centre = floor + 104 + steep * (40 + 260 * wall);
    float above = g.eye.z + at.z - centre;
    clear = min(clear, 0.75 * (abs(above) - 275));
    if (abs(above) >= 330) return density;
    float3 p = worldAt(at);
    float3 tract = noiseVolume.SampleLevel(float3(p.xy / 16384, p.z / 4096 + 0.27), 0).xyz - GRAINS;
    float3 q = float3(p.xy - 0.125 * g.cloudDrift - 0.12 * above * g.wind, 2.8 * p.z) / 4096 + 0.34 * tract;
    float3 broad = noiseVolume.SampleLevel(q, 0).xyz - GRAINS;
    float3 curl = noiseVolume.SampleLevel(4 * q + 0.6 * broad, 0).xyz - GRAINS;
    float2 torn = bandFade(300, pixel) * (noiseVolume.SampleLevel(16 * q + 0.75 * curl, 0).xy - GRAIN);
    float core = smoothstep(60, 350, about.y - floor), side = max(core, wall);
    float height = above + 580 * broad.z + 175 * curl.z + 32 * torn.y;
    float band = abs(height) / (80 + 56 * steep);
    float damp = 0.56 * air.w - 0.28 * steep + 0.36 * side + 1.15 * tract.z + 2.25 * broad.x + 1.44 * curl.x + 0.8 * torn.x - band;
    return density + 0.0026 * air.w * smoothstep(0, 0.95, damp) * smoothstep(-60, 180, air.x - p.z) * smoothstep(330, 215, abs(above));
}

// The places along a ray at which it asks for them lie on a ladder that each pixel shifts for itself, however far it leaps: metres from the eye to
// a rung, and back.
static const float RUNG = log2(1.014), LADDER = 1500;
float rungAt(float n) { return LADDER * (exp2(n * RUNG) - 1); }
float rungOf(float t) { return log2(t / LADDER + 1) / RUNG; }

float4 rags(float3 dir, float eye, float far, float offset, float cone, out float reach) {
    reach = 0;
    far = min(far, LAYOUT_RAG_REACH);
    float lift = hangs(placeAlong(dir, eye, far).xy), base = cloudBase() + min(lift, 0);
    float2 span = layerSpan(eye, dir.z, ragFloor(base), cloudBase() + RAG_TOP + max(lift, 0));
    span.y = min(span.y, far);
    if (span.x < 0 || span.x >= span.y) return 0;
    const int STEPS = 72;
    float n = floor(rungOf(span.x) - offset), last = rungOf(span.y) - offset, from = span.x, before = 0, asked = 0;
    float through = 1, held = 0, place = 0, rises = 0, cosSun = dot(dir, g.sun);
    float lean = dot(frameData[0].skyEast * dir.x + frameData[0].skyNorth * dir.y, 1.0 / 3), shares = max(0.17 + 0.1 * dir.z + 0.22 * lean, 0.05);
    float3 radiance = 0;
    float4 air = 0;
    [loop] for (int i = 1; i <= STEPS; i++) {
        // The last steps lead on to the end of the ray.
        n += max(smoothstep(0.2, 0.8, float(i) / STEPS) * (last - n) / (STEPS + 1 - i), 1);
        float t = min(rungAt(n + offset), span.y);
        float3 at = placeAlong(dir, eye, t);
        float4 about = reliefAbout(sheetOf(at.xy));
        float altitude = g.eye.z + at.z, clear = 3000, density = 0;
        // In dry air only hills that rise to the deck can lift it far enough.
        float high = liftedBy(about.z - about.x + LAYOUT_FOG_DEEP);
        if (g.scud > 0 || base - about.z < 120 + 400 * high && high > 0) {
            // The weather changes slowly along a ray.
            if (t > asked) {
                air = airOver(at.xy);
                asked = 1.2 * t + 300;
            }
            clear = 1000;
            if (air.y > 0.05 || air.w > 0) density = ragDensity(at, about, air, cone * t, clear);
        }
        // The mean of what lies at both ends of a step.
        float middle = 0.5 * (from + t), opacity = (1 - exp(-0.5 * max(t - from, 0) * (before + density))) * smoothstep(1, 0.6, middle / LAYOUT_RAG_REACH), weight = through * opacity;
        held += weight;
        place += weight * middle;
        rises += weight * max(altitude - about.y, 0);
        reach += weight * middle;
        through -= weight;
        bool ends = t >= span.y || through <= 0.02 || i == STEPS;
        // The light is found once for each third of what the ray meets, at the middle of that, so that it changes evenly from ray to ray.
        if (held > (ends ? 0 : 0.34)) {
            at = placeAlong(dir, eye, place / held);
            altitude = g.eye.z + at.z;
            Light light = lightAt(float3(at.xy, litAltitude(at.xy, altitude) - g.eye.z), 1, 1, true);
            // Little of it comes down through a deep one.
            float3 glow = lerp(0.27, shares, air.z) * lerp(1, 0.95 + 0.35 * smoothstep(0, 1.5 * LIFT_THICK, rises / held), 1 - through) * light.sky;
            if (luma(light.sun) > 0.05 * luma(light.sky)) {
                float3 way = sunAt(at.xy), beside = at + 40 * way, beyond = at + 160 * way;
                float unused, bare = -log(through + 0.5 * held), shaded = 80 * ragDensity(beside, reliefAbout(sheetOf(beside.xy)), air, 20, unused)
                    + 160 * ragDensity(beyond, reliefAbout(sheetOf(beyond.xy)), air, 40, unused);
                glow += light.sun * (heapSun(light.rise) * reliefSun(at.xy, altitude) * heapOften(shaded, bare, shaded + bare + 2, light.rise, cosSun, dir.z).x);
            }
            radiance += held * glow;
            held = place = rises = 0;
        }
        if (ends) break;
        before = density;
        n = max(n, floor(rungOf(t + max(clear, 0)) - offset));
        from = density > 0 ? t : max(t, rungAt(n + offset));
    }
    float whole = through <= 0.02 ? 1 / (1 - through) : 1;
    reach *= whole;
    return whole * float4(radiance, 1 - through);
}

// Lays a cloud behind those that a ray has met, and weights its distance by what it hides. Thunderheads reach through the other layers, so the
// storm goes before the first that lies farther off.
void layBehind(inout float4 front, inout float reach, float4 cloud, float dist, inout float4 storm, float stormAway) {
    if (stormAway < dist) {
        reach += (1 - front.a) * storm.a * stormAway;
        front = compositeOver(front, storm);
        storm = 0;
    }
    reach += (1 - front.a) * cloud.a * dist;
    front = compositeOver(front, cloud);
}

// Which of each four neighbouring rays goes out to the clouds in this frame, or pixels to the cumuli, the diagonals first.
int2 cloudTurn() {
    uint turn = uint(g.jitterIndex) & 3;
    return int2((turn + 1 >> 1) & 1, turn & 1);
}

// What those rays meet, and the binary logarithm of how far off, or SKY_DEPTH, below zero for one that ends on ground or sea.
[[vk::binding(BIND_CLOUD_RAYS, 0)]] Texture2D<float4> cloudRays;
[[vk::binding(BIND_CLOUD_AWAY, 0)]] Texture2D<float> cloudAway;
[[vk::binding(BIND_CLOUD_RAYS_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> cloudRaysOut;
[[vk::binding(BIND_CLOUD_AWAY_OUT, 0)]]
[[vk::image_format("r16f")]]
RWTexture2D<float> cloudAwayOut;

// The clouds that a ray meets before the ground: the low sheet, and those of fair weather that lie under the eye. The sky holds the others.
[shader("compute")]
[numthreads(LAYOUT_SKY_GROUP, LAYOUT_SKY_GROUP, 1)]
void cloudCompute(uint3 id : SV_DispatchThreadID) {
    int2 texel = 2 * int2(id.xy) + cloudTurn();
    s_turn = floor(g.jitterIndex / 4);
    View ray = toSea(viewRay(float4(texel, 0, 1), 2));
    // The turns of one into the sky lie strewn over the pixels about its own, and those of its neighbours alike, or a thin gap would show as a row
    // of teeth.
    View beside = toSea(viewRay(float4(abs(2 * texel + round(2 * frac(s_turn * float2(0.7548777, 0.5698403)) - 1)), 0, 1), 1));
    if (min(ray.far, beside.far) == FAR) ray = beside;
    float2 span = cloudSpan(g.eye.z, ray.dir, ray.far);
    float cosSun = dot(ray.dir, g.sun), reach = 0, away = 0, stormAway = 0, offset = frac(interleavedNoise(texel) + floor(g.jitterIndex / 4) * GOLDEN);
    float4 front = 0, storm = 0;
    if (g.weatherOn > 0) {
        // From under the tops a level ray would never end. One that sinks below the base comes up into it again on the far side of its lowest point.
        span.y = min(span.y, min(ray.far, g.eye.z < cloudBase() + g.cloudDeep ? span.x + CLOUD_RANGE + 2 * max(lowestPoint(g.eye.z, ray.dir.z), 0) : FAR));
        storm = marchStorm(ray.dir, g.eye.z, span, offset, 2 * g.pixelAngle, stormAway);
        stormAway /= max(storm.a, 1e-5);
    }
    if (g.eye.z > CIRRUS) layBehind(front, reach, iceClouds<false>(ray.dir, cosSun, ray.far), reachAltitude(g.eye.z, ray.dir.z, CIRRUS), storm, stormAway);
    if (g.eye.z > g.landLevel + MIDDLE) {
        float4 cells = middleClouds<false>(ray.dir, cosSun, away, ray.far);
        layBehind(front, reach, cells, away, storm, stormAway);
    }
    if (g.eye.z > cloudBase() + FAIR_BASE) {
        float4 cumulus = cumuli<false>(ray.dir, cosSun, texel, away, ray.far);
        layBehind(front, reach, cumulus, away, storm, stormAway);
    }
    layBehind(front, reach, 0, FAR, storm, stormAway);
    float2 uv = (2 * texel + 1) / g.screen;
    if (front.a > 0) front = behindAir(front, uv, ray.dir, reach / front.a, cosSun);
    if (g.weatherOn > 0) {
        // None shows behind a closed sheet.
        // Its steps lie strewn over the pixels, for a pattern of them would rule the face of a bank with lines.
        float strewn = frac(unit16(pixelSeed(texel)) + s_turn * GOLDEN);
        float4 rag = rags(ray.dir, g.eye.z, front.a > 0.99 ? min(ray.far, 1.1 * reach / front.a + 300) : ray.far, strewn, 2 * g.pixelAngle, away);
        if (rag.a > 0) {
            bool before = away * front.a <= reach * rag.a;
            rag = behindAir(rag, uv, ray.dir, away / rag.a, cosSun);
            reach = before ? away + (1 - rag.a) * reach : reach + (1 - front.a) * away;
            front = before ? compositeOver(rag, front) : compositeOver(front, rag);
        }
    }
    away = front.a > 0 ? min(log2(max(reach / front.a, 2)), SKY_DEPTH) : SKY_DEPTH;
    cloudRaysOut[id.xy] = front;
    cloudAwayOut[id.xy] = ray.far < FAR ? -away : away;
}

// What the texels held in the frame before, and notes on that: from how many turns of its ray, below zero where ground or sea shows and zero where
// no ray told, and how far off its clouds are.
[[vk::binding(BIND_LAST_CLOUDS, 0)]] Sampler2D<float4> lastClouds;
[[vk::binding(BIND_CLOUD_NOTES, 0)]] Texture2D<float2> cloudNotes;
[[vk::binding(BIND_LAST_CLOUD_NOTES, 0)]] Sampler2D<float2> lastCloudNotes;
[[vk::binding(BIND_CLOUDS_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> cloudsOut;
[[vk::binding(BIND_CLOUD_NOTES_OUT, 0)]]
[[vk::image_format("rg16f")]]
RWTexture2D<float2> cloudNotesOut;
[[vk::push_constant]] ConstantBuffer<float> cloudsHold; // The most turns that they may gather while the picture rests, 0 without a frame before.

// Lays what the rays of this frame met among what the others saw when their turn came, from where the wind and the eye have taken that since.
[shader("compute")]
[numthreads(LAYOUT_SKY_GROUP, LAYOUT_SKY_GROUP, 1)]
void layClouds(uint3 id : SV_DispatchThreadID) {
    float2 size = ceil(0.5 * g.screen);
    if (any(id.xy >= uint2(size))) return;
    int2 texel = int2(id.xy), turn = cloudTurn(), last = int2(ceil(0.5 * size)) - 1;
    float far = toSea(viewRay(float4(texel, 0, 1), 2)).far;
    // The rays about it: their mean and their spread, how near their clouds are, and what they make of this place by themselves.
    float4 mean = 0, square = 0, soft = 0, own = 0;
    float2 total = 0, near = 0;
    bool like = false;
    [unroll] for (int k = 0; k < 9; k++) {
        int2 ray = clamp(texel / 2 + int2(k % 3, k / 3) - 1, 0, last);
        float2 off = abs(texel - 2 * ray - turn);
        float4 cloud = cloudRays.Load(int3(ray, 0));
        float there = cloudAway.Load(int3(ray, 0)), nearness = exp2(-abs(there));
        // A cloud that hides all behind it stands before the sky and the ground alike. One behind the ground that shows here does not count.
        bool alike = (there < 0) == (far < FAR) || cloud.a > 0.99 && nearness * far > 1.1;
        if (there < 0 && nearness * far < 1) cloud = 0;
        float2 share = saturate(1 - 0.5 * off), weight = float2(exp2(-0.25 * dot(off, off)), share.x * share.y + 1e-3) * (alike ? 1 : 1e-5);
        mean += weight.x * cloud;
        square += weight.x * cloud * cloud;
        soft += weight.y * cloud;
        total += weight;
        near += weight.x * cloud.a * cloud.a * float2(nearness, 1);
        if (k == 4) own = cloud, like = alike;
    }
    const bool told = total.y > 1e-4; // By rays that saw the sky or the ground as it does.
    // They move by the mean of what the eye's way shifts them.
    float away = near.y > 0.01 * total.x ? -log2(near.x / near.y) : SKY_DEPTH;
    mean /= total.x;
    soft /= total.y;
    float4 spread = 1.5 * sqrt(max(square / total.x - mean * mean, 0));
    float4 seen = soft;
    float age = 0;
    float2 pixel = 2 * texel + 0.5;
    float3 dir = screenRay(pixel / g.screen), old = previousScreen(dir, true);
    // A scrap that no ray met moves with what others met before.
    if (cloudsHold > 0 && away >= SKY_DEPTH) {
        float4 past = lastCloudNotes.GatherGreen((0.5 * old.xy * g.screen + 0.25) / size);
        away = min(min(past.x, past.y), min(past.z, past.w));
    }
    float kind = far < FAR ? -1 : 1;
    // One that hangs behind the ground here does not show, and there the ground tells how the place has moved.
    if (kind < 0 && exp2(away) > far) away = SKY_DEPTH;
    if (away < SKY_DEPTH) old = previousScreen(normalize(dir) * exp2(away) - float3(g.wind * g.timeStep, 0), false);
    else if (kind < 0) old = previousScreen(normalize(dir) * far, false);
    float moves = 0;
    bool same = cloudsHold > 0 && old.z > 0 && all(old.xy > 0) && all(old.xy < 1);
    if (same && kind < 0) {
        // Nothing may have stood before it, nor may much more or less of the clouds have shown before other ground. For the sky its notes tell that.
        float4 past = history.GatherAlpha(old.xy);
        same = all(past > log2(old.z) - 0.05) && all(abs(past - log2(far / length(dir))) < 0.5);
    }
    if (same) {
        float2 uv = (0.5 * old.xy * g.screen + 0.25) / size, corner = floor(uv * size - 0.5);
        float4 shares = bilinearWeights(uv * size - 0.5 - corner), core, sum = 0, least = FAR, most = 0;
        float share = 0;
        bool whole = true, closed = soft.a > 0.99 && exp2(away) < far;
        // Of the four texels about it only those count that saw the sky or the ground as it does. What stands behind a cloud that was closed and still
        // is does not matter.
        [unroll] for (int k = 0; k < 4; k++) {
            int3 there = int3(clamp(int2(corner) + int2(k & 1, k >> 1), 0, int2(size) - 1), 0);
            float4 cloud = lastClouds.Load(there);
            float turns = kind * lastCloudNotes.Load(there).x;
            bool alike = turns > 0 || closed && cloud.a > 0.99;
            whole = whole && alike;
            share += alike ? shares[k] : 0;
            sum += alike ? shares[k] * cloud : 0;
            age += alike ? shares[k] * abs(turns) : 0;
            least = min(least, cloud);
            most = max(most, cloud);
        }
        if (age > 0) {
            // The faster the picture moves the closer it must keep to what the rays meet now, and so it must while lightning flickers. A trace so
            // faint that nobody knows how far off it hangs would stay behind as a tail.
            moves = away < SKY_DEPTH ? saturate(0.25 * length(old.xy * g.screen - pixel) - 0.06 + 10 * g.flash) : 1;
            // Sharper than the four about it would leave a black line along each rim in the sun.
            seen = whole ? clamp(crisply(lastClouds, uv, size, core), least, most) : sum / share;
            // While the eye moves, what stood before the sky a moment ago must not leave its trace there.
            if (told) seen = lerp(seen, clamp(seen, mean - spread, mean + spread), max(moves, smoothstep(0, 0.05, length(g.motion))));
        }
        age = clamp(age, 0, lerp(cloudsHold, 3, moves));
    }
    // At rest a texel gathers the turns of its own ray alone, unless a crest parts the two, and in motion a share of what all about it meet, or each
    // would stand out by itself.
    bool due = all(texel - 2 * (texel / 2) == turn);
    if (due) seen = lerp(seen, like ? lerp(own, soft, moves) : soft, 1 / (age + 1));
    else if (told) seen = lerp(seen, soft, 0.25 * moves);
    age = due ? age + 1 : told ? max(age, 0.1) : age;
    cloudsOut[texel] = seen;
    cloudNotesOut[texel] = float2(kind * age, seen.a > 0.05 ? away : SKY_DEPTH);
}

// How far along the ray of a pixel the clouds hang that hide most of what lies behind them, or FAR.
float cloudsAway(int2 pixel, float3 dir, bool sky) {
    if ((g.weatherOn > 0 || g.eye.z > cloudBase()) && cloudMap.Load(int3(pixel / 2, 0)).a > 0.5) return exp2(cloudNotes.Load(int3(pixel / 2, 0)).y);
    return sky && cloudy(dir) && cumuliOut[pixel].a > 0.5 ? cumuliAway(dir, 0.25 * FAIR_DEPTH) : FAR;
}

// Clouds `away` metres along a ray from the eye, through the air before them.
float4 behindAir(float4 cloud, float2 uv, float3 dir, float away, float cosSun) {
    Aerial air = cameraAir(uv, dir, away, cosSun, 6);
    return float4(cloud.a * air.radiance + air.through * cloud.rgb, cloud.a);
}

// The clouds before a pixel, from the texels about it that look about as far, or no farther than clouds that hang before the pixel too. Bright
// sky must not leak in from beside a ridge.
float4 sampleClouds(float2 pixel, float rawDepth) {
    float2 p = 0.5 * (pixel - g.jitter) - 0.25, f = frac(p);
    int2 corner = int2(floor(p)), last = int2(ceil(0.5 * g.screen)) - 1;
    float4 share = bilinearWeights(f), sum = 0, nearer = 0;
    float total = 0, nearest = FAR;
    [unroll] for (int k = 0; k < 4; k++) {
        int2 texel = clamp(corner + int2(k & 1, k >> 1), 0, last);
        float there = sceneDepth.Load(int3(min(2 * texel, int2(g.screen) - 1), 0));
        float4 cloud = cloudMap.Load(int3(texel, 0));
        bool alike = (there == 0) == (rawDepth == 0), before = LAYOUT_NEAR * exp2(-cloudNotes.Load(int3(texel, 0)).y) > 1.2 * max(there, rawDepth);
        float further = log2(max(there, 1e-9) / max(rawDepth, 1e-9)), weight = share[k] * (alike ? before ? 1 : 1 / (1 + 400 * further * further) : before && cloud.a > (rawDepth == 0 ? 0.99 : 0) ? pow(cloud.a, 8) : 0);
        if (rawDepth == 0 && cloudNotes.Load(int3(texel, 0)).x == 0) weight = 0;
        sum += weight * cloud;
        total += weight;
        if (there > rawDepth && there < nearest) {
            nearest = there;
            nearer = cloud;
        }
    }
    if (total > 0.01) return sum / total;
    // None of them looks as far. What lies before nearer ground beside it lies before a thin crest too, and for the sky between leaves the
    // nearest open sky speaks.
    if (rawDepth != 0) return nearer;
    [loop] for (int r = 2; r <= 32; r *= 2) {
        [unroll] for (int k = 0; k < 4; k++) {
            int2 texel = clamp(corner + r * (k == 0 ? int2(0, -1) : k == 1 ? int2(-1, 0) : k == 2 ? int2(1, 0) : int2(0, 1)), 0, last);
            if (sceneDepth.Load(int3(min(2 * texel, int2(g.screen) - 1), 0)) == 0 && cloudNotes.Load(int3(texel, 0)).x > 0) return cloudMap.Load(int3(texel, 0));
        }
    }
    float4 closed = domeTowards(0, normalize(screenRay(pixel / g.screen)));
    return closed.a > 0.9 ? closed : 0;
}

// The sky behind a closed sheet can be so much brighter that a trace of it would show, so what hides nearly all hides all.
float4 closing(float4 clouds) { return clouds * lerp(1, 1 / max(clouds.a, 1e-3), smoothstep(0.9, 0.965, clouds.a)); }

// The reflected hemisphere looks up from the regional ground level. March the
// same clouds as the view, independently of which sky pixels are visible.
[shader("compute")]
[numthreads(LAYOUT_SKY_GROUP, LAYOUT_SKY_GROUP, 1)]
void domeCompute(uint3 id : SV_DispatchThreadID) {
    uint strip = (uint(g.jitterIndex) / 2 + id.z) % LAYOUT_DOME_STRIPS;
    uint2 pixel = id.xy + uint2(0, strip * (LAYOUT_DOME_SIDE / LAYOUT_DOME_STRIPS));
    // A paraboloid has no corners on the horizon, where a blur would mix in the sky from high above. Past its rim runs on what stands a degree
    // over it: a level ray would leave the deck of clouds behind.
    float2 q = 2.0 * pixel / (LAYOUT_DOME_SIDE - 1) - 1;
    q /= max(length(q) / 0.98, 1);
    float3 dir = float3(2 * q, 1 - dot(q, q)) / (1 + dot(q, q));
    float4 layer = 0;
    float cosine = dot(dir, g.sun);
    if (g.weatherOn > 0) {
        float2 span = cloudSpan(g.landLevel, dir, FAR);
        float reach;
        float4 storm = marchStorm(dir, g.landLevel, span, 0.5, 2.0 / LAYOUT_DOME_SIDE, reach);
        if (storm.a > 0) {
            // The haze beneath it is thick enough to stand for all the air in front.
            float3 lost = exp(-HAZE_COLOUR * (hazeAt(g.landLevel) * reach / storm.a));
            layer = closing(float4(lost * storm.rgb + storm.a * (1 - lost) * deckGlow(sheetColumn(weatherAt(0)), g.landLevel, g.sun.z, dir), storm.a));
        }
        layer = compositeOver(rags(dir, g.landLevel, FAR, 0.5, 2.0 / LAYOUT_DOME_SIDE, reach), layer);
    }
    float unused;
    if (layer.a < 1) {
        layer = compositeOver(layer, cumuli<true>(dir, cosine, pixel, unused));
        layer = compositeOver(layer, upperClouds<true>(dir, cosine));
    }
    domeOut[pixel] = layer;
}

float4 domeTowards(float3 at, float3 dir, float blur = 0) {
    float base = cloudBase() + FAIR_BASE - (g.eye.z + at.z);
    if (dir.z <= 0 || base <= 0) return 0;
    float2 xy = at.xy * dir.z + dir.xy * (base + 0.45 * FAIR_DEPTH);
    float z = dir.z * (cloudRise() + FAIR_BASE + 0.45 * FAIR_DEPTH);
    float2 uv = 0.5 + 0.5 * xy / (length(float3(xy, z)) + z);
    float4 cloud = dome.SampleLevel(texelUV(uv, float2(LAYOUT_DOME_SIDE)), log2(max(blur * (0.4 * LAYOUT_DOME_SIDE), 1)));
    // From high up its texels would draw streaks on the water.
    return cloud * (smoothstep(0, 400, base) * smoothstep(8000, 2500, g.eye.z - g.landLevel));
}

float3 reflectedSky(float3 sky, float3 at, float3 dir, float blur = 0) { return compositeOver(domeTowards(at, dir, blur), float4(sky, 1)).rgb; }

// Trails of falling ice: the root of a quarter of their optical depth.
[[vk::binding(BIND_CIRRUS, 0)]] Sampler2DArray<float> cirrus;
static const float CIRRUS = 9400; // Altitude of the ice clouds.

// Cirrus that has closed to a sheet: its optical depth.
float iceSheet(float high) { return 0.45 * smoothstep(0.5, 1, high); }

// Crystals bend the light that crosses two of their faces by 22 degrees or more. The inner rim is sharp and red.
float3 halo(float cosine) {
    float past = degrees(acos(clamp(cosine, -1, 1))) - 21.7;
    float3 ring = float3(past, past - 0.35, past - 0.75);
    return smoothstep(-0.25, 0.35, ring) * exp(-max(ring, 0) / 2.2);
}

float fairAltitude<let reflected : bool>() { return reflected ? g.landLevel : g.eye.z; }

// Where a ray meets a thin sheet of clouds, from under it or from over it.
struct Crossing {
    float dist; // Zero if it does not before it ends.
    float2 at;
    float2 ahead; // The way of the ray over the ground there.
    float slant, shown, pixel;
    float3 sun;
    CloudSpot spot;
};

Crossing crossing<let reflected : bool>(float3 dir, float sheet, float far) {
    Crossing c = (Crossing)0;
    float altitude = fairAltitude<reflected>(), dist = reachAltitude(altitude, dir.z, sheet);
    if (dist > 0 && sheet < CIRRUS) dist = reachAltitude(altitude, dir.z, sheet + hangs(placeAlong(dir, altitude, dist).xy));
    if (dist <= 0 || dist >= far) return c;
    c.dist = dist;
    c.at = placeAlong(dir, altitude, dist).xy;
    c.sun = sunAt(c.at);
    float3 there = upright(dir, c.at);
    c.ahead = normalize(there.xy + 1e-6);
    c.slant = max(abs(there.z), 1e-3);
    c.shown = smoothstep(FAIR_HORIZON.x, FAIR_HORIZON.y, altitude > sheet ? c.slant : dir.z);
    c.pixel = g.pixelAngle * dist * (reflected ? 4 : altitude > sheet ? 2 : 1);
    c.spot = spotAt(c.at, altitude > sheet ? c.pixel * rsqrt(c.slant) : 0);
    return c;
}

// Altocumulus: the altitude of its sheet of small, regular cells, and its optical depth at a place in the sky.
static const float MIDDLE = 4300;
float middleDepth(CloudSpot s, float middle, float pixel, float bank = 0) {
    if (middle <= 0.02) return 0;
    float2 broad = bandFade(32768, pixel) * (skyNoise(s, 16384, float3(0, 0, 0.33)).xz - float2(GRAIN.x, 0.5));
    float2 q = s.near.xy + 1250 * broad;
    float cells = (1 - s.afar) * bandFade(8192, pixel) * (noiseVolume.SampleLevel(float3(q / float2(4096, 2048), 0.71 + s.near.z / 4096), 0).y - GRAIN.y);
    float fine = bandFade(512, pixel) * (noiseVolume.SampleLevel(float3((q + 90 * cells + 0.5 * s.near.z) / 1024, 0.18), 0).y - GRAIN.y);
    float curl = pixel < 16 ? bandFade(256, pixel) * (noiseVolume.SampleLevel(float3(q / 384 + 0.40 * fine, 0.43), 0).x - GRAIN.x) : 0;
    float field = 1.2 * broad.x + 0.72 * broad.y + 0.72 * (cells + fine + 0.8 * curl) + bank;
    float closed = smoothstep(0.45, 1, middle), soft = 0.35 * saturate(pixel / 600); // Cells too small to show thin out its edge.
    float amount = smoothstep(lerp(0.12, -0.63, middle) - soft, lerp(0.90, 0.05, middle) + soft, field);
    return amount * lerp(0.54, 4.1 + 2 * cells, closed);
}

float4 middleClouds<let reflected : bool>(float3 dir, float cosine, out float away, float far = FAR) {
    away = 0;
    float sheet = g.landLevel + MIDDLE, rise = sheet - fairAltitude<reflected>();
    if (abs(rise) < 50) return 0;
    Crossing c = crossing<reflected>(dir, sheet, far);
    away = c.dist;
    if (c.shown <= 0) return 0;
    float middle = fairAt(c.at).middle, amount = c.shown * smoothstep(0, 0.12, middle), pixel = c.pixel / c.slant;
    if (amount <= 0) return 0;
    float bank = rise > 0 ? 0 : 1.8 * banks(c.spot, pixel);
    float depth = middleDepth(c.spot, middle, pixel, bank);
    if (depth <= 0) return 0;
    // The sun's side of each cell shades the other. The side that it lights shows from above.
    c.spot.near.xy += cmul(g.cloudAxes.zw, 170 * normalize(c.sun.xy + 1e-4));
    c.spot.far += 170 * oblique(toEarth(g.sun));
    float toward = middleDepth(c.spot, middle, pixel, bank);
    Light light = daylight(sheet, c.sun.z);
    float shade = rise > 0 ? 0.55 * depth + 0.75 * toward : 0.5 + 0.6 * max(toward - depth, 0);
    float beam = 0.17 * exp(-0.42 * shade) + 0.17 * exp(-1.5 * shade) + 0.16 * pow(saturate(cosine), 12) * exp(-0.6 * depth);
    float3 radiance = light.sun * (middleSun(c.sun.z) * (beam + 0.025) * lerp(0.32, 0.88, smoothstep(0, 0.74, middle))) + light.sky * (MIDDLE_SKY / PI);
    float alpha = (1 - exp(-depth)) * amount * (rise > 0 ? exp(-c.dist / 60000) : 1);
    return float4(radiance * alpha, alpha);
}

// Streaks of ice along the winds that circle the Earth, from 0 to 1.
float jets(float3 earth, float pixel) {
    float3 p = earth * float3(1, 1, 3), bend = noiseVolume.SampleLevel(oblique(p / 2097152), 0).xyz - 0.5;
    p += 450000 * bend;
    float sum = 0;
    [unroll] for (int k = 0; k < 2; k++) {
        float period = 1048576 >> (3 * k), kept = bandFade(period / 3, pixel);
        if (kept > 0) sum += kept * (noiseVolume.SampleLevel(oblique(p / period) + 0.41 * k, 0).x - GRAIN.x) * (1 - 0.4 * k);
    }
    return saturate(0.45 + 1.7 * sum);
}

float4 iceClouds<let reflected : bool>(float3 dir, float cosine, float far = FAR) {
    Crossing c = crossing<reflected>(dir, CIRRUS, far);
    if (c.shown <= 0) return 0;
    float high = fairAt(c.at).high;
    if (high <= 0) return 0;
    Light light = daylight(CIRRUS, c.sun.z);
    float sun = saturate(c.sun.z);
    float forward = pow(saturate(cosine), 8);
    // One pixel covers more of the layer along the view than across it.
    float2 way = cmul(g.cloudAxes.zw, c.ahead), across = c.pixel / CLOUD_PERIOD * float2(-way.y, way.x), along = c.pixel / (CLOUD_PERIOD * c.slant) * way;
    float trail = 0, sheet = iceSheet(high) / max(c.slant, 0.25);
    if (c.spot.afar < 1) {
        Tract tract = tractAt(c.at, CLOUD_PERIOD, 0.35);
        // The finest ice drifts out of each trail into a soft veil about it.
        float3 place = float3(placeIn(tract, c.spot.near.xy) / CLOUD_PERIOD, 0);
        float veiled = cirrus.SampleLevel(place, 5.0);
        trail = (0.86 * cirrus.SampleGrad(place, wayIn(tract, across), wayIn(tract, along)) + 0.18 * veiled) * smoothstep(0, 5000, tract.inside);
    }
    if (c.spot.afar > 0) {
        // Far below, the streaks of whole jets show in place of single trails.
        float streaks = jets(onEarth(c.at), c.pixel / c.slant);
        trail = lerp(trail, 0.3 * streaks, c.spot.afar);
        sheet *= lerp(1, 2.2 * streaks, c.spot.afar);
    }
    float3 rime = (light.sun * (0.13 + 0.33 * sun + 0.57 * forward) + light.sky) / PI;
    rime += light.sun * halo(cosine) * (0.16 * smoothstep(0.02, 0.2, sheet));
    float veil = (1 - exp(-1.58 * min(high, 0.8) * trail * sqrt(trail) - sheet)) * c.shown * smoothstep(0, 2600, abs(CIRRUS - fairAltitude<reflected>()));
    return float4(veil * rime, veil);
}

float4 upperClouds<let reflected : bool>(float3 dir, float cosine) {
    float away;
    return compositeOver(middleClouds<reflected>(dir, cosine, away), iceClouds<reflected>(dir, cosine));
}

// The cumuli along a ray, from under them, among them or over them, and how far off they are.
float4 cumuli<let reflected : bool>(float3 dir, float cosine, float2 pixel, out float away, float far = FAR) {
    away = 0;
    float altitude = fairAltitude<reflected>(), bottom = cloudBase() + FAIR_BASE;
    bool over = altitude > bottom, level = !over && dir.z < STEEP;
    float gap = max(bottom - altitude, altitude - bottom - FAIR_DEPTH), near = max(gap, 250);
    float first = level ? faceAhead(altitude, dir, FAIR_BASE, FAR) : layerSpan(altitude, dir.z, bottom, bottom + FAIR_DEPTH).x;
    if (first > 0) bottom += hangs(placeAlong(dir, altitude, first).xy);
    float2 span = layerSpan(altitude, dir.z, bottom, bottom + FAIR_DEPTH);
    if (level) span.x = first;
    if (span.x < 0 || span.x >= far) return 0;
    // One place speaks for the weather along the whole ray.
    float there = gap > 0 ? span.x : min(span.y, 6000);
    float2 rel = placeAlong(dir, altitude, there).xy;
    float3 sun = sunAt(rel);
    float slant = over ? abs(upright(dir, rel).z) : dir.z;
    // From high above only a steep ray meets them before they crowd together.
    float shown = max(smoothstep(FAIR_HORIZON.x, FAIR_HORIZON.y, slant), smoothstep(CUMULI_FAR, 0.6 * CUMULI_FAR, span.x));
    float share = fairAt(rel).cumulus, amount = shown * smoothstep(0, 0.12, share);
    if (amount <= 0) return 0;
    Light light = daylight(cloudBase() + 540, sun.z);
    float rise = saturate(sun.z), forward = pow(saturate(cosine), 8);
    // Haze fills the path in front of what water mirrors. The eye looks through its own air.
    float visibility = amount * (reflected ? exp(-span.x / 30000) : 1);

    // From high above, single clouds run together to a thin cover.
    float footprint = 2 * g.pixelAngle * span.x, blurred = over ? smoothstep(80, 250, footprint) : 0;
    float4 blur = 0;
    if (blurred > 0) {
        float thick = 0.19 * share * max(1 + 5 * banks(spotAt(rel, footprint), footprint), 0) * (0.5 + 0.5 / max(slant, 0.1));
        blur = visibility * (1 - exp(-thick)) * float4((light.sun * (heapSun(rise) * 0.46 + 0.028) + light.sky * 0.88) / PI, 1);
        away = span.x;
        if (blurred >= 1) return blur;
    }

    float2 origin = cloudField(0), run = cloudWay(dir.xy);
    // Sample concentric shells instead of horizontal slices. Neighbouring
    // rays meet the same edge at grazing angles, even near the horizon.
    const int steps = reflected ? 16 : 48, parts = reflected ? 1 : 2;
    float spacing = min(log2(1 + FAIR_DEPTH / near) / steps, 0.07);
    float ratio = exp2(spacing), fine = exp2(spacing / parts);
    float offset = reflected ? 0.5 : framePhase(interleavedNoise(pixel));
    float dist = near * exp2((ceil(log2(max(span.x, 80) / near) / spacing - offset) + offset) * spacing);
    float through = 1, energy = 0, sky = 0, met = 0;
    float2 from, way, lean;
    float3 dry;
    float known = 0; // How far along the ray one tract speaks.
    bool inside = false;
    int close = 0; // Fine steps left before the ray strides on.
    float before = dist / ratio;
    float3 ds = 0;
    const float LAST = 60000; // Metres that a ray among them goes on for.
    span.y = min(span.y, gap > 0 ? far : min(far, LAST));
    [loop] for (int i = 0; i < (gap < 700 ? 6 : 2) * steps + 16 && through > 0.05; ++i) {
        if (dist >= span.y) break;
        if (dist >= known) {
            Tract tract = tractAt(placeAlong(dir, altitude, dist).xy, FAIR_PERIOD, 0.62);
            known = dist + clamp(0.5 * tract.inside, 300, 1500) / max(length(dir.xy), 0.05);
            from = placeIn(tract, origin);
            way = wayIn(tract, run);
            dry = fairDryness(tract, share);
            lean = fairLean(tract);
            ds = fairPlace(wayIn(tract, cloudWay(sun.xy)), sun.z, lean);
        }
        float3 p = fairPlace(from + way * dist, rayAltitude(altitude, dist, dir.z) - bottom, lean);
        float open, unused;
        if (!reflected && close == 0) {
            if (fairWater(p, dry, unused) > -FRAY) {
                // Go back to where the last stride began, less the part already seen.
                close = parts + 1;
                dist = before + (dist - before) / parts;
            } else {
                before = dist;
                dist = max(dist * ratio, dist + 30);
            }
            continue;
        }
        float stride = max(fine, 1 + 15 / dist);
        close = max(0, close - 1);
        before = dist;
        float beheld = reflected ? 0 : smoothstep(1500, 400, dist), density = fairDensity<!reflected>(p, dry, open, beheld);
        if (density > 0) {
            if (!reflected && !inside) {
                // Close in on the surface, or the steps that overshoot it show as grain.
                float outside = 1 / stride, within = 1;
                for (int k = 0; k < 4; k++) {
                    float middle = 0.5 * (outside + within), unused;
                    float3 q = fairPlace(from + way * (dist * middle), rayAltitude(altitude, dist * middle, dir.z) - bottom, lean);
                    if (fairDensity<true>(q, dry, unused, beheld) > 0) within = middle;
                    else outside = middle;
                }
                dist *= within;
                inside = true;
                close = parts;
                continue;
            }
            close = parts;
            // Near by the first step reads the fine billows, so that each shades the crease behind it.
            float crease = reflected ? density : beheld > 0 ? fairDensity<true>(p + ds * lerp(24, 12, beheld), dry, unused, beheld) : fairDensity<false>(p + ds * 24, dry, unused);
            float beside = reflected ? density : fairDensity<false>(p + ds * 72, dry, unused);
            float beyond = through > 0.4 ? fairDensity<false>(p + ds * 240, dry, unused) : 0.8;
            float deep = through > 0.4 ? fairDensity<false>(p + ds * 560, dry, unused) : 0.8;
            float depth = 0.3 * density + 1.3 * crease + 2.2 * beside + 3.5 * beyond + 4 * deep;
            float beam = exp(-depth);
            float high = smoothstep(0, 0.56, p.z * dry.z);
            float multiple = 0.027 + 0.035 * high + (0.07 + 0.26 * high + 0.07 * open) * exp(-0.24 * depth);
            float dt = min(dist * (stride - 1), span.y - dist);
            // Those right around the eye thin out, for a step shows there.
            float near = smoothstep(80, 400, dist) * (gap > 0 ? 1 : smoothstep(LAST, 0.6 * LAST, dist));
            float opacity = near * (1 - exp(-density * FAIR_EXTINCTION * dt));
            met += through * opacity * dist;
            energy += through * opacity * (multiple + beam * (0.16 + 0.18 * high + 0.90 * forward + 1.6 * pow(forward, 16)));
            // Light from the ground reaches the base.
            sky += through * opacity * (0.24 + 0.76 * open);
            through *= 1 - opacity;
        } else inside = false;
        dist *= stride;
    }
    float3 source = light.sun * (heapSun(rise) * energy + 0.025 * sky) + light.sky * (1.1 * sky);
    away = lerp(met / max(1 - through, 1e-4), away, blurred);
    // The march ends before the last of the light behind it is gone.
    float whole = (1 - saturate((through - 0.05) / 0.95)) / max(1 - through, 1e-4);
    return lerp(visibility * whole * float4(source / PI, 1 - through), blur, blurred);
}

// The cumuli of the sky's pixels, and those of the frame before. A pixel marches through them every fourth frame and blends them
// with what it saw there before, which also smooths the grain of the steps.
[[vk::binding(BIND_CUMULI, 0)]] Sampler2D<float4> lastCumuli;
[[vk::binding(BIND_CUMULI_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> cumuliOut;

// How far along a ray from beneath them they hang, `rise` metres over their base.
float cumuliAway(float3 dir, float rise = 0) { return reachAltitude(g.eye.z, dir.z, cloudBase() + FAIR_BASE + rise); }
bool cloudy(float3 dir) {
    return cloudBase() + FAIR_BASE - g.eye.z >= 1 && dir.z > horizonCosine(max(g.eye.z, 0)) && cumuliAway(dir) < CUMULI_FAR;
}

// What the frame before saw of the cumuli at a direction, or false where something else stood before them.
bool rememberedCumuli(float3 dir, out float4 seen) {
    // Follow the simulated water back with the same wind that carried it this frame.
    float3 place = dir * cumuliAway(dir, 0.25 * FAIR_DEPTH);
    float3 old = previousScreen(place - float3(g.wind * g.timeStep, 0), false);
    seen = 0;
    if (g.history == 0 || old.z <= 0 || any(old.xy <= 0) || any(old.xy >= 1) || any(history.GatherAlpha(old.xy) != SKY_DEPTH)) return false;
    seen = lastCumuli.SampleLevel(old.xy, 0);
    return true;
}
