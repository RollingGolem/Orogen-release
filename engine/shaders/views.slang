implementing orogen;

// Trees drawn from the pictures that assets::views takes of them.
[[vk::binding(BIND_VIEWS, 0)]] Sampler2DArray<float2> views;
// Those of conifers, which show them under snow and are there only while some lies.
[[vk::binding(BIND_LADEN_VIEWS, 0)]] Sampler2DArray<float2> ladenViews;

static const uint VIEW_BATCH = 32;
static const uint PICTURED = (1 << LAYOUT_CLUSTER_BITS) - 1; // Stands for the cluster in the id of a pictured tree.
static const float2 VIEW_CELL = float2(LAYOUT_VIEW_WIDE, LAYOUT_VIEW_HIGH);
static const uint VIEW_COLUMNS = LAYOUT_VIEW_SIDE / LAYOUT_VIEW_WIDE;
static const uint VIEW_CELLS = VIEW_COLUMNS * (LAYOUT_VIEW_SIDE / LAYOUT_VIEW_HIGH);
enum Pair { shape, normal, snow, skin }

// Pictures take over where their texels are not much wider than a pixel.
bool pictured(Instance p, Variant v, Sight s) {
    float pixel = s.sun ? castLevel().texel : g.pixelAngle * nearest(s, v.sphere) * p.height;
    if (v.texel <= 0 || v.texel * p.height >= 1.5 * pixel) return false;
    if ((v.flags & LAYOUT_FLAG_NEEDLES) == 0) return true;
    if (s.laden != 0) drawn[LAYOUT_LADEN_COUNT] = 1;
    return s.laden != 0 && g.pictures > 0;
}

// The axes of a picture in the space of the model.
struct ViewAxes {
    float3 right, up, toward;
};

ViewAxes viewAxes(uint view) {
    float2 turn = unitVector(view % LAYOUT_VIEW_TURNS * (2 * PI / LAYOUT_VIEW_TURNS));
    float2 rise = unitVector(LAYOUT_VIEW_RISE * pow(view / LAYOUT_VIEW_TURNS / float(LAYOUT_VIEW_RINGS - 1), 1.5));
    ViewAxes axes;
    axes.toward = float3(turn * rise.x, rise.y);
    axes.right = float3(-turn.y, turn.x, 0);
    axes.up = cross(axes.toward, axes.right);
    return axes;
}

float3 viewCentre(Variant v) { return float3(0, 0, 0.5 * (v.extent[1] + v.extent[2])); }

// The jitter from frame to frame averages finer texels than a pixel, each lit on its own.
static const float FINER = 0.5;

float viewLevel(Instance p, Variant v, float pixel) {
    return clamp(log2(pixel / (v.texel * p.height)), 0, LAYOUT_VIEW_LEVELS - 1);
}

// `place` is right of and above the centre of the picture.
float2 viewTexel(Variant v, uint view, Pair pair, float2 place, float level) {
    bool half = pair == Pair.normal || pair == Pair.skin;
    if (half) level = max(level, 1);
    float margin = 0.5 * exp2(ceil(level));
    float2 at = clamp(0.5 * VIEW_CELL + float2(place.x, -place.y) / v.texel, margin, VIEW_CELL - margin);
    uint cell = half ? view / 2 : view % VIEW_CELLS;
    uint layer = v.views + view / VIEW_CELLS;
    if (half) {
        at = 0.5 * (at + float2(pair == Pair.skin, view % 2) * VIEW_CELL);
        layer = v.views + 4;
        level -= 1;
    } else if (pair == Pair.snow) layer += 2;
    at += float2(cell % VIEW_COLUMNS, cell / VIEW_COLUMNS) * VIEW_CELL;
    float3 uv = float3(at / LAYOUT_VIEW_SIDE, layer);
    return (v.flags & LAYOUT_FLAG_NEEDLES) != 0 ? ladenViews.SampleLevel(uv, level) : views.SampleLevel(uv, level);
}

// How far a picture stands out towards its viewer, in the space of the model.
float viewRelief(Variant v, float stored) { return (2 * stored - 1) * (0.5 * LAYOUT_VIEW_HIGH) * v.texel; }

struct ViewVertex {
    float4 position : SV_Position;
    nointerpolation uint2 id : ID;
    // From the centre of the crown, in the space of the model.
    float3 at : AT;
    nointerpolation float3 eye : EYE; // Or the way that sunlight travels a metre.
    nointerpolation float2 aim : AIM; // The turn and the ring of views that it is seen from.
    nointerpolation float level : LEVEL;
};

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(VIEW_BATCH, 1, 1)]
void viewMesh(uint thread : SV_GroupThreadID, uint3 group : SV_GroupID,
              out vertices ViewVertex vertices[4 * VIEW_BATCH], out indices uint3 triangles[2 * VIEW_BATCH]) {
    uint first = listSlot(VIEW_LIST, group, VIEW_BATCH);
    uint count = min(min(drawn[VIEW_LIST], ROOM[VIEW_LIST]) - min(first, drawn[VIEW_LIST]), VIEW_BATCH);
    SetMeshOutputCounts(4 * count, 2 * count);
    if (thread >= count) return;
    uint2 pair = pairs[FIRST[VIEW_LIST] + first + thread];
    Instance p = placedAt(pair.x);
    Variant v = variants[p.variant];
    bool sun = plantList.view != CAMERA;
    float3 centre = viewCentre(v);
    float3 middle = p.foot + turned(p, centre) * p.height;
    float far = length(middle);
    float3 eye = toModel(p, v, sun ? -g.sun : -middle);
    float3 toward = normalize(sun ? -eye : eye);
    float3 right = normalize(cross(float3(0, 0, 1), toward) + float3(1e-5, 0, 0));
    float3 up = cross(toward, right);
    // Large enough for the cylinder round the tree, and in front of it.
    float reach = v.extent[0], tall = 0.5 * (v.extent[2] - v.extent[1]), steep = abs(toward.z), level = length(toward.xy);
    float near = (reach * level + tall * steep) * p.height * 1.1;
    float2 size = (float2(reach, tall * level + reach * steep) + v.texel) * (sun ? 1 : far / max(far - near, 0.1 * far));

    ViewVertex vertex;
    vertex.id = sun ? uint2(p.hash, p.variant) : surfaceId(PLANT, pair.x, p.variant);
    if (!sun && far > farTree()) vertex.id.x |= FAR_POINT;
    vertex.eye = eye;
    vertex.aim = float2(atan2(toward.y, toward.x) * (LAYOUT_VIEW_TURNS / (2 * PI)) + LAYOUT_VIEW_TURNS,
                        (LAYOUT_VIEW_RINGS - 1) * pow(saturate(asin(toward.z) / LAYOUT_VIEW_RISE), 1 / 1.5));
    vertex.level = viewLevel(p, v, sun ? castLevel().texel : FINER * g.pixelAngle * far);
    float3 spread = float3(float2(spreadOf(p, v)), 1);
    for (uint i = 0; i < 4; i++) {
        float2 corner = (float2(i & 1, i >> 1) * 2 - 1) * size;
        float3 local = corner.x * right + corner.y * up;
        float3 at = middle + turned(p, local * spread) * p.height;
        at = sun ? at + g.sun * near : at * (1 - near / far);
        vertex.at = toModel(p, v, at - middle);
        vertex.position = projected(p, 0, at);
        vertices[4 * thread + i] = vertex;
    }
    triangles[2 * thread] = 4 * thread + uint3(0, 1, 2);
    triangles[2 * thread + 1] = 4 * thread + uint3(2, 1, 3);
}

// Which picture a sample takes, blending from one to the next, and how far along its ray it meets the tree. Negative
// where it passes through.
float2 viewHit(ViewVertex v, Variant model, float3 ray, float noise, float blend) {
    // One stochastic sample of the triangle of views enclosing the eye.
    uint2 index = uint2(v.aim) + uint2(smoothstep(0.12, 0.88, frac(v.aim)) > blend);
    uint view = min(index.y, LAYOUT_VIEW_RINGS - 1) * LAYOUT_VIEW_TURNS + index.x % LAYOUT_VIEW_TURNS;
    ViewAxes axes = viewAxes(view);
    float off = dot(v.at, axes.toward), slope = dot(ray, axes.toward);
    if (abs(slope) < 1e-7) return float2(view, -1);
    float along = -off / slope;
    float2 texel;
    [unroll] for (int i = 0; i < 2; i++) {
        float3 at = v.at + along * ray;
        texel = viewTexel(model, view, Pair.shape, float2(dot(at, axes.right), dot(at, axes.up)), v.level);
        along = (viewRelief(model, texel.y) - off) / slope;
    }
    return float2(view, texel.x > noise ? max(along, 0) : -1);
}

[shader("fragment")]
uint2 viewFragment(ViewVertex v, out float depth : SV_DepthLessEqual) : SV_Target {
    Variant model = variants[v.id.y];
    float2 hit = viewHit(v, model, v.at - v.eye, framePhase(interleavedNoise(v.position.xy)),
                         framePhase(interleavedNoise(v.position.yx + 37)));
    if (hit.y < 0) discard;
    depth = v.position.z / (1 + hit.y);
    return uint2(v.id.x, PICTURED << 8 | uint(hit.x));
}

[shader("fragment")]
void viewShadow(ViewVertex v, out float depth : SV_DepthLessEqual) {
    Variant model = variants[v.id.y];
    float noise = interleavedNoise(v.position.xy);
    float2 hit = viewHit(v, model, v.eye, noise, interleavedNoise(v.position.yx + 37));
    if (hit.y < 0) discard;
    depth = v.position.z - hit.y * dot(castLevel().depth.xyz, g.sun);
}

// The shade that boughs cast on those behind them, which the sun map is too coarse for.
float viewShade(Instance p, Variant v, uint view, ViewAxes axes, float2 place, float relief, float level) {
    if (g.sun.z <= 0) return 0;
    float3 sun = normalize(toModel(p, v, g.sun));
    float3 way = float3(dot(sun, axes.right), dot(sun, axes.up), dot(sun, axes.toward));
    float shade = 0, reach = v.texel * exp2(level) * (1 + 0.7 * framePhase(frac(dot(place, float2(7919.3, 5113.7)))));
    float2 edge = (0.5 * VIEW_CELL * v.texel - sign(way.xy) * place) / max(abs(way.xy), 1e-6);
    [unroll] for (int i = 0; i < 8; i++) {
        if (reach >= min(edge.x, edge.y) || shade == 1) break;
        float2 texel = viewTexel(v, view, Pair.shape, place + way.xy * reach, level);
        float above = viewRelief(v, texel.y) - relief - way.z * reach;
        shade = max(shade, texel.x * smoothstep(0.002, 0.012, above) * smoothstep(0.30, 0.15, above));
        reach *= 1.7;
    }
    return shade;
}

// The surface in a picture under a point of the tree.
PlantSurface viewSurface(Instance p, Variant v, uint view, float3 at, float pixel, PlantColours colours) {
    ViewAxes axes = viewAxes(view);
    float3 local = toModel(p, v, at - p.foot) - viewCentre(v);
    float2 place = float2(dot(local, axes.right), dot(local, axes.up));
    float level = viewLevel(p, v, FINER * pixel), relief = dot(local, axes.toward);
    float2 tilt = 2 * viewTexel(v, view, Pair.normal, place, level) - 1;
    float2 snow = viewTexel(v, view, Pair.snow, place, level);
    float2 skin = viewTexel(v, view, Pair.skin, place, level);
    PlantSurface s = (PlantSurface)0;
    s.transmission = 1;
    s.mineral = 1;
    s.m.normal = axes.right * tilt.x + axes.up * tilt.y + axes.toward * sqrt(max(0, 1 - dot(tilt, tilt)));
    s.load = 0.98 * snow.x * heldShare(snow.y, boughLoad(p));
    s.light = skin.x;
    s.m.sunOcclusion = viewShade(p, v, view, axes, place, relief, level);
    // What lies back between the boughs sees less of the sky.
    float stand = viewRelief(v, viewTexel(v, view, Pair.shape, place, min(level + 3, LAYOUT_VIEW_LEVELS - 1)).y);
    s.m.ao = 1 / (1 + 12 * max(0, stand - relief));
    s.leafy = 1 - skin.y;
    s.m.albedo = lerp(lerp(colours.leaf, colours.shoot, 0.2), colours.bark, skin.y);
    return s;
}
