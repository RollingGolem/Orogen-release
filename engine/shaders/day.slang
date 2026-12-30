implementing orogen;

// The light of the land for the whole day, worked out once for each tile. The sun runs along one circle around the pole, so its place is one
// number, its hour angle from noon. A point of the terrain keeps the two times at which the relief hides the sun. A probe keeps the light that
// the ground around it returns at some times of day: the light of a face between two times has a closed form, so no time needs rays.

[[vk::binding(BIND_SPANS_OUT, 0)]]
[[vk::image_format("rgba16_snorm")]]
RWTexture2DArray<float4> shadesOut;
[[vk::binding(BIND_SPANS, 0)]] Sampler2DArray<float4> shades;
// Three images of probes side by side, as in `valleyOut`, for the sky and then for each knot of the day.
[[vk::binding(BIND_KNOTS_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2DArray<float4> knotsOut;

static const int SPAN_SIDE = LAYOUT_SPAN_SIDE, KNOTS = LAYOUT_DAY_KNOTS;

// The sun's hour angle at a place, from its direction and that of the pole: none at noon, and more in the afternoon. On a pole itself it is
// always noon.
float hourOf(float3 sun, float3 pole) {
    return atan2(pole.x * sun.y - pole.y * sun.x, sun.z * dot(pole.xy, pole.xy) - pole.z * dot(sun.xy, pole.xy) + 1e-30);
}

// The sun's way over a place: it stands at still + cos(hour) * noon + sin(hour) * west.
struct Course {
    float3 still, noon, west;
    float half; // The hour of sunset over open ground. In a polar day the sun never sets, and in a polar night it hardly rises.
};

Course courseOf(float3 sun, float3 pole) {
    // The sine of the sun's declination, and the squared cosine of the latitude.
    float sine = dot(sun, pole), square = dot(pole.xy, pole.xy);
    Course c;
    c.still = pole * sine;
    c.noon = float3(-pole.z * pole.xy, square) * sqrt((1 - sine * sine) / max(square, 1e-12));
    c.west = cross(c.noon, pole);
    c.half = clamp(acos(clamp(-c.still.z / max(c.noon.z, 1e-6), -1, 1)), 0.01, PI);
    return c;
}

Course courseOver(int2 at) { return courseOf(overTile(shadeTile.sun, at), overTile(shadeTile.pole, at)); }

// Each of the two shades of a point is stored as the hour of its middle and half its length, as shares of these. One longer than a day never ends.
// Where the relief only comes close to the sun's way the length is less than none, and the more so the farther it stays below, so that lengths
// blend across the tip of a shadow.
static const float4 SHADE_HOURS = float2(PI, 1.25 * PI).xyxy;
static const float NO_SHADE = -0.9;

// Tiles that wait for their turn hold less than that.
bool shadesKnown(float4 pair) { return pair.y > -0.95; }

// How long until a shade falls or since it has passed, or less than none within it.
float hoursBeyond(float2 shade, float hour) {
    float off = hour - shade.x;
    off -= 2 * PI * round(off / (2 * PI));
    return (off * off - shade.y * abs(shade.y)) / (2 * max(abs(shade.y), 0.04));
}

// How much of the sun's disc stands over the relief around a point of a tile that has its day, or less than none. The points about it hold
// shades of their own, which may have nothing to do with each other, so it blends how far the hour is from the edge of each.
float openByDay(float2 lattice, int layer) {
    float2 at = 0.5 * (lattice + HALO);
    float3 sun = sunAt(s_pivot), pole = upright(g.stars[2].xyz, s_pivot);
    float hour = hourOf(sun, pole);
    float4 beyond, pair;
    [unroll] for (int k = 0; k < 4; k++) {
        pair = shades.Load(int4(stacked(clamp(int2(at) + int2(k & 1, k >> 1), 0, SPAN_SIDE - 1), layer, SPAN_SIDE), 0));
        beyond[k] = min(hoursBeyond(pair.xy * SHADE_HOURS.xy, hour), hoursBeyond(pair.zw * SHADE_HOURS.xy, hour));
    }
    if (!shadesKnown(pair)) return -1;
    // How fast the sun climbs. Near noon it only wanders along the relief.
    float climb = max(abs(pole.x * sun.y - pole.y * sun.x) * rsqrt(max(1 - sun.z * sun.z, 1e-3)), 0.17);
    float width = LAYOUT_SUN_ANGLE / climb;
    float4 hours = clamp(beyond / width, -4, 4);
    float shown = smoothstep(-1, 1, dot(hours, bilinearWeights(frac(at))));
    // The current shade samples twice as finely. The hour angles keep an edge as the sun moves.
    return smoothstep(0.20, 0.80, lerp(softlyOpenAt(lattice, layer), shown, 0.22));
}

// Clearance of the sun over the relief at an hour, or how deep it stands behind the first thing that hides it, as the tangent of an angle.
float clearanceAt(Course c, int2 start, float z, float hour) {
    float2 turn = unitVector(hour);
    float3 sun = c.still + turn.x * c.noon + turn.y * c.west;
    float cell = shadeTile.cell, flat = max(length(sun.xy), 1e-4), rise = sun.z / flat, least = 1;
    float2 dir = sun.xy / flat;
    // Even the highest peak sees no sun as low as this.
    if (sun.z < -0.06) return max(rise, -0.5);
    for (float s = 1.5 * cell; s < 5e5;) {
        float reach = max(cell, s / 9);
        float up = z + s * rise + s * s / (2 * PLANET);
        if (up > shadeTile.top) break;
        float seen = (up - terrainAlongRay(start, dir * s, levelFor(reach))) / s;
        if (least < 0 && seen > least) break;
        least = min(least, seen);
        s += reach;
    }
    return least;
}

// The hours of a day from noon on, a bit for each.
static const int TIMES = 32;
static const float STEP = 2 * PI / TIMES;
uint later(uint hours) { return hours << 1 | hours >> 31; }
uint earlier(uint hours) { return hours >> 1 | hours << 31; }

// Drops the shortest spells of shade and of light between them until two shades are left.
uint twoShades(uint lit) {
    for (int wide = 1; countbits(lit & ~later(lit)) > 2;) {
        uint closed = lit, opened = lit;
        for (int k = 0; k < wide; k++) { closed |= later(closed); opened &= later(opened); }
        for (int k = 0; k < wide; k++) { closed &= earlier(closed); opened |= earlier(opened); }
        uint brief = closed & ~lit;
        if (brief == 0) brief = lit & ~opened;
        if (brief == 0) wide++;
        uint starts = brief & ~later(brief);
        for (uint hour = starts & -starts; (brief & hour) != 0; hour = later(hour)) lit ^= hour;
    }
    return lit;
}

[shader("compute")]
[numthreads(8, 8, 1)]
void daySpans(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= SPAN_SIDE)) return;
    int shift = LAYOUT_MAX_LEVEL - shadeTile.level;
    int2 texel = min(2 * int2(id.xy), S - 1);
    int2 start = (shadeTile.tile << (shift + TILE_BITS)) + ((texel - HALO) << shift);
    float z = surfaceHeight(texel, shadeTile.layer) + 0.05 * shadeTile.cell;
    Course c = courseOver(texel - HALO);
    float clear[TIMES];
    uint lit = 0;
    for (int k = 0; k < TIMES; k++) {
        clear[k] = clearanceAt(c, start, z, k * STEP);
        if (clear[k] >= 0) lit |= 1u << k;
    }
    float4 pair = lit == 0 ? 1 : float2(0, NO_SHADE).xyxy;
    uint left = twoShades(lit);
    for (int n = 0; n < 2 && lit != 0; n++) {
        // The last times with light and the first ones without, at both ends of a shade.
        float2 light, dark, above, below;
        float half;
        uint falls = ~left & later(left);
        if (falls != 0) {
            int2 ends = firstbitlow(falls);
            for (; (left >> (ends.y & 31) & 1) == 0; ends.y++) left |= 1u << (ends.y & 31);
            ends.y--;
            dark = ends;
            light = ends + int2(-1, 1);
            below = float2(clear[ends.x], clear[ends.y & 31]);
            above = float2(clear[ends.x - 1 & 31], clear[ends.y + 1 & 31]);
        } else {
            // Where the relief comes closest to the sun's way a narrow peak may hide between two times.
            float least = 1;
            int low = -1;
            for (int k = 0; k < TIMES; k++) {
                float2 beside = float2(clear[k - 1 & 31], clear[k + 1 & 31]);
                if (clear[k] >= 0 && clear[k] < least && all(beside >= clear[k])) { least = clear[k]; low = k; }
            }
            if (low < 0) break;
            above = float2(clear[low - 1 & 31], clear[low + 1 & 31]);
            float bend = max(above.x + above.y - 2 * least, 1e-6), aside = 0.5 * (above.x - above.y) / bend;
            dark = low + aside;
            below = clearanceAt(c, start, z, dark.x * STEP);
            light = low + (aside > 0 ? float2(0, 1) : float2(-1, 0));
            above = aside > 0 ? float2(least, above.y) : float2(above.x, least);
            half = -STEP * sqrt(max(min(below.x, least), 0) / (0.5 * bend));
        }
        for (int end = 0; end < 2 && below.x < 0; end++) {
            for (int k = 0; k < 3; k++) {
                float middle = lerp(dark[end], light[end], k == 0 ? 0.5 : clamp(below[end] / (below[end] - above[end]), 0.1, 0.9));
                float seen = clearanceAt(c, start, z, middle * STEP);
                if (seen < 0) { dark[end] = middle; below[end] = seen; } else { light[end] = middle; above[end] = seen; }
            }
            dark[end] = lerp(dark[end], light[end], below[end] / (below[end] - above[end]));
        }
        if (below.x < 0) half = 0.5 * STEP * (dark.y - dark.x);
        float middle = 0.5 * STEP * (dark.x + dark.y);
        float2 shade = float2(middle - 2 * PI * round(middle / (2 * PI)), half) / SHADE_HOURS.xy;
        shade.y = max(shade.y, NO_SHADE);
        if (n == 0) pair.xy = shade; else pair.zw = shade;
    }
    shadesOut[stacked(id.xy, shadeTile.layer, SPAN_SIDE)] = pair;
}

// The hours between the two shades of a day.
float4 spansOf(float4 pair) {
    pair *= SHADE_HOURS;
    float2 half = max(pair.yw, 0);
    float next = 2 * PI * frac((pair.z - pair.x) / (2 * PI));
    return pair.x + float4(half.x, next - half.y, next + half.y, 2 * PI - half.x);
}

// How the sun passes over a face: the cosine is still + swing.x * cos(hour) + swing.y * sin(hour), and more than none for as long as `facing` before
// and after its best hour.
struct Passage { float still, best, facing; float2 swing; };

Passage passageOf(Course c, float3 normal) {
    Passage p;
    p.still = dot(normal, c.still);
    p.swing = float2(dot(normal, c.noon), dot(normal, c.west));
    float size = max(length(p.swing), 1e-5);
    p.facing = p.still > size ? 2 * PI : acos(clamp(-p.still / size, -1, 1));
    p.best = atan2(p.swing.y, p.swing.x);
    return p;
}

// A knot stands for the hours as far as `wide` about it, the less the farther off. `whole` is the mean cosine of a turn over them all.
struct Knot { float hour, wide, whole; float2 turn; };

Knot knotOf(Course c, int k) {
    Knot knot;
    knot.wide = 2 * c.half / KNOTS;
    knot.hour = (k + 0.5) * knot.wide - c.half;
    knot.turn = unitVector(knot.hour);
    float sinc = sin(0.5 * knot.wide) / (0.5 * knot.wide);
    knot.whole = sinc * sinc;
    return knot;
}

// The mean cosine of the sun on a face around a knot, while the sun stands in a span of hours and before the face.
float knotBeam(Passage p, Knot knot, float2 span) {
    span -= knot.hour + 2 * PI * round((0.5 * (span.x + span.y) - knot.hour) / (2 * PI));
    float best = p.best - knot.hour, wide = knot.wide, sum = 0;
    best -= 2 * PI * round(best / (2 * PI));
    float low = max(max(span.x, best - p.facing), -wide), high = min(min(span.y, best + p.facing), wide);
    if (low >= high) return 0;
    float2 swing = float2(dot(p.swing, knot.turn), dot(p.swing, float2(-knot.turn.y, knot.turn.x)));
    if (high - low >= 2 * wide) return p.still + swing.x * knot.whole;
    // The weight of an hour rises towards the knot and falls behind it.
    [unroll] for (int side = -1; side <= 1; side += 2) {
        float a = side < 0 ? low : max(low, 0), b = side < 0 ? min(high, 0) : high, slope = -side / wide;
        if (b > a) sum += beamUntil(b, slope, p.still, swing) - beamUntil(a, slope, p.still, swing);
    }
    return max(sum, 0) / wide;
}

// The integral over x of (1 + slope * x) * (still + swing.x * cos(x) + swing.y * sin(x)).
float beamUntil(float x, float slope, float still, float2 swing) {
    float2 turn = unitVector(x);
    float weight = 1 + slope * x;
    return still * (x + 0.5 * slope * x * x) + swing.x * (weight * turn.y + slope * turn.x) + swing.y * (slope * turn.y - weight * turn.x);
}

uint3 knotTexel(int2 probe, int image, int row, int layer) {
    return stacked(int2(probe.x + image * PROBES, probe.y + row * PROBES), layer, (KNOTS + 1) * PROBES);
}

struct Returned { float3 ground, lean, rising; };

[shader("compute")]
[numthreads(4, 4, 1)]
void dayKnots(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= PROBES)) return;
    const int WAYS = 16, STEPS = 16;
    int shift = LAYOUT_MAX_LEVEL - shadeTile.level;
    int2 origin = int2(id.xy) * LAYOUT_SHADE_GROUP;
    int2 start = (shadeTile.tile * N + origin) << shift;
    float z = surfaceHeight(origin + HALO, shadeTile.layer);
    Course c = courseOver(origin);
    BiomeBlend land = landAt(start);
    Returned sums[KNOTS + 1];
    for (int k = 0; k <= KNOTS; k++) sums[k] = (Returned)0;
    Knot knots[KNOTS];
    for (int k = 0; k < KNOTS; k++) knots[k] = knotOf(c, k);
    float3 sky = 0;
    for (int way = 0; way < WAYS; way++) {
        float2 dir = unitVector((way + 0.5) * (2 * PI / WAYS));
        float covered = -1, turned = -PI / 2;
        for (int ring = 0; ring < STEPS; ring++) {
            float radius = 6 * shadeTile.cell * exp2(ring);
            int level = max(0, int(shadeTile.level) - ring);
            float2 cells = dir * (6 * exp2(ring + shift));
            int2 there = worldCell(start, cells);
            Raster r = rasterOfCell(there, frac(cells), level);
            float slope = (surfaceHeight(r) - z) / radius - radius / (2 * PLANET), sine = slope * rsqrt(1 + slope * slope);
            if (sine <= covered) continue;
            float turn = atan(slope) + slope / (1 + slope * slope), low = max(covered, 0);
            // What the ring adds to each sum for ground of brightness one.
            float ground = 0.5 * (sine - covered);
            float3 lean = 0.25 * float3(dir * (turn - turned), sine * sine - covered * covered);
            float3 rising = sine > 0 ? float3(dir * (turn - max(turned, 0)), sine * sine - low * low) : 0;
            float3 normal, pigment = groundPigment(r, there, land, normal);
            float4 pair = shadesOut[stacked((int2(r.lattice) + HALO) / 2, r.layer, SPAN_SIDE)];
            float4 lit = shadesKnown(pair) ? spansOf(pair) : float4(-c.half, c.half, 0, 0);
            Passage p = passageOf(c, normal);
            for (int k = 0; k <= KNOTS; k++) {
                float3 glow = pigment * (k == 0 ? 0.8 : knotBeam(p, knots[k - 1], lit.xy) + knotBeam(p, knots[k - 1], lit.zw));
                sums[k].ground += ground * glow;
                sums[k].lean += lean * luma(glow);
                sums[k].rising += rising * luma(glow);
            }
            covered = sine;
            turned = turn;
        }
        covered = max(covered, 0);
        sky += float3(1 - covered, -dir * covered);
    }
    for (int row = 0; row <= KNOTS; row++) {
        Returned s = sums[row];
        knotsOut[knotTexel(id.xy, 0, row, shadeTile.layer)] = float4(s.ground, s.rising.x) / WAYS;
        knotsOut[knotTexel(id.xy, 1, row, shadeTile.layer)] = float4(s.lean, s.rising.y) / WAYS;
        knotsOut[knotTexel(id.xy, 2, row, shadeTile.layer)] = float4(sky, s.rising.z) / WAYS;
    }
}

// Lights the probes of a tile that has its knots, for the present sun and sky.
[shader("compute")]
[numthreads(8, 8, 1)]
void dayLight(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= PROBES)) return;
    int layer = shadeTile.layer;
    int2 probe = int2(id.xy), at = probe * LAYOUT_SHADE_GROUP;
    Course c = courseOver(at);
    float3 sun = overTile(shadeTile.sun, at);
    Light light = daylight(surfaceHeight(at + HALO, layer), sun.z);
    float hour = hourOf(sun, overTile(shadeTile.pole, at)), place = (0.5 + 0.5 * hour / c.half) * KNOTS - 0.5;
    int2 k = int(floor(place)) + int2(0, 1);
    // In a polar day the last knot leads to the first.
    k = c.half > 3.14 ? (k + KNOTS) % KNOTS : clamp(k, 0, KNOTS - 1);
    float3 beam = abs(hour) <= c.half ? light.sun / VALLEY_LUX : 0, dome = light.sky / VALLEY_LUX;
    [unroll] for (int image = 0; image < 3; image++) {
        float4 lit = lerp(knotsOut[knotTexel(probe, image, 1 + k.x, layer)], knotsOut[knotTexel(probe, image, 1 + k.y, layer)], frac(place));
        float4 sky = knotsOut[knotTexel(probe, image, 0, layer)];
        lit.rgb = image == 0 ? lit.rgb * beam + sky.rgb * dome : image == 1 ? lit.rgb * luma(beam) + sky.rgb * luma(dome) : sky.rgb;
        lit.a = lit.a * luma(beam) + sky.a * luma(dome);
        valleyOut[stacked(int2(probe.x + image * PROBES, probe.y), layer, PROBES)] = lit;
    }
}
