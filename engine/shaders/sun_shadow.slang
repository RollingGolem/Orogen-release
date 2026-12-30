implementing orogen;

// Sun shadow maps around the camera, and contact shadows traced in screen space.

static const uint SUN_LEVELS = LAYOUT_SUN_LEVELS;
static const int SUN_SIDE = LAYOUT_SUN_SIDE;
static const float SUN_EDGE = 1 - 8.0 / SUN_SIDE;

[[vk::binding(BIND_SUN_LEVELS, 0)]] StructuredBuffer<SunLevel> sunLevels;
[[vk::binding(BIND_SUN_DEPTHS, 0)]] Sampler2DArrayShadow sunDepths;
[[vk::binding(BIND_SUN_HEIGHTS, 0)]] Sampler2DArray<float> sunHeights;

[shader("fragment")]
void sunFragment() {}

float3 sunSpace(SunLevel level, float3 at) {
    return float3(dot(level.right.xyz, at) + level.right.w,
                  dot(level.up.xyz, at) + level.up.w,
                  dot(level.depth.xyz, at) + level.depth.w);
}

float2 sunUV(float2 projected) {
    return float2(projected.x, -projected.y) * 0.5 + 0.5;
}

float sunPCF(uint layer, float2 uv, float refZ) {
    return sunDepths.SampleCmpLevelZero(float3(uv, float(layer)), refZ);
}

// Turn by the golden angle.
float2 goldenTurn(float2 dir) {
    return -0.73736888 * dir + 0.67549029 * float2(-dir.y, dir.x);
}

float2 vogel(inout float2 dir, int i, int count) {
    float2 point = sqrt((i + 0.5) / count) * dir;
    dir = goldenTurn(dir);
    return point;
}

// How the depth of a face changes along the map, for each texel. Beyond a grazing angle the lift takes over.
float2 sunGrade(SunLevel level, float3 face) {
    float2 across = 0.5 * SUN_SIDE * level.texel * float2(dot(level.right.xyz, face), -dot(level.up.xyz, face));
    return -across * (level.texel / (LAYOUT_SUN_DEPTH * max(dot(face, g.sun), 0.1)));
}

// The four texels about a corner, from below left round to above it: how far they reach over a place towards the sun, and how many texels off
// they lie.
struct Four { float4 over, beside, above; };

Four fourAbout(SunLevel level, float2 corner, float2 at, float z, float2 grade) {
    Four f = { 0, corner.x - at.x + float4(-1, 0, 0, -1), corner.y - at.y + float4(0, 0, -1, -1) };
    f.over = sunHeights.Gather(float3(corner / SUN_SIDE, level.layer)) - f.beside * grade.x - f.above * grade.y - z;
    return f;
}

// The corners around a place, in steps of two texels, the inner ones first.
static const int2 CORNERS[16] = { int2(0, 0), int2(1, 0), int2(0, 1), int2(1, 1), int2(-1, -1), int2(0, -1), int2(1, -1), int2(2, -1),
                                  int2(-1, 0), int2(2, 0), int2(-1, 1), int2(2, 1), int2(-1, 2), int2(0, 2), int2(1, 2), int2(2, 2) };

// Reversed orthographic depth. Only what lies closer to the sun shades. The sixteen texels around count by a hat two of them wide.
float softSun(SunLevel level, float3 q, float2 grade, float bias, bool sharp) {
    float2 at = sunUV(q.xy) * SUN_SIDE - 0.5, first = floor(at);
    float z = q.z + (bias + 1.5 * level.texel) / LAYOUT_SUN_DEPTH, shade = 0, gap = 0;
    Four inner[4];
    [unroll] for (int k = 0; k < 4; k++) {
        Four f = inner[k] = fourAbout(level, first + 2 * CORNERS[k], at, z, grade);
        float4 share = select(f.over > 0, (2 - abs(f.beside)) * (2 - abs(f.above)) / 16, 0);
        shade += dot(share, 1);
        gap += dot(share, f.over);
    }
    if (shade == 0) return 1;
    // The solar disc behind what is farther off spreads its edge over more texels than the hat.
    float radius = LAYOUT_SUN_ANGLE * LAYOUT_SUN_DEPTH * (gap / shade + z - q.z) / level.texel;
    if (sharp || radius <= 1.5) return 1 - shade;
    float wide = clamp(1.22 * radius, 2, 4), dark = 0, all = 0;
    [unroll] for (int k = 0; k < 16; k++) {
        Four f;
        if (k < 4) f = inner[k]; else f = fourAbout(level, first + 2 * CORNERS[k], at, z, grade);
        float4 share = saturate(1 - (f.beside * f.beside + f.above * f.above) / (wide * wide));
        all += dot(share, 1);
        dark += dot(select(f.over > 0, share, 0), 1);
    }
    return 1 - lerp(shade, dark / all, saturate(radius - 1.5) * saturate(8 * shade));
}

bool opaqueCloud(float3 at) {
    return g.weatherOn > 0 && cloudDepth(at.xy, g.eye.z + at.z) > OPAQUE_CLOUD;
}

// The edges of `sharp` shadows do not widen.
float sunlit(float3 at, float3 face, float bias, out float beyond, bool grass = false, bool sharp = false) {
    beyond = g.sun.z <= 0 ? 1 : 0;
    if (g.sun.z <= 0) return 1;
    if (opaqueCloud(at)) return 0;
    if (s_sunTraced >= 0 && !grass) return s_sunTraced;

    SunLevel outer = sunLevels[SUN_LEVELS - 1];
    if (!grass && outer.texel > 0) {
        float2 edge = abs(sunSpace(outer, at).xy);
        beyond = smoothstep(0.6, 0.75, max(edge.x, edge.y));
        if (beyond == 1) return 1;
    }
    // At grazing incidence, neighbouring texels can be metres apart along
    // the sun ray. Move the receiver across the face by one filter radius.
    float facing = saturate(dot(face, g.sun));
    float3 lift = face * (2.1 * sqrt(1 - facing * facing));
    float lit = 1;
    int levels = 0;
    float reach = 0;
    for (uint k = 0; k < SUN_LEVELS; k++) {
        SunLevel level = sunLevels[k];
        // The two inner levels have the same caster range at slightly different sun times.
        if (level.texel == 0 || level.reach <= reach * 1.01) continue;
        float3 q = sunSpace(level, at + lift * level.texel);
        float edge = max(abs(q.x), abs(q.y));
        if (edge > SUN_EDGE) continue;

        // Coarser maps add tall casters omitted from the nearest level.
        float offset = bias + (levels > 0 ? 100.0 * level.texel : 0);
        float visibility = softSun(level, q, sunGrade(level, face), offset, sharp);
        // Cross-fade the two equal-reach maps before the fine silhouette drops out.
        if (k == 0 && edge > 0.80) {
            SunLevel next = sunLevels[1];
            if (next.texel > 0) {
                float3 other = sunSpace(next, at + lift * next.texel);
                float coarse = softSun(next, other, sunGrade(next, face), bias, sharp);
                visibility = lerp(visibility, coarse, smoothstep(0.80, SUN_EDGE, edge));
            }
        }
        lit = min(lit, visibility);
        reach = level.reach;
        levels++;
        // `reach` is a height. Under a low sun the shadow of a tall tree starts several levels out.
        if (lit < 0.02 || levels >= 2 && (grass || k >= 2 && reach > 36)) break;
    }
    // A hole of one texel leaks a few hundredths into the wide filter around it, which would draw bright rings in deep shade.
    return saturate((lit - 0.04) / 0.96);
}

float sunlitFast(float3 at, float bias, bool sharp = false) {
    float beyond;
    return sunlit(at, 0, bias, beyond, true, sharp);
}

float contactShadow(float2 pixel, float3 at, float width) {
    float fade = saturate(2 - width / 0.02);
    if (fade <= 0 || g.sun.z <= 0) return 1;

    float reach = min(0.4, 60 * width);
    float jitter = framePhase(unit8(pixelSeed(uint2(pixel))));
    for (int i = 0; i < 6; i++) {
        float4 clip = project(at + g.sun * reach * (i + 0.5 + jitter) / 6.0);
        float2 spot = screenUV(clip) * g.screen;
        if (clip.w <= 0 || any(spot < 0) || any(spot >= g.screen)) break;
        float behind = clip.w - linearDepth(sceneDepth.Load(int3(int2(spot), 0)));
        if (behind > 0.01 + 2 * width && behind < 0.25) return 1 - fade * (1 - (i + jitter) / 6.0);
    }
    return 1;
}
