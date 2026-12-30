implementing orogen;

// What lies loose on a forest floor near the eye: curled leaves, twigs, flakes of bark and cones. Beyond, the
// ground's own `fallenLeaves` stand for them.
static const float LITTER_RANGE = LAYOUT_LITTER_RANGE;
static const uint LITTER_PIECES = 4; // To a mesh group, of eight corners each.
static const uint LITTER_BATCHES = 5; // On the half metre of a task lane, at most.
static const uint FALLEN = 1u << 29;

enum Fallen { leaf, twig, flake, cone }

Fallen fallenKind(uint seed) { return Fallen(seed >> 27 & 3); }

struct LitterPatch {
    Raster raster;
    float2 corner;
    uint seed;
    float needled;
    uint ends[16];
};

groupshared LitterPatch s_litter;

[shader("amplification")]
[numthreads(16, 1, 1)]
void litterTask(uint3 group : SV_GroupID) {
    uint lane = WavePrefixCountBits(true);
    int2 patch = spiralTile(group.xy);
    int2 cell = patchGrid.baseCell + patch * patchGrid.patchCells;
    Raster raster = patchRaster(cell);
    float size = patchGrid.size, span = size / 4;
    float2 corner = patchGrid.snapOffset + patch * size;
    uint count = 0;
    if (lane == 0) {
        s_litter.raster = raster;
        s_litter.corner = corner;
        s_litter.seed = cellHash(cell) ^ 0x3c6ef372u;
        s_litter.needled = needleShare(groundLook(biomeAt(float3(corner, 0), GRAIN)).needles, corner, climateAt(corner + 0.5 * size, g.eye.z).temperature);
    }
    float2 offset = span * (float2(lane & 3, lane >> 2) + 0.5);
    if (raster.layer >= 0 && length(corner + offset) < LITTER_RANGE + span) {
        Raster sample = offsetRaster(raster, offset);
        Footing land = footing(sample);
        float3 at = float3(corner + offset, land.z - g.eye.z);
        bool visible = patchGrid.cast != 0 ? all(abs(grassSunSpace(at).xy) < 1.2) : sphereVisible(at, 1.5 * span);
        if (visible && length(at) < LITTER_RANGE && land.clearance > 0.05) {
            Shares bare = sharesAt(sample.lattice, sample.layer);
            float open = bare.earth + bare.sand + bare.snow + bare.ice + 0.5 * bare.rock;
            float3 local = localAt(at);
            float lying = smoothstep(0.08, 0.45, nearbyForest(at.xy).density) * saturate(1 - open)
                        * lerp(0.35, 1, heaped(grain(local, 2, 0), grain(local, 8, 0), groundAt(sample).curvature))
                        * smoothstep(1.0, 0.5, length(land.slope));
            count = uint(LITTER_BATCHES * lying * smoothstep(LITTER_RANGE, 0.4 * LITTER_RANGE, length(at)) + 0.7);
        }
    }
    s_litter.ends[lane] = WavePrefixSum(count) + count;
    DispatchMesh(WaveActiveSum(count), 1, 1, s_litter);
}

struct FallenPiece {
    float3 foot, along, across; // Along and across it, each half as long as it is.
    float arch, cup; // How far its middle rises over its ends, and its margins over its middle.
    uint seed;
};

FallenPiece fallenPiece(LitterPatch p, uint cell, uint index) {
    uint seed = hash(p.seed ^ (cell << 12) ^ index);
    float3 r = unpackSeed(seed), shape = unpackSeed(hash(seed)), pose = unpackSeed(hash(seed + 5)) - 0.5;
    float span = patchGrid.size / 4;
    float2 offset = span * (float2(cell & 3, cell >> 2) + r.xy);
    Footing land = footing(offsetRaster(p.raster, offset));
    FallenPiece f;
    // Needles rot where they fall, so twigs and cones make up more of what lies under conifers.
    float whole = lerp(0.84, 0.25, p.needled);
    Fallen kind = r.z < whole ? Fallen.leaf : r.z < whole + 0.4 * (1 - whole) ? Fallen.twig
                : r.z < 1 - 0.3 * p.needled ? Fallen.flake : Fallen.cone;
    f.seed = (seed & ((1u << 27) - 1)) | uint(kind) << 27 | FALLEN;
    float size, slim, roll = 2.0 * pose.x, pitch = 1.1 * pose.y;
    f.arch = 0.7 * pose.z;
    switch (kind) {
    case Fallen.leaf:
        size = 0.022 + 0.026 * shape.x;
        slim = 0.42 + 0.26 * shape.y;
        f.cup = 0.9 * shape.z - 0.15;
        break;
    case Fallen.twig:
        size = 0.03 + 0.11 * shape.x * shape.x;
        slim = 0.002 / size + 0.02;
        f.cup = -1.2;
        roll = 0;
        pitch *= 0.3;
        break;
    case Fallen.flake:
        size = 0.012 + 0.018 * shape.x;
        slim = 0.45 + 0.4 * shape.y;
        f.cup = -0.35;
        roll *= 0.5;
        break;
    default:
        size = 0.024 + 0.014 * shape.x;
        slim = 0.42;
        f.cup = -1.1;
        f.arch = 0.35;
        roll = 0;
        pitch *= 0.4;
    }
    float3 centre = float3(p.corner + offset, land.z - g.eye.z);
    centre.z += groundRise(centre);
    size *= smoothstep(LITTER_RANGE, 0.7 * LITTER_RANGE, length(centre));
    float2 dir = unitVector(2 * PI * unit8(seed >> 13)), side = float2(-dir.y, dir.x);
    f.along = normalize(float3(dir, dot(dir, land.slope) + pitch)) * size;
    f.across = normalize(float3(side, dot(side, land.slope) + roll)) * (size * slim);
    // It rests on its lowest corner, a little sunk.
    f.foot = centre + float3(0, 0, 0.75 * size * (abs(pitch) + slim * abs(roll)) - 0.003);
    if (land.clearance < 0.02) f.along = 0;
    return f;
}

// How wide a piece is at a point of its length: six-sided from afar, and an old leaf as wide as one of the scanned ones close to the eye.
float litterRim(uint seed, float row, float side, float open) {
    uint corner = side < 0 ? 1 : 3;
    float2 wide = 1 + 0.45 * (float2(unit8(hash(seed + corner)), unit8(hash(seed + corner + 3))) - 0.5) + float2(0.05, -0.12);
    float cut = row < 0.34 ? wide.x * row / 0.34 : row < 0.70 ? lerp(wide.x, wide.y, (row - 0.34) / 0.36) : wide.y * (1 - row) / 0.30;
    if (open == 0 || fallenKind(seed) != Fallen.leaf) return cut;
    float2 rim = rimAt(seed >> 9 & 3, row);
    return lerp(cut, 1.15 * (side < 0 ? rim.x : rim.y), open);
}

GravelVertex litterVertex(FallenPiece f, float row, float side, float open) {
    float u = side == 0 ? 0 : side * litterRim(f.seed, row, side, open), t = 2 * row - 1, size = length(f.along), broad = length(f.across);
    float3 up = size > 0 ? normalize(cross(f.along, f.across)) : AXIS_Z;
    // Dry leaves wave along their margins.
    float wave = 0.22 * open * broad * abs(u) * sin(9 * row + 40 * unit8(f.seed) + 2 * side);
    float lift = f.arch * size * (1 - t * t) + f.cup * broad * u * u + wave;
    float3 at = f.foot + f.along * t + f.across * u + up * lift;
    float3 normal = up + f.along * (2 * f.arch * t / max(size, 1e-5)) - f.across * (2 * f.cup * u / max(broad, 1e-5));
    float height = 0.35 + (at.z - f.foot.z) / 0.03 + (side == 0 ? 0.3 * open : 0);
    GravelVertex vertex = { patchPosition(at), float4(normalize(normal), saturate(height)), at, f.seed };
    return vertex;
}

static const float LITTER_OPENS = 24; // Pixels along a piece.
static const uint LITTER_ROWS = 12;

// Three corners to a row. A group whose pieces lie close to the eye cuts them into more rows.
[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void litterMesh(uint3 group : SV_GroupID, uint lane : SV_GroupThreadID, in payload LitterPatch p,
                out vertices GravelVertex vertices[LITTER_PIECES * 3 * (LITTER_ROWS + 1)], out indices uint3 triangles[LITTER_PIECES * 4 * LITTER_ROWS]) {
    uint batch;
    uint slot = payloadSlot(p.ends, group.x, batch);
    // No piece lies farther from the middle of its cell than that is wide.
    float2 cell = p.corner + patchGrid.size / 4 * (float2(slot & 3, slot >> 2) + 0.5);
    float far = max(length(float3(cell, footing(offsetRaster(p.raster, cell - p.corner)).z - g.eye.z)), 0.3);
    const float PIECE = 0.07;
    float open = patchGrid.cast != 0 ? 0 : smoothstep(LITTER_OPENS, 2.5 * LITTER_OPENS, PIECE / (g.pixelAngle * g.ease * far));
    uint rows = open > 0 ? LITTER_ROWS : 3;
    static const float ROWS[4] = { 0, 0.34, 0.70, 1 };
    SetMeshOutputCounts(LITTER_PIECES * 3 * (rows + 1), LITTER_PIECES * 4 * rows);
    uint held = ~0u;
    FallenPiece f = (FallenPiece)0;
    for (uint i = lane; i < LITTER_PIECES * (rows + 1); i += 32) {
        uint piece = i / (rows + 1), row = i % (rows + 1), corner = 3 * i;
        if (piece != held) f = fallenPiece(p, slot, LITTER_PIECES * batch + piece);
        held = piece;
        float along = rows == 3 ? ROWS[row] : row / float(rows);
        [unroll] for (uint k = 0; k < 3; k++) vertices[corner + k] = litterVertex(f, along, float(k) - 1, open);
        if (row == rows) continue;
        uint face = 4 * (piece * rows + row);
        triangles[face] = corner + uint3(0, 3, 4);
        triangles[face + 1] = corner + uint3(0, 4, 1);
        triangles[face + 2] = corner + uint3(1, 4, 5);
        triangles[face + 3] = corner + uint3(1, 5, 2);
    }
}

Material litterMaterial(float3 face, Shading x, uint seed, float height) {
    float3 r = unpackSeed(hash(seed)), local = localAt(x.at);
    float2 mottle = grain(local, 0.063, x.pixel) - GRAIN;
    float3 tint;
    switch (fallenKind(seed)) {
    case Fallen.leaf:
        tint = lerp(float3(0.050, 0.035, 0.023), lerp(float3(0.165, 0.098, 0.048), float3(0.215, 0.168, 0.105), r.y), r.x * r.x);
        break;
    case Fallen.twig: tint = lerp(float3(0.060, 0.047, 0.036), float3(0.130, 0.118, 0.100), r.x); break;
    case Fallen.flake: tint = lerp(float3(0.052, 0.036, 0.027), float3(0.118, 0.082, 0.058), r.x); break;
    default:
        // The scales of a cone overlap in rows.
        tint = float3(0.110, 0.070, 0.042) * (0.55 + 0.9 * saturate(0.5 + 3 * mottle.y));
    }
    return plainMaterial(tint * (1 + 1.3 * mottle.x) * (0.70 + 0.45 * height), face, 0.88);
}
