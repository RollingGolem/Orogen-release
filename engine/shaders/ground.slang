implementing orogen;

[[vk::binding(BIND_GROUND, 0)]] Texture2DArray<uint> grounds;

// Cover and growing conditions from the same sample as the plants.
struct Shares {
    float rock, sand, snow, earth, damp, salt;
    float ice = 0; // A half on its margin, and all of it `LAYOUT_ICE_REACH` cells inside that.
    float cap = 0; // Dark country rock over an intrusion.
    float hollow = 0; // How deep a place lies in a bend of its cliff, and under it where waves have undercut that. Below zero it stands out into the wind.
};

float3 groundFields(uint word, uint width) {
    uint mask = (1u << width) - 1;
    return float3(uint3(word, word >> width, word >> (2 * width)) & mask) / mask;
}

Shares groundTexel(int2 texel, int layer) {
    uint packed = grounds.Load(int4(stacked(texel, layer, S), 0));
    float3 mineral = groundFields(packed, LAYOUT_MINERAL_BITS);
    float2 soil = groundFields(packed >> LAYOUT_SOIL_SHIFT, LAYOUT_SOIL_BITS).xy;
    float salt = bits(packed, LAYOUT_SALT_SHIFT, LAYOUT_SALT_BITS) / float((1u << LAYOUT_SALT_BITS) - 1);
    bool icy = packed >> LAYOUT_ICE_SHIFT != 0;
    Shares shares = { mineral.x, icy ? 0 : mineral.y, mineral.z, soil.x, soil.y, salt, icy ? mineral.y : 0, bits(packed, LAYOUT_CAP_SHIFT, 1) };
    return shares;
}

// The snow on what ice leaves of the ground, for a raster holds only that.
float beside(float snow, float ice) { return ice > 0 ? min(snow / max(1 - ice, 0.05), 1) : snow; }

Shares sharesAt(float2 lattice, int layer) {
    float2 p = lattice + HALO;
    int2 origin = int2(floor(p));
    float4 weights = bilinearWeights(p - origin);
    Shares shares = (Shares)0;
    [unroll]
    for (int k = 0; k < 4; k++) {
        Shares corner = groundTexel(origin + int2(k & 1, k >> 1), layer);
        shares.rock += weights[k] * corner.rock;
        shares.sand += weights[k] * corner.sand;
        shares.snow += weights[k] * corner.snow;
        shares.earth += weights[k] * corner.earth;
        shares.salt += weights[k] * corner.salt;
        shares.damp += weights[k] * corner.damp;
        shares.ice += weights[k] * corner.ice;
        shares.cap += weights[k] * corner.cap;
    }
    shares.snow = beside(shares.snow, shares.ice);
    return shares;
}

// The share of snow through a cubic spline, whose contours run smooth across the cells.
float smoothSnow(Raster r) {
    float2 p = clamp(r.lattice + HALO, 1, N + 2 * HALO - 2.001);
    int2 origin = int2(floor(p));
    float2 t = p - origin, u = 1 - t;
    float2 weights[4] = { u * u * u / 6, (4 + 3 * t * t * (t - 2)) / 6, (4 + 3 * u * u * (u - 2)) / 6, t * t * t / 6 };
    float2 sum = 0;
    [unroll] for (int k = 0; k < 16; k++) {
        Shares s = groundTexel(origin + int2(k & 3, k >> 2) - 1, r.layer);
        sum += weights[k & 3].x * weights[k >> 2].y * float2(s.snow, s.ice);
    }
    return beside(sum.x, sum.y);
}

// How much of its snow a face keeps: all of it up to 45 degrees, and none past 52.
float shedding(float2 tilt) { return smoothstep(1.28, 1.0, length(tilt)); }

// Snow `clings` to faces so much steeper than elsewhere.
Shares blendedShares(TileInstance t, float2 lattice, TerrainLod lod, float2 tilt, float clings) {
    tilt /= clings;
    Shares shares = sharesAt(lod.fine.lattice, lod.fine.layer);
    if (lod.mix) {
        Shares coarse = sharesAt(lod.coarse.lattice, lod.coarse.layer);
        shares.sand = lerp(shares.sand, coarse.sand, lod.blend);
        shares.salt = lerp(shares.salt, coarse.salt, lod.blend);
        shares.earth = lerp(shares.earth, coarse.earth, lod.blend);
        shares.ice = lerp(shares.ice, coarse.ice, lod.blend);
        shares.cap = lerp(shares.cap, coarse.cap, lod.blend);
    }

    // Rock follows broader features two levels up.
    Raster wide = rasterAt(t, lattice, max(lod.level - 2, 0));
    Shares broad = sharesAt(wide.lattice, wide.layer);
    if (lod.mix) {
        Raster coarse = rasterAt(t, lattice, max(lod.level - 3, 0));
        if (coarse.layer != wide.layer) {
            Shares distant = sharesAt(coarse.lattice, coarse.layer);
            broad.rock = lerp(broad.rock, distant.rock, lod.blend);
            broad.damp = lerp(broad.damp, distant.damp, lod.blend);
            broad.snow = lerp(broad.snow, distant.snow, lod.blend);
            broad.sand = lerp(broad.sand, distant.sand, lod.blend);
        }
    }
    // What the fine raster holds for rock and the broad one does not lies under the same sand.
    shares.sand = lerp(shares.sand, broad.sand, saturate(5 * shares.rock));
    if (broad.snow > 0) {
        shares.snow = smoothSnow(lod.mix ? lod.coarse : rasterAt(t, lattice, max(lod.level - 1, 0)));
        if (lod.mix) shares.snow = lerp(shares.snow, smoothSnow(wide), lod.blend);
        // None holds to a wall, by the slope of its smoothed face.
        if (length(tilt) > 0.8) shares.snow *= shedding(groundAt(rasterAt(t, lattice, max(lod.level - 1, 0))).tilt / clings);
        // A solitary outcrop on a snowy slope stays buried up to its steeper breaks.
        Raster ground = rasterAt(t, lattice, min(tileLevel(t), FOREST_LEVEL - 1));
        shares.snow = lerp(shares.snow, 1, smoothstep(0.35, 0.65, sharesAt(ground.lattice, ground.layer).snow) * smoothstep(1.14, 0.72, length(tilt)));
        // A lone one on an open slope stays buried even if it is steeper, up to a wall.
        Raster open = rasterAt(t, lattice, min(tileLevel(t), FOREST_LEVEL - 2));
        shares.snow = lerp(shares.snow, 1, smoothstep(0.6, 0.85, sharesAt(open.lattice, open.layer).snow) * smoothstep(1.40, 0.93, length(tilt)));
    }
    shares.snow *= smoothstep(1.48, 0.88, length(tilt));
    // A crag too fine for the broad raster still stands bare out of its snow.
    shares.rock = broad.rock + saturate(broad.snow - shares.snow);
    shares.damp = broad.damp;
    return shares;
}

// Whether ice covers a place, by its share there.
float iced(float share) { return smoothstep(0.44, 0.56, share); }

struct GroundGrain {
    float2 wide, broad, mid, knob, fine, tiny;
};

// How much of a place lies under patches with this `share` of the ground, by a noise from 0 to 1. Those that are `unseen` for their size count by their share.
float patchCover(float share, float spread, float soft, float unseen = 0) {
    return lerp(smoothstep(spread - soft, spread + soft, lerp(-soft, 1 + soft, share)), share, unseen);
}

GroundLook groundLook(BiomeBlend b) {
    GroundLook sum = {};
    for (uint i = 0; i < 4 && b.biomes.weight[i] > 0; i++) {
        float w = b.biomes.weight[i];
        GroundLook look = looks[b.biomes.id[i]].ground;
        sum.mossLoss += w * look.mossLoss;
        sum.rockBias += w * look.rockBias;
        sum.sheen += w * look.sheen;
        sum.wearLoss += w * look.wearLoss;
        sum.frozen += w * look.frozen;
        sum.silt += w * look.silt;
        sum.moss += w * look.moss;
        sum.needles += w * look.needles;
        sum.winter += w * look.winter;
        sum.swept += w * look.swept;
        sum.sheds += w * look.sheds;
    }
    return sum;
}

void tintSoil(inout float3 base, SoilLook look, float share, float tone, float patches, float watered) {
    // Dead grass bleaches to a pale grey straw.
    float3 straw = lerp(look.patch, luma(look.patch) * float3(1.10, 1.0, 0.74), 0.7);
    float3 tint = lerp(lerp(look.dark, look.light, tone), straw, look.patchWeight * share * patches);
    base = lerp(base, tint, share * look.weight);
    base = lerp(base, look.oasis, look.oasisWeight * share * watered);
}

// Iron reddens bare ground where no winter is cold. Frost leaves it buff. Where its colour has been measured it is known.
float3 rusted(float3 ground, float coldest, BiomeBlend b) { return lerp(luma(ground) * float3(1.16, 0.985, 0.70), ground, max(b.hue.a, lerp(0.3, 1, smoothstep(-5, 7, coldest)))); }

static const float3 LATERITE = float3(0.250, 0.094, 0.042);

float3 soil(float temp, float rain, BiomeBlend b, GroundGrain n, float damp) {
    float moisture = rain + 1.2 * damp;
    float3 dry = lerp(float3(0.31, 0.213, 0.121), float3(0.195, 0.154, 0.079), smoothstep(0.12, 0.40, moisture)) * tanned(b);
    float3 warm = lerp(dry, b.pal.turfTint, smoothstep(0.35, 0.90, moisture));
    float3 base = lerp(float3(0.15, 0.145, 0.088), warm, smoothstep(-5.5, 2.5, temp));
    float tone = saturate(0.52 + dot(n.mid - GRAIN, float2(1.6, 0.96)) + 0.97 * (n.knob.y - GRAIN.y) - 0.31 * damp);
    float swath = 0.56 * n.broad.y + 0.24 * n.mid.x + 0.20 * n.knob.x + 0.16 * (n.fine.y - GRAIN.y);
    float patches = smoothstep(0.47, 0.59, swath - 0.085 * damp);
    for (uint i = 0; i < 4 && b.biomes.weight[i] > 0; i++) {
        SoilLook look = looks[b.biomes.id[i]].soil;
        if (b.biomes.id[i] == BIOME_DESERT) {
            look.dark *= tanned(b);
            look.light *= tanned(b);
        }
        tintSoil(base, look, b.biomes.weight[i], tone, patches, damp);
    }
    return base;
}

// Waves that run down a slope, two to each `size` metres along its `side`: how strong they are here, and in which phase. No two are cut as deep.
float2 furrows(float2 p, float2 side, float size) {
    float2 q = p / size, wave = 0;
    int2 cell = int2(floor(q));
    [unroll] for (int k = 0; k < 9; k++) {
        int2 at = cell + int2(k % 3, k / 3) - 1;
        float3 own = unpackSeed(cellHash(at, uint(log2(CLOUD_PERIOD / size) + 0.5)));
        float2 off = q - at - 0.2 - 0.6 * own.xy;
        wave += exp(-2.5 * dot(off, off)) * (0.15 + 1.3 * own.z * own.z) * unitVector(4 * PI * dot(off, side));
    }
    return wave;
}

// Ribs and gullies that run down the steep faces of a far range, too small for the `cell` of its raster to hold and wide enough to be seen. Each
// set branches off the sides of the one before. `fall` is the ground's own tilt. Returns what they add to the tilt,
// then how far a point stands out on a rib, or lies back in a gully below zero.
float3 farGullies(float3 p, float2 fall, float cell, float pixel) {
    float seen = smoothstep(0.43, 0.92, length(fall));
    float3 sum = 0;
    if (seen <= 0) return sum;
    float2 tilt = fall;
    // The bed bends with spurs of harder rock, and the chutes split around them.
    float2 spur = grain(float3(p.xy, 0.42 * p.z), 256, pixel) - GRAIN;
    float size = 1024;
    [loop] for (int octave = 0; octave < 7; octave++, size *= 0.5) {
        float shown = seen * smoothstep(4, 10, size / pixel);
        if (shown <= 0) break;
        shown *= smoothstep(18, 6, size / max(cell, 3));
        if (shown <= 0) continue;
        float2 side = normalize(float2(-tilt.y, tilt.x) + 1e-5), wave = furrows(p.xy + min(22, 0.42 * size) * spur, side, size);
        // Straight flanks between a sharp crest and a sharp bed.
        float cut = shown * saturate(1.4 * length(wave)), grade = 0.185 * cut * min(length(tilt), 1.8);
        float2 phase = wave * rsqrt(max(dot(wave, wave), 0.001));
        float flank = smoothstep(-0.38, 0.38, phase.y) * 2 - 1;
        sum += float3(side * (flank * grade), cut * phase.x);
        tilt += side * (0.82 * flank * grade);
    }
    return sum;
}

// How far the scans of rock have shrunk to the size of a pixel, a hundred metres off and more.
float farRock(float pixel) { return smoothstep(0.06, 0.22, pixel); }

// How deep snow that covers this `share` of a slope lies at large.
float snowBed(float share, float steep) { return 0.42 * (2 * share - 0.66) + 0.6 * smoothstep(0.85, 0.50, steep) * smoothstep(0, 0.15, share); }

// How far the surface of lying snow stands above the mean of the rock: zero at the edge of the sheet, for a face
// without relief. It closes over all but the ground that stands well clear.
float snowDepth(float share, Ground land, GroundGrain n, float pixel) {
    if (share <= 0) return -1;
    // A step too low to shed it stays buried.
    float depth = snowBed(share, length(land.tilt));
    // Where the relief of the rock is as fine as a pixel, the edge follows the hollows of the ground and a few notches.
    float far = farRock(pixel);
    if (far > 0 && share < 0.98) {
        float notch = n.mid.y - GRAIN.y + 0.77 * (n.knob.x - GRAIN.x) + 0.5 * (n.broad.x - GRAIN.x);
        // On a wall that stands clear of the sheet they would hang down as drips.
        depth += far * ((notch > 0 ? 0.5 * smoothstep(0.05, 0.35, share) : 0.5) * notch + 2.5 * clamp(land.curvature, -0.08, 0.08));
    }
    return depth + 0.12 * (n.mid.y - GRAIN.y) + 0.10 * (1 - far) * (n.fine.x - GRAIN.x);
}

float snowCover(float depth, float pixel) {
    float soft = snowBlend(pixel);
    return smoothstep(-soft, soft, depth);
}

// How far rock stands out of its own mean: its ribs and edges out, and its cracks and treads back.
static const float ROCK_RELIEF = 0.26; // At most, or flakes of it would lie loose in the snow.
float rockRelief(Material stone, float3 face, float share, float pixel) {
    // Only ledges hold snow on a wall that stands clear of the sheet.
    return lerp(1, 0.15, farRock(pixel)) * clamp(1.1 * (stone.height - 0.5) - 0.45 * (stone.normal.z - face.z), -ROCK_RELIEF * smoothstep(0, 0.3, share), ROCK_RELIEF);
}

float layerShare(float share, inout float remaining) {
    float cover = saturate(share / max(remaining, 1.0 / 63));
    remaining -= share;
    return cover;
}

struct GroundUV {
    float3 point;
    float pattern;
};

GroundUV groundUV(float3 local, float2 knob, float2 fine) {
    knob -= GRAIN;
    fine -= GRAIN;
    local.xy += 0.68 * knob + 0.12 * fine;
    GroundUV uv = { local, fine.y + 0.55 * knob.x };
    return uv;
}

Material groundLayer(Scan scan, Footprint f, GroundUV uv,
                     float3 tint, float roughness, float strength, float detail) {
    Material m = plainMaterial(tint, f.face, roughness);
    if (detail > 0) {
        Material close = finishScan(horizontal(scan, f, uv.point, uv.pattern), tint, f.face, strength);
        close.roughness = lerp(close.roughness, roughness, 0.32);
        m = mixMaterial(m, close, detail);
    }
    return m;
}

// Turf photographed from the air, on ground of any colour.
struct Sod {
    float3 tone; // Against its mean.
    float bare; // Share of stones and grit, which alone reflect blue.
    float2 slope;
    float ao;
};

Sod mixSod(Sod a, Sod b, float t) {
    Sod s = { lerp(a.tone, b.tone, t), lerp(a.bare, b.bare, t), lerp(a.slope, b.slope, t), lerp(a.ao, b.ao, t) };
    return s;
}

// One of the ways to lay a scan. Whole tiles along both axes keep the wrap of `p`. `even` takes out whatever spans more than some 60 texels.
Sod laidSod(Scan scan, float2 dx, float2 dy, float2 p, int way, float even = 0) {
    float2 u = round(scan.repeats * unitVector(2.4 * way + 0.3)) / LAYOUT_DETAIL_PERIOD;
    float2x2 lay = float2x2(u, float2(u.y, -u.x));
    float3 uv = float3(mul(lay, p) + 0.37 * way, scan.layer);
    dx = mul(lay, dx);
    dy = mul(lay, dy);
    float4 colour = matColor.SampleGrad(uv, dx, dy);
    if (even > 0) colour.rgb *= lerp(1, scan.mean / matColor.SampleLevel(uv, 6).rgb, even);
    float2 xy = matNormal.SampleGrad(uv, dx, dy) * 2 - 1;
    float light = clamp(luma(colour.rgb) / luma(scan.mean), 0.35, 1.9);
    Sod s;
    s.tone = lerp(light, clamp(colour.rgb / scan.mean, 0.6 * light, 1.4 * light), 0.3);
    s.bare = smoothstep(0.20, 0.45, colour.b / max(colour.g, 1e-3));
    s.slope = (u * xy.x + float2(-u.y, u.x) * xy.y) * (rsqrt(dot(u, u)) * rsqrt(max(0.16, 1 - dot(xy, xy))));
    s.ao = colour.a;
    // A tile a few pixels wide would weave the ground like cloth.
    Sod mean = { 1, 0, 0, 1 };
    return mixSod(s, mean, smoothstep(0.025, 0.08, length(dx)));
}

// Regions cut from the scan each lie their own way, so that its tiles never line up.
Sod sodAt(Scan scan, Footprint f, float2 p, float region, float even = 0) {
    int way = int(floor(region));
    float t = smoothstep(0.42, 0.58, region - way);
    if (t <= 0) return laidSod(scan, f.dx.xy, f.dy.xy, p, way, even);
    Sod next = laidSod(scan, f.dx.xy, f.dy.xy, p, way + 1, even);
    return t < 1 ? mixSod(laidSod(scan, f.dx.xy, f.dy.xy, p, way, even), next, t) : next;
}

// Thin turf looks alike at every scale. Read again over `repeats` wide tiles, its bare and mossy places
// are the broad patches of a field.
Scan patchwork(float repeats) {
    Scan scan = THIN_TURF;
    scan.repeats = repeats;
    return scan;
}

// Where such a place is bare and how pale it is, spread about zero as a band of noise is.
float2 patches(Sod lie) {
    return float2(0.34 * (lie.bare - 0.36), clamp(0.40 * (luma(lie.tone) - 1), -0.2, 0.2));
}

// How bright a sward looks against its brightness from above, with leaves facing every way. They reflect
// light back towards the sun and pass it on, a little yellowed, away from it, and a low view sees more of them.
float3 swardSheen(Shading x) {
    if (all(x.sun == 0)) return 1;
    float cosine = clamp(dot(x.view, x.sun), -1, 1), sine = sqrt(1 - cosine * cosine), angle = acos(cosine);
    float3 scatter = 0.37 * (sine + (PI - angle) * cosine) + 0.33 * lerp(1, LEAF_SCATTER, 0.4) * (sine - angle * cosine);
    float depth = pow((x.sun.z + 1.3) / (x.sun.z + max(x.view.z, 0) + 0.3), 0.3);
    return lerp(1, scatter * depth, smoothstep(15, 60, length(x.at)));
}

// How far the roots of a closed stand bind soil over all but its steepest rock.
float rootedSoil(float forest) {
    return smoothstep(0.25, 0.75, forest);
}

// Rock that a slope bares whatever the cover raster says, which is too broad for a small cliff.
float steepRock(float steep, float bound) {
    return smoothstep(0.60, 0.92, steep - 0.42 * bound);
}

// Wind clears fallen leaves off the humps and heaps them in the hollows.
float heaped(float2 tiny, float2 fine, float curvature) {
    return smoothstep(-0.10, 0.12, tiny.x - GRAIN.x + 0.6 * (fine.y - GRAIN.y) + 4 * curvature);
}

// Whole leaves and twigs lie over each other on the fragments of the scan, the wettest lowest. `share` of them are
// there, and `needled` of those are dead sprays of a conifer.
void fallenLeaves(inout Material m, float2 p, Footprint f, float share, float needled) {
    static const int LAYERS = 7;
    float fade = 1 - smoothstep(0.007, 0.020, f.width);
    if (fade <= 0) return;
    [loop] for (int k = 0; k < LAYERS; k++) {
        // Cells of 5 to 15 cm, so that scraps lie among the whole leaves, and whole numbers of them along both axes to a wrap of `p`.
        int2 turn = int2(round(unitVector(1.93 * k + 0.4) * (LAYOUT_DETAIL_PERIOD / (0.055 + 0.016 * ((3 * k) % LAYERS)))));
        float2x2 lattice = float2x2(turn.x, turn.y, -turn.y, turn.x) / LAYOUT_DETAIL_PERIOD;
        float2 q = mul(lattice, p) + 0.37 * k;
        int2 cell = int2(floor(q));
        // The same for a cell a wrap away.
        int wrap = turn.x * turn.x + turn.y * turn.y;
        int2 place = (int2(turn.x * cell.x - turn.y * cell.y, turn.x * cell.y + turn.y * cell.x) + wrap) % wrap;
        uint bits = hash(uint(place.x) * 73856093u ^ uint(place.y) * 19349663u ^ uint(k) * 83492791u);
        float3 r = unpackSeed(bits), own = unpackSeed(hash(bits));
        if (r.z > share) continue;
        float size = lerp(0.45, 0.95, r.y);
        // One in nine is a twig, and one in five has rolled up.
        bool twig = own.z > 0.89;
        float narrow = twig ? 0.09 : own.x < 0.2 ? 0.30 : 0.62;
        float2 along = unitVector(2 * PI * r.x), side = float2(-along.y, along.x);
        // Rows of the leaf's frame, in lengths and widths of the leaf.
        float2x2 leaf = float2x2(side / (narrow * size), along / size);
        float2 at = mul(leaf, q - cell - 0.5 - (1 - size) * (own.xy - 0.5)) + 0.5;
        if (twig) at.x += 0.9 * sin(5 * at.y + 6 * own.x) * at.y * (1 - at.y);
        bool spray = !twig && unit8(bits >> 7) < needled;
        Scan scan = spray ? NEEDLES : leafScan(own.z < 0.45, true);
        // Four sprays share a scan side by side.
        float2 strip = spray ? float2(0.25, 0.25 * floor(4 * own.z)) : float2(1, 0);
        // What it covers and the shadow at its edge both fall on the leaves below.
        float2 cast = at + mul(leaf, mul(lattice, clamp(f.sunRay.xy, -2, 2) * (0.005 + 0.012 * own.y)));
        if (all(abs(cast - 0.5) < 0.5)) {
            float under = fade * (twig ? 0.8 : matSurface.SampleLevel(float3(cast.x * strip.x + strip.y, cast.y, scan.layer), 3.5).y);
            m.ao *= 1 - 0.65 * under;
            m.sunOcclusion = max(m.sunOcclusion, 0.8 * under);
        }
        if (all(abs(at - 0.5) < 0.5)) {
            float2 dx = mul(leaf, mul(lattice, f.dx.xy)), dy = mul(leaf, mul(lattice, f.dy.xy));
            float3 uv = float3(at.x * strip.x + strip.y, at.y, scan.layer);
            dx.x *= strip.x;
            dy.x *= strip.x;
            float cover = fade * (twig ? 1 : smoothstep(0.35, 0.65, matSurface.SampleGrad(uv, dx, dy).y));
            if (cover <= 0) continue;
            float pigment = twig ? 0.8 : luma(matColor.SampleGrad(uv, dx, dy).rgb) / luma(scan.mean);
            float2 vein = matNormal.SampleGrad(uv, dx, dy) * 2 - 1;
            float3 tint = lerp(float3(0.046, 0.032, 0.021), float3(0.168, 0.108, 0.057), own.y * own.y);
            if (own.x > 0.94) tint = float3(0.155, 0.122, 0.082);
            // Dry leaves curl up at their margins and lie tipped over the ones below.
            float2 curl = (at - 0.5) * float2(narrow < 0.5 ? -5 : -3.2, -1.9) * (0.4 + r.y) + (own.xy - 0.5) * 1.1 + float2(vein.x, -vein.y) * 0.8;
            float3 face = normalize(f.face + float3(side * curl.x + along * curl.y, 0));
            Material fallen = plainMaterial(tint * pigment * lerp(0.6, 1, k / float(LAYERS - 1)), face, 0.86);
            fallen.height = 0.6 + 0.07 * k;
            // The cup of a curled leaf sees less of the sky than its raised margin.
            fallen.ao = lerp(1, saturate(0.7 + 1.6 * dot(at - 0.5, at - 0.5)), r.y);
            m = mixMaterial(m, fallen, cover);
        }
    }
}

Material deposit(Material base, Material top, float cover, float unseen = 0) {
    return mixMaterial(base, top, lerp(heightCover(cover, base.height, top.height), cover, unseen));
}

static const float TEMPERATURE_JITTER = 3; // °C of local variation around the climate.
static const float SNOW_RANGE = 11;
static const float WIND_CUT = 0.38; // Relief of a wind-cut crust in metres.
static const float2 SNOW_MEAN = float2(0.5 * WIND_CUT, 0.066); // Mean heights of the crust and of the clods.
static const float SNOW_DEPTH = 0.03;
static const float SNOW_BOUND = 0.75;

float snowSeason() {
    // Drifts keep their depth through a warm afternoon.
    return frost(climateAt(0, g.eye.z).air + min(0, g.warmer));
}

struct SnowState {
    float crust; // Share of old wind-packed crust, coarser than the powder between.
    float2 relief; // How far the wind has cut it, and how far clods cover it.
};

// Places drawn out four times along the wind. Whole quarters keep the wrap of `p`, a place in the world, for bands of up to 512 m.
float3 drawnOut(float3 p) { return float3(-0.25 * p.x, -0.25 * p.x - p.y, 0); }

SnowState snowState(float3 p, float steep, float pixel) {
    float3 q = drawnOut(p);
    float2 broad = grain(q, 512, pixel), patch = grain(q, 128, pixel), fine = grain(q, 32, pixel);
    float2 worked = 0.30 * broad + 0.40 * patch + 0.30 * fine.yx;
    SnowState s;
    s.crust = smoothstep(0.34, 0.66, worked.x);
    // A bank lies out of the wind's scour, and slumps into lumps. Even powder keeps ripples and dimples.
    float shed = smoothstep(0.25, 0.80, steep);
    s.relief = float2(0.40 + 0.60 * s.crust, 0.12 + 0.52 * smoothstep(0.20, 0.92, worked.y)) * lerp(1, float2(0.60, 1.10), shed);
    return s;
}

float snowHeight(float2 q, float2 worked) {
    float2 relief = snowTile.SampleLevel(q / SNOW_TILE, 0).xy;
    return dot(relief, worked * float2(WIND_CUT, 1));
}

// How much it rises over a `step` along either axis, then its height.
float3 snowRise(float2 q, float step, float2 worked) {
    float height = snowHeight(q, worked);
    return float3(float2(snowHeight(q + float2(step, 0), worked), snowHeight(q + float2(0, step), worked)) - height, height);
}

// The slope and height of the relief too fine for the terrain in metres, then its height over the mean.
float4 snowRelief(float2 local, float width, float2 worked) {
    if (width >= 0.7) return 0;
    // Differences over the pixel's own footprint average what it cannot resolve.
    float step = max(1.0 / 128, 0.8 * width);
    worked *= 1 - smoothstep(float2(0.18, 0.05), float2(0.70, 0.50), width);
    float2 q = float2(dot(local, WIND_AXIS), dot(local, WIND_CROSS));
    float3 rise = snowRise(q, step, worked);
    return float4((rise.x * WIND_AXIS + rise.y * WIND_CROSS) / step, rise.z, rise.z - dot(worked, SNOW_MEAN));
}

// How squarely a face lies to each axis plane. Relief laid out from above combs a bank down its fall line, so
// the upright planes take over at a slope of two thirds.
float3 facing(float3 face) {
    face.xy *= 1.5;
    float3 turn = face * face;
    turn *= turn;
    turn *= turn;
    return turn / (turn.x + turn.y + turn.z);
}

// The slope of that relief laid out on the upright planes, `scale` times as large, then its height over the
// mean, both weighted by `turn`.
float4 snowSides(float3 local, float3 turn, float scale, float step, float2 worked) {
    float4 sides = 0;
    float3 mean = float3(0, 0, dot(worked, SNOW_MEAN));
    if (turn.x > 0.03) sides.yzw += turn.x * (snowRise(local.yz / scale, step, worked) - mean);
    if (turn.y > 0.03) sides.xzw += turn.y * (snowRise(local.xz / scale, step, worked) - mean);
    return sides / float4(step, step, step, 1);
}

// The slope of drifts of 2 to 30 m, which the wind cuts as it does the crust. They show from far off, where
// the terrain that a tile resolves is smoother than its snow.
float3 driftSlope(float3 local, float3 turn, float width, float crust) {
    static const float SCALE = 16;
    float seen = smoothstep(0.006, 0.035, width) * smoothstep(5, 2, width);
    if (seen <= 0) return 0;
    // A tile this wide only wraps along the axes of the map, 14 degrees off the wind.
    float2 q = float2(-local.x, local.y) / SCALE;
    // Its finer ridges would draw contour lines over a whole slope.
    float step = max(1.0 / 32, 2.2 * width / SCALE);
    // Blocks of snow never grow this large, and loose powder lies smoother than crust.
    float2 worked = float2(lerp(0.35, 1, crust), 0);
    float3 rise = snowRise(q, step, worked), sides = turn.z < 0.97 ? snowSides(local, turn, SCALE, step, worked).xyz : 0;
    return (float3(-rise.x, rise.y, 0) * (turn.z / step) + sides) * (seen * 2.2);
}

// The trough that deer wear as they follow one another over open snow, in metres below its rim. Its slope
// is all that shows from afar.
float2 trailSlope(float2 p, float width) {
    static const float RANGE = 128;
    if (width > 0.7 || width < 0.008) return 0;
    int2 cell = int2(floor(p / RANGE));
    float3 r = unpackSeed(cellHash(cell & int(LAYOUT_DETAIL_PERIOD / RANGE) - 1));
    if (r.z > 0.6) return 0;
    float2 q = p - (cell + 0.5) * RANGE, dir = unitVector(r.x * 2 * PI), cross = float2(-dir.y, dir.x);
    float ends = smoothstep(60, 48, length(q)) * smoothstep(0.008, 0.025, width);
    if (ends <= 0) return 0;
    float along = dot(q, dir);
    float bend = 40 * (r.y - 0.5) + 9 * sin(along * 0.061 + r.z * 30) + 2.2 * sin(along * 0.23 + r.y * 7);
    float turn = 0.55 * cos(along * 0.061 + r.z * 30) + 0.5 * cos(along * 0.23 + r.y * 7);
    float across = (dot(q, cross) - bend) / sqrt(1 + turn * turn);
    float half = max(0.20, 0.9 * width);
    float u = across / half;
    if (abs(u) > 3) return 0;
    // Each hoof sinks deeper than the ridge between two steps.
    float hoof = 0.65 + 0.35 * cos(along * (2 * PI / 0.75)) * smoothstep(0.2, 0.08, width);
    return ends * hoof * 0.13 / half * (0.20 / half) * u * exp(-u * u) * 2 * normalize(cross - turn * dir);
}

// The print of a fox or hare at a point in metres, below zero in its floor. Each trail winds through a
// clearing among trees.
float pawPrint(float2 p) {
    static const float RANGE = 64, STRIDE = 0.42;
    int2 cell = int2(floor(p / RANGE));
    float3 r = unpackSeed(cellHash(cell & int(LAYOUT_DETAIL_PERIOD / RANGE) - 1));
    float2 q = p - (cell + 0.5) * RANGE, dir = unitVector(r.x * 2 * PI);
    if (dot(q, q) > 30 * 30) return 0;
    float along = dot(q, dir);
    float bend = 14 * (r.y - 0.5) + 2.8 * sin(along * 0.23 + r.z * 9) + 0.7 * sin(along * 0.71 + r.y * 7);
    float across = dot(q, float2(-dir.y, dir.x)) - bend;
    if (abs(across) > 0.2) return 0;
    float pace = floor(along / STRIDE);
    float side = frac(pace * 0.5) < 0.25 ? 0.055 : -0.055;
    float2 off = float2(along - (pace + 0.5) * STRIDE, across - side) / float2(0.055, 0.034);
    float d = dot(off, off);
    return 0.010 * exp(-2.5 * abs(d - 1.7)) - 0.055 * smoothstep(1.3, 0.3, d);
}

float snowLift(Raster r, float3 at) {
    float fade = detailWeight(length(at) * g.pixelAngle, 0.012, SNOW_RANGE);
    if (fade <= 0) return 0;
    Ground land = groundAt(r);
    float slope = 1 - smoothstep(0.42, 0.98, length(land.tilt));
    float share = max(sharesAt(r.lattice, r.layer).snow, snowed(at));
    float cover = smoothstep(0.12, 0.61, share) * slope * smoothstep(0.03, 0.30, land.height - land.level);
    if (cover <= 0) return 0;
    float3 local = localAt(at);
    float lift = SNOW_DEPTH + snowRelief(local.xy, 0, snowState(worldAt(at), length(land.tilt), 0).relief).z;
    if ((g.splashing & LAYOUT_SPLASH_TRACKS) != 0 && dot(at.xy, at.xy) < 6.25) {
        // Hand the depression back to the normal map before the mesh coarsens.
        lift -= (1 - smoothstep(1.6, 2.5, length(at.xy))) * trackMap.SampleLevel(local.xy / WET_SPAN, 0);
    }
    return fade * cover * snowSeason() * lift;
}

// Eighty metres of wind-worked snow photographed from the air, in patches that are each turned another way.
Material windWork(Footprint f, float3 p, float3 local) {
    // Turns by these sides of a right triangle keep the 13 repeats whole within the origin wrap.
    static const float A = 12.0 / 13, B = 5.0 / 13;
    static const float3 TURNS[4][2] = {
        { AXIS_X, AXIS_Y }, { float3(-B, A, 0), float3(-A, -B, 0) },
        { float3(-A, -B, 0), float3(B, -A, 0) }, { float3(B, -A, 0), float3(A, B, 0) },
    };
    float2 t = saturate(0.5 + 7 * (grain(p, 512, f.width) + 0.2 * grain(p, 32, f.width) - 1.2 * GRAIN));
    Material m = (Material)0;
    float sum = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        float weight = ((k & 1) != 0 ? t.x : 1 - t.x) * ((k & 2) != 0 ? t.y : 1 - t.y);
        if (weight <= 0) continue;
        Material part = scanPlane(SNOWFIELD, f, local + float3(31, 17, 0) * k, TURNS[k][0], TURNS[k][1]);
        sum += weight;
        m = sum == weight ? part : mixMaterial(m, part, weight / sum);
    }
    return m;
}

// Clods shade themselves and each other under a low sun. A scan adds the crystals of the crust.
// `wooded` ground lies near trees, whose needles and twigs fall on it.
Material powder(Shading x, Footprint f, GroundUV uv, float3 local, float wooded = 0) {
    Material snow = plainMaterial(SNOW, f.face, 0.65);
    float width = f.width;
    float steep = length(f.face.xy) / max(f.face.z, 0.2);
    float3 p = worldAt(x.at);
    SnowState state = snowState(p, steep, width);
    float2 worked = state.relief;
    float3 turn = facing(f.face);
    // Towards the horizon a pixel covers a long strip, and finer relief would alias into lines across the view.
    float reach = max(width, 0.7 * length(f.dy));
    float4 relief = snowRelief(local.xy, reach, worked);
    relief.w *= turn.z;
    Track track = trackAt(x.at, width);
    relief.xy += track.slope;
    relief.w -= track.deep;
    float seen = 1 - smoothstep(0.012, 0.035, width);
    if (seen > 0 && wooded > 0) {
        float step = max(0.006, width), floor = pawPrint(local.xy);
        relief.xy += seen * (float2(pawPrint(local.xy + float2(step, 0)), pawPrint(local.xy + float2(0, step))) - floor) / step;
        relief.w += seen * floor;
    }
    if (wooded > 0) {
        float strewn = grain(local, 8, width).x - GRAIN.x + 0.5 * wooded;
        float fleck = smoothstep(0.70, 0.78, grain(local, 1, width).x + 0.30 * strewn) * (1 - smoothstep(0.01, 0.04, width));
        snow.albedo = lerp(snow.albedo, float3(0.075, 0.058, 0.036), fleck * wooded);
    }
    // The finest unevenness that a pixel shows covers crust and powder alike, on slopes of any pitch. The wide bands join only where the
    // world wraps, and from orbit an ice sheet is smooth.
    float size = log2(max(width, 1.0 / 512) * 20), octave = ceil(size);
    float3 spot = octave < 5 ? local : p;
    spot = oblique(spot);
    float2 uneven = lerp(noiseVolume.SampleLevel(spot / exp2(octave), 0).xy, noiseVolume.SampleLevel(spot / exp2(octave + 1), 0).xy, 1 + size - octave) - GRAIN;
    // On level ground the wind has nothing to pile it up against, and it lies the smoother the farther one looks.
    float rough = smoothstep(0.03, 0.35, steep);
    uneven *= lerp(0.34, 0.02 + 0.12 * rough, smoothstep(-5, 1, log2(width))) * smoothstep(100, 40, width);
    float3 slope = float3(relief.xy * turn.z, 0) + float3(uneven, 0.7 * (uneven.x - uneven.y)) + lerp(0.35, 1, rough) * driftSlope(local, turn, reach, state.crust);
    if (steep < 0.9) slope.xy += trailSlope(local.xy, width) * smoothstep(0.9, 0.5, steep);
    if (turn.z < 0.97 && reach < 0.7) {
        float2 shown = worked * (1 - smoothstep(float2(0.18, 0.05), float2(0.70, 0.50), reach));
        float4 sides = snowSides(local, turn, 1, max(1.0 / 128, 0.8 * reach), shown);
        slope += sides.xyz;
        relief.w += sides.w;
    }
    snow.normal = normalize(f.face - slope);
    snow.height = saturate(0.5 + 3 * relief.w);
    // Old crust is coarse and dull. It shows in the hollows of fresh snow, even where the sun strikes square on.
    snow.albedo *= 1 - 0.07 * state.crust - 0.10 * smoothstep(0.03, -0.10, relief.w);
    snow.ao = 1 - 0.20 * smoothstep(0.03, -0.10, relief.w) - 0.30 * smoothstep(0, 0.07, track.deep);
    if (any(x.sun != 0) && width < 0.3) {
        float shade = 0;
        float2 toSun = float2(dot(x.sun.xy, WIND_AXIS), dot(x.sun.xy, WIND_CROSS));
        float2 q = float2(dot(local.xy, WIND_AXIS), dot(local.xy, WIND_CROSS));
        // Follow the ray over the slope that the relief stands on.
        float climb = x.sun.z + dot(f.face.xy, x.sun.xy) / max(f.face.z, 0.3);
        [unroll] for (int i = 1; i <= 4; i++) {
            float run = max(0.035 * i * i, i * width);
            shade = max(shade, snowHeight(q + toSun * run, worked) - relief.z - climb * run);
            if (track.deep > 0) shade = max(shade, track.deep - trackAt(x.at + float3(x.sun.xy * 0.5 * run, 0), width).deep - 0.5 * climb * run);
        }
        snow.sunOcclusion = turn.z * smoothstep(0, 0.007 + 0.16 * width, shade) * (1 - smoothstep(0.08, 0.30, width));
    }
    // Beyond, a pixel would only take the mean of the photograph.
    float aerial = smoothstep(0.012, 0.05, width) * smoothstep(5, 1.5, width) * smoothstep(1.1, 0.6, steep);
    if (aerial > 0) {
        Material field = windWork(f, p, local);
        // Up close its darkest patches would pass for dirt.
        snow.albedo *= lerp(1, clamp(luma(field.albedo), lerp(0.90, 0.62, smoothstep(0.06, 0.40, width)), 1.06), lerp(0.8, 0.25, smoothstep(0.06, 0.40, width)) * aerial);
        snow.normal = normalize(snow.normal + lerp(0.8, 1.7, smoothstep(0.06, 0.40, width)) * lerp(0.5, 1, rough) * aerial * (field.normal - f.face * dot(field.normal, f.face)));
    }
    // Laid out from above, the scan would stretch down a steep face.
    float detail = (1 - smoothstep(0.010, 0.045, width)) * (1 - 0.75 * smoothstep(0.45, 0.90, steep));
    if (detail <= 0) return snow;
    float packed = lerp(0.15, 1, worked.x);
    Material scan = horizontal(POWDER, f, uv.point, uv.pattern);
    float hollow = (1 - scan.height) * packed;
    scan.albedo = lerp(1.0, scan.albedo, 0.30 * packed) * (1 - hollow * float3(0.10, 0.07, 0.03));
    scan = finishScan(scan, snow.albedo, snow.normal, 0.45 + 0.75 * packed);
    scan.roughness = lerp(0.71, max(scan.roughness, 0.48), 0.74 * packed);
    scan.albedo = min(scan.albedo, 0.98);
    scan.height = saturate(snow.height + 0.3 * (scan.height - 0.5));
    scan.sunOcclusion = max(snow.sunOcclusion, 0.6 * packed * scan.sunOcclusion);
    scan.ao = snow.ao * lerp(1, scan.ao, 0.45 * packed);
    float sparkle = detailWeight(width, 0.0045, 6);
    if (sparkle > 0) {
        float3 ice = granules(local * 2, width);
        scan.normal = normalize(scan.normal + float3(ice.xy + ice.z * 0.42, 0) * (0.41 * sparkle));
        scan.albedo *= 1 + sparkle * (0.12 * ice.y + 0.20 * ice.z);
    }
    return mixMaterial(snow, scan, detail);
}

float snowEdge(float cover, float stone, float cap) {
    float thickness = cover + (cap - stone) * (2.6 * cover * (1 - cover));
    return smoothstep(0.04, 0.96, thickness);
}

// Fine sediment settles on sheltered flats. Exposed banks retain gravel.
float shingleFraction(float2 local, float steep, float sand) {
    float2 sort = grain(float3(local, 0), 64, 0) - GRAIN;
    float bars = grain(float3(local, 0), 16, 0).x - GRAIN.x;
    return (1 - sand) * smoothstep(-0.17, 0.13, sort.x + 0.45 * sort.y + 0.86 * bars
                                  + min(steep, 0.35) + 0.025);
}

float saturation(float depth, float3 local, float pixel) {
    if (depth > 0 || depth <= -0.24) return depth > 0 ? 1 : 0;
    float2 patch = grain(local, 2, pixel) - GRAIN;
    float pore = grain(local, 0.25, pixel).y - GRAIN.y;
    float rise = clamp(0.10 + 0.42 * patch.x + 0.12 * pore, 0.02, 0.24);
    return smoothstep(-rise, -0.016, depth);
}

float3 sediment(float mid, float knob) {
    return float3(0.15, 0.118, 0.078) * (0.80 + 0.40 * mid + 0.34 * (knob - GRAIN.y));
}

float submerged(float depth) {
    return smoothstep(0, 0.016, depth);
}

void soak(inout Material m, float wet, float under) {
    // Pores darken before the film closes. Submerged grains have no air interface.
    float retention = saturate(0.97 + 0.18 * (0.5 - m.height) - 0.22 * m.roughness);
    m.film = smoothstep(0.09, 0.93, wet) * retention * (1 - under);
    float3 pore = (0.32 + 0.35 * saturate(m.albedo)) * lerp(0.55, 1.23, m.height);
    m.albedo *= lerp(1.0, lerp(pore, 0.26 + 0.28 * m.albedo, under), wet);
    m.roughness = lerp(m.roughness, 0.92, under);
}

// Soak by rain, or by standing water `depth` metres above the surface.
void wetten(inout Material m, float rain, float depth, float3 local, float pixel) {
    soak(m, max(rain, saturation(depth, local, pixel)), submerged(depth));
}

// The rain of a year against what its warmth could draw from the ground, up to 3, as `Patch.kept` in worldgen. Woods close above a half, and below a
// fifth lies desert.
float keptRain(Climate climate, GroundLook look) {
    // Cold leaves the heights far above the woods as bare as drought does.
    return min(14.4 * climate.rain / ((1 - look.winter) * max(climate.temperature, 2)), 3) * smoothstep(-5, -1.5, climate.temperature);
}

// How firm a sward grows, and how much steeper turf and roots let the soil lie, as `Patch.turf` and `Patch.clothed` in worldgen.
float lush(Climate climate) { return smoothstep(0.9, 1.9, climate.rain) * smoothstep(1.5, 16, climate.temperature); }
float firmTurf(Climate climate, GroundLook look) {
    return max(smoothstep(1.1, 2.6, keptRain(climate, look)) * smoothstep(-1, 3, climate.temperature), lush(climate));
}
// How well dwarf shrubs thrive, which close to mats over open ground where winters are hard, as `Patch.heath`.
float heath(Climate climate, GroundLook look) {
    return saturate((keptRain(climate, look) - 0.17) / 0.37) * saturate((2 - climate.coldest) / 6) * saturate((climate.temperature + 4) / 3.5) * saturate((14 - climate.temperature) / 7.5);
}
float clothed(Climate climate, GroundLook look) { return LAYOUT_TURF_HOLD * firmTurf(climate, look) + LAYOUT_ROOT_HOLD * lush(climate) + LAYOUT_HEATH_HOLD * heath(climate, look); }

// How well the lie of the land feeds a sward. Water and dung gather in hollows, at the feet of slopes and on level ground, down to -0.4 they leave the
// spurs and the steeps, and at -1 lies the brink of a high cliff. `broad` holds the slope at large, and `height` how high the place itself is.
float feeding(Ground broad, float height) {
    float fed = 5 * broad.curvature + 0.7 * (0.42 - length(broad.tilt)) - 0.02 * (height - broad.height);
    return clamp(max(fed, 0.65 * fed - 0.14), -1, 1);
}

// How far water gathers on a slope, one gentle enough for peat. The low ground of a windswept coast is wet whatever its shape.
// There a firm sward is rough: it stands in clumps, and tears.
float gathers(Ground land, GroundLook look) {
    return smoothstep(-0.45, 0.05, land.fed + look.swept * smoothstep(90, 45, land.height)) * smoothstep(0.62, 0.42, length(land.fall));
}

// How well a sward is fed, and how far it is a bright lawn. Steepness and cold starve it, and so does the wind of a high coast. Sea birds dung the
// brinks of one and its stacks, however steep, and crop them where they are low and gentle. `drift` is what no cause here accounts for.
float2 fedAt(Ground land, float temp, GroundLook look, float drift) {
    float brink = look.swept * smoothstep(-0.6, -1, land.fed + 0.3 * drift), steep = length(land.fall);
    float fed = max(land.fed, -0.4) + 0.5 * brink - 0.9 * smoothstep(0.4, 0.75, steep) * (1 - brink) - 0.3 * smoothstep(7, 2, temp) + look.swept * (0.75 - 1.5 * smoothstep(30, 170, land.height)) + drift;
    return float2(clamp(fed, -1, 1), brink * smoothstep(130, 60, land.height) * smoothstep(0.65, 0.40, steep));
}

// Seeps, treads and the wash of one onto the next lie in bands along a slope, four times as long as high.
float fedDrift(float3 p, float pixel) {
    float3 level = float3(0.25 * p.xy, p.z);
    return 3.4 * (grain(level, 64, pixel).x - GRAIN.x) + 2.5 * (grain(level, 256, pixel).x - GRAIN.x);
}

// The grass of a place: the tones of its blades, how tall they stand against those of a meadow, and how closely.
struct Sward {
    GrassColours colours;
    float tall, close;
};

void blendSward(inout Sward s, GrassColours colours, float tall, float weight) {
    s.colours.base = lerp(s.colours.base, colours.base, weight);
    s.colours.tip = lerp(s.colours.tip, colours.tip, weight);
    s.tall = lerp(s.tall, tall, weight);
}

Sward swardAt(BiomeBlend b, float temp, float rain, float damp, float2 fed) {
    // Water keeps turf alive where too little rain falls.
    float watered = smoothstep(0.32, 0.83, damp);
    Sward s = { GREEN_GRASS, 1, smoothstep(0.055, 0.31, rain + 0.31 * watered) * smoothstep(-7, -2, temp)
                              * (1 - biomeShare(b, BIOME_ICE)) * (1 - biomeShare(b, BIOME_DESERT) * (0.92 - 0.87 * watered)) };
    blendSward(s, DRY_GRASS, 1, 1 - smoothstep(0.28, 0.78, rain + 0.58 * watered));
    for (uint i = 0; i < 4 && b.biomes.weight[i] > 0; i++) {
        GrassLook look = looks[b.biomes.id[i]].grass;
        blendSward(s, look.colours, look.height, b.biomes.weight[i] * look.weight * (1 - looks[b.biomes.id[i]].soil.oasisWeight * watered));
    }
    blendSward(s, COLD_GRASS, 0.5, 1 - smoothstep(-3.5, 2.0, temp));
    float cured = b.cured.share - b.cured.parched * watered;
    blendSward(s, curedGrass(b.cured), s.tall, cured);
    // Well fed it is of a purer green, starved dark and brown, and a lawn bright and yellow.
    float3 tone = lerp(fed.x > 0 ? lerp(1, float3(0.70, 1.00, 0.64), fed.x) : lerp(1, float3(0.96, 0.68, 0.95), -fed.x), float3(1.38, 1.45, 0.50), fed.y);
    tone = lerp(tone, 1, cured);
    s.colours.base *= tone;
    s.colours.tip *= tone;
    return s;
}

// Metres across a pixel up to which its folds show.
static const float FOLDS_SEEN = 11;

// Water that runs down the `fall` of a turfed slope folds it. Where it gathers and no trees hold the slope, the mat tears:
// runnels of their own length and bend, a few paces long, a stride wide, knee deep and narrow at both ends.
struct Runnel {
    float2 tilt; // What fold and runnel add to that of the slope.
    float cut; // How far one has cut through the turf, most in its middle.
    float deep; // Metres.
    float wet; // From -1 on the rib of a fold to 1 in its bed.
};

// `loose` is how far the mat gives way.
Runnel runnelAt(float2 p, float2 fall, float loose, float2 mid, float2 knob, float2 chips, float pixel) {
    Runnel r = {};
    float steep = length(fall), sloping = smoothstep(0.12, 0.34, steep) * smoothstep(0.85, 0.45, steep);
    if (sloping <= 0) return r;
    float2 down = fall / steep, side = float2(-down.y, down.x);
    [loop] for (int k = 0; k < 3; k++) {
        float size = 64 >> k, shown = sloping * smoothstep(0.35, 0.12, 2 * pixel / size);
        if (shown <= 0) break;
        float2 wave = furrows(p + 8 * (knob - GRAIN), side, size);
        r.tilt += side * (0.07 * shown * wave.y);
        r.wet -= (0.45 - 0.1 * k) * shown * wave.x;
    }
    r.wet = clamp(r.wet, -1, 1);
    loose *= smoothstep(0.12, 0.25, steep) * smoothstep(-0.25, 0.15, 2 * (mid.x - GRAIN.x) + (knob.y - GRAIN.y));
    p += 3.5 * (chips - GRAIN);
    [loop] for (int k = 0; k < 18 && loose > 0; k++) {
        float size = k < 9 ? 16 : 8;
        float2 q = p / size;
        int2 cell = int2(floor(q)) + int2(k % 3, k / 3 % 3) - 1;
        uint bits = cellHash(cell, uint(log2(CLOUD_PERIOD / size) + 0.5));
        float3 own = unpackSeed(bits);
        if (own.z > 0.35 * loose) continue;
        float3 more = unpackSeed(hash(bits));
        float2 off = q - cell - own.xy;
        float run = dot(off, down) / (0.14 + 0.36 * more.x * more.x), across = dot(off, side) + 1.8 * (more.y - 0.5) * dot(off, down) * dot(off, down);
        float half = (0.25 + 0.7 * more.z) * (1 - run * run) * (0.2 + 1.7 * chips.y);
        if (half <= 0.05) continue;
        across *= size / half;
        float inside = saturate(1 - across * across / pow(1 + 0.5 * pixel / half, 2)) * min(1, 1.6 * half / pixel);
        r.tilt += side * (1.1 * min(1, 3 * inside) * clamp(across, -1, 1));
        r.cut = max(r.cut, inside);
        r.deep = max(r.deep, 0.55 * half * inside);
    }
    return r;
}

// Metres from the eye to where runnels are cut into the mesh, whose cells must be this fine.
static const float RUNNEL_REACH = 60;
static const int RUNNEL_LEVEL = LAYOUT_MAX_LEVEL - 1;

// The runnel at a place of the terrain near the eye, whose rasters of `FOREST_LEVEL` and `RANGE_LEVEL` are `r` and `broad`.
Runnel runnelBy(float3 at, Raster r, Raster broad) {
    Runnel none = {};
    float3 p = worldAt(at);
    float near = smoothstep(RUNNEL_REACH, 0.7 * RUNNEL_REACH, length(at));
    if (near <= 0) return none;
    GroundLook look = groundLook(biomeAt(at, grain(p, 2048, 0)));
    Ground land = groundAt(broad);
    land.fed = feeding(land, p.z);
    land.height = p.z;
    land.fall = groundAt(r).tilt;
    float loose = look.swept * gathers(land, look) * firmTurf(climateAt(at.xy, p.z), look);
    if (loose <= 0) return none;
    Runnel runnel = runnelAt(p.xy, land.fall, loose, grain(p, 128, 0), grain(p, 32, 0), grain(localAt(at), 8, 0), 0);
    runnel.deep *= near;
    return runnel;
}

// The steepest that soil lies, as `Patch.hold` in worldgen.
float soilHold(Climate climate, GroundLook look, float sand) { return 0.55 + clothed(climate, look) + 0.35 * sand; }

float rockMoisture(Climate climate, GroundLook look, float damp) {
    float water = keptRain(climate, look) * (0.66 + damp) + 0.91 * smoothstep(0.46, 0.94, damp);
    return smoothstep(0.28, 0.98, water) * smoothstep(-2, 5, climate.temperature);
}

// The water that plants find at a place, as `moisture` in worldgen, by the `kept` rain and the `damp` of its texel.
float moistureOf(float kept, float desert, float damp) {
    float rain = max(kept, LAYOUT_DAMP_DESERT * desert), least = LAYOUT_DAMP_LEAST * rain;
    return min(kept, least) + (LAYOUT_DAMP_MOST * rain + LAYOUT_DAMP_OVER - least) * damp;
}

// How much of the ground the shrubs of dry land cover, as `palette.understory` in worldgen plants them, for so much of the `kept` rain.
float brushOf(float2 rel, BiomeBlend b, Climate climate, float kept, float damp, float steep, float sand) {
    float share = biomeShare(b, BIOME_DESERT) + biomeShare(b, BIOME_STEPPE) + 0.6 * biomeShare(b, BIOME_MAQUIS) + 0.5 * biomeShare(b, BIOME_SAVANNA);
    float water = moistureOf(kept, biomeShare(b, BIOME_DESERT), damp);
    share *= saturate((water * (1 + 0.5 * saturate((6 - climate.coldest) / 9)) - 0.03) / 0.11) * saturate((climate.rain - 0.03) / 0.06) * saturate((1.1 - water) / 0.6);
    share *= saturate((climate.temperature - 1) / 4) * smoothstep(1.04, 0.47, steep) * (1 - 0.8 * smoothstep(0.5, 1, sand));
    if (share <= 0) return 0;
    float winter = snowMap.SampleLevel(g.rootUv + sheetOf(rel) / ROOT, 0).y;
    return 0.16 * share * (0.3 + 0.7 * saturate((winter * winter * LAYOUT_WETTEST / max(climate.rain, 0.01) - 0.3) / 0.8));
}

// Where dwarf shrubs close to mats some 10 to 40 m wide, which run together here and lie far apart there, about from 0 to 1. As `matting` in worldgen.
float matting(float2 p) {
    static const float2 OCTAVES[3] = { float2(7, 0.42), float2(10, 0.48), float2(12, 0.30) }; // Cells to a wrap, by powers of two, and shares.
    float sum = -0.10;
    [unroll] for (int k = 0; k < 3; k++) {
        float2 q = p * exp2(OCTAVES[k].x - 15), t = frac(q);
        int2 cell = int2(floor(q));
        t *= t * (3 - 2 * t);
        float4 corner;
        [unroll] for (int j = 0; j < 4; j++) corner[j] = unit16(cellHash(cell + int2(j & 1, j >> 1), uint(OCTAVES[k].x)));
        sum += OCTAVES[k].y * lerp(lerp(corner.x, corner.y, t.x), lerp(corner.z, corner.w, t.x), t.y);
    }
    return sum;
}

// How well the scrub of dry summers thrives, which closes to such mats too, as `Patch.garrigue`.
float garrigue(BiomeBlend b, Climate climate, GroundLook look) { return 0.75 * biomeShare(b, BIOME_MAQUIS) * saturate((keptRain(climate, look) - 0.2) / 0.3); }

// How much of open ground those cover where they thrive so well, as `palette.understory` in worldgen plants them.
float matsOf(float2 p, float thrives, float steep, float ragged, float pixel) {
    float share = thrives * saturate((1.04 - steep) / 0.57), whole = 0.5 * share * share, unseen = smoothstep(2, 12, pixel), soft = 0.06 + 0.04 * min(pixel, 2);
    if (share <= 0 || unseen >= 1) return whole;
    return lerp(smoothstep(-soft, soft, matting(p) + ragged - lerp(0.85, 0.5, share)), whole, unseen);
}

// The plates that a crust of salt breaks into as it dries, two metres across: the slope of the ridges between them, and how near one is.
float3 plates(float2 local, float pixel) {
    const uint BITS = uint(log2(LAYOUT_DETAIL_PERIOD / 2) + 0.5);
    float shown = smoothstep(0.5, 0.12, pixel);
    if (shown <= 0) return 0;
    float2 q = 0.5 * local, first = 9, second = 9;
    int2 cell = int2(floor(q));
    [unroll] for (int k = 0; k < 9; k++) {
        int2 c = cell + int2(k % 3, k / 3) - 1;
        float2 way = c + unpackSeed(cellHash(c, BITS)).xy - q;
        if (dot(way, way) < dot(first, first)) {
            second = first;
            first = way;
        } else if (dot(way, way) < dot(second, second)) second = way;
    }
    float2 across = normalize(second - first);
    float near = exp(-pow(2 * dot(0.5 * (first + second), across) / 0.09, 2));
    return shown * near * float3(0.7 * across, 1);
}

// Slope along the wind of ripples `length` metres apart, from the hand's breadth to a few paces.
float ripples(float2 local, float length, float bends, float pixel) {
    static const float TURN = 2 * PI / LAYOUT_DETAIL_PERIOD;
    float shown = saturate(1.4 - 5 * pixel / length);
    return shown > 0 ? shown * cos(dot(local, round(WIND_AXIS * (LAYOUT_DETAIL_PERIOD / length))) * TURN + bends) : 0;
}

struct Tussocks {
    float2 slope;
    float cover, tone, rise; // How far it stands up, against the tallest.
};

// Mounds of grass scattered one to a cell, of which there are `1 << bits` to a wrap of `p`. A `share` of the
// cells hold one, and `fray` breaks their outlines. They fade to their mean before they fall below a pixel.
Tussocks tussocks(float2 p, uint bits, float share, float2 fray, float pixel) {
    float size = LAYOUT_DETAIL_PERIOD / (1u << bits);
    Tussocks s = { 0, 0.42 * saturate(share), 0.5, 0.2 };
    float fade = 1 - smoothstep(0.28, 0.85, pixel / size);
    if (fade <= 0) return s;
    float2 q = p / size - 0.5 + fray;
    int2 cell = int2(floor(q));
    float best = 0;
    float2 lean = 0;
    float tone = 0.5;
    [unroll] for (int k = 0; k < 4; k++) {
        int2 c = int2(k & 1, k >> 1);
        uint seed = cellHash(cell + c, bits);
        float3 r = unpackSeed(seed);
        if (r.z > share) continue;
        float2 axis = r.xy - 0.498;
        float2 d = q - cell - c - 0.66 * axis;
        // Longer one way than the other.
        d += axis * (0.45 * dot(d, axis) / dot(axis, axis));
        float radius = 0.30 + 0.38 * unit8(hash(seed));
        float dome = 1 - dot(d, d) / (radius * radius);
        if (dome <= best) continue;
        best = dome;
        lean = d / radius;
        tone = r.y;
    }
    s.cover = lerp(s.cover, smoothstep(0, 0.7, best), fade);
    s.slope = lean * (2.4 * fade * best);
    s.tone = lerp(0.5, tone, fade);
    s.rise = lerp(0.2, best * (0.5 + 0.5 * tone), fade);
    return s;
}

// Those tussocks as they stand in front of one another in a low view.
Tussocks standingTussocks(float2 p, uint bits, float tall, float share, float2 fray, float pixel, float3 view, float2 tilt) {
    const int STEPS = 4;
    float climb = view.z - dot(view.xy, tilt);
    if (climb > 0.7 || pixel * (1u << bits) > 0.85 * LAYOUT_DETAIL_PERIOD) return tussocks(p, bits, share, fray, pixel);
    float2 lean = view.xy * (tall / max(climb, 0.09));
    Tussocks s;
    // Steps at one height everywhere would rule lines across a slope.
    float start = interleavedNoise(p / pixel);
    [loop] for (int i = STEPS; i >= 0; i--) {
        float up = max(i - start, 0) / STEPS;
        s = tussocks(p + lean * up, bits, share, fray, pixel);
        if (s.rise >= up) break;
    }
    return s;
}

// Narrow treads that a herd wears along the contours of a slope, each in short runs of its own.
float terracettes(Ground land, float2 p, float2 broken, float pixel) {
    float slope = length(land.tilt);
    float steep = smoothstep(0.38, 0.52, slope) * smoothstep(0.95, 0.75, slope);
    if (steep <= 0) return 0;
    const float RISE = 0.9;
    float h = (land.height + 1.5 * broken.x) / RISE, tread = floor(h);
    float off = abs(h - tread - 0.5) * RISE / slope;
    float runs = smoothstep(0.10, 0.24, broken.y + 1.3 * (grain(float3(p, 37 * tread), 128, pixel).y - GRAIN.y));
    return steep * runs * (1 - smoothstep(0.18, 0.34 + pixel, off)) * min(1, 0.4 / pixel);
}

// How well the lie of the land drains it: a hollow is negative, and a knoll, or a slope that faces away from the `shade`, positive.
float drained(Ground land, float2 shade) {
    return clamp(-14 * land.curvature - 0.5 * dot(land.tilt, shade), -1, 1);
}

// What a pixel of the ground can hold besides loose sand. Its shader leaves out the rest: water within reach, snow, rock, and
// soil with all that grows on it. With snow alone nothing else shows.
static const uint WATERY = 1, SNOWY = 2, ROCKY = 4, EARTHY = 8, ANYTHING = 15;
static const uint LAID = 16; // Ground out of reach of waves whose material is known.
static const uint ICY = 32; // Bare ice, which only the lists that can meet it pay for.
static const uint FROZEN = ANYTHING | ICY; // Where water may bear ice too.

// Where thin snow goes last, near 0, and where first, near 1. It lies in hollows, in the lee and on the side away from the sun, and in streaks along the
// wind. What of that a pixel cannot tell makes its edge as `soft`.
float snowSpread(float3 at, Ground land, GroundGrain n, float2 shade, float pixel, out float soft) {
    static const float3 PERIOD = float3(64, 4096, 32768), WEIGHT = float3(0.50, 0.45, 0.25);
    float spread = 0.5 - 1.6 * clamp(land.curvature, -0.12, 0.12) - 0.30 * (land.fed - 0.25) - 0.45 * dot(land.tilt, shade) - 0.25 * dot(land.tilt, WIND_AXIS)
                 + dot(0.60 * (n.broad - GRAIN) + 0.35 * (n.wide - GRAIN), float2(1, 0.6));
    float3 p = worldAt(at);
    // The widest band would not join where the world wraps, but on the sheet.
    float3 way[3] = { drawnOut(p), oblique(p), oblique(float3(g.rootUv * ROOT + sheetOf(at.xy), 0)) };
    soft = 0.22 - 0.12 * bandFade(512, pixel);
    [unroll] for (int k = 0; k < 3; k++) {
        float seen = bandFade(PERIOD[k], pixel);
        if (seen > 0) spread += seen * WEIGHT[k] * dot(noiseVolume.SampleLevel(way[k] / PERIOD[k], 0).xy - GRAIN, float2(1, 0.6));
        soft += 0.12 * (1 - seen);
    }
    return saturate(spread);
}

// How steep a slope of soil a place can hold, and what tells that.
struct Hold {
    Climate climate;
    GroundLook look;
    float bound, firm, raw; // How far roots bind it and turf does, and how much of it is what ice has only just left.
    float ragged, washed, bare; // How far waves have washed its rock and bared it, with a ragged edge.
    float soil, grade; // The steepest at which soil lies, without those waves and with them.
};

Hold holdAt(float3 at, Shares s, Ground land, BiomeBlend b, float mid, float knob, float pixel, float forest, bool rocky) {
    Hold h;
    h.climate = climateAt(at.xy, land.height, true);
    h.look = groundLook(b);
    h.bound = rootedSoil(forest);
    h.firm = firmTurf(h.climate, h.look);
    h.soil = soilHold(h.climate, h.look, s.sand) + 0.42 * h.bound;
    // Its mat hangs over the brink of a wall, which only the lie of the land at large tells of.
    h.soil += 1.3 * h.firm * saturate((length(land.fall) - length(land.tilt) - 1) / 1.5) * saturate(-4 * land.curvature);
    // Bare till and gravel lie steeper than soil.
    h.raw = smoothstep(0.80, 0.95, s.earth / max(1 - s.snow - s.rock, 0.05));
    h.soil += 0.3 * h.raw;
    // Waves keep soil off the rock of a salt shore.
    h.ragged = rocky ? mid - GRAIN.x + 0.7 * (knob - GRAIN.y) + 0.8 * speckle(worldAt(at) * float3(0.25, 0.25, 1), pixel).y : 0;
    h.washed = rocky ? max(washedAt(s.salt, land.height - land.level, h.ragged), s.hollow) : 0;
    h.bare = h.washed * saturate(4 * s.rock + 4 * h.ragged * min(8 * s.rock, 1));
    h.grade = lerp(h.soil, 0.12, h.bare);
    return h;
}

// How dry the lie of a rock keeps it. Those that lean from the sun stay wet.
float driesAt(float3 at, Shares s, Ground land) { return -sunless(normalize(float3(land.fall, 1)), at.xy) * (1 + min(s.hollow, 0)); }

// Hews what rock a place shows. Layered rock steeper than soil can lie climbs in steps. What is drawn there may not hold the steps yet, and scans lie
// along that. The eye meets the rock where its ray runs into them.
Hewn hewnAt(Shading x, Shares s, Ground land, BiomeBlend b, float forest) {
    Hewn h = UNHEWN;
    float steep = length(land.tilt);
    h.stair.grade = steep;
    if (!inBeds(b.rock)) return h;
    float3 p = worldAt(x.at);
    RockGrain n = rockGrain(p, localAt(x.at), x.pixel);
    Hold hold = holdAt(x.at, s, land, b, n.warp.x, grain(p, 32, x.pixel).y, x.pixel, forest, true);
    bool climbs = steep > hold.grade - LAYOUT_EARLY;
    if (!climbs && s.rock <= 0) return h;
    if (climbs) h.stair = climbed(land.tilt, amongJoints(p, localAt(x.at), true), x.view, hold.grade, x.pixel);
    float3 drawn = normalize(float3(land.tilt, 1)), face = normalize(float3(land.tilt * (h.stair.grade / max(steep, 1e-4)), 1));
    Footprint f = pixelFootprint(drawn, x);
    x.at -= h.stair.into * x.view;
    h.built = walled(x, face, drawn, f, n.chips, b.rock.columns, driesAt(x.at, s, land), h.stair);
    return h;
}

// The tone of a sward as far as it is `alive`. Cured grass is of one hue all through.
float3 greened(float3 tone, float alive) { return lerp(luma(tone), tone, alive); }

// The terrain's surface under `depth` metres of water, beside a wet `bank` and below a `forest`.
Material groundMaterial<let layers : uint>(Shading x, Shares s, Ground land, IceLie ice, Hewn hewn, float2 wide, BiomeBlend b,
                        float depth, float bank, float forest, out float snow) {
    const bool watery = (layers & WATERY) != 0, snowy = (layers & SNOWY) != 0, rocky = (layers & ROCKY) != 0, earthy = (layers & EARTHY) != 0;
    const bool buried = (layers & ANYTHING) == SNOWY;
    float3 at = x.at;
    float pixel = x.pixel;
    float2 shady = shadeward(at.xy);
    float3 p = worldAt(at), local = localAt(at);
    RockGrain stoneGrain = rockGrain(p, local, pixel);
    GroundGrain n = {
        wide, grain(p, 512, pixel), stoneGrain.warp, grain(p, 32, pixel),
        stoneGrain.chips, grain(local, 2, pixel)
    };
    float steep = length(land.tilt);
    Hold holds = holdAt(at, s, land, b, n.mid.x, n.knob.y, pixel, forest, rocky);
    Climate climate = onSlope(holds.climate, land.tilt, at.xy);
    GroundLook look = holds.look;
    float bound = holds.bound, firm = holds.firm, raw = holds.raw, washed = holds.washed, bare = holds.bare, hold = holds.grade;
    // Where a slope is steeper than soil can lie at large, what breaks off its steps buries all of it but a few ledges. Along a high brink the wind has
    // stripped even gentler ones.
    bool beds = rocky && inBeds(b.rock);
    if (beds) b.rock = inStrata(b.rock, land.height + 24 * (n.broad.x - GRAIN.x) + 160 * (grain(p, 8192, 0).x - GRAIN.x), smoothstep(1.2, 2.5, length(land.fall)), pixel);
    float stony = bare;
    if (beds) {
        float stripped = firm * look.swept * smoothstep(-0.45, -0.75, land.fed) * smoothstep(150, 230, land.height - land.level);
        float loose = length(land.fall) + 0.6 * holds.ragged - holds.soil + 0.5 * stripped;
        stony = max(bare, (1 - bound) * smoothstep(0.05, 0.25, loose) * smoothstep(0.45, 0.65, steep + 0.3 * stripped));
    }
    float3 drawn = normalize(float3(land.tilt, 1));
    Shading met = x;
    if (beds) {
        met.at -= hewn.stair.into * x.view;
        land.tilt *= hewn.stair.grade / max(steep, 1e-4);
        steep = hewn.stair.grade;
    }
    float damp = max(saturate(1 + depth / 0.3), bank);
    float water = saturate(s.damp + 0.45 * (n.broad.x - GRAIN.x) + 0.48 * (n.knob.y - GRAIN.y) + 0.41 * (n.mid.x - GRAIN.x));
    float jitter = TEMPERATURE_JITTER * (wide.x - GRAIN.x), temp = climate.temperature + jitter;
    float cold = perennialSnow(climate.chill + jitter);
    float dry = saturate(0.15 + 1.6 * (wide.y - GRAIN.y) + 1.1 * (n.mid.y - GRAIN.y) - 0.4 * b.soil
                       + 0.48 * steep + 0.25 * drained(land, shady) + 1.53 * (0.44 - water) - 0.5 * damp);
    // Convert absolute shares to coverage in reverse draw order.
    float remaining = 1 - s.snow;
    float rockShare = layerShare(s.rock, remaining);
    float earthShare = layerShare(s.earth, remaining);
    float sandShare = layerShare(s.sand, remaining);
    // Only waves bare a bed where soil would hold.
    if (beds) rockShare *= washed;
    float edge = 0.32 * n.broad.y + 0.28 * n.mid.x + 0.22 * n.knob.y + 0.18 * n.fine.y;
    float fringe = dot(n.fine - GRAIN, float2(0.47, 0.28)) + 0.32 * (n.tiny.x - GRAIN.x);
    // Sand that covers most of the ground drifts over the rest.
    float sand = patchCover(saturate(1.5 * sandShare), saturate(edge + fringe + 0.8 * b.soil), 0.055 + 0.09 * saturate(pixel), smoothstep(100, 1000, pixel));
    float slope = steep - 0.55 + look.rockBias;
    float exposed = 0.75 * clamp(slope, -0.5, 0.7) - 3.6 * clamp(land.curvature, -0.18, 0.18)
                  + 0.65 * (n.knob.x - GRAIN.x) + 0.85 * (n.fine.y - GRAIN.y) + 0.65 * (n.tiny.y - GRAIN.y);
    float rock = patchCover(saturate(rockShare * (1 - 0.92 * bound)), saturate(edge - exposed + 0.48 * fringe), 0.05 + 0.16 * saturate(pixel));
    // A fine cliff can be steeper than the broad ground-cover raster.
    // Loose sand rests as steeply as any slope of it can stand.
    rock = max(rock, beds ? flecked(max(bared(steep, hold), 0.85 * stony), p, pixel) : steepRock(steep - 0.35 * sandShare - clothed(climate, look) + 0.18 * (n.mid.x - GRAIN.x), bound));
    // Rock breaks through loose sand only as a cliff, in one piece with a crisp edge, and through a dune nowhere.
    float lap = 0.08 + 0.10 * saturate(pixel);
    rock = lerp(rock, smoothstep(0.5 - lap, 0.5 + lap, steepRock(steep - 1.6 + 0.35 * (n.knob.x - GRAIN.x) + 0.05 * fringe, 0)) * smoothstep(0.75, 0.55, sandShare), smoothstep(0.25, 0.6, sandShare));
    rock *= 1 - 0.9 * look.silt * (1 - s.salt) * smoothstep(-3.2, -1.2, depth) * smoothstep(1.35, 0.9, steep);
    if (!rocky) rock = 0;
    if (!earthy) sand = 1;
    Precipitation fall = precipitation(at.xy, climate);
    float over = snowy ? snowDepth(s.snow, land, n, pixel) : -1;
    if (rocky && over < ROCK_RELIEF && s.snow > 0) rock = max(rock, smoothstep(0.32, 0.65, steep));
    float glacier = (layers & ICY) != 0 && depth < 0.05 ? ice.share : 0;
    snow = buried ? 1 : !snowy || rock > 0 && over < ROCK_RELIEF ? 0 : snowCover(over, pixel);
    float3 face = normalize(float3(land.tilt, 1));
    Footprint f = pixelFootprint(drawn, x);
    float silt = smoothstep(0.16, SILT_DEPTH, depth);
    float detail = (1 - smoothstep(0.12, 0.40, pixel)) * (1 - silt);
    f.parallax *= (1 - silt) * (1 - groundRaised(length(at)) * reliefShare(steep, -depth));
    f.selfShadow *= 1 - silt;
    GroundUV uv = groundUV(local, n.knob, n.fine);
    // Tufts and clods a few pixels wide.
    uint bits = uint(clamp(log2(LAYOUT_DETAIL_PERIOD / (2.2 * pixel)) + 1.2 * (n.fine.x - GRAIN.x), 7, 14));
    float size = LAYOUT_DETAIL_PERIOD / (1u << bits), tall = min(0.16 + 0.22 * size, 0.4);
    float2 fray = (0.4 * (n.tiny - GRAIN) + 0.6 * (n.fine - GRAIN)) / max(size, 0.12);
    // Beyond the drawn blades, scans of whole fields stand for the plants.
    float far = smoothstep(0.02, 0.06, pixel), lip = 0;
    float region = 8 + 9 * (n.broad.x - GRAIN.x) + 5 * (n.mid.y - GRAIN.y);
    Tussocks low = {};
    Sod sod = { 1, 0, 0, 1 };
    float moist = rockMoisture(climate, look, water), rooted = moist * (1 - look.mossLoss) * (1 - cold), rough = firm * gathers(land, look);
    if (earthy && snow < 1 && glacier < 1 && (rock < 1 || face.z > 0.6)) {
        if (far < 1) low = standingTussocks(local.xy, bits, tall, 0.80, fray, pixel, x.view, land.tilt);
        if (far > 0) {
            low.slope *= 1 - far;
            low.cover = lerp(low.cover, 0.8, far);
            low.tone = lerp(low.tone, 0.5, far);
            low.rise = lerp(low.rise, 0.45, far);
            // Outcrops stud the turf where rock lies near or the land climbs, and grit shows through at the lips of ledges.
            float shallow = smoothstep(0.35, -0.10, soilDepth(face.z, n.mid - GRAIN, 0, 0, 0) + 6 * land.curvature + 0.45) * smoothstep(0, 0.4, rock);
            // A firm sward closes over them, on any slope that it holds.
            float studded = smoothstep(0.16, 0.28, max(steep, length(land.fall)) + 0.4 * rock + 0.8 * (n.mid.x - GRAIN.x) + 0.6 * (n.broad.x - GRAIN.x) - 0.7 * firm);
            if (studded < 1) {
                sod = sodAt(PASTURE, f, local.xy, region, max(firm, 1 - rooted));
                // Seen from high up, the photograph has lost half the contrast of its plants. Those of a close sward differ in their light alone, as finely from afar.
                sod.tone = lerp(max(pow(sod.tone, 1.5), 0.6), pow(luma(sod.tone), lerp(1.5, 3.4, smoothstep(0.1, 0.6, pixel)) * lerp(0.75, 1.6, rough)), firm);
                sod.slope *= 1.4 - firm;
            }
            if (studded > 0) sod = mixSod(sod, sodAt(ROCKY_TURF, f, local.xy, region), studded);
            // Those two show nothing smaller than a decimetre. Thin turf goes on below that.
            float close = smoothstep(0.16, 0.06, pixel);
            if (max(shallow, close) > 0) {
                Sod thin = sodAt(THIN_TURF, f, local.xy, 3 * region);
                sod.tone *= lerp(1, thin.tone, 0.6 * close);
                sod.slope += 0.7 * close * thin.slope;
                thin.tone = pow(thin.tone, 1.6);
                thin.slope *= 1.4;
                sod = mixSod(sod, thin, shallow);
            }
            // Where no herd climbs, turf grows in rank clumps over its own shade and dead straw.
            float rank = max(shallow, smoothstep(0.28, 0.6, steep) * (1 - look.swept));
            if (rank > 0) {
                Tussocks clumps = tussocks(local.xy, 10, 0.8, fray, pixel);
                sod.tone *= lerp(1, lerp(0.80, 0.90 + 1.0 * clumps.rise + 0.36 * clumps.tone, clumps.cover), rank);
                sod.slope += (0.45 * rank) * clumps.slope;
            }
            Sod none = { 1, 0, 0, 1 };
            sod = mixSod(none, sod, far);
            // Upright blades catch a low sun that the ground under them turns away from.
            float2 sun = x.toSun.xy;
            if (x.toSun.z > 0) sod.slope += sun * (max(0, -0.5 * x.toSun.z - dot(sod.slope, sun)) / max(dot(sun, sun), 1e-4));
        }
        // One kind of ground breaks up into the next tuft by tuft, however far off.
        float2 scatter = rooted * float2(0.45 * (luma(sod.tone) - 1), 0.30 * (sod.slope.x + sod.slope.y) + 0.16 * sod.bare) + 0.22 * low.cover * (low.tone - 0.5);
        n.fine += scatter;
        fringe += dot(scatter, float2(0.47, 0.28));
        edge += 0.18 * scatter.y;
        // The meadow runs out over level rock as far as soil lies on it.
        if (rock > 0 && rooted > 0) {
            float laid = soilDepth(face.z, n.mid - GRAIN, n.fine - GRAIN, n.tiny - GRAIN, 0) + clamp(6 * land.curvature, -0.1, 0.3) + rooted * (0.35 * (luma(sod.tone) - 1) - 0.7 * sod.bare);
            laid -= 0.4 * (1 - rooted) + 2 * stony;
            rock *= 1 - smoothstep(-0.48, -0.26, laid);
            // The mat hangs over the rock at its edge, too narrowly to outline it from afar.
            lip = smoothstep(-0.95, -0.42, laid) * saturate(1 - 2 * sod.bare) * smoothstep(0.25, 0.06, pixel);
        }
    }
    // Where no month is cool and much rain falls all but the iron is washed out of the soil. Warm seas throw up sand of coral and shell.
    float red = smoothstep(15, 21, climate.coldest) * smoothstep(0.7, 1.5, climate.rain) * (1 - s.salt), shell = saturate(4 * s.salt) * smoothstep(14, 20, climate.coldest);
    Material m = (Material)0;
    float3 green = b.pal.turfTint;
    if (firm > 0 && !buried) {
        GrassColours blades = swardAt(b, climate.temperature, keptRain(climate, look), s.damp, fedAt(land, climate.temperature, look, fedDrift(p, pixel * clamp(steep, 0.25, 1)))).colours;
        green = 0.5 * (blades.base + blades.tip);
    }
    if (!buried && rock < 1 && snow < 1 && glacier < 1) {
        float earth = smoothstep(0.31, 0.88, earthShare + (edge - 0.5 + fringe) * 0.74);
        // Turf and rushes hold a sheltered shore down to the water. Waves, hooves and roots lay it bare in places.
        float worn = smoothstep(-0.12, 0.08, 0.8 * (n.broad.x - GRAIN.x) + 1.1 * (n.mid.y - GRAIN.y) + 0.6 * (n.knob.y - GRAIN.y));
        float margin = depth + 0.31 * (n.knob.x - GRAIN.x) + 0.22 * fringe - 0.36 * (1 - worn) * (1 - s.salt);
        float bed = max(bank, smoothstep(-0.26, -0.045, margin));
        // Flat ground at the water's level is a marsh of trodden mud, rushes and rank tussocks.
        float marsh = smoothstep(-1.1, -0.25, depth + 0.5 * (n.knob.x - GRAIN.x)) * smoothstep(0.7, 0.3, steep) * (1 - s.salt) * smoothstep(-1, 4, temp);
        float trodden = 1.2 * (n.knob.y - GRAIN.y) + 1.1 * (n.fine.x - GRAIN.x) + 0.5 * (n.mid.x - GRAIN.x);
        bed = max(bed, 0.9 * marsh * smoothstep(0.04, 0.20, trodden));
        // Where too little rain falls for a sward the ground is paved with stones. Some soils keep half as much again of it as others.
        float unseen = smoothstep(2, 64, pixel);
        float paved = patchCover(smoothstep(0.36, 0.14, keptRain(climate, look) * exp2(1.2 * b.soil - 0.7 * drained(land, shady))) * smoothstep(0.93, 0.33, water),
                                 saturate(edge + fringe + 0.55 * (wide.y - GRAIN.y) + 0.5 * (luma(sod.tone) - 1)), 0.30, unseen) * (1 - sand);
        float gravel = max(earth, paved);
        if (bed > 0) {
            float shingle = shingleFraction(local.xy, steep, sand) * (1 - 0.8 * shell);
            gravel = max(gravel, bed * lerp(0.24 * (1 - s.salt), 1.0, shingle));
            sand = max(sand, bed * s.salt);
        }
        if (earthy && gravel + sand < 1) {
            // From the air the sward is smooth, and only its broad patches show.
            GroundGrain whole = n;
            n.fine = lerp(n.fine, GRAIN, 0.85 * far);
            n.tiny = lerp(n.tiny, GRAIN, 0.85 * far);
            n.knob = lerp(n.knob, GRAIN, 0.6 * far);
            // Photographs of thin turf lay out what is bare, dry or lush.
            float patchy = rooted * (1 - firm);
            if (patchy > 0) {
                float2 near = patches(sodAt(patchwork(40), f, local.xy, region + 0.5)), wide = patches(sodAt(patchwork(7), f, local.xy, region));
                n.broad = lerp(n.broad, GRAIN + wide.yx, patchy);
                n.mid = lerp(n.mid, GRAIN + 0.7 * wide + 0.3 * near, patchy);
                n.knob = lerp(n.knob, GRAIN + near, patchy);
            }
            float floor = forest * (1 + 0.75 * uv.pattern + 0.9 * fringe);
            float litter = smoothstep(0.13, 0.65, floor);
            if (litter < 1) {
                float seep = smoothstep(0.33, 0.93, water);
                float3 turf = soil(temp, keptRain(climate, look) * (1.15 - 0.83 * dry), b, n, max(damp, seep));
                turf = lerp(turf, rusted(turf, climate.coldest, b), biomeShare(b, BIOME_DESERT));
                GrassColours cured = curedGrass(b.cured);
                float alive = 1 - 0.9 * (b.cured.share - b.cured.parched * seep);
                turf = lerp((0.39 + 0.16 * b.cured.parched) * (cured.base + cured.tip) * (0.6 + 0.8 * n.knob.x), turf, alive);
                float parched = dry * smoothstep(0.21, 0.65, n.broad.y + 0.64 * fringe);
                float wear = smoothstep(0.58, 0.78, dry + 0.49 * (n.knob.x - GRAIN.x) + 0.41 * fringe);
                float3 loam = lerp(lerp(float3(0.071, 0.043, 0.023), float3(0.181, 0.129, 0.061), n.fine.x) * tanned(b), LATERITE * (0.45 + 1.1 * n.fine.x), red);
                turf = lerp(turf, loam, wear * 0.68 * (1 - look.wearLoss));
                float edgeShade = smoothstep(0, 0.34, floor);
                float tuft = 1 + dot(n.knob - GRAIN, float2(0.36, 0.24)) + 0.36 * (n.fine.x - GRAIN.x);
                turf *= (0.78 + 0.44 * n.mid.x) * tuft * (1 - 0.33 * edgeShade);
                turf *= lerp(1, float3(1.12, 1.03, 0.94), parched * (1 - look.wearLoss));
                turf *= lerp(1, greened(float3(0.60, 0.74, 0.60), alive), seep);
                // On open ground only the damp stays green. The rest is half dead: straw, olive and brown.
                float dead = alive * (1 - seep) * rooted * smoothstep(-0.10, 0.12, 0.9 * (n.knob.x - GRAIN.x) + 0.5 * (n.mid.x - GRAIN.x) + 0.35 * (dry - 0.5) + 0.25 * lip);
                turf = lerp(turf, luma(turf) * lerp(float3(0.84, 0.77, 0.50), float3(1.12, 0.99, 0.68), saturate(0.5 + 4 * (n.knob.y - GRAIN.y))), 0.85 * dead);
                // Where rain and warmth suffice a close sward hides all that, green at its tips and shaded at its foot.
                float flush = smoothstep(0.012, 0.07, land.curvature + 0.05 * (n.mid.x - GRAIN.x)) * smoothstep(0.3, 0.6, water);
                Runnel runnel = {};
                if (firm > 0) {
                    runnel = runnelAt(p.xy, land.fall, look.swept * rough * (1 - edgeShade), stoneGrain.warp, whole.knob, stoneGrain.chips, pixel);
                    // Hummocks lie lighter than the hollows between them, and ribs than the beds.
                    float hummock = 1 + 0.45 * (whole.knob.y - GRAIN.y) + 0.50 * (whole.mid.x - GRAIN.x) - 0.15 * runnel.wet;
                    turf = lerp(turf, green * hummock * (1 - 0.33 * edgeShade), firm);
                }
                // Rank grass and rushes stand in a few tussocks, most of them where water gathers.
                float rank = 0.12 + 1.5 * (n.mid.y - GRAIN.y) + 0.7 * (n.knob.x - GRAIN.x) + 0.55 * flush;
                float2 stand = 0;
                float shade = 0;
                Tussocks tufts = standingTussocks(local.xy, 11, 0.27, rank * (1 - far), 0.8 * (n.tiny - GRAIN) + 0.7 * (n.fine - GRAIN), pixel, x.view, land.tilt);
                // Dark at the foot, and bleached where the seed heads catch the light.
                turf *= lerp(1, greened(lerp(float3(0.58, 0.66, 0.54), float3(1.16, 1.12, 0.92), saturate(1.3 * tufts.rise)), alive) * (0.84 + 0.32 * tufts.tone), tufts.cover);
                float3 sheen = greened(swardSheen(x), alive);
                // Where the drawn blades end, the sward goes on in smaller tufts.
                // So it does where shade or a slope thins them, over bare mould.
                float thin = max(edgeShade, smoothstep(0.41, 0.85, steep) * (1 - firm));
                turf = lerp(turf, 0.62 * loam, thin * lerp(0.85, 0.40, low.cover) * smoothstep(1, 0.2, far));
                // In dry lands they show how tufts, crust and stones lie.
                turf *= lerp(1, greened(sod.tone, alive), lerp(0.6, 1, rooted));
                turf = lerp(turf, lerp(loam, 0.45 * lerp(b.rock.dark, b.rock.light, 0.5), 0.6) * sod.tone, 0.8 * rooted * sod.bare * (1 - 0.8 * firm));
                float sward = max(smoothstep(18, 45, length(at)), thin) * smoothstep(6, 2, pixel);
                if (sward > 0) {
                    // From above, a pixel takes in the tips and the feet of many plants.
                    float above = smoothstep(0.12, 0.55, x.view.z - dot(x.view.xy, land.tilt));
                    float seeded = (1 - 0.8 * above) * smoothstep(0.72, 0.95, low.tone) * smoothstep(0.45, 0.8, low.rise);
                    float3 tone = greened(lerp(float3(0.58, 0.66, 0.54), float3(1.22, 1.18, 1.02), saturate(1.4 * low.rise)), alive) * (0.82 + 0.36 * low.tone);
                    // Broad clumps differ less than the plants in them.
                    tone = lerp(tone, 0.95, max(0.3 * above, lerp(0.65 * smoothstep(0.15, 1.2, size), 0.85, far)));
                    // Against the sun the light comes through the tips, and not through the crowded feet.
                    tone *= pow(max(sheen, 1), 1.6 * (1 - 0.8 * far) * (low.rise - 0.3));
                    turf *= lerp(1, lerp(0.92, tone, low.cover) * (1 + 0.16 * seeded * float3(1, 0.86, 0.55)), sward);
                    stand = 0.26 * low.slope * sward;
                    // The next tuft towards the sun stands in its light.
                    float2 sunward = x.toSun.xy * (0.4 * tall / max(x.toSun.z, 0.15));
                    if (far < 1) {
                        Tussocks next = tussocks(local.xy + sunward * min(1, 0.7 * size / max(length(sunward), 1e-4)), bits, 0.80, fray, pixel);
                        shade = 0.75 * sward * (1 - far) * saturate(1.5 * (next.rise - low.rise));
                    }
                }
                turf *= lerp(1, float3(0.70, 0.84, 0.66), 0.8 * alive * flush);
                if (marsh > 0) {
                    Tussocks rushes = tussocks(local.xy, 9, 0.80, 0.9 * (n.tiny - GRAIN) + 0.8 * (n.fine - GRAIN), pixel);
                    float3 rush = lerp(float3(0.034, 0.047, 0.020), lerp(float3(0.066, 0.084, 0.030), float3(0.128, 0.112, 0.054), rushes.tone), rushes.cover);
                    turf = lerp(turf, rush, marsh * smoothstep(0.10, -0.12, trodden));
                    stand += 0.25 * marsh * rushes.slope;
                }
                float tread = terracettes(land, p.xy, float2(n.mid.x + n.knob.y - GRAIN.x - GRAIN.y, n.broad.x - GRAIN.x + n.knob.x - GRAIN.x), pixel)
                            * 0.45 * (1 - 0.7 * edgeShade) * (1 - 0.6 * firm);
                turf = lerp(turf, float3(0.116, 0.104, 0.062), 0.55 * tread);
                turf *= sheen;
                // Gusts roll on over the sward beyond the drawn blades, as far as a pixel can tell them apart. From above they show little.
                float standing = smoothstep(20, 60, length(at)) * smoothstep(5, 1.5, pixel) * lerp(1, 0.4, max(x.view.z, 0)) * (1 - forest);
                if (standing > 0) turf *= lerp(1, swardTone(laidBy(windLoad(gustNow(p.xy)))), standing);
                m = groundLayer(rooted > 0.5 ? TURF : MEADOW, f, uv, turf, 0.88, 0.94, detail);
                // Soil among the moss of a scan turns pink under the tint of dead grass.
                m.albedo = lerp(turf * (luma(m.albedo) / luma(turf)), m.albedo, lerp(0.2, 1, saturate(4 * (turf.g / turf.r - 0.95))));
                m.normal.xy += 0.14 * tufts.slope + stand + 0.8 * sod.slope;
                m.ao *= sod.ao;
                m.sunOcclusion = max(m.sunOcclusion, shade);
                m.roughness = 0.97;
                float open = firm * (1 - edgeShade);
                m.normal.xy += open * runnel.tilt;
                // Peat shows in the bed of a runnel, under scraps of turf that have slumped into it.
                float torn = smoothstep(0.1, lerp(0.5, 0.7, far), runnel.cut * (1 + 1.6 * fringe + 0.8 * (luma(sod.tone) - 1)));
                m.albedo = lerp(m.albedo, lerp(float3(0.056, 0.046, 0.030), 0.7 * m.albedo, 0.5), 0.85 * torn);
                m.ao *= 1 - 0.4 * torn;
                // Dead stems, needles and leaves lie through the thin mat under trees.
                if (edgeShade > 0) fallenLeaves(m, local.xy, f, 0.55 * edgeShade * smoothstep(-0.12, 0.10, n.tiny.x - GRAIN.x + n.fine.y - GRAIN.y), 0.5);
            }
            if (litter > 0) {
                float duff = smoothstep(0.30, 0.73, n.knob.y + 0.46 * fringe);
                float afar = smoothstep(0.04, 0.22, pixel);
                float3 mould = lerp(lerp(float3(0.040, 0.030, 0.020), float3(0.098, 0.070, 0.042), duff),
                                    lerp(float3(0.023, 0.021, 0.015), float3(0.045, 0.041, 0.028), duff), smoothstep(0.02, 0.09, pixel));
                mould *= 1 + 1.2 * (n.knob.y - GRAIN.y);
                float moss = smoothstep(0.35, 0.58, n.mid.x + 0.27 * uv.pattern + 0.12 * dot(face.xy, shady) + 0.55 * (water - 0.45));
                moss = saturate(moss * lerp(0.28, 1, afar) + look.moss * 0.52 * duff);
                float needled = needleShare(look.needles, at.xy, temp);
                mould = lerp(mould, lerp(float3(0.036, 0.026, 0.018), float3(0.080, 0.057, 0.037), saturate(0.5 + 3 * (n.knob.x - GRAIN.x))), 0.8 * needled);
                moss *= 1 - 0.8 * needled;
                mould = lerp(mould, float3(0.040, 0.059, 0.025), moss * (1 - look.mossLoss));
                // Ferns, brambles and seedlings too small to draw close over the floor.
                Tussocks herbs = tussocks(local.xy, 9, 0.85, 0.5 * (n.fine - GRAIN) + 0.35 * (n.tiny - GRAIN), pixel);
                // Turf in the photographs stands for brambles, and what is bare there for the litter between them.
                float undergrowth = afar * (1 - look.mossLoss) * lerp(0.75, 1, herbs.cover) * (1 - 0.6 * sod.bare);
                mould *= sod.tone * lerp(1, 0.72, far * rooted);
                mould = lerp(mould, float3(0.020, 0.031, 0.013) * (0.45 + 1.1 * herbs.tone), undergrowth);
                Material leaves = groundLayer(needled > 0.4 ? NEEDLE_FLOOR : LITTER, f, uv, mould, 0.83, 1.42, detail);
                leaves.roughness = 0.97;
                leaves.normal.xy += (0.45 * undergrowth) * herbs.slope + 0.6 * sod.slope;
                if (detail > 0 && moss > 0.08 && look.mossLoss < 1) mossBed(leaves, local, face, face.z, shady, f, moss * (1 - look.mossLoss), n.knob, 0.7);
                fallenLeaves(leaves, local.xy, f, lerp(0.92, 0.45, moss) * lerp(0.30, 1, heaped(n.tiny, n.fine, land.curvature)), needled);
                m = deposit(m, leaves, litter);
            }
            n = whole;
        }
        if (bed > 0 && s.salt < 1) {
            m.albedo = lerp(m.albedo, sediment(n.mid.x, n.fine.y), bed * (1 - s.salt));
        }
        if (sand > 0 && gravel < 1) {
            // Far from the sea and in basins below it salt is a white crust, over grey mud where water stood last. How white, satellites have seen.
            float crust = s.salt * (max(land.level, land.height) < -3 ? 1 : smoothstep(22, 26, land.height)), white = lerp(0.5, smoothstep(0.18, 0.5, luma(b.hue.rgb)), b.hue.a);
            float mud = 0.8 * smoothstep(0, 0.2, n.broad.x - GRAIN.x + 0.6 * (n.mid.y - GRAIN.y) + lerp(0.08, -0.24, white));
            // A field of dunes is of one sand, whatever grows around it.
            float3 grains = lerp(rusted(looks[BIOME_DESERT].pal.sandTint * b.grit, climate.coldest, b), b.pal.sandTint, max(b.hue.a, max(bed, saturate(4 * s.salt))));
            // Loose grains are paler than their country, whose colour from afar has stones, scrub and shade in it.
            grains *= lerp(1, 0.95 * pow(max(luma(grains), 0.01), -0.2), sandShare * (1 - max(bed, saturate(4 * s.salt))) * smoothstep(100, 10, pixel));
            grains = lerp(grains, CORAL_SAND * float3(1.00, 0.90, 0.74), shell);
            float3 tint = lerp(grains, lerp(lerp(0.62, 1.1, white) * float3(0.62, 0.60, 0.56), float3(0.30, 0.26, 0.205), mud), crust) * (0.88 + 0.24 * n.mid.y);
            tint *= 1 - bed * float3(0.36, 0.38, 0.38);
            float wetSand = bed * (0.76 + 0.24 * n.tiny.y);
            GroundUV rippled = uv;
            // Keep a single train of ripples under water. Crossed dune scans
            // leave a regular grid where the two grain directions overlap.
            if (bed > 0) {
                rippled.point.xy += bed * (0.13 * (n.tiny - GRAIN) + 0.024 * (grain(local, 0.5, pixel) - GRAIN));
                rippled.pattern = lerp(rippled.pattern, -0.15, bed);
            }
            Material dune = groundLayer(DUNE, f, rippled, tint, 0.82, 1.10 - 0.91 * wetSand, detail);
            dune.albedo = lerp(dune.albedo, tint, 0.64 * wetSand);
            float width = f.width;
            float grit = wetSand * detailWeight(width, 0.008, 10);
            if (grit > 0) {
                float3 specks = granules(local, width);
                dune.normal.xy += (specks.xy + specks.z * 0.34) * (grit * 0.44);
                float pigment = 0.74 * specks.y + 0.63 * specks.z + 0.52 * (n.tiny.x - GRAIN.x);
                dune.albedo *= 1 + grit * (pigment + specks.x * float3(0.13, 0, -0.16));
            }
            float swell = 9 * (n.mid.x - GRAIN.x) + 4 * (n.knob.y - GRAIN.y);
            float ridge = smoothstep(0.41, 0.74, 0.6 * n.knob.x + 0.4 * n.mid.y);
            // The wind ripples the side that it climbs. Down the lee sand slides, and leaves little of them.
            float slip = smoothstep(0.32, 0.55, steep) * smoothstep(-0.1, 0.3, -dot(face.xy, WIND_AXIS) / max(steep, 0.05));
            float wave = 0.14 * ridge * ripples(local.xy, 0.4, 3.5 * swell + 2.5 * (n.fine.x - GRAIN.x), pixel);
            // Coarse grains gather on the longer ones, where the wind sweeps nearly level ground.
            float swept = smoothstep(0.02, 0.16, n.mid.y - GRAIN.y + 0.5 * (n.broad.x - GRAIN.x)) * smoothstep(0.40, 0.18, steep);
            float long = ripples(local.xy, 2.6, 2 * swell + 2 * (n.fine.x - GRAIN.x), pixel);
            wave += 0.16 * swept * long;
            dune.normal.xy += WIND_AXIS * (wave * (1 - bed) * (1 - 0.6 * slip) * (1 - crust));
            if (crust > 0) {
                float3 plate = crust * plates(local.xy + 0.45 * (n.fine.xy - GRAIN.xy) + 0.3 * (n.mid.xy - GRAIN.xy), pixel);
                dune.normal.xy += plate.xy;
                dune.albedo = lerp(dune.albedo, lerp(0.48, 0.70, white), 0.6 * plate.z);
            }
            dune.albedo *= 1 + 0.10 * swept * long * (1 - bed) * (1 - 0.6 * slip) * (1 - crust);
            // No soil shows between it and the stones beside it.
            m = deposit(m, dune, sand / max(1 - gravel, sand));
        }
        if (gravel > 0) {
            float3 stones = lerp(b.rock.dark, b.rock.light, 0.30) * 0.62;
            // Hollows hold damp fines. Gravel stays loose on the crowns between them.
            float rut = smoothstep(0.006, 0.065, land.curvature + 0.029 * fringe) * earth, tufted = smoothstep(0.02, 0.06, pixel) * (1 - paved) * (1 - raw);
            float loose = saturate(0.49 + 1.34 * (n.knob.y - GRAIN.y) + 1.1 * fringe - 0.76 * rut);
            float3 dirt = lerp(lerp(float3(0.076, 0.056, 0.033), float3(0.166, 0.129, 0.09), loose) * tanned(b), LATERITE * (0.5 + loose), red);
            // Where nothing has grown for long it is the grey flour of the rock.
            dirt = lerp(dirt, lerp(b.rock.dark, b.rock.light, 0.36 + 0.07 * loose) * 0.72, 0.85 * max(smoothstep(8, 3, temp), raw));
            // Patches of flour lie high and dry between the channels of alpine meltwater.
            float bars = raw * smoothstep(4, 0, temp) * smoothstep(0.33, 0.10, steep) * smoothstep(0.34, 0.74, s.damp);
            float shoal = smoothstep(-0.16, 0.18, n.mid.x - GRAIN.x + 0.75 * fringe + n.knob.y - GRAIN.y - 0.31 * rut);
            dirt = lerp(dirt, lerp(0.55 * b.rock.light, float3(0.52, 0.51, 0.47), shoal), bars);
            float3 tint = lerp(lerp(stones, float3(0.104, 0.086, 0.060), 0.55), dirt, 0.94 * earth);
            // Water gathers the dust in hollows, and strips it off the slopes.
            float close = saturate(0.5 + 0.9 * (wide.x - GRAIN.x) + 1.1 * (n.broad.y - GRAIN.y) + 0.7 * (n.mid.x - GRAIN.x) + 0.4 * (n.knob.x - GRAIN.x) + 0.3 * fringe
                                   + 0.8 * steep - 0.7 * (land.fed - 0.3));
            tint = lerp(tint, rusted(pavement(b, close), climate.coldest, b), paved * (1 - 0.94 * earth)) * lerp(1, sod.tone, 0.6 * (1 - 0.7 * raw));
            tint *= 1 + raw * (0.5 * (n.mid.x - GRAIN.x) + 0.5 * (n.knob.y - GRAIN.y) + 0.3 * (n.broad.x - GRAIN.x));
            Material shore = groundLayer(SHINGLE, f, uv, tint, 0.83 - 0.16 * rut, 1.12 - 0.38 * rut, detail);
            shore.albedo *= (1 - 0.34 * rut) * lerp(1, 0.55 + 0.9 * low.tone, tufted * low.cover);
            shore.normal.xy += 0.3 * tufted * low.slope + 0.6 * sod.slope;
            shore.ao *= sod.ao;
            // The stones resolve into gravel close by and fields of boulders across the valley.
            float blocks = smoothstep(0.05, 0.23, pixel) * smoothstep(7, 3, pixel) * earth;
            if (blocks > 0) {
                Scan field = SHINGLE;
                field.repeats = 9;
                Sod talus = sodAt(field, f, local.xy, region + 1.4);
                shore.albedo *= lerp(1, talus.tone * talus.tone, blocks * 0.65);
                shore.normal.xy += 0.68 * blocks * talus.slope;
            }
            // Pebbles too small to see shade each other.
            shore.roughness = lerp(shore.roughness, 0.97, smoothstep(0.02, 0.1, pixel));
            m = deposit(m, shore, gravel, unseen);
        }
    }
    float gone = smoothstep(0.7, 1, length(at) / min(270, 0.125 / g.pixelAngle));
    if (earthy && forest < 1 && rock < 1 && snow < 1 && glacier < 1) {
        // Heath lies dark over cold turf. Its leaves last the winter, but for those of birch and bilberry, which are green in summer, turn red and fall. The
        // scrub of dry summers is of a duller green, with grey among it.
        float grey = garrigue(b, climate, look), thrives = (1 - forest) * (1 - raw) * max(heath(climate, look), grey), ragged = 0.22 * (n.fine.x - GRAIN.x) + 0.14 * (n.tiny.x - GRAIN.x);
        float mats = matsOf(p.xy, thrives, steep, ragged, pixel);
        // Where it stands knee high before a place it hides that from a low eye.
        if (gone > 0) mats = max(mats, gone * matsOf(p.xy + x.view.xy * (0.5 / max(x.view.z - dot(x.view.xy, land.tilt), 0.03)), thrives, steep, ragged, pixel));
        if (mats > 0) {
            Tussocks mounds = tussocks(local.xy, min(bits, 10), 0.9, 1.5 * (n.fine - GRAIN) + 0.7 * (n.tiny - GRAIN), 3 * pixel);
            float3 shed = lerp(float3(0.052, 0.070, 0.026), lerp(float3(0.062, 0.036, 0.023), float3(0.058, 0.045, 0.034), b.cured.bleached), b.cured.share - b.cured.parched);
            float3 leaves = lerp(float3(0.040, 0.042, 0.022), shed, smoothstep(-0.14, 0.08, n.knob.y - GRAIN.y));
            leaves = lerp(leaves, lerp(float3(0.034, 0.039, 0.020), float3(0.056, 0.058, 0.038), mounds.tone), grey);
            // Between them lies their shade.
            leaves *= lerp(0.70, 0.85 + 0.3 * mounds.tone, lerp(0.8, mounds.cover, smoothstep(0.02, 0.1, pixel))) * (1 + 0.7 * (n.mid.y - GRAIN.y) + 0.6 * (n.knob.x - GRAIN.x));
            m = mixMaterial(m, plainMaterial(leaves * swardSheen(x), normalize(m.normal + float3(0.4 * mounds.slope, 0)), 0.97), mats * lerp(0.7, 0.92, gone));
        }
    }
    // The shrubs of dry land go on beyond those that are drawn. Where a pixel no longer tells one from the next, they close to a level look.
    if (earthy && gone > 0 && rock < 1 && snow < 1 && glacier < 1) {
        float brush = brushOf(at.xy, b, climate, keptRain(climate, look), s.damp, steep, s.sand) * (1 - forest) * (0.5 + smoothstep(-0.10, 0.12, n.mid.x - GRAIN.x + 0.6 * (n.knob.y - GRAIN.y)));
        if (brush > 0) {
            float2 ragged = 0.9 * (n.fine - GRAIN) + 0.5 * (n.tiny - GRAIN);
            Tussocks shrubs = standingTussocks(local.xy, 10, 0.75, brush / 0.42, 0.5 * ragged, 1.6 * pixel, x.view, land.tilt);
            m.sunOcclusion = max(m.sunOcclusion, gone * tussocks(local.xy + x.toSun.xy * (0.6 / max(x.toSun.z, 0.3)), 10, brush / 0.42, 0.5 * ragged, 1.6 * pixel).cover);
            float low = length(x.view.xy) / max(x.view.z - dot(x.view.xy, land.tilt), 0.03) * smoothstep(0.2, 0.9, pixel);
            float3 leaves = lerp(float3(0.074, 0.078, 0.045), float3(0.084, 0.090, 0.063), smoothstep(8, 1, climate.coldest)) * (0.7 + 0.6 * shrubs.tone);
            // They are as round as those near the eye.
            m = mixMaterial(m, plainMaterial(leaves * swardSheen(x), normalize(m.normal + float3(0.6 / max(shrubs.rise, 0.2) * shrubs.slope, 0)), 0.97),
                            gone * (1 - (1 - shrubs.cover) * exp(-0.45 * brush * low)));
        }
    }
    if (silt > 0) m.albedo = lerp(m.albedo, sediment(n.mid.y, n.knob.y), silt);
    if (rocky && rock > 0 && snow < 1 && glacier < 1) {
        float shelf;
        // Treads that a pixel no longer tells apart lie as level as soil does.
        float level = max(face.z, rsqrt(1 + hold * hold) * (beds ? (1 - bare) * (1 - bared(steep, hold)) * smoothstep(0.125, 0.5, pixel) : 0));
        // Between the steps of a slope a firm sward climbs some way into the rubble, and on the ledges of a wall none does.
        float climbs = 0.35 * firm * smoothstep(1.7, 1.2, length(land.fall));
        Material stone = bedrock(met, face, drawn, f, stoneGrain, b.rock, green, look, moist, max(cold, fall.snow), shelf, level, 0, false, 1 - max(washed, stony * (1 - climbs)), washed,
                                 driesAt(at, s, land), hewn);
        // A broken contact exposes pale seams of the intrusion through the dark hornfels.
        if (s.cap > 0) {
            float seam = 0.68 * (n.mid.x - GRAIN.x) + 0.52 * (n.knob.y - GRAIN.y) + 0.21 * (n.fine.x - GRAIN.x);
            stone.albedo *= lerp(1, float3(0.155, 0.143, 0.152) * (1 + 0.73 * seam), smoothstep(0.25, 0.71, s.cap - seam));
        }
        // Dark rock is full of iron, and rots to the same red where it lies open.
        stone.albedo = lerp(stone.albedo, LATERITE * clamp(luma(stone.albedo) / 0.08, 0.4, 1.6), 0.85 * red * smoothstep(0.16, 0.07, luma(b.rock.dark)) * smoothstep(2.6, 1.0, steep)
                            * smoothstep(0.02, 0.16, n.broad.x - GRAIN.x + 0.5 * (n.mid.y - GRAIN.y)));
        // Rain washes a steep face. A gentle one keeps its dust, lichen and leaf stain.
        float stain = smoothstep(0.62, 0.15, steep) * saturate(0.35 + 0.65 * forest + 0.9 * (n.mid.y - GRAIN.y) + 0.7 * fringe)
                    * (0.25 + 0.75 * moist);
        stone.albedo *= lerp(1, float3(0.52, 0.49, 0.42), stain) * (1 - 0.5 * lip);
        stone.ao *= 1 - 0.5 * lip;
        stone.sunOcclusion = max(stone.sunOcclusion, max(0.6 * lip, s.hollow));
        stone.ao *= 1 - 0.65 * max(s.hollow, 0);
        // Meltwater from the snow above darkens a face in patches.
        stone.albedo *= 1 - cold * saturate(0.20 + 1.1 * (n.broad.y - GRAIN.y) + 0.6 * (n.mid.x - GRAIN.x));
        // From afar a pixel averages the facets of a scan, and with them the light and dark sides of its blocks.
        if (cold > 0) stone.normal = normalize(face + lerp(1, 2, cold * farRock(pixel)) * (stone.normal - face));
        m = deposit(m, stone, rock);
        // The blocks of bare rock stand more steeply than the height field that rounds them off.
        float lies = max(cold, fall.snow);
        float2 sheds = land.tilt / clings(climate);
        float3 cut = normalize(float3(sheds * (1 + 1.4 * (1 - s.snow)), 1));
        over = max(over - rockRelief(stone, face, s.snow, pixel), lerp(-1, snowHold(cut, shelf), cold * shedding(sheds)));
        snow = max(snowCover(over, pixel), lies * shedding(sheds) * snowShelf(cut, shelf, pixel));
        // Grains thicken towards the sheet, so that a patch of bare ground fades out instead of ending at a line.
        float dusted = cold > 0 ? cold * shedding(sheds) * max(dusting(m, cut, p, pixel), 0.8 * smoothstep(-0.13, 0, over + 0.10 * (n.fine.x - GRAIN.x) + 0.08 * (n.tiny.x - GRAIN.x))) : 0;
        // Up to about 60 degrees, snow lies in bands along the beds of an outcrop, in the gullies of rock that has none, and on the facets that turn up.
        if (lies > 0) {
            float grainZ = lerp(0.72, 4, smoothstep(0.3, 0.7, b.rock.bedded));
            float3 plane = float3(p.xy, grainZ * p.z);
            float width = max(grainZ, 1) * pixel;
            float2 seams = grain(plane, 64, width) - GRAIN;
            float band = grain(plane, 256, width).x - GRAIN.x + 0.9 * seams.y;
            float chips = dot(n.knob - GRAIN, float2(0.64, 0.38)) + 0.4 * (n.mid.y - GRAIN.y);
            float tread = band + 0.16 * (safeNormal(stone.normal).z - face.z) + 1.6 * clamp(land.curvature, -0.13, 0.13) + chips;
            float held = smoothstep(2.2, 0.96, length(sheds)) * smoothstep(0.10, 0.48, tread);
            float banked = smoothstep(0.35, 0.73, 0.5 * shelf + tread) * smoothstep(0.08, 0.60, face.z + 0.4 * tread);
            dusted = max(dusted, 0.66 * lies * max(farRock(pixel) * held, banked));
            // Wet snow freezes to the cliff in a cold rainy summer. It wears through first on the ridges.
            float rime = cold * (clings(climate) - 1) / LAYOUT_CLINGS;
            float hook = tread + 0.4 * (n.broad.y - GRAIN.y) + 0.58 * (n.mid.x - GRAIN.x) + 1.04 * seams.x;
            float rimed = rime * smoothstep(1.70, 0.62, length(sheds) - hook);
            dusted = max(dusted, smoothstep(0.07, 0.85, rimed));
        }
        dust(m, rock * dusted);
        // The sheet shades the bare rock along its edge, too narrowly to outline it from afar.
        float under = smoothstep(-0.13 - 0.10 * saturate(pixel), 0, over) * max(s.snow, cold) * (1 - dusted) * smoothstep(2, 0.5, pixel);
        m.ao *= 1 - 0.72 * under;
        m.sunOcclusion = max(m.sunOcclusion, 0.85 * under);
    }
    if (snowy && (!buried || glacier > 0) && (fall.snow > 0 || glacier > 0)) {
        float soft, spread = snowSpread(at, land, n, shady, pixel, soft), fresh = fall.snow * smoothstep(1.18, 0.56, steep / clings(climate));
        if (!buried) snow = max(snow, patchCover(fresh, spread, soft));
        if (glacier > 0) {
            // What a year adds to it stays white above a line, and all of it in winter.
            float lies = max(fresh, cold) * smoothstep(1.9, 1.3, steep);
            m = mixMaterial(m, bareIce(x, f, uv, p, local, land, ice, smoothstep(-2.7, 1.0, climate.chill), b.rock, n, detail), glacier);
            snow = lerp(snow, patchCover(lies, spread, soft), glacier);
        }
    }
    // Snow sinks into water that bears no ice.
    if (watery && depth > 0) snow = 0;
    if (snowy && snow > 0) {
        Material cap = powder(x, f, uv, local, smoothstep(0.02, 0.35, forest));
        // It ends in a thick rounded rim.
        float rim = rock * (1 - glacier) * saturate(1 - over / 0.11) * smoothstep(2, 0.5, pixel);
        cap.normal += float3(flatDirection(land.tilt.xyy) * (1.1 * rim * rim), 0);
        snow = smoothstep(0.1, 0.9, snow);
        m = mixMaterial(m, cap, snow);
    }
    float wet = max(max(fall.wet, spattered(at, m.height)), max(bank, saturation(depth + 0.025 * (0.5 - m.height), local, pixel)));
    soak(m, wet * (1 - snow) * (1 - 0.8 * glacier), submerged(depth));
    if (fall.wet > 0 && depth < 0 && steep < 0.24 && snow < 1) {
        m.puddle = rainPool(m, x, land, s, depth, fall.wet * (1 - snow));
    }
    m.ao *= 1 - 0.32 * saturate(land.curvature * 2.8) * (1 - 0.5 * snow);
    m.normal = normalize(m.normal);
    return m;
}
