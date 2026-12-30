implementing orogen;

// What every other file builds on: world scales, visibility ids, projection, seeds and the view ray.
//
// A position `at` is a place on the eye's map: `at.xy` stereographic about the point under the eye, in metres along the sheet's axes there, and
// `at.z` its height over the eye's. Rays, depth and the screen live in the straight space about the eye. `ontoSphere` leads there.
static const int N = LAYOUT_N, HALO = LAYOUT_HALO, S = LAYOUT_S;
static const float ROOT = LAYOUT_ROOT, PLANET = LAYOUT_PLANET, LAPSE = LAYOUT_LAPSE;
static const float PI = 3.14159265, FAR = 1e30;
static const float LOW_SUN = 0.05; // Shadows stop lengthening below it.
static const float3 SNOW = float3(0.86, 0.88, 0.92);
// Animation time wraps every ANIMATION_PERIOD seconds, so each motion completes whole cycles in it.
static const float ANIMATION_PERIOD = LAYOUT_ANIMATION_PERIOD;
static const float GOLDEN = 0.618034;
static const uint GOLDEN_HASH = 0x9E3779B1u;

// Visibility ids. `x` holds the surface kind from bit KIND up and its instance below, or GRASS
// and a pre-shaded colour. A flag bit marks a plant as a FAR_POINT and a stone as GRAVEL.
// `y` belongs to the kind.
static const uint TERRAIN = LAYOUT_KIND_TERRAIN, PLANT = LAYOUT_KIND_PLANT, STONE = LAYOUT_KIND_STONE;
static const uint CROWN = LAYOUT_KIND_CROWN, KIND = LAYOUT_KIND_SHIFT;
static const uint GRASS = LAYOUT_ID_GRASS;
static const uint FAR_POINT = LAYOUT_ID_LOOSE, GRAVEL = LAYOUT_ID_LOOSE;

uint2 surfaceId(uint kind, uint instance, uint detail) { return uint2(kind << KIND | instance, detail); }
uint surfaceKind(uint2 id) { return id.x >> KIND; }
uint surfaceInstance(uint2 id) { return id.x & (GRAVEL - 1); }

[[vk::binding(BIND_GLOBALS, 0)]] ConstantBuffer<Globals> g;
[[vk::binding(BIND_SCENE, 0)]] Texture2D<float4> scene;
[[vk::binding(BIND_DEPTH, 0)]] Sampler2D<float> sceneDepth;
[[vk::binding(BIND_VISIBLE, 0)]] Texture2D<uint2> visible;
[[vk::binding(BIND_FRAME_DATA, 0)]] StructuredBuffer<FrameData> frameData;
[[vk::binding(BIND_FRAME_DATA, 0)]] RWStructuredBuffer<FrameData> frameOut;

static const float2 QUAD[LAYOUT_DROP_VERTICES] = { float2(-1, -1), float2(1, -1), float2(1, 1), float2(-1, -1), float2(1, 1), float2(-1, 1) };

float luma(float3 colour) { return dot(colour, float3(0.2126, 0.7152, 0.0722)); }
float2 cmul(float2 a, float2 b) { return float2(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }

// Where a place on the eye's map stands in the straight space about the eye.
float3 ontoSphere(float3 at) {
    float q = dot(at.xy, at.xy) / (4 * PLANET * PLANET), part = 1 / (1 + q), high = PLANET + g.eye.z + at.z;
    return float3(at.xy * (high / PLANET * part), at.z - 2 * q * part * high);
}

float3 offSphere(float3 p) {
    float below = PLANET + g.eye.z, up = below + p.z, far = sqrt(dot(p.xy, p.xy) + up * up);
    return float3(p.xy * (2 * PLANET / (far + up)), (dot(p, p) + 2 * p.z * below) / (far + below));
}

// A direction of the eye's axes in those of the place at `xy`: its own up, and the map's two axes as they run there. `upright(v, -xy)` leads back.
float3 upright(float3 v, float2 xy) {
    float2 u = xy / (2 * PLANET);
    float q = dot(u, u), along = dot(u, v.xy), part = 1 / (1 + q);
    return float3(v.xy - u * (2 * (along + v.z) * part), (2 * along + (1 - q) * v.z) * part);
}

float3 sunAt(float2 xy) { return upright(g.sun, xy); }

// The way to the side that the sun leaves in shade, about as long as one in temperate lands and nothing on the equator.
float2 shadeward(float2 xy) {
    float3 pole = upright(g.stars[2].xyz, xy);
    return 2 * pole.z * pole.xy;
}

float4 project(float3 at) {
    float4 p = float4(ontoSphere(at), 1);
    float4 clip = float4(dot(g.viewProj[0], p), dot(g.viewProj[1], p), dot(g.viewProj[2], p), dot(g.viewProj[3], p));
    clip.xy += g.jitter * float2(2, -2) / g.screen * clip.w;
    return clip;
}

void frustumPlanes(out float4 planes[5]) {
    planes[0] = g.viewProj[3] + g.viewProj[0];
    planes[1] = g.viewProj[3] - g.viewProj[0];
    planes[2] = g.viewProj[3] + g.viewProj[1];
    planes[3] = g.viewProj[3] - g.viewProj[1];
    planes[4] = g.viewProj[3] - g.viewProj[2];
}

bool sphereVisible(float3 center, float radius) {
    float4 planes[5];
    frustumPlanes(planes);
    center = ontoSphere(center);
    bool seen = true;
    [unroll]
    for (int k = 0; k < 5; k++) {
        float d = dot(planes[k].xyz, center) + planes[k].w;
        seen = seen && d >= -radius * length(planes[k].xyz);
    }
    return seen;
}

[shader("vertex")]
float4 screenVertex(uint vertex : SV_VertexID) : SV_Position {
    return float4(vertex == 1 ? 3 : -1, vertex == 2 ? 3 : -1, 0, 1);
}

struct Visible {
    float4 position : SV_Position;
    nointerpolation uint2 id : ID;
};

[shader("fragment")]
uint2 visibleFragment(Visible v) : SV_Target { return v.id; }

// The `count` bits of `word` that start at `shift`.
uint bits(uint word, uint shift, uint count) {
    return (word >> shift) & ((1u << count) - 1);
}

uint hash(uint x) {
    x = (x ^ x >> 16) * 0x7feb352d;
    x = (x ^ x >> 15) * 0x846ca68b;
    return x ^ x >> 16;
}

float3 unpackSeed(uint bits) {
    return float3(bits & 1023, bits >> 10 & 1023, bits >> 20 & 1023) / 1024;
}

float interleavedNoise(float2 pixel) {
    return frac(52.9829189 * frac(dot(floor(pixel), float2(0.06711056, 0.00583715))));
}

// A seed per cell: of an unbounded lattice, or of one that repeats every `1 << bits` cells.
uint cellHash(int2 cell) {
    return hash(cell.x + hash(cell.y));
}

uint cellHash(int2 cell, uint bits) {
    uint2 wrapped = uint2(cell) & ((1u << bits) - 1);
    return hash(wrapped.x | wrapped.y << bits);
}

uint pixelSeed(uint2 pixel) {
    return cellHash(pixel, 16);
}

// The low bits of a seed, in [0, 1).
float unit8(uint seed) { return (seed & 255) / 256.0; }
float unit16(uint seed) { return (seed & 65535) / 65536.0; }

float2 unitVector(float angle) {
    float2 dir;
    sincos(angle, dir.y, dir.x);
    return dir;
}

// Per-pixel phases that step through a low-discrepancy sequence over the jittered frames.
float goldenPhase(uint seed) {
    return frac((seed & 1023) / 1024.0 + g.jitterIndex * GOLDEN);
}

// The place of a sample in the patterns that turn from frame to frame. A pixel that is not shaded on every frame sets its own, or it
// would only meet some of their phases.
static float s_turn = -1;
float sampleTurn() { return s_turn < 0 ? g.jitterIndex : s_turn; }

float framePhase(float phase) {
    return frac(phase + sampleTurn() * 0.375);
}

float4 bilinearWeights(float2 f) {
    return float4((1 - f.x) * (1 - f.y), f.x * (1 - f.y), (1 - f.x) * f.y, f.x * f.y);
}

// Unnormalised view ray through a screen position in [0, 1].
float3 screenRay(float2 uv) {
    float2 ndc = uv * float2(2, -2) + float2(-1, 1);
    return g.forward + ndc.x * g.right + ndc.y * g.up;
}

float2 series(float4 c[2], float2 z) { return cmul(z, c[0].xy + cmul(z, c[0].zw + cmul(z, c[1].xy + cmul(z, c[1].zw)))); }

// Sheet metres from the eye to a place on its map. About the eye a series runs true for some hundred kilometres. A pixel of ground knows its
// place from its tile, however far it lies, and sets it for all that is asked around it.
static float2 s_pivot = 0, s_pivotSheet = 0, s_pivotTurn = 0;
float2 sheetOf(float2 xy) { return any(s_pivotTurn != 0) ? s_pivotSheet + cmul(s_pivotTurn, xy - s_pivot) : series(g.lattice, xy); }

// Back from sheet metres off the eye, within tens of kilometres.
float2 mapOf(float2 sheet) { return series(g.unlattice, sheet); }

// Wrapped places on the sheet, for what is fixed to the ground. `worldAt` repeats every CLOUD_PERIOD, `localAt` every DETAIL_PERIOD.
float3 worldAt(float3 at) { return float3(g.eye.xy + sheetOf(at.xy), g.eye.z + at.z); }
float3 localAt(float3 at) { return float3(g.detailOrigin + sheetOf(at.xy), g.eye.z + at.z); }

// Wrapped metres as the eye has travelled them, for what moves on its own. They repeat every DETAIL_PERIOD.
float3 driftAt(float3 at) { return float3(g.travelled + at.xy, g.eye.z + at.z); }

// Radians of a motion that makes `cycles` turns per animation period.
float phaseAt(float time, float cycles) {
    return time * cycles * (2 * PI / ANIMATION_PERIOD);
}

float2 screenUV(float4 clip) {
    return clip.xy / clip.w * float2(0.5, -0.5) + 0.5;
}

float2 flatDirection(float3 v) {
    return v.xy / max(length(v.xy), 1e-6);
}

// A footprint seen at a grazing angle is `stretch` times longer along the view than across it.
float stretchedWidth(float width, float stretch, float alignment) {
    return width * sqrt(1 + (stretch * stretch - 1) * alignment * alignment);
}

struct View {
    float3 dir;
    float far, rawDepth;
};

View viewRay(float4 position, int scale) {
    int2 pixel = min(int2(position.xy) * scale, int2(g.screen) - 1);
    float3 ray = screenRay((pixel + 0.5 - g.jitter) / g.screen);
    float rawDepth = sceneDepth.Load(int3(pixel, 0));
    View result = { normalize(ray), rawDepth == 0 ? FAR : LAYOUT_NEAR / rawDepth * length(ray), rawDepth };
    return result;
}

float rangeFade(float dist, float range) {
    return saturate(4 * dist / range - 3);
}

// Stop work when the feature falls below a pixel or passes its distance budget.
float detailWeight(float pixel, float feature, float metres, float start = 0.36) {
    return 1 - smoothstep(start, 1, pixel / min(feature, metres * g.pixelAngle));
}

float linearDepth(float rawDepth) {
    return LAYOUT_NEAR / max(rawDepth, 1e-9);
}

uint octahedralCode(float3 n, uint bits) {
    float2 xy = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    if (n.z < 0) xy = (1 - abs(xy.yx)) * select(xy >= 0, 1, -1);
    uint2 code = uint2(round((xy * 0.5 + 0.5) * ((1u << bits) - 1)));
    return code.x | code.y << bits;
}

float3 octahedral(uint code, uint bits) {
    uint mask = (1u << bits) - 1;
    float2 xy = float2(code & mask, code >> bits & mask) * 2.0 / mask - 1;
    float3 n = float3(xy, 1 - abs(xy.x) - abs(xy.y));
    n.xy -= sign(n.xy) * saturate(-n.z);
    return normalize(n);
}
