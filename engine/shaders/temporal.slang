implementing orogen;

// The stable frame before this one. Its alpha holds the binary logarithm of view depth, which
// ties a reprojected sample to its surface.
[[vk::binding(BIND_HISTORY, 0)]] Sampler2D<float4> history;
static const float SKY_DEPTH = 32.0;

// Where the unjittered history shows a straight place, or a direction of the sky, and how deep.
float3 previousScreen(float3 p, bool sky) {
    float4 q = float4(p, sky ? 0 : 1);
    float z = dot(g.previousViewProj[3], q);
    float2 xy = float2(dot(g.previousViewProj[0], q), dot(g.previousViewProj[1], q));
    return float3(xy * float2(0.5, -0.5) / max(z, 1e-6) + 0.5, z);
}

// Scene alpha is zero on a still surface, a positive wind offset here, or a negative `lakeTag`.
// Two signed offsets fit the normal, finite range of a half float: fine steps for a slow leaf, and up to 24 pixels for grass at one's feet.
static const int MOTION_STEPS = 86;
static const float MOTION_REACH = 24;

float packMotion(float2 pixels) {
    if (all(pixels == 0)) return 0;
    int2 q = int2(round(sign(pixels) * MOTION_STEPS * pow(saturate(abs(pixels) / MOTION_REACH), 2.0 / 3))) + MOTION_STEPS;
    return asfloat((113u << 23) + ((q.x + q.y * (2 * MOTION_STEPS + 1)) << 13));
}

// Pixels to where the frame before had something that the wind has moved by `delta` since.
float2 windPixels(float3 at, float3 delta) {
    if (g.history == 0 || all(delta == 0)) return 0;
    at = ontoSphere(at);
    return (previousScreen(at + delta, false).xy - previousScreen(at, false).xy) * g.screen;
}

float windMotion(float3 at, float3 delta) { return packMotion(windPixels(at, delta)); }

float2 unpackMotion(float alpha) {
    if (alpha == 0) return 0;
    int code = int((asuint(alpha) - (113u << 23)) >> 13);
    float2 q = float2(code % (2 * MOTION_STEPS + 1), code / (2 * MOTION_STEPS + 1)) / MOTION_STEPS - 1;
    return q * sqrt(abs(q)) * MOTION_REACH;
}

float depthError(float alpha, float z) {
    return abs(alpha - log2(z));
}

float3 currentColour(int2 pixel) {
    int2 at = clamp(pixel, int2(0), int2(g.screen) - 1);
    return clamp(scene.Load(int3(at, 0)).rgb * frameData[0].postScale, 0.0, 128.0);
}

// The two gathers share the centre. The remaining two corners complete the 3x3 footprint.
float closestDepth(int2 p, float raw, out int2 beside) {
    float4 a = sceneDepth.GatherRed(p / g.screen);
    float4 b = sceneDepth.GatherRed((p + 1) / g.screen);
    int2 last = int2(g.screen) - 1;
    float4 edges = float4(a.x, a.z, b.z, b.x);
    float4 corners = float4(a.w, sceneDepth.Load(int3(clamp(p + int2(1, -1), 0, last), 0)),
                           sceneDepth.Load(int3(clamp(p + int2(-1, 1), 0, last), 0)), b.y);
    float4 z = max(edges, corners);
    float near = max(max(z.x, z.y), max(z.z, z.w));
    beside = 0;
    if (near <= raw * 1.02) return raw;
    int2 side = edges.x == near ? int2(-1, 0) : edges.y == near ? int2(0, -1) :
                edges.z == near ? int2(1, 0) : edges.w == near ? int2(0, 1) :
                corners.x == near ? int2(-1, -1) : corners.y == near ? int2(1, -1) :
                corners.z == near ? int2(-1, 1) : int2(1, 1);
    beside = clamp(p + side, 0, last) - p;
    return near;
}

// An image between its texels as they are, not blurred. Collapse the two positive Catmull-Rom weights into one bilinear sample per axis, the
// `core`. Omit the four tiny corner lobes and renormalize the cross.
float4 crisply(Sampler2D<float4> image, float2 uv, float2 size, out float4 core) {
    float2 p = uv * size - 0.5;
    float2 f = frac(p), base = floor(p) + 0.5;
    float2 left = -0.5 * f * (1 - f) * (1 - f);
    float2 right = -0.5 * f * f * (1 - f);
    float2 middle = 1 - left - right;
    float2 c = (base + f * (0.5 + f * (2 - 1.5 * f)) / middle) / size;
    float2 a = (base - 1) / size, b = (base + 2) / size;
    core = image.SampleLevel(c, 0);
    float4 sides = image.SampleLevel(float2(a.x, c.y), 0) * left.x + image.SampleLevel(float2(b.x, c.y), 0) * right.x;
    float4 ends = image.SampleLevel(float2(c.x, a.y), 0) * left.y + image.SampleLevel(float2(c.x, b.y), 0) * right.y;
    return ((core * middle.x + sides) * middle.y + ends * middle.x) / (1 - (middle.x - 1) * (middle.y - 1));
}

float4 sampleHistory(float2 uv) {
    float4 core, colour = crisply(history, uv, g.screen, core);
    return float4(max(0, colour.rgb), core.a);
}

[shader("fragment")]
float4 temporalFragment(float4 position : SV_Position) : SV_Target {
    int2 pixel = int2(position.xy);
    float3 centre = currentColour(pixel);
    float raw = sceneDepth.Load(int3(pixel, 0));
    float2 uv = position.xy / g.screen;
    float3 ray = screenRay(uv);
    // Where no tile is drawn a ray can still end on the sea.
    float sea = raw == 0 ? seaDistance(g.eye.z, normalize(ray).z) : 0;
    bool sky = raw == 0 && sea <= 0;
    float motion = scene.Load(int3(pixel, 0)).a;
    float z = motion < 0 ? -motion : sea > 0 ? sea / length(ray) : linearDepth(raw);
    float logDepth = sky ? SKY_DEPTH : log2(z);
    float4 fresh = float4(centre, logDepth);
    if (g.history == 0) return fresh;
    // What stands in front moves with its whole outline: a pixel beside it that will show it at another jitter follows it too.
    float near = raw;
    int2 beside = 0;
    // Clouds that hide most of what lies behind them move as they hang.
    float away = cloudsAway(pixel, normalize(ray), sky) / length(ray);
    // Whatever of the ground still shows through one keeps its own way, or it would trail behind the cloud.
    bool clouded = away < (sky ? FAR : z) && (sky || cloudMap.Load(int3(pixel / 2, 0)).a > 0.9);
    if (motion >= 0 && !clouded) near = closestDepth(pixel, raw, beside);

    float3 prev = clouded ? previousScreen(ray * away - float3(g.wind * g.timeStep, 0), false) : previousScreen(sky ? ray : ray * z, sky);
    float2 wind = motion < 0 || clouded ? 0 : unpackMotion(motion);
    prev.xy += wind / g.screen;
    if (near > raw) {
        float edge = scene.Load(int3(pixel + beside, 0)).a;
        if (edge >= 0) {
            float2 side = beside / g.screen;
            float3 front = previousScreen(screenRay(uv + side) * linearDepth(near), false);
            if (front.z > 0) prev.xy = front.xy - side + unpackMotion(edge) / g.screen;
        }
    }
    if (prev.z <= 0 || any(prev.xy <= 0) || any(prev.xy >= 1)) return fresh;
    float4 old = sampleHistory(prev.xy);
    float velocity = length((prev.xy - uv) * g.screen);
    // Rotation alone cannot reveal a new surface behind a leaf.
    float parallax = length(g.motion) / (g.pixelAngle * min(z, exp2(old.a))) + length(wind);
    // A bilinear depth between a leaf and open sky belongs to neither.
    // Keep history where any of its four contributors supports this surface.
    float expected = sky && !clouded ? SKY_DEPTH : log2(prev.z);
    float error = clouded ? max(expected - old.a, 0) : abs(old.a - expected);
    if (error > 0.035 && parallax > 0.01 && !clouded) {
        float4 difference = abs(history.GatherAlpha(prev.xy) - expected);
        error = min(min(difference.x, difference.y), min(difference.z, difference.w));
    }
    float reject = smoothstep(0.035, 0.2, error) * saturate(parallax * 0.7);

    // Clip along the history vector in perceptual RGB, preserving hue at moving silhouettes.
    float3 mean = 0, second = 0, soft = 0, softSecond = 0;
    [unroll] for (int y = -1; y <= 1; ++y) {
        [unroll] for (int x = -1; x <= 1; ++x) {
            float3 c = x == 0 && y == 0 ? centre : currentColour(pixel + int2(x,y));
            mean += sqrt(c);
            second += c;
            float w = (2 - abs(x)) * (2 - abs(y)) / 16.0;
            soft += sqrt(c) * w;
            softSecond += c * w;
        }
    }
    // Round the footprint in motion so a bright diagonal cannot drag a trail through the centre.
    float moving = saturate(velocity * 0.15);
    mean = lerp(mean / 9, soft, 0.65 * moving);
    float3 sigma = sqrt(max(0, lerp(second / 9, softSecond, 0.65 * moving) - mean * mean));
    float3 delta = sqrt(old.rgb) - mean;
    if (motion < 0 && parallax > 0.3 && !clouded) {
        // Unfold the path through the mirror. A reflected sky moves only with the camera's rotation.
        float path = asfloat(pixels[mirrorSlot(pixel)]);
        float3 mirrored = previousScreen(path > 0 ? ray * path : ray, path == 0);
        if (mirrored.z > 0 && all(mirrored.xy > 0) && all(mirrored.xy < 1)) {
            float4 other = sampleHistory(mirrored.xy);
            float3 off = sqrt(other.rgb) - mean;
            if (dot(off, off) < dot(delta, delta) && abs(other.a - logDepth) < 0.5) {
                delta = off;
                reject = 0;
            }
        }
    }
    float3 excess = abs(delta) / (sigma * lerp(1.7, 1.1, moving) + 0.003);
    float3 clipped = mean + delta / max(1.0, max(excess.x, max(excess.y, excess.z)));
    float change = abs(luma(delta)) / max(luma(sigma) + 0.16 * luma(mean), 0.008);
    float weight = 0.10 + 0.12 * saturate(velocity * 0.25) + 0.22 * smoothstep(1.4, 3.5, change);
    if (motion < 0) weight *= restsAt(pixel) ? 0.2 : 1.8; // Water that rests tells little new.
    // What has just come into view has one sample to itself. A gap in the leaves would fill the pixel, so its neighbours join in.
    float3 result = lerp(clipped, lerp(sqrt(centre), soft, reject), lerp(weight, 1.0, reject));
    return float4(result * result, logDepth);
}
