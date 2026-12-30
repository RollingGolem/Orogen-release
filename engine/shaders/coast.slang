implementing orogen;

// The coast as waves meet it, in maps around the eye whose texels grow fourfold from one to the next: how far land is, how late the swell
// comes there and how much of the open sea's waves gets in. `plan_coast` in splash.c has one at a time drawn anew, wide ones first.

static const int COAST_SIDE = LAYOUT_COAST_SIDE, COASTS = LAYOUT_COASTS, COAST_AREA = COAST_SIDE * COAST_SIDE;
// What the coast does to waves changes slowly, so it is worked out for every fourth texel.
static const int LEE_SIDE = COAST_SIDE / 4, LEE_AREA = LEE_SIDE * LEE_SIDE;
// The maps, of three words to a texel, then the work on the one in hand.
static const int BED = 3 * COASTS * COAST_AREA, SHORES = BED + COAST_AREA, SLOWNESS = SHORES + 2 * COAST_AREA;
static const int LAGS = SLOWNESS + LEE_AREA, LEES = LAGS + 2 * LEE_AREA, STRIKES = LEES + LEE_AREA;
static const float OFFING = 60000; // Metres to land where none is in reach.
static const float NEVER = 1e9;
static const uint NO_SHORE = ~0u;

[[vk::binding(BIND_COAST, 0)]] RWStructuredBuffer<uint> coastWork;
[[vk::binding(BIND_COAST, 0)]] StructuredBuffer<uint> coastMaps;
[[vk::push_constant]] ConstantBuffer<CoastStep> coastStep;

struct Coast {
    float off, lag; // Metres to land, less than nothing on it, and metres by which the swell has fallen behind.
    float swell, wind, breeze; // How high the swell and the waves of the wind stand against those of the open sea, and how much of it blows there.
    float struck; // How far the nearest shore throws the swell back in foam, out of the farthest that any does.
    float bay; // How much nearby land encloses the water, in all directions.
    float strewn; // How much old foam strays from the shores around.
};

static const Coast OPEN_COAST = { OFFING, 0, 1, 1, 1, 0, 0, 0 };
// How steeply land rises in sight, in as many ways as a texel of the lee has finer ones, each of which holds one: the root of t / (1 + t) of the
// tangent, whose steps are fine where land lies low.
static const int RISE_WAYS = 16, RISE_BITS = 6, RISE_SHIFT = 15;
static const uint RISE_MASK = (1 << RISE_BITS) - 1, UNSEEN = RISE_MASK; // From land.

Coast mixCoast(Coast sum, Coast c, float share) {
    sum.off += share * c.off;
    sum.bay += share * c.bay;
    sum.lag += share * c.lag;
    sum.swell += share * c.swell;
    sum.wind += share * c.wind;
    sum.breeze += share * c.breeze;
    sum.struck += share * c.struck;
    sum.strewn += share * c.strewn;
    return sum;
}

// On the lee grid the bay occupies the six bits held for the skyline. In the finished map it shares a word with distance.
uint packCoast(Coast c, uint2 cell, uint rise) {
    float odds = 0.999 * interleavedNoise(cell);
    return rise | packShare(c.swell, 6, 0, odds) | packShare(c.wind, 5, 6, odds) | packShare(c.strewn, 4, 11, odds) | packShare(c.breeze, 5, 21, odds)
         | packShare(sqrt(c.struck), 6, 26, odds);
}

uint packLee(Coast c, uint2 cell) { return packCoast(c, cell, packShare(c.bay, RISE_BITS, RISE_SHIFT)); }

Coast unpackCoast(uint shares, uint off, float lag = 0) {
    float struck = share(shares, 26, 6);
    Coast c = { asfloat(off & ~RISE_MASK), lag, share(shares, 0, 6), share(shares, 6, 5), share(shares, 21, 5), struck * struck, share(off, 0, RISE_BITS), share(shares, 11, 4) };
    return c;
}

Coast unpackLee(uint shares) { return unpackCoast(shares, shares >> RISE_SHIFT & RISE_MASK); }

// The part that a map has in what is known of a place in metres of the sheet from the eye, and its texel there. The finest that holds it
// hands over to the next towards its rim.
float partOf(int map, float2 sheet, inout float left, out float2 p) {
    float4 m = g.coasts[map];
    p = m.z > 0 ? (sheet - m.xy) / m.z : 0;
    float part = left * saturate(min(min(p.x, p.y), COAST_SIDE - 1 - max(p.x, p.y)) / 48);
    left -= part;
    return part;
}

Coast coastFrom(float2 sheet, int first = 0) {
    Coast sum = (Coast)0;
    float left = 1;
    [loop] for (int m = first; m < COASTS && left > 0; m++) {
        float2 p;
        float part = partOf(m, sheet, left, p);
        if (part <= 0) continue;
        int2 low = int2(p);
        float4 weights = bilinearWeights(p - low);
        [unroll] for (int k = 0; k < 4; k++) {
            int2 at = low + int2(k & 1, k >> 1);
            int word = 3 * ((m * COAST_SIDE + at.y) * COAST_SIDE + at.x);
            sum = mixCoast(sum, unpackCoast(coastMaps[word + 2], coastMaps[word], asfloat(coastMaps[word + 1])), part * weights[k]);
        }
    }
    return mixCoast(sum, OPEN_COAST, left);
}

// The word of a map that holds the rise in one way from a texel of the lee.
int riseWord(int map, int2 cell, int way) { return 3 * (map * COAST_AREA + (4 * cell.y + (way >> 2)) * COAST_SIDE + 4 * cell.x + (way & 3)) + 2; }

// How steeply land rises that is seen along `way` from the water. Places that stray by half a texel either way see it without the corners of the map.
float riseFrom(float2 sheet, float2 way, int first = 0, float2 stray = 0) {
    float turn = frac(atan2(way.y, way.x) / (2 * PI)) * RISE_WAYS + RISE_WAYS - 0.5, sum = 0, left = 1;
    [loop] for (int m = first; m < COASTS && left > 0; m++) {
        float2 p, found = 0;
        float part = partOf(m, sheet, left, p);
        if (part <= 0) continue;
        p = clamp((p - 1.5) / 4 + stray, 0, LEE_SIDE - 1);
        int2 low = min(int2(p), LEE_SIDE - 2);
        float4 weights = bilinearWeights(p - low);
        [unroll] for (int k = 0; k < 8; k++) {
            uint rise = coastMaps[riseWord(m, low + int2(k & 1, k >> 1 & 1), int(turn) + (k >> 2) & RISE_WAYS - 1)] >> RISE_SHIFT & RISE_MASK;
            if (rise != UNSEEN) found += weights[k & 3] * (k < 4 ? 1 - frac(turn) : frac(turn)) * float2(rise * rise / float(UNSEEN * UNSEEN), 1);
        }
        if (found.y > 0) sum += part * found.x / found.y;
    }
    return sum / (1 - sum);
}

// Far off, only ground that a tile shows knows its place on the sheet.
bool offSheet(float2 xy) { return dot(xy, xy) > SERIES_REACH * SERIES_REACH && all(s_pivotTurn == 0); }
Coast coastAt(float2 xy, float depth = LAYOUT_OCEAN_DEPTH) {
    Coast c = offSheet(xy) ? OPEN_COAST : coastFrom(sheetOf(xy));
    float open = wavesUnder(xy, depth);
    c.swell *= open;
    c.wind *= open;
    c.breeze *= open;
    c.struck *= open;
    c.strewn *= open;
    return c;
}
float riseAt(float2 xy, float2 way, float2 stray) { return offSheet(xy) ? 0 : riseFrom(sheetOf(xy), way, 0, stray); }

// The map in hand. Metres to a texel, and where one lies from the eye.
float coastCell() { return LAYOUT_FINE_CELL * (2 << 2 * coastStep.map); }
float2 coastPlace(float2 texel) { return coastStep.from + texel * coastCell(); }

bool onMap(int2 texel, int side = COAST_SIDE) { return all(texel >= 0) && all(texel < side); }
int coastIndex(int2 texel, int side = COAST_SIDE) { return texel.y * side + texel.x; }
float bedOf(int2 texel) { return asfloat(coastWork[BED + coastIndex(texel)]); }

// How high a stone rises that stands in the sea at a point.
float stoneOver(float3 at) {
    const float TOP = 250;
    float3 up = upright(AXIS_Z, -at.xy);
    RayDesc ray = rayFrom(ontoSphere(at) + TOP * up, -up, 0, TOP);
    RayQuery<RAY_FLAG_FORCE_OPAQUE> query;
    query.TraceRayInline(world, RAY_FLAG_FORCE_OPAQUE, ROUGH, ray);
    query.Proceed();
    if (query.CommittedStatus() != COMMITTED_TRIANGLE_HIT || query.CommittedInstanceContributionToHitGroupIndex() == GROUND_HIT) return 0;
    return (variants[instanceAt(query.CommittedInstanceID()).variant].flags & LAYOUT_FLAG_ROCK) != 0 ? TOP - query.CommittedRayT() : 0;
}

// Heights of the bed and of the land. Lakes count as land, and so does what stands in the sea, but not the last reach of a river.
[shader("compute")]
[numthreads(8, 8, 1)]
void soundCoast(uint3 id : SV_DispatchThreadID) {
    int shift = 1 + 2 * coastStep.map, level = LAYOUT_MAX_LEVEL - shift;
    int2 cell = clamp(coastStep.cell + (int2(id.xy) << shift), 0, (1 << (LAYOUT_MAX_LEVEL + TILE_BITS)) - 1);
    Footing land = footing(rasterOfCell(cell, 0, level));
    float z = abs(land.z - land.clearance) < 4 * LAYOUT_TIDE ? land.clearance : max(land.z, 1);
    if (z < 0 && coastStep.map < 3 && (g.rays | g.splashing) != 0) {
        float over = stoneOver(float3(mapOf(coastPlace(id.xy)), -g.eye.z));
        if (over > 0) z = max(over, 3);
    }
    coastWork[BED + coastIndex(id.xy)] = asuint(z);
}

uint packShore(float2 texel) {
    uint2 q = uint2(round((texel + 4) * 32));
    return q.x | q.y << 16;
}

float2 unpackShore(uint code) { return float2(code & 0xFFFF, code >> 16) / 32 - 4; }

// The nearest point of the shore on the way to a neighbour, by the heights on both sides of it.
[shader("compute")]
[numthreads(8, 8, 1)]
void traceCoast(uint3 id : SV_DispatchThreadID) {
    static const int2 WAYS[4] = { int2(1, 0), int2(-1, 0), int2(0, 1), int2(0, -1) };
    float own = bedOf(id.xy), steep = 0.6 * coastCell(), least = 2;
    float2 shore = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        int2 beside = int2(id.xy) + WAYS[k];
        if (!onMap(beside)) continue;
        float other = bedOf(beside);
        if ((own > 0) == (other > 0)) continue;
        float2 rises = clamp(abs(float2(own, other)), 0.01, steep);
        float part = rises.x / (rises.x + rises.y);
        if (part < least) {
            least = part;
            shore = id.xy + part * WAYS[k];
        }
    }
    coastWork[SHORES + coastIndex(id.xy)] = least < 2 ? packShore(shore) : NO_SHORE;
}

// Jump flooding: each texel takes the nearest shore that nine others know, over leaps that halve.
[shader("compute")]
[numthreads(8, 8, 1)]
void spreadCoast(uint3 id : SV_DispatchThreadID) {
    int from = SHORES + (coastStep.turn & 1) * COAST_AREA, to = SHORES + (~coastStep.turn & 1) * COAST_AREA;
    int leap = max(COAST_SIDE >> (coastStep.turn + 1), 1);
    uint best = NO_SHORE;
    float least = NEVER;
    [unroll] for (int k = 0; k < 9; k++) {
        int2 there = int2(id.xy) + (int2(k % 3, k / 3) - 1) * leap;
        if (!onMap(there)) continue;
        uint shore = coastWork[from + coastIndex(there)];
        if (shore == NO_SHORE) continue;
        float2 away = unpackShore(shore) - id.xy;
        if (dot(away, away) >= least) continue;
        least = dot(away, away);
        best = shore;
    }
    coastWork[to + coastIndex(id.xy)] = best;
}

uint shoreOf(int2 texel) { return coastWork[SHORES + (LAYOUT_COAST_SPREADS & 1) * COAST_AREA + coastIndex(texel)]; }

// Metres to land from a texel of the map in hand. Of land past its rim only the wider ones know.
float offAt(float2 texel) {
    int2 at = int2(round(texel));
    bool held = onMap(at);
    uint shore = held ? shoreOf(at) : NO_SHORE;
    float rim = held ? coastCell() * min(min(at.x, at.y), COAST_SIDE - 1 - max(at.x, at.y)) : 0, wide = 0;
    float off = shore == NO_SHORE ? OFFING : distance(unpackShore(shore), texel) * coastCell();
    if (off > rim) {
        wide = coastFrom(coastPlace(texel), coastStep.map + 1).off;
        off = clamp(abs(wide), rim, off);
    }
    return (held ? bedOf(at) > 0 : wide < 0) ? -off : off;
}

// How much slower than in deep water the swell runs over so many metres: Guo's fit to its dispersion.
float slownessOver(float depth) { return pow(1 - exp(-pow(swellOf().q * depth, 1.245)), -0.4016); }

int lagsOf(uint turn) { return LAGS + (turn & 1) * LEE_AREA; }

// The way of the swell where land and bed have bent it.
float2 bentWay(int2 cell) {
    float2 way = swellOf().way;
    [unroll] for (int k = 0; k < 2; k++) {
        int2 aside = int2(1 - k, k);
        if (!onMap(cell - aside, LEE_SIDE) || !onMap(cell + aside, LEE_SIDE)) continue;
        float2 late = float2(asfloat(coastWork[lagsOf(LAYOUT_COAST_BENDS) + coastIndex(cell - aside, LEE_SIDE)]), asfloat(coastWork[lagsOf(LAYOUT_COAST_BENDS) + coastIndex(cell + aside, LEE_SIDE)]));
        if (max(late.x, late.y) < 0.5 * NEVER) way[k] += (late.y - late.x) / (8 * coastCell());
    }
    return normalize(way);
}

bool onRim(int2 cell) { return any(cell == 0) || any(cell == LEE_SIDE - 1); }

// The swell enters over the rim, where the next map tells how late it comes.
[shader("compute")]
[numthreads(8, 8, 1)]
void gaugeSwell(uint3 id : SV_DispatchThreadID) {
    float depth = 0;
    int wet = 0;
    [unroll] for (int k = 0; k < 16; k++) {
        int2 texel = 4 * id.xy + int2(k & 3, k >> 2);
        float z = bedOf(texel);
        if (z >= 0) continue;
        depth += workedDepth(-z, offAt(texel));
        wet++;
    }
    coastWork[SLOWNESS + coastIndex(id.xy, LEE_SIDE)] = asuint(wet < 4 ? 0 : slownessOver(depth / wet));
    coastWork[lagsOf(0) + coastIndex(id.xy, LEE_SIDE)] = asuint(onRim(id.xy) && wet >= 4 ? coastFrom(coastPlace(4 * id.xy + 1.5), coastStep.map + 1).lag : NEVER);
}

static const int BEND_GROUP = 16, BEND_ROW = BEND_GROUP + 2;
groupshared float s_lag[BEND_ROW * BEND_ROW], s_slowness[BEND_ROW * BEND_ROW];

// The time of the first arrival, less that of a wave which land and bed do not hinder: the eikonal equation by upwind steps. It bends the
// swell round headlands and turns it towards beaches. Each group settles its own cells before it hands them on.
[shader("compute")]
[numthreads(BEND_GROUP, BEND_GROUP, 1)]
void bendSwell(uint3 group : SV_GroupID, uint3 at : SV_GroupThreadID, uint lane : SV_GroupIndex) {
    int2 corner = int2(group.xy) * BEND_GROUP, cell = corner + int2(at.xy);
    for (uint i = lane; i < BEND_ROW * BEND_ROW; i += BEND_GROUP * BEND_GROUP) {
        int2 there = corner + int2(i % BEND_ROW, i / BEND_ROW) - 1;
        bool inside = onMap(there, LEE_SIDE);
        s_lag[i] = inside ? asfloat(coastWork[lagsOf(coastStep.turn) + coastIndex(there, LEE_SIDE)]) : NEVER;
        s_slowness[i] = inside ? asfloat(coastWork[SLOWNESS + coastIndex(there, LEE_SIDE)]) : 0;
    }
    GroupMemoryBarrierWithGroupSync();
    int here = int(at.y + 1) * BEND_ROW + int(at.x) + 1;
    float slow = s_slowness[here], size = 4 * coastCell(), step = size * slow;
    float2 ahead = size * swellOf().way;
    for (uint k = 0; k < 24; k++) {
        if (((at.x + at.y + k) & 1) == 0 && slow > 0 && !onRim(cell)) {
            float a = min(s_lag[here - 1] - ahead.x, s_lag[here + 1] + ahead.x);
            float b = min(s_lag[here - BEND_ROW] - ahead.y, s_lag[here + BEND_ROW] + ahead.y);
            s_lag[here] = abs(a - b) >= step ? min(a, b) + step : 0.5 * (a + b + sqrt(2 * step * step - (a - b) * (a - b)));
        }
        GroupMemoryBarrierWithGroupSync();
    }
    coastWork[lagsOf(coastStep.turn + 1) + coastIndex(cell, LEE_SIDE)] = asuint(s_lag[here]);
}

static const int LOOKOUTS = 2 * RISE_WAYS; // Ways that a place on the water is looked from.
static const float FULL_FETCH = 60000; // Metres after which the wind raises its waves no higher.

// What the swell does to a shore: how hard it strikes a wall there that stands in deep water, how far lobes of foam reach out if it strikes all
// around, and lines else, and how much of the 40 m before it lies too shallow for the waves. None without a shore.
uint strikeOn(uint nearest, float2 water, Coast c) {
    if (nearest == NO_SHORE) return 0;
    Swell s = swellOf();
    float size = coastCell(), half = max(PI / s.q / size, 3), broad = 0, steep = 0, ledge = 0;
    float high = max(heightOnShore(c), 0.01);
    // It sees no shape of a shore finer than half its length, but of a rock at least on which side it lies.
    float2 shore = unpackShore(nearest), rock = g.detailOrigin + coastPlace(shore), to = normalize(shore - water + 1e-4);
    // Of one so near the rim the map holds too little, and the wider one tells.
    if (coastStep.map + 1 < COASTS && min(min(shore.x, shore.y), COAST_SIDE - 1 - max(shore.x, shore.y)) < half) return 0;
    [loop] for (int k = 0; k < 32; k++) {
        float2 way = sqrt((k + 0.5) / 32) * unitVector(2.4 * k);
        int2 beside = int2(round(shore + half * way));
        if (!onMap(beside) || bedOf(beside) <= 0) continue;
        to += way;
        broad += 1.0 / 32;
    }
    to = normalize(to);
    [loop] for (int k = 1; k <= 8; k++) {
        int2 beside = int2(round(shore - 5 * k / size * to));
        float depth = max(-bedOf(beside), 0);
        steep += smoothstep(0.06, 0.28, depth / (5 * k + 2)) / 8;
        ledge += smoothstep(8, 5, depth / high) / 8;
    }
    // The way it comes in counts half a wave off, where a wall has not yet turned it. It breaks on a wall only where it meets that squarely, but on a
    // ledge however it comes in, and it wraps round a headland. A beach wears it down before.
    float square = saturate(dot(to, bentWay(int2((shore - half * to - 1.5) / 4))));
    float left = steep * c.swell * c.swell * c.swell, deep = left * smoothstep(0.7, 0.95, square) * smoothstep(0.2, 0.4, broad);
    // Rocks that the bed does not know throw it farther here and hold it there.
    float head = smoothstep(0.45, 0.25, broad), ease = saturate(ledge + 0.5 * head);
    float torn = 3 * (swirl(rock, 1024.0 / 16, 0.0078, 0) + swirl(rock, 1024.0 / 32, 0.5547, 0)) + 0.8 * head;
    float lobe = left * smoothstep(lerp(0.7, 0.2, ease), lerp(0.95, 0.6, ease), square) * 0.85 * saturate(0.05 + 0.5 * ledge + 0.65 * (1 + ledge) * torn);
    float line = 0.07 * rsqrt(max(high, 0.1)) * smoothstep(0.05, 0.2, high) * lerp(0.6, 1, square) * steep;
    line *= smoothstep(-0.4, 0.4, 3 * (swirl(rock, 1024.0 / 24, 0.0078, 0) + swirl(rock, 1024.0 / 48, 0.8672, 0)));
    return packShare(deep, 8, 0) | packShare(lobe, 8, 8) | packShare(line, 8, 16) | packShare(ledge, 7, 24) | 1u << 31;
}

// Looks over the sea all around: how far the wind has run over it, how much of the swell land holds back, and how high that rises. Waves
// bend into the lee over about the root of their length and the way they have gone.
[shader("compute")]
[numthreads(8, 8, 1)]
void shelterSea(uint3 id : SV_DispatchThreadID) {
    int cell = LEES + coastIndex(id.xy, LEE_SIDE), strike = STRIKES + coastIndex(id.xy, LEE_SIDE);
    bool dry = asfloat(coastWork[SLOWNESS + coastIndex(id.xy, LEE_SIDE)]) <= 0;
    coastWork[cell] = 0;
    coastWork[strike] = 0;
    [unroll] for (int w = 0; w < RISE_WAYS; w++) coastWork[riseWord(coastStep.map, id.xy, w)] = dry ? UNSEEN << RISE_SHIFT : 0;
    if (dry) return;
    Swell far = swellOf();
    float2 here = 4 * id.xy + 1.5, wind = windward();
    float size = coastCell(), swell = 0, waves = 0, calm = 0, bay = 0;
    float2 whole = 0;
    [loop] for (int k = 0; k < LOOKOUTS; k++) {
        float2 to = unitVector(2 * PI * (k + 0.5) / LOOKOUTS);
        // A sixth of the swell comes from other storms, all around.
        float2 weights = exp(-float2(1 + dot(to, far.way), 1 + dot(to, wind)) / float2(0.13, 0.25)) + float2(0.03, 0);
        whole += weights;
        float t = 2 * size, shut = 0, fetch = FULL_FETCH, rise = 0;
        [loop] for (int step = 0; step < 48 && t < 600000 && (shut < 1 || t < 60 * size); step++) {
            float2 p = here + to * (t / size);
            float off = offAt(p);
            if (off < 0 && onMap(int2(round(p)))) rise = max(rise, bedOf(int2(round(p))) / t);
            shut = max(shut, saturate(0.25 - off / (0.13 * t + 0.35 * sqrt(t * 2 * PI / far.q))));
            fetch = min(fetch, lerp(t, FULL_FETCH, saturate(0.5 + off / (0.13 * t + 2 * size))));
            t += off < 0 ? clamp(-off, size, 3 * size + 0.1 * t) : max(max(off, 0.15 * t), size);
        }
        swell += weights.x * (1 - shut);
        waves += weights.y * fetch;
        bay += 4000 / (4000 + fetch);
        calm += weights.y * smoothstep(0.04, 0.45, rise);
        rise = max(rise, riseFrom(coastPlace(here), to, coastStep.map + 1));
        int word = riseWord(coastStep.map, id.xy, k >> 1);
        coastWork[word] = max(coastWork[word], min(uint(round(sqrt(rise / (1 + rise)) * UNSEEN)), UNSEEN - 1) << RISE_SHIFT);
    }
    Coast c = coastFrom(coastPlace(here), coastStep.map + 1);
    c.swell = sqrt(swell / whole.x);
    c.bay = smoothstep(0.34, 0.68, bay / LOOKOUTS);
    c.wind = sqrt(waves / (whole.y * FULL_FETCH));
    c.breeze = min(1 - 0.85 * calm / whole.y, c.breeze);
    coastWork[cell] = packLee(c, id.xy);
    coastWork[strike] = strikeOn(shoreOf(int2(here)), here, c);
}

// Swell breaks in lobes where all the shore within half its length is struck, or on a ledge. Elsewhere only lines with gaps lie at the foot of a wall. Old
// foam strays from all struck shores around, the farther out the more of them.
[shader("compute")]
[numthreads(8, 8, 1)]
void strikeCoast(uint3 id : SV_DispatchThreadID) {
    static const int TAPS = 24;
    int cell = LEES + coastIndex(id.xy, LEE_SIDE);
    uint own = coastWork[STRIKES + coastIndex(id.xy, LEE_SIDE)];
    if (own == 0) return;
    float2 here = 4 * id.xy + 1.5, all = float2(share(own, 0, 8), 1);
    float reach = max(PI / swellOf().q / coastCell(), 3) + 0.45 * distance(here, unpackShore(shoreOf(int2(here))));
    [unroll] for (int k = 0; k < TAPS; k++) {
        int2 beside = int2(round(id.xy + reach / 4 * sqrt((k + 0.5) / TAPS) * unitVector(2.4 * k)));
        uint strike = onMap(beside, LEE_SIDE) ? coastWork[STRIKES + coastIndex(beside, LEE_SIDE)] : 0;
        if (strike != 0) all += float2(share(strike, 0, 8), 1);
    }
    Coast c = unpackLee(coastWork[cell]);
    float around = all.x / all.y;
    c.struck = max(share(own, 8, 8) * lerp(smoothstep(0.08, 0.3, around), 1, share(own, 24, 7)), share(own, 16, 8));
    c.strewn = smoothstep(0.08, 0.45, around);
    coastWork[cell] = packLee(c, id.xy);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void layCoast(uint3 id : SV_DispatchThreadID) {
    // Land takes them from the water before its shore, for waves run on up it.
    float off = offAt(id.xy);
    uint shore = off < 0 ? shoreOf(id.xy) : NO_SHORE;
    float2 to = shore == NO_SHORE ? id.xy : unpackShore(shore), p = (to + 4 * normalize(to - id.xy + 1e-4) * (off < 0 ? 1 : 0) - 1.5) / 4;
    int2 low = int2(floor(p));
    float4 weights = bilinearWeights(p - low);
    Coast c = (Coast)0;
    float2 whole = 0;
    float lag = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        int beside = coastIndex(clamp(low + int2(k & 1, k >> 1), 0, LEE_SIDE - 1), LEE_SIDE);
        if (asfloat(coastWork[SLOWNESS + beside]) <= 0) continue;
        c = mixCoast(c, unpackLee(coastWork[LEES + beside]), weights[k]);
        whole.x += weights[k];
        // A lagoon that no swell can reach has none to be late.
        float late = asfloat(coastWork[lagsOf(LAYOUT_COAST_BENDS) + beside]);
        if (late >= 0.5 * NEVER) continue;
        lag += weights[k] * late;
        whole.y += weights[k];
    }
    if (whole.x > 0) c = mixCoast((Coast)0, c, 1 / whole.x);
    else c.breeze = 1;
    if (whole.y > 0) c.lag = lag / whole.y;
    if (off < 0) {
        // It runs on up as slowly as over a span of water.
        float2 on = coastCell() * (id.xy - 4 * p - 1.5);
        c.lag += slownessOver(0.25) * length(on) - dot(on, swellOf().way);
    }
    int word = 3 * (coastStep.map * COAST_AREA + coastIndex(id.xy));
    coastWork[word] = asuint(off) & ~RISE_MASK | packShare(c.bay, RISE_BITS, 0);
    coastWork[word + 1] = asuint(c.lag);
    coastWork[word + 2] = packCoast(c, id.xy, coastWork[word + 2] & RISE_MASK << RISE_SHIFT);
}
