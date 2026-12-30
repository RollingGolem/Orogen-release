implementing orogen;

// A tiling noise volume, baked once, and the lookups built on it.
[[vk::binding(BIND_NOISE_OUT, 0)]]
[[vk::image_format("rgba8")]]
RWTexture3D<float4> noiseOut;
[[vk::binding(BIND_NOISE, 0)]]
Sampler3D<float4> noiseVolume;

static const float2 GRAIN = float2(0.495, 0.478); // Mean of the first two channels, then of the first three.
static const float3 GRAINS = float3(GRAIN, 0.533);

// Tukey's fit to the quantiles of the normal distribution.
float quantile(float share) { return 5.063 * (pow(share, 0.135) - pow(1 - share, 0.135)); }

// Tiling volume. Each octave combines smooth lattice noise with distance to the nearest feature point.
float3 noiseOctave(uint3 id, int octave) {
    int period = 4 << octave;
    float3 p = (id + 0.5) / LAYOUT_NOISE_SIDE * period;
    int3 cell = int3(floor(p));
    float3 local = p - cell;
    float3 blend = local * local * (3 - 2 * local);
    float2 cloudAndMist = 0;
    float nearest = 1;
    for (int k = 0; k < 27; k++) {
        int3 offset = int3(k % 3, k / 3 % 3, k / 9) - 1, wrapped = cell + offset & period - 1;
        uint seed = hash(wrapped.x + hash(wrapped.y + hash(wrapped.z + octave)));
        nearest = min(nearest, distance(local, offset + unpackSeed(seed)));
        if (all(offset >= 0)) {
            float3 weight = lerp(1 - blend, blend, offset);
            float2 smooth = float2(unit16(seed >> 8), unit8(seed));
            cloudAndMist += smooth * weight.x * weight.y * weight.z;
        }
    }
    float detail = 1 - nearest;
    return float3(lerp(cloudAndMist.x, detail, 0.5), detail, cloudAndMist.y);
}

[shader("compute")]
[numthreads(LAYOUT_VOLUME_GROUP, LAYOUT_VOLUME_GROUP, LAYOUT_VOLUME_GROUP)]
void noiseCompute(uint3 id : SV_DispatchThreadID) {
    float3 sum = 0;
    for (int octave = 0; octave < 3; octave++) {
        sum += noiseOctave(id, octave) * exp2(-octave) / 1.75;
    }
    uint speck = hash(id.x | id.y << 6 | id.z << 12);
    noiseOut[id] = float4(saturate(sum.xy * float2(1.6, 1.3) - float2(0.3, 0.15)), sum.z, unit8(speck));
}

// A noise band fades out before its period approaches the pixel footprint.
float bandFade(float period, float pixel) {
    return saturate((period / 16 - pixel) / (period * 3 / 64));
}

// Three long waves, by which a cut through the volume winds up and down as it goes, so that no two places of a plain meet the same noise. `p` may
// wrap at any multiple of 1024 m, or of both 8192 m and sixteen periods in bands wider than 64 m.
float3 windings(float3 p, float period) {
    float wrap = period > 64 ? max(8192, 16 * period) : 1024, waves = wrap / (9 * period);
    float3 along = round(waves * float3(0.95, -0.3, 0.7)), across = round(waves * float3(-0.4, 1.05, 0.6));
    return 0.6 * sin(2 * PI * frac((p.x * along + p.y * across) / wrap));
}

static const float3x3 CUT = float3x3(12, 9, 8, -12, 8, 9, 1, -12, 12) / 16; // Turns a flat field so that it cuts obliquely through the volume.

// The volume read twice, turned two ways, each cut with its own mix of the windings.
float2 grain(float3 p, float period, float pixel) {
    float fade = bandFade(period, pixel);
    if (fade <= 0) return GRAIN;
    float3 wave = windings(p, period), q = p / period;
    float2 first = noiseVolume.SampleLevel(mul(CUT, q + float3(0, 0, wave.x + wave.y + wave.z)), 0).xy;
    float2 second = noiseVolume.SampleLevel(mul(float3x3(6, 3, 2, -2, 6, -3, -3, 2, 6), q + float3(0, 0, wave.x - wave.y - wave.z)) / 8 + 0.37, 0).xy;
    return GRAIN + fade * 0.7 * (first + second - 2 * GRAIN);
}

// Grain of any `period`, which may follow the pixel: from one octave to the next they blend.
float2 grainOf(float3 p, float period, float pixel) {
    float octave = log2(period), size = exp2(floor(octave));
    return lerp(grain(p, size, pixel), grain(p, 2 * size, pixel), frac(octave));
}

// Turned so that a flat field cuts obliquely through the volume and never shows its repeats in rows. Whole
// coefficients keep the wrap of `p`.
float3 oblique(float3 p) {
    return mul(float3x3(4, 7, -4, 1, 4, 8, 8, -4, 1), p) / 8;
}

// Texture whose finest grain is that of the pixel, at any distance.
float2 speckle(float3 p, float pixel) {
    float octave = log2(12 * pixel), blend = frac(octave);
    float3 q = oblique(p) * exp2(-floor(octave));
    float2 fine = noiseVolume.SampleLevel(q, 0).xy - GRAIN, coarse = noiseVolume.SampleLevel(0.5 * q, 0).xy - GRAIN;
    return lerp(fine, coarse, blend) * rsqrt(1 - 2 * blend * (1 - blend));
}

// Cut obliquely through the volume so a flat beach doesn't repeat one slice.
// Integer coefficients preserve the 1024 m wrap. W is uncorrelated grain.
float3 granules(float3 local, float width) {
    float3 p = mul(float3x3(215, -73, 118, 118, 210, -87, -66, 127, 212), local) / 32;
    float3 cell = noiseVolume.SampleLevel(p, 0).xyw - float3(GRAIN, 0.5);
    cell.z *= 1 - smoothstep(0.0012, 0.0037, width);
    return cell;
}
