implementing orogen;

// Tiling textures that shape wind waves on water and sand, and the relief of a snow surface.

[[vk::binding(BIND_RIPPLE_OUT, 0)]]
[[vk::image_format("rgba8")]]
RWTexture2D<float4> rippleOut;
[[vk::binding(BIND_RIPPLE, 0)]] Sampler2D<float4> ripple;

// A periodic, directional spectrum: slope and height, in units of the central wavenumber (16 waves per tile).
[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void rippleCompute(uint2 id : SV_DispatchThreadID) {
    uint width, height;
    rippleOut.GetDimensions(width, height);
    float2 uv = (id + 0.5) / float2(width, height);
    float3 sum = 0;
    for (uint i = 0; i < 96; i++) {
        float3 r = unpackSeed(hash(i + 215));
        float2 k = round(float2(7 + 18 * r.x, 20 * r.y - 10));
        float sn, cs;
        sincos(2 * PI * (dot(k, uv) + r.z), sn, cs);
        k /= 16;
        sum += float3(k * cs, sn);
    }
    rippleOut[id] = float4(0.5 + sum * (rsqrt(48.0) / 8), 0);
}

float3 windBand(float2 p) { return 8 * ripple.SampleLevel(p, 0).xyz - 4; }

// Same direction as the terrain drifts. Integer cycles at the 1024 m origin wrap.
static const float2 WIND_AXIS = float2(-0.96875, 0.25);
static const float2 WIND_CROSS = float2(-WIND_AXIS.y, WIND_AXIS.x);

static const float SNOW_TILE = 16; // Metres.
[[vk::binding(BIND_SNOW_OUT, 0)]]
[[vk::image_format("rg16f")]]
RWTexture2D<float2> snowOut;
[[vk::binding(BIND_SNOW, 0)]] Sampler2D<float2> snowTile;

float wrappedNoise(float2 p, int2 period, int salt) {
    int2 cell = int2(floor(p));
    float2 f = p - cell;
    float4 weights = bilinearWeights(f * f * (3 - 2 * f));
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 c = (cell + int2(k & 1, k >> 1) + period) % period;
        sum += weights[k] * unit16(hash(cellHash(c) + salt));
    }
    return sum;
}

// Ridges that the wind cuts along itself out of a crust. Each has a steep nose upwind and trails off. Only the
// broadest keep a crest: fine ones would comb the snow like fur.
float windCut(float2 p) {
    p += float2(1.7, 0.8) * (float2(wrappedNoise(p / 4, 4, 1), wrappedNoise(p / 4, 4, 2)) - 0.5);
    float sum = 0, size = 0.44;
    float2 cells = float2(9, 11);
    for (int k = 0; k < 6; k++) {
        float2 q = p * cells / SNOW_TILE;
        q.x += 0.22 * wrappedNoise(q, int2(cells), 11 + k);
        float height = wrappedNoise(q, int2(cells), 11 + k), ridge = 1 - abs(2 * height - 1);
        sum += size * lerp(height, ridge * sqrt(ridge), k == 0 ? 0.8 : 0.25);
        size *= 0.56;
        cells *= 2;
    }
    return sum;
}

// Heaps of slid, fallen or trodden snow, with broken blocks of every size lying on them. In metres.
float clods(float2 p) {
    float heap = 0.6 * wrappedNoise(p * 6 / SNOW_TILE, 6, 21) + 0.4 * wrappedNoise(p * 13 / SNOW_TILE, 13, 22);
    float sum = 0.12 * smoothstep(0.20, 0.88, heap);
    for (int k = 0; k < 5; k++) {
        int side = 37 << k;
        float width = SNOW_TILE / side;
        float2 q = p / width;
        int2 cell = int2(floor(q));
        float highest = 0;
        for (int n = 0; n < 9; n++) {
            int2 c = cell + int2(n % 3, n / 3) - 1;
            uint seed = hash(cellHash((c + side) % side) + 57 + k);
            float3 r = unpackSeed(seed), shape = unpackSeed(hash(seed));
            float2 offset = c + r.xy - q;
            float2 axis = unitVector(shape.x * PI);
            offset = float2(dot(offset, axis), dot(offset, axis.yx * float2(-1, 1)) * (1 + 0.8 * shape.y));
            float radius = 0.20 + 0.72 * shape.z * shape.z;
            // Each broke along planes. The largest have slumped and drifted over, and crumbs keep their corners.
            float2 near = abs(offset) / radius;
            float edge = max(max(near.x, near.y), dot(near, float2(0.62, 0.86) - 0.3 * shape.xy) * 1.05);
            edge = lerp(length(near), edge, 0.35 + 0.15 * k);
            float block = smoothstep(0, 1, saturate((1 - edge) / lerp(0.60, 0.35, k / 4.0))) * (0.8 + 0.3 * dot(offset / radius, r.xy - 0.5));
            // Crumbs gather on the heaps, and sink into the powder towards their feet.
            float shown = smoothstep(0, 0.30, 0.03 + 0.90 * smoothstep(0.46, 0.76, heap) - r.z);
            highest = max(highest, lerp(0.16, 1.35, k / 4.0) * width * radius * shown * block);
        }
        sum += highest;
    }
    return sum;
}

// Heights above the hollows: what the wind cut as a share of its relief, then clods in metres.
[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void snowCompute(uint2 id : SV_DispatchThreadID) {
    uint width, height;
    snowOut.GetDimensions(width, height);
    float2 p = (id + 0.5) * SNOW_TILE / float2(width, height);
    snowOut[id] = float2(windCut(p), clods(p));
}
