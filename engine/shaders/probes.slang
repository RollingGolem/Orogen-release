implementing orogen;

// The light of the air around the eye, for grass, mist and mirrors, in two grids of probes. Those are cells of gather.slang that have places of their
// own behind the others. They stay where they are on the sheet while the eye moves through them; the second grid has four times the step of the first.

[[vk::binding(BIND_PROBE_LIGHT_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture3D<float4> probeLightOut;
// Each grid has two slabs: mean light from everywhere, then the first moment of its brightness.
[[vk::binding(BIND_PROBE_LIGHT, 0)]] Sampler3D<float4> probeLight;

static const int PROBE_SIDE = LAYOUT_PROBE_SIDE, PROBE_ROWS = LAYOUT_PROBE_SIDE / 2, GRIDS = 2;

struct Grid {
    float step;
    int3 first; // The lowest probe, counted from the corner of the world.
    float3 origin; // Where that one stands.
};

Grid gridOf(int grid) {
    Grid it;
    int cells = (LAYOUT_PROBE_STEP << (2 * grid)) * 4; // Fine cells to a step.
    float cell = FINE_CELL * g.scale;
    it.step = cells * cell;
    float2 part;
    int2 eye = cameraCell(0, part);
    int3 middle = int3(eye / cells, int(floor(g.eye.z / it.step)));
    // The first grid is lifted as the light volume is.
    int lift = grid == 0 ? int(LAYOUT_LIGHT_LIFT) / 2 : 1;
    it.first = middle - int3(PROBE_SIDE / 2, PROBE_SIDE / 2, PROBE_ROWS / 2 - lift);
    it.origin = float3((it.first.xy * cells - eye - part) * cell, it.first.z * it.step - g.eye.z) + 0.5 * it.step;
    return it;
}

int3 wrapped(int3 p) { return int3(p.xy % PROBE_SIDE, ((p.z % PROBE_ROWS) + PROBE_ROWS) % PROBE_ROWS); }

struct ProbeLight { float3 mean, lean; float weight; };

ProbeLight probesAt(float3 at, int grid) {
    ProbeLight l = {};
    if (grid == 0 && g.localLight <= 0) return l;
    Grid it = gridOf(grid);
    float3 p = (at - it.origin) / it.step;
    float3 size = float3(PROBE_SIDE, PROBE_SIDE, PROBE_ROWS) - 1, edge = min(p, size - p) / (0.1 * size);
    l.weight = saturate(min(edge.x, min(edge.y, edge.z)));
    if (l.weight <= 0) return l;
    float2 uv = ((it.first.xy % PROBE_SIDE) + p.xy + 0.5) / PROBE_SIDE;
    float base = floor(p.z), part = p.z - base;
    float4 a = 0, b = 0;
    [unroll] for (int k = 0; k < 2; k++) {
        float row = wrapped(int3(0, 0, it.first.z + int(base) + k)).z + 0.5 + grid * 2 * PROBE_ROWS;
        float share = k == 0 ? 1 - part : part;
        a += share * probeLight.SampleLevel(float3(uv, row / (2 * GRIDS * PROBE_ROWS)), 0);
        b += share * probeLight.SampleLevel(float3(uv, (row + PROBE_ROWS) / (2 * GRIDS * PROBE_ROWS)), 0);
    }
    l.mean = a.rgb;
    l.lean = b.xyz;
    return l;
}

// The finer grid as far as it reaches, and then the coarser.
ProbeLight probesAt(float3 at) {
    ProbeLight near = probesAt(at, 0);
    near.weight *= g.localLight;
    if (near.weight >= 1) return near;
    ProbeLight far = probesAt(at, 1);
    float whole = max(near.weight, far.weight);
    float share = whole > 0 ? near.weight / max(near.weight + (1 - near.weight) * far.weight, 1e-6) : 0;
    ProbeLight l = { lerp(far.mean, near.mean, share), lerp(far.lean, near.lean, share), whole };
    return l;
}

float3 onFace(ProbeLight l, float3 normal) {
    float mean = luma(l.mean);
    return rayLux() * l.mean * (max(PI * mean + 2 * PI * dot(l.lean, normal), 0.1 * PI * mean) / max(mean, 1e-9));
}

// What a mirror sees that way in a wood, whose crowns stand before most of the sky.
float3 underCrowns(float3 at, float3 dir, float3 open) {
    if ((g.rays & LAYOUT_RAYS_CANOPY) == 0) return open;
    ProbeLight l = probesAt(at);
    float3 up = onFace(l, AXIS_Z);
    float shade = l.weight * smoothstep(0.7, 0.25, luma(up) / max(luma(frameData[0].camSky), 1e-5));
    if (shade <= 0) return open;
    // Leaves and trunks stand all around, and the light comes through gaps overhead.
    float gaps = noiseVolume.SampleLevel(0.55 * dir + 0.3, 0).y;
    float3 wood = up / PI * lerp(0.10, 0.4 + 3.2 * smoothstep(0.45, 0.75, gaps), smoothstep(-0.1, 0.7, dir.z));
    return lerp(open, wood, shade);
}

float3 lightOnHit(Hit h, Light light) {
    ProbeLight l = probesAt(h.at + 0.5 * h.normal, 1);
    float3 guess = l.weight < 1 ? guessedLight(h, light) : 0;
    float3 lit = onFace(l, h.normal);
    if (h.thin) lit += THROUGH_LEAF * onFace(l, -h.normal);
    return lerp(guess, lit, l.weight);
}

// A probe asks from the middle of its cell, one way in each frame. Those behind the eye wait until it turns.
[shader("compute")]
[numthreads(4, 4, 2)]
void lightProbes(uint3 id : SV_DispatchThreadID) {
    const int grid = id.z / PROBE_ROWS;
    if (grid == 0 && g.localLight <= 0) return;
    const int3 cell = int3(id.xy, id.z % PROBE_ROWS), size = int3(PROBE_SIDE, PROBE_SIDE, PROBE_ROWS);
    Grid it = gridOf(grid);
    int3 q = (cell + size - wrapped(it.first)) % size;
    uint3 place = it.first + q;
    float3 at = it.origin + q * it.step;
    if (dot(at, g.forward) < -2 * it.step) return;
    // One in the ground stands on it.
    at.z += max(0, 0.4 * it.step - overGround(at));
    const uint i = LAYOUT_LIGHT_CELLS + id.x + PROBE_SIDE * (id.y + PROBE_SIDE * id.z), name = hash(place.x + hash(place.y + hash(place.z))) | 1;
    if (cellWords[nameWord(i)] != name) openCell(i, name);
    float4 light, lean;
    visit(i, CELL_WAYS, light, lean);
    for (uint rays = light.w < 16 ? 4 : 1; rays > 0; rays--) {
        float3 dir = sphere(wayOf(uint(light.w), name));
        Dice dice = { hash(name + uint(light.w)), g.frameIndex };
        float closeness;
        float3 found = tamed(gatherKind() == LAYOUT_GATHER_PATHS ? pathLight(at, dir, 0, dice) : lightAlong(at, dir, 0, 0.5 * it.step, closeness, dice));
        light += float4(found, 1);
        lean += float4(luma(found) * dir, 0);
    }
    cellRays[2 * i] = light;
    cellRays[2 * i + 1] = lean;
    int3 slot = cell + int3(0, 0, grid * 2 * PROBE_ROWS);
    probeLightOut[slot] = light / light.w;
    probeLightOut[slot + int3(0, 0, PROBE_ROWS)] = lean / light.w;
}
