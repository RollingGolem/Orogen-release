implementing orogen;

[[vk::binding(BIND_STABLE, 0)]] Sampler2D<float4> stable;
// The exposure in stops. Then how the print is dodged and burnt: the middle tone of the frame, where that is laid, and the slopes of the tones below and
// above it.
[[vk::binding(BIND_EXPOSURE, 0)]] RWStructuredBuffer<float> meterOut;
[[vk::binding(BIND_EXPOSURE, 0)]] StructuredBuffer<float> meter;
[[vk::binding(BIND_BLOOM, 0)]] Sampler2D<float4> bloom;
[[vk::binding(BIND_HALO_BLUR, 0)]] Sampler2D<float4> wideBloom;
// The mean tone about a place of the frame among those near a tone, times how much of it there is, and that.
[[vk::binding(BIND_TONES_OUT, 0)]] [[vk::image_format("rg16f")]] RWTexture3D<float2> tonesOut;
[[vk::binding(BIND_TONES, 0)]] Sampler3D<float2> tones;

// The stops by which the film opens at night on top of what `filmScale` gives for its light, without a Moon.
static const float NIGHT_STOPS = -1.3;

// Meter a fixed grid in stops relative to daylight, from the floor of a deep wood to the sun on water. Limit compensation so snow stays white.
groupshared uint histogram[64];
static const float DARKEST = -14, BINS = 3.2; // To a stop.
// The tone of light in cells of the grid, a stop each.
float toneOf(float3 light) { return clamp(log2(max(luma(light), 1e-6)) - DARKEST, 0, LAYOUT_TONES_DEEP - 1); }

// The tones that a twentieth of a photographer's print is darker than, its middle one, and that which a twentieth is brighter than, in stops. In its
// own light a common subject has the one below in place of the middle one, and prints as black and as white as that only if it is darker and
// brighter than the others. Fields of snow or of sand and meadows hold no such shade or lights. All that is brighter than the last is snow, and white.
static const float3 PRINT = float3(-4.95, -2.21, -0.76);
static const float SUBJECT = -3.5, BLACKS = -4.72, WHITES = -2.06, SNOWS = -1.1;
// How far the film is developed as photographers do. Stars and the globe stay as they are.
float developed() { return (1 - nightfall()) * (1 - aloft()); }

[shader("compute")]
[numthreads(16, 16, 1)]
void meterCompute(uint lane : SV_GroupIndex) {
    if (lane < 64) histogram[lane] = 0;
    GroupMemoryBarrierWithGroupSync();
    for (uint i = lane; i < 4096; i += 256) {
        float2 uv = (float2(i % 64, i / 64) + 0.5) / 64;
        float y = luma(stable.SampleLevel(uv, 0).rgb);
        // Empty space tells nothing of the light.
        if (y < 1e-6) continue;
        uint bin = uint(clamp((log2(y) - DARKEST) * BINS, 0, 63));
        InterlockedAdd(histogram[bin], 1);
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane != 0) return;
    uint seen = 0;
    for (uint bin = 0; bin < 64; ++bin) seen += histogram[bin];
    // Some stars alone leave the film as it was.
    if (seen < 40) {
        if (g.history == 0) for (uint i = 0; i < 5; i++) meterOut[i] = i == 0 ? 0.22 : i < 3 ? 0 : 1;
        return;
    }
    float total = 0, sum = 0, lights = 0, glow = 0;
    float3 spread = 0; // As `PRINT`, but of this frame.
    for (uint bin = 0; bin < 64; ++bin) {
        float end = total + float(histogram[bin]) / seen, stops = (bin + 0.5) / BINS + DARKEST;
        lights += 8 * max(0.0, min(31.0 / 32, end) - max(27.0 / 32, total)) * stops;
        glow += 18 * max(0.0, min(127.0 / 128, end) - max(15.0 / 16, total)) * exp2(stops);
        // Average a narrow band about each percentile. A single bin crossing the median should not move the print by a third of a stop.
        spread += max(0.0, min(float3(0.08, 0.60, 0.98), end) - max(float3(0.02, 0.40, 0.92), total)) * stops / float3(0.06, 0.20, 0.06);
        sum += max(0.0, min(7.0 / 8, end) - max(1.0 / 8, total)) * stops;
        total = end;
    }
    float dim = -2.6 - sum / 0.75;
    // By day a photographer exposes for a wood's floor; night has to stay dark.
    float deep = 0.4 * max(dim - 3, 0.0) * smoothstep(0.0, 0.1, g.day.z);
    // Light that rays have found is as dim in a wood as it is out of doors, and the eye opens further.
    float ev = 0.7 + (tracesPixels() ? 0.72 : 0.50) * dim + deep;
    // Hold the lights of a frame that is mostly dark. By day they may burn out before the land goes black. Once the sun is low the glow about
    // it is what one looks at, however small: a photographer exposes for that, and lifts the shade of the land when printing.
    float dusk = smoothstep(0.12, 0.0, g.day.z) * smoothstep(-0.31, -0.26, g.day.z);
    float over = lerp(lights, log2(max(glow, 1e-6)), dusk) + ev + 1;
    ev = lerp(max(ev - 0.5 * clamp(over, 0.0, max(ev - 0.22, 0.0)), 0.08), min(ev - max(over, 0.6), 5.0), dusk);
    // The deepest shade of a wood stays darker than its glades.
    ev -= 0.75 * max(ev - 5, 0);
    // On the whole no frame comes out brighter than snow in the sun, as one among the tops of the clouds would.
    ev = min(ev, -sum / 0.75);
    // A night is as bright as its own light makes it, whatever stands in the dark before the lens. The light of dusk is free to fill the film,
    // that of the Moon only somewhat more than that of the stars.
    ev = min(ev, NIGHT_STOPS + max(log2(filmScale(luma(NIGHT)) / frameData[0].postScale), 0.0) * lerp(1.0, 0.46, g.lamp.w));
    // From high up the frame pass has set the film for what is lit of the globe.
    ev = lerp(ev, -0.05, aloft());
    // The print is dodged and burnt until its tones lie as those of photographs do. A dark subject stays dark and a bright one bright, for a
    // photographer exposes by the light that falls on them.
    float free = developed(), laid = PRINT.y + clamp(0.6 * (spread.y - SUBJECT), -0.75, 0.6) + max(spread.y - SNOWS, 0) + frameData[0].key;
    float dark = PRINT.x + max(spread.x - BLACKS, 0), bright = PRINT.z + min(spread.z - WHITES, 0);
    spread += ev;
    float2 slopes = clamp(float2(laid - dark, bright - laid) / max(float2(spread.y - spread.x, spread.z - spread.y), 1e-3), 0.46, 1.32);
    float print[5] = { ev, spread.y - ev, lerp(spread.y, laid, free), lerp(1, slopes.x, free), lerp(1, slopes.y, free) };
    float share = g.history > 0 && g.timeStep > 0 ? 1 - exp(-g.timeStep * (ev < meterOut[0] ? 4 : 1.6)) : 1;
    for (uint i = 0; i < 5; i++) meterOut[i] = lerp(meterOut[i], print[i], share);
}

groupshared uint column[2 * LAYOUT_TONES_DEEP];

// Each thread group gathers a column of the grid, which reaches two cells to either side.
[shader("compute")]
[numthreads(64, 1, 1)]
void gatherTones(uint3 cell : SV_GroupID, uint lane : SV_GroupIndex) {
    if (lane < 2 * LAYOUT_TONES_DEEP) column[lane] = 0;
    GroupMemoryBarrierWithGroupSync();
    for (uint i = lane; i < 1024; i += 64) {
        float2 off = (float2(i % 32, i / 32) + 0.5) / 8 - 2, uv = (cell.xy + 0.5 + off) / float2(LAYOUT_TONES_WIDE, LAYOUT_TONES_HIGH);
        if (any(uv != saturate(uv))) continue;
        float tone = toneOf(wideBloom.SampleLevel(uv, 0).rgb), weight = 65536 * exp(-0.5 * dot(off, off));
        uint low = min(uint(tone), LAYOUT_TONES_DEEP - 2);
        float2 shares = weight * float2(low + 1 - tone, tone - low);
        [unroll] for (uint k = 0; k < 2; k++) {
            InterlockedAdd(column[2 * (low + k)], uint(shares[k] * tone));
            InterlockedAdd(column[2 * (low + k) + 1], uint(shares[k]));
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (lane >= LAYOUT_TONES_DEEP) return;
    float2 sum = 0;
    for (int k = max(int(lane) - 3, 0); k < min(int(lane) + 4, int(LAYOUT_TONES_DEEP)); k++)
        sum += exp(-0.4 * (k - int(lane)) * (k - int(lane))) / 65536 * float2(column[2 * k], column[2 * k + 1]);
    tonesOut[uint3(cell.xy, lane)] = sum;
}

float3 downsample(Sampler2D<float4> source, float2 uv, float2 offset) {
    float3 a = source.SampleLevel(uv + offset, 0).rgb;
    float3 b = source.SampleLevel(uv - offset, 0).rgb;
    float3 c = source.SampleLevel(uv + offset * float2(1,-1), 0).rgb;
    float3 d = source.SampleLevel(uv - offset * float2(1,-1), 0).rgb;
    return (a + b + c + d) * 0.25;
}

[shader("fragment")]
float4 bloomFragment(float4 position : SV_Position) : SV_Target {
    float2 uv = position.xy / ceil(g.screen / 4);
    return float4(downsample(stable, uv, 1 / g.screen), 1);
}

[shader("fragment")]
float4 wideFragment(float4 position : SV_Position) : SV_Target {
    float2 uv = position.xy / ceil(g.screen / 16);
    return float4(downsample(bloom, uv, 1 / ceil(g.screen / 4)), 1);
}

// AgX in Rec.2020, with the input gamut conversion folded into the inset. Its log curve is steepened
// about diffuse white so that a grey card and a black cloth land where a camera's film puts them. The
// steepening follows luminance, because channel by channel it empties the blue of grass in low sun. By night it would sink the land in black.
static const float FILM_CONTRAST = 1.42, NIGHT_CONTRAST = 1.13;
static const float SHARPNESS = 0.45; // Share of the most that rings nowhere.
// The contrast of what stands out from its surroundings by less than half a stop, and of what stands out by more.
static const float CLARITY = 1.46, HARSHNESS = 0.67;
// How far colours are driven apart that lean to red, green or blue: those that are vivid already, and those that are nearly grey. Photographers hold
// back the green of leaves and grass.
static const float3 VIVID = float3(1.19, 0.94, 1.25), MUTED = float3(2.34, 2.18, 2.38);

float3 agx(float3 rgb, float contrast) {
    float3 v = mul(float3x3(0.544812, 0.373797, 0.081381,
                            0.140419, 0.754108, 0.105397,
                            0.088817, 0.178859, 0.732315), rgb);
    v = max(v, 1e-8);
    v = saturate((log2(v) + (contrast - 1) * log2(luma(v)) + 12.47393) / 16.5);
    // A camera clips sooner than AgX does, about three stops above a grey card.
    float3 above = max(v - 0.60, 0.0);
    v = min(v + 0.8 * above * above / (above + 0.05), 1.0);
    float3 v2 = v * v, v4 = v2 * v2;
    v = v4 * (15.5 * v2 - 40.14 * v + 31.96)
      + v2 * (0.4298 - 6.868 * v) + 0.1191 * v - 0.00232;
    float y = luma(v);
    // AgX flattens both ends: give the dark end a camera's slope and the bright midtones more separation.
    v += (v - 0.46) * v * (1 - v) * lerp(-0.96, select(v < 0.46, 0.26, 0.82), smoothstep(0.05, 0.45, y));
    v = mul(float3x3(1.1271, -0.110607, -0.016494,
                     -0.14133, 1.157824, -0.016494,
                     -0.14133, -0.110607, 1.251936), v);
    v = pow(max(0.0, v), 2.2);
    return saturate(mul(float3x3(1.6605, -0.5876, -0.0728,
                                -0.1246, 1.1329, -0.0083,
                                -0.0182, -0.1006, 1.1187), v));
}

// The history is resampled each frame, which softens it. Sharpen by what the four neighbours differ, never past their range, after
// AMD's RCAS. It works on light as the film will show it, and leaves single bright pixels and flat grain alone.
float3 filmTone(float3 c, float gain) { return c / (1 + gain * max(c.x, max(c.y, c.z))); }

float3 sharpened(int2 pixel, float gain) {
    const int2 LAST = int2(g.screen) - 1;
    float3 e = filmTone(stable.Load(int3(pixel, 0)).rgb, gain);
    float3 low = 1e9, high = 0, sum = 0;
    [unroll] for (int i = 0; i < 4; i++) {
        int2 way = i == 0 ? int2(1, 0) : i == 1 ? int2(-1, 0) : i == 2 ? int2(0, 1) : int2(0, -1);
        float3 c = filmTone(stable.Load(int3(clamp(pixel + way, int2(0), LAST), 0)).rgb, gain);
        low = min(low, c);
        high = max(high, c);
        sum += c;
    }
    float ceiling = 1 / gain;
    float3 room = max(-low / max(4 * high, 1e-6), (ceiling - high) / min(4 * low - 4 * ceiling, -1e-6));
    float lobe = clamp(max(room.x, max(room.y, room.z)), -0.1875, 0);
    float centre = luma(e), range = luma(max(high, e) - min(low, e));
    float lone = saturate(abs(0.25 * luma(sum) - centre) / max(range, 1e-6));
    lobe *= SHARPNESS * (1 - 0.5 * lone) * smoothstep(0.004, 0.03, range * gain);
    float3 c = clamp((e + lobe * sum) / (1 + 4 * lobe), min(e, low), max(e, high));
    return c / max(1 - gain * max(c.x, max(c.y, c.z)), 1e-3);
}

// Slope, offset and power on the values that the screen is sent, which bend over where they near white.
float3 graded(float3 c) {
    if (all(g.grade[0].xyz == 1) && all(g.grade[1].xyz == 0) && all(g.grade[2].xyz == 1) && all(g.grade[3].xyz == 0)) return c;
    float3 sent = select(c < 0.0031308, 12.92 * c, 1.055 * pow(max(c, 0.0031308), 1 / 2.4) - 0.055);
    sent = pow(max(sent * g.grade[0].xyz + g.grade[1].xyz, 0), g.grade[2].xyz);
    sent = saturate(sent * pow(1 + pow(sent * g.grade[3].xyz, 8), -1.0 / 8));
    return select(sent < 0.04045, sent / 12.92, pow((sent + 0.055) / 1.055, 2.4));
}

// Grains two pixels wide, whose spread is one.
float grainAt(int2 pixel) {
    uint sum = 0;
    [unroll] for (int i = 0; i < 4; i++) sum += hash(pixel.x + (i & 1) + hash(pixel.y + (i >> 1) + asuint(g.time))) >> 16;
    return (sum / 65535.0 - 2) * sqrt(3.0);
}

[shader("fragment")]
float4 tonemapFragment(float4 position : SV_Position) : SV_Target {
    FrameData frame = frameData[0];
    float2 uv = position.xy / g.screen;
    float gain = exp2(meter[0]);
    float3 colour = sharpened(int2(position.xy), gain);
    float3 tight = downsample(bloom, uv, 2.0 / g.screen);
    float3 wide = downsample(wideBloom, uv, 10.0 / g.screen);
    colour = lerp(colour, lerp(tight, wide, 0.42), 0.025);
    // What surrounds a place is laid by the slopes. Texture stands out from that the clearer, and sunlit leaves over dark gaps the less.
    float tone = toneOf(colour);
    float2 near = tones.SampleLevel(float3(uv, (tone + 0.5) / LAYOUT_TONES_DEEP), 0);
    // A small light may be the only one of its tone in a cell.
    float around = near.x / max(near.y, 1e-6);
    around = lerp(tone, around, smoothstep(0, 0.1, near.y));
    float above = around + DARKEST - meter[1], out = tone - around, free = developed();
    colour *= exp2(meter[2] - meter[1] + above * ((above < 0 ? meter[3] : meter[4]) - 1) + free * ((HARSHNESS - 1) * out + 0.5 * (CLARITY - HARSHNESS) * tanh(2 * out)));
    colour *= frame.postGain * g.grade[0].w;
    // By night what is darker than the sky is lifted. Eyes see no colour there, and what they see looks blue.
    float night = nightfall();
    colour *= pow(clamp(luma(colour) / lerp(1, 0.02, night), 1e-6, 1 / max(night, 1e-6)), -0.4 * night);
    float dim = 0.6 * night * smoothstep(0.5, 0.05, luma(colour));
    colour = lerp(colour, luma(colour) * float3(0.78, 1.0, 1.32), dim);
    // In open shade the sky is the illuminant. Balance partway towards it, preserving the warmth of direct sun.
    float3 cast = frame.camSky * frame.postGain;
    float3 shade = clamp(luma(cast) / max(cast, 1e-8), 0.66, 1.55);
    float cold = smoothstep(1.04, 1.65, cast.b / max(cast.r, 1e-8)) * smoothstep(0.77, 1.32, colour.b / max(colour.r, 1e-8));
    colour *= lerp(1, shade, 0.33 * free * cold * smoothstep(0.21, 0.025, luma(colour)));
    float most = max(colour.r, max(colour.g, colour.b)), least = min(colour.r, min(colour.g, colour.b)), y = luma(colour);
    float3 leads = pow(colour - least, 4), driven = lerp(VIVID, MUTED, least / max(most, 1e-6));
    // Between the yellow and the blue of a clear dusk no photograph keeps the green.
    driven.g = lerp(driven.g, 0.4, smoothstep(0.2, 0.5, y) * smoothstep(0.42, 0.12, g.day.z));
    float apart = lerp(1, (dot(leads, driven) + 1e-12) / (dot(leads, 1) + 1e-12), free);
    // In the toe keep some colour but hold back the cast of open shade. Roll saturation off before any channel goes to black.
    apart = lerp(apart, 1.03, free * smoothstep(0.125, 0.008, y));
    float spent = max(0, free * apart * (y - least) / max(y, 1e-6) - 0.83);
    apart *= (0.83 + 0.15 * spent / (0.15 + spent)) / (0.83 + spent);
    colour = pow(max(lerp(y, colour, apart * g.grade[1].w), 0.0), frame.postContrast);
    // A lens gathers light by the fourth power of the cosine to its axis.
    float2 offset = (uv - g.cut.xy) * g.cut.zw;
    colour *= pow(1 + dot(offset, offset), -2 * g.grade[2].w);
    if (g.grain > 0) colour *= exp2(g.grain * grainAt(int2(position.xy)));
    // One display code of stable dither keeps long gradients in clear air smooth.
    float3 display = graded(agx(colour, lerp(FILM_CONTRAST, NIGHT_CONTRAST, night)));
    float noise = interleavedNoise(position.xy) - 0.5;
    float3 step = max(1.0 / 12.92, 2.2 * sqrt(display));
    return float4(saturate(display + noise * step / 255), 1);
}
