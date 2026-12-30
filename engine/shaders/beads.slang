implementing orogen;

// Rain on the leaves near the eye. A drop falls onto a leaf in view and clings to it until it is heavy enough to run. Then it follows the
// blade downhill, leaving beads behind and gathering those it meets, hangs from the margin and drips. The leaf nods under it.

[[vk::binding(BIND_BEADS, 0)]] RWStructuredBuffer<Bead> beads;
[[vk::binding(BIND_BEADS, 0)]] StructuredBuffer<Bead> clung;
[[vk::binding(BIND_LEAF_BENDS, 0)]] RWStructuredBuffer<LeafBend> bends;

static const uint GONE = 0, FALLING = 1, RUNNING = 2, HANGING = 3;
static const uint RUNNERS = LAYOUT_RUNNERS, RESIDUES = LAYOUT_BEADS - RUNNERS, BENDS = LAYOUT_LEAF_BENDS;
static const float FIXED = 65536; // Units of what beads add to a leaf in turn.
static const float REACH_ACROSS = 0.5 * LAYOUT_LEAF_REACH;
static const float WATER = 1000; // Kilograms to a cubic metre.

// A leaf as it is now: left, foot, right and tip, as a cluster keeps them.
struct Blade {
    float3 left, foot, right, tip;
    uint key;
    float layer;
    bool live;
    Lamina lamina;
};

Blade bladeAt(uint instance, uint leaf, uint plant) {
    Blade b = (Blade)0;
    Instance p = instanceAt(instance);
    if (p.height <= 0 || p.hash != plant || length(p.foot) > 60) return b;
    Variant v = variants[p.variant];
    uint cluster = leaf >> 4, first = 4 * (leaf & 15);
    if ((v.flags & LAYOUT_FLAG_BROADLEAF) == 0 || cluster >= v.count) return b;
    Cluster c = clusters[v.first + cluster];
    if ((c.counts & LAYOUT_CLUSTER_LEAF) == 0 || first + 3 >= clusterSize(c)) return b;
    float3 at[4];
    [unroll] for (uint k = 0; k < 4; k++) at[k] = cornerAt(p, v, cornerOf(c, first + k), g.time);
    b.key = leafKey(p.hash, cluster, first);
    LeafBend bend = bends[b.key % BENDS];
    if (bend.key == b.key) {
        float3 foot = at[1], tip = at[3];
        [unroll] for (uint k = 0; k < 4; k++) at[k] = nodded(at[k], foot, tip, bend.angle);
    }
    b.left = at[0];
    b.foot = at[1];
    b.right = at[2];
    b.tip = at[3];
    b.layer = leafScan((v.flags & LAYOUT_FLAG_LOBED) != 0, (leafFlags(c, first) & 2) != 0).layer;
    b.lamina = laminaOf(p, c, cluster, leaf & 15, at);
    b.live = true;
    return b;
}

// A place on the blade by its place on the scan, how it moves with that, and the side that the sky sees.
struct Spot {
    float3 at, across, along, normal;
};

Spot spotOn(Blade b, float2 uv) {
    bool lower = uv.y < WAIST;
    float3 end = lower ? b.foot : b.tip;
    float share = lower ? uv.y / WAIST : (1 - uv.y) / (1 - WAIST), lean = (uv.x - 0.5) / REACH_ACROSS;
    Spot s;
    s.at = (1 - share) * end + 0.5 * (share - lean) * b.left + 0.5 * (share + lean) * b.right + risen(b.lamina, uv);
    s.across = (b.right - b.left) / (2 * REACH_ACROSS);
    s.along = (0.5 * (b.left + b.right) - end) * (lower ? 1 / WAIST : -1 / (1 - WAIST));
    s.normal = normalize(cross(s.across, s.along));
    if (s.normal.z < 0) s.normal = -s.normal;
    return s;
}

bool onBlade(Blade b, float2 uv) {
    return all(uv > float2(0.02, 0.015)) && all(uv < float2(0.98, 0.99)) && matSurface.SampleLevel(float3(uv, b.layer), 2).y > 0.5;
}

float volume(float radius) { return 4.19 * radius * radius * radius; }

bool claim(uint key) {
    uint held;
    InterlockedCompareExchange(bends[key % BENDS].key, 0, key, held);
    return held == 0 || held == key;
}

// How far momentum or weight at a share of its length turns a leaf about its foot, for each unit.
float leverage(Blade b, float share) {
    float size = max(distance(b.tip, b.foot), 0.03);
    return 45 * share / (size * size * size);
}

// Whether the widest drop on its leaf reaches a bead, by a share of their radii.
bool swallowed(Bead b, Spot s, uint key, uint id, float share) {
    LeafBend bend = bends[key % BENDS];
    uint widest = bend.widest & 0xFFFF;
    if (bend.key != key || bend.widest == 0 || widest == id) return false;
    Bead w = beads[widest];
    if (w.state < RUNNING || w.leaf != b.leaf || w.plant != b.plant) return false;
    float3 off = (w.spot.x - b.spot.x) * s.across + (w.spot.y - b.spot.y) * s.along;
    return length(off) < share * (w.radius + (id < RUNNERS ? 0.4 * b.radius : 0));
}

// Leaves behind a bead that is too small to run.
void leaveBead(Bead b, float2 spot, float radius) {
    uint slot;
    InterlockedAdd(bends[BENDS].key, 1, slot);
    b.spot = spot;
    b.radius = radius;
    b.state = RUNNING;
    b.age = b.speed = b.hang = b.trail = 0;
    beads[RUNNERS + slot % RESIDUES] = b;
}

// What rain brings this frame. Each thread picks a pixel, and lets a drop fall on its leaf as often as that much leaf catches one.
[shader("compute")]
[numthreads(64, 1, 1)]
void landBeads(uint3 thread : SV_DispatchThreadID) {
    uint id = (thread.x + g.splashSeed * LAYOUT_BEAD_TRIES) % RUNNERS;
    if (beads[id].state != GONE) return;
    float3 r = unpackSeed(hash(thread.x ^ hash(g.splashSeed))), q = unpackSeed(hash(asuint(r.x) ^ g.splashSeed * 7919 + thread.x));
    int2 pixel = int2(r.xy * g.screen);
    uint2 seen = visible.Load(int3(pixel, 0));
    if (surfaceKind(seen) != PLANT || (seen.x & (GRASS | FAR_POINT)) != 0) return;
    float far = linearDepth(sceneDepth.Load(int3(pixel, 0)));
    if (far > LAYOUT_BEAD_RANGE || idCluster(seen) == PICTURED) return;
    uint instance = sourceOf(surfaceInstance(seen));
    Instance p = instanceAt(instance);
    if (p.height <= 0) return;
    Variant v = variants[p.variant];
    if ((v.flags & LAYOUT_FLAG_BROADLEAF) == 0 || idCluster(seen) >= v.count) return;
    Cluster c = clusters[v.first + idCluster(seen)];
    if (idElement(seen) >= triangleCount(c) || (c.counts & LAYOUT_CLUSTER_LEAF) == 0) return;
    Bead b = (Bead)0;
    b.plant = p.hash;
    b.instance = instance;
    b.leaf = idCluster(seen) << 4 | (idOpened(seen) == OPENED_LEAF ? idElement(seen) : cornersOf(c, idElement(seen)).x >> 2);
    Blade blade = bladeAt(instance, b.leaf, b.plant);
    if (!blade.live) return;
    // Drops wider than 1.2 mm that fall on a square metre in a second, after Marshall and Palmer.
    float slope = 4.1 * pow(max(40 * g.precipitation, 0.1), -0.21);
    float flux = 8000 / slope * exp(-1.2 * slope) * 6;
    float3 facet = 0.5 * cross(blade.right - blade.left, blade.tip - blade.foot);
    float3 view = normalize(blade.foot + blade.tip);
    float width = g.pixelAngle * far, pixels = max(0.6 * abs(dot(facet, view)) / (width * width), 1);
    float expected = flux * 0.6 * abs(facet.z) * g.splashStep;
    // One draw alone is too coarse for odds this long.
    if (r.z + q.z / 1024 > expected * g.screen.x * g.screen.y / (pixels * LAYOUT_BEAD_TRIES)) return;
    bool found = false;
    [unroll] for (uint k = 0; k < 4 && !found; k++) {
        b.spot = unpackSeed(hash(asuint(q.x) + k)).xy;
        found = onBlade(blade, b.spot);
    }
    if (!found) return;
    float3 at = spotOn(blade, b.spot).at;
    if (blocked(at + float3(0, 0, 0.02), AXIS_Z, 0, 60, SOLID)) return;
    b.radius = min(0.0006 - 0.0005 / slope * log(max(q.y, 0.002)), 0.0027);
    if (blocked(at + float3(0, 0, 0.12), AXIS_Z, 0, 40)) {
        // Crowns overhead hold the fine drops back and let the same water go in large ones.
        float3 own = unpackSeed(hash(asuint(q.z) ^ thread.x * GOLDEN_HASH));
        const float GATHERED = 0.0020;
        float gathered = 40 * g.precipitation / 3.6e6 / volume(GATHERED) / flux;
        if (own.x < gathered) b.radius = GATHERED * lerp(0.75, 1.25, own.y);
        else if (own.x > gathered + 0.35) return;
    }
    b.state = FALLING;
    b.age = -0.16;
    b.along = float3(0.1875 * g.wind, 10.3 * exp(-1200 * b.radius) - 9.65);
    b.at = at + b.along * b.age;
    b.normal = AXIS_Z;
    beads[id] = b;
}

// Leaves swing back from what the beads did to them.
[shader("compute")]
[numthreads(64, 1, 1)]
void bendLeaves(uint3 thread : SV_DispatchThreadID) {
    LeafBend b = bends[thread.x];
    if (b.key == 0) return;
    const float STIFF = 27, DAMPING = 0.13;
    float rest = min(b.load / FIXED / (STIFF * STIFF), 0.2);
    b.before = b.angle;
    b.rate = clamp(b.rate + b.push / FIXED, -14, 14);
    float dt = g.splashStep / 4;
    [unroll] for (int k = 0; k < 4; k++) {
        b.rate -= dt * (STIFF * STIFF * (b.angle - rest) + 2 * DAMPING * STIFF * b.rate);
        b.angle += dt * b.rate;
    }
    if (b.push == 0 && b.load == 0 && abs(b.angle) + abs(b.rate) / STIFF < 3e-4) b = (LeafBend)0;
    b.push = b.load = 0;
    b.widest = b.widening;
    b.gain = b.gained;
    b.widening = 0;
    b.gained = 0;
    bends[thread.x] = b;
}

[shader("compute")]
[numthreads(64, 1, 1)]
void rideBeads(uint3 thread : SV_DispatchThreadID) {
    uint id = thread.x;
    Bead b = beads[id];
    if (b.state == GONE) return;
    float dt = g.splashStep;
    b.age += dt;
    Blade blade = bladeAt(b.instance, b.leaf, b.plant);
    float3 own = unpackSeed(hash(id ^ asuint(b.spot.x)));
    if (!blade.live || length(blade.foot) > 1.6 * LAYOUT_BEAD_RANGE || (id >= RUNNERS ? b.age > 22 + 20 * own.x : b.age > 30)) {
        beads[id].state = GONE;
        return;
    }
    uint slot = blade.key % BENDS;
    Spot s = spotOn(blade, b.spot);
    if (b.state == FALLING) {
        if (b.age < 0) {
            b.at = s.at + b.along * b.age;
            beads[id] = b;
            return;
        }
        // It flattens, throws off a few droplets and sets the leaf nodding.
        if (claim(blade.key)) InterlockedAdd(bends[slot].push, int(FIXED * 0.09 * WATER * volume(b.radius) * length(b.along) * leverage(blade, b.spot.y)));
        for (uint k = 0; k < 4; k++) {
            float3 r = unpackSeed(hash(id * 4 + k ^ hash(g.splashSeed)));
            Droplet d;
            d.velocity = normalize(s.normal * (0.35 + r.x) + float3(unitVector(2 * PI * r.y), 0)) * (0.5 + 0.9 * r.z);
            d.radius = 0.00025 + 0.0004 * r.x * r.z;
            d.at = driftAt(s.at + 0.003 * float3(d.velocity));
            d.age = 0;
            droplets[PATTER_FIRST + (id * 4 + k) % LAYOUT_SURF_DROPS] = d;
        }
        b.state = RUNNING;
        b.age = b.speed = 0;
        if (b.radius < 0.0011) {
            // It stays where it is until a larger one comes by.
            leaveBead(b, b.spot, b.radius);
            beads[id].state = GONE;
            return;
        }
    }
    if (id >= RUNNERS) {
        // One that runs over it takes it along.
        if (swallowed(b, s, blade.key, id, 1.1)) b.state = GONE;
        b.at = s.at;
        b.normal = s.normal;
        b.along = normalize(float3(0, 0, -1) + s.normal * s.normal.z + 1e-4 * s.along);
        beads[id] = b;
        return;
    }

    bool owns = claim(blade.key);
    if (owns) {
        if (swallowed(b, s, blade.key, id, 1.25)) {
            InterlockedAdd(bends[slot].gained, int(volume(b.radius) * 1e12));
            beads[id].state = GONE;
            return;
        }
        if ((bends[slot].widest & 0xFFFF) == id && bends[slot].gain > 0)
            b.radius = min(pow(b.radius * b.radius * b.radius + bends[slot].gain * (1e-12 / 4.19), 1.0 / 3), 0.0034);
        InterlockedMax(bends[slot].widening, uint(b.radius * 65536) << 16 | id);
    }
    float weigh = WATER * volume(b.radius) * 9.81 * leverage(blade, b.spot.y);
    if (owns) InterlockedAdd(bends[slot].load, int(FIXED * weigh));
    if (b.state == RUNNING) {
        // The halves of a leaf fold up from its midrib, which gathers what runs off them.
        float3 pull = float3(0, 0, -9.81) + 9.81 * s.normal.z * s.normal;
        pull -= normalize(s.across) * (14 * (b.spot.x - 0.5) * s.normal.z);
        float strength = length(pull);
        // The edge of a drop clings by its width, and its weight grows with its volume. Veins and dry patches make it pause.
        float grip = noiseVolume.SampleLevel(float3(b.spot * float2(0.55, 0.9) + unit8(b.plant) * 3, 0.5), 0).x;
        float hold = 1.15e-5 / (b.radius * b.radius) * (0.30 + 0.95 * grip) * smoothstep(0, 0.25, b.age);
        float wanted = strength > hold ? min((strength - hold) * 0.0058, 0.06) : 0;
        b.speed = lerp(wanted, b.speed, exp(-dt * 14));
        b.along = pull / max(strength, 1e-3);
        float run = b.speed * dt;
        if (run > 0) {
            float aa = dot(s.across, s.across), ab = dot(s.across, s.along), bb = dot(s.along, s.along);
            float2 way = float2(dot(b.along, s.across), dot(b.along, s.along)) * run;
            float2 step = float2(bb * way.x - ab * way.y, aa * way.y - ab * way.x) / max(aa * bb - ab * ab, 1e-14);
            float2 next = b.spot + step;
            // Along a margin it keeps to the blade, and so comes to the tip.
            [unroll] for (uint k = 0; k < 4 && !onBlade(blade, next); k++) next = float2(lerp(next.x, 0.5, 0.05 + 0.1 * k), b.spot.y + 0.8 * step.y);
            if (onBlade(blade, next)) b.spot = next;
            else {
                b.state = HANGING;
                b.hang = 0;
            }
            b.radius = min(b.radius * (1 + 1.1 * run), 0.0031);
            b.trail += run;
            if (b.trail > 0.0022 + 0.004 * own.y) {
                b.trail = 0;
                float2 aside = (own.xz - 0.5) * 0.0011 / float2(length(s.across), length(s.along));
                leaveBead(b, b.spot - 1.35 * b.radius * step / max(run, 1e-9) + aside, 0.00022 + 0.00036 * own.z * own.z);
            }
        }
        s = spotOn(blade, b.spot);
    } else {
        // It draws out under its own weight until its neck gives way.
        float heavy = b.radius / 0.0019;
        b.hang += dt * min(heavy * heavy * heavy, 1.6) / 0.75;
        b.along = float3(0, 0, -1);
        if (b.hang >= 1) {
            Droplet d;
            d.radius = 0.96 * b.radius;
            d.at = driftAt(s.at - float3(0, 0, 2.2 * b.radius));
            d.velocity = float3(0, 0, -0.12);
            d.age = 0;
            droplets[DRIP_FIRST + id] = d;
            if (owns) InterlockedAdd(bends[slot].push, -int(FIXED * 0.12 * weigh));
            leaveBead(b, b.spot, 0.0008);
            b.state = GONE;
        }
    }
    b.at = s.at;
    b.normal = s.normal;
    beads[id] = b;
}

struct BeadVertex {
    float4 position : SV_Position;
    float3 ray : TEXCOORD0; // From the eye through the pixel, unsettled by jitter.
    nointerpolation uint name : ID;
    nointerpolation float3 sky : TEXCOORD1;
    nointerpolation float3 sun : TEXCOORD2;
};

// The body of a drop as an ellipsoid: its middle, half its size along, across and up, and how much wider its front is than its tail.
struct Body {
    float3 middle, along, side, up, size;
    float taper;
    bool lies; // On the leaf, whose plane cuts it.
    float shown;
};

Body bodyOf(Bead b) {
    Body d;
    float r = b.radius;
    d.shown = 1;
    d.taper = 0;
    d.lies = b.state == RUNNING;
    d.up = b.normal;
    if (b.state == FALLING) {
        float speed = length(b.along);
        d.along = b.along / speed;
        d.up = normalize(cross(d.along, float3(0.31, 0.95, 0.02)));
        // The shutter is open for half a frame, and no longer than for 4 ms.
        float smear = 0.5 * speed * clamp(0.5 * g.splashStep, 0.0005, 0.004);
        d.size = float3(r + smear, r, r);
        d.middle = b.at;
        d.shown = r / (r + smear);
        d.shown = min(1, 2.2 * d.shown);
    } else if (b.state == HANGING) {
        d.along = float3(0, 0, -1);
        d.up = normalize(b.normal - b.normal.z * AXIS_Z + float3(1e-3, 0, 0));
        float drawn = smoothstep(0, 1, b.hang), settle = 0.05 * sin(38 * b.age) * exp(-3 * b.hang);
        d.size = r * float3(1.08 + 0.42 * drawn * drawn + settle, 1.02 - 0.10 * drawn - 0.5 * settle, 1.02 - 0.10 * drawn - 0.5 * settle);
        d.middle = b.at + d.along * (d.size.x - r * (0.55 - 0.35 * drawn));
        d.taper = 0.16 + 0.30 * drawn;
    } else {
        d.along = normalize(b.along - dot(b.along, b.normal) * b.normal + 1e-5);
        float shock = exp(-11 * b.age) * cos(62 * b.age), run = saturate(b.speed / 0.05);
        d.size = r * float3(1.22 + 0.32 * run + 0.55 * shock, 1.22 - 0.06 * run + 0.55 * shock, max(0.98 - 0.12 * run - 0.62 * shock, 0.2));
        d.middle = b.at - b.normal * (0.16 * d.size.z);
        d.taper = 0.06 + 0.20 * run;
    }
    d.side = normalize(cross(d.up, d.along));
    d.up = cross(d.along, d.side);
    return d;
}

[shader("vertex")]
BeadVertex beadVertex(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    BeadVertex v = (BeadVertex)0;
    Bead b = clung[instance];
    if (b.state == GONE || dot(b.at, g.forward) < LAYOUT_NEAR) return v;
    Body d = bodyOf(b);
    float far = length(d.middle);
    // Those far under a pixel are part of the shine of the leaf.
    if (b.radius < 0.45 * g.pixelAngle * far) return v;
    float3 way = d.middle / far, right = normalize(cross(way, AXIS_Z)), top = cross(right, way);
    float2 half = 1.15 * sqrt(float2(dot(d.along, right), dot(d.along, top)) * float2(dot(d.along, right), dot(d.along, top)) * d.size.x * d.size.x
                             + max(d.size.y, d.size.z) * max(d.size.y, d.size.z)) + 1.5 * g.pixelAngle * far;
    float3 at = d.middle + right * (QUAD[vertex].x * half.x) + top * (QUAD[vertex].y * half.y);
    v.position = project(at);
    v.position.xy -= g.jitter * float2(2, -2) / g.screen * v.position.w;
    v.ray = at;
    v.name = instance;
    Raster r = underfoot(b.at);
    Light light = lightAt(b.at, openAt(r.lattice, r.layer));
    v.sky = light.sky;
    v.sun = any(light.sun > 0) ? light.sun * sunlitFast(b.at + 0.004 * b.normal, 0.01) : 0;
    return v;
}

// Enters the ellipsoid, or leaves it where `leave` asks. False if the ray misses, with how near it came in `miss`.
bool meets(Body d, float3 from, float3 dir, bool leave, out float far, out float miss) {
    float3 o = float3(dot(from - d.middle, d.along), dot(from - d.middle, d.side), dot(from - d.middle, d.up));
    float3 w = float3(dot(dir, d.along), dot(dir, d.side), dot(dir, d.up));
    float wide = 1;
    // Its width depends on where the ray meets it.
    [unroll] for (int k = 0; k < 3; k++) {
        float3 size = d.size * float3(1, wide, wide), a = o / size, c = w / size;
        float cc = dot(c, c), ac = dot(a, c), aa = dot(a, a) - 1, disc = ac * ac - cc * aa;
        miss = disc / max(cc * (aa + 1), 1e-9);
        far = (-ac + (leave ? 1 : -1) * sqrt(max(disc, 0))) / cc;
        wide = 1 + d.taper * clamp((o.x + far * w.x) / d.size.x, -1, 1);
    }
    return miss > 0;
}

float3 bodyNormal(Body d, float3 at) {
    float3 q = float3(dot(at - d.middle, d.along), dot(at - d.middle, d.side), dot(at - d.middle, d.up));
    float wide = 1 + d.taper * clamp(q.x / d.size.x, -1, 1);
    float2 across = q.yz / (d.size.yz * wide);
    float3 n = float3(q.x / d.size.x - dot(across, across) * d.taper / wide, across / wide) / d.size;
    return normalize(n.x * d.along + n.y * d.side + n.z * d.up);
}

// The light from that way, through whatever crowns there are.
float3 beheld(float3 at, float3 dir, float3 sky, float3 bounce, float far) {
    return underCrowns(at, dir, filmLight(sky, bounce, at, dir, 0.05, g.pixelAngle * far, true) / PI);
}

float3 sceneTowards(float3 at) {
    float2 uv = screenUV(project(at)) * g.screen - 0.5;
    int2 low = int2(floor(uv)), last = int2(g.screen) - 1;
    float2 f = uv - low;
    float3 a = scene.Load(int3(clamp(low, 0, last), 0)).rgb, b = scene.Load(int3(clamp(low + int2(1, 0), 0, last), 0)).rgb;
    float3 c = scene.Load(int3(clamp(low + int2(0, 1), 0, last), 0)).rgb, e = scene.Load(int3(clamp(low + 1, 0, last), 0)).rgb;
    return lerp(lerp(a, b, f.x), lerp(c, e, f.x), f.y);
}

// What a whole drop shows behind it, upside down.
float3 throughDrop(Body d, float3 at, float3 inside, float3 sky, float3 bounce, float far) {
    float through, unused;
    meets(d, at, inside, true, through, unused);
    float3 exit = at + inside * max(through, 0), back = bodyNormal(d, exit);
    float3 outward = refract(inside, -back, 1 / INV_WATER_IOR);
    if (dot(outward, outward) < 0.5) outward = reflect(inside, -back);
    // Little of it is sharp, for each point gathers a wide fan of light.
    float4 there = mirrored<true>(exit - AXIS_Z * 0.01, outward, unused);
    return 0.94 * lerp(beheld(at, outward, sky, bounce, far), there.rgb, 0.55 * there.a);
}

// Its skin over that: the sky it mirrors and the sun it gathers.
float3 dropGloss(float3 colour, float3 ray, float3 normal, float3 inside, float3 at, float3 sky, float3 sun, float3 bounce, float far) {
    float glare = 0.02 + 0.98 * pow(1 - saturate(-dot(normal, ray)), 5);
    colour = lerp(colour, beheld(at, reflect(ray, normal), sky, bounce, far), glare);
    float3 halfway = normalize(g.sun - ray);
    return colour + sun * (0.02 * min(ggxD(saturate(dot(normal, halfway)), 0.004), 80) + 0.12 * pow(saturate(dot(inside, -g.sun)), 40));
}

// A drop in flight, seen so near that it shows its shape. False where the ray misses it.
bool flyingDrop(Droplet drop, float3 middle, float3 ray, float3 sky, float3 sun, out float4 shown) {
    Body d = (Body)0;
    float speed = length(drop.velocity), r = drop.radius;
    d.along = speed > 1e-3 ? drop.velocity / speed : -AXIS_Z;
    d.side = normalize(cross(float3(0.31, 0.95, 0.02), d.along));
    d.up = cross(d.along, d.side);
    float smear = speed * openFor(), wobble = 0.09 * sin(70 * drop.age) * exp(-2 * drop.age);
    d.size = r * float3(1 + wobble, 1 - 0.5 * wobble, 1 - 0.5 * wobble) + float3(smear, 0, 0);
    d.middle = middle;
    float far, miss;
    shown = 0;
    bool met = meets(d, 0, ray, false, far, miss);
    float edge = saturate(miss / max(fwidth(miss), 1e-6) + 0.5);
    if (!met) return false;
    float3 at = far * ray, normal = bodyNormal(d, at), inside = refract(ray, normal, INV_WATER_IOR), bounce = 0.13 * sky;
    float3 colour = dropGloss(throughDrop(d, at, inside, sky, bounce, far), ray, normal, inside, at, sky, sun, bounce, far);
    shown = float4(colour, 1) * edge;
    return true;
}

[shader("fragment")]
float4 beadFragment(BeadVertex v) : SV_Target {
    Bead b = clung[v.name];
    Body d = bodyOf(b);
    float3 ray = normalize(v.ray);
    float far, miss;
    bool met = meets(d, 0, ray, false, far, miss);
    float edge = saturate(miss / max(fwidth(miss), 1e-6) + 0.5);
    if (!met) discard;
    float3 at = far * ray, normal = bodyNormal(d, at);
    if (d.lies) {
        float above = dot(at - b.at, b.normal), soft = g.pixelAngle * far;
        // From below, the leaf hides it.
        if (above < -soft) discard;
        edge *= saturate(above / soft + 1);
    }
    float behind = linearDepth(sceneDepth.Load(int3(int2(v.position.xy), 0)));
    if (behind < dot(at, g.forward) - 1.2 * b.radius) discard;

    float3 inside = refract(ray, normal, INV_WATER_IOR), bounce = 0.13 * v.sky;
    float3 colour;
    if (d.lies) {
        // The blade beneath shows through, drawn towards the middle of the lens, which also gathers the light on it.
        float fall = -dot(inside, b.normal), deep = max(dot(at - b.at, b.normal), 0);
        float3 under = at + inside * min(deep / max(fall, 0.12), 3 * b.radius);
        float2 q = float2(dot(under - d.middle, d.along) / d.size.x, dot(under - d.middle, d.side) / d.size.y);
        float gather = saturate(1 - dot(q, q));
        colour = sceneTowards(under) * lerp(0.62, 1.30, gather * gather);
        // Its lower side glows where the sky from above comes together.
        colour += beheld(at, normalize(b.normal + AXIS_Z), v.sky, bounce, far) * 0.6 * smoothstep(0.15, 0.85, q.x) * smoothstep(1.25, 0.7, length(q));
    } else {
        colour = throughDrop(d, at, inside, v.sky, bounce, far);
    }
    colour = dropGloss(colour, ray, normal, inside, at, v.sky, v.sun, bounce, far);
    float alpha = edge * d.shown;
    return float4(colour * alpha * frameData[0].postScale, alpha);
}
