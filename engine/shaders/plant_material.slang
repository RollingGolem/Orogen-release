implementing orogen;

struct PlantColours {
    float3 bark, leaf, shoot;
};

// A point on a limb: its place on the unrolled bark in metres with the pixel's footprint there,
// the limb's girth and local circumference, and its axis.
struct Limb {
    float2 at, dx, dy;
    float girth, circumference;
    float3 axis;
};

struct PlantSurface {
    Material m;
    float light, leafy, shoot, transmission;
    float load; // Share of a conifer's bough that lies under snow, or how level a stone is.
    bool twigs; // Too fine to be drawn one by one.
    bool solid; // Rock, or bark that is not made of voxels.
    float shelf; // Depth in the snow that the ledges of a stone carry, above zero.
    float3 mineral, relief, facet;
    float atlas;
    float3 lift; // How far the mesh stands off the surface that the model stores.
    float raised; // Share of the relief of its scan that is in the mesh.
    Limb limb;
};

PlantColours plantColours(Instance p, Variant v, bool rock) {
    PlantColours colours = {
        float3(v.colours[0], v.colours[1], v.colours[2]),
        float3(v.colours[3], v.colours[4], v.colours[5]),
        float3(v.colours[6], v.colours[7], v.colours[8])
    };
    if (rock) return colours;

    bool regional = (v.flags & LAYOUT_FLAG_REGIONAL_TINT) != 0;
    float brightness = unit8(p.hash >> 20), hueSeed = unit8(p.hash >> 12);
    if (regional && p.form == Form.lushGrass) {
        GrassColours grass = looks[TINTS + p.tintId].grass.colours;
        Cured cured = curedAt(p.foot);
        GrassColours dead = curedGrass(cured);
        colours.bark = lerp(colours.bark, dead.base, cured.share);
        colours.shoot = lerp(grass.tip, dead.tip, cured.share);
        colours.leaf = lerp(lerp(grass.base, dead.base, cured.share), colours.shoot, 0.45);
    } else if (regional && p.form == Form.flowers) {
        colours.shoot = looks[TINTS + p.tintId].petals[(p.hash >> 16) % 3];
    }
    // Ferns, sedges and reeds die back too.
    uint species = p.variant / VARIANTS;
    if (species == SPECIES_WOOD_FERN || species == SPECIES_TUFTED_SEDGE || p.form == Form.bulrush) {
        float cured = curedAt(p.foot).share;
        float3 dead = species == SPECIES_WOOD_FERN ? float3(0.175, 0.098, 0.046) : float3(0.235, 0.185, 0.105);
        colours.leaf = lerp(colours.leaf, dead, cured);
        colours.shoot = lerp(colours.shoot, 1.4 * dead, cured);
    }
    float tint = p.size <= Size.canopy ? 0.62 + 0.76 * brightness : 0.88 + 0.24 * brightness;
    if (p.size <= Size.midstory) {
        float stand = grain(float3(worldAt(p.foot).xy, 0), 256, 0).x;
        float warmth = smoothstep(0.24, 0.78, stand * 0.66 + 0.34 * hueSeed);
        float3 pigment = lerp(float3(0.95, 0.95, 0.93), float3(0.98, 1.00, 0.90), warmth);
        colours.leaf = lerp(colours.leaf * pigment, luma(colours.leaf), 0.10);
        colours.shoot = lerp(colours.shoot * pigment, luma(colours.shoot), 0.12);
    } else if (p.form == Form.plain) {
        colours.leaf = lerp(colours.leaf, luma(colours.leaf), 0.16);
        colours.shoot = lerp(colours.shoot, luma(colours.shoot), 0.10);
    }
    // Trees turn to yellow, copper and red, some of them early and some hardly.
    float turned = leafage(p).turned * (0.4 + 0.6 * unit8(p.hash >> 25));
    if (turned > 0) {
        float3 gold = birch(p) || hueSeed < 0.45 ? float3(0.34, 0.225, 0.040) : hueSeed < 0.8 ? float3(0.27, 0.125, 0.038) : float3(0.23, 0.052, 0.024);
        colours.leaf = lerp(colours.leaf, 0.8 * gold, turned);
        colours.shoot = lerp(colours.shoot, 1.2 * gold, turned);
    }
    // No two kinds of broad leaves are of one green, and a wood holds many: some yellow, some nearly blue.
    float hue = (hueSeed - 0.5) * (p.size > Size.midstory ? 0.12 : (v.flags & LAYOUT_FLAG_BROADLEAF) != 0 ? 0.55 : 0.12);
    float3 variation = float3(tint, lerp(tint, 1, p.size <= Size.midstory ? 0.1 : 0.5), tint)
                     * float3(1.0 + hue * 0.9, 1.0 + hue * 0.25, 1.0 - hue * 0.65);
    colours.leaf *= variation;
    colours.shoot *= regional ? lerp(1.0, tint, 0.4) : variation;
    return colours;
}

float3 triangleWeights(float3 ab, float3 ac, float3 ap) {
    float bb = dot(ab, ab);
    float cc = dot(ac, ac);
    float bc = dot(ab, ac);
    float pb = dot(ap, ab);
    float pc = dot(ap, ac);
    float2 w = saturate(float2(cc * pb - bc * pc, bb * pc - bc * pb) / max(bb * cc - bc * bc, 1e-20));
    return float3(1 - w.x - w.y, w);
}

float2 sprigUV(uint corner, Vertex mark) {
    float u = corner == 1 ? 0 : corner == 2 ? 1 : 0.5;
    float v = corner == 0 ? 0 : corner == 3 ? 1 : 0.36;
    return float2((mark.strip + u) * 0.25, v);
}

// Where a corner of a leaf's kite lies on the scan. The widest two reach past its margin.
float2 leafUV(uint row, bool right) {
    float reach = row == LAYOUT_LEAF_WAIST ? 0.5 * LAYOUT_LEAF_REACH : 0;
    return float2(0.5 + (right ? reach : -reach), row / 15.0);
}

struct AtlasFrame {
    float3 right, up;
    float2 dx, dy;
    float quality;
};

// The triangle under a pixel: its corners within the cluster, its edges from the first of
// them, the barycentric weights of the point and how the pixel sees it.
struct Facet {
    uint3 index;
    float3 ab, ac, weights, view;
    float pixel;
};

// Analytic pixel footprint within one triangle, even across a visibility edge.
// `b` and `c` are the atlas offsets of the second and third corners.
bool atlasFrame(Facet t, float2 b, float2 c, out AtlasFrame frame) {
    float3 ab = t.ab, ac = t.ac;
    float3 n = cross(ab, ac);
    float area = length(n);
    float det = b.x * c.y - c.x * b.y;
    frame = (AtlasFrame)0;
    if (area < 1e-10 || abs(det) < 1e-12) return false;
    n /= area;
    float3 db = cross(ac, n) / area;
    float3 dc = cross(n, ab) / area;
    float3 du = db * b.x + dc * c.x;
    float3 dv = db * b.y + dc * c.y;
    // Area divided by mean squared stretch. Grazing views do not affect the fit.
    frame.quality = (2 * abs(det) / area) / (dot(du, du) + dot(dv, dv));
    Footprint f = pixelFootprint(n, t.view, t.pixel, 0);
    frame.dx = float2(dot(du, f.dx), dot(dv, f.dx));
    frame.dy = float2(dot(du, f.dy), dot(dv, f.dy));
    // V increases downwards in the atlas. OpenGL normal maps point up in green.
    frame.up = -normalize(dv);
    frame.right = cross(n, frame.up) * sign(det);
    return true;
}

void scanLeaf(inout PlantSurface s, uint flags, Cluster cluster, uint id, Instance p, Vertex marks[3], Facet t) {
    float detail = detailWeight(t.pixel, 0.007, 10);
    if (detail == 0) return;
    bool oak = (flags & LAYOUT_FLAG_LOBED) != 0;
    bool needles = (flags & LAYOUT_FLAG_NEEDLES) != 0;
    uint code = leafFlags(cluster, needles ? t.index.y : t.index.x);
    bool worn = !needles && (code & 2) != 0;
    Scan scan = needles ? NEEDLES : leafScan(oak, worn);
    uint3 row = uint3(marks[0].extra, marks[1].extra, marks[2].extra);
    // Both of a kite's triangles start at its left. The first is 102 and the second 123.
    float2 a = needles ? sprigUV(1, marks[0]) : leafUV(row.x, false);
    float2 b = (needles ? sprigUV(code, marks[0]) : leafUV(row.y, true)) - a;
    float2 c = (needles ? sprigUV(code == 0 ? 2 : 3, marks[0]) : leafUV(row.z, row.x != row.y)) - a;
    AtlasFrame f;
    if (!atlasFrame(t, b, c, f)) return;
    float2 inset = max(abs(f.dx), abs(f.dy)) + 0.001;
    float2 extent = float2(needles ? 0.25 : 1, 1);
    detail *= 1 - smoothstep(0.045, 0.24, max(inset.x / extent.x, inset.y));
    if (detail == 0) return;
    float2 low = float2(needles ? a.x : 0, 0);
    float3 uv = float3(clamp(a + t.weights.y * b + t.weights.z * c, low + inset, low + extent - inset), scan.layer);
    float4 texel = matColor.SampleGrad(uv, f.dx, f.dy);
    float3 pigment = texel.rgb / scan.mean;
    float2 xy = matNormal.SampleGrad(uv, f.dx, f.dy) * 2 - 1;
    float rough = matSurface.SampleGrad(uv, f.dx, f.dy).x;
    float3 veins = f.right * xy.x + f.up * xy.y;
    if (needles) {
        s.m.normal = normalize(s.m.normal + toPlant(p, veins) * detail);
        s.m.albedo *= lerp(1, pigment, detail);
        s.transmission = lerp(1, 0.87 * texel.a, detail);
        s.m.roughness = lerp(0.84, rough, detail);
        return;
    }
    // Each leaf has its own age, shine and curl. Both of its triangles start at the same corner.
    float3 own = unpackSeed(leafSeed(p.hash, id, t.index.x >> 2));
    // Its halves fold up from the midrib, its margin waves and its tip curls.
    float arch = uv.x - 0.5;
    float rib = 1 - smoothstep(0, lerp(0.12, 0.026, uv.y) + inset.x, abs(arch));
    veins += f.right * (arch * (1.5 + rib * 3.6)) + f.up * (1.1 * abs(arch) * sin(17 * uv.y + 3 * sign(arch)) + (uv.y - 0.35) * (3.4 * own.z - 0.7));
    float tip = smoothstep(0.20, 1, uv.y);
    float3 tint = worn ? float3(1.22, 0.96, 0.79) : float3(1.07, 1.02, 0.92);
    pigment *= lerp(float3(0.86, 0.94, 1.0), tint, tip);
    s.m.normal = normalize(s.m.normal + toPlant(p, veins) * (0.78 * detail));
    s.m.albedo *= lerp(1.0, pigment, detail);
    float thin = texel.a / scan.mid * (0.90 + 0.28 * tip + 0.32 * abs(arch) - 0.18 * rib);
    s.m.albedo *= lerp(1, lerp(float3(0.72, 0.80, 0.86), float3(1.22, 1.10, 0.80), own.x), detail);
    float2 fleck = noiseVolume.SampleLevel(float3(uv.xy * float2(0.9, 1.5) + own.yz * 7, own.x), log2(1 + 64 * max(inset.x, inset.y))).xy - GRAIN;
    float rust = smoothstep(0.16, 0.30, fleck.x + 0.5 * fleck.y + 0.8 * (own.y - 0.93) + 0.22 * smoothstep(0.24, 0.5, abs(arch)));
    // Rust spreads in from its margin, and dust lies in its folds.
    s.m.albedo = lerp(s.m.albedo, luma(s.m.albedo) * float3(1.36, 0.95, 0.50), 0.8 * rust * detail);
    float dust = (1 - own.x) * smoothstep(-0.05, 0.25, fleck.y - 0.3 * fleck.x + 0.10 * rib);
    s.m.albedo = lerp(s.m.albedo, float3(0.150, 0.138, 0.108), 0.28 * dust * detail);
    s.transmission = lerp(1, thin * (1 - 0.6 * rust), detail);
    s.m.roughness = lerp(0.52, max(0.42 + 0.26 * own.y + 0.3 * dust, rough), detail);
}

uint packedUV(Cluster c, uint local) {
    Corner pair = corners[c.first + clusterSize(c) + (local >> 1)];
    return (local & 1) != 0 ? pair.shade : pair.place;
}

float3 reedUV(Cluster c, uint local) {
    uint word = packedUV(c, local);
    uint n = LAYOUT_RIBBON_BITS;
    return float3(bits(word, 0, n), bits(word, n, n), bits(word, 2 * n, n)) / ((1 << n) - 1);
}

// The turn around the limb, then the arc length along it and its girth in model heights.
float3 barkUV(Cluster c, uint local) {
    uint word = packedUV(c, local);
    float girth = share(word, LAYOUT_BARK_GIRTH_SHIFT, LAYOUT_BARK_GIRTH_BITS);
    return float3(bits(word, 0, LAYOUT_BARK_TURN_BITS) / float(1 << LAYOUT_BARK_TURN_BITS),
                  share(word, LAYOUT_BARK_ARC_SHIFT, LAYOUT_BARK_ARC_BITS) * LAYOUT_BARK_ARC_SPAN,
                  girth * girth * LAYOUT_BARK_GIRTH_SPAN);
}

bool birch(Instance p) {
    return p.variant / VARIANTS == SPECIES_SILVER_BIRCH;
}

// White paper clothes its stem and the thick of its limbs. Its twigs, which sway, are dark.
float3 birchWood(float3 paper, float sway) {
    return lerp(float3(0.080, 0.056, 0.047), paper, smoothstep(0.26, 0.10, sway));
}

// Its bark stays smooth and grey for life.
bool beech(Instance p) {
    return p.variant / VARIANTS == SPECIES_FOREST_BEECH;
}

bool redwood(Instance p) {
    return p.variant / VARIANTS == SPECIES_REDWOOD;
}

float barkDetail(float pixel, Instance p) {
    if (redwood(p)) return detailWeight(pixel, 0.12, 140, 0.57);
    if (p.form == Form.fallenLog) return detailWeight(pixel, 0.024, 26, 0.52);
    return detailWeight(pixel, 0.013, 15, 0.63);
}

float2 barkMetres(float girth, float height) { return float2(girth, -height * lerp(0.82, 1, smoothstep(0.08, 0.62, girth))); }

void branchFrame(inout PlantSurface s, Instance p, Cluster cluster, Facet t) {
    float3 a = barkUV(cluster, t.index.x);
    float girth = a.z * p.height;
    if (girth < max(0.014, 12 * t.pixel)) return;
    float2 b = barkUV(cluster, t.index.y).xy - a.xy;
    float2 c = barkUV(cluster, t.index.z).xy - a.xy;
    b.x -= round(b.x);
    c.x -= round(c.x);
    // Measure the scan footprint on the actual tapered limb, including forks.
    float2 metres = barkMetres(girth, p.height);
    AtlasFrame f;
    if (!atlasFrame(t, b * metres, c * metres, f)) return;
    // Keep a continuous wrap through the fork. Only the measured local
    // circumference decides where thick cork gives way to young bark.
    float circumference = length(t.ab * c.y - t.ac * b.y) / abs(b.x * c.y - b.y * c.x);
    Limb limb = { (a.xy + t.weights.y * b + t.weights.z * c) * metres, f.dx, f.dy, girth, circumference, toPlant(p, f.up) };
    s.limb = limb;
}

// Stems dry from the tip of a bulrush blade, between its ribs.
float3 reedBlade(Cluster c, Facet t, PlantColours colours, float3 albedo, float height) {
    float3 uv = reedUV(c, t.index.x) * t.weights.x + reedUV(c, t.index.y) * t.weights.y
              + reedUV(c, t.index.z) * t.weights.z;
    if (uv.z <= 0) return albedo;
    float u = 2 * uv.x - 1;
    float striae = 0.5 + 0.5 * cos(PI * (7 * u + 0.4 * uv.y));
    float detail = 1 - smoothstep(0.0006, 0.0025, t.pixel / height);
    float rib = 1 - smoothstep(0, 0.21, abs(u));
    float dry = smoothstep(-0.17, 0.14, uv.y - uv.z + 0.1 * u * u + 0.06 * striae * detail);
    return lerp(colours.leaf, colours.shoot, dry) * (0.88 + 0.22 * u * u + detail * (0.2 * striae + 0.28 * rib));
}

PlantSurface triangleSurface<let rock : bool>(Instance p, Variant v, Cluster c, uint2 id, Shading x, PlantColours colours,
                                             out float motion) {
    bool blade = !rock && idOpened(id) == OPENED_LEAF;
    bool leaflet = !rock && idOpened(id) == OPENED_LEAFLET;
    bool snow = !rock && (c.counts & LAYOUT_CLUSTER_SPRIG) != 0 && idElement(id) >= DRIFT_FIRST;
    if (!rock && idOpened(id) != 0 && !blade && !leaflet && idOpened(id) != DICED) return needleSurface(p, v, c, id, x, colours, motion);
    Facet t;
    float3 place = x.at;
    if (blade) {
        // The open blade is shaded as the place on its kite that it rose from.
        uint leaf = idElement(id);
        Lamina l = laminaAt(p, v, c, idCluster(id), leaf);
        float2 uv = scanPlace(l, x.at);
        place = onKite(l, uv);
        t.index = 4 * leaf + (uv.y < WAIST ? uint3(0, 1, 2) : uint3(0, 2, 3));
    } else if (snow) t.index = driftFace((idElement(id) - DRIFT_FIRST) % DRIFT_FACES);
    else t.index = cornersOf(c, idElement(id));
    t.view = x.view;
    t.pixel = x.pixel;
    bool leafy = !rock && (c.counts & LAYOUT_CLUSTER_LEAF) != 0;
    Kite kite = (Kite)0;
    if (leafy) kite = kiteOf(c, snow ? 4 * ((idElement(id) - DRIFT_FIRST) / DRIFT_FACES) : t.index.x >> 2);
    Vertex marks[3];
    float3 at[3];
    [unroll] for (uint n = 0; n < 3; n++) {
        if (snow) marks[n] = driftCorner(kite, t.index[n]);
        else if (leafy) marks[n] = kiteCorner(kite, t.index[n] & 3);
        else marks[n] = cornerOf(c, t.index[n]);
        at[n] = cornerAt(p, v, marks[n], g.time);
    }
    float3 nod[3] = { 0, 0, 0 }; // How far from here the drops on it had the leaf in the frame before.
    if (leafy && (v.flags & LAYOUT_FLAG_NEEDLES) == 0) {
        float2 angle = nodOf(p.hash, idCluster(id), t.index.x, at[0]);
        if (any(angle != 0)) {
            float3 foot = cornerAt(p, v, kiteCorner(kite, 1), g.time), tip = cornerAt(p, v, kiteCorner(kite, 3), g.time);
            [unroll] for (uint k = 0; k < 3; k++) {
                float3 before = nodded(at[k], foot, tip, angle.y);
                at[k] = nodded(at[k], foot, tip, angle.x);
                nod[k] = before - at[k];
            }
        }
    }
    float3 a = at[0];
    t.ab = at[1] - a;
    t.ac = at[2] - a;
    if (idOpened(id) == DICED) {
        // Back along the normals to the triangle that it was raised from.
        float3 plane = normalize(cross(t.ab, t.ac));
        [unroll] for (uint k = 0; k < 3; k++) {
            float3 w = triangleWeights(t.ab, t.ac, place - a), out = turned(p, normalize(w.x * marks[0].normal + w.y * marks[1].normal + w.z * marks[2].normal));
            place = x.at - out * (dot(x.at - a, plane) / max(abs(dot(out, plane)), 0.2) * sign(dot(out, plane)));
        }
    }
    t.weights = triangleWeights(t.ab, t.ac, place - a);
    float3 weights = t.weights;
    float pixel = x.pixel;

    motion = 0;
    float sway = 0;
    [unroll] for (int e = 0; e < 3; ++e) sway += weights[e] * marks[e].extra / EXTRA_STEPS;
    if (!rock && birch(p)) colours.bark = birchWood(colours.bark, sway);
    if (!rock && g.timeStep > 0) {
        float3 grid = 0;
        [unroll] for (int i = 0; i < 3; ++i) grid += weights[i] * marks[i].grid;
        if ((v.flags & LAYOUT_FLAG_BROADLEAF) != 0 && (Part)marks[0].part == Part.bark) sway = 0;
        motion = windMotion(x.at, blownFrom(p, v, quad(v.cube).xyz + grid * (v.cube[3] / LAYOUT_CORNER_MAX), sway)
                                  + weights.x * nod[0] + weights.y * nod[1] + weights.z * nod[2]);
    }
    PlantSurface s = (PlantSurface)0;
    s.transmission = s.m.ao = 1;
    s.lift = x.at - place;
    if (idOpened(id) == DICED) s.raised = rock ? stoneRaised(p, sway, length(x.at)) : raisedAt(p, v, barkUV(c, t.index.x).z * p.height, length(x.at));
    [unroll]
    for (int j = 0; j < 3; j++) {
        s.m.normal += weights[j] * marks[j].normal;
        s.light += weights[j] * marks[j].light;
    }
    if (rock) s.load = sway;
    s.m.normal = normalize(s.m.normal);
    Part part = (Part)marks[0].part;
    s.m.albedo = part == Part.bark ? colours.bark : part == Part.leaf ? colours.leaf
               : part == Part.shoot ? colours.shoot : colours.bark * (rock ? 0.62 : 0.7);
    s.leafy = !rock && (part == Part.leaf || part == Part.shoot) ? 1.0 : 0.0;
    s.solid = rock || part == Part.bark;
    s.shoot = part == Part.shoot ? 1.0 : 0.0;
    if (snow) s.load = 1;
    s.mineral = 1;
    bool bladed = part == Part.leaf || (part == Part.shoot && (v.flags & LAYOUT_FLAG_ACCENT_SHOOT) == 0);
    if (leaflet) {
        // A pale rib, a vein to every lobe between bulges, and a tone of its own.
        float3 foot = a + 0.5 * t.ab, along = at[2] - foot;
        float y = dot(x.at - foot, along) / dot(along, along), side = 2 * dot(x.at - foot, t.ab) / dot(t.ab, t.ab);
        float open = detailWeight(pixel, 0.05 * length(along), 6), own = unit8(hash(p.hash ^ t.index.x * 73856093u ^ idCluster(id) * 19349663u));
        float rib = smoothstep(0.16, 0.03, abs(side)), vein = abs(frac(4.5 * (y - 0.10 * abs(side))) - 0.5);
        s.m.albedo *= lerp(1, (0.78 + 0.44 * own) * lerp(0.80 + 0.6 * vein, 1.35, rib), open);
        s.m.normal = normalize(s.m.normal + toPlant(p, normalize(t.ab) * (0.55 * side) + normalize(along) * (0.9 * (vein - 0.25))) * open);
        s.transmission = lerp(1, 1.1 - 0.5 * rib, open);
    }
    if (rock && (v.flags & LAYOUT_FLAG_SCAN) != 0 && pixel < p.height * 0.065) {
        float weight = 1 - smoothstep(0.023, 0.065, pixel / p.height);
        s.facet = abs(normalize(cross(t.ab, t.ac))) * weight;
        scanRock(s, v.flags >> LAYOUT_SCAN_SHIFT, c, t, weight);
    } else if (p.form == Form.bulrush && bladed && (c.counts & LAYOUT_CLUSTER_UV) != 0) {
        s.m.albedo = reedBlade(c, t, colours, s.m.albedo, p.height);
    } else if (!rock && part == Part.bark && (c.counts & LAYOUT_CLUSTER_UV) != 0 && (birch(p) || barkDetail(pixel, p) > 0)) {
        branchFrame(s, p, c, t);
    } else if (leafy && !snow) {
        if ((v.flags & LAYOUT_FLAG_NEEDLES) != 0) {
            // A shoot is brown at its foot, and bears this year's pale needles at its tip.
            static const float ALONG[4] = { 0, 0.36, 0.36, 1 };
            float tip = 0;
            [unroll] for (int k = 0; k < 3; k++) tip += weights[k] * ALONG[leafFlags(c, t.index[k])];
            s.m.albedo = lerp(lerp(colours.bark, s.m.albedo, 0.6) * 0.75, s.m.albedo * float3(1.16, 1.22, 1.04), smoothstep(0, 0.45, tip));
        }
        scanLeaf(s, v.flags, c, idCluster(id), p, marks, t);
    }
    return s;
}

// `merged` is how far a pixel blends the leaves of a crown, where new growth is a light cast over the tops of its boughs.
// `load` is the snow that the boughs of a conifer bear, or negative on another plant, and `view` is in its frame.
PlantSurface voxelSurface(Speck speck, PlantColours colours, bool rock, float load, float merged, float3 view) {
    PlantSurface s = (PlantSurface)0;
    s.transmission = s.m.ao = 1;
    s.m.normal = speck.normal;
    s.shoot = lerp(speck.shoot, 0.25 * smoothstep(0.35, 0.95, speck.light) * (1 - speck.bark), merged);
    s.light = lerp(speck.light, smoothstep(0.08, 0.95, speck.light), 0.7 * merged);
    s.mineral = 1;
    s.load = rock ? speck.extra : 0;
    s.m.albedo = colours.bark * speck.bark + colours.shoot * s.shoot + colours.leaf * saturate(1 - speck.bark - s.shoot);
    s.leafy = rock ? 0.0 : 1.0 - speck.bark;
    if (load >= 0) {
        bool wood = speck.bark > BOLE;
        // From below, a bough hides its load.
        s.load = 0.98 * speck.shoot * heldSnow(speck, load) * smoothstep(-0.6, 0.2, dot(speck.normal, view));
        s.shoot = 0;
        s.leafy = wood ? 0 : 1;
        s.m.albedo = wood ? colours.bark : lerp(colours.leaf, colours.shoot, 0.2);
    }
    return s;
}

// Snow stays on faces that point up.
float snowRetention(float up) {
    return saturate(1.45 * up - 0.15);
}

float3 safeNormal(float3 normal) {
    return normalize(normal + float3(0, 0, 1e-4));
}

// A bark scan wrapped a whole number of times around the limb, in tiles near `tile` metres.
float2 layBark(inout Scan scan, float2 at, float girth, float2 seed, float2 warp, float tile) {
    float spacing = girth / max(1, round(girth / tile));
    float native = LAYOUT_DETAIL_PERIOD / scan.repeats;
    scan.repeats = LAYOUT_DETAIL_PERIOD / spacing;
    scan.relief *= spacing / native;
    return at + seed + warp * (0.027 * spacing);
}

Material barkScan(Limb limb, Scan scan, Footprint f, float2 seed, float2 warp, float3 across, float tile) {
    float2 at = layBark(scan, limb.at, limb.girth, seed, warp, tile);
    return scanAt(scan, f, at, across, cross(f.face, across), limb.dx, limb.dy);
}

// The ropes of a redwood are its bark drawn out.
static const float ROPE = 0.34, ROPE_TILE = 2.9;

// Soft cinnamon ropes of bark, stretched up the bole between deep fissures.
Material fibrousBark(PlantSurface s, Footprint f, float2 seed, float2 warp, float3 across, float pixel) {
    s.limb.at.y *= ROPE;
    s.limb.dx.y *= ROPE;
    s.limb.dy.y *= ROPE;
    Material wood = barkScan(s.limb, OAK_BARK, f, seed, 3 * warp, across, ROPE_TILE);
    float rope = smoothstep(0.10, 0.62, wood.height);
    wood.albedo = luma(wood.albedo) * lerp(float3(0.34, 0.27, 0.24), float3(1.22, 1.20, 1.17), rope);
    wood.ao *= lerp(0.4, 1, rope);
    float close = detailWeight(pixel, 0.013, 18, 0.5);
    if (close > 0) {
        Material fibre = barkScan(s.limb, BARK, f, seed.yx, warp, across, 0.8);
        wood.albedo *= lerp(1, luma(fibre.albedo) * (0.62 + 0.62 * fibre.height), close);
        wood.normal += 0.8 * close * fibre.normal;
        wood.ao *= lerp(1, fibre.ao, close);
    }
    return wood;
}

// Scanned bark on a limb thick enough for cork, with lenticels on young wood and growth on old.
void corkDetail(inout PlantSurface s, Instance p, Variant v, Shading x, float3 trunk, float3 seed, float detail) {
    float pixel = x.pixel;
    float3 face = safeNormal(toPlant(p, s.m.normal));
    Footprint f = pixelFootprint(face, toPlant(p, x.view), pixel, toPlant(p, x.sun));
    f.parallax *= 1 - s.raised;
    float2 bark = grain(float3(trunk.xy, trunk.z * 0.24), 2, pixel);
    bool oak = (v.flags & LAYOUT_FLAG_NEEDLES) == 0;
    float3 across = normalize(cross(s.limb.axis, face) + float3(0, 1e-5, 0));
    Scan scan = oak ? OAK_BARK : BARK;
    bool fibrous = redwood(p);
    Material wood = fibrous ? fibrousBark(s, f, seed.xy, bark - GRAIN, across, pixel)
                  : barkScan(s.limb, scan, f, seed.xy, bark - GRAIN, across, LAYOUT_DETAIL_PERIOD / scan.repeats);
    float young = detailWeight(f.width, 0.0016, 2.5) * (1 - smoothstep(0.14, 0.47, s.limb.circumference));
    if (young > 0) {
        // Transverse lenticels and papery flakes wrap with the branch.
        float2 band = float2(s.limb.at.x / s.limb.girth, s.limb.at.y * 21);
        float4 pore = noiseVolume.SampleLevel(float3(band, (floor(seed.z * 64) + 0.5) / 64), 0);
        float3 chips = granules(trunk * 3, f.width * 3);
        float pale = smoothstep(0.74, 0.93, pore.w + chips.x * 0.21);
        float3 tone = lerp(float3(0.93, 0.76, 0.62), float3(2.38, 2.25, 2.12), pale);
        wood.albedo *= lerp(1, tone * (1 + 0.91 * chips.y + 0.49 * chips.z), young);
        wood.normal += (across * chips.x + s.limb.axis * (chips.y + pore.w - 0.5)) * (0.37 * young);
    }
    if (oak) {
        float fissure = smoothstep(0.17, 0.54, wood.height);
        float3 patina = lerp(float3(0.70, 0.63, 0.57), float3(1.31, 1.40, 1.46),
                             smoothstep(0.30, 0.64, bark.x));
        wood.albedo *= patina * (0.51 + 0.72 * fissure);
    } else if (!fibrous) {
        float flakes = smoothstep(0.28, 0.63, wood.height);
        wood.albedo *= lerp(float3(0.46, 0.32, 0.25), float3(1.29, 1.38, 1.42), flakes);
    }
    wood = finishScan(wood, s.m.albedo, face, oak ? 1.22 : 1.38);
    wood.normal = turned(p, wood.normal);
    s.m = mixMaterial(s.m, wood, detail);
    if (looks[TINTS + p.tintId].ground.mossLoss < 1) {
        float2 spots = grain(trunk, 0.32, pixel);
        float growth = smoothstep(0.21, 0.52, wood.height), shaded = dot(s.m.normal.xy, shadeward(x.at.xy));
        float damp = saturate(0.48 + 0.36 * shaded + 0.25 * s.m.normal.z + 0.32 * float(p.form == Form.fallenLog));
        float speck = grain(trunk, 0.063, pixel).x;
        float lichen = smoothstep(0.61, 0.70, spots.x * 0.56 + bark.x * 0.32 + 0.12 * damp + 0.18 * (speck - 0.5));
        // Moss creeps up from the wet foot, over the upper sides and out of the furrows.
        float wet = smoothstep(1.9, 0, x.at.z - p.foot.z) * lerp(0.34, 1, smoothstep(-0.1, 0.75, s.m.normal.z));
        float moss = smoothstep(0.46, 0.72, 0.52 * wet + 0.8 * (bark.y - GRAIN.y) + 0.6 * (spots.y - GRAIN.y)
                                          + 0.34 * (0.5 - wood.height) + 0.3 * (speck - 0.5) + 0.08 * shaded);
        float3 crust = float3(0.18, 0.19, 0.13) * (0.36 + speck) + s.m.albedo * 0.75;
        s.m.albedo = lerp(s.m.albedo, crust, detail * lichen * growth);
        s.m.albedo = lerp(s.m.albedo, float3(0.066, 0.076, 0.033) * (0.55 + 0.9 * speck), 0.8 * detail * moss);
    }
}

// How much of the pixel is dark with dashes across a stem, one in some of its cells of `cell` metres and none longer or thicker
// than `size`. Their ends hang.
float dashes(Limb limb, float2 cell, float2 size, float hang, float share, uint seed) {
    float2 at = limb.at / float2(limb.girth, cell.y);
    seed = hash(seed ^ uint(int(floor(at.y))) * 73856093u);
    at.x = frac(at.x + unit8(seed)) * max(1, floor(limb.girth / cell.x));
    float3 own = unpackSeed(hash(seed ^ uint(at.x) * 19349663u)), more = frac(7 * own);
    if (own.z > share) return 0;
    float2 off = (frac(at) - 0.5) * cell - (own.xy - 0.5) * (cell - size);
    float along = abs(off.x) / (0.5 * size.x * (0.35 + 0.65 * more.x)), high = 0.5 * size.y * (0.4 + 0.6 * more.y) * saturate(1 - along * along);
    float wide = max(length(float2(limb.dx.y, limb.dy.y)), 1e-5), y = off.y - hang * abs(off.x);
    return saturate((min(y + 0.5 * wide, high) - max(y - 0.5 * wide, -high)) / wide);
}

// A birch peels around its stem, breathes through pores that lie across it and bears a dark brow over each limb that it lost.
// Black cork climbs from the foot of an old one. Returns the share of that cork.
float birchBark(inout PlantSurface s, Instance p, Shading x) {
    float3 own = unpackSeed(p.hash);
    float climb = (x.at.z - p.foot.z) / (0.15 + 1.6 * own.x * smoothstep(8, 18, p.height)), dark = 0.12;
    float3 paper = 0.94;
    if (s.limb.girth > 0) {
        float2 at = s.limb.at / float2(s.limb.girth, 1);
        climb += 1.8 * (noiseVolume.SampleLevel(float3(2 * at.x, 0.35 * at.y, own.y), 0).z - 0.5);
        // Each turn of the noise winds on to other noise.
        float2 wind = at.y * float2(0.7, 1.3) + own.zx;
        float2 sheet = noiseVolume.SampleLevel(float3(at.x + wind.x, 6 * at.y, wind.y), max(0, log2(384 * x.pixel))).xz;
        float fibre = noiseVolume.SampleLevel(float3(2 * at.x + wind.y, 47 * at.y, wind.x), max(0, log2(3000 * x.pixel))).z;
        paper = lerp(1.04, float3(0.99, 0.88, 0.78), smoothstep(0.53, 0.60, sheet.x)) * (0.50 + 0.44 * sheet.y + 0.44 * fibre);
        dark = max(dashes(s.limb, float2(0.075, 0.021), float2(0.055, 0.0028), 0, 0.7, p.hash),
                   dashes(s.limb, float2(0.40, 0.42), float2(0.34, 0.085), 0.30, 0.55, p.hash + 1));
    }
    float cork = smoothstep(1.2, 0.8, climb);
    s.m.albedo = lerp(s.m.albedo * lerp(paper, 0.15, dark), float3(0.080, 0.070, 0.061), cork);
    return cork;
}

void woodDetail<let crown : bool>(inout PlantSurface s, Instance p, Variant v, Shading x) {
    float pixel = x.pixel;
    float detail = crown ? 0 : barkDetail(pixel, p);
    float3 seed = unpackSeed(p.hash) * 3;
    float3 trunk = toPlant(p, x.at - s.lift - p.foot) + seed;
    float corky = birch(p) ? birchBark(s, p, x) : 1;
    if (p.size <= Size.canopy) {
        float ridge = s.light - 0.5;
        bool broad = (v.flags & LAYOUT_FLAG_BROADLEAF) != 0;
        float3 plate = broad ? 1.12 : float3(0.86, 0.94, 0.97);
        s.m.albedo *= max(0.23, plate + ridge * lerp(1.26, 0.38, detail));
        // Ridges as fine as the pixel stand between dark furrows, and lichen greys the bole in patches.
        float ridged = birch(p) ? 0 : detailWeight(pixel, 0.3, 320) * (1 - detail) * (beech(p) ? 0.3 : 1);
        if (ridged > 0) {
            float2 ridges = speckle(trunk * float3(1, 1, redwood(p) ? 0.05 : 0.2), pixel);
            float grey = smoothstep(-0.06, 0.12, grain(trunk, 4, pixel).x - GRAIN.x + 0.5 * ridges.y);
            float3 lichen = lerp(s.m.albedo, luma(s.m.albedo) * float3(1.10, 1.14, 0.98), 0.7 * grey);
            float furrow = smoothstep(0.02, -0.18, ridges.x);
            s.m.albedo = lerp(s.m.albedo, lichen * lerp(1.12, 0.55, furrow), ridged);
            s.m.normal += turned(p, float3(ridges, 0)) * (1.8 * ridged);
            s.m.ao *= 1 - 0.4 * furrow * ridged;
        }
    }
    if (detail <= 0) return;
    if (p.form == Form.bulrush) {
        float3 tuft = granules(trunk, pixel);
        float fuzz = pow(1 - saturate(abs(dot(s.m.normal, x.view))), 3);
        float3 velvet = float3(0.92, 0.82, 0.78) * (1 + 0.88 * tuft.z + 1.34 * tuft.y);
        s.m.albedo *= lerp(1, velvet + fuzz * float3(0.7, 0.9, 1.0), detail);
        s.m.roughness = 0.95;
        return;
    }
    float thick = smoothstep(0.014, 0.086, s.limb.circumference) * smoothstep(12, 32, s.limb.circumference / pixel), cork = thick * corky;
    if (thick < 1) {
        float stem = (1 - thick) * detail;
        float2 fleck = grain(trunk, 0.059, pixel) - GRAIN;
        // Long fibres in the skin, and pale pores.
        float2 fibre = grain(trunk * float3(1, 1, 0.22), 0.03, pixel) - GRAIN;
        s.m.albedo *= lerp(1, float3(0.98, 1.02, 0.90) * exp2(3 * fleck.x + 3.7 * fibre.x) * lerp(1, 1.5, smoothstep(0.16, 0.24, fibre.y)), stem);
        s.m.roughness = lerp(s.m.roughness, 0.64 + 0.25 * fleck.y, stem);
        s.m.normal += turned(p, float3(fleck + 1.6 * fibre, 0)) * (0.42 * stem);
    }
    if (cork * detail > 0) corkDetail(s, p, v, x, trunk, seed, detail * cork);
}

void needleDetail(inout PlantSurface s, Shading x) {
    float detail = detailWeight(x.pixel, 0.015, 22);
    if (detail <= 0) return;
    float3 local = localAt(x.at);
    float2 leaf = grain(local, 2, x.pixel);
    float2 veins = grain(local, 0.25, x.pixel);
    s.m.albedo *= lerp(1, (0.84 + 0.32 * leaf.x) * (0.90 + 0.20 * veins.y), detail);
    s.m.normal += float3(veins - GRAIN, (leaf.y - GRAIN.y) * 0.5) * (0.24 * detail);
}

// Shade baked into a mesh keeps some light in its deepest folds.
float bakedLight(float light) {
    return 0.21 + 0.79 * light;
}

float3 foliageRadiance(PlantSurface s, float3 normal, Shading x, Light light, float3 bounce, bool accent, float resolved) {
    float3 view = x.view;
    float side = dot(normal, view) < 0 ? -1 : 1;
    normal *= side;
    float rim = pow(1 - saturate(dot(normal, view)), 4);
    Foliage leaf;
    leaf.scatterTint = accent ? float3(1.12, 1.05, 1.08) : LEAF_SCATTER;
    leaf.wrapBias = lerp(0.16, 0.32, resolved);
    leaf.transmission = s.leafy * s.transmission * lerp(0.52, 0.85, resolved);
    leaf.order = lerp(0.55, 1, resolved);
    leaf.through = s.leafy * s.transmission * 0.4 * (1 - resolved);
    // Seen edge on, its wax mirrors the sky.
    leaf.gloss = s.leafy * lerp(0.014, side < 0 ? 0 : 0.10 * rim, resolved);
    leaf.roughness = s.m.roughness;
    // Close to, water on a leaf stands in beads and leaves the wax between them dry.
    leaf.film = s.m.film * lerp(0.22, 1, smoothstep(0.0004, 0.003, x.pixel));
    // A whole crown scatters the shine that one leaf mirrors. Its underside has no wax.
    leaf.specular = lerp(0.027, side < 0 ? 0.06 : 0.20, resolved);
    leaf.rim = s.leafy * rim * 0.036;
    // The sun map resolves individual leaf gaps near the camera. Farther
    // away, the baked crown exposure estimates the missing layers.
    // With the sun behind the viewer, what is in view is what the sun reaches.
    float hotspot = pow(0.5 + 0.5 * dot(view, x.toSun), 3);
    leaf.directAO = lerp(pow(s.light, 1.4 - 0.9 * hotspot), 1, resolved) * (1 - s.m.sunOcclusion);
    // The shade of its neighbours already covers what the crown hides from a far one.
    leaf.skyAO = lerp(lerp(1, bakedLight(s.light), 0.6), bakedLight(s.light), resolved) * s.m.ao;
    float3 colour = shadeFoliage(s.m.albedo, s.m.normal * side, normal, x, light, leaf, bounce);
    if (accent && s.shoot > 0.2) colour += s.m.albedo * s.shoot * 0.055 * (light.sky + light.sun * 0.15);
    return colour;
}

// Beyond its triangles, a crown without snow is lit on top of its boughs, black beneath, and shows brown wood and
// dead twigs inside. `local` is in tree heights.
void boughTiers(inout PlantSurface s, Instance p, float3 local, float reach, float3 view, float pixel) {
    float3 r = unpackSeed(p.hash);
    float hold = 0.55 + 0.4 * r.y;
    // Metres between tiers. Twice as deep a tier stands for two that a pixel would blur.
    float spacing = clamp(p.height / (2 * lerp(6, 9, r.y)), 0.4, 3.2);
    spacing *= exp2(max(0, ceil(log2(3 * pixel / spacing))));
    // Each bough of a whorl hangs at its own height and droops outwards.
    float out = length(local.xy) * p.height / spacing, z = local.z * p.height / spacing;
    float turn = atan2(local.y, local.x);
    float around = turn * (4 / PI) + 8 * r.x + 0.5 * sin(1.3 * z) + 0.35 * sin(3 * turn + 9 * r.y);
    int bough = int(floor(around));
    float hang = unpackSeed(hash(p.hash + bough * 7 + 40)).x;
    float phase = z + (0.45 + 0.3 * r.z) * out + 0.38 * hang + 0.6 * abs(frac(around) - 0.5)
                + 0.9 * (grain(local * p.height, 0.5, pixel).x - GRAIN.x);
    float3 own = unpackSeed(hash(p.hash ^ uint(int(floor(phase)) * 31 + bough * 977)));
    float foot = 0.93 - 0.46 * hold * (0.7 + 0.6 * own.y) - 0.24 * view.z - 0.16 * (s.light - 0.5);
    float tier = frac(phase), soft = 0.05 + 0.5 * pixel / spacing;
    float top = smoothstep(foot - soft, foot + soft, tier) * smoothstep(1, 1 - 2 * soft, tier) * step(0.06, own.z);
    // How far the shade of the tier above has lifted, towards the edge of the bough.
    float clear = smoothstep(0.1 * foot, foot, tier);
    // Close to, the needles shade each other.
    float drawn = smoothstep(0.007, 0.022, pixel);
    float lit = saturate(top + 0.30 * clear);
    float outer = length(local.xy) / max(reach * (1.04 - local.z), 0.01);
    float inside = 1 - smoothstep(0.20, 0.62, outer);
    s.m.albedo = lerp(s.m.albedo, float3(0.078, 0.058, 0.043), 0.65 * drawn * inside * (1 - lit));
    // The outermost shoots are the youngest, and no two boughs are of one green.
    float3 green = lerp(1, float3(1.22, 1.26, 1.04), smoothstep(0.55, 1.0, outer)) * (0.82 + 0.36 * own.x);
    s.m.albedo *= lerp(1, lerp(0.86, 1.14, lit) * green, drawn);
    s.m.ao *= lerp(1, lerp(0.34, 1, lit), drawn);
    s.m.sunOcclusion = max(s.m.sunOcclusion, 0.72 * drawn * (1 - lit));
}

// The triangle or voxel that a visibility id names, with its packed wind motion.
PlantSurface plantSurface<let rock : bool, let crown : bool>(Instance p, Variant v, uint2 id, Shading x,
                                                            out float motion) {
    Cluster c = (Cluster)0;
    if (idCluster(id) != PICTURED) c = clusters[v.first + idCluster(id)];
    PlantColours colours = plantColours(p, v, rock);
    PlantSurface s;
    if (!rock && idCluster(id) == PICTURED) {
        s = viewSurface(p, v, idElement(id), x.at, x.pixel, colours);
        motion = 0;
    } else if (!crown && triangleCount(c) > 0) {
        s = triangleSurface<rock>(p, v, c, id, x, colours, motion);
    } else {
        Speck speck = unpackVoxel(voxels[c.first + idElement(id)]);
        bool leaves = (v.flags & (LAYOUT_FLAG_BROADLEAF | LAYOUT_FLAG_ACCENT_SHOOT)) == LAYOUT_FLAG_BROADLEAF;
        float load = (v.flags & LAYOUT_FLAG_NEEDLES) != 0 ? boughLoad(p) : -1;
        if (!rock && birch(p)) colours.bark = birchWood(colours.bark, speck.extra);
        s = voxelSurface(speck, colours, rock, load, leaves ? smoothstep(0.015, 0.09, x.pixel) : 0, toPlant(p, x.view));
        s.twigs = leaves && (c.counts & LAYOUT_CLUSTER_WOOD) == 0 && fallen(p.hash, idCluster(id), leafage(p).shed);
        if (s.twigs) {
            s.m.albedo = TWIGS;
            s.leafy = 0;
        }
        uint species = p.variant / VARIANTS;
        if (!rock && (v.flags & LAYOUT_FLAG_BROADLEAF) != 0 && p.size <= Size.midstory) {
            // Where a pixel holds many leaves, the dome of the crown shades more than the lie of each.
            float tall = v.extent[2] - v.extent[1];
            float3 dome = (toModel(p, v, x.at - p.foot) - float3(0, 0, v.extent[1] + 0.6 * tall)) / float3(v.extent[0], v.extent[0], 0.4 * tall);
            float afar = smoothstep(0.03, 0.15, x.pixel);
            s.m.normal = lerp(s.m.normal, normalize(dome), s.twigs ? 0.8 : 0.45 * afar);
            float lit = smoothstep(-0.4, 0.8, dome.z) * smoothstep(1.5, 0.6, length(dome.xy));
            s.light = lerp(s.light, lerp(0.18, 0.95, lit), 0.65 * afar);
            if (leaves) {
                // Little light comes through a whole crown, and its flanks lie in its own shade.
                s.transmission *= lerp(1, 0.6, afar);
                s.m.albedo *= lerp(1, lerp(0.60, 0.92, lit) * float3(1, 0.95, 0.86), afar);
            }
        }
        if (p.form == Form.bulrush || p.form == Form.lushGrass || species == SPECIES_STEPPE_TUSSOCK || species == SPECIES_TUFTED_SEDGE) {
            // Tall blades shade all but their tips and seed heads, which are too few to colour the whole.
            float bed = smoothstep(0.015, 0.05, x.pixel);
            s.m.albedo = lerp(s.m.albedo, colours.leaf, 0.85 * bed);
            s.light *= 1 - 0.45 * bed;
        }
        motion = !rock && g.timeStep > 0 && length(x.at) < 200 ? windMotion(x.at, blownFrom(p, v, latticeAt(c, speck), speck.extra)) : 0;
    }
    // Apply the inverse scale of the crown to pictures and geometry alike. Preserve a voxel's normal length.
    if (!rock && (v.flags & (LAYOUT_FLAG_NEEDLES | LAYOUT_FLAG_BROADLEAF)) != 0) {
        float3 n = s.m.normal;
        n.z *= spreadOf(p, v);
        s.m.normal = n * sqrt(dot(s.m.normal, s.m.normal) / max(dot(n, n), 1e-12));
    }
    s.m.normal = turned(p, s.m.normal);
    s.m.height = 0.5;
    // The needles of a spray face every way, and scatter what one leaf mirrors.
    bool glossy = (v.flags & LAYOUT_FLAG_NEEDLES) == 0;
    if (s.m.roughness == 0) s.m.roughness = lerp(0.84, glossy ? 0.52 : 0.84, s.leafy);
    return s;
}

// Cap a stone with drifted powder, or dust a plant. Returns the final cover.
float snowCap<let rock : bool>(inout Material m, Shading x, float3 face, float snow) {
    if (rock && snow > 0) {
        float3 local = localAt(x.at), world = worldAt(x.at);
        GroundUV uv = groundUV(local, grain(world, 32, x.pixel), grain(local, 8, x.pixel));
        Material cap = powder(x, pixelFootprint(face, x), uv, local);
        snow = snowEdge(snow, m.height, cap.height);
        // The join with the ground still follows the relief of the stone.
        cap.height = m.height;
        m = mixMaterial(m, cap, snow);
    } else {
        m.albedo = lerp(m.albedo, SNOW, snow);
        m.roughness = lerp(m.roughness, 0.55, snow);
    }
    return snow;
}

// Radiance and scene alpha of a plant or stone pixel.
float4 plantRadiance<let rock : bool, let crown : bool>(uint2 id, Shading x, float2 screen, View ray, float contactLight, Ambient ambient) {
    Instance p = placedAt(surfaceInstance(id));
    Variant v = variants[p.variant];
    float3 at = x.at;
    float pixel = x.pixel;
    Setting site;
    PlantSurface s = plantSurface<rock, crown>(p, v, id, x, site.tag);
    lookAround(screen, ray, at, !rock && !s.solid);
    // The horizon search takes a leaf or a twig for a wall. Light gets round and through it, but not through a crown.
    if (!rock) ambient.visibility = lerp(1, ambient.visibility, lerp(0.65, 1, smoothstep(0.06, 0.3, pixel)));
    Forest wood = nearbyForest(at.xy);
    bool needles = !rock && (v.flags & LAYOUT_FLAG_NEEDLES) != 0;
    float facing = s.m.normal.z;
    if (!rock && p.size <= Size.midstory) {
        // A picture holds the shape of the crown, but cannot know the shade of its neighbours.
        bool pictured = idCluster(id) == PICTURED;
        float round = needles ? smoothstep(0.02, 0.14, pixel) : smoothstep(0.012, 0.08, pixel);
        float3 crownAt = (at - p.foot) / p.height;
        if (!pictured && s.leafy > 0) {
            float3 outward = needles ? float3(crownAt.xy / (length(crownAt.xy) + 0.01), 0.30 + 0.5 * crownAt.z)
                                     : (crownAt - float3(0, 0, 0.62)) * float3(2.6, 2.6, 2.9);
            s.m.normal = lerp(s.m.normal, normalize(outward + 1e-4), 0.46 * (1 - s.load) * round);
            // The cells of a crown give its boughs their shape. Its leaves turn every way on the scale of the pixel,
            // and between some of them it is dark. Snow lies smooth over them.
            float2 leaves = (1 - s.load) * smoothstep(0.008, 0.03, pixel) * speckle(localAt(at), pixel);
            s.m.normal += (needles ? 0.8 : 2.2) * float3(leaves, -0.5 * (leaves.x + leaves.y));
            float gap = smoothstep(0.08, 0.30, leaves.y);
            s.m.ao *= (1 + 0.9 * leaves.x) * (1 - 0.45 * gap);
            s.m.sunOcclusion = max(s.m.sunOcclusion, 0.5 * gap);
        }
        // The boughs of a conifer shade its stem all the way up from the lowest.
        else if (!pictured && needles) s.m.sunOcclusion = max(s.m.sunOcclusion, 0.9 * smoothstep(0.22, 0.45, crownAt.z));
        float skirt = s_around.weight > 0 ? 0 : round * wood.density * (needles ? smoothstep(0.80, 0.32, crownAt.z) : smoothstep(0.90, 0.46, crownAt.z));
        s.m.ao *= 1 - 0.72 * skirt;
        s.light *= 1 - 0.55 * skirt;
    }
    bool scanned = rock && (v.flags & LAYOUT_FLAG_SCAN) != 0;
    bool outcrop = scanned || p.form == Form.cliff || p.form == Form.stack;
    bool grounded = rock && (outcrop || looseStone(p));
    float resolved = rock || crown ? 0 : detailWeight(pixel, 0.025, 34);
    // The boughs of a conifer under snow shade each other, and leave it a bright side and a dark one.
    float laden = needles ? boughLoad(p) : 0, deep = laden > 0 ? 0.03 : 0.15;
    float bias = (rock ? (grounded ? 0 : 0.05) : lerp(0.012, deep, s.leafy)) * p.height;
    // It stirs in the wind between the drawing of the map and of the frame.
    bias = lerp(bias, min(0.025, 0.008 * p.height), resolved);
    float beyond;
    // A leaf or limb that the sun map resolves would shade itself through its coarse texels.
    float3 lifted = rock ? s.m.normal : s.m.normal * (dot(s.m.normal, x.toSun) < 0 ? -resolved : resolved);
    // The maps hold the surface as it is stored, so a fissure in it looks up from its rim.
    float3 rim = dot(s.lift, s.m.normal) < 0 ? at - s.lift : at;
    float shadow = sunlit(rim, lifted, bias, beyond);
    if (!rock && !mapped(at, beyond)) wood = shading(wood, at, kindsOf(at, looks[TINTS + p.tintId].ground.needles, looks[TINTS + p.tintId].ground.sheds));
    float direct = sunAmong(rock ? (Forest)0 : wood, at, at.z - p.foot.z, min(2 * pixel, p.height), shadow, beyond, x.view) * contactLight * (crown ? 1 : grassSun(at));
    site.open = openAt(p.spot, p.layer);
    if (direct > 0 && (outcrop || site.open > 0) && x.toSun.z > 0) x.sun = x.toSun;

    Climate climate = climateAt(at.xy, g.eye.z + at.z);
    float3 face = safeNormal(s.m.normal);
    Shares cover = groundTexel(int2(p.spot + 0.5) + HALO, p.layer);
    float retention = 0;
    if (rock) {
        Shading stored = x;
        stored.at -= s.lift;
        rockDetail(s, p, stored, rockMoisture(climate, looks[zoneOf(p.tintId)].ground, cover.damp), perennialSnow(climate.chill), cover.salt);
        if (scanned) {
            // Keep the atlas normal out of the deposition and projection frames.
            s.m.normal = normalize(s.m.normal + s.relief - face * dot(face, s.relief));
            s.m.albedo *= lerp(s.mineral, luma(s.mineral), 0.64 * frost(climate.temperature));
            s.m.ao *= lerp(0.32, 1, s.light);
            // The occlusion already holds that shade. Cold rock takes it once.
            s.light = lerp(bakedLight(s.light), 1, perennialSnow(climate.chill));
        }
    } else {
        if (s.leafy < 0.5) {
            if (s.load < 0.5 && !s.twigs) woodDetail<crown>(s, p, v, x);
        } else if (!crown && (v.flags & LAYOUT_FLAG_BROADLEAF) == 0) needleDetail(s, x);
        retention = s.twigs ? snowOnTwigs(x.view) : snowRetention(s.m.normal.z) * saturate(s.light * 1.2);
        if ((v.flags & LAYOUT_FLAG_NEEDLES) != 0) {
            // The load lies along the twigs. A little of it dusts the needles that see the sky.
            float2 dust = 0.6 * (grain(localAt(at), 1, pixel) - GRAIN) + 0.6 * (grain(localAt(at), 0.125, pixel) - GRAIN);
            retention = s.load < 1 ? 0.12 * laden * s.leafy * smoothstep(0.30, 0.85, s.light + dust.x + dust.y) : 1;
            // Snow that fell through the branches lies in lumps.
            if (s.load == 1 && pixel < 0.12) {
                float2 lump = 0.7 * (grain(localAt(at), 1, pixel) - GRAIN) + 0.5 * (grain(localAt(at), 0.25, pixel) - GRAIN) + 0.4 * (grain(localAt(at), 0.06, pixel) - GRAIN);
                s.m.normal = normalize(s.m.normal + float3(lump, 0.5 * (lump.x + lump.y)) * smoothstep(0.12, 0.05, pixel) * 1.6);
            }
            // Hardened against the cold, they turn dark and dull.
            float winter = perennialSnow(climate.chill);
            s.m.albedo = lerp(s.m.albedo, lerp(s.m.albedo, luma(s.m.albedo), 0.12) * float3(0.38, 0.43, 0.34), winter);
        }
    }

    float chill = climate.chill;
    if (rock && chill < 0.4) chill += TEMPERATURE_JITTER * (grain(worldAt(at), 2048, pixel).x - GRAIN.x);
    float cold = perennialSnow(chill);
    Precipitation fall = precipitation(at.xy, climate);
    float accumulation = max(settled(fall.snow), cold);
    if (needles && s.leafy > 0.5 && accumulation == 0) {
        // Needles are thick, and pass on little of the light that strikes them.
        float merged = smoothstep(0.007, 0.022, pixel);
        s.transmission *= lerp(1, 0.4, merged);
        s.m.albedo *= lerp(1, 0.92, merged);
        if (p.variant / VARIANTS == SPECIES_ALPINE_PINE) {
            // A pine bears its needles in tufts, each a dome over its own shade.
            float lit = smoothstep(-0.45, 0.75, facing + 0.5 * (s.light - 0.5));
            s.m.ao *= lerp(1, lerp(0.25, 1, lit), merged);
            s.m.albedo *= lerp(0.74, 1.08, lit);
        } else boughTiers(s, p, toModel(p, v, at - p.foot), v.extent[0], x.view, pixel);
    }
    if (rock) site.snow = accumulation > 0 ? stoneSnow(s.m, x, face, s.load, s.shelf, p.height, accumulation) : 0;
    else if (s.load == 1) site.snow = snowCap<true>(s.m, x, face, accumulation);
    else site.snow = snowCap<false>(s.m, x, face, accumulation * retention);
    s.light = lerp(s.light, max(s.light, 0.9), rock ? site.snow : 0);
    bool bark = !rock && s.leafy == 0;
    // Its fissures hide most of the sky that a smooth skin would mirror.
    if (bark) s.m.roughness = max(s.m.roughness, 0.95);
    s.leafy *= 1 - site.snow;

    float contact = 0;
    float rain = fall.wet * (1 - site.snow) * saturate(0.76 + 0.31 * face.z);
    if (grounded) {
        contact = stoneContact(s, site, x, face, rain, p.height, wood.density, accumulation, smoothstep(0.1, 0.4, cover.sand));
    } else {
        float depth = -1;
        if (!rock && !crown && at.z - p.foot.z < 0.8 && pixel < 0.055) {
            Footing land = footing(underfoot(at));
            depth = land.z - land.clearance - (g.eye.z + at.z);
            float above = g.eye.z + at.z - land.z;
            if (bark && p.size <= Size.midstory) {
                float root = (1 - smoothstep(0, 0.14, above)) * (1 - smoothstep(0.025, 0.055, pixel));
                s.m.ao *= 1 - 0.53 * root;
                rain = max(rain, 0.48 * root * cover.damp * (1 - site.snow));
            }
            if (bark && wood.density > 0.1) {
                // Leaves lie against the foot of a trunk and over its roots.
                float2 heap = grain(localAt(at), 0.5, pixel) - GRAIN, leaf = grain(localAt(at), 0.125, pixel) - GRAIN;
                float pile = smoothstep(0.02, -0.02, above - 0.07 - 0.24 * heap.x - 0.07 * leaf.x) * saturate(3 * wood.density);
                s.m.albedo = lerp(s.m.albedo, lerp(float3(0.045, 0.033, 0.022), float3(0.135, 0.094, 0.055), saturate(0.5 + 1.8 * leaf.y)), pile);
                s.m.normal = safeNormal(lerp(s.m.normal, float3(2 * leaf, 1), 0.7 * pile));
            }
            site.tag = lakeTagAt(at.xy, land, depth, site.tag);
        }
        wetten(s.m, rain * (1 - 0.38 * s.leafy), depth, localAt(at), pixel);
    }
    Light light = lightAt(at, site.open);
    float3 ground = lerp(groundBounce(wood.density, cover), s.m.albedo, contact);
    float3 normal = safeNormal(s.m.normal);
    float3 below = reliefLight(light, reliefAt(underfoot(at)), normal);
    float3 bounce = underCanopy(light, wood, (at.z - p.foot.z) * (1 - contact), direct, ambient, at, ground, below);
    float3 colour;
    if (rock || bark) {
        // Crown light already includes shade from the tree above the trunk.
        if (bark) s.light = lerp(1.0, s.light, 0.32);
        s.m.normal = normal;
        colour = shade(s.m, x, light, bounce, site.snow, bark) * bakedLight(s.light);
    } else {
        bool accent = (v.flags & LAYOUT_FLAG_ACCENT_SHOOT) != 0;
        colour = foliageRadiance(s, normal, x, light, bounce, accent, resolved);
        // The light that leaves pass on to each other comes out of the gaps of a far crown too, until it is as bright and as even as the wood
        // that goes on where the last ones end.
        if (crown) colour = lerp(colour, levelLight(light) / PI * float3(0.034, 0.039, 0.015), 0.35 * smoothstep(0.15, 0.9, length(at) / g.treeRange));
        if (s.load > 0 && accumulation > 0) {
            // The diffuse part of `shade`, which costs too much to run twice.
            float3 up = normalize(normal + float3(0, 0, s.load < 1 && idCluster(id) != PICTURED ? 0.35 : 0.1));
            // The bough and the load above keep the sky off its underside.
            float open = 0.85 * smoothstep(-0.75, 0.55, up.z);
            float lit = dot(up, x.toSun), sun = lerp(saturate(lit), saturate((lit + 0.19) / 1.19), 0.32);
            float3 cap = SNOW / PI * (light.sun * sun * (1 - s.m.sunOcclusion) + s.m.ao * diffuseLight(light, bounce, up));
            colour = lerp(colour, cap * lerp(0.35, 1, bakedLight(open)), s.load * accumulation);
        }
    }
    return float4(colour, site.tag);
}
