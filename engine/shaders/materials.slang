implementing orogen;

[[vk::binding(BIND_MAT_COLOR, 0)]] Sampler2DArray<float4> matColor;
[[vk::binding(BIND_MAT_NORMAL, 0)]] Sampler2DArray<float2> matNormal;
[[vk::binding(BIND_MAT_SURFACE, 0)]] Sampler2DArray<float2> matSurface;

struct Material {
    float3 albedo, normal;
    float roughness, ao, height, sunOcclusion;
    float film, puddle; // Coat coverage and pooled depth in metres.
    float rise; // Metres that its relief stands out.
};

static const float DEEPEST_PUDDLE = 0.04; // Metres.

// A material that waits for its light, but for its colour and its puddle.
uint2 packSkin(Material m) {
    return uint2(octahedralCode(m.normal, 13) | uint(round(63 * saturate(m.sunOcclusion))) << 26,
                 packUnorm4x8(saturate(float4(m.roughness, m.ao, m.film, m.height))));
}

Material unpackSkin(uint2 code, float3 albedo, float puddle) {
    float4 skin = unpackUnorm4x8ToFloat(code.y);
    Material m = { albedo, octahedral(code.x, 13), skin.x, skin.y, skin.w, (code.x >> 26) / 63.0, skin.z, puddle };
    return m;
}

struct Scan {
    int layer;
    float repeats, relief, mid;
    float3 mean;
};

// Whole tiles per 1024 m origin wrap, relief (m), mean height and linear RGB.
static const Scan ALPINE = { 0, 190, 0.064, 0.578, float3(0.2857, 0.2765, 0.2442) };
static const Scan POWDER = { 1, 408, 0.034, 0.649, float3(0.5752, 0.5805, 0.5832) };
static const Scan LITTER = { 2, 584, 0.036, 0.444, float3(0.2390, 0.1468, 0.0743) };
static const Scan MEADOW = { 3, 488, 0.022, 0.526, float3(0.3382, 0.3153, 0.1176) };
static const Scan SHINGLE = { 4, 536, 0.042, 0.621, float3(0.2290, 0.2324, 0.2078) };
static const Scan BARK = { 5, 856, 0.018, 0.616, float3(0.2023, 0.1416, 0.0882) };
static const Scan DUNE = { 6, 680, 0.016, 0.524, float3(0.3456, 0.3138, 0.2217) };
static const Scan OAK_LEAF = { 7, 0, 0, 0.876, float3(0.3223, 0.4720, 0.0914) };
static const Scan WORN_OAK = { 8, 0, 0, 0.863, float3(0.2683, 0.4163, 0.0709) };
static const Scan OVATE_LEAF = { 9, 0, 0, 0.833, float3(0.1745, 0.3051, 0.0605) };
static const Scan WORN_OVATE = { 10, 0, 0, 0.854, float3(0.1722, 0.2945, 0.0628) };
static const Scan OAK_BARK = { 11, 568, 0.026, 0.499, float3(0.2663, 0.2054, 0.0928) };
static const Scan MOSS = { 12, 2276, 0, 0.439, float3(0.2597, 0.2554, 0.1386) };
static const Scan NEEDLES = { 13, 0, 0, 0.802, float3(0.0792, 0.1497, 0.0516) };
// Whole faces and fields, 15 to 90 m wide.
static const Scan QUIET_FACE = { 14, 51, 0.314, 0.5, 0.30 };
static const Scan JOINTED_FACE = { 15, 63, 0.475, 0.5, 0.30 };
static const Scan UPRIGHT_FACE = { 16, 41, 1.124, 0.5, 0.30 };
static const Scan PASTURE = { 17, 11, 2.976, 0.388, float3(0.0730, 0.0760, 0.0091) };
static const Scan ROCKY_TURF = { 18, 13, 6.137, 0.562, float3(0.1377, 0.0912, 0.0318) };
static const Scan THIN_TURF = { 19, 68, 0.350, 0.537, float3(0.1717, 0.1240, 0.0296) };
static const Scan SNOWFIELD = { 20, 13, 1.108, 0.249, float3(0.2623, 0.2634, 0.3226) };

// A close sward, and a mat of needles, twigs and bark.
static const Scan TURF = { 21, 731, 0.035, 0.342, float3(0.1297, 0.1638, 0.0353) };
static const Scan NEEDLE_FLOOR = { 22, 683, 0.030, 0.497, float3(0.2443, 0.1306, 0.0578) };

Scan leafScan(bool oak, bool worn) {
    if (oak) return worn ? WORN_OAK : OAK_LEAF;
    return worn ? WORN_OVATE : OVATE_LEAF;
}

// A surface without relief.
Material plainMaterial(float3 albedo, float3 normal, float roughness) {
    Material m = { albedo, normal, roughness, 1, 0.5, 0, 0, 0 };
    return m;
}

float heightCover(float cover, float base, float top) {
    return smoothstep(0.18, 0.82, cover + (top - base) * (1.7 * cover * (1 - cover)));
}

Material mixMaterial(Material a, Material b, float t) {
    Material m;
    m.albedo = lerp(a.albedo, b.albedo, t);
    m.normal = lerp(a.normal, b.normal, t);
    m.roughness = lerp(a.roughness, b.roughness, t);
    m.ao = lerp(a.ao, b.ao, t);
    m.height = lerp(a.height, b.height, t);
    m.sunOcclusion = lerp(a.sunOcclusion, b.sunOcclusion, t);
    m.film = lerp(a.film, b.film, t);
    m.puddle = lerp(a.puddle, b.puddle, t);
    m.rise = lerp(a.rise, b.rise, t);
    return m;
}

struct Footprint {
    float3 face, dx, dy, parallax;
    float3 sunRay;
    float selfShadow; // How far the relief of a scan shades itself.
    float width;
};

// Intersect the camera's pixel cone with the tangent plane. Visibility
// neighbours can be on different triangles or entirely different objects.
Footprint pixelFootprint(float3 face, float3 view, float pixel, float3 sun) {
    float facing = dot(face, view);
    float3 across = cross(face, view);
    if (dot(across, across) < 1e-6) {
        across = cross(face, abs(face.z) < 0.9 ? float3(0, 0, 1) : float3(1, 0, 0));
    }
    across = normalize(across);
    Footprint f;
    f.face = face;
    f.dx = across * pixel;
    f.dy = cross(face, across) * (pixel / max(abs(facing), 0.06));
    f.width = pixel * rsqrt(max(abs(facing), 0.06));
    float near = detailWeight(f.width, 0.011, 14) * smoothstep(0, 0.18, facing);
    f.parallax = (view - face * facing) * (near / (0.42 + 0.58 * saturate(facing)));
    float lit = dot(face, sun);
    f.sunRay = (sun - face * lit) / max(lit, 0.18);
    f.selfShadow = near * smoothstep(0, 0.22, lit);
    return f;
}

Footprint pixelFootprint(float3 face, Shading x) {
    return pixelFootprint(face, x.view, x.pixel, x.sun);
}

float2 projectPlane(float3 p, float3 u, float3 v) {
    return float2(dot(p, u), -dot(p, v));
}

// Reads on below the texels of a scan, from one that is laid 7 times as fine. What that shares with the scan above it, all that is wider than a
// texel of it, is taken off again, so this adds nothing where a pixel is as wide. Whole numbers keep it joined where the scan repeats.
// It goes on for as long as a pixel is finer still, which takes a whole wall through stone to its grain.
void readFiner(int layer, float2 uv, float2 dx, float2 dy, inout float4 colour, inout float2 surface, inout float2 xy) {
    static const float TEXEL = 1.0 / 2048, SHRINK = sqrt(50.0);
    // By layer, the one that shows what is finer than its texels, or none. The slopes and the contrast of rock and bark are as strong at every
    // scale, so each goes on as itself. Litter and turf end in fibres, and shingle in stone.
    static const int FINER[23] = { 0, 1, 5, 5, 0, 5, 6, -1, -1, -1, -1, 11, 12, -1, 0, 0, 0, -1, -1, -1, -1, 5, 5 };
    static const float2x2 LAY = { 7, 1, -1, 7 };
    float2x2 back = { 1, 0, 0, 1 }; // Turns a slope of the layer in hand into one of the first.
    [loop] for (int depth = 0; depth < 3; depth++) {
        float2 wide = float2(length(dx), length(dy));
        layer = FINER[layer];
        if (layer < 0 || all(wide >= TEXEL)) return;
        uv = mul(LAY, uv);
        dx = mul(LAY, dx);
        dy = mul(LAY, dy);
        back = mul(back, float2x2(7, 1, -1, 7) / SHRINK);
        float2 up = max(1, TEXEL / max(wide, 1e-9));
        float2 ox = dx * up.x, oy = dy * up.y;
        float3 at = float3(uv, layer);
        colour *= clamp(max(matColor.SampleGrad(at, dx, dy), 0.02) / max(matColor.SampleGrad(at, ox, oy), 0.02), 0.3, 2.5);
        surface += (matSurface.SampleGrad(at, dx, dy) - matSurface.SampleGrad(at, ox, oy)) * float2(1, pow(SHRINK, -1 - depth));
        xy += mul(back, 2 * (matNormal.SampleGrad(at, dx, dy) - matNormal.SampleGrad(at, ox, oy)));
    }
}

Material scanAt(Scan scan, Footprint f, float2 at, float3 u, float3 v, float2 dx, float2 dy) {
    float scale = scan.repeats / LAYOUT_DETAIL_PERIOD;
    float3 uv = float3(at * scale, scan.layer);
    dx *= scale;
    dy *= scale;
    // Millimetres of relief on a pebble vanish much sooner than a cliff joint.
    float relief = scan.relief > 0 ? 1 - smoothstep(0.18, 0.48, f.width / scan.relief) : 0;
    float2 ray = projectPlane(f.parallax, u, v) * (scale * scan.relief * relief);
    // Trace from the highest possible surface, refining the first crossing.
    if (dot(ray, ray) > 1e-8) {
        float last = 1 - matSurface.SampleGrad(uv + float3(ray * (1 - scan.mid), 0), dx, dy).y;
        [loop] for (int level = 1; level <= 6; ++level) {
            float h = 1 - level / 6.0;
            float3 probe = uv + float3(ray * (h - scan.mid), 0);
            float gap = h - matSurface.SampleGrad(probe, dx, dy).y;
            if (gap <= 0) {
                uv.xy = probe.xy + ray * (gap / min(gap - last, -1e-6) / 6.0);
                break;
            }
            last = gap;
        }
    }
    float4 colour = matColor.SampleGrad(uv, dx, dy);
    float2 surface = matSurface.SampleGrad(uv, dx, dy);
    float occlusion = 0;
    if (f.selfShadow * relief > 0) {
        float2 light = projectPlane(f.sunRay, u, v) * (scale * scan.relief);
        float horizon = 0;
        [unroll] for (int i = 1; i <= 3; ++i) {
            float rise = 0.045 * i * i;
            float3 probe = uv + float3(light * rise, 0);
            horizon = max(horizon, matSurface.SampleGrad(probe, dx, dy).y - surface.y - rise);
        }
        occlusion = 0.65 * f.selfShadow * relief * smoothstep(0.01, 0.12, horizon);
    }
    float2 xy = matNormal.SampleGrad(uv, dx, dy) * 2 - 1;
    if (scan.relief >= 0) readFiner(scan.layer, uv.xy, dx, dy, colour, surface, xy);
    // OpenGL +Y points up in the image. Blend slopes before projecting
    // onto the actual surface, so a flat scan never changes its normal.
    float3 slope = (u * xy.x + v * xy.y) * rsqrt(max(0.16, 1 - dot(xy, xy)));
    float height = saturate(0.5 + 1.6 * (surface.y - scan.mid));
    Material m = { colour.rgb / scan.mean, slope, surface.x, colour.a, height, occlusion, 0, 0, (surface.y - scan.mid) * max(scan.relief, 0) };
    return m;
}

Material scanPlane(Scan scan, Footprint f, float3 p, float3 u, float3 v) {
    return scanAt(scan, f, projectPlane(p, u, v), u, v, projectPlane(f.dx, u, v), projectPlane(f.dy, u, v));
}

static const float3 AXIS_X = float3(1, 0, 0);
static const float3 AXIS_Y = float3(0, 1, 0);
static const float3 AXIS_Z = float3(0, 0, 1);

Material triplanar(Scan scan, Footprint f, float3 p) {
    float3 weights = max(abs(f.face) - 0.36, 0);
    weights *= weights;
    weights /= dot(weights, float3(1, 1, 1));
    Material m = (Material)0;
    if (weights.x > 0) m = scanPlane(scan, f, p, AXIS_Y, AXIS_Z);
    if (weights.y > 0) {
        Material y = scanPlane(scan, f, p, AXIS_X, AXIS_Z);
        m = mixMaterial(m, y, weights.y / (weights.x + weights.y));
    }
    if (weights.z > 0) m = mixMaterial(m, scanPlane(scan, f, p, AXIS_X, AXIS_Y), weights.z);
    return m;
}

// Alternate two scales and grain directions in irregular patches. Only
// their common border needs both samples.
Material horizontal(Scan scan, Footprint f, float3 p, float pattern) {
    float t = saturate(0.5 + 5 * pattern);
    Material a = (Material)0;
    if (t < 1) a = scanPlane(scan, f, p, AXIS_X, AXIS_Y);
    if (t <= 0) return a;
    Material b = scanPlane(scan, f, p + float3(0.31, 0.69, 0), float3(0.75, 0.5, 0), float3(-0.5, 0.75, 0));
    return mixMaterial(a, b, heightCover(t, a.height, b.height));
}

Material finishScan(Material scan, float3 tint, float3 normal, float strength) {
    scan.albedo *= tint;
    scan.normal = normalize(normal + strength * (scan.normal - normal * dot(scan.normal, normal)));
    scan.roughness = clamp(scan.roughness, 0.04, 1);
    return scan;
}
