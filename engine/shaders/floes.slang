implementing orogen;

// Ice on lakes, rivers and the sea. It lies where the water does, whatever is below, and follows from the cold of the year so far: frost thickens it
// by the root of its days, and thaw wears it down.

[[vk::binding(BIND_SEASONS, 0)]] Sampler2D<float2> seasonsMap;

// Where a place lies on the globe, as a unit vector of the Earth's axes, and on a map about the nearer pole, in metres.
float3 globeAt(float2 rel) { return toEarth(upright(AXIS_Z, -rel)); }
float2 polarAt(float3 globe) { return globe.xy * (2 * PLANET / (1 + abs(globe.z))); }

// °C of the air at sea level in the warmest and in the coldest quarter, which the globe knows where no sheet lies.
float2 seasonsOver(float3 globe) {
    float2 uv = float2(0.5 + atan2(globe.y, globe.x) / (2 * PI), 0.5 + asin(clamp(globe.z, -1, 1)) / PI);
    uv.y = clamp(uv.y, 0.5 / LAYOUT_SEASONS_HEIGHT, 1 - 0.5 / LAYOUT_SEASONS_HEIGHT);
    return lerp(LAYOUT_COLDEST, LAYOUT_WARMEST, seasonsMap.SampleLevel(uv, 0));
}

static const float ICE_GROWS = 0.025; // Metres by the root of a degree of frost times days.
static const float SEA_MELTS = 0.004, LAKE_MELTS = 0.008; // Metres by a degree of thaw times days.
static const float THICKEST_ICE = 3.5;
static const float EDDIES = 2.6; // °C that eddies and the wind carry cold water ahead of the season at most.

// What the seasons make of water. `thick` is that of the ice now, `whole` at the end of the winter and `kept` at the end of the summer, `chill` how
// far the air stands below freezing, `closed` how far new ice has closed over the water, `lain` the share of a year since it has, and `thaw` the
// degrees over freezing since the spring times days.
struct Winter { float thick, whole, kept, chill, closed, lain, thaw; };

// `year` holds the means of the warmest and the coldest quarter over the point of freezing, and `late` the degrees of frost times days that the water
// takes before it bears ice, besides a share of the summer's warmth that it `holds`.
Winter winterOf(float2 year, bool north, float late, float holds, float melts) {
    Season season = freezeSeason(year, north);
    float now = season.now, half = season.half, mean = season.mean, swing = season.swing;
    float all = 2 * DAYS * (swing * sin(half) - mean * half), warmth = max(all + 365 * mean, 0), lost = melts * warmth;
    late += holds * warmth;
    float grown = ICE_GROWS * ICE_GROWS * max(all - late, 0);
    // What outlasts the summer carries the next winter's ice, until as much melts as grows.
    Winter w;
    w.whole = min(grown > lost * lost ? 0.5 * (grown / max(lost, 1e-3) + lost) : sqrt(grown), THICKEST_ICE);
    w.kept = max(w.whole - lost, 0);
    bool freezing = now < half;
    float frost = freezing ? DAYS * (swing * (sin(now) + sin(half)) - mean * (now + half)) : all;
    w.thaw = season.thaw;
    w.thick = freezing ? min(sqrt(w.kept * w.kept + ICE_GROWS * ICE_GROWS * max(frost - late, 0)), THICKEST_ICE) : max(w.whole - melts * w.thaw, 0);
    w.chill = max(swing * cos(now) - mean, 0);
    w.closed = 1 - exp(-max(frost - late, 0) / 45);
    w.lain = (now + half) / (2 * PI) * saturate(1 - late / max(frost, 1));
    return w;
}

// Smooth noise about zero with waves of all lengths under a quarter of a period, a number for each axis.
float3 swept(float3 q, float period) {
    float3 p = oblique(q / period);
    return float3(noiseVolume.SampleLevel(p, 0).z, noiseVolume.SampleLevel(p.yzx + 0.33, 0).z, noiseVolume.SampleLevel(p.zxy + 0.67, 0).z) - 0.5;
}

// The share of coastal water under the brash that glaciers shed all summer, where lasting snow lies nearly down to the sea. Tides herd it into bands.
float brashOf(float2 rel, float depth) {
    float line = lerp(LAYOUT_LOWEST, LAYOUT_HIGHEST, snowMap.SampleLevel(g.rootUv + sheetOf(rel) / ROOT, 0).x);
    float near = smoothstep(600, 200, line) * smoothstep(900, 300, depth);
    if (near <= 0) return 0;
    float3 p = worldAt(float3(rel, 0)) / 1024;
    return 0.22 * near * smoothstep(-0.12, 0.25, noiseVolume.SampleLevel(oblique(p), 0).z - 0.5 + 0.5 * (noiseVolume.SampleLevel(oblique(7 * p), 0).z - 0.5));
}

// The ice on a stretch of water: the share that it covers, over one where nothing parts it, how far frost skins over what opens, how thick it is in
// metres, the shares of it under snow and under meltwater, and how far the thaw has worn it. The sea's is white with brine, a lake's clear, and `brash`
// lies in small pieces.
struct Freeze { float cover, skin, thick, snow, pools, worn; bool sea, brash; };

// Of water `depth` metres deep that stands at `level`, which a current keeps open for `stir` degrees of frost times days.
Freeze freezeAt(float2 rel, float level, float depth, float stir, bool sea) {
    Freeze f = (Freeze)0;
    f.sea = sea;
    if (sea && frameData[0].icy == 0) return f;
    float3 globe = globeAt(rel);
    float2 year;
    float late = 15, holds = 0, fall = 1;
    if (sea) {
        year = seasonsOver(globe) + 1.8;
        if (year.y > EDDIES) return f;
        // Eddies and the wind drive it from where it froze and draw its margin out into tongues, but part none of it from the pack.
        float3 q = globe * PLANET;
        year = seasonsOver(normalize(q + 4.0e5 * swept(q, 1.1e6) + 1.0e5 * swept(q, 1.7e5))) + 1.8;
        // The open ocean mixes the summer's warmth so far down that no great part of a mild winter is left to freeze it.
        holds = 0.55 * saturate(depth / LAYOUT_OCEAN_DEPTH);
    } else {
        float4 place = climateTexel(g.rootUv + sheetOf(rel) / ROOT);
        year = lerp(LAYOUT_COLDEST, LAYOUT_WARMEST, place.zw) - LAPSE * max(level, 0);
        if (year.y > 0) return f;
        fall = place.y * place.y * LAYOUT_WETTEST;
        // A lake gives off the summer's warmth from all of its depth first.
        late = (late + 5 * clamp(depth, 0, 200)) * (0.75 + 0.5 * noiseVolume.SampleLevel(oblique(worldAt(float3(rel, 0)) / 4096), 0).z) + stir;
    }
    Winter w = winterOf(year, northAt(rel) > 0.5, late, holds, sea ? SEA_MELTS : LAKE_MELTS);
    float old = w.whole > 0 ? 1 - pow(1 - w.kept / w.whole, 3) : 0, left = w.whole > 0 ? 1 - pow(1 - w.thick / w.whole, 3) : 0;
    f.cover = lerp(w.closed, 1, old) * (w.thaw > 0 ? left : 1) - 0.12 * smoothstep(10, 100, w.thaw);
    f.thick = w.thick;
    f.skin = smoothstep(1, 12, w.chill);
    f.worn = smoothstep(10, 60, w.thaw);
    // Wind clears a lake of all but what has fallen since it froze. On the sea the thaw leaves a crust of white grains.
    f.snow = (sea ? 0.95 - 0.05 * f.worn : lerp(0.15, 0.93, smoothstep(0.03, 0.11, fall * w.lain)) * (1 - f.worn)) * smoothstep(0.08, 0.3, w.thick);
    f.pools = (sea ? 0.32 : 0.15) * smoothstep(15, 80, w.thaw);
    // Nothing parts the ice of a lake until it rots, nor that which holds to the coast. The pack always works.
    float fast = sea ? smoothstep(25, 12, depth) : 1;
    f.cover = min(f.cover, lerp(0.95, 1, fast)) * (1 + 0.2 * fast * smoothstep(0.85, 0.95, f.cover));
    float brash = sea ? brashOf(rel, depth) : 0;
    if (brash > f.cover) {
        f.brash = true;
        f.cover = brash;
        f.thick = max(f.thick, 0.5);
        f.snow = 0.6;
        f.worn = 0.7;
        f.pools = 0;
    }
    return f;
}

// How much of the waves gets in under the ice of a sea so many metres deep.
float wavesUnder(float2 rel, float depth) { return 1 - smoothstep(0.1, 0.8, freezeAt(rel, 0, depth, 0, true).cover); }

// Sheets of ice, baked once. `FLOES` tells which share of the water ice has to cover before it lies there, and its square, so that long leads part
// great floes first and shorter ones their pieces. `RIDGES` holds the lines along which floes have been driven over each other, and the cracks in
// clear ice. `RUBBLE` holds the blocks of a ridge.
static const uint FLOES = 2, RIDGES = 3, RUBBLE = 4;

// The distance to the border between the two nearest cells of a lattice that repeats, in cells, a number of the nearest, and one of the pair.
float3 cellEdge(float2 uv, int side, uint salt) {
    float2 p = uv * side, mine = 9;
    int2 cell = int2(floor(p));
    float name = 0, other = 0, edge = 9;
    for (int k = 0; k < 25; k++) {
        int2 there = cell + int2(k % 5, k / 5) - 2;
        float3 own = unpackSeed(hash(cellHash((there + side) % side) + salt));
        float2 to = there + 0.025 + 0.95 * own.xy - p;
        if (dot(to, to) >= dot(mine, mine)) continue;
        mine = to;
        name = own.z;
    }
    for (int k = 0; k < 25; k++) {
        int2 there = cell + int2(k % 5, k / 5) - 2;
        float3 own = unpackSeed(hash(cellHash((there + side) % side) + salt));
        float2 to = there + 0.025 + 0.95 * own.xy - p, apart = to - mine;
        float far = dot(apart, apart) > 1e-6 ? dot(to + mine, apart) / (2 * length(apart)) : 9;
        if (far >= edge) continue;
        edge = far;
        other = own.z;
    }
    return float3(edge, name, frac(name + other));
}

// Bends the straight borders of cells, by a share of the sheet.
float2 bentUV(float2 uv, float by, uint salt) {
    const float3 LENGTHS = float3(3, 7, 13);
    return stirredFrom(uv, 4, LENGTHS, by * pow(3 / LENGTHS, 0.7), salt);
}

// The share of the sheet on which water opens later than here.
float floeOrder(float2 uv) {
    // Quantiles of what follows.
    static const float PARTS[17] = { -0.651, 0.137, 0.274, 0.361, 0.423, 0.470, 0.507, 0.538, 0.569, 0.598, 0.628, 0.675, 0.718, 0.760, 0.799, 0.901, 1.0 };
    float great = cellEdge(bentUV(uv, 0.010, 901), 5, 1).x;
    uv = bentUV(uv, 0.004, 902);
    float2 middling = cellEdge(uv, 16, 2).xy, small = cellEdge(uv, 47, 3).xy;
    float opens = max(1 - great / 0.16, max(0.80 - middling.x / 0.30 + 0.35 * (middling.y - 0.5) * smoothstep(0, 0.2, middling.x),
                                            0.62 - small.x / 0.45 + 0.5 * (small.y - 0.5) * smoothstep(0, 0.2, small.x)));
    int k = 0;
    while (k < 15 && opens > PARTS[k + 1]) k++;
    return saturate((k + (opens - PARTS[k]) / (PARTS[k + 1] - PARTS[k])) / 16);
}

float2 ridgesOf(float2 uv) {
    float2 great = cellEdge(bentUV(uv, 0.011, 907), 4, 11).xz, small = cellEdge(bentUV(uv, 0.007, 908), 9, 12).xz;
    // Force heaps up more in one place than in the next.
    float2 heaped = 0.6 + 0.8 * float2(cellEdge(uv, 23, 15).y, cellEdge(uv, 31, 16).y);
    float ridge = max(exp(-pow(great.x / (0.022 * heaped.x), 2)) * smoothstep(0.35, 0.9, great.y), 0.7 * exp(-pow(small.x / (0.035 * heaped.y), 2)) * smoothstep(0.65, 0.95, small.y));
    float2 long = cellEdge(bentUV(uv, 0.003, 909), 6, 13).xz, fine = cellEdge(bentUV(uv, 0.002, 910), 19, 14).xz;
    return float2(ridge, max(exp(-pow(long.x / 0.010, 2)) * (0.3 + 0.7 * long.y), 0.75 * exp(-pow(fine.x / 0.022, 2)) * smoothstep(0.3, 0.8, fine.y)));
}

// Slabs of broken ice, tilted and heaped at random.
float rubbleOf(float2 uv) {
    static const int SIDES[3] = { 13, 21, 34 };
    float top = 0;
    for (int size = 0; size < 3; size++) {
        float2 p = uv * SIDES[size];
        int2 cell = int2(floor(p));
        for (int k = 0; k < 25; k++) {
            int2 there = cell + int2(k % 5, k / 5) - 2;
            uint seed = hash(cellHash((there + SIDES[size]) % SIDES[size]) + 31 + size);
            float3 own = unpackSeed(seed), more = unpackSeed(hash(seed));
            if (own.z < 0.35) continue;
            float2 q = mul(float2x2(unitVector(2 * PI * more.x), quarter(unitVector(2 * PI * more.x))), p - there - own.xy);
            float inside = min(0.55 + 0.5 * more.y - abs(q.x) - 0.25 * abs(q.y), 0.30 + 0.35 * more.z - abs(q.y));
            float slab = (0.35 + 0.65 * own.z) * (1 - 0.25 * size) + dot(more.yz - 0.5, float2(1.1, 0.9) * q) - 0.06 * saturate(1 - inside / 0.05);
            top = lerp(top, max(top, slab), saturate(inside * LAYOUT_FOAM_SIDE / (1.5 * SIDES[size])));
        }
    }
    return top;
}

float2 iceSheet(uint sheet, float2 uv) {
    if (sheet == RIDGES) return ridgesOf(uv);
    float found = sheet == FLOES ? floeOrder(uv) : rubbleOf(uv);
    return float2(found, found * found);
}

// A sheet whose first side runs along `way`, whole steps to `period` metres, after which it joins.
float2 sheetOver(uint sheet, float2 p, int2 way, float period, float2 dx, float2 dy) {
    float2x2 turn = float2x2(way, quarter(way)) / period;
    return foamSheets.SampleGrad(float3(mul(turn, p), sheet), mul(turn, dx), mul(turn, dy));
}

// How much sooner or later than half of the water a place freezes over in one reading of the floes, and how far that strays within a pixel.
float2 floeNet(float2 p, int2 way, float period, float2 dx, float2 dy) {
    float texels = length(dx) * length(float2(way)) * LAYOUT_FOAM_SIDE / period;
    if (texels > LAYOUT_FOAM_SIDE / 10) return float2(0, 1);
    float2 found = sheetOver(FLOES, p, way, period, dx, dy);
    // Between texels the square of the mean strays from that of the parts without anything finer to be seen.
    return float2(0.5 - found.x, 12 * max(found.y - found.x * found.x, 0) * saturate(texels - 1));
}

// How far ice of all sizes reaches past the water's edge at a place: over zero it bears, and from zero to `-skin` new ice does. `strays` is how far
// that goes up and down within a pixel. The widest two readings are the same for all places around.
struct Lie { float solid, strays; };

float2 sizesOf(Freeze f, out float3 near) {
    near = float3(0.35, 0.75, 0.56);
    if (f.brash) return 0;
    // Pack ice parts along great leads alone, and breaks up into floes of all sizes as it loosens.
    float loose = f.sea ? smoothstep(0.98, 0.75, f.cover) : 1;
    near = f.sea ? lerp(float3(0.06, 0.12, 0.77), float3(0.30, 0.50, 0.58), loose) : float3(0.42, 0.60, 0.68);
    float2 wide = f.sea ? lerp(float2(0.55, 0.28), float2(0.44, 0.36), loose) : 0;
    float whole = sqrt(dot(near, near) + dot(wide, wide));
    near /= whole;
    return wide / whole;
}

Lie wideFloes(Freeze f, float2 rel, float2 dx, float2 dy) {
    Lie lie = { 0, 0 };
    float3 near;
    float2 wide = sizesOf(f, near);
    if (wide.x <= 0) return lie;
    float2 p = polarAt(globeAt(rel)), px = polarAt(globeAt(rel + dx)) - p, py = polarAt(globeAt(rel + dy)) - p;
    float2 first = floeNet(p, int2(1, 0), 131072, px, py), second = floeNet(p, int2(3, 1), 3.1 * 1048576, px, py);
    // From space leads are too narrow to be told one by one.
    float told = lerp(0.3, 1, smoothstep(2000, 250, length(px)));
    lie.solid = told * dot(wide, float2(first.x, second.x));
    lie.strays = dot(wide * wide, lerp(1, float2(first.y, second.y), told * told));
    return lie;
}

// `at` with `wide` from `wideFloes`.
Lie lieAt(Freeze f, float3 at, Lie wide, float2 dx, float2 dy) {
    float3 near;
    sizesOf(f, near);
    float2 local = localAt(at).xy, world = worldAt(at).xy;
    float2 small = floeNet(local, int2(4, 1), LAYOUT_DETAIL_PERIOD, dx, dy), middling, great;
    if (f.brash) {
        middling = floeNet(local, int2(23, 14), LAYOUT_DETAIL_PERIOD, dx, dy);
        great = floeNet(local, int2(9, 7), LAYOUT_DETAIL_PERIOD, dx, dy);
    } else {
        middling = floeNet(world, int2(13, 9), CLOUD_PERIOD, dx, dy);
        great = floeNet(world, int2(2, 1), CLOUD_PERIOD, dx, dy);
    }
    // The share that lies under ice is that of a sum of many readings, which is normal.
    float full = f.cover > 1 ? 1 : 0.289 * quantile(clamp(f.cover, 0.001, 0.999));
    Lie lie = { full + wide.solid + dot(near, float3(small.x, middling.x, great.x)), sqrt(wide.strays + dot(near * near, float3(small.y, middling.y, great.y))) };
    return lie;
}

float skinOf(Freeze f) { return 0.30 * f.skin; }
float shareOver(Lie lie, float edge) { return saturate(0.5 + (lie.solid - edge) / max(lie.strays, 0.004)); }

// Metres that ice stands over the water, how far a place lies in a ridge, and how high in its rubble.
float3 iceHeight(Freeze f, float3 at, Lie lie, float2 dx, float2 dy) {
    float board = 0.1 * f.thick + 0.14 * f.snow, firm = smoothstep(0, 0.012, lie.solid), ridge = 0, block = 0;
    if (f.thick > 0.12 && length(dx) < 10) {
        float2 local = localAt(at).xy;
        ridge = sheetOver(RIDGES, local, int2(1, 1), LAYOUT_DETAIL_PERIOD, dx, dy).x * smoothstep(0.02, 0.06, lie.solid) * smoothstep(10, 4, length(dx));
        // Lakes lie quieter, and only a few of their cracks have closed under force.
        if (!f.sea) ridge *= smoothstep(0.45, 0.8, ridge);
        float high = (f.sea ? 1.15 : 0.45) * sqrt(f.thick);
        if (ridge > 0.02) {
            block = sheetOver(RUBBLE, local, int2(96, 13), LAYOUT_DETAIL_PERIOD, dx, dy).x;
            board += high * ridge * (0.3 + 0.7 * block);
        }
    }
    return float3(firm * board, firm * ridge, block);
}

// Whether a pixel of water belongs to the ice. From afar both share it.
bool iced(Freeze f, float3 at, float3 view, float pixel) {
    if (f.cover <= 0.004) return false;
    if (f.cover > 1 || pixel > 8) return true;
    float2 dx, dy;
    footprintOn(view, pixel, 1 / max(view.z, WATER_GRAZING), dx, dy);
    return shareOver(lieAt(f, at, wideFloes(f, at.xy, dx, dy), dx, dy), -max(skinOf(f), 0.02)) > lerp(0.5, 0.01, smoothstep(1, 8, pixel));
}

// The lift of the ice at a vertex whose cell is `stride` metres wide, or less than nothing where there is water. Brash is too small for the mesh.
float iceLift(Freeze f, float2 rel, float stride) {
    if (f.cover <= 0.004 || f.brash) return -1;
    float3 at = float3(rel, 0);
    float2 dx = float2(stride, 0), dy = float2(0, stride);
    Lie lie = lieAt(f, at, wideFloes(f, rel, dx, dy), dx, dy);
    return lie.solid < -max(skinOf(f), 0.02) ? -1 : iceHeight(f, at, lie, dx, dy).x;
}

// Meltwater gathers in pools whose shores wind like contours. Their share, and how deep they are.
float2 poolsAt(Freeze f, float3 p, float pixel) {
    if (f.pools <= 0.01) return 0;
    float q = (grain(p, 128, pixel).x - GRAIN.x) + 0.8 * (grain(p, 32, pixel).y - GRAIN.y) + 0.5 * (grain(p, 8, pixel).x - GRAIN.x) + 0.25 * (grain(p, 2, pixel).y - GRAIN.y);
    float over = q + 0.17 * quantile(f.pools), blur = 0.02 + 0.2 * smoothstep(0.4, 6, pixel);
    return float2(smoothstep(-blur, blur, over), saturate(4 * over));
}

// The light that comes back out of clear ice: the dark of the water, cracks that shine at three depths, and bubbles.
float3 clearIce(Freeze f, Shading x, float3 local, float2 dx, float2 dy) {
    static const int2 WAYS[3] = { int2(27, 8), int2(-31, 88), int2(3, 11) };
    float2 aside = x.view.xy * rsqrt(max(1.72 - dot(x.view.xy, x.view.xy), 0.1));
    float cracks = 0;
    [unroll] for (int k = 0; k < 3; k++) {
        float deep = 0.45 * k * min(f.thick, 1);
        cracks = max(cracks, (1 - 0.35 * k) * sheetOver(RIDGES, local.xy - deep * aside, WAYS[k], LAYOUT_DETAIL_PERIOD, dx, dy).y);
    }
    float3 p = float3(local.xy - 0.2 * aside, 0);
    float bubbles = smoothstep(0.62, 0.86, grain(p, 4, x.pixel).y) * smoothstep(0.55, 0.8, grain(p, 0.5, x.pixel).y);
    float3 body = lerp(float3(0.010, 0.024, 0.028), float3(0.030, 0.078, 0.088), saturate(f.thick));
    // Ice breaks in shells, which catch the light by turns.
    cracks *= saturate(0.55 + 3 * (grain(p, 1, x.pixel).x - GRAIN.x));
    return body + float3(0.34, 0.40, 0.42) * (cracks + 0.5 * bubbles);
}

static const float3 DARK_WATER = float3(0.010, 0.020, 0.028);

// The pack as a pixel sees it that holds many floes, on the mean, `whole` of it ice. The wind on the leads spreads the glint of the sun as on the
// open sea.
Material packMaterial(Freeze f, Lie lie, float whole) {
    float3 white = lerp(lerp(float3(0.56, 0.61, 0.65), SNOW * (1 - 0.2 * f.worn), f.snow), float3(0.12, 0.29, 0.35), f.pools), thin = float3(0.2, 0.23, 0.25);
    return mixMaterial(plainMaterial(DARK_WATER, AXIS_Z, 0.5), plainMaterial(lerp(thin, white, shareOver(lie, 0) / max(whole, 1e-3)), AXIS_Z, 0.65), whole);
}

// The surface of a pixel of ice.
Material iceMaterial(Shading x, Freeze f, out float snow) {
    float3 at = x.at, local = localAt(at), p = worldAt(at);
    float pixel = x.pixel;
    float2 dx, dy;
    footprintOn(x.view, pixel, 1 / max(x.view.z, WATER_GRAZING), dx, dy);
    Lie wide = wideFloes(f, at.xy, dx, dy), lie = lieAt(f, at, wide, dx, dy);
    float skin = max(skinOf(f), 0.02), whole = shareOver(lie, -skin), pack = shareOver(lie, 0), afar = smoothstep(1, 8, pixel);
    // Near by a pixel shows either water or ice.
    pack /= lerp(max(whole, 1e-3), 1, afar);
    whole = lerp(1, whole, afar);
    float3 height = iceHeight(f, at, lie, dx, dy);
    float2 tilt = 0;
    float shade = 0;
    if (pixel < 3) {
        float step = max(0.05, 1.2 * pixel);
        [unroll] for (int k = 0; k < 2; k++) {
            float3 beside = at + step * (k == 0 ? AXIS_X : AXIS_Y);
            tilt[k] = (iceHeight(f, beside, lieAt(f, beside, wide, dx, dy), dx, dy).x - height.x) / step;
        }
        // Ridges throw long shadows under a low sun.
        if (any(x.sun != 0)) {
            float climb = max(x.sun.z, 0.03) / max(length(x.sun.xy), 1e-3);
            [unroll] for (int k = 0; k < 4; k++) {
                float run = 0.5 * exp2(1.3 * k) + pixel;
                float3 beside = at + float3(flatDirection(x.sun) * run, 0);
                shade = max(shade, iceHeight(f, beside, lieAt(f, beside, wide, dx, dy), dx, dy).x - height.x - run * climb);
            }
            shade = smoothstep(0, 0.12 + 0.3 * pixel, shade);
        }
    }
    float3 face = normalize(float3(-tilt, 1));
    float2 knob = grain(p, 32, pixel), fine = grain(local, 8, pixel), tiny = grain(local, 2, pixel), speck = speckle(local, 3 * pixel);

    // Water, or the foot of a floe that shines up through it.
    float foot = smoothstep(-skin - 0.03, 0, lie.solid) * (1 - f.skin);
    Material m = plainMaterial(lerp(DARK_WATER, float3(0.030, 0.150, 0.170), foot), AXIS_Z, 0.12);
    m.film = 1;
    // New ice is dark while one can see through it, and greys as it thickens.
    float young = smoothstep(-skin, 0, lie.solid), grey = f.sea ? 1 : 0.4;
    Material thin = plainMaterial(lerp(float3(0.040, 0.055, 0.065), grey * float3(0.36, 0.40, 0.43), young * young) * (0.8 + 0.4 * knob.x), AXIS_Z, 0.3);
    thin.film = 0.8 - 0.6 * young;
    m = mixMaterial(m, thin, whole * smoothstep(0, 0.1, f.skin));
    // What has frozen between the floes this winter is greyer than they are, and bears less snow.
    float aged = f.sea ? shareOver(lie, 0.18) : 1, mottled = saturate(0.5 + 2.2 * (knob.y - GRAIN.y) + 1.6 * (fine.x - GRAIN.x) + 1.2 * (tiny.y - GRAIN.y) + 0.6 * speck.x);
    // Old sea ice is full of brine and air, and thawing it turns to white grains.
    Material old = plainMaterial(lerp(lerp(float3(0.36, 0.42, 0.46), float3(0.50, 0.56, 0.60), aged), float3(0.68, 0.71, 0.74), mottled * lerp(0.4, 1, aged)), face, 0.6);
    old.normal.xy += float2(tiny.x - GRAIN.x, fine.y - GRAIN.y) * (0.5 * smoothstep(0.3, 0.05, pixel)) + 0.25 * speck * smoothstep(1, 0.2, pixel);
    if (!f.sea) {
        // A lake's is clear where it froze in peace, and white where snow has sunk into it.
        float white = smoothstep(-0.05, 0.12, grain(drawnOut(p), 256, pixel).y - GRAIN.y + 0.6 * (knob.x - GRAIN.x) + 0.3 * (fine.y - GRAIN.y) + 0.15 * speck.y - 0.12 + 0.2 * f.snow);
        old = mixMaterial(plainMaterial(clearIce(f, x, local, dx, dy), face, 0.2), plainMaterial(lerp(float3(0.17, 0.24, 0.27), float3(0.42, 0.47, 0.50), mottled), face, 0.45), white);
        old.film = 0.9 * (1 - 0.8 * white);
    }
    // The blocks of a ridge are blue inside, and its hollows dark.
    float blocks = smoothstep(0.05, 0.25, height.y), top = saturate(1.6 * height.z);
    old.albedo = lerp(old.albedo, lerp(float3(0.16, 0.34, 0.44), float3(0.62, 0.70, 0.75), top), blocks);
    old.film *= 1 - blocks;
    old.ao = lerp(1, lerp(0.45, 1, top), blocks);
    old.sunOcclusion = shade;
    m = mixMaterial(m, old, pack);

    float2 pool = poolsAt(f, p, pixel) * (1 - blocks);
    // The wind packs snow into drifts along its way and sweeps between them, on one end of a lake more than on another.
    float2 sweep = grain(drawnOut(p), 512, pixel) - GRAIN, drift = (noiseVolume.SampleLevel(oblique(drawnOut(p)) / 64, 0).xy - GRAIN) * bandFade(64, pixel);
    float broad = (noiseVolume.SampleLevel(oblique(p) / 4096, 0).x - GRAIN.x) * bandFade(4096, pixel);
    float lies = 0.7 * broad + 0.7 * sweep.x + 0.8 * drift.x + 0.45 * drift.y + 0.2 * (tiny.x - GRAIN.x) + 0.14 * quantile(clamp(f.snow, 0.001, 0.999));
    float soft = 0.02 + 0.25 * smoothstep(0.5, 8, pixel);
    snow = pack * smoothstep(-soft, soft, lies - 0.12 * (1 - aged)) * smoothstep(1.4, 0.5, length(tilt)) * saturate(20 * f.snow) * lerp(0.75, 1, aged);
    if (snow > 0) {
        // From afar the pack is smooth but for its ridges.
        Material white = plainMaterial(SNOW, face, 0.65);
        if (pixel < 3) white = mixMaterial(powder(x, pixelFootprint(face, x), groundUV(local, knob, fine), local), white, smoothstep(1, 3, pixel));
        white.albedo *= 1 - 0.2 * f.worn;
        m = mixMaterial(m, white, snow);
    }
    if (pool.x > 0) {
        Material melt = plainMaterial(lerp(float3(0.16, 0.36, 0.42), float3(0.035, 0.105, 0.145), pool.y * smoothstep(2, 0.6, f.thick)), AXIS_Z, 0.08);
        melt.film = 1;
        m = mixMaterial(m, melt, pool.x * pack);
        snow *= 1 - pool.x;
    }
    float many = f.sea ? smoothstep(30, 200, pixel) : 0;
    if (many > 0) {
        m = mixMaterial(m, packMaterial(f, lie, whole), many);
        snow = lerp(snow, pack * f.snow, many);
    }
    m.normal = normalize(m.normal);
    return m;
}

// Ice on the sea as the globe shows it, over water of some radiance.
float3 farIce(float3 water, float3 at, float3 view, float pixel, Light light) {
    Freeze f = freezeAt(at.xy, 0, LAYOUT_OCEAN_DEPTH, 0, true);
    if (f.cover <= 0.004) return water;
    float2 dx, dy;
    footprintOn(view, pixel, 1 / max(view.z, WATER_GRAZING), dx, dy);
    Lie lie = wideFloes(f, at.xy, dx, dy);
    float3 near, sun = sunAt(at.xy);
    sizesOf(f, near);
    lie.solid += 0.289 * quantile(clamp(f.cover, 0.001, 0.999));
    lie.strays = sqrt(lie.strays + dot(near, near));
    Shading x = { at, view, sun, sun, pixel };
    return shade(packMaterial(f, lie, shareOver(lie, -skinOf(f))), x, light, 0, shareOver(lie, 0) * f.snow);
}
