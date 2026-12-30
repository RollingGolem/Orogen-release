implementing orogen;

// Leaves and twigs are stored as seeds of two corners each, by the `SEED_*` fields of layout. A leaf grows one kite, a twig those of its spine and
// seven tufts, as `kites` in assets/seeds.rs does. A cluster of twigs has the kites that show from afar in its first half.
struct Kite {
    float3 foot, middle, half, tip; // On the lattice of the model. `half` leads from the middle to its right.
    float3 normal, lean, turn; // What its normals lose from the foot to the tip, and to its right.
    float3 way; // Along the seed, by its length.
    float3 origin; // Of the seed.
    float2 light; // At either end of the seed.
    uint part, sway, strip;
    bool worn, needles;
};

static const float SPINE_WIDTH = 0.33, TUFT_LEAN = 0.25, KITE_ROUND = 0.42, KITE_WAIST = LAYOUT_LEAF_WAIST / 15.0;

// Across a twig, and a leaf that has not turned about its own axis.
float3 levelAcross(float3 way) { return dot(way.xy, way.xy) > 1e-10 ? normalize(float3(way.y, -way.x, 0)) : AXIS_X; }

Kite sprigKite(float3 foot, float3 way, float3 side, float length, float width, float bend) {
    Kite k = (Kite)0;
    side = safeNormal(side - way * dot(side, way));
    k.foot = foot;
    k.middle = foot + length * (0.36 * way + bend * cross(side, way));
    k.half = side * (0.5 * width);
    k.tip = foot + way * length;
    return k;
}

uint seedOf(Cluster c, uint kite) {
    uint afar = clusterSize(c) / 8;
    return c.first + 2 * ((c.counts & LAYOUT_CLUSTER_SPRIG) == 0 ? kite : kite % afar / 4);
}

Kite kiteOf(Cluster c, uint kite) {
    bool twig = (c.counts & LAYOUT_CLUSTER_SPRIG) != 0;
    uint at = seedOf(c, kite);
    Corner a = corners[at], b = corners[at + 1];
    Vertex root = unpackCorner(a);
    float3 way = octahedral(b.place, LAYOUT_SEED_WAY_BITS), start = levelAcross(way);
    float length = LAYOUT_CORNER_MAX * exp2(bits(b.place, LAYOUT_SEED_LENGTH_SHIFT, 8) / -24.0), wide = share(b.shade, LAYOUT_SEED_WIDTH_SHIFT, LAYOUT_SEED_WIDTH_BITS);
    float width = 2 * wide * wide * length;
    bool mark = (a.place >> LAYOUT_SEED_MARK_SHIFT & 1) != 0;
    uint part = bits(a.place, LAYOUT_SEED_PART_SHIFT, LAYOUT_CORNER_PART_BITS);
    float turn = (b.shade & 255) * (2 * PI / 256);
    Kite k;
    if (twig) {
        uint afar = clusterSize(c) / 8, own = kite % 4;
        bool near = kite >= afar;
        k = sprigKite(root.grid, way, start, length, width, 0);
        k.normal = root.normal;
        k.part = LAYOUT_PART_LEAF;
        if (near || own > 0) {
            // The spine comes first, then the odd tufts, and near by the even ones.
            uint i = near ? 2 * own : 2 * own - 1;
            float t = 0.065 + i * 0.115;
            float2 spun = unitVector(turn + 2.3999632 * i);
            float3 face = cross(way, start);
            float3 radial = mark ? start * ((i & 1) == 0 ? 1 : -1) + face * (0.4 + 0.45 * spun.y) : start * spun.x + face * spun.y;
            k = sprigKite(root.grid + way * (t * length), normalize(way * (0.81 + 0.9 * t) + radial), start + radial * 0.33 + face * (0.7 * spun.x),
                          length * (0.42 - 0.17 * t) * (0.91 + 0.17 * spun.y), width / SPINE_WIDTH * (0.39 - 0.15 * t), 0.055 * spun.y);
            k.normal = normalize(root.normal + radial * TUFT_LEAN);
            k.part = t > 0.48 ? part : LAYOUT_PART_LEAF;
        }
        k.strip = hash(a.place ^ kite * GOLDEN_HASH) & 3;
    } else {
        float2 spun = unitVector(turn);
        float3 side = start * spun.x + cross(start, way) * spun.y;
        float sag = 0.5 * share(b.shade, LAYOUT_SEED_SAG_SHIFT, LAYOUT_SEED_SAG_BITS) - 0.15;
        k = (Kite)0;
        k.foot = root.grid;
        k.middle = root.grid + length * (KITE_WAIST * way + sag * cross(side, way));
        k.half = side * (0.5 * width);
        k.tip = root.grid + way * length;
        k.normal = root.normal;
        k.lean = way * (KITE_ROUND * sag / (KITE_WAIST * (1 - KITE_WAIST)));
        k.turn = side * (0.34 * KITE_ROUND);
        k.part = part;
        k.worn = mark;
    }
    k.needles = twig;
    k.origin = root.grid;
    k.way = way / length;
    k.light = float2(share(a.shade, LAYOUT_SEED_LIGHT_SHIFT, LAYOUT_SEED_LIGHT_BITS), share(b.shade, LAYOUT_SEED_TIP_SHIFT, LAYOUT_SEED_LIGHT_BITS));
    k.sway = b.place >> LAYOUT_SEED_SWAY_SHIFT;
    return k;
}

// The left corner of a kite, its foot, its right and its tip.
Vertex kiteCorner(Kite k, uint corner) {
    Vertex v;
    uint row = corner == 1 ? 0 : corner == 3 ? 15 : LAYOUT_LEAF_WAIST;
    float reach = corner == 0 ? -1 : corner == 2 ? 1 : 0;
    v.grid = corner == 1 ? k.foot : corner == 3 ? k.tip : k.middle + reach * k.half;
    v.normal = k.needles ? k.normal : normalize(k.normal - k.lean * (1 - 2 * row / 15.0) - k.turn * reach);
    v.light = lerp(k.light.x, k.light.y, saturate(dot(v.grid - k.origin, k.way)));
    v.part = k.part;
    v.extra = k.needles ? k.sway : row;
    v.strip = k.strip;
    return v;
}

Vertex stemCorner(Cluster c, uint i) {
    uint at = c.first + 2 * (i / LAYOUT_STEM_CORNERS);
    Corner a = corners[at], b = corners[at + 1];
    Vertex foot = unpackCorner(a), tip = unpackCorner(b);
    uint lo = LAYOUT_CORNER_GRID_BITS, w = LAYOUT_STEM_BITS;
    float3 bow = float3(bits(a.shade, lo + w, w), bits(b.shade, lo, w), bits(b.shade, lo + w, w)) - float(1 << (w - 1));
    float radius = bits(a.shade, lo, w) / 16.0;
    float t = float((i % LAYOUT_STEM_CORNERS) / 3) / (LAYOUT_STEM_RINGS - 1);
    float3 way = tip.grid - foot.grid, up = abs(way.z) > 0.7 * length(way) ? AXIS_X : AXIS_Z;
    float3 tangent = normalize(way + bow * (4 - 8 * t)), axis = normalize(cross(tangent, up));
    float3 n = i % 3 == 0 ? axis : -0.5 * axis + cross(tangent, axis) * (i % 3 == 1 ? 0.8660254 : -0.8660254);
    Vertex v = (Vertex)0;
    v.grid = foot.grid + t * way + bow * (4 * t * (1 - t)) + n * (radius * lerp(1, LAYOUT_STEM_TAPER, t));
    v.normal = n;
    v.part = LAYOUT_PART_BARK;
    v.light = lerp(foot.light, tip.light, t);
    return v;
}

Vertex cornerOf(Cluster c, uint i) {
    if ((c.counts & LAYOUT_CLUSTER_STEM) != 0) return stemCorner(c, i);
    if ((c.counts & LAYOUT_CLUSTER_LEAF) == 0) return unpackCorner(corners[c.first + i]);
    return kiteCorner(kiteOf(c, i >> 2), i & 3);
}

// A drift rests on the spine. Its four rings sag towards the tip and hang down between the needles.
static const uint DRIFT_FIRST = 128, DRIFT_VERTICES = 16, DRIFT_FACES = 24;

uint driftTwig(uint mask, uint rank) {
    for (uint i = 0; i < rank; ++i) mask &= mask - 1;
    return firstbitlow(mask);
}

uint3 driftFace(uint face) {
    uint a = face / 2, b = (a & ~3u) | ((a + 1) & 3);
    return (face & 1) == 0 ? uint3(a, a + 4, b) : uint3(b, a + 4, b + 4);
}

Vertex driftCorner(Kite k, uint i) {
    float3 axis = k.tip - k.foot, side = levelAcross(axis);
    float3 own = unpackSeed(hash(uint(k.foot.x) ^ (uint(k.foot.y) << 14) ^ uint(k.tip.z)));
    uint row = i / 4, edge = i & 3;
    float u = row / 3.0, t = 2 * u - 1;
    float s = 0.15 * own.x + u * (0.72 + 0.18 * own.z);
    float width = length(axis) * (0.075 + 0.057 * own.y);
    float across = edge < 2 ? -1 : 1, top = edge == 1 || edge == 2 ? 1 : 0;
    float rag = unit8(hash(asuint(k.tip.x) + i));
    float3 out = side * (across * (0.72 + 0.42 * rag - 0.26 * top)) + AXIS_Z * lerp(-0.26 - 0.44 * rag, 0.54, top);
    Vertex v = (Vertex)0;
    v.grid = k.foot + axis * s + width * (out * (1 - 0.97 * t * t) + side * (0.48 * own.z - 0.24) + AXIS_Z * (0.42 - 0.55 * s * s));
    v.normal = normalize(out + 0.52 * AXIS_Z + normalize(axis) * (1.6 * t * t * t));
    v.part = LAYOUT_PART_ROCK;
    v.extra = k.sway;
    return v;
}

// Of a corner of a sprig, its number from the foot over left and right to the tip. Of one of a leaf, whether it lies right, then whether that is worn.
uint leafFlags(Cluster c, uint i) {
    static const uint CODES[4] = { 1, 0, 2, 3 };
    if ((c.counts & LAYOUT_CLUSTER_SPRIG) != 0) return CODES[i & 3];
    return ((i & 3) == 2 ? 1 : 0) | (corners[seedOf(c, i >> 2)].place >> LAYOUT_SEED_MARK_SHIFT & 1) << 1;
}
