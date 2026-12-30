implementing orogen;

// Water that feet, surf and rapids stir and throw about around the eye: drops in flight, waves on the shallows, and what the
// drops leave wet. The maps wrap around the eye. That of the waves counts the metres it has travelled, and those of marks and tracks
// lie on the sheet, as the terrain does.

[[vk::binding(BIND_DROPLETS, 0)]] RWStructuredBuffer<Droplet> droplets;
[[vk::binding(BIND_DROPLETS, 0)]] StructuredBuffer<Droplet> flying;
// East and north face velocity, still depth and the foam at the start of the step.
[[vk::binding(BIND_WAKE_FLOW, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> wakeFlow;
// Metres that waves lift the water, and foam.
[[vk::binding(BIND_WAKE_OUT, 0)]]
[[vk::image_format("rg16f")]]
RWTexture2D<float2> wakeOut;
[[vk::binding(BIND_WAKE, 0)]] Sampler2D<float2> wakeMap;
// The water that drops brought in this frame.
[[vk::binding(BIND_SPATTER, 0)]]
[[vk::image_format("r32ui")]]
RWTexture2D<uint> spatter;
[[vk::binding(BIND_WET_OUT, 0)]]
[[vk::image_format("r16f")]]
RWTexture2D<float> wetOut;
[[vk::binding(BIND_WET, 0)]] Sampler2D<float> wetMap;

// Metres that feet have pressed into snow, and less than none along the rim that they raise.
[[vk::binding(BIND_TRACKS_OUT, 0)]]
[[vk::image_format("r16f")]]
RWTexture2D<float> tracksOut;
[[vk::binding(BIND_TRACKS, 0)]] Sampler2D<float> trackMap;

static const uint WAKE_SIDE = LAYOUT_WAKE_SIDE, WET_SIDE = LAYOUT_WET_SIDE, PATTER_FIRST = LAYOUT_DROPS - LAYOUT_SURF_DROPS;
// Those that leaves let go come before those of surf, rapids and rain.
static const uint DRIP_FIRST = PATTER_FIRST - LAYOUT_RUNNERS, THROWN = DRIP_FIRST;
static const float WAKE_SPAN = LAYOUT_WAKE_SPAN, WET_SPAN = LAYOUT_WET_SPAN;
static const float WAKE_CELL = WAKE_SPAN / WAKE_SIDE, WET_CELL = WET_SPAN / WET_SIDE, WAKE_STEP = 1.0 / LAYOUT_WAKE_RATE;
static const float GRAVITY = 9.81;
// Waves no longer than a pace run like those of water this deep.
static const float WAKE_DEPTH = 0.13;

// How far from the eye lies what a texel stands for now, in the metres of its map, and whether it was on the map before the eye moved
// by `shift`.
float2 texelPlace(uint2 id, float side, float span, float2 eye, float2 shift, out bool kept) {
    float2 rel = (id + 0.5) * (span / side) - eye;
    rel -= span * round(rel / span);
    kept = all(abs(rel + shift) < 0.499 * span);
    return rel;
}

// Where a drop is by the eye.
float3 dropAt(Droplet d) {
    float2 rel = d.at.xy - g.travelled;
    return float3(rel - LAYOUT_DETAIL_PERIOD * round(rel / LAYOUT_DETAIL_PERIOD), d.at.z - g.eye.z);
}

// How deep the water stands, in lakes, streams and the puddles of a downpour. Negative over dry land.
float pooled(float3 at, Raster r, Footing land) {
    float depth = -land.clearance;
    if (depth > 0 || g.precipitation * (1 - g.snow) <= 0) return depth;
    float wet = precipitation(at.xy, climateAt(at.xy, land.z)).wet;
    Material m = plainMaterial(0, AXIS_Z, 1);
    Shading x = { at, AXIS_Z, 0, g.sun, 0.004 };
    float pool = rainPool(m, x, groundAt(r), sharesAt(r.lattice, r.layer), depth, wet);
    return pool > 0 ? pool : min(depth, -0.001);
}

// The way that a foot points.
float2 footAhead(float4 way) { return any(way.xy != 0) ? normalize(way.xy) : float2(0, 1); }

// Leaves the water of a drop where it lands, drawn out along its flight and frayed by the grain of the ground.
void leaveMark(float2 rel, float3 velocity, float radius, float amount) {
    float2 sheet = sheetOf(rel);
    if ((g.splashing & LAYOUT_SPLASH_MAPS) == 0 || any(abs(sheet) > 0.49 * WET_SPAN)) return;
    float2 way = any(velocity.xy != 0) ? normalize(velocity.xy) : float2(1, 0);
    float slant = 1 + 0.8 * min(length(velocity.xy) / max(abs(velocity.z), 0.3), 2);
    float2 centre = (g.detailOrigin + sheet) / WET_CELL;
    float reach = max(radius / (g.scale * WET_CELL), 0.6);
    int span = min(int(ceil(1.35 * reach * slant)), 7);
    for (int y = -span; y <= span; y++) {
        for (int x = -span; x <= span; x++) {
            int2 texel = int2(floor(centre)) + int2(x, y);
            float2 off = texel + 0.5 - centre;
            float2 own = float2(dot(off, way) / slant, dot(off, float2(-way.y, way.x)));
            float fray = 1 + 1.1 * (unit8(cellHash(texel & (WET_SIDE - 1))) - 0.5);
            float share = smoothstep(1.25, 0.45, length(own) / (reach * fray));
            if (share > 0) InterlockedAdd(spatter[uint2(texel) & (WET_SIDE - 1)], uint(share * amount * LAYOUT_WET_UNIT));
        }
    }
}

// A drop off the crown that a foot raises, or the water that a sole leaves on dry ground.
void strike(inout Droplet d, float4 blow, float4 way, uint index, uint seed) {
    float3 r = unpackSeed(seed), q = unpackSeed(hash(seed));
    Raster raster = underfoot(blow.xyz);
    Footing land = footing(raster);
    float depth = pooled(blow.xyz, raster, land);
    float2 ahead = footAhead(way), aside = float2(-ahead.y, ahead.x);
    if (depth > 0.003) {
        // Thin water has little to give, and in deep water a foot meets the surface no more.
        float force = length(way.xyz);
        if (r.z > smoothstep(0.0, 0.03, depth) * exp(-3.2 * depth / max(2, force * force)) + 0.05) return;
        float run = saturate(length(way.xy) / 5);
        // Lobes of the crown reach further than what lies between them.
        float turn = 2 * PI * r.x, lobes = 0.75 + 0.5 * unit8(hash(uint(turn * 2.6) + g.splashSeed * 7919));
        float2 out = normalize(unitVector(turn) + 0.9 * run * ahead);
        float speed = force * lobes * (0.32 + 1.25 * q.x * q.x), rise = lerp(0.40, 1.20, q.y);
        d.velocity = float3(out * (speed * cos(rise)) + 0.35 * way.xy, speed * sin(rise));
        d.radius = 0.0011 + 0.0030 * r.y * r.y + 0.0050 * pow(q.z, 7);
        float3 at = blow.xyz;
        at.xy += out * (0.06 + 0.06 * r.y);
        at.z = land.z + depth - g.eye.z + 0.01;
        at += d.velocity * (r.z * g.splashStep);
        d.at = driftAt(at);
        d.age = 0;
        return;
    }
    // Heel, waist and ball of a sole.
    const uint PRINT = 150;
    if (index < PRINT) {
        float along = 2 * r.x - 1, wide = along < -0.3 ? 0.034 : lerp(0.024, 0.047, smoothstep(-0.3, 0.35, along));
        wide *= sqrt(saturate(1 - pow(abs(along), 6)));
        float2 at = blow.xy + ahead * (0.135 * along) + aside * ((2 * r.y - 1) * wide);
        if (q.x < 0.35 + way.w) leaveMark(at, 0, 0.009 + 0.006 * q.y, 1.3 * way.w * way.w);
    } else if (r.z < 0.6 * way.w * way.w) {
        // Wet legs drip.
        d.velocity = float3(0.4 * way.xy + 0.5 * (q.xy - 0.5), 0.6 * q.z);
        d.radius = 0.0008 + 0.0016 * r.y;
        d.at = driftAt(blow.xyz + float3(0.14 * (r.xy - 0.5) + ahead * 0.1, 0.05 + 0.4 * q.x));
        d.age = 0;
    }
}

// Surf that breaks on the shore, and rapids that run against stones. The drops of a group burst from one place.
void burst(inout Droplet d, uint id) {
    uint seed = hash(id / 32 ^ hash(g.splashSeed + 0x51f15e5u));
    float3 r = unpackSeed(seed);
    if (r.z > 1.6 * g.splashStep) return;
    float3 at = float3(unitVector(2 * PI * r.x) * (13 * sqrt(r.y)), 0);
    Raster raster = underfoot(at);
    Footing land = footing(raster);
    at.z = land.z - g.eye.z;
    float depth = -land.clearance, force = 0;
    if (depth < -0.12 || depth > 1.2) return;
    float2 way = -flatDirection(float3(land.slope, 0));
    float sea = sharesAt(raster.lattice, raster.layer).salt * saturate(1 - abs(land.z + depth) / 0.5);
    if (sea > 0 && depth < 0.5) {
        Waves w = (Waves)0;
        oceanSwell(w, at, AXIS_Z, sea, max(depth, 0.1), 0.05, 1);
        force = 1.4 * smoothstep(0.01, 0.06, w.rise);
        way = -way;
    }
    if (depth > 0.02) {
        int4 h = waterPatch(raster);
        float2 fall = watered(h) ? lerp(float2(h.yz - h.xx), float2(h.ww - h.zy), frac(raster.lattice.yx)) * (MM / raster.cell) : 0;
        float rapid = smoothstep(0.03, 0.30, length(fall));
        if (rapid > 0) {
            way = -normalize(fall);
            Hit stone = trace(at + float3(0, 0, depth + 0.03), float3(way, 0), 0, 1.5, SOLID);
            if (stone.found) at.xy = stone.at.xy - 0.05 * way;
            force = max(force, rapid * (stone.found ? 1.3 : 0.45));
        }
    }
    if (force < 0.15) return;
    float3 own = unpackSeed(hash(seed ^ id * GOLDEN_HASH)), other = unpackSeed(hash(seed + id * 31));
    float speed = force * (0.8 + 1.9 * own.x * own.x), rise = lerp(0.6, 1.35, own.y);
    float2 out = normalize(0.9 * way + unitVector(2 * PI * own.z));
    d.velocity = float3(out * (speed * cos(rise)), speed * sin(rise));
    d.radius = 0.0007 + 0.0014 * other.x + 0.0035 * pow(other.y, 8);
    at.xy += 0.5 * (other.xy - 0.5);
    d.at = driftAt(at + float3(0, 0, max(depth, 0) + 0.01));
    d.age = -0.12 * other.z; // They leave one after the other.
}

// The crown of a raindrop that meets the ground, whose droplets leave one place together.
void patter(inout Droplet d, uint id) {
    uint seed = hash(id / 6 ^ hash(g.splashSeed * 31 + 5));
    float3 r = unpackSeed(seed);
    if (r.z > 5 * g.splashStep * drenching(g.precipitation)) return;
    float3 at = float3(unitVector(2 * PI * r.x) * (6 * sqrt(r.y)), 0) + float3(2.5 * flatDirection(g.forward), 0);
    Raster raster = underfoot(at);
    Footing land = footing(raster);
    at.z = land.z - min(land.clearance, 0) - g.eye.z + 0.004;
    if (blocked(at, AXIS_Z, 0.05, 60) && unit8(seed >> 3) > 0.3) return;
    float3 own = unpackSeed(hash(seed ^ id * GOLDEN_HASH));
    float speed = 0.7 + 0.9 * own.x, rise = lerp(0.9, 1.35, own.y);
    d.velocity = float3(unitVector((id % 6 + own.z) * (PI / 3)) * (speed * cos(rise)), speed * sin(rise));
    d.radius = 0.0003 + 0.0006 * own.x * own.z;
    d.at = driftAt(at);
    d.age = 0;
}

// What a drip throws up where it strikes.
void shatter(float3 at, float3 normal, Droplet from, uint id) {
    const uint CROWN = 18;
    for (uint k = 0; k < CROWN; k++) {
        uint slot = id * CROWN + k;
        float3 r = unpackSeed(hash(slot ^ hash(g.splashSeed)));
        Droplet d;
        float2 out = unitVector((k + r.x) * (2 * PI / CROWN));
        d.velocity = (normal * (0.7 + 0.8 * r.y * r.y) + float3(out * (0.35 + 0.6 * r.z), 0)) * min(0.26 * length(from.velocity), 1.2);
        d.radius = from.radius * (0.16 + 0.30 * r.x * r.y);
        at += 0.0004 * normal;
        d.at = driftAt(at);
        d.age = 0;
        droplets[PATTER_FIRST + slot % LAYOUT_SURF_DROPS] = d;
    }
}

[shader("compute")]
[numthreads(64, 1, 1)]
void flyDrops(uint3 thread : SV_DispatchThreadID) {
    uint id = thread.x;
    Droplet d = droplets[id];
    bool lived = d.radius > 0;
    if (id < THROWN) {
        uint place = (id + THROWN - g.firstDrop) % THROWN;
        for (uint b = 0; b < LAYOUT_BLOWS; b++) {
            uint count = uint(g.blows[b].w);
            if (place < count) {
                d.radius = 0;
                strike(d, g.blows[b], g.blowWays[b], place, hash(id ^ hash(g.splashSeed)));
                droplets[id] = d;
                return;
            }
            place -= count;
        }
    } else if (!lived && id >= PATTER_FIRST && (g.surf > 0 || (g.splashing & LAYOUT_SPLASH_RAIN) != 0)) {
        if (g.surf > 0 && (id & 32) == 0) burst(d, id);
        else if ((g.splashing & LAYOUT_SPLASH_RAIN) != 0) patter(d, id);
        if (d.radius > 0) droplets[id] = d;
        return;
    }
    if (!lived) return;
    float dt = g.splashStep;
    d.age += dt;
    if (d.age <= 0) {
        droplets[id] = d;
        return;
    }
    // Small drops soon go with the air.
    float3 air = float3(0.2 * g.wind, 0), against = d.velocity - air;
    float swiftest = 9 * sqrt(saturate(d.radius / 0.0032));
    d.velocity = air + against / (1 + GRAVITY * length(against) / (swiftest * swiftest) * dt);
    d.velocity.z -= GRAVITY * dt;
    float3 from = dropAt(d), step = d.velocity * dt;
    float far = length(step);
    float3 normal = AXIS_Z;
    bool landed = false, drowned = false;
    Hit stone = trace(from, step / max(far, 1e-6), 0, far + d.radius, SOLID);
    float3 to = from + step;
    if (stone.found) {
        to = stone.at;
        normal = stone.normal;
        landed = true;
    }
    // So does whatever else the frame before saw in its way: leaves, blades and litter.
    if (!landed && g.history > 0) {
        float4 clip = project(to);
        int2 pixel = int2(screenUV(clip) * g.screen);
        if (clip.w > LAYOUT_NEAR && all(pixel >= 0) && all(pixel < int2(g.screen))) {
            float seen = linearDepth(sceneDepth.Load(int3(pixel, 0))), before = dot(from, g.forward);
            if (d.age > 0.03 && before < seen - 0.002 && clip.w >= seen - 0.002) {
                to = from + step * saturate((seen - before) / (clip.w - before));
                landed = true;
            }
        }
    }
    Raster r = underfoot(to);
    Footing land = footing(r);
    float level = land.z - land.clearance, height = g.eye.z + to.z;
    if (land.clearance < -0.003 && height < level) {
        drowned = true;
    } else if (height < land.z) {
        landed = true;
        to.z = land.z - g.eye.z;
        normal = normalize(float3(-land.slope, 1));
    }
    if (landed || drowned) {
        // A drop spreads to several times its width.
        leaveMark(to.xy, d.velocity, drowned ? 0.012 : 5.5 * d.radius, drowned ? min(1, 3e6 * d.radius * d.radius * d.radius * 9) : 0.45 + 160 * d.radius);
        float into = dot(d.velocity, normal);
        if (landed && d.radius > 0.0009 && into < -1) {
            if (id >= DRIP_FIRST && id < PATTER_FIRST) shatter(to, normal, d, id);
            // What does not stay flies on in a smaller drop.
            float3 fling = unpackSeed(hash(id + g.splashSeed)) - 0.5;
            d.velocity = 0.45 * (d.velocity - into * normal) - 0.22 * into * normal + 0.5 * fling;
            d.radius *= 0.5;
            to += 0.004 * normal;
        } else d.radius = 0;
    }
    if (d.age > 5 || any(abs(to.xy) > 0.48 * WET_SPAN)) d.radius = 0;
    d.at = driftAt(to);
    droplets[id] = d;
}

// Shallow water. What drops and feet did to it this frame, and where it stands.
[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void stirWake(uint2 id : SV_DispatchThreadID) {
    bool kept;
    float2 rel = texelPlace(id, WAKE_SIDE, WAKE_SPAN, g.travelled, g.splashShift, kept);
    float4 flow = kept ? wakeFlow[id] : 0;
    float2 wave = kept ? wakeOut[id] : 0;
    float3 at = float3(rel, g.floorHeight - g.eye.z);
    Raster r = underfoot(at);
    Footing land = footing(r);
    float depth = r.layer < 0 ? -1 : pooled(at, r, land);
    flow.z = clamp(depth, -1, 4);
    if (depth <= 0) {
        wakeFlow[id] = float4(0, 0, flow.z, 0);
        wakeOut[id] = 0;
        return;
    }
    // Waves die out towards the edge of the map instead of coming in on the other side.
    float2 off = abs(rel);
    float calm = exp(-g.splashStep * (0.35 + 14 * smoothstep(0.40, 0.49, max(off.x, off.y) / WAKE_SPAN)));
    flow.xy *= calm;
    wave *= float2(calm, exp(-1.1 * g.splashStep));
    for (uint b = 0; b < LAYOUT_BLOWS; b++) {
        float4 blow = g.blows[b], way = g.blowWays[b];
        if (way.w <= 0) continue;
        bool wading = blow.w == 0;
        float2 d = rel - blow.xy;
        float reach = wading ? 0.15 : 0.062, q = dot(d, d) / (reach * reach);
        if (q > 9 || blow.z + g.eye.z > land.z + depth + 0.05) continue;
        float bell = exp(-q);
        if (wading) {
            // Legs drag the water along.
            flow.xy = lerp(flow.xy, 0.75 * way.xy, bell * saturate(9 * g.splashStep));
        } else {
            float dent = min(0.8 * depth, 0.020 + 0.016 * length(way.xyz));
            wave.x -= dent * (1 - q) * bell;
            flow.xy += (0.25 * way.xy + 0.42 * length(way.xyz) * d / reach) * bell;
            wave.y = max(wave.y, saturate(0.16 * length(way.xyz)) * exp(-0.5 * q));
        }
    }
    float fallen = min(spatter[uint2(int2(floor(localAt(at).xy / WET_CELL))) & (WET_SIDE - 1)] / float(LAYOUT_WET_UNIT), 1);
    wave.x -= min(0.012 * fallen, 0.5 * depth);
    wave.y = max(wave.y, 0.30 * fallen);
    wakeFlow[id] = flow;
    wakeOut[id] = wave;
}

uint2 beside(uint2 id, int x, int y) { return (id + uint2(int2(x, y))) & (WAKE_SIDE - 1); }

// How deep waves run from one cell to the next, if water joins them.
float strait(float a, float b) { return min(a, b) > 0 ? min(0.5 * (a + b), WAKE_DEPTH) : 0; }

[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void pushWake(uint2 id : SV_DispatchThreadID) {
    float4 flow = wakeFlow[id];
    if (flow.z <= 0) return;
    float2 wave = wakeOut[id];
    float2 ahead = float2(wakeOut[beside(id, 1, 0)].x, wakeOut[beside(id, 0, 1)].x);
    // The bed holds thin water back.
    float drag = 1 + WAKE_STEP * (0.25 + (0.012 + 0.045 * length(flow.xy)) / max(flow.z + wave.x, 0.004));
    flow.xy = clamp((flow.xy - GRAVITY * WAKE_STEP / WAKE_CELL * (ahead - wave.x)) / drag, -1.4, 1.4);
    flow.w = wave.y;
    wakeFlow[id] = flow;
}

[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void liftWake(uint2 id : SV_DispatchThreadID) {
    float4 flow = wakeFlow[id];
    if (flow.z <= 0) return;
    float2 wave = wakeOut[id];
    float4 west = wakeFlow[beside(id, -1, 0)], south = wakeFlow[beside(id, 0, -1)];
    float4 east = wakeFlow[beside(id, 1, 0)], north = wakeFlow[beside(id, 0, 1)];
    float4 depth = float4(strait(flow.z, west.z), strait(flow.z, south.z), strait(flow.z, east.z), strait(flow.z, north.z));
    float4 inward = float4(west.x, south.y, -flow.x, -flow.y);
    float change = (WAKE_STEP / WAKE_CELL) * dot(inward, depth);
    wave.x = clamp(wave.x + change, -min(0.9 * flow.z, 0.2), 0.2);
    // Carry the bubbles in with the water. A dry neighbour cannot supply foam.
    float4 weights = (WAKE_STEP / WAKE_CELL) * max(inward, 0) * saturate(depth / clamp(flow.z, 0.01, WAKE_DEPTH));
    float incoming = dot(weights, 1);
    float foam = dot(weights, float4(west.w, south.w, east.w, north.w));
    wave.y += (foam - incoming * wave.y) / max(incoming, 1);
    float breaking = max(0, change - 0.55 * WAKE_STEP * WAKE_DEPTH) * saturate(flow.z / 0.03);
    wave.y += (1 - wave.y) * saturate(3.5 * breaking);
    wakeOut[id] = wave;
}

// Presses a sole into the snow and pushes some of it up around. What an earlier step left stays under the deeper of the two.
float trodden(float track, float2 rel, float4 blow, float4 way) {
    float2 off = rel - blow.xy;
    if (dot(off, off) > 0.09) return track;
    float2 ahead = footAhead(way);
    float along = dot(off, ahead) / 0.145, aside = dot(off, float2(-ahead.y, ahead.x));
    // Heel, waist and ball of a boot.
    float wide = lerp(0.036, 0.052, smoothstep(-0.3, 0.35, along)) - 0.008 * exp(-12 * (along + 0.1) * (along + 0.1));
    float out = max(abs(along) - 0.72, 0) * 0.145;
    float edge = sqrt(aside * aside + out * out) - wide;
    float2 grit = noiseVolume.SampleLevel(float3(localAt(float3(rel, 0)).xy * 4, 0.3), 0).xy - GRAIN;
    float crumbs = 2 * grit.x;
    float load = saturate((length(way.xy) - 1.2 * way.z) / 6);
    float heel = smoothstep(-0.18, -0.62, along);
    float deep = 0.045 + 0.044 * load + 0.013 * heel + 0.005 * sin(24 * along + 28 * abs(aside)) + 0.02 * grit.y;
    float pressed = deep * smoothstep(0.016, -0.016, edge + 0.012 * crumbs), rim = edge - 0.030;
    float pushed = 0.22 * deep * (1 + crumbs) * exp(-rim * rim / 0.00032);
    if (pressed > 0.002) return max(track, pressed);
    return track > 0 ? track : min(track, -pushed);
}

struct Track {
    float2 slope;
    float deep;
};

Track trackAt(float3 at, float pixel) {
    Track track = (Track)0;
    float2 sheet = sheetOf(at.xy), off = abs(sheet);
    float edge = max(off.x, off.y) / WET_SPAN, shown = detailWeight(pixel, 0.045, 30);
    if ((g.splashing & LAYOUT_SPLASH_TRACKS) == 0 || edge >= 0.49 || shown <= 0) return track;
    float2 uv = (g.detailOrigin + sheet) / WET_SPAN;
    shown *= smoothstep(0.49, 0.44, edge);
    track.deep = shown * trackMap.SampleLevel(uv, 0);
    if (track.deep == 0) return track;
    // Centre the gradient on the shaded point, so it stays continuous at texel edges.
    const float2 step = float2(0.75 / WET_SIDE, 0);
    float2 lo = float2(trackMap.SampleLevel(uv - step, 0), trackMap.SampleLevel(uv - step.yx, 0));
    float2 hi = float2(trackMap.SampleLevel(uv + step, 0), trackMap.SampleLevel(uv + step.yx, 0));
    track.slope = shown * (lo - hi) / (1.5 * g.scale * WET_CELL);
    return track;
}

// What the drops left sinks in and dries, first the film and then the stain. Waves wash over the edge of the bank.
[shader("compute")]
[numthreads(LAYOUT_RIPPLE_GROUP, LAYOUT_RIPPLE_GROUP, 1)]
void dryMarks(uint2 id : SV_DispatchThreadID) {
    bool kept;
    float2 rel = mapOf(texelPlace(id, WET_SIDE, WET_SPAN, g.detailOrigin, g.splashShift / g.scale, kept));
    float wet = kept ? wetOut[id] : 0;
    uint fresh = spatter[id];
    if (fresh != 0) {
        wet = min(1, wet + fresh / float(LAYOUT_WET_UNIT));
        spatter[id] = 0;
    }
    if (all(abs(rel) < 0.45 * WAKE_SPAN)) {
        uint2 cell = uint2(int2(floor((g.travelled + rel) / WAKE_CELL))) & (WAKE_SIDE - 1);
        float depth = wakeFlow[cell].z;
        // Stones stand dry out of deeper water.
        if (depth > -0.06 && depth <= 0) {
            float lift = 0;
            [unroll] for (uint k = 0; k < 4; k++) {
                int2 way = (k & 1) == 0 ? int2(5, 0) : int2(0, 5);
                lift = max(lift, wakeOut[beside(cell, k < 2 ? way.x : -way.x, k < 2 ? way.y : -way.y)].x);
            }
            if (lift + depth > 0) wet = 1;
        }
    }
    if (wet > 0) {
        float pores = unit8(cellHash(int2(id >> 2)) >> 4) + unit8(cellHash(int2(id)));
        float dry = (wet > 0.7 ? 0.030 : 0.015) * (0.45 + 0.55 * pores) * (1 - 0.95 * saturate(3 * g.precipitation));
        wet = max(0, wet - g.splashStep * dry);
    }
    wetOut[id] = wet;
    if ((g.splashing & LAYOUT_SPLASH_TRACKS) == 0) {
        if (!kept) tracksOut[id] = 0;
        return;
    }
    float track = kept ? tracksOut[id] : 0;
    for (uint b = 0; b < LAYOUT_BLOWS; b++) if (g.blowWays[b].w > 0 && g.blows[b].w > 0) track = trodden(track, rel, g.blows[b], g.blowWays[b]);
    // Falling snow fills them.
    track *= 1 - saturate(g.splashStep * 0.01 * g.precipitation * g.snow);
    tracksOut[id] = track;
}

// How wet drops, waves and soles have made a surface whose grain stands so high. Little darkens dry pores, and hollows dry last.
float spattered(float3 at, float height) {
    float2 sheet = sheetOf(at.xy), off = abs(sheet);
    float edge = max(off.x, off.y) / WET_SPAN;
    if ((g.splashing & LAYOUT_SPLASH_MAPS) == 0 || edge >= 0.495) return 0;
    float wet = wetMap.SampleLevel((g.detailOrigin + sheet) / WET_SPAN, 0) * smoothstep(0.495, 0.44, edge);
    return wet > 0.01 ? smoothstep(0.04, 0.42, wet + 0.16 * (0.5 - height)) * saturate(12 * wet) : 0;
}

// The waves around the eye, on whatever water they run over.
struct Wake {
    float2 slope;
    float rise, foam, bend; // `bend` is how sharply the surface arches, per metre.
};

Wake wakeAt(float3 at, float pixel) {
    Wake wake = (Wake)0;
    float2 off = abs(at.xy);
    float shown = detailWeight(pixel, 0.03, 40);
    if ((g.splashing & LAYOUT_SPLASH_MAPS) == 0 || max(off.x, off.y) > 0.48 * WAKE_SPAN || shown == 0) return wake;
    float2 uv = driftAt(at).xy / WAKE_SPAN, here = wakeMap.SampleLevel(uv, 0);
    const float2 SIDE = float2(1.0 / WAKE_SIDE, 0);
    float4 around = float4(wakeMap.SampleLevel(uv + SIDE, 0).x, wakeMap.SampleLevel(uv - SIDE, 0).x,
                           wakeMap.SampleLevel(uv + SIDE.yx, 0).x, wakeMap.SampleLevel(uv - SIDE.yx, 0).x);
    wake.slope = shown * (around.xz - around.yw) / (2 * WAKE_CELL);
    wake.rise = here.x;
    wake.foam = shown * here.y;
    wake.bend = shown * (4 * here.x - dot(around, 1)) / (WAKE_CELL * WAKE_CELL);
    return wake;
}

void addWake(inout Waves w, float3 at, float pixel, float depth) {
    Wake wake = wakeAt(at, pixel);
    // The grid rounds off the short waves, which would be the steepest.
    w.slope += 1.7 * wake.slope;
    w.rise += wake.rise;
    // Each crest is a lens that gathers the sun on the bed.
    w.focus += clamp((1 - INV_WATER_IOR) * 2 * wake.bend * clamp(depth, 0, 0.6), -1.5, 0.7);
    if (wake.foam > 0.02) {
        // It breaks up into bubbles as it thins.
        float2 p = driftAt(at).xy;
        float lace = noiseVolume.SampleLevel(float3(p * 2, g.time * 0.5), 0).y + 0.6 * noiseVolume.SampleLevel(float3(p * 8, g.time * 0.7), 0).y - 1.6 * GRAIN.y;
        w.foam = max(w.foam, 0.6 * smoothstep(0.35, 1.0, wake.foam + 1.1 * lace));
    }
}

// Half as long as the shutter is open, a hundredth of a second at most.
float openFor() { return clamp(0.5 * g.splashStep, 0.0005, 0.005); }

struct DropVertex {
    float4 position : SV_Position;
    float2 across : TEXCOORD0;
    nointerpolation float3 light : TEXCOORD1;
    nointerpolation float3 centre : TEXCOORD2; // Its place on the screen, and how much of a pixel it fills.
    nointerpolation float2 along : TEXCOORD3;
    float3 ray : TEXCOORD4;
    nointerpolation float3 sky : TEXCOORD5;
    nointerpolation uint name : ID; // One above its number, if it is near enough to show its shape.
};

[shader("vertex")]
DropVertex dropVertex(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    DropVertex v = (DropVertex)0;
    Droplet d = flying[instance];
    if (d.radius <= 0 || d.age < 0) return v;
    float3 at = dropAt(d);
    float far = length(at);
    // None lands on the eye.
    float near = smoothstep(0.35, 0.7, far);
    if (near == 0 || dot(at, g.forward) < LAYOUT_NEAR) return v;
    float2 corner = QUAD[vertex];
    float radius = max(d.radius, 0.8 * g.pixelAngle * far);
    float3 streak = d.velocity * openFor();
    float3 flat = streak - at * (dot(streak, at) / (far * far));
    float long = length(flat);
    float3 along = long > 1e-5 ? flat / long : normalize(cross(at, AXIS_Z));
    float3 side = normalize(cross(along, at));
    float stretch = radius + long;
    // The film has settled the jitter of the projection.
    bool close = d.radius > 2.5 * g.pixelAngle * far;
    if (close) corner *= 1.25;
    v.ray = at + side * (corner.x * radius) + along * (corner.y * stretch);
    v.name = close ? instance + 1 : 0;
    v.position = project(v.ray);
    v.position.xy -= g.jitter * float2(2, -2) / g.screen * v.position.w;
    v.across = corner;
    float drawn = d.radius / radius;
    v.centre = float3(screenUV(project(at)), near * min(1, drawn * drawn * lerp(1, radius / stretch, 0.5) * 1.6));
    v.along = float2(dot(along, g.right) / length(g.right), dot(along, g.up) / length(g.up));
    Raster land = underfoot(at);
    Light light = lightAt(at, openAt(land.lattice, land.layer));
    float sun = any(light.sun > 0) ? sunlitFast(at, 0.05) : 0;
    v.light = light.sun * sun;
    v.sky = light.sky;
    return v;
}

// Each is a ball lens. Towards its rim it bends the view the other way until the sky shows in its lower half, and it gathers the sun.
[shader("fragment")]
float4 dropFragment(DropVertex v) : SV_Target {
    if (v.position.z < sceneDepth.Load(int3(int2(v.position.xy), 0))) discard;
    if (v.name > 0) {
        Droplet d = flying[v.name - 1];
        float4 shown;
        if (!flyingDrop(d, dropAt(d), normalize(v.ray), v.sky, v.light, shown)) discard;
        return shown * v.centre.z * float4(frameData[0].postScale.xxx, 1);
    }
    float inside = dot(v.across, v.across);
    if (inside >= 1) discard;
    float2 bulge = v.across.x * float2(v.along.y, -v.along.x) + v.across.y * v.along;
    float3 right = normalize(g.right), top = normalize(g.up), ray = normalize(screenRay(v.centre.xy));
    float up = sqrt(1 - inside);
    float3 normal = normalize(bulge.x * right + bulge.y * top - up * ray);
    float3 bent = normalize(ray * (0.35 + up) - 1.5 * (bulge.x * right + bulge.y * top));
    float2 uv = saturate(v.centre.xy + float2(-bulge.x, bulge.y) * float2(0.09, 0.16) * (0.4 + inside));
    float3 behind = scene.Load(int3(int2(uv * (g.screen - 1)), 0)).rgb, sky = frameData[0].camSky / PI;
    float3 colour = lerp(0.9 * behind, 1.1 * sky, smoothstep(-0.15, 0.35, bent.z));
    colour = lerp(colour, sky * smoothstep(-0.3, 0.4, reflect(ray, normal).z), 0.02 + 0.6 * pow(1 - up, 5));
    float3 halfway = normalize(g.sun - ray);
    colour += v.light * (0.02 * min(ggxD(saturate(dot(normal, halfway)), 0.004), 60) + 0.15 * pow(saturate(dot(bent, g.sun)), 24));
    float alpha = v.centre.z * smoothstep(1, 0.75, inside);
    return float4(colour * alpha * frameData[0].postScale, alpha);
}
