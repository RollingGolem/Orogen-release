implementing orogen;

// What a model stores ends with sprays, leaves and triangles. One that grows too large on the screen is a seed: it opens into finer ones, worked
// out from nothing but itself. A spray of needles is a picture until then, and opens into the needles that were drawn in it, each where it was.
// Nearer still each of these opens in turn, into three that are as slim as they grow and that cover as much together.

static const float OPENS = 1.2; // Pixels across a needle from which it is one.
static const uint NEEDLE_BATCH = 34, NEEDLE_VERTICES = 7, NEEDLE_FACES = 5;
static const uint SPRIG_BATCHES = 3; // Of needles, for a sprig.
static const uint NEEDLE_COPIES = 3;

struct Needle {
    float start, end; // Along the twig, of 1024.
    float reach, depth, bend, width; // Across it, of 256: how far it leads aside and off the picture, its bow and half its width.
    float3 tone;
    bool stem;
};

Needle needleOf(uint index) {
    uint4 w = SPRIG_NEEDLES[index];
    Needle n;
    n.start = bits(w.x, 0, 10);
    n.end = bits(w.x, 10, 10);
    n.width = (w.x >> 20) / 64.0;
    float2 aside = unpackHalf2x16ToFloat(w.y);
    n.reach = aside.x;
    n.depth = aside.y;
    n.bend = unpackHalf2x16ToFloat(w.z).x;
    n.tone = float3(bits(w.w, 0, 10), bits(w.w, 10, 10), bits(w.w, 20, 10)) * (0.32 / 1023);
    n.stem = n.start == 0;
    return n;
}

// The card of a sprig where it stands: its foot, its middle at the widest, its tip, the way across it and as far off its face.
struct Card {
    float3 foot, middle, tip, across, off;
    uint strip;
    float open, split; // How far its needles stand off the picture, and have come apart into finer ones.
};

// Pixels across a middling needle of a card that is so wide.
float needlePixels(float across, float far) { return across * (10.0 / 256) / (g.pixelAngle * g.ease * max(far, LAYOUT_NEAR)); }

Card cardOf(Instance p, Variant v, Cluster c, uint sprig) {
    Kite kite = kiteOf(c, sprig);
    Card card;
    float3 left = cornerAt(p, v, kiteCorner(kite, 0), g.time), right = cornerAt(p, v, kiteCorner(kite, 2), g.time);
    card.foot = cornerAt(p, v, kiteCorner(kite, 1), g.time);
    card.tip = cornerAt(p, v, kiteCorner(kite, 3), g.time);
    card.middle = 0.5 * (left + right);
    card.across = right - left;
    card.off = normalize(cross(card.across, card.tip - card.foot)) * length(card.across);
    card.strip = kite.strip;
    float wide = needlePixels(length(card.across), length(card.middle));
    card.open = smoothstep(OPENS, 2.5 * OPENS, wide);
    card.split = smoothstep(2 * OPENS, 5 * OPENS, wide);
    return card;
}

// One of the three that a drawn needle comes apart into: slimmer, at its own turn about the twig and its own place along it.
Needle splitNeedle(Card card, uint index, uint copy) {
    Needle n = needleOf(index);
    n.width *= n.stem ? copy == 0 ? lerp(1, 0.7, card.split) : 0 : lerp(1, 0.5, card.split);
    if (n.stem || card.split == 0) return n;
    float3 own = unpackSeed(hash(index * NEEDLE_COPIES + copy)) - 0.5;
    float2 turn = unitVector(card.split * (0.75 * (float(copy) - 1) + 0.5 * own.x));
    float2 out = float2(n.reach, n.depth) * (1 + card.split * (0.3 * own.y - 0.18));
    n.reach = out.x * turn.x - out.y * turn.y;
    n.depth = out.x * turn.y + out.y * turn.x;
    float along = card.split * (6 * (float(copy) - 1) + 8 * own.z);
    // Drawn long enough to fill the picture, they stand out steeper as they come apart.
    n.end = lerp(n.end, n.start + 0.55 * (n.end - n.start), card.split) + along;
    n.start = max(n.start + along, 2);
    n.tone *= 1 + 0.4 * card.split * own.z;
    return n;
}

float3 needleAt(Card card, Needle n, float t) {
    float up = lerp(n.start, n.end, t) / 1024;
    float2 aside = t * float2(n.reach + n.bend * (1 - t), n.depth * card.open) / 256;
    float3 stem = up < 0.36 ? lerp(card.foot, card.middle, up / 0.36) : lerp(card.middle, card.tip, (up - 0.36) / 0.64);
    return stem + card.across * aside.x + card.off * aside.y;
}

// Half its width there, as it was drawn.
float needleHalf(Card card, Needle n, float t) {
    float root = 1 - min(6 * t, 1), t4 = t * t * t * t;
    return length(card.across) / 256 * n.width * (n.stem ? 1 - 0.7 * t : (1 - 0.14 * t - 0.86 * t4 * t4) * (1 - 0.62 * root * root));
}

float3 needleWay(Card card, Needle n, float t) {
    return normalize(needleAt(card, n, min(t + 0.05, 1)) - needleAt(card, n, max(t - 0.05, 0)));
}

// A leaf is a kite of two triangles from afar. It opens into a blade as wide in every row as its scan is, that has the shape which its shading
// tells of: arched over the midrib, waved along the margin and curled along its length.
static const float LEAF_OPENS = 45; // Pixels from its foot to its tip.
static const float WAIST = LAYOUT_LEAF_WAIST / 15.0;
static const uint LEAF_BATCH = 16, LEAF_COLUMNS = 5; // Rows of quads to a group, and points across.
static const uint OPENED_LEAF = 127;

bool plainLeaves(Variant v) { return (v.flags & (LAYOUT_FLAG_NEEDLES | LAYOUT_FLAG_BROADLEAF)) == 0; }

struct Lamina {
    float3 foot, left, right, tip, middle, up;
    float width, length, curl, open, pixels;
};

uint leafSeed(uint plant, uint cluster, uint leaf) { return hash(plant ^ 4 * leaf * 73856093u ^ cluster * 19349663u); }

Lamina laminaOf(Instance p, Cluster c, uint cluster, uint leaf, float3 at[4]) {
    Lamina l;
    l.left = at[0];
    l.foot = at[1];
    l.right = at[2];
    l.tip = at[3];
    l.middle = 0.5 * (at[0] + at[2]);
    l.width = distance(at[0], at[2]) / LAYOUT_LEAF_REACH;
    l.length = distance(at[1], at[3]);
    l.up = normalize(cross(at[2] - at[0], at[3] - at[1]));
    if (dot(l.up, turned(p, cornerOf(c, 4 * leaf).normal)) < 0) l.up = -l.up;
    l.curl = 0.85 * unpackSeed(leafSeed(p.hash, cluster, leaf)).z - 0.175;
    l.pixels = l.length / (g.pixelAngle * g.ease * max(length(l.middle), LAYOUT_NEAR));
    l.open = smoothstep(LEAF_OPENS, 3 * LEAF_OPENS, l.pixels);
    return l;
}

// The corners of a leaf where wind and drops have moved them.
Lamina laminaAt(Instance p, Variant v, Cluster c, uint cluster, uint leaf) {
    float3 at[4];
    Kite kite = kiteOf(c, leaf);
    [unroll] for (uint k = 0; k < 4; k++) at[k] = cornerAt(p, v, kiteCorner(kite, k), g.time);
    float nod = nodOf(p.hash, cluster, 4 * leaf, at[0]).x;
    if (nod != 0) {
        float3 foot = at[1], tip = at[3];
        [unroll] for (uint k = 0; k < 4; k++) at[k] = nodded(at[k], foot, tip, nod);
    }
    return laminaOf(p, c, cluster, leaf, at);
}

// A place of its scan on the kite, and how far the open blade stands off that.
float3 onKite(Lamina l, float2 uv) {
    float3 stem = uv.y < WAIST ? lerp(l.foot, l.middle, uv.y / WAIST) : lerp(l.middle, l.tip, (uv.y - WAIST) / (1 - WAIST));
    return stem + (l.right - l.left) * ((uv.x - 0.5) / LAYOUT_LEAF_REACH);
}

float3 risen(Lamina l, float2 uv) {
    float a = uv.x - 0.5, y = uv.y;
    // Round over the crease of the kite.
    float3 sag = (l.middle - lerp(l.foot, l.tip, WAIST)) * (y * (1 - y) / (WAIST * (1 - WAIST)) - min(y / WAIST, (1 - y) / (1 - WAIST)));
    float rise = l.length * (l.curl * ((y - 0.35) * (y - 0.35) - 0.1225) - 0.045 * abs(a) * cos(17 * y + 3 * sign(a))) - 0.75 * a * a * l.width;
    return l.open * (sag + l.up * rise);
}

// Lifting a blade along its normal leaves both coordinates in its plane alone. Only the small in-plane
// component of the crease (from crown spread and wind) needs correcting.
float2 scanPlace(Lamina l, float3 at) {
    float3 across = (l.right - l.left) / LAYOUT_LEAF_REACH, along = l.tip - l.foot;
    float3 n = cross(across, along);
    n /= max(dot(n, n), 1e-20);
    float3 du = cross(along, n), dv = cross(n, across);
    float3 sag = l.middle - lerp(l.foot, l.tip, WAIST);
    float2 crease = float2(dot(du, sag), dot(dv, sag));
    float2 flat = float2(dot(du, at - l.foot) + 0.5, dot(dv, at - l.foot));
    float2 uv = flat;
    [unroll] for (uint i = 0; i < 2; i++) {
        float y = saturate(uv.y);
        uv = flat - crease * lerp(min(y / WAIST, (1 - y) / (1 - WAIST)), y * (1 - y) / (WAIST * (1 - WAIST)), l.open);
    }
    return saturate(uv);
}

// How far a scan reaches left and right of its middle, in shares of half its width.
float2 rimAt(uint scan, float y) {
    float row = clamp(y * LEAF_ROWS - 0.5, 0, LEAF_ROWS - 1);
    uint i = uint(row), j = min(i + 1, LEAF_ROWS - 1);
    uint a = LEAF_RIMS[(scan * LEAF_ROWS + i) / 2] >> (16 * (i & 1)), b = LEAF_RIMS[(scan * LEAF_ROWS + j) / 2] >> (16 * (j & 1));
    return lerp(float2(a & 255, a >> 8 & 255), float2(b & 255, b >> 8 & 255), row - i) / 255;
}

uint leafBatches(Lamina l) { return clamp(uint(l.pixels / (4 * LEAF_BATCH)), 1, 4); }

// A leaflet of a wood fern is one triangle, and opens into a blade with four round lobes a side that nods at its tip.
static const float LEAFLET_OPENS = 13; // Pixels from its foot to its tip.
static const float LEAFLET = 0.04; // Its length, in heights of the fern.
static const uint LEAFLET_ROWS = 9, LEAFLET_BATCH = 5, LEAFLET_POINTS = 3 * (LEAFLET_ROWS + 1), LEAFLET_FACES = 4 * LEAFLET_ROWS;
static const uint OPENED_LEAFLET = 125;

struct Leaflet {
    float3 left, right, tip, up;
    float open;
    bool plain; // A side of a stem.
};

Leaflet leafletAt(Instance p, Variant v, Cluster c, uint triangle) {
    uint3 i = cornersOf(c, triangle);
    Corner own[3] = { corners[c.first + i.x], corners[c.first + i.y], corners[c.first + i.z] };
    Leaflet l;
    l.left = cornerAt(p, v, unpackCorner(own[0]), g.time);
    l.right = cornerAt(p, v, unpackCorner(own[1]), g.time);
    l.tip = cornerAt(p, v, unpackCorner(own[2]), g.time);
    l.up = normalize(cross(l.right - l.left, l.tip - l.left) + 1e-12);
    float3 facing = turned(p, unpackCorner(own[0]).normal);
    if (dot(l.up, facing) < 0) l.up = -l.up;
    l.open = smoothstep(LEAFLET_OPENS, 3 * LEAFLET_OPENS, distance(l.left, l.tip) / (g.pixelAngle * g.ease * max(length(l.tip), LAYOUT_NEAR)));
    // The corners of a leaflet are its own and share one normal.
    l.plain = own[0].shade >> LAYOUT_CORNER_NORMAL_SHIFT != own[1].shade >> LAYOUT_CORNER_NORMAL_SHIFT || any(i.yz != i.x + uint2(1, 2));
    return l;
}

// A point of a row, on the left, in the middle or on the right.
float3 leafletPoint(Leaflet l, uint row, int side) {
    float y = row / float(LEAFLET_ROWS), wide = 1 - y;
    if (l.plain) return row == 0 && side >= 0 ? l.right : row == 0 ? l.left : l.tip;
    bool lobe = (row & 1) != 0;
    // Every other row is the crown of a lobe, which leans to the tip.
    float grown = 1.08 * pow(1 - y * y, 0.7) * (lobe ? 1 : 0.6);
    float lean = side != 0 && lobe ? 0.05 * l.open : 0;
    float3 foot = 0.5 * (l.left + l.right), at = lerp(foot, l.tip, min(y + lean, 1) * (1 + 0.3 * l.open)) + (l.right - l.left) * (0.5 * side * lerp(wide, grown, l.open));
    return at - l.up * (l.open * (0.10 * abs(side) * grown * distance(l.left, l.right) + 0.16 * y * y * distance(foot, l.tip)));
}

struct Opening {
    uint2 pair;
    uint first; // Kite of the half that it opens.
    uint folded; // Kites that remain cutouts, together in one group.
    uint batches[16 * SPRIG_BATCHES * NEEDLE_COPIES];
};
groupshared Opening s_opening;

[shader("amplification")]
[numthreads(16, 1, 1)]
void openTask(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID) {
    uint index = listSlot(OPEN_LIST, group, 1);
    uint count = 0;
    bool folded = false;
    if (index < min(drawn[OPEN_LIST], ROOM[OPEN_LIST])) {
        uint2 pair = pairs[FIRST[OPEN_LIST] + index];
        Instance p = placedAt(pair.x);
        Variant v = variants[p.variant];
        Cluster c = clusters[v.first + clusterIn(pair)];
        uint first = (pair.y & TUFTS) != 0 ? clusterSize(c) / 8 : 0;
        pair.y = clusterIn(pair);
        if (lane == 0) {
            s_opening.pair = pair;
            s_opening.first = first;
        }
        if (plainLeaves(v)) {
            uint batches = (triangleCount(c) + LEAFLET_BATCH - 1) / LEAFLET_BATCH;
            count = batches / 16 + (lane < batches % 16 ? 1 : 0);
        } else if ((v.flags & LAYOUT_FLAG_NEEDLES) == 0) {
            if (lane < clusterSize(c) / 4) {
                Lamina l = laminaAt(p, v, c, pair.y, lane);
                if (sphereVisible(l.middle, l.length)) {
                    folded = l.open == 0;
                    if (!folded) count = leafBatches(l);
                }
            }
        } else if (lane < clusterSize(c) / 8) {
            Card card = cardOf(p, v, c, first + lane);
            float3 centre = 0.5 * (card.foot + card.tip);
            if (sphereVisible(centre, 0.5 * (length(card.tip - card.foot) + length(card.across)))) {
                folded = card.open == 0;
                if (!folded) count = SPRIG_BATCHES * (card.split > 0 ? NEEDLE_COPIES : 1);
            }
        }
    }
    uint slot = WavePrefixSum(count), total = WaveActiveSum(count), mask = WaveActiveBallot(folded).x;
    if (lane == 0) s_opening.folded = mask;
    for (uint k = 0; k < count; k++) s_opening.batches[slot + k] = lane | k << 4;
    DispatchMesh(total + (mask != 0 ? 1 : 0), 1, 1, s_opening);
}

struct Opened {
    float4 position : SV_Position;
    nointerpolation uint2 id : ID;
    float3 atlas : TEXCOORD0; // A leaf's place on its scan, with layer + 1 on a closed kite.
    nointerpolation uint bite : BITE;
};

[shader("fragment")]
uint2 openFragment(Opened v) : SV_Target {
    if (v.atlas.z > 0) {
        bool twig = v.bite == 0;
        v.atlas.z -= 1;
        float level = min(matSurface.CalculateLevelOfDetailUnclamped(v.atlas.xy), LEAF_LEVEL);
        if (!twig) v.atlas.x += 0.045 * sin(11 * v.atlas.y + 6.3 * unit8(v.bite)) * (2 * v.atlas.x - 1);
        if (matSurface.SampleLevel(v.atlas, level).y * onScan(v.atlas.x) < 0.5) discard;
        v.id.y |= v.atlas.y < (twig ? 0.36 : WAIST) ? 0 : 1;
    }
    if (bitten(v.atlas.xy, v.bite)) discard;
    return v.id;
}

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(NEEDLE_BATCH, 1, 1)]
void openMesh(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID, in payload Opening opening,
              out vertices Opened vertices[NEEDLE_BATCH * NEEDLE_VERTICES], out indices uint3 triangles[LEAFLET_BATCH * LEAFLET_FACES]) {
    Instance p = placedAt(opening.pair.x);
    Variant v = variants[p.variant];
    Cluster c = clusters[v.first + opening.pair.y];
    if (opening.folded != 0 && group.x == 0) {
        uint count = countbits(opening.folded);
        SetMeshOutputCounts(count * 4, count * 2);
        bool keep = lane < 16 && (opening.folded & (1u << lane)) != 0;
        uint at = WavePrefixCountBits(keep);
        if (!keep) return;
        uint leaf = lane + opening.first;
        [unroll] for (uint j = 0; j < 4; ++j) {
            LeafVertex point = leafPoint(p, v, c, opening.pair, 4 * leaf + j, 1);
            point.id.y |= 2 * leaf;
            Opened vertex = { point.position, point.id, point.atlas + float3(0, 0, 1), point.bite };
            vertices[4 * at + j] = vertex;
        }
        triangles[2 * at] = 4 * at + uint3(0, 1, 2);
        triangles[2 * at + 1] = 4 * at + uint3(0, 2, 3);
        return;
    }
    uint batch = opening.batches[group.x - (opening.folded != 0 ? 1 : 0)], sprig = opening.first + (batch & 15), copy = (batch >> 4) / SPRIG_BATCHES;
    if (plainLeaves(v)) {
        uint first = (sprig + 16 * (batch >> 4)) * LEAFLET_BATCH, count = min(triangleCount(c) - first, LEAFLET_BATCH);
        SetMeshOutputCounts(count * LEAFLET_POINTS, count * LEAFLET_FACES);
        for (uint i = lane; i < count * (LEAFLET_ROWS + 1); i += NEEDLE_BATCH) {
            uint own = i / (LEAFLET_ROWS + 1), row = i % (LEAFLET_ROWS + 1), corner = 3 * i;
            Leaflet l = leafletAt(p, v, c, first + own);
            uint2 id = plantId(opening.pair, v);
            id.y |= first + own | (l.plain ? 0 : OPENED_LEAFLET << OPENED_SHIFT);
            [unroll] for (uint k = 0; k < 3; k++) {
                Opened vertex = { projected(p, opening.pair.y, leafletPoint(l, row, int(k) - 1)), id, 0, 0 };
                vertices[corner + k] = vertex;
            }
            if (row == LEAFLET_ROWS) continue;
            uint face = own * LEAFLET_FACES + 4 * row;
            triangles[face] = corner + uint3(0, 1, 3);
            triangles[face + 1] = corner + uint3(1, 4, 3);
            triangles[face + 2] = corner + uint3(1, 2, 4);
            triangles[face + 3] = corner + uint3(2, 5, 4);
        }
        return;
    }
    if ((v.flags & LAYOUT_FLAG_NEEDLES) == 0) {
        SetMeshOutputCounts((LEAF_BATCH + 1) * LEAF_COLUMNS, 2 * LEAF_BATCH * (LEAF_COLUMNS - 1));
        Lamina l = laminaAt(p, v, c, opening.pair.y, sprig);
        uint scan = leafScan((v.flags & LAYOUT_FLAG_LOBED) != 0, (leafFlags(c, 4 * sprig) & 2) != 0).layer - OAK_LEAF.layer;
        uint2 id = plantId(opening.pair, v);
        id.y |= sprig | OPENED_LEAF << OPENED_SHIFT;
        uint bite = hash(p.hash ^ 4 * sprig * GOLDEN_HASH ^ opening.pair.y * 73856093u);
        if (lane <= LEAF_BATCH) {
            float y = (lane + LEAF_BATCH * (batch >> 4)) / float(LEAF_BATCH * leafBatches(l));
            // The margin waves as it does in the cutout.
            float2 rim = rimAt(scan, y) / (1 + 0.09 * sin(11 * y + 6.3 * unit8(bite)));
            [unroll] for (uint k = 0; k < LEAF_COLUMNS; k++) {
                float side = k * (2.0 / (LEAF_COLUMNS - 1)) - 1;
                float2 uv = float2(0.5 + 0.5 * side * (side < 0 ? rim.x : rim.y), y);
                Opened corner = { projected(p, opening.pair.y, onKite(l, uv) + risen(l, uv)), id, float3(uv, 0), bite };
                vertices[lane * LEAF_COLUMNS + k] = corner;
            }
        }
        if (lane < LEAF_BATCH) [unroll] for (uint k = 0; k < LEAF_COLUMNS - 1; k++) {
            uint corner = lane * LEAF_COLUMNS + k, face = 2 * (lane * (LEAF_COLUMNS - 1) + k);
            triangles[face] = corner + uint3(0, 1, LEAF_COLUMNS);
            triangles[face + 1] = corner + uint3(1, LEAF_COLUMNS + 1, LEAF_COLUMNS);
        }
        return;
    }
    Card card = cardOf(p, v, c, sprig);
    uint first = SPRIG_FIRST[card.strip] + (batch >> 4) % SPRIG_BATCHES * NEEDLE_BATCH, end = SPRIG_FIRST[card.strip + 1];
    uint count = first < end ? min(end - first, NEEDLE_BATCH) : 0;
    SetMeshOutputCounts(count * NEEDLE_VERTICES, count * NEEDLE_FACES);
    if (lane >= count) return;
    Needle n = splitNeedle(card, first + lane, copy);
    uint2 id = plantId(opening.pair, v);
    id.y |= sprig | (first + lane - SPRIG_FIRST[card.strip] + 1 + 128 * copy) << OPENED_SHIFT;
    static const float ROWS[4] = { 0, 0.16, 0.72, 1 };
    [unroll] for (uint row = 0; row < 4; row++) {
        float t = ROWS[row];
        float3 at = needleAt(card, n, t);
        float3 side = normalize(cross(needleWay(card, n, t), at)) * needleHalf(card, n, t);
        uint base = lane * NEEDLE_VERTICES + 2 * row;
        Opened a = { projected(p, opening.pair.y, at - side), id, 0, 0 }, b = { projected(p, opening.pair.y, at + side), id, 0, 0 };
        vertices[base] = a;
        if (row < 3) vertices[base + 1] = b;
    }
    uint base = lane * NEEDLE_VERTICES, face = lane * NEEDLE_FACES;
    triangles[face] = base + uint3(0, 1, 3);
    triangles[face + 1] = base + uint3(0, 3, 2);
    triangles[face + 2] = base + uint3(2, 3, 5);
    triangles[face + 3] = base + uint3(2, 5, 4);
    triangles[face + 4] = base + uint3(4, 5, 6);
}

// A needle as the light sees it: round, with a pale band on either side of its rib, by the rule that its picture was drawn with.
PlantSurface needleSurface(Instance p, Variant v, Cluster c, uint2 id, Shading x, PlantColours colours, out float motion) {
    uint sprig = idElement(id);
    Card card = cardOf(p, v, c, sprig);
    Needle n = splitNeedle(card, SPRIG_FIRST[card.strip] + (idOpened(id) & 127) - 1, idOpened(id) >> 7);
    float3 root = needleAt(card, n, 0), chord = needleAt(card, n, 1) - root;
    float t = saturate(dot(x.at - root, chord) / dot(chord, chord));
    [unroll] for (uint i = 0; i < 2; i++) t = saturate(t + dot(x.at - needleAt(card, n, t), chord) / dot(chord, chord));
    float3 way = needleWay(card, n, t), side = normalize(cross(way, -x.view)), face = normalize(cross(side, way));
    if (dot(face, x.view) < 0) face = -face;
    float q = clamp(dot(x.at - needleAt(card, n, t), side) / max(needleHalf(card, n, t), 1e-6), -1, 1);
    float up = lerp(n.start, n.end, t) / 1024, front = n.stem ? 0 : n.depth / max(length(float2(n.reach, n.depth)), 1e-3);

    Kite kite = kiteOf(c, sprig);
    Vertex foot = kiteCorner(kite, 1), tip = kiteCorner(kite, 3);
    motion = 0;
    if (g.timeStep > 0)
        motion = windMotion(x.at, blownFrom(p, v, quad(v.cube).xyz + lerp(foot.grid, tip.grid, up) * (v.cube[3] / LAYOUT_CORNER_MAX), foot.extra / EXTRA_STEPS));

    PlantSurface s = (PlantSurface)0;
    s.mineral = 1;
    s.light = lerp(foot.light, tip.light, up);
    float3 leaning = normalize(lerp(foot.normal, tip.normal, up));
    s.m.normal = normalize(toPlant(p, side * (0.9 * q) + face * sqrt(1 - 0.8 * q * q)) + 0.25 * leaning);
    // The spiral tells which needles have turned from the light of the picture. Deep in the spray the others shade them.
    float light = (0.59 + 0.53 * t + 0.21 * front) * (1 - 0.28 * q * q);
    if (!n.stem) light *= 1 + (0.36 - 0.18 * front) * exp(-48 * (abs(q) - 0.47) * (abs(q) - 0.47));
    float3 green = (Part)foot.part == Part.shoot ? colours.shoot : colours.leaf;
    float3 pigment = n.tone * light / NEEDLES.mean;
    s.m.albedo = lerp(lerp(colours.bark, green, 0.6) * 0.75, green * float3(1.16, 1.22, 1.04), smoothstep(0, 0.45, up)) * pigment;
    s.shoot = (Part)foot.part == Part.shoot ? 1 : 0;
    s.leafy = 1;
    s.transmission = 0.87 * (n.stem ? 0.05 : 0.69 + 0.23 * t + 0.07 * q * q);
    s.m.albedo = lerp(s.m.albedo, luma(s.m.albedo), 0.22 * card.open);
    if (n.stem) s.m.albedo = colours.bark * light;
    s.m.ao = lerp(1, n.stem ? 0.5 : lerp(0.45, 1, smoothstep(0, 0.7, t)), card.open);
    s.m.roughness = n.stem ? 0.82 : 0.42 + 0.12 * abs(q) + 0.11 * (1 - t);
    s.m.sunOcclusion = 0;
    return s;
}

// Bark and stone near the eye are cut into the mesh as deep as their scans are. The rays that followed its relief until then leave it as much as the mesh takes on,
// so nothing jumps. Every edge is cut by its own length on the screen, alike in both of its triangles.

static const uint DICED = 126; // In place of a needle.
static const float DICES = 5; // Pixels that the relief stands out from which it is cut.
static const float DICE_PIXELS = 5; // Of an edge.
static const uint DICE_HALVED = 4, DICE_FINEST = 6; // How often the edge of a patch is halved, and how often that of a triangle can be.
static const uint DICE_SIDE = 1 << DICE_HALVED, DICE_ROOM = 2048;

float reliefPixels(float relief, float far) { return relief / (g.pixelAngle * g.ease * max(far, LAYOUT_NEAR)); }

// Paper of a birch and all that is no tree have none.
float barkRelief(Instance p, Variant v) {
    if ((v.flags & (LAYOUT_FLAG_NEEDLES | LAYOUT_FLAG_BROADLEAF)) == 0 || p.size > Size.midstory || birch(p)) return 0;
    return redwood(p) ? OAK_BARK.relief * ROPE_TILE * OAK_BARK.repeats / LAYOUT_DETAIL_PERIOD : (v.flags & LAYOUT_FLAG_NEEDLES) != 0 ? BARK.relief : OAK_BARK.relief;
}

// Share of the relief that the mesh takes on so far off. Thin limbs have none that shows.
float raisedAt(Instance p, Variant v, float girth, float far) {
    return smoothstep(DICES, 3 * DICES, reliefPixels(barkRelief(p, v), far)) * smoothstep(0.25, 0.9, girth);
}

// Metres that the bark stands out at a place on a limb. `trunk` is where that lies in the plant.
float barkRise(Instance p, Variant v, float2 at, float girth, float3 trunk, float width) {
    float3 seed = unpackSeed(p.hash) * 3;
    trunk += seed;
    float2 warp = grain(float3(trunk.xy, trunk.z * 0.24), 2, width) - GRAIN;
    Scan scan = (v.flags & LAYOUT_FLAG_NEEDLES) == 0 ? OAK_BARK : BARK;
    if (redwood(p)) {
        scan = OAK_BARK;
        at = layBark(scan, float2(at.x, at.y * ROPE), girth, seed.xy, 3 * warp, ROPE_TILE);
    } else at = layBark(scan, at, girth, seed.xy, warp, LAYOUT_DETAIL_PERIOD / scan.repeats);
    float scale = scan.repeats / LAYOUT_DETAIL_PERIOD;
    float level = max(log2(DICE_PIXELS * width * scale * LAYOUT_MATERIAL_SIDE), 0);
    return (matSurface.SampleLevel(float3(at * scale, scan.layer), level).y - scan.mid) * scan.relief;
}

// Metres that the crust of a stone and the wall beneath it stand in and out. Worn cobbles are smooth, and a chip has less of both.
static const float STONE_RELIEF = 0.045;
float stoneRelief(Instance p) { return p.form == Form.cobbles ? 0 : STONE_RELIEF * saturate(p.height / 0.6); }

// As for bark. Snow that has settled, as a corner `holds` it, fills the relief.
float stoneRaised(Instance p, float holds, float far) {
    float snow = lyingSnow(p.foot);
    return saturate(p.height / 0.6) * smoothstep(DICES, 3 * DICES, reliefPixels(stoneRelief(p), far)) * (snow > 0 ? 1 - smoothstep(0.40, 0.56, holds) * saturate(4 * snow) : 1);
}

bool dicedStone(uint2 id) { return surfaceKind(id) == STONE && (id.x & GRAVEL) == 0 && idOpened(id) == DICED; }

// What the pattern of a stone is laid by: loose ones carry their own, the others that of the bedrock around them.
struct StoneLay {
    bool talus, fallen, layered;
    float cold;
    float3 off;
};

StoneLay stoneLay(Instance p) {
    StoneLay l;
    l.talus = p.form == Form.talus;
    l.fallen = p.form == Form.boulder;
    l.layered = !l.fallen && !l.talus && inBeds(looks[kindOf(p.tintId)].rock);
    l.cold = l.talus ? 0 : perennialSnow(climateAt(p.foot.xy, g.eye.z + p.foot.z).chill);
    l.off = unpackSeed(p.hash);
    return l;
}

float stoneRise(StoneLay l, Instance p, float3 at, float3 normal, float width) {
    if (l.talus) {
        float3 own = toPlant(p, at - p.foot) + l.off;
        return rockRise(toPlant(p, normal), own, own, float2(1, 0), width);
    }
    float3 world = worldAt(at), local = localAt(at);
    return rockRise(normal, world, local, jointing(world, amongJoints(world, local, l.layered), normal.z, l.fallen, l.layered, l.cold), width);
}

struct Diced {
    uint2 pair; // Or the cell of a loose stone.
    uint patches[DICE_ROOM]; // Triangle, patch and how often the triangle is halved.
    float4 ground[SIDE * SIDE]; // The corners of a meshlet of the ground.
};
groupshared Diced s_diced;
groupshared uint s_patches;

// How often an edge is halved.
uint halvings(float3 a, float3 b) {
    float far = max(length(0.5 * (a + b)), LAYOUT_NEAR);
    return uint(clamp(ceil(log2(distance(a, b) / (DICE_PIXELS * g.pixelAngle * g.ease * far))), 0, DICE_FINEST));
}

struct DiceFace {
    float3 at[3];
    uint3 index, cuts; // The cuts of the edge across from each corner.
    uint cut;
};

DiceFace cutFace(float3 at[3], uint3 index) {
    DiceFace f = { at, index, uint3(halvings(at[1], at[2]), halvings(at[2], at[0]), halvings(at[0], at[1])), 0 };
    f.cut = max(max(f.cuts.x, f.cuts.y), f.cuts.z);
    return f;
}

DiceFace diceFace(Instance p, Variant v, Cluster c, uint triangle) {
    uint3 index = cornersOf(c, triangle);
    float3 at[3];
    [unroll] for (uint k = 0; k < 3; k++) at[k] = cornerAt(p, v, cornerOf(c, index[k]), g.time);
    return cutFace(at, index);
}

// A corner of a triangle that is cut into rows: its steps away from the three corners of the whole.
int3 rowPlace(int row, int along, int side) { return int3(side - row, row - along, along); }

// The corners of a patch, of which the row numbered r holds 2 r + 1.
void patchCorners(uint patch, int side, out int3 a, out int3 b, out int3 c) {
    int row = int(sqrt(float(patch) + 0.5)), along = int(patch) - row * row, j = along >> 1;
    bool upright = (along & 1) == 0;
    a = rowPlace(row, j, side);
    b = rowPlace(row + 1, upright ? j : j + 1, side);
    c = upright ? rowPlace(row + 1, j + 1, side) : rowPlace(row, j + 1, side);
}

// Patches to an edge of a triangle, and edges to one of a patch.
int2 patchSides(DiceFace f) { return 1 << int2(max(int(f.cut) - int(DICE_HALVED), 0), min(f.cut, DICE_HALVED)); }

// Lists the patches of a triangle that can show. `normal` belongs to its corners.
void dice(DiceFace f, float3 normal[3], float relief, uint triangle) {
    int side = patchSides(f).x;
    for (uint patch = 0; patch < uint(side * side); patch++) {
        int3 w[3];
        patchCorners(patch, side, w[0], w[1], w[2]);
        float3 at[3];
        [unroll] for (uint k = 0; k < 3; k++) at[k] = (w[k].x * f.at[0] + w[k].y * f.at[1] + w[k].z * f.at[2]) / side;
        float3 middle = (at[0] + at[1] + at[2]) / 3;
        float reach = max(max(distance(at[0], middle), distance(at[1], middle)), distance(at[2], middle)) + relief;
        // The sides of a fissure lean further than the bark around it.
        float3 facing = float3(dot(normal[0], middle), dot(normal[1], middle), dot(normal[2], middle));
        if (all(facing > 0.5 * length(middle)) || !sphereVisible(middle, reach)) continue;
        uint slot;
        InterlockedAdd(s_patches, 1, slot);
        if (slot < DICE_ROOM) s_diced.patches[slot] = triangle | patch << 8;
    }
}

// A point of a patch, as shares of the corners of its triangle.
float3 dicePoint(DiceFace f, uint patch, uint i) {
    int2 sides = patchSides(f);
    int3 w[3];
    patchCorners(patch, sides.x, w[0], w[1], w[2]);
    int row = int(sqrt(2 * float(i) + 0.25) - 0.5), along = int(i) - row * (row + 1) / 2, whole = sides.x * sides.y;
    int3 place = w[0] * (sides.y - row) + w[1] * (row - along) + w[2] * along;
    // On an edge of the triangle, only the places that both of its sides have.
    [unroll] for (uint k = 0; k < 3; k++) if (place[k] == 0) {
        int step = whole >> f.cuts[k], next = (k + 1) % 3, last = (k + 2) % 3;
        place[next] = (place[next] + step / 2) / step * step;
        place[last] = whole - place[next];
    }
    return float3(place) / whole;
}

// What takes a point of a triangle to the round shape that the normals of its corners tell of, by a share of up to `WORN` for stone.
static const float WORN = 0.4;
float3 rounding(DiceFace f, float3 normal[3], float3 share, float3 at) {
    float3 round = 0;
    [unroll] for (uint k = 0; k < 3; k++) round -= share[k] * dot(at - f.at[k], normal[k]) * normal[k];
    return round;
}
// The farthest that it can lead.
float bulge(DiceFace f) { return 0.25 * WORN * max(distance(f.at[0], f.at[1]), max(distance(f.at[1], f.at[2]), distance(f.at[2], f.at[0]))); }

// The corners and triangles of a patch.
uint2 diceCounts(DiceFace f) {
    uint side = patchSides(f).y;
    return uint2((side + 1) * (side + 2) / 2, side * side);
}

[shader("amplification")]
[numthreads(32, 1, 1)]
void diceTask(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID) {
    uint index = listSlot(DICE_LIST, group, 1);
    if (lane == 0) s_patches = 0;
    GroupMemoryBarrierWithGroupSync();
    if (index < min(drawn[DICE_LIST], ROOM[DICE_LIST])) {
        uint2 pair = pairs[FIRST[DICE_LIST] + index];
        pair.y = clusterIn(pair);
        if (lane == 0) s_diced.pair = pair;
        Instance p = placedAt(pair.x);
        Variant v = variants[p.variant];
        Cluster c = clusters[v.first + pair.y];
        bool stone = (v.flags & LAYOUT_FLAG_ROCK) != 0;
        float relief = stone ? stoneRelief(p) : barkRelief(p, v);
        for (uint i = lane; i < triangleCount(c); i += 32) {
            DiceFace f = diceFace(p, v, c, i);
            float3 normal[3];
            [unroll] for (uint k = 0; k < 3; k++) normal[k] = turned(p, cornerOf(c, f.index[k]).normal);
            dice(f, normal, relief + (stone ? bulge(f) : 0), i);
        }
    }
    static_assert(LAYOUT_MESH_TRIANGLES << 2 * (DICE_FINEST - DICE_HALVED) <= DICE_ROOM, "all patches of a cluster fit");
    GroupMemoryBarrierWithGroupSync();
    DispatchMesh(min(s_patches, DICE_ROOM), 1, 1, s_diced);
}

[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void diceMesh(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID, in payload Diced diced,
              out vertices Visible vertices[(DICE_SIDE + 1) * (DICE_SIDE + 2) / 2], out indices uint3 triangles[DICE_SIDE * DICE_SIDE]) {
    uint patch = diced.patches[group.x], triangle = patch & 255;
    Instance p = placedAt(diced.pair.x);
    Variant v = variants[p.variant];
    Cluster c = clusters[v.first + diced.pair.y];
    DiceFace f = diceFace(p, v, c, triangle);
    uint2 count = diceCounts(f);
    SetMeshOutputCounts(count.x, count.y);
    bool stone = (v.flags & LAYOUT_FLAG_ROCK) != 0;
    StoneLay lay = (StoneLay)0;
    if (stone) lay = stoneLay(p);
    float3 normal[3], uv[3], holds = 0;
    [unroll] for (uint k = 0; k < 3; k++) {
        Vertex corner = cornerOf(c, f.index[k]);
        normal[k] = turned(p, corner.normal);
        holds[k] = corner.extra / EXTRA_STEPS;
        uv[k] = stone ? 0 : barkUV(c, f.index[k]);
    }
    float girth = uv[0].z * p.height;
    float2 metres = barkMetres(girth, p.height), b = uv[1].xy - uv[0].xy, d = uv[2].xy - uv[0].xy;
    b.x -= round(b.x);
    d.x -= round(d.x);
    uint2 id = plantId(diced.pair, v);
    id.y |= triangle | DICED << OPENED_SHIFT;
    for (uint i = lane; i < count.x; i += 32) {
        float3 share = dicePoint(f, patch >> 8, i);
        float3 at = share.x * f.at[0] + share.y * f.at[1] + share.z * f.at[2];
        float3 out = normalize(share.x * normal[0] + share.y * normal[1] + share.z * normal[2]);
        float far = length(at), raised = stone ? stoneRaised(p, dot(share, holds), far) : raisedAt(p, v, girth, far);
        if (stone && raised > 0) {
            at += WORN * raised * rounding(f, normal, share, at);
            at += out * (raised * stoneRise(lay, p, at, out, DICE_PIXELS * g.pixelAngle * far));
        }
        else if (raised > 0) at += out * (raised * barkRise(p, v, (uv[0].xy + share.y * b + share.z * d) * metres, girth, toPlant(p, at - p.foot), g.pixelAngle * far));
        Visible vertex = { projected(p, diced.pair.y, at), id };
        vertices[i] = vertex;
    }
    for (uint i = lane; i < count.y; i += 32) triangles[i] = mossTriangle(i);
}
