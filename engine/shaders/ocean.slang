implementing orogen;

// The open sea as the sum of all its waves, by Fourier transform. The swell has a band of its own. Those of the wind each fill a tile with
// their wavelengths and begin where the one before ends, so none is counted twice. The spectrum is read from the wind of the moment while
// every wave keeps its phase, so a sea rises and turns without a jump.

static const uint SEA_SIDE = LAYOUT_SEA_SIDE, SEA_BANDS = LAYOUT_SEA_BANDS;
static const uint SEA_PAIRS = SEA_SIDE / 2, SWELL = 0;
// Metres across the tile of each band.
static const float SEA_TILES[SEA_BANDS] = {
    LAYOUT_DETAIL_PERIOD / LAYOUT_SEA_REPEATS_0, LAYOUT_DETAIL_PERIOD / LAYOUT_SEA_REPEATS_1, LAYOUT_DETAIL_PERIOD / LAYOUT_SEA_REPEATS_2,
    LAYOUT_DETAIL_PERIOD / LAYOUT_SEA_REPEATS_3, LAYOUT_DETAIL_PERIOD / LAYOUT_SEA_REPEATS_4
};
static const float SEA_FIRST = 6, SEA_LAST = 110; // Waves along a tile at which a band begins, and where the last one ends.
static const float SEA_FETCH = 60000; // Metres that the wind has run over the water.
static const float SEA_CHOP = 1.15; // How far crests are drawn together.
static const float FOAM_DRIFT = 1.0 / 32; // Fraction of the wind speed. The drift wraps on a whole sea tile.

// Four complex fields of each mode, then of each point: east and north shift with height and east slope, and north slope with the
// stretch of the surface east, north and across.
struct SeaCell { float4 a, b; };
[[vk::binding(BIND_SEA_MODES, 0)]] RWStructuredBuffer<SeaCell> seaModes;
// Slope, the mean square of the slope, and foam. The coarser levels of the third tell how rough a pixel is.
[[vk::binding(BIND_SEA_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2DArray<float4> seaOut;
[[vk::binding(BIND_SEA, 0)]] Sampler2DArray<float4> seaMap;
[[vk::binding(BIND_SEA_LIFT_OUT, 0)]]
[[vk::image_format("r16f")]]
RWTexture2DArray<float> seaLiftOut;
[[vk::binding(BIND_SEA_LIFT, 0)]] Sampler2DArray<float> seaLift;

[[vk::binding(BIND_CAUSTIC_SUM, 0)]]
[[vk::image_format("r32ui")]]
RWTexture2DArray<uint> causticSum;
[[vk::binding(BIND_CAUSTIC_OUT, 0)]]
[[vk::image_format("r16f")]]
RWTexture2DArray<float> causticOut;
[[vk::binding(BIND_CAUSTIC, 0)]] Sampler2DArray<float> causticMap;

// Gravity, and surface tension from a few centimetres down.
float seaPace(float q) { return sqrt(GRAVITY * q * (1 + q * q / (370.0 * 370))); }

float seaWind() { return max(length(g.wind), 1.5); }

// How far all waves have sunk into the roughness of the water for a pixel so wide, and the speed of the wind over it, which is then
// that of the place.
float seaBlur(float pixel) { return smoothstep(16, 64, pixel); }
float windOver(float2 xy, float pixel) {
    float wind = length(g.wind), blur = seaBlur(pixel);
    return blur > 0 ? lerp(wind, length(weatherTexel(xy, 2).xy - 0.5) * (2 * LAYOUT_WEATHER_WIND), blur) : wind;
}

// What a far storm has sent runs its own way: with the trades in the tropics, and with the west winds past them, where the storms are, most
// of all in winter. Only a wind that has blown for long turns it.
struct Swell {
    float2 way;
    float high, q; // The root mean square of its height, and the wave number of its peak.
};

Swell swellOf() {
    float3 pole = g.stars[2].xyz;
    float2 north = flatDirection(pole), belt = unitVector(0.308 - PI * smoothstep(0.65, 0.35, abs(pole.z)));
    belt.y *= clamp(20 * pole.z, -1, 1);
    float west = smoothstep(0.35, 0.75, abs(pole.z));
    Swell s;
    s.way = normalize(belt.x * float2(north.y, -north.x) + belt.y * north + 0.2 * g.wind);
    s.high = lerp(0.35, 0.72, west) * (1 - 0.9 * dot(g.day.xyz, pole) * pole.z);
    s.q = lerp(0.060, 0.045, west);
    return s;
}

// Height variance travelling with and against a wave vector.
float2 swellEnergy(float2 dir, float q) {
    Swell s = swellOf();
    float off = log(q / s.q) / 0.24, turn = acos(clamp(dot(dir, s.way), -1, 1));
    float2 angle = float2(turn, PI - turn) / 0.28;
    return s.high * s.high * exp(-0.5 * (off * off + angle * angle)) / (2 * PI * 0.24 * 0.28 * q * q);
}

// Of the wind both ways share the same JONSWAP spectrum.
float2 seaEnergy(float2 dir, float q, float pace) {
    float wind = seaWind();
    float quick = GRAVITY * (1 + 3 * q * q / (370.0 * 370)) / (2 * pace);
    float peak = 22 * pow(GRAVITY * GRAVITY / (wind * SEA_FETCH), 1.0 / 3), ratio = pace / peak;
    float alpha = 0.076 * pow(wind * wind / (SEA_FETCH * GRAVITY), 0.22);
    float width = ratio <= 1 ? 0.07 : 0.09, bump = exp(-(ratio - 1) * (ratio - 1) / (2 * width * width));
    float energy = alpha * GRAVITY * GRAVITY * pow(pace, -5) * exp(-1.25 * pow(ratio, -4)) * pow(3.3, bump);
    float narrow = ratio <= 1 ? 6.97 * pow(ratio, 4.06) : 9.77 * pow(ratio, -2.33 - 1.45 * (wind * peak / GRAVITY - 1.17));
    narrow = clamp(narrow, 0.3, 60);
    float2 way = g.wind / max(length(g.wind), 1e-3);
    float2 spread = (0.5 * sqrt(narrow) + 0.0625 / sqrt(narrow)) / sqrt(PI)
                  * pow(max(0.5 + float2(0.5, -0.5) * dot(dir, way), 1e-6), narrow);
    return energy * spread * quick / q;
}

float2 seaSeed(int2 n, uint band) {
    uint seed = hash(cellHash(n) + band * 7919);
    return sqrt(-2 * log(1 - unit16(seed))) * unitVector(2 * PI * unit16(seed >> 16));
}

float2 quarter(float2 a) { return float2(-a.y, a.x); }
// Two transforms of real fields in one.
float2 paired(float2 a, float2 b) { return a + quarter(b); }

// The first of the bands that a pass works on.
[[vk::push_constant]] ConstantBuffer<uint> seaBegin;

uint seaCell(uint2 at, uint band) { return (band * SEA_SIDE + at.y) * SEA_SIDE + at.x; }

SeaCell seaMode(int2 n, uint band) {
    float cell = 2 * PI / SEA_TILES[band], q = length(float2(n)) * cell;
    float from = band <= SWELL + 1 ? 0.5 * cell : SEA_FIRST * cell;
    float to = band == SWELL || band + 1 == SEA_BANDS ? SEA_LAST * cell : SEA_FIRST * 2 * PI / SEA_TILES[band + 1];
    if (q < from || q >= to) return (SeaCell)0;
    float2 k = n * cell;
    float pace = seaPace(q);
    float2 gain = 0.5 * cell * sqrt(band == SWELL ? swellEnergy(k / q, q) : seaEnergy(k / q, q, pace));
    // Whole cycles in the period of the animation, so that its clock can wrap.
    float cycles = round(pace * (ANIMATION_PERIOD / (2 * PI)));
    float2 way = unitVector(-2 * PI * frac(cycles * (g.time / ANIMATION_PERIOD)));
    float2 h = cmul(seaSeed(n, band) * gain.x, way) + cmul(seaSeed(-n, band) * gain.y, way) * float2(1, -1);
    float2 ih = quarter(h);
    float stretch = -SEA_CHOP / q;
    SeaCell mode;
    mode.a = float4(paired(ih * k.x, ih * k.y) * -stretch, paired(h, ih * k.x));
    mode.b = float4(paired(ih * k.y, h * (stretch * k.x * k.x)), paired(h * (stretch * k.y * k.y), h * (stretch * k.x * k.y)));
    return mode;
}

groupshared float4 s_lineA[2][LAYOUT_SEA_SIDE], s_lineB[2][LAYOUT_SEA_SIDE];

// One butterfly per lane. Only the handover between stages goes through shared memory.
void transformLine(uint lane, inout SeaCell lo, inout SeaCell hi) {
    uint page = 0;
    [unroll] for (uint half = 1; half < SEA_SIDE; half *= 2) {
        uint j = lane & (half - 1);
        float2 way = unitVector(PI * j / half);
        float4 a = float4(cmul(way, hi.a.xy), cmul(way, hi.a.zw));
        float4 b = float4(cmul(way, hi.b.xy), cmul(way, hi.b.zw));
        hi.a = lo.a - a;
        hi.b = lo.b - b;
        lo.a += a;
        lo.b += b;
        if (half < SEA_PAIRS) {
            uint first = 2 * lane - j;
            s_lineA[page][first] = lo.a;
            s_lineA[page][first + half] = hi.a;
            s_lineB[page][first] = lo.b;
            s_lineB[page][first + half] = hi.b;
            GroupMemoryBarrierWithGroupSync();
            lo.a = s_lineA[page][lane];
            hi.a = s_lineA[page][lane + SEA_PAIRS];
            lo.b = s_lineB[page][lane];
            hi.b = s_lineB[page][lane + SEA_PAIRS];
            page = 1 - page;
        }
    }
}

[shader("compute")]
[numthreads(SEA_PAIRS, 1, 1)]
void raiseSea(uint3 id : SV_DispatchThreadID) {
    uint band = id.z + seaBegin, place = seaCell(id.xy, band);
    int2 n = int2(id.xy);
    if (id.y >= SEA_PAIRS) n.y -= int(SEA_SIDE);
    SeaCell lo = seaMode(n, band), hi = seaMode(n - int2(SEA_PAIRS, 0), band);
    transformLine(id.x, lo, hi);
    seaModes[place] = lo;
    seaModes[place + SEA_PAIRS] = hi;
}

[shader("compute")]
[numthreads(1, SEA_PAIRS, 1)]
void crossSea(uint3 id : SV_DispatchThreadID) {
    uint band = id.z + seaBegin;
    uint place = seaCell(id.xy, band), other = place + SEA_SIDE * SEA_PAIRS;
    SeaCell lo = seaModes[place], hi = seaModes[other];
    transformLine(id.y, lo, hi);
    seaModes[place] = lo;
    seaModes[other] = hi;
    // Use the height image to carry foam downwind before laySea replaces the slopes.
    if (seaBegin == 0 && band + 1 < SEA_BANDS && g.history > 0 && g.timeStep > 0) {
        float2 uv = (id.xy + 0.5) / SEA_SIDE - g.wind * (g.timeStep * FOAM_DRIFT / SEA_TILES[band]);
        seaLiftOut[id] = seaMap.SampleLevel(float3(uv, band), 0).w;
        seaLiftOut[id + uint3(0, SEA_PAIRS, 0)] = seaMap.SampleLevel(float3(uv + float2(0, 0.5), band), 0).w;
    }
}

// The fields of a band at a place in texels.
SeaCell seaField(float2 p, uint band) {
    int2 low = int2(floor(p));
    float4 weights = bilinearWeights(p - low);
    SeaCell sum = { 0, 0 };
    [unroll] for (int i = 0; i < 4; i++) {
        SeaCell cell = seaModes[seaCell(uint2(low + int2(i & 1, i >> 1)) & (SEA_SIDE - 1), band)];
        sum.a += weights[i] * cell.a;
        sum.b += weights[i] * cell.b;
    }
    return sum;
}

// Crests draw the water together, so what stands over a place began beside it. Finding that here, once for each texel, saves it for
// every pixel that looks.
[shader("compute")]
[numthreads(8, 8, 1)]
void laySea(uint3 id : SV_DispatchThreadID) {
    id.z = id.z + uint(seaBegin);
    uint band = id.z;
    float scale = SEA_SIDE / SEA_TILES[band];
    float2 from = id.xy - seaModes[seaCell(id.xy, band)].a.xy * scale;
    [unroll] for (int i = 0; i < 2; i++) from = id.xy - seaField(from, band).a.xy * scale;
    SeaCell cell = seaField(from, band);
    float2 slope = float2(cell.a.w, cell.b.x), stretch = 1 + cell.b.yz;
    float across = cell.b.w, area = stretch.x * stretch.y - across * across;
    slope = float2(stretch.y * slope.x - across * slope.y, stretch.x * slope.y - across * slope.x) / max(area, 0.3);
    slope *= min(1, 1.1 / max(length(slope), 1e-4));
    // Where the surface folds over itself it breaks, and the foam outlives the crest.
    // A gale blows the steep shoulders off long waves before the surface folds.
    float windSea = smoothstep(9, 26, seaWind());
    float comb = windSea * (band == 2 ? 0.60 : band == 3 ? 0.46 : 0.12);
    float broken = band == SWELL ? 0 : smoothstep(0.62 + 0.30 * comb, 0.20 + 0.38 * comb, area);
    bool lifted = seaBegin == 0 && band + 1 < SEA_BANDS;
    if (g.history > 0) {
        float left = lifted && g.timeStep > 0 ? seaLiftOut[id] : seaOut[id].w;
        broken = max(broken, left * exp(-g.timeStep * (0.5 * max(band, 1) - 0.22)));
    }
    seaOut[id] = float4(slope, dot(slope, slope), broken);
    if (lifted) seaLiftOut[id] = cell.a.z;
}

// Foam as the eddies of a sea leave it, on sheets that repeat. The first is a net of threads round clear water: each value is the share of the
// water that foam still covers when it gives way there, beside its square, by which a coarser level tells how far it strays. The other holds
// threads of old foam, over so many metres, and the bubbles about them.
static const uint FOAM_NET = 0, FOAM_THREADS = 1;
static const float THREADS_TILE = 512;
[[vk::binding(BIND_FOAM_OUT, 0)]]
[[vk::image_format("rg16f")]]
RWTexture2DArray<float2> foamOut;
[[vk::binding(BIND_FOAM, 0)]] Sampler2DArray<float2> foamSheets;

// Two numbers in each cell of a lattice that repeats.
float2 latticeSpot(int2 cell, int side, uint salt) { return unpackSeed(hash(cellHash((cell + side) % side) + salt)).xy; }

// Where eddies had a place of the sheet: so many waves of a stream function of each of three lengths, by the share of the sheet that each moves it.
// `turn` moves their phases on.
float2 stirredFrom(float2 uv, uint waves, float3 lengths, float3 paces, uint salt = 0, float turn = 0) {
    float2 by = 0;
    for (uint k = 0; k < 3 * waves; k++) {
        float3 seed = unpackSeed(hash(k + salt));
        float2 wave = round(lengths[k / waves] * unitVector(2 * PI * seed.x));
        by += quarter(wave) * (paces[k / waves] / length(wave) * cos(2 * PI * (dot(wave, uv) + seed.y + turn * (seed.z - 0.5))));
    }
    return uv + by;
}

// Eddies draw out wide meshes, and fine ones form anew. The finer a mesh is, the sooner its threads give way, but all lend each other some
// of their strength.
float foamNet(float2 uv) {
    static const float WEIGHTS[4] = { 0.20, 0.30, 0.32, 0.18 };
    static const int SIDES[4] = { 97, 41, 17, 7 };
    float all = 0, best = 0;
    for (int size = 0; size < 4; size++) {
        uv = stirredFrom(uv, 6, float3(2, 5, 11), float3(0.0034, 0.0027, 0.0020), 0, 0.35 * size);
        float2 p = uv * SIDES[size], nearest = 9;
        int2 cell = int2(floor(p));
        for (int k = 0; k < 25; k++) {
            int2 there = cell + int2(k % 5, k / 5) - 2;
            float far = distance(there + latticeSpot(there, SIDES[size], 7 * size + 3), p);
            nearest = far < nearest.x ? float2(far, nearest.x) : float2(nearest.x, min(nearest.y, far));
        }
        float thread = saturate(1 - (nearest.y - nearest.x) / 0.6);
        all += WEIGHTS[size] * thread;
        best = max(best, (0.55 + 0.15 * size) * thread);
    }
    return smoothstep(0.36, 0.94, 0.5 * (all + best));
}

float eddies(float2 uv, int2 sides, uint salt) {
    float sum = 0, high = 1;
    for (int k = 0; k < 4; k++, sides = sides * 12 / 5, high *= 0.31) sum += high * (wrappedNoise(uv * sides, sides, salt + k) - 0.5);
    return sum;
}

// A noise over the threads that tells where they show: from `least` of them up to all.
float shownAt(float2 uv, int2 sides, uint salt, float2 rim, float least = 0) {
    return lerp(least, 1, smoothstep(rim.x, rim.y, wrappedNoise(uv * sides, sides, salt)));
}

// Old foam gathers in threads that wind along the rims of eddies, which the swell draws out along its way, here that of `uv.x`: contours of a
// noise of two sizes, faint but for a few stretches, sharp on one side and fraying on the other. Between them it lies loose in patches. All that
// is as thick as the net then tears it, and beside it stands the share of a wider band of bubbles.
float2 foamThreads(float2 uv) {
    static const uint SEED = 101;
    static const float STEP = 0.7 / THREADS_TILE;
    static const int2 SIDES[2] = { int2(4, 9), int2(9, 20) };
    float lit = shownAt(uv, int2(24, 48), SEED + 12, float2(0.4, 0.75), 0.45) * shownAt(uv, 83, SEED + 13, float2(0.1, 0.6), 0.5);
    float2 found = 0.42 * shownAt(uv, int2(9, 17), SEED + 15, float2(0.52, 0.8)) * shownAt(uv, int2(37, 61), SEED + 16, float2(0.3, 0.75));
    for (int k = 0; k < 2; k++) {
        float level = eddies(uv, SIDES[k], SEED + 20 * k), part = lit * shownAt(uv, int2(6, 12), SEED + 11 + k, float2(0.43, 0.73) + 0.1 * k);
        float2 rise = float2(eddies(uv + float2(STEP, 0), SIDES[k], SEED + 20 * k), eddies(uv + float2(0, STEP), SIDES[k], SEED + 20 * k)) - level;
        float off = level / (length(rise) / 0.7 + 0.004);
        found = max(found, part * float2(1.5 * (off > 0 ? exp(-off / (0.6 + 1.6 * part)) : saturate(1 + 1.5 * off)), saturate(1 - abs(off) / 7)));
    }
    return found;
}

[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void layFoam(uint3 id : SV_DispatchThreadID) {
    float2 found = 0;
    if (id.z == FOAM_THREADS) {
        for (int k = 0; k < 4; k++) found += foamThreads((id.xy + 0.25 + 0.5 * float2(k & 1, k >> 1)) / LAYOUT_FOAM_SIDE) / 4;
    } else if (id.z > FOAM_THREADS) {
        found = iceSheet(id.z, (id.xy + 0.5) / LAYOUT_FOAM_SIDE);
    } else {
        found = foamNet((id.xy + 0.5) / LAYOUT_FOAM_SIDE);
        found.y *= found.y;
    }
    foamOut[id] = found;
}

// The root mean square of the height of the waves that the wind raises over the open sea, and of all waves there.
float chopHeight() { return 0.03 * seaWind(); }
float seaHeight() { return length(float2(chopHeight(), swellOf().high)); }
// That of those which reach a shore, where short ones count for less.
float heightOnShore(Coast c) { return length(float2(swellOf().high * c.swell, 0.7 * chopHeight() * c.wind)); }

// The waves at a place, by the coast around it and the bed under it: how far the swell has fallen behind along its way, the shares of the
// swell and of the waves of the wind that stand there, and the root mean square of their height.
struct Reach {
    float2 lag;
    float swell, wind, high;
};

// Metres of water that waves feel under them so far off land. They work a shore until it falls away as the distance to the power of two
// thirds (Dean's profile), which the measured bed is too coarse to show. Reefs further out stand as they are.
float workedDepth(float depth, float off) {
    float profile = 0.10 * pow(max(off, 0), 2.0 / 3) * smoothstep(400, 200, off);
    return max(max(depth, profile), 0.1);
}

// Swell grows as shallow water slows it, until the bed holds up no more.
Reach reachOf(Coast c, float depth) {
    Swell s = swellOf();
    depth = workedDepth(depth, c.off);
    float2 high = float2(s.high * c.swell * max(1, 0.7 * pow(s.q * depth, -0.25)), chopHeight() * c.wind);
    high = min(high, 0.16 * depth);
    Reach r = { s.way * c.lag, high.x / s.high, high.y / chopHeight(), length(high) };
    return r;
}

// The height of the waves that a stride of so many metres can tell.
float bandRise(float2 p, uint band, float stride) {
    float level = log2(max(stride * (SEA_SIDE / SEA_TILES[band]), 1));
    return level < 5 ? saturate(5 - level) * seaLift.SampleLevel(float3(p / SEA_TILES[band], band), level) : 0;
}

float seaRise(float2 p, Reach r, float stride) {
    float rise = r.swell * bandRise(p + r.lag, SWELL, stride);
    [unroll] for (uint i = SWELL + 1; i + 1 < SEA_BANDS; i++) rise += r.wind * bandRise(p, i, stride);
    return rise;
}

// Let geometry take the near crests, where they can stand above the horizon.
float seaMesh(float2 rel) {
    return 1 - smoothstep(72, 240, length(float3(rel, g.eye.z)));
}

// Where a line of sight that would meet the water at rest in `p` meets the waves, and how high they stand there.
float3 seaMet(float2 p, float3 view, Reach r, float strength, float pixel) {
    if (r.high * strength <= 2 * pixel) return float3(p, seaRise(p, r, pixel));
    // Shorten the reach of the waves as the footprint flattens them.
    strength *= smoothstep(2 * pixel, 3 * pixel, r.high * strength);
    float2 lean = view.xy * (strength / max(view.z, WATER_GRAZING));
    if (dot(lean, lean) < 4) {
        // From above no crest hides a trough, so a few guesses close in on the place.
        float3 met = float3(p, 0);
        [unroll] for (int k = 0; k < 3; k++) {
            met.z = seaRise(met.xy, r, pixel);
            met.xy = p + lean * met.z;
        }
        return met;
    }
    // Trace in full wave heights. Nearer crests hide the troughs behind them.
    const int STEPS = 9;
    float top = 2.4 * r.high, step = 2 * top / STEPS, stride = 0.35 * step * length(lean) + pixel, gap = 1;
    [loop] for (float h = top; h > -top; h -= step) {
        float under = h - seaRise(p + lean * h, r, stride);
        if (under <= 0) {
            h -= step * under / max(gap - under, 1e-4);
            return float3(p + lean * h, h);
        }
        gap = under;
    }
    return float3(p - lean * top, -top);
}

struct Sea {
    float2 slope;
    float rough, foam; // The variance of the slopes too fine to see, and the share of broken water.
};

// How a footprint `across` metres wide and `stretch` times as long along the view lies on the water. The maps know the roughness of what a
// wider one takes in, so six samples along the view are enough.
void footprintOn(float3 view, float across, float stretch, out float2 dx, out float2 dy) {
    float2 sight = flatDirection(view);
    dx = across * max(1, stretch / 6) * float2(-sight.y, sight.x);
    dy = across * stretch * sight;
}

// The sea at a place over such a footprint. Blurred, it is as rough as this wind makes the waves of each band: fits to the means of what
// `laySea` leaves.
Sea seaAt(float2 p, Reach r, float share[SEA_BANDS], float2 dx, float2 dy, float across, float wind) {
    // The ripples too short for the bands bring the slopes of all up to what Cox and Munk measured.
    Sea sea = { 0, 0.00002 + (0.0006 + 0.0008 * wind) * share[SEA_BANDS - 1] * share[SEA_BANDS - 1], 0 };
    Swell s = swellOf();
    float root = sqrt(wind), steep[SEA_BANDS] = { s.q * s.q * s.high * s.high, 0.0005 * wind, 0.0028 * root, 0.0030 * root, 0.0044 * root };
    float blur = seaBlur(across), far = smoothstep(0.1, 0.5, across) * (1 - blur);
    // From afar the tiles would show as a lattice, so they bend.
    if (far > 0) p += far * (160 * (noiseVolume.SampleLevel(float3(p / 2048, 0.37), 0).xy - GRAIN) + 30 * (noiseVolume.SampleLevel(float3(p / 512, 0.83), 0).xy - GRAIN));
    [unroll] for (uint i = 0; i < SEA_BANDS; i++) {
        float size = SEA_TILES[i];
        if (share[i] <= 0) continue;
        float2 at = i == SWELL ? p + r.lag : p;
        // Of waves far finer than a pixel only the means are left.
        float4 found = blur == 1 ? 0 : across > 0.4 * size ? seaMap.SampleLevel(float3(at / size, i), 16) : seaMap.SampleGrad(float3(at / size, i), dx / size, dy / size);
        found = lerp(found, float4(0, 0, steep[i], 0), blur);
        sea.slope += share[i] * found.xy;
        sea.rough += 0.5 * share[i] * share[i] * max(found.z - dot(found.xy, found.xy), 0);
        sea.foam = 1 - (1 - sea.foam) * (1 - share[i] * saturate(found.w));
    }
    return sea;
}

// One tile of sun rays, landed at six depths. Each layer doubles the reach of the slopes.
static const uint CAUSTIC_SIDE = LAYOUT_CAUSTIC_SIDE, CAUSTIC_BAND = LAYOUT_CAUSTIC_BAND;
static const float CAUSTIC_REACH = 0.0022; // Widths of the tile that a ray of the mean slope strays in the first layer.
static const uint CAUSTIC_UNIT = 1024;

[shader("compute")]
[numthreads(8, 8, 1)]
void focusLight(uint3 id : SV_DispatchThreadID) {
    float2 from = 0.5 * (id.xy + 0.5);
    float2 slope = seaMap.SampleLevel(float3(from / CAUSTIC_SIDE, CAUSTIC_BAND), 0).xy;
    float mean = seaMap.SampleLevel(float3(0.5, 0.5, CAUSTIC_BAND), 16).z;
    float depth = CAUSTIC_REACH * CAUSTIC_SIDE * rsqrt(max(mean, 1e-7)) / (1 - INV_WATER_IOR);
    // Subtract the ray through still water. At noon a rising slope bends the light towards the crest.
    float3 ray = refract(-g.sun, normalize(float3(-slope, 1)), INV_WATER_IOR);
    float2 offset = depth * (ray.xy / max(-ray.z, 0.1) + g.sun.xy * (INV_WATER_IOR / transmittedCosine(g.sun.z)));
    float flux = 1 - clamp(dot(slope, g.sun.xy) / max(g.sun.z, 0.2), -0.8, 0.8);
    [loop] for (uint layer = 0; layer < LAYOUT_CAUSTIC_LAYERS; layer++) {
        float2 to = from - 0.5 + offset;
        int2 low = int2(floor(to));
        uint4 weights = uint4(round(bilinearWeights(to - low) * (flux * CAUSTIC_UNIT)));
        [unroll] for (int i = 0; i < 4; i++)
            InterlockedAdd(causticSum[uint3(uint2(low + int2(i & 1, i >> 1)) & (CAUSTIC_SIDE - 1), layer)], weights[i]);
        offset *= 2;
    }
}

[shader("compute")]
[numthreads(8, 8, 1)]
void layCaustics(uint3 id : SV_DispatchThreadID) {
    causticOut[id] = causticSum[id] / (4.0 * CAUSTIC_UNIT);
    causticSum[id] = 0;
}

float causticOver(float2 p, float strayed, float frequency, float pixel) {
    float reach = strayed * frequency / CAUSTIC_REACH;
    float layer = min(log2(max(reach, 1)), LAYOUT_CAUSTIC_LAYERS - 1);
    float level = log2(max(pixel * CAUSTIC_SIDE * frequency, 1));
    float3 uv = float3(p * frequency, floor(layer));
    float light = causticMap.SampleLevel(uv, level);
    if (layer > uv.z) light = lerp(light, causticMap.SampleLevel(uv + float3(0, 0, 1), level), frac(layer));
    return lerp(1, light, saturate(reach));
}

// The share of the sun's light that reaches a bed through `depth` metres of water whose slopes have this root mean square. Two sizes of
// waves cross, so that no tile shows.
float caustics(float3 at, float depth, float slope, float size, float pixel) {
    if (g.sun.z <= 0.02 || depth <= 0 || slope <= 0 || pixel >= size) return 1;
    float2 p = driftAt(at).xy + g.sun.xy * (INV_WATER_IOR * depth / transmittedCosine(g.sun.z));
    float strayed = (1 - INV_WATER_IOR) * depth * slope;
    // The sun is a disc, whose image blurs the lines with depth.
    pixel = max(pixel, 2 * LAYOUT_SUN_ANGLE * INV_WATER_IOR * depth);
    // Keep the sun direction in both patterns. One extra repeat keeps their tiles from lining up.
    float light = causticOver(p, 0.8 * strayed, 1 / size, pixel) * causticOver(p, 0.6 * strayed, 2 / size + 1.0 / LAYOUT_DETAIL_PERIOD, pixel);
    return min(light, 5);
}
