implementing orogen;

// Hillaire atmosphere. Every table follows the haze over the land around the camera.
[[vk::binding(BIND_TRANSMITTANCE, 0)]]
Sampler2D<float4> transmittance;
[[vk::binding(BIND_SCATTERED, 0)]]
Sampler2D<float4> scattered;
[[vk::binding(BIND_SKYLIGHT, 0)]]
Sampler2D<float4> skylight;
[[vk::binding(BIND_SKY_VIEW, 0)]]
Sampler2D<float4> skyView;
[[vk::binding(BIND_AERIAL, 0)]]
Sampler3D<float4> aerial;
[[vk::binding(BIND_AERIAL_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture3D<float4> aerialOut;

static const float TOP = 100000.0;
static const float AERIAL_MAX = 64000.0;
static const float2 TRANSMITTANCE = float2(LAYOUT_TRANSMITTANCE_WIDTH, LAYOUT_TRANSMITTANCE_HEIGHT);
static const float2 TABLE = float2(LAYOUT_SKY_TABLE, LAYOUT_SKY_TABLE);
static const float2 SKY_VIEW = float2(LAYOUT_SKY_SIDE, LAYOUT_SKY_ROWS);
static const float3 SUN = LAYOUT_SUNLIGHT; // As that of the Moon in `Globals.lamp` when that shines in its place.

// Table endpoints lie on texel centres.
float2 texelUV(float2 uv, float2 size) {
    return (saturate(uv) * (size - 1) + 0.5) / size;
}

float2 untexel(float4 position, float2 size) {
    return (position.xy - 0.5) / (size - 1);
}

// Resolve twilight on both sides of the horizon. Below -0.25 the last air in sight of a place is dark.
float2 table(float altitude, float muSun) {
    float x = (0.5 + sign(muSun) * sqrt(abs(muSun))) / 1.5;
    return texelUV(float2(x, sqrt(saturate(altitude / TOP))), TABLE);
}

float tableSun(float x) {
    float y = 1.5 * x - 0.5;
    return y * abs(y);
}

// The light of dusk falls by powers of ten from texel to texel. Its fourth root blends evenly.
float4 rootOf(float3 light) { return float4(sqrt(sqrt(light)), 1); }
float3 lightIn(Sampler2D<float4> roots, float altitude, float muSun) {
    float3 root = roots.SampleLevel(table(altitude, muSun), 0).rgb;
    return root * root * root * root;
}

// Altitude at distance t along a ray with vertical component mu. No radii are subtracted, for a float only holds one to half a metre.
[ForceInline]
float rayAltitude(float altitude, float t, float mu) {
    float r = PLANET + altitude, rise = t * (2 * r * mu + t);
    return altitude + rise / (sqrt(r * r + rise) + r);
}

// First crossing of the target altitude, or -1 if the ray misses.
float reachAltitude(float altitude, float mu, float target) {
    if (target == altitude) return 0;
    float b = (PLANET + altitude) * mu, c = (altitude - target) * (2 * PLANET + altitude + target), square = b * b - c;
    if (square < 0 || (c > 0 && mu >= 0)) return -1;
    float root = sqrt(square);
    return c > 0 ? c / (root - b) : b > 0 ? -c / (root + b) : root - b;
}

// Where a ray runs lowest.
float lowestPoint(float altitude, float mu) { return -(PLANET + altitude) * mu; }

// A ray leaving a boundary starts a path through the air.
float seaDistance(float altitude, float mu) { return mu < 0 ? reachAltitude(altitude, mu, 0) : -1; }

// A view that meets nothing drawn ends at the sea, if it comes to it.
View toSea(View ray) {
    float sea = ray.far < FAR ? -1 : seaDistance(g.eye.z, ray.dir.z);
    if (sea >= 0) ray.far = sea;
    return ray;
}

float skyDistance(float altitude, float mu) {
    if (altitude == TOP && mu < 0) return 2 * lowestPoint(TOP, mu);
    return reachAltitude(altitude, mu, TOP);
}

// Mean of exp(-height) between two heights in scale lengths, in either direction.
float meanExponential(float a, float b) {
    float span = abs(b - a);
    return exp(-min(a, b)) * (span < 0.01 ? 1 - 0.5 * span : (1 - exp(-span)) / span);
}

struct Medium {
    float3 rayleigh;
    float mie;
    float3 haze; // Scattered by the haze that lies over the land around the camera.
    float drops;
    float3 extinction;
    float3 scattered() { return rayleigh + mie + haze + drops; }
};

// Haze thins above the land. Its fine droplets favour blue. Salt that breaking waves lift off the sea takes all colours alike. Both swell
// in damp air, which nears saturation towards the base of the clouds and is dry again within HAZE_LID above it.
static const float HAZE_DEEP = 2000, HAZE_LID = 300;
static const float3 HAZE_COLOUR = float3(0.70, 1.00, 1.28);
static const float AEROSOL = 4.44e-6;

// What air and ozone take from the red of a screen, which spans orange to deep red, is fitted to a sky worked out at every wavelength. Ozone
// takes most from orange, and so keeps twilight blue.
static const float3 RAYLEIGH = float3(6.7, 13.558, 33.1) * 1e-6, OZONE = float3(2.55, 1.881, 0.085) * 1e-6;

// How far damp air swells what hangs in it. Seen from high up the clouds under the eye are not those of the globe in sight.
float swollen(float altitude) {
    float under = cloudBase() - altitude;
    return lerp(rsqrt(max(under, 0) / 1250 + 0.04), 1, max(aloft(), saturate(-under / HAZE_LID)));
}

float hazeFoot() { return g.landLevel * (1 - aloft()); }
float hazeAt(float altitude) { return s_veil.y * frameData[0].haze * swollen(altitude) * exp(-max(altitude - hazeFoot(), 0) / HAZE_DEEP); }

// The sum of a power of that over all heights up to one beneath the lid.
float swollenBelow(float altitude, float power) {
    float under = cloudBase() - altitude, up = 1 - 0.5 * power;
    return under > 0 ? -1250 / up * pow(under / 1250 + 0.04, up)
        : HAZE_LID / (4 * (power + 1)) * (pow(5, power + 1) - pow(5 + 4 * under / HAZE_LID, power + 1)) - 1250 / up * pow(0.04, up);
}

// The mean between two heights of what thins by a factor of e in `deep` metres over `foot` and swells by some power in damp air. A step along a
// ray can pass all the damp air at once.
float dampMean(float from, float to, float power, float foot, float deep) {
    float low = min(from, to), high = max(max(from, to), low + 1), lid = cloudBase() + HAZE_LID;
    float2 under = min(float2(low, high), lid), over = exp(-max(max(float2(low, high), lid) - foot, 0) / deep);
    float damp = (swollenBelow(under.y, power) - swollenBelow(under.x, power)) * exp(-max(0.5 * (under.x + under.y) - foot, 0) / deep);
    float dry = meanExponential(max(low - foot, 0) / deep, max(high - foot, 0) / deep);
    // A high ridge can stand over a cloud deck. Above that deck the air stays at full density as far as the foot.
    float full = max(min(high, foot) - max(low, lid), 0);
    return lerp((damp + full + deep * (over.x - over.y)) / (high - low), dry, aloft());
}

float hazeBetween(float from, float to) { return s_veil.y * frameData[0].haze * dampMean(from, to, 1, hazeFoot(), HAZE_DEEP); }

// The extinction per metre of the salt, by its depth to the zenith. The wind stirs it through the air as high as the clouds hang, and damp
// swells it more than other haze.
float saltBetween(float from, float to, float salt) {
    float deep = max(cloudBase(), 300);
    return salt / deep * dampMean(from, to, 1.5, 0, deep);
}

// Height in the scale lengths of the molecular air, clean aerosol and ozone layer.
float3 airHeights(float altitude) {
    altitude = max(altitude, 0);
    return float3(altitude / 8000, altitude / 1200, (altitude - 25000) / 15000);
}

// Integral of the triangular ozone profile, in units of its half-width.
float ozonePath(float x) {
    x = clamp(x, -1, 1);
    return x * (1 - 0.5 * abs(x));
}

// Landscapes are photographed through a polarizer and printed with the veil of the air thinned: what the camera looks through before the land is
// this share of the air's own molecules and of the haze in it. Light has to come through all of it, and so does the sky.
static const float2 THINNED = float2(0.96, 0.73);
static float2 s_veil = 1;
void lookThrough() { s_veil = lerp(THINNED, 1, aloft()); }

// What air scatters at right angles to the light is polarized, so the filter takes this share of it there.
static const float POLARIZER = 0.29;
float polarized(float cosSun) { return 1 - POLARIZER * (1 - aloft()) * (1 - cosSun * cosSun) / (1 + cosSun * cosSun); }

// The mean of the clear air between two heights.
Medium clearAir(float from, float to) {
    float3 a = airHeights(from), b = airHeights(to);
    float ozone = abs(b.z - a.z) < 0.001 ? saturate(1 - abs(a.z)) : (ozonePath(b.z) - ozonePath(a.z)) / (b.z - a.z);
    Medium result = { s_veil.x * RAYLEIGH * meanExponential(a.x, b.x), s_veil.y * AEROSOL * meanExponential(a.y, b.y), 0, 0, 0 };
    result.extinction = result.rayleigh + result.mie + OZONE * ozone;
    return result;
}

// That of all the air. `drops` is the extinction per metre of salt, mist, rain and snow, which take all colours alike.
Medium medium(float from, float to, float drops) {
    Medium clear = clearAir(from, to);
    float3 haze = HAZE_COLOUR * hazeBetween(from, to);
    Medium result = { clear.rayleigh, 0.9 * clear.mie, haze * frameData[0].hazeTint, drops, clear.extinction + haze + drops };
    return result;
}

[ForceInline]
float horizonCosine(float altitude) {
    return -sqrt(altitude * (2 * PLANET + altitude)) / (PLANET + altitude);
}

float3 sunlight(float altitude, float muSun) {
    altitude = max(altitude, 0);
    if (altitude > TOP) {
        // Follow the sun's ray back to where it leaves the air, if it has met any.
        float r = (PLANET + altitude) / (PLANET + TOP), across = r * r * (1 - muSun * muSun);
        if (muSun >= 0 || across >= 1) return 1;
        muSun = -sqrt(1 - across);
        altitude = TOP;
    }
    float horizon = horizonCosine(altitude);
    return muSun < horizon ? 0 : transmittance.SampleLevel(
        texelUV(float2(sqrt((muSun - horizon) / (1 - horizon)), sqrt(altitude / TOP)), TRANSMITTANCE), 0
    ).rgb;
}

// How high the sun stands over a point at distance d along a ray and at `height`, for the vertical there is another than at its start.
float sunAlong(float altitude, float muSun, float cosSun, float d, float height) {
    return ((PLANET + altitude) * muSun + d * cosSun) / (PLANET + height);
}

// How far along a ray a share of its steps has come. They gather where it runs lowest, in the densest air.
float stepEnd(float start, float lowest, float end, float share) {
    float turn = (lowest - start) / max(end - start, 1e-3); // A ray that leaves the air at once has no length.
    bool falling = share <= turn;
    float left = falling ? 1 - share / turn : (share - turn) / (1 - turn);
    return lowest + (falling ? start - lowest : end - lowest) * left * left;
}

[shader("fragment")]
float4 transmittanceFragment(float4 position : SV_Position) : SV_Target {
    float2 uv = untexel(position, TRANSMITTANCE);
    float altitude = uv.y * uv.y * TOP;
    float horizon = horizonCosine(altitude);
    float mu = horizon + (1 - horizon) * uv.x * uv.x;
    float end = skyDistance(altitude, mu), lowest = clamp(lowestPoint(altitude, mu), 0, end), t = 0, from = altitude;
    float3 opticalDepth = 0;
    for (int i = 1; i <= 24; i++) {
        float next = stepEnd(0, lowest, end, i / 24.0), to = rayAltitude(altitude, next, mu);
        opticalDepth += medium(from, to, saltBetween(from, to, frameData[0].salt)).extinction * (next - t);
        t = next;
        from = to;
    }
    return float4(exp(-opticalDepth), 1);
}

[shader("fragment")]
float4 scatteredFragment(float4 position : SV_Position) : SV_Target {
    float2 uv = untexel(position, TABLE);
    float altitude = uv.y * uv.y * TOP;
    float muSun = tableSun(uv.x);
    if (uv.x <= 0) return float4(0, 0, 0, 1);
    float3 scatteredLight = 0;
    float3 scatterFraction = 0;
    // Bins of the cosine to the zenith, each of the same weight. Where the view is long it matters which way it goes: at dusk most of the light
    // comes from far off, where the sun is still up.
    const int RISES = 8;
    for (int k = 0; k < RISES; k++) {
        float mu = 1 - (k + 0.5) * (2.0 / RISES);
        int ways = abs(mu) < 0.3 ? 4 : 1;
        float ground = seaDistance(altitude, mu);
        float end = ground >= 0 ? ground : skyDistance(altitude, mu), lowest = clamp(lowestPoint(altitude, mu), 0, end);
        for (int w = 0; w < ways; w++) {
            float cosSun = mu * muSun + sqrt((1 - mu * mu) * (1 - muSun * muSun)) * cos((w + 0.5) * PI / ways), t = 0, from = altitude;
            float3 through = 1.0 / (RISES * ways);
            for (int i = 1; i <= 12; i++) {
                float next = stepEnd(0, lowest, end, i / 12.0), dt = next - t, d = 0.5 * (t + next), height = rayAltitude(altitude, d, mu), to = rayAltitude(altitude, next, mu);
                Medium m = medium(from, to, saltBetween(from, to, frameData[0].salt));
                t = next;
                from = to;
                float3 transmission = exp(-m.extinction * dt);
                float3 path = through * (1 - transmission) / m.extinction;
                scatteredLight += path * m.scattered() * sunlight(height, sunAlong(altitude, muSun, cosSun, d, height)) / (4 * PI);
                scatterFraction += path * m.scattered();
                through *= transmission;
            }
            float rise = sunAlong(altitude, muSun, cosSun, ground, 0);
            if (ground >= 0) scatteredLight += through * sunlight(0, rise) * saturate(rise) * 0.12 / PI;
        }
    }
    return rootOf(scatteredLight / (1 - scatterFraction));
}

// What the low sheet does to the air beneath it.
struct Shelter {
    float share = 0; // Of the sky over a place that it covers.
    float3 glow = 0; // The light that it lets down there, as the air sends it on: radiance per unit of the lamp's.
    float drops = 0; // The extinction per metre of the salt there, of its mist, and of the rain and snow from it.
    float3 dusk = 0; // The light that the air there sends on of the afterglow, by the same measure.
};

// What the lamp lacks of the Sun, whose last light goes on beside that of the Moon.
float3 afterglow() { return SUN - (g.lamp.w > 0 ? 0 : g.lamp.rgb); }
float3 duskAir(float altitude) { return afterglow().x > 0 ? afterglow() * lightIn(scattered, altitude, g.day.z) / g.lamp.rgb : 0; }

struct Air {
    float3 light; // In-scattered light per unit of the lamp's.
    float3 through;
};

float3 airRadiance(Air path) {
    return g.lamp.rgb * path.light + DARK * (1 - path.through);
}

// Rayleigh, clean air's aerosol, haze with its glow around the sun, and drops, which send little back towards it.
float4 scatteringPhase(float cosSun) {
    float angular = 1 + cosSun * cosSun;
    float rayleigh = 3 / (16 * PI) * angular;
    float mie = 3 / (8 * PI) * 0.36 * angular / (2.64 * pow(1.64 - 1.6 * cosSun, 1.5));
    float drops = hgPhase(cosSun, 0.72);
    return float4(rayleigh, mie, lerp(1 / (4 * PI), drops, 0.64), drops);
}

float4 filteredPhase(float cosSun) { return scatteringPhase(cosSun) * float4(polarized(cosSun), 1, 1, 1); }

// A step through the air between two heights, lit as at `altitude`.
void airStep(float from, float to, float altitude, float dt, float muSun, float4 phase, inout Air path, float beam, Shelter deck) {
    Medium m = medium(from, to, deck.drops);
    float3 transmission = exp(-m.extinction * dt);
    float3 direct = beam * sunlight(altitude, muSun) * (m.rayleigh * phase.x + m.mie * phase.y + m.haze * phase.z + m.drops * phase.w);
    float3 indirect = lerp(lightIn(scattered, altitude, muSun) + deck.dusk, deck.glow, deck.share) * m.scattered();
    path.light += path.through * (direct + indirect) * (1 - transmission) / m.extinction;
    path.through *= transmission;
}

Air integrateAir(float altitude, float mu, float far, float muSun, float cosSun, float4 phase, int steps, float start) {
    Air path = { 0, 1 };
    float lowest = lowestPoint(altitude, mu), end = skyDistance(altitude, mu);
    if (altitude > TOP) {
        if (end < 0) return path;
        start = end;
        end = 2 * lowest - start;
    }
    float ground = seaDistance(altitude, mu);
    end = min(min(end, far), ground >= 0 ? ground : FAR);
    if (end <= start) return path;

    lowest = clamp(lowest, start, end);
    float t = start, from = rayAltitude(altitude, start, mu);
    for (int i = 1; i <= steps; i++) {
        float next = stepEnd(start, lowest, end, float(i) / steps);
        float d = lerp(t, next, next <= lowest ? 0.6 : 0.4), height = rayAltitude(altitude, d, mu), to = rayAltitude(altitude, next, mu);
        Shelter open = {};
        open.drops = saltBetween(from, to, frameData[0].salt);
        airStep(from, to, height, next - t, sunAlong(altitude, muSun, cosSun, d, height), phase, path, 1, open);
        t = next;
        from = to;
    }
    return path;
}

Air air(float altitude, float mu, float far, float muSun, float cosSun, int steps, float start = 0) {
    return integrateAir(altitude, mu, far, muSun, cosSun, scatteringPhase(cosSun), steps, start);
}

// The light of the sky on level ground.
float3 skylightBy(float altitude, float muSun) {
    if (muSun <= -0.25) return 0;
    float3 sum = 0;
    // All azimuths share one column of air. Average their phases before marching it.
    for (int k = 0; k < 8; k++) {
        float mu = sqrt((k + 0.5) / 8);
        float spread = sqrt((1 - mu * mu) * (1 - muSun * muSun));
        float4 phase = 0;
        [unroll] for (int i = 0; i < 8; i++)
            phase += scatteringPhase(mu * muSun + spread * cos((i + 0.5) * PI / 8));
        sum += integrateAir(altitude, mu, FAR, muSun, mu * muSun, phase / 8, 16, 0).light;
    }
    return sum * PI / 8;
}

[shader("fragment")]
float4 skylightFragment(float4 position : SV_Position) : SV_Target {
    float2 uv = untexel(position, TABLE);
    float altitude = uv.y * uv.y * TOP;
    float3 light = skylightBy(altitude, tableSun(uv.x));
    if (afterglow().x > 0) light += afterglow() / g.lamp.rgb * skylightBy(altitude, g.day.z);
    return rootOf(light);
}

// Sky-view coordinates are the azimuth from the lamp and the signed square root of the elevation over the horizon, which sinks below
// the level as the eye climbs.
float skyDip() { return asin(horizonCosine(clamp(g.eye.z, 1.0, TOP))); }
float2 lampWay() { return length(g.sun.xy) > 1e-4 ? normalize(g.sun.xy) : float2(1, 0); }

[shader("fragment")]
float4 skyViewFragment(float4 position : SV_Position) : SV_Target {
    float2 uv = untexel(position, SKY_VIEW);
    float y = uv.y * 2.0 - 1.0, dip = skyDip();
    float elevation = dip + y * abs(y) * (PI * 0.5 - sign(y) * dip), altitude = clamp(g.eye.z, 1.0, TOP);
    float3 dir = float3(cos(elevation) * cmul(lampWay(), unitVector((2 * uv.x - 1) * PI)), sin(elevation));
    Air path = air(altitude, dir.z, FAR, g.sun.z, dot(dir, g.sun), 24);
    float through = luma(path.through);
    float3 radiance = airRadiance(path) + through * airglow(dir.z);
    if (afterglow().x > 0) radiance += afterglow() * air(altitude, dir.z, FAR, g.day.z, dot(dir, g.day.xyz), 24).light;
    return float4(radiance, through);
}

float4 sampleSkyView(float3 dir) {
    float dip = skyDip(), over = asin(clamp(dir.z, -1.0, 1.0)) - dip;
    float2 way = lampWay(), turn = float2(dot(way, dir.xy), way.x * dir.y - way.y * dir.x);
    float y = 0.5 + 0.5 * sign(over) * sqrt(abs(over) / (PI * 0.5 - sign(over) * dip));
    return skyView.SampleLevel(texelUV(float2(0.5 + atan2(turn.y, turn.x + 1e-9) / (2 * PI), y), SKY_VIEW), 0);
}

float aerialRange(uint z) {
    float f = float(z) / (LAYOUT_AERIAL_SIDE - 1);
    return AERIAL_MAX * f * f;
}

// The sunlight that the relief leaves to the air above a place.
float reliefSun(float2 xy, float altitude) {
    Raster r = underfoot(float3(xy, 0));
    float lift = altitude - footing(r).z;
    return raisedSun(r, lift, softlyOpenAt(r.lattice, r.layer));
}

// The radiance of thick haze along a ray, beneath a sheet of some optical depth. It sends most light on the way that it came, so it shows
// the more of the sheet the higher one looks.
float3 deckGlow(float depth, float altitude, float rise, float3 dir) {
    float3 lean = frameData[0].skyEast * dir.x + frameData[0].skyNorth * dir.y;
    return underSheet(daylight(altitude, rise), depth) * max(0.15 + 0.2 * dir.z + 0.22 * lean, 0.03);
}

// Mist hangs about the base of the low sheet and thins by a factor of e in MIST_DEEP metres. This is its extinction per metre.
static const float MIST = 0.0005, MIST_DEEP = 50;

// Damp air lies in banks a kilometre wide: how much of it hangs at a place, 1 on average.
float damper(CloudSpot s) { return 2.8 * smoothstep(0.45, 0.72, skyNoise(s, 4096, float3(0.279, 0.236, 0.543)).z); }

// The depth to the zenith of the salt over open sea for each metre a second of the wind, in dry air. Swollen, that is about the 0.0047 that
// ships measure there.
static const float SALT = 2e-3;

// That of a place, `damp` times as much as in even air: what the waves lift there, which falls out within some kilometres of a shore, and a
// fifth that travels on.
float saltOver(Coast c, float damp) {
    if (g.coasts[COASTS - 1].z <= 0) return 0; // Nobody knows yet where the sea is.
    float ashore = min(c.off, 0);
    return SALT * length(g.wind) * nearLand() * lerp(exp(ashore / 20000), c.wind * exp(ashore / 1500) * damp, 0.8);
}

// The extinction per metre of the mist that damp air from the sea sheds once it has come over land which reaches up to the clouds: about and
// beneath the lowest rags of those, in the tracts that hold most of them.
float hillMist(float2 xy, float altitude) {
    float base = cloudBase() + hangs(xy), under = base - altitude, damp = smoothstep(110, 210, under) * smoothstep(650, 350, under);
    if (damp <= 0) return 0;
    float4 crossed = reliefAbout(sheetOf(xy - 900 * windward()));
    return 0.00056 * damp * smoothstep(0, 60, crossed.w) * smoothstep(340, 140, base - crossed.z) * (0.3 + 1.4 * saturate(0.5 + 4 * dampTract(worldAt(float3(xy, altitude - g.eye.z)))));
}
// How much of it the shore leaves: none where the wind comes in off the open sea, and little far inland.
float mistyAir(Coast c) { return (1 - c.wind * exp(min(c.off, 0) / 300)) * lerp(0.2, 1, exp(min(c.off, 0) / 20000)); }

// The altitude by which air is lit: from beneath the sheet hides what lies above its base, and a slice that crosses that must not shine.
float litAltitude(float2 xy, float altitude) {
    float base = cloudBase() + hangs(xy);
    return g.weatherOn > 0 && g.eye.z < base ? min(altitude, base) : altitude;
}

Shelter shelterAt(float2 xy, float altitude, float rise, float3 dir) {
    Shelter s = {};
    float base = cloudBase() + hangs(xy), over = altitude - base;
    altitude = litAltitude(xy, altitude);
    if (g.weatherOn <= 0 || altitude >= base + 300) return s;
    Conditions c = weatherAt(xy);
    s.share = c.cloud * saturate((base + 300 - altitude) / 300);
    if (s.share <= 0) return s;
    s.glow = deckGlow(sheetAbout(xy, altitude, c), altitude, rise, dir) / g.lamp.rgb;
    float2 fall = falling(xy, altitude, c.rain);
    s.drops = s.share * MIST * exp(-abs(over) / MIST_DEEP) + fall.x;
    // Snow has white ground to light it besides.
    s.glow *= 1 + 0.5 * fall.y;
    return s;
}

// Each thread integrates one view ray through the shadows of clouds and relief.
[shader("compute")]
[numthreads(LAYOUT_VOLUME_GROUP, LAYOUT_VOLUME_GROUP, 1)]
void aerialCompute(uint3 id : SV_DispatchThreadID) {
    float3 dir = normalize(screenRay((float2(id.xy) + 0.5) / LAYOUT_AERIAL_SIDE));
    Air path = { 0, 1 };
    float altitude = clamp(g.eye.z, 0.0, TOP);
    float ground = seaDistance(altitude, dir.z);
    float t = 0, from = altitude;
    float hazePath = 0;
    float cosSun = dot(dir, g.sun);
    float4 phase = filteredPhase(cosSun);
    lookThrough();
    aerialOut[uint3(id.xy, 0)] = 0;
    for (uint z = 1; z < LAYOUT_AERIAL_SIDE; z++) {
        float next = aerialRange(z);
        float dt = next - t, to = max(rayAltitude(altitude, next, dir.z), 0);
        // Under the sea the air goes on as it is at its level, for a surface between two slices takes from both.
        float d = 0.5 * (t + (ground < 0 ? next : clamp(ground, t, next)));
        float height = max(rayAltitude(altitude, d, dir.z), 0);
        if (height <= TOP) {
            float2 at = dir.xy * d;
            // Its cells are too wide for the shadow of a single cloud far off, and hold parts of others.
            float beam = 0;
            [loop] for (int k = 0; k < 16; k++) {
                float between = lerp(t, next, (k + 0.5) / 16);
                float3 aside = normalize(screenRay((float2(id.xy) + 0.25 + 0.5 * float2(k & 1, k >> 1 & 1)) / LAYOUT_AERIAL_SIDE));
                beam += exp(-cloudDepth(aside.xy * between, litAltitude(aside.xy * between, max(rayAltitude(altitude, between, aside.z), 0)), 0.5)) / 16;
            }
            // The edge of a mountain's shadow runs through many of them.
            float open = 0;
            [loop] for (int k = 0; k < 4 && beam > 0.0004; k++) {
                float3 aside = normalize(screenRay((float2(id.xy) + 0.5 + 1.6 * (float2(frac(0.755 * k + 0.1), (k + 0.5) / 4) - 0.5)) / LAYOUT_AERIAL_SIDE));
                float between = lerp(t, next, frac(0.57 * k + 0.3));
                open += reliefSun(aside.xy * between, max(rayAltitude(altitude, between, aside.z), 0)) / 4;
            }
            beam *= open;
            float rise = sunAlong(altitude, g.sun.z, cosSun, d, height);
            Shelter deck = shelterAt(at, height, rise, dir);
            deck.dusk = duskAir(height);
            Coast coast = coastAt(at);
            // The banks of it stand some way off: about the eye it would only take the colours of the ground.
            float misty = 0.5 * deck.share * mistyAir(coast) * smoothstep(400, 2000, d);
            // A slice is as deep as the hills are wide.
            [unroll] for (int j = 0; j < 2 && misty > 0; j++) {
                float between = lerp(t, next, 0.25 + 0.5 * j);
                deck.drops += misty * hillMist(dir.xy * between, rayAltitude(altitude, between, dir.z));
            }
            // Past the reach of the maps the salt is what hangs about the eye. The damper air beneath a sheet swells it to twice as much.
            deck.drops += (1 + deck.share) * saltBetween(from, to, lerp(saltOver(coast, damper(spotAt(at, 0))), frameData[0].salt, smoothstep(16000, 48000, d)));
            airStep(from, to, height, dt, rise, phase, path, beam, deck);
            hazePath += (hazeBetween(from, to) + deck.drops) * dt;
        }
        aerialOut[uint3(id.xy, z)] = float4(airRadiance(path), hazePath);
        t = next;
        from = to;
    }
}

struct Aerial {
    float3 radiance;
    float3 through;
};

Aerial sampleAerial(float2 uv, float3 dir, float far) {
    float d = min(far, AERIAL_MAX);
    // The slices are quadratic in distance. Interpolate in metres so a
    // foreground surface only receives its share of the first 67 m of air.
    float index = sqrt(saturate(d / AERIAL_MAX)) * (LAYOUT_AERIAL_SIDE - 1);
    float first = floor(index);
    float slice = (first + (index * index - first * first) / (2 * first + 1) + 0.5) / LAYOUT_AERIAL_SIDE;
    float4 sample = aerial.SampleLevel(float3(uv, slice), 0);
    // Integrate the dry column between the endpoints. The volume stores the optical depth of the haze and of the drops in it, which the haze
    // half way tells apart.
    float haze = min(hazeAt(rayAltitude(g.eye.z, 0.5 * d, dir.z)) * d, sample.a);
    Aerial result = { sample.rgb, exp(-clearAir(g.eye.z, rayAltitude(g.eye.z, d, dir.z)).extinction * d - (sample.a - haze) - HAZE_COLOUR * haze) };
    return result;
}

Aerial cameraAir(float2 uv, float3 dir, float far, float cosSun, int steps) {
    Aerial result = { 0, 1 };
    lookThrough();
    if (g.eye.z <= TOP) result = sampleAerial(uv, dir, far);
    // Keep the shadowed foreground when a cloud or ridge crosses the last slice.
    if (g.eye.z > TOP || far > AERIAL_MAX) {
        Air tail = integrateAir(g.eye.z, dir.z, far, g.sun.z, cosSun, filteredPhase(cosSun), steps, AERIAL_MAX);
        if (g.eye.z <= TOP) {
            // Beneath a sheet there the sun does not light it.
            float height = rayAltitude(g.eye.z, AERIAL_MAX, dir.z);
            Shelter deck = shelterAt(dir.xy * AERIAL_MAX, height, sunAlong(g.eye.z, g.sun.z, cosSun, AERIAL_MAX, height), dir);
            tail.light = lerp(tail.light + (1 - tail.through) * duskAir(height), (1 - tail.through) * deck.glow, deck.share);
        }
        result.radiance += result.through * airRadiance(tail);
        result.through *= tail.through;
    }
    s_veil = 1;
    return result;
}
