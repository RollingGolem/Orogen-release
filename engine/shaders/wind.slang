implementing orogen;

// Gusts that roll over the land with the wind. Grass, far turf and the mist on the crests read the same ones.

// How fast they roll against the wind aloft, whose drift they follow.
static const float GUST_PACE = 0.5;

float2 windward() {
    float speed2 = dot(g.wind, g.wind);
    return speed2 > 1e-8 ? g.wind * rsqrt(speed2) : float2(1, 0);
}

// Along the wind and across it.
float2 downwind(float2 p) { return float2(dot(p, g.gustWay), dot(p, float2(-g.gustWay.y, g.gustWay.x))); }

// Places in the frame of the gusts, on the air that the drift has carried over them.
float2 onTheWind(float2 p) { return downwind(p - g.cloudDrift * GUST_PACE); }

// Broad tracts of stronger and of weaker wind, which also bend the fronts, and how far the cut through the noise has wound up or down there, so that
// no gust stands beside its like. Whole turns in 2048 m keep the wrap of `q`.
float3 windTract(float2 q) {
    float wound = dot(sin(2 * PI / 2048 * (q.x * float3(3, -2, 1) + q.y * float3(1, 1, -1))), 0.3);
    return float3(noiseVolume.SampleLevel(float3(q / float2(512, 1024), 0.13 + wound + 3 * g.time / ANIMATION_PERIOD), 0).zx - float2(0.5, GRAIN.x), wound);
}

// The strength of the gust there, from 0 to 1. Its front is steep and runs long across the wind, and it slackens slowly behind.
float gustAt(float2 q, float3 tract, float time) {
    float turn = time / ANIMATION_PERIOD, slice = 0.41 + tract.z + 7 * turn;
    q += float2(64 * tract.x, 40 * tract.y);
    float wave = noiseVolume.SampleLevel(float3(q / float2(128, 512), slice), 0).z - 0.5;
    // What is strong outruns what is weak.
    q.x -= 26 * wave;
    wave = noiseVolume.SampleLevel(float3(q / float2(128, 512), slice), 0).z - 0.5;
    float paw = noiseVolume.SampleLevel(float3(q / float2(32, 64), 0.77 + tract.z + 31 * turn), 0).z - 0.5;
    return g.gusts * smoothstep(-0.17, 0.21, wave + 0.5 * tract.x + 0.22 * paw);
}

float gustNow(float2 p) {
    float2 q = onTheWind(p);
    return gustAt(q, windTract(q), g.time);
}

// The load of that gust on what stands in it, against the stiffness of a blade of grass.
float windLoad(float gust) { return dot(g.wind, g.wind) / (22 * 22) * (0.12 + 1.7 * gust * gust); }

// How far towards the ground it lays the sward, from 0 to 1. Stems give less the lower they already lie.
float laidBy(float load) { return load / (1 + load); }

// The share of its light that a sward shows, 1 on the whole in this wind: upright, the shade between its blades, laid over, their pale faces.
float swardTone(float laid) { return 1 + 1.35 * (laid - laidBy(windLoad(0.5))); }
