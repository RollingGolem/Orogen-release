implementing orogen;

// The joints that split bedrock into blocks, and the beds of layered rock. Mirrors `catalog/joints.rs`, which the terrain is built on, so
// that what is drawn here runs along what stands out there.

// Two steep sets, then the sheeting. In layered rock the steep sets stand upright, and level beds take the place of the third.
static const float3 JOINT_SETS[3] = { float3(30, -11, 6) / 32, float3(13, 15, -3) / 32, float3(-10, 8, 24) / 32 };
static const float3 BED_SETS[3] = { float3(30, -11, 0) / 32, float3(13, 15, 0) / 32, float3(0, 0, 1) };
static const float BUTTRESS = 64, SLAB = 16, CHIP = 4;

static const float TURN = 2 * PI / 32768; // Whole cycles fit the origin wrap.
float roll(uint id, uint k) { return unit16(hash(id ^ k)); }

// Joints wander, so that no edge is ruled.
float3 stray(float3 p) {
    float3 slow = TURN * float3(271 * p.y + 162 * p.z, 245 * p.z + 146 * p.x, 287 * p.x - 177 * p.y);
    float3 quick = TURN * float3(1617 * p.z - 887 * p.y, 1408 * p.x + 991 * p.z, 1721 * p.y + 730 * p.x);
    return 1.2 * sin(slow + 1.3 * sin(2 * slow)) + 0.2 * sin(quick + sin(2 * quick));
}

// A place among the joints of its rock. In `layered` rock its height counts metres up a pile of beds, which a gentle dip carries on for kilometres.
float3 amongJoints(float3 world, float3 local, bool layered) {
    float3 off = stray(world);
    if (layered) off.z = 0.3 * off.z + 24 * sin(TURN * (world.x + 2 * world.y)) + 5 * sin(TURN * (3 * world.y - 5 * world.x));
    return local + off;
}

// The joints of a set before and after a place `u` steps along it from the whole number `base`, and their seeds.
struct Between {
    float low, high;
    uint2 seeds;
};

Between between(float u, int base, uint mask, uint id, bool closes) {
    int near = int(floor(u + 0.5));
    uint seed = hash((uint(near + base) & mask) ^ id);
    int first = u < near + LAYOUT_STRAY * (unit16(seed) - 0.5) ? near - 1 : near, last = first + 1;
    uint other = hash((uint((first == near ? last : first) + base) & mask) ^ id);
    Between b = { 0, 0, first == near ? uint2(seed, other) : uint2(other, seed) };
    if (closes && (first + base & 1) == 0 && b.seeds.x >> 16 < LAYOUT_CLOSED) {
        first--;
        b.seeds.x = hash((uint(first + base) & mask) ^ id);
    } else if (closes && (last + base & 1) == 0 && b.seeds.y >> 16 < LAYOUT_CLOSED) {
        last++;
        b.seeds.y = hash((uint(last + base) & mask) ^ id);
    }
    b.low = first + LAYOUT_STRAY * (unit16(b.seeds.x) - 0.5) - u;
    b.high = last + LAYOUT_STRAY * (unit16(b.seeds.y) - 0.5) - u;
    return b;
}

// The block of bedrock around a point: metres to the joints of each set on either side, negative against its gradient, and how far the rock
// past them stands out, or lies back below zero.
struct Joints {
    uint id, bed;
    float3 low, high, before, after;
};

float3 gapOf(Joints b) { return select(-b.low < b.high, b.low, b.high); }

// Whole detail tiles between the two wrapped origins.
float3 jointTile() {
    return float3(LAYOUT_DETAIL_PERIOD * round((g.eye.xy - g.detailOrigin) / LAYOUT_DETAIL_PERIOD), 0);
}

// Counts from the local origin to keep the edge of a crack sharp. A set that `grazing` names lies almost along the face, and further apart.
// Layered rock has `beds` of some size, which came first, so the joints of each stop at its ends. `bent.z` counts metres up the pile there.
// `within` one of them the upright joints came first, and level ones stop at those.
Joints jointed(float3 bent, float spacing, float beds = 0, int grazing = -1, uint within = 0) {
    bool layered = beds > 0;
    Joints b = { hash(uint((layered ? beds : spacing) * 1024) ^ within), 0, 0, 0, 0, 0 };
    [unroll] for (int i = 0; i < 3; i++) {
        int k = layered && within == 0 ? (i + 2) % 3 : i;
        bool bed = layered && k == 2;
        float3 set = layered ? BED_SETS[k] : JOINT_SETS[k];
        float size = bed ? beds : k == grazing ? LAYOUT_PANEL : spacing;
        float turns = bed ? 0 : dot(set, jointTile()) / size;
        Between at = between(dot(set, bent) / size + frac(turns), int(floor(turns)), bed ? ~0u : uint(1024 / size) - 1, b.id, size < LAYOUT_PANEL);
        float metres = size * rsqrt(dot(set, set));
        b.low[k] = at.low * metres;
        b.high[k] = at.high * metres;
        b.before[k] = 2 * unit16(hash(at.seeds.x ^ 9)) - 1;
        b.after[k] = 2 * unit16(hash(at.seeds.y ^ 9)) - 1;
        b.id = at.seeds.x + (b.id << 9 | b.id >> 23);
        if (bed) b.bed = at.seeds.x;
    }
    return b;
}

// The grade of the treads between the faces of beds.
float treadAt(float grade, float hold) { return hold + LAYOUT_HEAPED * min(hold, 1) * (grade - hold); }

// How far a block of a bed stands out of a slope of this grade, as `Block::step` has it.
float standing(Joints b, float grade, float hold) {
    float shown = saturate((grade - hold + LAYOUT_EARLY) / 0.35);
    float2 end = abs(gapOf(b).xy) / (b.high.z - b.low.z);
    float sunk = saturate((min(end.x, end.y) - 0.4 * roll(b.id, 72)) / 0.1) * 0.6;
    return smoothstep(0.3, 0.7, roll(b.bed, 70)) * saturate((roll(b.id, 71) - lerp(0.95, 0.05, shown)) / 0.1) * lerp(sunk, 1, shown);
}

// What the eye meets among the steps of a slope.
struct Stair {
    float into, grade; // Metres that its ray runs on from the even slope of the mesh, and how steep what it meets is.
    float face, rim, nook; // Share of a face between two treads, and how near the upper edge and the foot of one are.
};

// Follows a ray from a place `bent` on a slope, given by its tilt, into those of its steps that a pixel can tell. The mesh holds those of eight cells and
// more, which span some 40 pixels, so the ray does not run on there.
Stair climbed(float2 tilt, float3 bent, float3 view, float hold, float pixel) {
    float steep = length(tilt), grade = steep, facing = dot(view.xy, tilt) / steep;
    Stair s = { 0, steep, 0, 0, 0 };
    [loop] for (float size = SLAB; size > 0.5; size *= 0.5) {
        float shown = smoothstep(2, 5, size / pixel), open = smoothstep(56, 32, size / pixel);
        if (shown <= 0 || grade <= hold - LAYOUT_EARLY || grade >= 0.9 * LAYOUT_RISER) break;
        Joints b = jointed(bent, size, size);
        float whole = shown * standing(b, grade, hold);
        if (whole <= 0.01) continue;
        float flat = lerp(grade, max(min(treadAt(grade, hold) * lerp(1, lerp(0.7, 1.15, roll(b.id, 73)), open), grade - 0.15), 0.05), whole), sheer = lerp(grade, LAYOUT_RISER, whole);
        // The tread and the face part from the slope at the lower and the upper end of the bed.
        float tread = (grade - flat) * -b.low.z / (grade * lerp(1, max(view.z + flat * facing, 0.02), open));
        float face = (sheer - grade) * b.high.z / (grade * lerp(1, max(view.z + sheer * facing, 0.02), open)), reach = open * min(tread, face);
        float thick = b.high.z - b.low.z, on = smoothstep(-0.5 * pixel, 0.5 * pixel, tread - face), up = clamp(-b.low.z - reach * view.z, 0, thick);
        bent -= reach * view;
        s.into += reach;
        float corner = flat * (sheer - grade) / (sheer - flat) * thick / grade, wide = 0.05 * size + 0.8 * pixel;
        s.rim = max(s.rim, open * whole * exp(-lerp(up / flat, thick - up, on) / wide));
        s.nook = max(s.nook, open * whole * exp(-abs(lerp((corner - up) / flat, up - corner, on)) / (0.1 * size + 0.5 * pixel)));
        s.face = max(s.face, open * whole * on);
        grade = lerp(flat, sheer, on);
    }
    s.grade = grade;
    return s;
}

// Share of the faces in ground of this grade.
float bared(float grade, float hold) {
    float tread = treadAt(grade, hold);
    return grade <= hold ? 0 : grade >= LAYOUT_RISER ? 1 : 1 - (LAYOUT_RISER - grade) / (LAYOUT_RISER - tread) * tread / grade;
}

// Whether a pixel shows a face where they take this share of the ground, but are too small to tell one by one. They still lie in lines.
float flecked(float share, float3 world, float pixel) {
    if (share <= 0 || share >= 1) return share;
    // Wider bands would not join where `world` wraps.
    float fleck = grainOf(float3(world.xy, 8 * world.z), 8 * clamp(32 * pixel, 1, 256), 8 * pixel).x;
    return smoothstep(-0.05, 0.05, fleck - lerp(0.70, 0.30, share));
}

int grazingSet(float3 normal) {
    [unroll] for (int k = 0; k < 3; k++) if (abs(dot(normal, normalize(JOINT_SETS[k]))) > 0.8) return k;
    return -1;
}

// Shares of jointed and of upright rock in a wall of quiet slabs. Mirrors `kinds` in `catalog/joints.rs`, by
// which worldgen places the cliffs. Where it is `cold`, frost has opened the joints wider.
[ForceInline] float2 jointing(float3 p, float3 bent, float level, bool fallen, bool layered, float cold = 0) {
    if (fallen || layered) return float2(fallen, layered);
    float swell = 0.62 + 0.38 * sin(TURN * dot(p, float3(311, -203, 477)));
    float2 share = 0;
    [unroll] for (uint k = 0; k < 2; k++) {
        float turns = dot(JOINT_SETS[k], jointTile()) / LAYOUT_PANEL;
        float u = dot(JOINT_SETS[k], bent) / LAYOUT_PANEL + frac(turns), near = floor(u + 0.5);
        uint id = hash((uint(int(near) + int(floor(turns))) & 7) ^ (81 + k) << 8);
        float apart = abs(u - near - 0.5 * (unit16(id) - 0.5)) * LAYOUT_PANEL * rsqrt(dot(JOINT_SETS[k], JOINT_SETS[k]));
        float wide = min((4 + 27 * roll(id, 1)) * swell + 16 * cold, 31);
        uint kind = roll(id, 2) < 0.3 ? 1 : 0;
        share[kind] = max(share[kind], smoothstep(-6, 6, wide - apart));
    }
    // Weather roughens whatever lies open to the sky.
    share.x = max(share.x, smoothstep(0.6, 0.85, level));
    return share;
}

// Metres along a face to the nearest joint that crosses it.
[ForceInline] float edgeOf(Joints b, float3 normal) {
    float3 facing = float3(dot(normal, normalize(JOINT_SETS[0])), dot(normal, normalize(JOINT_SETS[1])), dot(normal, normalize(JOINT_SETS[2])));
    float3 along = abs(gapOf(b)) * rsqrt(max(1 - facing * facing, 0.02));
    return min(along.x, min(along.y, along.z));
}

// Metres to the middle of the crevasse nearest to a place, along the fall of the ice, and half its width there. None opens where that is 0. The surface
// is `height` metres up before it tears, on a slope of some `grade`.
float2 crevasseAt(float3 p, float height, float grade) {
    float strain = saturate((grade - LAYOUT_STRAIN_0) / (LAYOUT_STRAIN_1 - LAYOUT_STRAIN_0));
    if (strain <= 0) return 0;
    float bend = dot(stray(float3(p.xy, 0)).xy, float2(0.9, 0.7)) + 6 * sin(TURN * (37 * p.x - 29 * p.y) + 1.2 * sin(TURN * (31 * p.x + 43 * p.y)));
    float phase = (height + bend) / LAYOUT_ICE_FALL, near = floor(phase + 0.5);
    uint id = hash((uint(int(near)) & 0xFFFF) ^ 0x49430000);
    float turn = 2 * PI * roll(id, 2), wide = roll(id, 3);
    float open = 0.42 * dot(sin(TURN * float3(173 * p.x + 239 * p.y, 127 * p.y - 311 * p.x, 83 * p.x - 349 * p.y) + turn * float3(1, 2, 3)), 1);
    float field = sin(TURN * (43 * p.x + 31 * p.y) + 1.9 * sin(TURN * (53 * p.y - 29 * p.x)));
    return float2((phase - near - 0.6 * (roll(id, 1) - 0.5)) * LAYOUT_ICE_FALL / grade, (0.4 + 2.6 * wide * wide) * saturate(1.6 * (open + min(field + 2 * strain - 1.3, 0.25))));
}
