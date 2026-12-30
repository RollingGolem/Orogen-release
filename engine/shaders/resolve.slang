implementing orogen;

[[vk::binding(BIND_SCENE_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> sceneOut;

[[vk::binding(BIND_SURFACE, 0)]]
[[vk::image_format("rgba32ui")]]
RWTexture2D<uint4> surfaceOut;

// Holds the site of a pixel until its material is laid, with the images that its surface and its light will go to.
[[vk::binding(BIND_SITE, 0)]]
[[vk::image_format("rgba32ui")]]
RWTexture2D<uint4> siteOut;

// Ground outlasts its frame. Each pixel of it lays its material afresh every fourth frame, and otherwise takes over what the frame before had
// at that place, however old. `traceOut` tells the kind of a pixel, where in it the surface was sampled and how its facet lies.
[[vk::binding(BIND_LAST_SURFACE, 0)]] Texture2D<uint4> lastSurface;
[[vk::binding(BIND_COLOUR_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> colourOut;
[[vk::binding(BIND_LAST_COLOUR, 0)]] Texture2D<float4> lastColour;
[[vk::binding(BIND_TRACE_OUT, 0)]]
[[vk::image_format("r32ui")]]
RWTexture2D<uint> traceOut;
[[vk::binding(BIND_LAST_TRACE, 0)]] Texture2D<uint> lastTrace;

// Offsets from the middle of the pixel in fifteenths, up to a pixel either way.
uint packTrace(uint kind, float2 offset, float3 facet) {
    uint2 q = uint2(clamp(round(offset * 15), -15, 15) + 15);
    return kind | q.x << 6 | q.y << 11 | octahedralCode(facet, 8) << 16;
}

float2 traceOffset(uint trace) { return (float2(trace >> 6 & 31, trace >> 11 & 31) - 15) / 15; }

// Where the frame before had the surface of a pixel, and how far from here that was sampled.
struct Past {
    bool found;
    bool swift; // Nears the eye so fast that what is kept would smear within a few frames.
    uint kind;
    float3 facet;
    int3 there;
    float2 off;
};

Past pastOf(uint2 at) {
    Past past = {};
    if (g.history == 0) return past;
    View ray = viewRay(float4(at + 0.5, 0, 1), 1);
    float3 here = ray.dir * ray.far, old = previousScreen(here, false);
    if (old.z <= 0) return past;
    float2 place = old.xy * g.screen;
    // Of the four pixels around, take the one that sampled the ground closest to the middle of this one.
    float nearest = 1;
    [unroll] for (uint k = 0; k < 4; k++) {
        int3 there = int3(int2(floor(place - 0.5)) + int2(k & 1, k >> 1), 0);
        if (any(there.xy < 0) || any(there.xy >= int2(g.screen))) continue;
        uint trace = lastTrace.Load(there), kind = trace & 63;
        if (kind < LAYOUT_KIND_SAND || kind > LAYOUT_KIND_ICE) continue;
        float2 aside = there.xy + 0.5 - place, off = aside + traceOffset(trace), away = abs(off - g.jitter);
        float far = max(away.x, away.y);
        if (far > nearest) continue;
        // It must lie in the plane of its facet. The depth is that of the pixel there, not of the older sample.
        float3 facet = octahedral(trace >> 16, 8);
        float3 step = g.right * (aside.x * 2 / g.screen.x) - g.up * (aside.y * 2 / g.screen.y), plane = upright(facet, -offSphere(here).xy);
        float tilt = dot(plane, step) / dot(plane, ray.dir / dot(g.forward, ray.dir));
        // The history holds the depth of the water over a lake's bed.
        float sunk = kind == LAYOUT_KIND_BANK ? max(taggedDepth(lastColour.Load(there).a), 0) : 0;
        float z = old.z * (1 - saturate(sunk / max(-ray.dir.z * ray.far, 0.01)));
        if (depthError(history.Load(there).a, z / max(1 + tilt, 0.1)) > 0.02) continue;
        nearest = far;
        past.found = true;
        past.kind = kind;
        past.facet = facet;
        past.there = there;
        past.off = off;
    }
    return past;
}

// Blocks of pixels take turns to lay their surface afresh, so that those of a wave lie together. The turns shift against the
// eight offsets of the projection, all of which a pixel meets in time.
bool dueAt(uint2 at) {
    static const uint TURN[4] = { 0, 2, 3, 1 };
    return isDue(TURN[(at.x >> 3 & 1) | (at.y >> 3 & 1) << 1] | cellHash(int2(at >> 3)) << 2);
}

// Whether what has this name is laid or lit afresh, which is every fourth frame. The longer frames last, the more of it waits for every eighth.
bool isDue(uint name) {
    uint frame = uint(g.jitterIndex);
    return (name & 3) == (frame - frame / 8 & 3) && ((name >> 3 & 15) >= 16 * (g.ease - 1) || ((name ^ frame) & 4) == 0);
}

// Takes over the surface that the frame before had here, unless it is due.
bool recalled(uint2 at) {
    if (dueAt(at)) return false;
    Past past = pastOf(at);
    if (!past.found) return false;
    surfaceOut[at] = lastSurface.Load(past.there);
    colourOut[at] = lastColour.Load(past.there);
    traceOut[at] = packTrace(past.kind, past.off - g.jitter, past.facet);
    return true;
}

// What a surface laid afresh keeps at most of the one before it, which gathers detail finer than a pixel.
static const float KEPT_SHARE = 0.65, LIGHT_SHARE = 0.5;

// The surface to mix one with that was just laid, and its `share`.
Past gathered(uint2 at, out float share) {
    Past past = pastOf(at);
    // One that motion has shifted off the middle of the pixel would blur it.
    share = past.found ? KEPT_SHARE * smoothstep(0.7, 0.2, length(past.off - g.jitter)) : 0;
    uint trace = traceOut[at];
    if (past.found) traceOut[at] = packTrace(trace & 63, share * past.off - g.jitter, octahedral(trace >> 16, 8));
    return past;
}

// Leaves and stones keep the light that they gave off, by the triangle, voxel or pebble that a pixel shows. In place of a facet, their trace holds its name.
Past litPast(uint2 at, uint2 id, uint kind) {
    Past past = {};
    if (g.history == 0) return past;
    View ray = viewRay(float4(at + 0.5, 0, 1), 1);
    float approach = length(g.motion) / ray.far;
    if (approach > 0.15) return past;
    past.swift = approach > 0.05;
    float3 old = previousScreen(ray.dir * ray.far, false);
    float2 place = old.xy * g.screen;
    if (old.z <= 0 || any(place < 0) || any(place >= g.screen)) return past;
    // The wind moves it as it moved what was there.
    if (kind == PLANT && (lastTrace.Load(int3(int2(place), 0)) & 63) == PLANT) place += unpackMotion(max(lastColour.Load(int3(int2(place), 0)).a, 0));
    // Of the four pixels around, take the one that sampled it closest to the middle of this one. A sample from outside it blurs.
    float nearest = lerp(1, 0.5, smoothstep(0.008, 0.03, g.pixelAngle * ray.far));
    [unroll] for (uint k = 0; k < 4; k++) {
        int3 there = int3(int2(floor(place - 0.5)) + int2(k & 1, k >> 1), 0);
        if (any(there.xy < 0) || any(there.xy >= int2(g.screen))) continue;
        uint trace = lastTrace.Load(there);
        float2 off = there.xy + 0.5 - place + traceOffset(trace);
        float2 aside = abs(off - g.jitter);
        float far = max(aside.x, aside.y);
        if ((trace & 63) != kind || trace >> 16 != nameOf(id) || far > nearest) continue;
        nearest = far;
        past.found = true;
        past.there = there;
        past.off = off;
    }
    if (kind == CROWN && past.found && depthError(history.Load(past.there).a, old.z) > 0.005) past.found = false;
    return past;
}

// The first word of a pebble turns with its normal, from one pixel to the next.
uint nameOf(uint2 id) { return hash(loose(id) ? hash(id.y) : sourceOf(surfaceInstance(id)) ^ hash(id.y)) >> 16; }
bool loose(uint2 id) { return surfaceKind(id) == STONE && (id.x & GRAVEL) != 0; }

uint packLit(uint kind, float2 offset, uint2 id) { return packTrace(kind, offset, float3(0, 0, 1)) & 0xFFFF | nameOf(id) << 16; }

static const uint RESOLVE_THREADS = 64;
static const uint ROW_PIXELS = RESOLVE_THREADS * LAYOUT_RESOLVE_ROW;

// The point that a pixel shows, which is the place in hand from then on.
Shading shadingAt(View ray) {
    float3 at = offSphere(ray.dir * ray.far);
    s_pivot = at.xy;
    Shading x = { at, upright(-ray.dir, at.xy), 0, sunAt(at.xy), g.pixelAngle * ray.far };
    return x;
}

// Where the mesh of the ground stands off its cells, all but the light that it takes from the screen goes by the cells.
static float3 s_risen = 0;
Shading groundShadingAt(View ray) {
    Shading x = shadingAt(ray);
    s_risen = float3(0, 0, groundRise(x.at));
    x.at -= s_risen;
    return x;
}

float4 resolveSurface<let kind : uint>(float4 position, uint2 id) {
    View ray = viewRay(position, 1);
    Shading x = shadingAt(ray);
    float3 at = x.at;
    float shadow = kind == CROWN ? 1 : contactShadow(position.xy, at, x.pixel);
    Ambient ambient = horizonLight<kind != CROWN, kind != CROWN && kind != PLANT>(position.xy, ray);
    if (kind != LAYOUT_KIND_GRAVEL && kind != LAYOUT_KIND_MOSS) return plantRadiance<kind == STONE, kind == CROWN>(id, x, position.xy, ray, shadow, ambient);
    lookAround(position.xy, ray, at, false);
    return gravelRadiance<kind == LAYOUT_KIND_MOSS>(id, x, shadow, ambient);
}

[[vk::binding(BIND_PIXELS, 0)]]
[[vk::image_format("r32ui")]]
RWTexture2DArray<uint> pixels;
[[vk::binding(BIND_COUNTS, 0)]] RWStructuredBuffer<uint4> counts;

// The terrain and plant lists are finished when the lakes write their reflection depths for the film.
uint3 mirrorSlot(uint2 at) { return uint3(at, (LAYOUT_KIND_TERRAIN - 1) >> 1); }

// Opposing lists share a layer. No pixel belongs to both.
uint3 binAddress(uint slot, uint kind) {
    uint2 size = uint2(g.screen);
    uint2 at = uint2(slot % size.x, slot / size.x);
    return uint3((kind & 1) == 0 ? size - 1 - at : at, (kind - 1) >> 1);
}

void enlist(uint kind, uint2 at) {
    // Few kinds meet in one wave. Each turn takes the kind of its first lane.
    [loop] while (true) {
        if (kind != WaveReadLaneFirst(kind)) continue;
        uint n = WaveActiveCountBits(true), start = 0;
        if (WaveIsFirstLane()) {
            InterlockedAdd(counts[kind - 1].w, n, start);
            // The wave owning the first pixel of a dispatch row adds that row.
            uint next = (start + ROW_PIXELS - 1) / ROW_PIXELS * ROW_PIXELS;
            if (next < start + n) InterlockedAdd(counts[kind - 1].y, 1);
        }
        pixels[binAddress(WaveReadLaneFirst(start) + WavePrefixCountBits(true), kind)] = at.x | at.y << 16;
        break;
    }
}

// What lies under a lake waits for its water.
void putScene(uint2 at, float4 surface) {
    sceneOut[at] = surface;
    if (surface.a < 0) enlist(LAYOUT_KIND_LAKE, at);
}

[shader("compute")]
[numthreads(LAYOUT_RESOLVE_SIDE, LAYOUT_RESOLVE_SIDE, 1)]
void classify(uint3 at : SV_DispatchThreadID) {
    if (any(at.xy >= uint2(g.screen))) return;
    uint2 id = visible.Load(int3(at.xy, 0));
    uint kind = surfaceKind(id);
    if (kind == 0) {
        enlist(LAYOUT_KIND_SKY, at.xy);
    } else if ((id.x & GRASS) != 0) {
        float2 rm = unpackHalf2x16ToFloat(id.x ^ GRASS);
        sceneOut[at.xy] = float4(rm.x, unpackHalf2x16ToFloat(id.y), rm.y);
    } else if (kind == TERRAIN && !(openOcean(id) && frameData[0].icy == 0)) {
        bool kept = recalled(at.xy);
        enlist(kept ? LAYOUT_KIND_KEPT_GROUND : TERRAIN, at.xy);
        if (kept) return;
    } else if (kind == TERRAIN) {
        enlist(LAYOUT_KIND_SEA, at.xy);
    } else {
        if (!loose(id)) countArea(at.xy, sourceOf(surfaceInstance(id)));
        if (kind == PLANT && (id.x & FAR_POINT) != 0) kind = CROWN;
        if (loose(id)) kind = (id.y & CUSHION) != 0 ? LAYOUT_KIND_MOSS : LAYOUT_KIND_GRAVEL;
        // Keep the turn on the instance and its facet as it crosses the screen.
        uint turn = nameOf(id);
        Past past = {};
        if (kind != CROWN || !isDue(turn)) past = litPast(at.xy, id, kind);
        if (past.found && (past.swift ? ((turn + uint(g.jitterIndex)) & 1) != 0 : !isDue(turn))) {
            float4 lit = lastColour.Load(past.there);
            sceneOut[at.xy] = lit;
            colourOut[at.xy] = lit;
            traceOut[at.xy] = packLit(kind, past.off - g.jitter, id);
            return;
        }
        enlist(kind, at.xy);
    }
    traceOut[at.xy] = 0;
}

// The pixel of a list that a thread shades.
uint slotOf(uint3 id) { return id.y * ROW_PIXELS + id.x; }
bool listed(uint3 id, uint kind, out uint2 at) { return listed(slotOf(id), kind, at); }

bool listed(uint slot, uint kind, out uint2 at) {
    at = 0;
    if (slot >= counts[kind - 1].w) return false;
    uint p = pixels[binAddress(slot, kind)];
    at = uint2(p & 65535, p >> 16);
    return true;
}

// Lights what keeps its light.
void resolveLit<let kind : uint>(uint3 id) {
    uint2 at;
    if (!listed(id, kind, at)) return;
    uint2 shown = visible.Load(int3(at, 0));
    Past past = litPast(at, shown, kind);
    past.found = past.found && !past.swift;
    if (past.found) s_turn = floor(g.jitterIndex / 4);
    float4 lit = resolveSurface<kind>(float4(float2(at) + 0.5, 0, 1), shown);
    float share = past.found ? LIGHT_SHARE * smoothstep(0.7, 0.2, length(past.off - g.jitter)) : 0;
    if (share > 0) lit.rgb = lerp(lit.rgb, lastColour.Load(past.there).rgb, share);
    colourOut[at] = lit;
    // The water over it is drawn on every frame.
    traceOut[at] = lit.a < 0 ? 0 : packLit(kind, share * past.off - g.jitter, shown);
    putScene(at, lit);
}

// The device drains before a dispatch that claims more shared memory than the one before it, and the driver spills the
// registers of leaves there. The first pass claims as much, whatever its own shader needs. More would only cost.
groupshared uint s_claim[1024];

void claimShared(uint3 id) {
    if (g.screen.x < 0) s_claim[id.x & 1023] = id.y;
    if (g.screen.x < 0) sceneOut[id.xy] = s_claim[id.y & 1023];
}

// Surveys the ground that is to be shaded afresh, and sorts it by what it can hold.
[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void surveyGround(uint3 id : SV_DispatchThreadID) {
    claimShared(id);
    uint2 at;
    if (!listed(id, TERRAIN, at)) return;
    uint list;
    Site s = siteAt(surfaceInstance(visible.Load(int3(at, 0))), groundShadingAt(viewRay(float4(float2(at) + 0.5, 0, 1), 1)), at + 0.5, list);
    surfaceOut[at] = packSurvey(s.survey);
    sceneOut[at] = packLie(s.survey);
    colourOut[at] = packCover(s.survey);
    siteOut[at] = packHewn(s.hewn) | uint4(0, 0, 0, packShare(s.forest, 8, 8) | packShare(s.open, 8, 16) | packShare(s.shaded, 8, 24));
    enlist(list, at);
}

Site siteOf(uint2 at) {
    uint4 code = siteOut[at];
    Site s = { unpackSurvey(surfaceOut[at], sceneOut[at], colourOut[at]), unpackHewn(code), share(code.w, 8, 8), share(code.w, 16, 8), share(code.w, 24, 8) };
    return s;
}

void shadeGround<let kind : uint, let layers : uint>(uint3 id) {
    uint2 at;
    if (!listed(id, kind, at)) return;
    float4 position = float4(float2(at) + 0.5, 0, 1);
    View ray = viewRay(position, 1);
    putScene(at, terrainRadiance<layers>(surfaceInstance(visible.Load(int3(at, 0))), groundShadingAt(ray), ray, position.xy, siteOf(at), {}));
}

void layStill<let kind : uint, let layers : uint>(uint3 id) {
    uint2 at;
    if (!listed(id, kind, at)) return;
    Laid laid = layGround<layers>(kind, surfaceInstance(visible.Load(int3(at, 0))), groundShadingAt(viewRay(float4(float2(at) + 0.5, 0, 1), 1)), siteOf(at));
    surfaceOut[at] = packLaid(laid);
    colourOut[at] = float4(laid.m.albedo, laid.tag);
    traceOut[at] = packTrace(kind, -g.jitter, laid.normal);
}

[[vk::push_constant]] ConstantBuffer<uint> litList;

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void lightGround(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, litList, at)) return;
    float4 position = float4(float2(at) + 0.5, 0, 1);
    View ray = viewRay(position, 1);
    Laid laid = unpackLaid(surfaceOut[at], colourOut[at]);
    float share = 0;
    Past past = {};
    if (litList != LAYOUT_KIND_KEPT_GROUND) past = gathered(at, share);
    if (past.found) {
        laid = mixLaid(laid, unpackLaid(lastSurface.Load(past.there), lastColour.Load(past.there)), share);
        surfaceOut[at] = packLaid(laid);
        colourOut[at] = float4(laid.m.albedo, laid.tag);
    }
    putScene(at, terrainRadiance<LAID>(surfaceInstance(visible.Load(int3(at, 0))), groundShadingAt(ray), ray, position.xy, {}, laid));
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundSand(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_SAND, 0>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundSnowfield(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_SNOWFIELD, SNOWY | ICY>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundMeadow(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_MEADOW, EARTHY>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundCrag(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_CRAG, EARTHY | ROCKY>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundAlp(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_ALP, EARTHY | ROCKY | SNOWY>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundBank(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_BANK, EARTHY | ROCKY>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundIce(uint3 id : SV_DispatchThreadID) { layStill<LAYOUT_KIND_ICE, 0>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundSea(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, LAYOUT_KIND_SEA, at)) return;
    Shading x = shadingAt(viewRay(float4(float2(at) + 0.5, 0, 1), 1));
    uint2 shown = visible.Load(int3(at, 0));
    float2 levels = openOcean(shown) ? float2(-LAYOUT_OCEAN_DEPTH, 0) : asfloat(surfaceOut[at].zw);
    putScene(at, seaRadiance(surfaceInstance(shown), x, levels.y - levels.x));
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundShore(uint3 id : SV_DispatchThreadID) { shadeGround<LAYOUT_KIND_SHORE, EARTHY | ROCKY | WATERY>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundFrozen(uint3 id : SV_DispatchThreadID) { shadeGround<LAYOUT_KIND_FROZEN, FROZEN>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void groundSilt(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, LAYOUT_KIND_SILT, at)) return;
    Shading x = shadingAt(viewRay(float4(float2(at) + 0.5, 0, 1), 1));
    putScene(at, siltRadiance(surfaceInstance(visible.Load(int3(at, 0))), x, siteOf(at).survey));
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void resolvePlants(uint3 id : SV_DispatchThreadID) { resolveLit<PLANT>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void resolveStone(uint3 id : SV_DispatchThreadID) { resolveLit<STONE>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void resolveCrowns(uint3 id : SV_DispatchThreadID) {
    uint2 at;
    if (!listed(id, CROWN, at)) return;
    uint2 shown = visible.Load(int3(at, 0));
    // The film already integrates the stochastic view. A fresh view must replace the old one in the lighting cache.
    float4 lit = resolveSurface<CROWN>(float4(float2(at) + 0.5, 0, 1), shown);
    colourOut[at] = lit;
    traceOut[at] = packLit(CROWN, -g.jitter, shown);
    sceneOut[at] = lit;
}

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void resolveGravel(uint3 id : SV_DispatchThreadID) { resolveLit<LAYOUT_KIND_GRAVEL>(id); }

[shader("compute")]
[numthreads(RESOLVE_THREADS, 1, 1)]
void resolveMoss(uint3 id : SV_DispatchThreadID) { resolveLit<LAYOUT_KIND_MOSS>(id); }
