implementing orogen;

// A picture of the root tile, south first, and where a grid of longitudes and latitudes lies on it.
[[vk::binding(BIND_CHART, 0)]]
Sampler2D<float4> chart;
[[vk::binding(BIND_CHART_PLACES, 0)]]
Texture2D<float2> chartPlaces;

float2 chartOff(float2 pixel) { return (pixel - g.screen / 2) * float2(1, -1) * g.chartScale; }

// The unit vector from the Earth's centre to what a pixel shows of the globe, as `Chart.pointed` has it, or to its rim.
float3 chartUp(float2 pixel) {
    float2 off = chartOff(pixel), sine, cosine;
    sincos(g.chartCentre, sine, cosine);
    float3 eye = float3(cosine.x * cosine.y, cosine.x * sine.y, sine.x), right = float3(-sine.y, cosine.y, 0);
    return off.x * right + off.y * cross(eye, right) + sqrt(max(1 - dot(off, off), 0)) * eye;
}

// Where a place of the globe lies on the picture. Across a tear of the sheet the grid has neighbours that lie far apart there.
float2 chartUV(float3 up) {
    const float LEAP = 0.01;
    int2 size;
    chartPlaces.GetDimensions(size.x, size.y);
    float2 at = float2(atan2(up.y, up.x) / (2 * PI) + 0.5, atan2(up.z, length(up.xy)) / PI + 0.5) * size - 0.5, share = frac(at), sum = 0;
    int2 first = int2(floor(at));
    float2 nearest = chartPlaces[int2((first.x + (share.x > 0.5) + size.x) % size.x, clamp(first.y + (share.y > 0.5), 0, size.y - 1))];
    for (int k = 0; k < 4; k++) {
        int2 corner = int2(k & 1, k >> 1);
        float2 uv = chartPlaces[int2((first.x + corner.x + size.x) % size.x, clamp(first.y + corner.y, 0, size.y - 1))];
        float2 weight = lerp(1 - share, share, corner);
        sum += weight.x * weight.y * (any(abs(uv - nearest) > LEAP) ? nearest : uv);
    }
    return sum;
}

// The weather map covers the root tile while the chart is open. The place it is asked for to answer for one on the chart.
float2 chartPlace(float2 uv) { return g.weatherCentre + (uv - 0.5) * g.weatherSide; }

// An arrow in each square of the screen, as long as the wind there is strong. Its share of the pixel.
float windArrow(float2 pixel) {
    const float SQUARE = 44 * g.screen.y / 1080;
    float2 cell = (floor(pixel / SQUARE) + 0.5) * SQUARE;
    if (length(chartOff(cell)) > 0.97) return 0;
    float2 uv = chartUV(chartUp(cell));
    // One whole texel, for those beyond the sheet are blank.
    float2 texel = weatherTexel(chartPlace((floor(uv * LAYOUT_WEATHER_MAP) + 0.5) / LAYOUT_WEATHER_MAP), 2).xy;
    if (all(texel == 0)) return 0;
    float2 wind = (texel - 0.5) * (2 * LAYOUT_WEATHER_WIND);
    float speed = length(wind);
    // The sheet lies turned on the globe, by what a pixel to the right and one down move on it.
    float2 right = chartUV(chartUp(cell + float2(1, 0))) - uv, down = chartUV(chartUp(cell + float2(0, 1))) - uv;
    float2 way = float2(wind.x * down.y - wind.y * down.x, right.x * wind.y - right.y * wind.x) * sign(right.x * down.y - right.y * down.x);
    if (all(way == 0)) return 0;
    way = normalize(way * 1e6);
    float2 off = (pixel - cell) / SQUARE;
    float along = dot(off, way), across = abs(dot(off, float2(-way.y, way.x)));
    float reach = 0.42 * saturate(speed / 20) + 0.06;
    float shaft = max(across - 0.016, abs(along) - reach), head = max(along - reach - 0.03, across - 0.5 * (reach + 0.03 - along) * step(reach - 0.13, along));
    return smoothstep(0.75, -0.75, min(shaft, along > reach - 0.13 ? head : 1) * SQUARE);
}

// Where there is some of a cloud, noise draws it as billows, streaks or flocks.
float flecked(float share, float noise) { return share + noise * smoothstep(0, 0.3, share); }

float3 chartColour(float3 up, float2 uv, float2 across, float2 along) {
    float3 colour = chart.SampleGrad(uv, across, along).rgb;
    if (g.chartWeather == 0) return colour;
    Conditions conditions = weatherAt(chartPlace(uv));
    Fair fair = fairAt(chartPlace(uv));
    float3 turned = float3(0.8 * up.x + 0.6 * up.y, 0.8 * up.y - 0.6 * up.x, up.z);
    float2 billow = noiseVolume.SampleLevel(up * 1.2, 0).xy + 0.8 * noiseVolume.SampleLevel(turned * 4.4, 0).xy
                  + 0.5 * noiseVolume.SampleLevel(turned.yzx * 13.5, 0).xy - 2.3 * GRAIN;
    float streaks = noiseVolume.SampleLevel(up * float3(3.2, 3.2, 8), 0).x - GRAIN.x;
    colour = lerp(colour, 0.62, 0.30 * smoothstep(0.35, 1.1, flecked(fair.high, 0.9 * streaks)));
    colour = lerp(colour, 0.70, 0.35 * smoothstep(0.35, 1.1, flecked(fair.middle, 0.7 * billow.y)));
    colour = lerp(colour, 0.86, 0.45 * smoothstep(0.55, 1.1, flecked(fair.cumulus, 1.3 * billow.y)));
    colour = lerp(colour, 0.82 + 0.3 * billow.x, 0.82 * smoothstep(0.12, 0.85, flecked(conditions.cloud, 0.7 * billow.x)));
    float3 falling = lerp(float3(0.05, 0.2, 0.7), float3(0.75, 0.95, 1), frost(climateOn(uv, 0, 0).temperature));
    colour = lerp(colour, falling, 0.85 * saturate(1.2 * drenching(conditions.rain)));
    return lerp(colour, float3(0.45, 0.2, 0.05), 0.75 * fair.dust);
}

[shader("fragment")]
float4 mapFragment(float4 position : SV_Position) : SV_Target {
    float far = length(chartOff(position.xy)), high = sqrt(saturate(1 - far * far));
    // The air shines beyond the rim, and lies thicker over the ground the nearer to it.
    float3 air = float3(0.16, 0.36, 0.72), beyond = 0.004 + 0.5 * air * exp(-32 * max(far - 1, 0));
    float within = saturate((1 - far) / g.chartScale + 0.5);
    if (within == 0) return float4(beyond, 1);
    float3 up = chartUp(position.xy);
    float2 uv = chartUV(up), across = ddx(uv), along = ddy(uv);
    // Beside a tear they are leaps.
    float most = 40 * g.chartScale * PLANET / ROOT;
    across = dot(across, across) < most * most ? across : 0;
    along = dot(along, along) < most * most ? along : 0;
    float3 colour = chartColour(up, uv, across, along);
    if (g.chartWeather != 0) colour = lerp(colour, 1, 0.5 * windArrow(position.xy));
    colour = lerp(colour * lerp(0.45, 1, sqrt(high)), air, 0.55 * exp(-6 * high));
    return float4(lerp(beyond, colour, within), 1);
}
