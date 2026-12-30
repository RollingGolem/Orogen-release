implementing orogen;

struct RockGrain {
    float2 warp, chips;
};

RockGrain rockGrain(float3 p, float3 local, float pixel) {
    RockGrain n = { grain(p, 128, pixel), grain(local, 8, pixel) };
    return n;
}

// Metres across a pixel beyond which chips and slabs no longer show.
static const float AFAR = 0.25;

// What beds and upright joints make of a face, at every size that a pixel can tell.
struct Masonry {
    float tone, open; // Its shade against the mean, and the light that cracks and overhangs leave.
    float3 lean; // Added to its normal.
    float ledge, lip; // Share that faces up, and how near a place is to the upper edge of a bed that stands out.
    float3 along; // How finely its flecks lie along each axis: drawn out along columns, or along beds.
};

static const float3 COLUMNS = float3(1, 1, 0.5), BEDS = float3(0.25, 0.25, 1);

// Metres of a flow of lava, or of a thick bed. Some have parted from foot to head into columns and blocks, and the others lie in thin beds.
static const float FLOW = 8;

// `rise` is how far the eye sees up a face for each metre that it sees in from its edge. The `rough` light and dark of the rock frays its edges.
// The blocks of a `weathered` face have aged each in its way. Where the mesh is too coarse for the faces of a `stair`, gaps between its blocks show
// dark, and some of these are pale along its edge.
Masonry masonry(float3 bent, float3 face, float2 worn, float2 chips, float parted, float weathered, float rise, float rough, float pixel, Stair stair) {
    bent += float3(1.6 * worn + 0.9 * chips, 1.0 * worn.x - 0.6 * chips.y) + 10 * pixel * (rough - 1);
    Masonry m = { 1, 1, 0, 0, 0, 1 };
    float3 facing = float3(dot(face, normalize(BED_SETS[0])), dot(face, normalize(BED_SETS[1])), face.z);
    float3 along = rsqrt(max(1 - facing * facing, 0.04));
    Joints flow = jointed(bent, 4 * FLOW, FLOW);
    bool upright = roll(flow.id, 21) < parted;
    m.along = upright ? COLUMNS : BEDS;
    // Clefts gape where blocks have fallen out of their sides, and close between.
    float gaps = stair.face * smoothstep(0.2, 0.6, pixel), gape = 0.45 * smoothstep(-0.1, 0.15, chips.x + 0.5 * worn.y);
    [loop] for (float size = 64; size > 0.2; size *= 0.5) {
        float shown = smoothstep(lerp(1.5, 1, weathered), lerp(6, 3.5, weathered), size / pixel);
        if (shown <= 0) break;
        bool within = upright && size < FLOW;
        Joints b = within ? jointed(bent, size, 2.5 * size, -1, flow.bed) : jointed(bent, size, size);
        // A block that fell not long ago left a dark scar, and one that has weathered for ages is pale. The parts of a great one make up for one another.
        // Beds of rock that has not parted keep a shade of their own as far as they run.
        float age = roll(b.id, 5), reach = min(size, 16);
        m.tone *= exp(shown * pow(max(size, 1), lerp(-0.6, -0.55, weathered)) * (0.30 * (age - 0.5) + 0.25 * smoothstep(0.80, 0.95, age) - 0.20 * smoothstep(0.20, 0.06, age)));
        if (size >= FLOW) m.tone *= exp(0.6 * shown * (1 - parted) * (roll(b.bed, 9) - 0.5));
        m.lean += shown * 0.25 * (unpackSeed(hash(b.id ^ 6)) - 0.5);
        if (size == CHIP) m.lip = max(m.lip, stair.rim * smoothstep(0.45, 0.7, roll(b.id, 23)));
        float3 bold[2] = { unpackSeed(hash(b.id ^ 7)), unpackSeed(hash(b.id ^ 8)) };
        [unroll] for (int j = 0; j < 3; j++) {
            [unroll] for (int side = 0; side < 2; side++) {
                float away = abs(side == 0 ? b.low[j] : b.high[j]) * along[j];
                // How far the rock past the joint stands out beyond this block, in metres.
                float past = (side == 0 ? -b.before[j] : b.after[j]) * 2.5 * bold[side][j] * bold[side][j];
                float deep = 0.09 * reach * abs(past), told = shown * min(1, deep / pixel);
                bool above = j == 2 && side == 1;
                if (past > 0) m.open *= 1 - told * (above ? 0.3 : gape) * exp(-away / (1.5 * deep + 0.4 * pixel));
                else m.tone *= 1 + 0.25 * told * smoothstep(0.002, 0.03, pixel) * exp(-away / (0.6 * deep + 0.4 * pixel));
                if (above && past < 0) m.lip = max(m.lip, told * smoothstep(0.3, 0.7, roll(b.id, 23) + 2 * chips.x) * exp(-away / (0.05 * size + 0.6 * pixel)));
                if (j == 2 && side == 0 && past > 0 && size < FLOW) m.ledge = max(m.ledge, told * smoothstep(1.5, 0.5, away / (3 * deep * rise + 0.3 * pixel)));
                // Weather has worn the edges of small blocks into a groove along the joint, some deep and most hardly.
                float width = (j == 2 ? 0.06 : 0.08) * size, into = away / (width + 0.5 * pixel);
                float depth = abs(side == 0 ? b.before[j] : b.after[j]) * (0.3 + 0.7 * bold[side][j]);
                if (size < FLOW) m.open *= 1 - shown * (j == 2 ? 0.28 : lerp(0.2, 0.7, gaps)) * depth * exp(-into * into) * min(1, 2 * width / pixel);
            }
        }
    }
    return m;
}

// What the relief of a real wall adds to a normal, and its light and dark, at the sizes that a pixel can just tell.
float4 brokenFace(Footprint f, float3 form, float3 local) {
    float4 face = float4(0, 0, 0, 1);
    float octave = 0.5 * log2(max(f.width, 0.03) / 0.03);
    [unroll] for (int i = 0; i < 2; i++) {
        float k = floor(octave) + i, share = i == 0 ? 1 - frac(octave) : frac(octave);
        if (k < 1 || share <= 0) continue;
        Scan scan = UPRIGHT_FACE;
        scan.repeats = max(round(scan.repeats * exp2(-2 * k)), 1);
        scan.relief = 0;
        Footprint wide = f;
        wide.dx *= 12;
        wide.dy *= 12;
        Material fine = laidScan(scan, f, form, local, uint(k));
        face.w *= lerp(1, clamp(luma(fine.albedo) / luma(laidScan(scan, wide, form, local, uint(k)).albedo), 0.5, 1.6), 0.6 * share);
        face.xyz += 0.25 * share * fine.normal;
    }
    return face;
}

// How far wind and light have aged a face that `dries` as `bedrock` has it, and how much of it lies under the rubble between steps.
float weatheringOf(float up, float dries) { return max(dries, smoothstep(0.10, 0.34, up)); }
float rubbleOn(float up, float dries) { return (1 - max(dries, 0)) * smoothstep(0.55, 0.72, up); }

// What the steps, beds and joints of layered rock make of a place on it.
struct Hewn {
    Stair stair;
    Masonry built;
};

static const Hewn UNHEWN = { { 0, 0, 0, 0, 0 }, { 1, 1, 0, 0, 0, 1 } };

// The partings in a massive face. The first cut runs on, the cross joints end at it,
// and the sheets split last. Open joints catch light on one side and shade the other.
Masonry splitFace(float3 bent, Joints buttress, float3 face, float2 kinds, float2 warp, float2 worn, float2 chips, float pixel) {
    Masonry m = UNHEWN.built;
    float wall = smoothstep(0.85, 0.44, face.z);
    if (wall <= 0) return m;
    m.along = COLUMNS;
    float broken = max(kinds.x, kinds.y);
    float3 across = float3(dot(face, normalize(JOINT_SETS[0])), dot(face, normalize(JOINT_SETS[1])), dot(face, normalize(JOINT_SETS[2])));
    float3 span = sqrt(saturate(1 - across * across));
    float3 fray = float3(warp.x - worn.y, warp.y + worn.x, worn.y - warp.x) + 0.58 * chips.yxy;
    float split = smoothstep(-0.2, 0.12, warp.x + 0.3 * worn.x);
    float3 common = float3(lerp(0.42, 1, split), lerp(0.95, 0.54, split), lerp(0.24, 0.76, broken));
    [loop] for (float size = BUTTRESS; size >= 1; size *= 0.25) {
        float shown = wall * smoothstep(1.6, 5.5, size / pixel);
        if (shown <= 0) break;
        Joints b = size == BUTTRESS ? buttress : jointed(bent, size);
        float3 gap = gapOf(b), step = select(gap < 0, b.before, b.after);
        float3 lateral = sign(gap);
        float3 past = lateral * step;
        float3 cut = common * saturate(abs(step) + 1.7 * fray + 0.24 * broken);
        float3 reach = (0.013 + 0.067 * cut * cut) * size;
        float3 width = reach + pixel * 0.55 * span;
        float3 seen = shown * smoothstep(0.12, 0.72, span) * cut * reach / width;
        float3 scar = seen * saturate(1 - abs(gap) / (2.1 * width));
        float3 groove = scar * saturate(1 - abs(gap) / width);
        float fissure = saturate(dot(groove, 0.74 + 0.26 * past));
        m.open *= 1 - 0.78 * fissure;
        m.tone *= (1 - 0.34 * fissure) * (1 + 0.24 * dot(scar - groove, max(-past, 0)));
        float3 side = lateral * (scar - 0.73 * groove) * (0.75 + 0.42 * abs(past));
        m.lean += side.x * normalize(JOINT_SETS[0]) + side.y * normalize(JOINT_SETS[1]) + side.z * normalize(JOINT_SETS[2]);
        float age = roll(b.id, 4) - 0.5;
        float ragged = shown * (0.23 + 0.45 * broken + 0.46 * max(cut.x, cut.y));
        m.tone *= 1 + 0.28 * ragged * age;
        m.lean -= ragged * 0.24 * (float3(roll(b.id, 1), roll(b.id, 2), roll(b.id, 3)) - 0.5);
        m.lip = max(m.lip, scar.z * saturate(-past.z));
    }
    return m;
}

// The face of layered rock at a place, with the relief of a real wall.
Masonry walled(Shading x, float3 normal, float3 form, Footprint f, float2 chips, float columns, float dries, Stair stair) {
    float3 local = localAt(x.at);
    // Rubble has no cracks that run on.
    float4 rough = lerp(brokenFace(f, form, local), float4(0, 0, 0, 1), rubbleOn(normal.z, dries));
    Masonry m = masonry(amongJoints(worldAt(x.at), local, true), form, grain(local, 32, x.pixel) - GRAIN, chips - GRAIN, columns, weatheringOf(normal.z, dries),
                        max(x.view.z, 0) / max(dot(x.view, form), 0.15), rough.w, x.pixel, stair);
    m.tone *= rough.w;
    m.lean += rough.xyz;
    return m;
}

// Leaves the upper three bytes of the last word free.
uint4 packHewn(Hewn h) {
    Stair s = h.stair;
    Masonry m = h.built;
    float3 lean = 0.5 * m.lean + 0.5;
    return uint4(packHalf2x16(float2(s.into, s.grade)),
                 packShare(s.nook, 6, 12) | packShare(m.ledge, 6, 18) | packShare(m.lip, 8, 24),
                 packShare(sqrt(m.tone / 4), 10, 0) | packShare(lean.x, 7, 10) | packShare(lean.y, 7, 17) | packShare(lean.z, 7, 24) | (m.along.z < 1 ? 1u << 31 : 0),
                 packShare(m.open, 8, 0));
}

Hewn unpackHewn(uint4 code) {
    float2 run = unpackHalf2x16ToFloat(code.x);
    float tone = share(code.z, 0, 10);
    float3 lean = 2 * float3(share(code.z, 10, 7), share(code.z, 17, 7), share(code.z, 24, 7)) - 1;
    Hewn h = { { run.x, run.y, 0, 0, share(code.y, 12, 6) },
               { 4 * tone * tone, share(code.w, 0, 8), lean, share(code.y, 18, 6), share(code.y, 24, 8), code.z >> 31 != 0 ? COLUMNS : BEDS } };
    return h;
}

// Where two scans meet, whichever stands higher hides the other, so that the cracks of one run into the other.
[ForceInline] float contest(float t, float base, float top) {
    return smoothstep(-0.15, 0.15, 2 * t - 1 + 4 * t * (1 - t) * (top - base));
}

// A scan lies upright and flat along whichever of a cube's faces, edges and corners a surface faces most nearly,
// so that it hardly stretches. A wall that leans by less than a third still counts as upright.
struct Lay {
    float3 others, turn, side;
    float t; // From the lie without the axis nearest to its turn to that with it. Only this one needs both.
};

Lay layOf(float3 form) {
    form.z *= 0.55;
    float3 size = abs(form) / max(abs(form.x), max(abs(form.y), abs(form.z)));
    float3 near = abs(size - 0.414);
    Lay l;
    l.turn = near.x <= min(near.y, near.z) ? AXIS_X : near.y <= near.z ? AXIS_Y : AXIS_Z;
    l.t = smoothstep(0.36, 0.47, dot(l.turn, size));
    l.others = step(0.414, size) * (1 - l.turn);
    l.side = sign(form);
    return l;
}

// The axes of the scan on one of the two lies, and the place on it.
float2 laidAt(Lay l, int i, float repeats, float3 local, uint id, out float3 u, out float3 v) {
    float3 lie = normalize((l.others + i * l.turn) * l.side);
    u = abs(lie.z) > 0.9 ? AXIS_X : normalize(cross(AXIS_Z, lie));
    v = cross(lie, u);
    // Whole repeats along the axes keep the wrap of `local`.
    u = round(u * repeats) / repeats;
    v = round(v * repeats) / repeats;
    return projectPlane(local, u, v) + unpackSeed(hash(id)).xy * LAYOUT_DETAIL_PERIOD / repeats;
}

Material laidScan(Scan scan, Footprint f, float3 form, float3 local, uint id) {
    Lay l = layOf(form);
    Material m = (Material)0;
    [loop] for (int i = 0; i < 2; i++) {
        if ((i == 0 ? 1 - l.t : l.t) <= 0) continue;
        float3 u, v;
        float2 at = laidAt(l, i, scan.repeats, local, id, u, v);
        Material laid = scanAt(scan, f, at, u, v, projectPlane(f.dx, u, v), projectPlane(f.dy, u, v));
        m = i == 1 && l.t < 1 ? mixMaterial(m, laid, contest(l.t, m.height, laid.height)) : laid;
    }
    return m;
}

// Its height alone, as `scanAt` tells it, and that without all that is narrower than `broad` metres. `width` is that of what reads it.
float2 laidHeight(Scan scan, Lay l, float3 local, uint id, float width, float broad) {
    float scale = scan.repeats / LAYOUT_DETAIL_PERIOD;
    float2 level = max(log2(float2(width, broad) * scale * LAYOUT_MATERIAL_SIDE), 0), height = 0;
    [loop] for (int i = 0; i < 2; i++) {
        if ((i == 0 ? 1 - l.t : l.t) <= 0) continue;
        float3 u, v;
        float3 uv = float3(laidAt(l, i, scan.repeats, local, id, u, v) * scale, scan.layer);
        float2 own = saturate(0.5 + 1.6 * (float2(matSurface.SampleLevel(uv, level.x).y, matSurface.SampleLevel(uv, level.y).y) - scan.mid));
        height = i == 1 && l.t < 1 ? lerp(height, own, l.t) : own;
    }
    return height;
}

// One wall of quiet, jointed and upright rock. At its true size it is cut along seams that wander, so that its
// repeats never line up.
Material wall(Footprint f, float3 form, float3 local, float2 kinds, float larger, uint cut, float next) {
    Scan scans[3] = { QUIET_FACE, JOINTED_FACE, UPRIGHT_FACE };
    float3 shares = float3(1, kinds);
    Material m = (Material)0;
    [loop] for (uint k = 0; k < 3; k++) {
        if (shares[k] <= 0 || k < 2 && kinds.y >= 1 || k == 0 && kinds.x >= 1) continue;
        Scan scan = scans[k];
        scan.repeats = max(round(scan.repeats / larger), 1);
        // From here its relief no longer moves with the eye. The enlarged ones leave to the others what is finer than their texels.
        scan.relief = larger > 1 ? -1 : 0;
        Material laid = (Material)0;
        [loop] for (uint i = 0; i < 2; i++) {
            if ((i == 0 ? 1 - next : next) <= 0) continue;
            Material one = laidScan(scan, f, form, local, larger > 1 ? k : cut + i);
            laid = i == 1 && next < 1 ? mixMaterial(laid, one, contest(next, laid.height, one.height)) : one;
        }
        bool alone = k == 0 || shares[k] >= 1;
        m = alone ? laid : mixMaterial(m, laid, contest(shares[k], m.height, laid.height));
    }
    return m;
}

// Where the seams of the wall at its true size run: the cut, and from the half its share of the next.
float wallCut(float3 p) {
    float3 wave = sin(2 * PI / 32768 * mul(float3x3(293, 131, 217, -127, 269, 251, 173, -211, 331), p));
    return 32 + 1.6 * (wave.x + wave.y + wave.z);
}

// The crust that shows within reach of the hand, two metres across.
Scan crustScan() {
    Scan skin = ALPINE;
    skin.relief *= skin.repeats / 512;
    skin.repeats = 512;
    return skin;
}

// Metres that rock stands out of its mesh, less than `STONE_RELIEF`: the crust, and what of the wall beneath it is narrower than half a metre.
// Seams are soft here, for a step would stretch what is drawn on it. `form` as for `wall`.
float rockRise(float3 form, float3 p, float3 local, float2 kinds, float width) {
    static const Scan FACES[3] = { QUIET_FACE, JOINTED_FACE, UPRIGHT_FACE };
    Lay l = layOf(form);
    Scan skin = crustScan();
    float rise = (laidHeight(skin, l, local, 0, width, 1).x - 0.5) / 1.6 * skin.relief;
    float at = wallCut(p), next = smoothstep(0.38, 0.62, frac(at));
    float3 shares = float3(1, kinds);
    float2 stands = 0;
    float relief = 0;
    [loop] for (uint k = 0; k < 3; k++) {
        if (shares[k] <= 0 || k < 2 && kinds.y >= 1 || k == 0 && kinds.x >= 1) continue;
        float2 laid = 0;
        [loop] for (uint i = 0; i < 2; i++) {
            if ((i == 0 ? 1 - next : next) <= 0) continue;
            float2 one = laidHeight(FACES[k], l, local, uint(at) + i, width, 0.5);
            laid = i == 1 && next < 1 ? lerp(laid, one, next) : one;
        }
        float t = k == 0 || shares[k] >= 1 ? 1 : shares[k];
        stands = lerp(stands, laid, t);
        relief = lerp(relief, FACES[k].relief, t);
    }
    rise += (stands.x - stands.y) / 1.6 * relief;
    return rise / (1 + abs(rise) / STONE_RELIEF);
}

// The faces of a real wall, and within reach of the hand the crust that covers them. `layered` rock gets its greater forms from `masonry`.
Material breakage(Footprint f, float3 form, float3 p, float3 local, float2 kinds, bool layered = false) {
    // The filter over frames softens what one pixel resolves.
    // Along a face seen aslant it takes the same share as across it, up to a limit.
    float stretch = max(length(f.dy) / max(length(f.dx), 1e-6) / 8, 1);
    f.dx *= 0.7 * sqrt(stretch);
    f.dy *= 0.7 * rsqrt(stretch);
    // Near by, a scan lies along the rock itself, wherever that turns from the wall.
    float3 face = form + lerp(4, 2.5, smoothstep(0.01, 0.1, f.width)) * f.face;
    Material m = { 1, 0, 0.8, 1, 0.5, 0, 0, 0 };
    float own = 1 - smoothstep(0.22, 0.44, f.width), range = lerp(0.3 * smoothstep(0.015, 0.06, f.width), 1, smoothstep(0.12, 0.6, f.width));
    if (own > 0) {
        float at = wallCut(p);
        m = mixMaterial(m, wall(f, face, local, kinds, 1, uint(at), smoothstep(0.38, 0.62, frac(at))), own);
    }
    // From afar its cracks are thinner than a pixel, and only their mean shade shows.
    float thin = smoothstep(0.04, 0.16, f.width);
    m.ao = lerp(m.ao, 0.88, 0.8 * thin * own);
    m.albedo = lerp(m.albedo, 1, 0.35 * thin * own);
    // Rock breaks alike at every size. The same walls show eight times as wide, and across a valley only those. A far
    // range shows them 48 times as wide.
    float vast = smoothstep(2.5, 7, f.width);
    [loop] for (int i = layered ? 2 : 0; i < 2; i++) {
        float share = range * (i == 0 ? 1 - vast : vast);
        if (share <= 0) continue;
        Material great = wall(f, form, local, kinds, i == 0 ? 8 : 48, 0, 0);
        m.albedo *= lerp(1, great.albedo, share);
        // The mesh of a cliff holds most of this relief.
        m.normal += share * lerp(0.35, 1, vast) * great.normal;
        m.ao *= lerp(1, great.ao, 0.5 * share);
    }
    // They lend their light and dark, and part of their own colour.
    float light = luma(m.albedo);
    m.albedo = light * lerp(1, m.albedo / max(light, 1e-3), 0.25);
    float close = 1 - smoothstep(0.0025, 0.012, f.width);
    if (close > 0) {
        Scan skin = crustScan();
        Material crust = laidScan(skin, f, face, local, 0);
        // At arm's length its own grain shows once more, a sixth as wide.
        float arm = 1 - smoothstep(0.0004, 0.0016, f.width);
        if (arm > 0) {
            skin.repeats *= 6;
            skin.relief = 0;
            Material fine = laidScan(skin, f, face, local, 1);
            crust.albedo *= lerp(1, fine.albedo, 0.7 * arm);
            crust.normal += 0.8 * arm * fine.normal;
        }
        // The scan of the wall is too coarse here for the cracks in it. They part along the grain of the crust, with
        // a worn lip, and darken with depth.
        float open = m.ao + 0.5 * (crust.height - 0.5), soft = 0.01 + 2 * f.width;
        float crack = close * (1 - smoothstep(0.20 - soft, 0.20 + soft, open));
        float lip = close * smoothstep(0.50, 0.25, open) * (1 - crack);
        m.albedo = lerp(m.albedo, max(m.albedo, 0.8), close) * lerp(1, crust.albedo, close) * (1 + 0.35 * lip);
        m.normal += 1.6 * close * crust.normal;
        m.roughness = lerp(m.roughness, crust.roughness, close);
        m.ao = lerp(m.ao, 1, 0.7 * close) * lerp(1, crust.ao, close) * lerp(1, saturate(0.12 + 3 * open), crack);
        m.height = lerp(m.height, crust.height, close);
        m.sunOcclusion = close * crust.sunOcclusion;
    }
    return m;
}

bool inBeds(RockLook kind) { return kind.bedded > 0.5; }

// Layered rock at a height. Each of its beds was laid in another age: some are red with iron, some pale, and thin ones lie between thick ones, but
// for those that stand as `sheer` walls.
RockLook inStrata(RockLook kind, float height, float sheer, float pixel) {
    float2 own = 0;
    [unroll] for (uint k = 0; k < 3; k++) {
        float thick = 64.0 / (1u << (2 * k)), u = height / thick + 0.37 * k, seen = smoothstep(1, 0.4, pixel / thick);
        if (seen <= 0) break;
        int bed = int(floor(u));
        float next = smoothstep(1 - clamp(pixel / thick, 0.06, 1), 1, u - bed);
        own += (k == 0 ? 1 : (1 - 0.25 * k) * (1 - 0.75 * sheer)) * seen * (lerp(unpackSeed(hash(uint(4 * bed + k))).xy, unpackSeed(hash(uint(4 * (bed + 1) + k))).xy, next) - 0.5);
    }
    float3 tone = exp2(kind.banded * (0.8 * own.y + max(own.x + 0.25, -0.1) * float3(0.30, -0.45, -0.60)));
    kind.dark *= tone;
    kind.light *= tone;
    return kind;
}

// How far a wall turns from the sun, whatever the time of day.
float sunless(float3 normal, float2 xy) { return smoothstep(-0.2, 0.8, dot(normal.xy, shadeward(xy))); }

// How far waves and their spray keep the rock of a salt shore wet at some height above it.
float washedAt(float salt, float height, float fray) { return saturate(4 * salt) * smoothstep(20, 9, height + 24 * fray); }

// Scans and breakage follow the broad `form` of the rock across its facets, and soil how `level` it lies without its sharp edges. A `fallen`
// stone has left its joints behind. Turf runs out over rock that is `rooted` in the ground. Where it is `cold`, `shelf` tells how far the
// ledges hold snow. Waves have `washed` it. It `dries` from all sides at 1, and at -1 neither sun nor wind reaches it.
Material bedrock(Shading x, float3 normal, float3 form, Footprint f, RockGrain n, RockLook kind, float3 turf, GroundLook look,
                 float moisture, float cold, out float shelf, float level, float atlas, bool fallen, float rooted, float washed, float dries, Hewn hewn) {
    shelf = -1;
    // An atlas is of another cliff. A few steps away the faces of this one take over.
    atlas *= 1 - smoothstep(0.02, 0.07, f.width);
    float3 p = worldAt(x.at), local = localAt(x.at);
    float pixel = x.pixel;
    float2 warp = n.warp - GRAIN, chips = n.chips - GRAIN;
    float2 broad = grain(p, 1024, pixel) - GRAIN;

    bool layered = !fallen && inBeds(kind);
    float3 bent = amongJoints(p, local, layered);
    Joints buttress = (Joints)0;
    if (!fallen || cold > 0) buttress = jointed(bent, BUTTRESS, layered ? BUTTRESS : 0);
    float2 kinds = jointing(p, bent, level, fallen, layered, cold);
    float2 worn = grain(local, 32, pixel) - GRAIN;
    Masonry built = layered ? hewn.built : UNHEWN.built;
    if (!layered && !fallen) built = splitFace(bent, buttress, form, kinds, warp, worn, chips, f.width);
    float weathered = weatheringOf(normal.z, dries), grown = moisture * (1 - look.frozen);
    // Between the steps of a slope lies rubble, much alike, and their faces have come apart into pale blocks and dark gaps.
    float open = 1 - max(dries, 0), rubble = rubbleOn(normal.z, dries), riven = open * weathered * (1 - rubble);
    if (layered) {
        built.along = lerp(built.along, BEDS, rubble);
        // A sheer wall is much alike all over, and what grows on rock evens out its blocks. Waves have cleaned out its joints.
        float bold = lerp(0.7, 1, weathered);
        built.tone = pow(built.tone, lerp(bold, lerp(0.5, 0.75, riven), grown));
        built.lean *= bold;
        built.open = pow(built.open, 1 - 0.6 * rubble + 0.25 * washed + 0.7 * (1 - weathered));
    }

    // A fitted atlas has its own detail.
    float detail = 1 - atlas * smoothstep(0.021, 0.085, f.width);
    Material scan = { 1, 0, 0.74, 1, 0.5, 0, 0, 0 };
    if (detail > 0) {
        scan = breakage(f, form, p, local, kinds, layered);
        // The great blocks are plain, some a little more than others. Their edges, and jointed rock, are so by half.
        float plain = fallen || layered ? 0 : lerp(0.12, 0.56, roll(buttress.id, 60)) * lerp(0.5, 1, smoothstep(0.5, 5, edgeOf(buttress, form)))
                                 * (1 - 0.35 * max(kinds.x, kinds.y)) * smoothstep(0.01, 0.05, f.width);
        scan.normal *= 1 - 0.8 * plain;
        scan.albedo = lerp(scan.albedo, 1, 0.55 * plain);
        // A crack sees next to nothing of the sky, as long as a pixel can tell it from the face beside it.
        float told = 1 - smoothstep(0.02, 0.09, f.width);
        scan.ao = lerp(lerp(scan.ao, 1, 0.55 * plain), pow(scan.ao, 1.7) * saturate(0.65 + 0.7 * scan.height), told);
        float pores = detailWeight(f.width, 0.0036, 5);
        if (pores > 0) {
            float3 grit = granules(local * 2, f.width);
            scan.normal += 0.17 * pores * grit;
            scan.albedo *= 1 + 0.18 * pores * grit.z;
        }
        scan.normal *= 1 - 0.5 * atlas;
        scan.albedo = lerp(scan.albedo, 1, 0.5 * atlas);
    }
    // Soil, water and moss follow the hollows of the scan.
    float hollow = clamp(lerp(1 - luma(scan.albedo), 1.5 - scan.height - scan.ao, 0.35) + 0.8 * (1 - built.open), -0.5, 0.7);

    Material rock = (Material)0;
    // What leans in layered rock is upright faces with ledges between them, once a pixel can tell these.
    float3 face = normal;
    if (layered) face = normalize(float3(face.xy, face.z * lerp(1, 0.4, smoothstep(1.5, 6, 2 / pixel) * smoothstep(0.7, 0.4, abs(face.z)))));
    rock.normal = normalize(lerp(face + built.lean - face * dot(face, built.lean), AXIS_Z, 0.7 * built.ledge));

    float mineral = saturate(0.42 + 0.70 * broad.y + 0.25 * warp.x);
    float3 oxide = lerp(float3(0.93, 0.97, 1.00), float3(1.07, 1.00, 0.89), saturate(0.5 + 1.3 * broad.x + 0.8 * warp.y));
    // Iron makes a rock dark. Where rain wets it, it rusts and pales as far as it lies open to the sky, but waves scour most of that off.
    float iron = smoothstep(0.16, 0.07, luma(kind.dark)), rust = grown * (1 - 0.7 * washed) * iron;
    rock.albedo = lerp(kind.dark, kind.light, mineral) * oxide * (0.68 * built.tone * (1 + rust * (0.7 * riven + 0.35 * rubble)));
    // Lichen darkens all that has stood in the rain for long. From afar only its mean shows.
    float near = 1 - smoothstep(0.01, 0.06, pixel);
    float crust = grown * lerp(0.75, smoothstep(-0.55, 0.45, hollow + 1.1 * broad.x + 0.9 * warp.y + 0.18 * atlas), near);
    // A stone that lies in the damp is overgrown all round.
    if (fallen) crust = max(crust, 0.85 * moisture);
    // Pale kinds fleck it, and lie densest on a face that wind and light reach. A sheer one stays wet and black between flecks that a pixel a metre
    // wide no longer tells apart. Waves leave few, and algae coat all of one that never dries.
    float gloom = grown * (1 - weathered) * max(-dries, 0);
    rock.albedo = lerp(rock.albedo, luma(rock.albedo) * lerp(float3(1.08, 0.98, 0.97), float3(1.27, 0.96, 0.78), iron), 0.5 * grown);
    float grows = lerp(0.25, 0.6, weathered) * (warp.x + broad.x) + 0.6 * (worn.x + chips.x) + 1.2 * lerp(1.4 / (1 + pixel * pixel), 1 - 0.3 * rubble, weathered) * speckle(p * built.along, pixel).x
                + lerp(0.7, 1.1, riven) * (built.tone - 1) + 0.6 * weathered * built.lip - 0.2 * hollow + 0.4 * max(dries, 0) - 0.05 * (1 - weathered);
    float pale = grown * (1 - 0.8 * washed) * (1 - gloom) * smoothstep(-0.15, 0.45, grows);
    rock.albedo *= lerp(1, lerp(float3(0.61, 0.58, 0.57), float3(0.66, 0.57, 0.51), iron), crust * (1 - 0.7 * weathered)) * (1 - 0.15 * washed);
    rock.albedo = lerp(rock.albedo, float3(0.0225, 0.0155, 0.0125), 0.85 * gloom);
    rock.albedo *= lerp(1, float3(1.12, 0.98, 0.82), rust);
    rock.albedo = lerp(rock.albedo, lerp(float3(0.125, 0.108, 0.082), float3(0.118, 0.077, 0.051), rust) * (built.tone * (1 + 0.15 * max(dries, 0) + 0.3 * riven)), pale);
    // Frost and snowmelt keep it bare and grey.
    rock.albedo = lerp(rock.albedo, luma(rock.albedo) * float3(0.95, 1.00, 1.08), 0.7 * cold);
    // Water runs down from ledges and out of the steep joints, and algae blacken its path.
    float steep = 1 - smoothstep(0.30, 0.70, abs(normal.z));
    float stain = 0, channel = 0;
    if (steep > 0 && !fallen) {
        Joints panel = jointed(bent, LAYOUT_PANEL, layered ? LAYOUT_PANEL : 0);
        if (look.frozen < 1) {
            // Each streak starts at the ledge above it, thins out at its own length and keeps to the hollows of the face.
            float2 run = grain(float3(p.xy, p.z * 0.03125), 16, pixel) - GRAIN;
            float2 trickle = grain(float3(local.xy, local.z * 0.03125), 4, pixel) - GRAIN;
            float drop = min(panel.high.z / 2.2, buttress.high.z);
            float reach = 55 * saturate(0.35 + 2.6 * run.x + 1.6 * trickle.y);
            float wet = run.y + 0.45 * trickle.x + 0.5 * warp.y - 0.05 + 0.6 * hollow;
            stain = steep * (1 - look.frozen) * smoothstep(0, 0.30, wet) * smoothstep(1, 0.3, drop / max(reach, 0.1));
            rock.albedo *= 1 - lerp(0.3, 0.12, smoothstep(0.05, 0.4, pixel)) * stain;
            // What has run down a great wall for ages has left broad dark streaks on it, which show from afar.
            float3 rockFace = float3(p.xy, p.z * 0.1875);
            float2 old = grain(rockFace, 256, pixel) - GRAIN;
            float2 trace = grain(rockFace, 64, pixel) - GRAIN;
            float mark = old.x + 0.37 * old.y + 0.66 * trace.y + 0.36 * run.x + 0.43 * broad.x;
            rock.albedo *= 1 - 0.47 * steep * smoothstep(0.045, 0.32, mark);
        }
        // The gullies along the greatest steep joints stay damp.
        float2 reach = float2(roll(panel.id, 50), roll(panel.id, 51));
        float2 far = abs(gapOf(panel).xy) / (2 + 16 * reach * reach);
        float2 across = float2(dot(form, normalize(JOINT_SETS[0])), dot(form, normalize(JOINT_SETS[1])));
        float2 gullies = smoothstep(0.35, 0.7, 1 - across * across) * smoothstep(1, 0.1, far - 0.85 * warp.x);
        channel = max(gullies.x, gullies.y) * steep;
        rock.albedo *= 1 - 0.43 * moisture * channel;
    }
    rock.roughness = saturate(0.80 - 0.16 * stain - look.sheen - 0.25 * washed);
    rock.height = 0.5;
    rock.ao = 1;
    if (cold > 0) {
        // Ledges narrower than a few pixels merge into those of the blocks above them in size.
        // Each swells, thins and breaks off with the width and the slope of its tread.
        float level = smoothstep(0.10, 0.62, normal.z);
        float breadth = 1.5 * warp.y + 1.3 * chips.x + 1.8 * broad.x + 0.75 * level - 0.30;
        float ledge = snowLedge(buttress, BUTTRESS * (0.10 + 0.28 * level), breadth + 0.32 * channel);
        ledge = lerp(-1, ledge, smoothstep(7, 2, pixel));
        if (pixel < 0.2) ledge = max(ledge, snowLedge(jointed(bent, SLAB, layered ? SLAB : 0, layered ? -1 : grazingSet(form)), SLAB, breadth));
        if (pixel < 0.12) ledge = max(ledge, snowLedge(jointed(bent, CHIP, layered ? CHIP : 0, layered ? -1 : grazingSet(form)), CHIP, breadth));
        // Snow also fills the chutes that run down a face.
        float chute = grain(float3(p.xy, p.z * 0.25), 512, pixel).y + 0.5 * warp.x;
        ledge = max(ledge, 6 * (chute - lerp(0.78, 0.61, smoothstep(0.15, 0.45, normal.z))) - 0.1);
        shelf = max(ledge, 1.22 * channel + 0.58 * breadth + 0.29 * built.lip - 1.13);
    }

    if (detail > 0) {
        scan = finishScan(scan, rock.albedo, rock.normal, 1);
        // A slope that turned from the eye would mirror the sky.
        scan.normal = normalize(scan.normal + x.view * max(0, 0.25 - dot(scan.normal, x.view)));
        scan.roughness = saturate(0.5 * scan.roughness + rock.roughness - 0.28);
        rock = mixMaterial(rock, scan, detail);
    }
    rock.ao *= built.open * (1 - 0.6 * hewn.stair.nook);
    if (!layered) rock.sunOcclusion = max(rock.sunOcclusion, 0.54 * (1 - built.open));
    // The blackest crust still returns some of the light.
    rock.albedo = sqrt(rock.albedo * rock.albedo + 0.0004);
    float damp = moisture * open * (1 - look.mossLoss) * (1 - washed);
    if (damp > 0 && max(level, normal.z) > 0) {
        bool ledge = level > 0.45 && !fallen;
        float soil = 0;
        if (ledge || normal.z >= MOSS_UP) soil = soilIn(bent, form, kinds.x, layered, pixel);
        // From afar broader patches along the beds, and the finest grain of the pixel, stand in for the bands of noise that it has lost.
        float3 q = p * float3(0.25, 0.25, 1);
        float2 grit = (1 - bandFade(8, pixel)) * (1.5 * (grain(q, 32, pixel) - GRAIN) + 0.35 * speckle(q, pixel) - 0.3 * built.lip);
        // Rubble that slides sheds it.
        mossBed(rock, local, normal, max(level, normal.z), shadeward(x.at.xy), f, layered ? damp * (1 - 0.5 * rubble) : damp, n.chips + grit, soil);
        if (ledge) ledgeSoil(rock, local, normal, level, f, turf, damp, warp, chips + grit, grain(local, 2, pixel) - GRAIN + grit, soil + 1.3 * hollow, rooted);
    }
    return rock;
}

// Depth of the soil on a ledge, from bare rock below zero to rooted turf at one.
float soilDepth(float up, float2 warp, float2 chips, float2 splinter, float soil) {
    return 1.3 * smoothstep(0.58, 0.97, up) - 0.85 + 1.3 * warp.x + 2.0 * chips.y + 0.95 * splinter.x + 0.35 * soil;
}

// Turf that no herd can reach stands tall and dark.
float3 uncropped(float3 turfTint) { return float3(0.48, 0.52, 0.80) * turfTint; }

// Grit washes onto the rim of a ledge. Dry grass roots in the soil behind it, and green turf where
// that is deep. The mat ends in a ragged lip that shades its foot.
void ledgeSoil(inout Material m, float3 local, float3 normal, float level, Footprint f, float3 turfTint, float damp,
               float2 warp, float2 chips, float2 splinter, float soil, float rooted) {
    float2 crumb = grain(local, 0.5, f.width) - GRAIN;
    float ragged = 0.55 * crumb.x + 0.30 * (0.5 - m.height);
    float depth = soilDepth(level, warp, chips, splinter, soil) - 0.4 * (1 - damp) + ragged + 0.6 * rooted;
    float grit = smoothstep(-0.45, 0.10, depth - 0.35 * rooted);
    if (grit <= 0) return;
    m.albedo *= lerp(1, float3(0.66, 0.59, 0.49) * (1 + 0.5 * crumb.y), grit);
    // Turf reaches in from the meadow. Ledges out of its reach hold scraps between the tufts that grow there.
    depth -= (1 - rooted) * (0.75 - 1.5 * (crumb.y + splinter.x));
    // From afar its scraps are too small to tell, and only their share shows.
    float afar = smoothstep(0.1, 0.8, f.width), mat = smoothstep(0.12 - 0.4 * afar, 0.30 + 0.4 * afar, depth);
    m.ao *= 1 - 0.5 * smoothstep(-0.12, 0.10, depth) * (1 - mat) * (1 - afar);
    if (mat <= 0) return;
    Sod sod = laidSod(THIN_TURF, f.dx.xy, f.dy.xy, local.xy, 2);
    // Dead and living blades mingle right up to the edge, and in scraps on a crag half are dead.
    float green = lerp(0.5, 1, rooted) * smoothstep(-0.15, 0.25, 0.9 * warp.y + 1.1 * chips.x + 0.8 * splinter.x + 0.5 * (luma(sod.tone) - 1) + 0.1 * depth);
    float3 straw = lerp(float3(0.070, 0.054, 0.032), float3(0.142, 0.118, 0.070), saturate(0.5 + 1.8 * splinter.y));
    // Tufts shade one another at every distance, as the hollows under them did.
    float tuft = clamp(1 - 0.38 * (soil - 0.3), 0.35, 1.5);
    float3 tint = lerp(straw, lerp(uncropped(turfTint), turfTint, rooted), green) * (1 + 0.75 * crumb.y + 0.6 * splinter.x) * sod.tone * tuft;
    Material turf = plainMaterial(tint, normal, 0.9);
    float close = 1 - smoothstep(0.06, 0.22, f.width);
    if (close > 0) turf = mixMaterial(turf, finishScan(triplanar(MEADOW, f, local), tint, normal, 1.1), close);
    // The lip of the mat rounds over its edge.
    float lip = 1 - smoothstep(0.24, 0.62, depth);
    turf.normal = normalize(turf.normal + float3(chips.yx * 1.3 + splinter * 1.6 + crumb, 0) * lip);
    turf.ao *= 0.86;
    m = mixMaterial(m, turf, mat);
}

// Soil gathers along the joints of the level faces. From afar only its mean shows.
float soilIn(float3 bent, float3 form, float broken, bool layered, float pixel) {
    static const float MEAN = 0.4;
    if (pixel >= AFAR) return MEAN;
    int grazing = layered ? -1 : grazingSet(form);
    float2 slab = abs(gapOf(jointed(bent, SLAB, layered ? SLAB : 0, grazing)).xy);
    float2 chip = abs(gapOf(jointed(bent, CHIP, layered ? CHIP : 0, grazing)).xy);
    float soil = max(1 - smoothstep(0, 1.9, min(slab.x, slab.y)),
                     (0.30 + 0.35 * broken) * (1 - smoothstep(0, 0.9, min(chip.x, chip.y))));
    return lerp(soil, MEAN, smoothstep(0.1, AFAR, pixel));
}

// How far a point lies within the wedge of snow that a joint's ledge carries: 1 in the corner of the
// tread, 0 at the snow's surface. Few joints stand out far enough to hold any, and each tapers off.
float snowLedge(Joints b, float size, float breadth) {
    float deep = size * 0.26 * smoothstep(0.35, 1.15, 0.7 * roll(b.id, 32) + breadth);
    return deep > 0 ? max(1 + b.low.z / deep, -1) : -1;
}

// Share of a rock face under the snow that its small ledges hold. Up close each is white
// or bare. From afar a pixel sees their mean, so most cold rock is grey. Wind scours the steepest faces clean.
// None lies under an `overhang`.
float dusting(Material m, float3 face, float3 p, float pixel, bool overhang = false) {
    if (overhang) return 0;
    float2 gust = grain(p, 128, pixel) - GRAIN, patch = grain(float3(0.25 * p.xy, 1.5 * p.z), 16, pixel) - GRAIN;
    // The facets of a scan that turn up are its ledges, however steep the face.
    float ledge = safeNormal(m.normal).z;
    float held = 0.45 * face.z + 0.55 * ledge + 1.1 * (0.5 - m.height)
               + 0.9 * gust.x + 0.4 * patch.x - 0.10 * dot(face.xy, WIND_AXIS);
    float spread = lerp(0.12, 0.42, smoothstep(0.01, 0.35, pixel));
    return 0.86 * smoothstep(0.47 - spread, 0.47 + spread, held) * smoothstep(0.42, 0.62, 0.5 * (face.z + ledge) + 0.25 * patch.y);
}

void dust(inout Material m, float cover) {
    m.albedo = lerp(m.albedo, SNOW, cover);
    m.roughness = lerp(m.roughness, 0.65, cover);
    // The surface of a drift lies further out than the hollow that it fills.
    m.ao = lerp(m.ao, 1, 0.8 * cover);
    m.sunOcclusion *= 1 - 0.7 * cover;
    m.normal = normalize(m.normal + float3(0, 0, 0.5 * cover));
}

// How firmly snow lies on a rock face, from its `shelf`: zero at the edge of the sheet.
float snowHold(float3 face, float shelf) {
    return 0.62 * shelf + 1.3 * (face.z - 0.70) - 0.07;
}

// Half the width of the sheet's edge. A pixel that spans many ledges sees their mean cover.
float snowBlend(float pixel) {
    return 0.004 + 0.03 * saturate(pixel) + 0.05 * smoothstep(1.5, 7, pixel);
}

float snowShelf(float3 face, float shelf, float pixel) {
    float soft = 0.04 + snowBlend(pixel);
    return smoothstep(-soft, soft, snowHold(face, shelf));
}
