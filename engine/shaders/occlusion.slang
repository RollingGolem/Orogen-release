implementing orogen;

float depthAt(int2 pixel) {
    int2 p = clamp(pixel, int2(0), int2(g.screen) - 1);
    return linearDepth(sceneDepth.Load(int3(p, 0)));
}

// Reciprocal depth is affine on a triangle. Use a centred slope there, a one-sided slope at a silhouette. As a share of the depth it
// stays within the range of a float however far the surface lies.
float3 faceNormal(int2 p, View ray) {
    float4 a = sceneDepth.GatherRed(p / g.screen), b = sceneDepth.GatherRed((p + 1) / g.screen);
    float2 left = ray.rawDepth - a.xz, right = b.zx - ray.rawDepth;
    // No pixel lies beyond the edge of the picture.
    left = select(p == 0, right, left);
    right = select(p == int2(g.screen) - 1, left, right);
    float2 slope = select(abs(left) < abs(right), left, right);
    slope = select(abs(left - right) < 0.25 * abs(slope) + 1e-6 * ray.rawDepth, 0.5 * (left + right), slope);
    float3 r = ray.dir / dot(g.forward, ray.dir);
    slope /= ray.rawDepth;
    float3 tx = g.right * (2 / g.screen.x) - r * slope.x;
    float3 ty = g.up * (-2 / g.screen.y) - r * slope.y;
    float3 normal = normalize(cross(ty, tx));
    return dot(normal, ray.dir) < -0.02 ? normal : -ray.dir;
}

// Integral of cos(theta - n) * sin(theta) from the view ray to one horizon.
float arc(float c, float2 n) {
    float s = sqrt(saturate(1 - c * c));
    return 0.5 * (n.x * s * s + n.y * (acos(clamp(c, -1, 1)) - c * s));
}

struct Ambient {
    float visibility;
    float3 transfer;
};

// Reuse the visible blocker that set the horizon. A nearest fetch keeps
// radiance and depth paired, so bright sky cannot leak across a silhouette.
float3 reflectedLight(float3 hit) {
    float3 old = previousScreen(hit, false);
    if (old.z <= 0 || any(old.xy <= 0) || any(old.xy >= 1)) return 0;
    float4 sample = history.Load(int3(int2(old.xy * g.screen), 0));
    float confidence = 1 - smoothstep(0.0025, 0.011, depthError(sample.a, old.z));
    // Bound specular outliers and repeated bounces in pre-exposed space.
    float peak = max(sample.r, max(sample.g, sample.b));
    return sample.rgb * (confidence * min(1, 0.65 / max(peak, 1e-6)));
}

// Crowns carry the shade of their own leaves, so `solid` ground, stone and walls look further around them. From afar they stand in that of others.
Ambient horizonLight<let local : bool, let solid : bool = true>(float2 pixel, View ray) {
    Ambient ambient = { 1, 0 };
    if (tracesPixels()) return ambient;
    float z = linearDepth(ray.rawDepth);
    float width = z * g.pixelAngle;
    float fade = 1 - smoothstep(1.2, 3.0, width);
    if (fade <= 0) return ambient;
    float gather = local ? g.history * detailWeight(width, 0.049, 64) : 0;

    float3 v = -ray.dir;
    float3 r = ray.dir / dot(g.forward, ray.dir);
    float3 dx = g.right * (2 / g.screen.x);
    float3 dy = g.up * (-2 / g.screen.y);
    int2 p = int2(pixel);
    float3 normal = faceNormal(p, ray);

    // Directions and distances turn from frame to frame, and the history averages them. Neighbours
    // differ only a little, or the difference would stay behind as grain.
    float phase = frac(0.35 * interleavedNoise(pixel) + sampleTurn() * GOLDEN);
    float jitter = framePhase(0);
    float2 axis = unitVector(phase * PI * 0.5);
    float range = clamp(32 * width, 0.8, solid ? 38.0 : lerp(3.0, 20.0, smoothstep(0.06, 0.3, width)));
    float radius = min(48.0, range / width);
    float lost = 0;
    float3 bent = normal;
    [unroll] for (int slice = 0; slice < 2; ++slice) {
        float3 line = dx * axis.x + dy * axis.y;
        float3 tangent = normalize(line - v * dot(v, line));
        float2 n = float2(dot(normal, v), dot(normal, tangent));
        float tilt = n.y / length(n);
        float2 base = float2(-tilt, tilt);
        float2 horizon = base;
        float3 source[2] = { 0, 0 };
        [unroll] for (int k = 0; k < 3; ++k) {
            float t = (k + frac(jitter + 0.5 * slice)) / 3;
            int2 offset = int2(round(axis * (1.0 + (radius - 1) * t * t)));
            float3 stride = dx * offset.x + dy * offset.y;
            [unroll] for (int side = 0; side < 2; ++side) {
                int way = 1 - 2 * side;
                float d = depthAt(p + way * offset);
                float3 delta = (d - z) * r + way * d * stride;
                float dist2 = dot(delta, delta);
                float c = (dot(delta, v) - width * 0.18) * rsqrt(max(dist2, 1e-10));
                float falloff = saturate(1.25 - 1.25 * dist2 / (range * range));
                float next = lerp(base[side], c, falloff);
                if (next > horizon[side]) source[side] = r * z + delta;
                horizon[side] = max(horizon[side], next);
            }
        }
        float2 flipped = float2(n.x, -n.y);
        float a = arc(base.x, n) - arc(horizon.x, n);
        float b = arc(base.y, flipped) - arc(horizon.y, flipped);
        lost += a + b;
        if (gather > 0 && a + b > 0.012) {
            // Sample one of the two arcs in proportion to its projected area.
            float choose = frac(phase * 13.37 + slice * 0.5);
            float3 hit = (a + b) * choose < a ? source[0] : source[1];
            ambient.transfer += reflectedLight(hit) * (a + b);
        }
        bent += tangent * (b - a);
        axis = float2(-axis.y, axis.x);
    }
    float sky = 1 + 0.22 * (normalize(bent).z - normal.z);
    ambient.visibility = lerp(1, saturate(exp(-1.0 * lost) * sky), fade);
    ambient.transfer *= (0.72 * PI * gather / frameData[0].postScale)
                      * min(0.46, (1 - ambient.visibility) / max(lost, 1e-4));
    return ambient;
}
