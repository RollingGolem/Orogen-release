implementing orogen;

// Use the original scan triangles for fixed roots, independent of the visible cluster cut.
static const float MOSS_RANGE = 23, MOSS_UP = 0.32;
static const uint MOSS_BATCHES = (LAYOUT_MESH_TRIANGLES + 31) / 32;
static const uint BUTTRESS_DIVISIONS = 3;
static const uint CUSHION = 1u << 30, LICHEN = 1u << 29, SPROUT = 1u << 28;

// Moss keeps to the side that lies towards the `shade`.
float mossShelter(float3 normal, float2 shade) {
    return lerp(0.45, 1, smoothstep(-0.35, 0.45, dot(normal.xy, shade)));
}

// Moss roots in the soil along joints and spreads from there over damp, level rock.
float mossCover(float3 local, float up, float damp, float2 chips, float soil, float pixel) {
    if (up < MOSS_UP) return 0;
    float colonies = chips.y - GRAIN.y + 0.56 * (grain(local, 2, pixel).x - GRAIN.x);
    float shelf = smoothstep(0.42, 0.86, up + 0.10 * soil);
    // Its ragged edge blurs with distance.
    float soft = 1 + smoothstep(0.03, 0.20, pixel);
    return damp * shelf * smoothstep(-0.16 * soft, 0.26 * soft, colonies + 0.13 * soil + 1.25 * (up - 0.80));
}

float3 mossTint(float3 local, float pixel) {
    float age = grain(local, 4, pixel).y;
    return lerp(float3(0.024, 0.034, 0.016), float3(0.060, 0.074, 0.025), smoothstep(0.16, 0.77, age));
}

Material mossScan(float3 normal, Footprint f, float3 local, float3 tint) {
    Material m = triplanar(MOSS, f, local);
    m.albedo = clamp(lerp(1, m.albedo, 0.76), 0.15, 2.0) * (0.64 + 0.78 * m.height);
    m.ao = lerp(0.27, 1, m.ao);
    m.roughness = 0.63 + 0.32 * m.roughness;
    return finishScan(m, tint, normal, 1.2);
}

void mossBed(inout Material m, float3 local, float3 normal, float up, float2 shade, Footprint f, float damp, float2 chips, float soil) {
    damp *= mossShelter(normal, shade);
    float cover = mossCover(local, up, damp, chips, soil, f.width);
    float flecks = damp * detailWeight(f.width, 0.017, 25) * smoothstep(0.37, 0.62, chips.x);
    if (cover <= 0 && flecks <= 0) return;
    float2 crust = grain(local, 0.5, f.width) - GRAIN;
    if (flecks > 0 && crust.y > 0.04) {
        float2 speckle = grain(local, 0.125, f.width) - GRAIN, rim = grain(local, 0.03125, f.width) - GRAIN;
        float pattern = crust.y + 0.63 * speckle.x + 0.48 * speckle.y + 0.30 * rim.x + 0.5 * (m.height - 0.43);
        // Lichen lives on light, and ends in a crisp lobed rim.
        float scale = flecks * smoothstep(0.35, 0.75, m.ao) * smoothstep(0.17, 0.20 + 12 * f.width, pattern) * smoothstep(0.04, 0.155, crust.y);
        float3 ash = lerp(float3(0.17, 0.21, 0.16), float3(0.53, 0.56, 0.45), smoothstep(0.23, 0.57, pattern + 0.6 * rim.y));
        // It is as dirty as its rock.
        ash = min(ash, 3.5 * luma(m.albedo) + 0.03);
        m.albedo = lerp(m.albedo, ash, scale);
        m.normal = normalize(m.normal + float3(speckle * scale, 0));
        m.roughness = lerp(m.roughness, 0.83, scale);
    }
    if (cover <= 0) return;
    float hummock = grain(local, 1, f.width).y - GRAIN.y;
    float root = smoothstep(0.08, 0.80, cover + 0.49 * crust.x + 0.69 * hummock);
    if (root <= 0) return;
    float3 tint = mossTint(local, f.width);
    float close = detailWeight(f.width, 0.07, 81);
    Material mat = plainMaterial(tint, normal, 0.85);
    if (close > 0) mat = mixMaterial(mat, mossScan(normal, f, local, tint), close);
    mat.albedo *= max(0.24, 0.93 + 1.4 * crust.y + 0.76 * hummock);
    mat.normal = normalize(mat.normal + float3(crust, 0) * 0.85);
    // Thin growth lets the stone through. Close to, it fills the hollows first.
    m = mixMaterial(m, mat, lerp(0.86 * root, heightCover(root, m.height, mat.height), close));
    m.ao *= 1 - root * (0.09 + 0.22 * close);
}

Material mossMaterial(float3 face, Shading x, uint seed, float height) {
    float3 local = localAt(x.at);
    float3 living = mossTint(local, x.pixel);
    float sunward = smoothstep(0.30, 1, height * 0.63 + 0.47 * face.z);
    living *= lerp(float3(0.66, 0.81, 0.93), float3(1.15, 1.08, 0.81), sunward);
    if ((seed & SPROUT) != 0) {
        float3 tint = unpackSeed(hash(seed));
        if ((seed & LICHEN) != 0) {
            float rim = (0.52 + 0.48 * tint.z) * smoothstep(0.32, 1, height);
            living = lerp(living, float3(0.36, 0.38, 0.30), rim);
        }
        living *= (0.73 + 0.72 * tint.y) * (0.54 + 0.94 * height);
        return plainMaterial(living, face, 0.77);
    }
    Footprint f = pixelFootprint(face, x);
    f.face = normalize(0.54 * abs(face) + abs(octahedral(seed, 8)));
    float2 tips = grain(local, 0.25, f.width) - GRAIN;
    Material m = mossScan(face, f, local, living * (0.34 + 0.92 * height));
    m.albedo *= clamp(1 + 0.94 * tips.x + 0.51 * tips.y, 0.46, 1.45);
    m.normal = normalize(m.normal + float3(tips, 0) * 0.56);
    return m;
}

struct MossFace {
    float3 a, b, c, na, nb, nc;
    float area, shade;
    uint seed;
};

struct MossPatch {
    MossFace faces[32];
    uint steps, fallen, kind;
    float damp;
};

groupshared MossPatch s_moss;

float mossDamp(Instance p) {
    float damp = groundTexel(int2(p.spot + 0.5) + HALO, p.layer).damp;
    GroundLook look = looks[zoneOf(p.tintId)].ground;
    return rockMoisture(climateAt(p.foot.xy, p.foot.z + g.eye.z), look, damp) * (1 - look.mossLoss);
}

bool mossFace(Instance p, Variant v, uint cluster, uint triangle, out MossFace f) {
    f = (MossFace)0;
    Cluster c = clusters[v.first + cluster];
    if (triangle >= triangleCount(c)) return false;
    uint3 ids = cornersOf(c, triangle);
    Vertex va = cornerOf(c, ids.x), vb = cornerOf(c, ids.y), vc = cornerOf(c, ids.z);
    f.a = cornerAt(p, v, va, 0);
    f.b = cornerAt(p, v, vb, 0);
    f.c = cornerAt(p, v, vc, 0);
    float3 at = (f.a + f.b + f.c) / 3;
    float span = max(distance(f.a, f.b), distance(f.a, f.c)) + 0.15;
    if (length(at) > MOSS_RANGE + span || (plantList.view == CAMERA && !sphereVisible(at, span))) return false;
    f.na = turned(p, va.normal);
    f.nb = turned(p, vb.normal);
    f.nc = turned(p, vc.normal);
    if (max(f.na.z, max(f.nb.z, f.nc.z)) < 0.20) return false;
    Footing land = footing(underfoot(at));
    if (at.z + g.eye.z < land.z - min(span, land.clearance)) return false;
    f.area = 0.5 * length(cross(f.b - f.a, f.c - f.a));
    f.shade = 1 - (va.light + vb.light + vc.light) / 3;
    f.seed = hash(p.hash ^ modelElement(cluster, triangle) * GOLDEN_HASH);
    return f.area > 1e-7;
}

[shader("amplification")]
[numthreads(32, 1, 1)]
void mossTask(uint3 group : SV_GroupID) {
    uint lane = WaveGetLaneIndex();
    uint index = drawn[LAYOUT_LIST_BEGINS + MOSS_LIST] * MOSS_BATCHES + group.y * ROW + group.x;
    uint count = min(drawn[MOSS_LIST], ROOM[MOSS_LIST]) * MOSS_BATCHES;
    uint divisions = 1;
    bool keep = false;
    MossFace f = (MossFace)0;
    if (index < count) {
        uint2 pair = pairs[FIRST[MOSS_LIST] + index / MOSS_BATCHES];
        Instance p = placedAt(pair.x);
        if (p.size == Size.giant) divisions = BUTTRESS_DIVISIONS;
        if (lane == 0) {
            s_moss.steps = divisions > 1 ? 6 * divisions : p.height < 1.8 ? 2 : p.height < 5 ? 4 : 6;
            s_moss.fallen = p.form == Form.boulder ? 1 : 0;
            s_moss.kind = kindOf(p.tintId);
            s_moss.damp = (pair.y >> 24) / 255.0;
        }
        uint triangle = (index % MOSS_BATCHES) * 32 + lane;
        keep = mossFace(p, variants[p.variant], pair.y & 0xffffff, triangle, f);
    }
    uint slot = WavePrefixCountBits(keep);
    if (keep) s_moss.faces[slot] = f;
    DispatchMesh(WaveActiveCountBits(keep), divisions * divisions, 1, s_moss);
}

GravelVertex tuftVertex(float3 at, float3 n, float h, uint tag) {
    float4 clip = plantList.view == CAMERA ? project(at) : float4(sunSpace(castLevel(), at), 1);
    GravelVertex v = { clip, float4(normalize(n), h), at, tag };
    return v;
}

uint triangleRow(uint y) { return (y * (y + 1)) >> 1; }

uint3 mossTriangle(uint i) {
    uint y = uint(sqrt(float(i)));
    uint offset = i - y * y;
    uint base = triangleRow(y) + (offset >> 1);
    return base + ((offset & 1) == 0 ? uint3(0, y + 1, y + 2) : uint3(0, y + 2, 1));
}

// Interpolate a lattice shared across scan edges. Sink the skirts inside the
// stone and keep the growth field fixed even as the camera passes through.
[shader("mesh")]
[outputtopology("triangle")]
[numthreads(32, 1, 1)]
void mossMesh(uint3 group : SV_GroupID, in payload MossPatch patch,
              out vertices GravelVertex vertices[233], out indices uint3 triangles[148]) {
    uint lane = WaveGetLaneIndex();
    MossFace f = patch.faces[group.x];
    uint steps = min(patch.steps, 6);
    uint points = triangleRow(steps + 1);
    uint faces = steps * steps;
    uint y = uint(sqrt(2.0 * lane + 0.25) - 0.5);
    uint x = lane - triangleRow(y);
    // Workgroups on a large buttress face share one triangular grid.
    if (patch.steps > steps) {
        uint row = uint(sqrt(float(group.y)));
        uint j = group.y - row * row;
        uint2 q = uint2(row, j >> 1) * steps + ((j & 1) == 0 ? uint2(y, x) : uint2(y - x, y));
        y = q.x;
        x = q.y;
        f.area /= BUTTRESS_DIVISIONS * BUTTRESS_DIVISIONS;
        f.seed = hash(f.seed + group.y * GOLDEN_HASH);
    }
    float3 w = float3(int(patch.steps) - int(y), y - x, x) / float(patch.steps);
    float3 at = f.a * w.x + f.b * w.y + f.c * w.z;
    float3 n = safeNormal(f.na * w.x + f.nb * w.y + f.nc * w.z);
    float dist = length(at);
    float fade = detailWeight(dist * g.pixelAngle, 0.033, MOSS_RANGE, 0.53) * smoothstep(0.12, 0.38, dist);
    float h = 0;
    if (lane < points && n.z >= MOSS_UP && fade > 0) {
        float3 local = localAt(at);
        bool layered = patch.fallen == 0 && inBeds(looks[patch.kind].rock);
        float3 world = worldAt(at), bent = amongJoints(world, local, layered);
        float broken = jointing(world, bent, n.z, patch.fallen != 0, layered).x;
        float soil = soilIn(bent, n, broken, layered, 0);
        float cover = mossCover(local, n.z, patch.damp * mossShelter(n, shadeward(at.xy)), grain(local, 8, 0), soil, 0);
        if (cover > 0.025) {
            float2 hummock = grain(local, 0.5, 0) - GRAIN;
            float fringe = grain(local, 0.125, 0).x - GRAIN.x;
            float growth = smoothstep(0.06, 0.54, cover + 0.36 * hummock.x + 0.14 * fringe);
            h = saturate(0.65 + 1.14 * hummock.y + 0.54 * fringe) * growth * smoothstep(0.025, 0.13, cover) * fade;
        }
    }
    at += n * (0.076 * h - 0.020) + AXIS_Z * (0.033 * h);
    bool alive = WaveActiveAnyTrue(h > 0.14);
    float range = length((f.a + f.b + f.c) / 3);
    float fibre = detailWeight(range * g.pixelAngle, 0.007, 9, 0.39);
    if (plantList.view != CAMERA) fibre = 0;
    float3 r = unpackSeed(f.seed);
    uint hairs = fibre > 0 ? min(52, uint(f.area * 6600 + r.x)) : 0;
    bool pale = r.y < saturate(0.10 + 0.5 * f.shade);
    uint shoots = fibre > 0 && r.z < f.area * (pale ? 195 : 7) ? (pale ? 3 : 7) : 0;
    uint2 baseCounts = uint2(points + 3 * hairs, faces + hairs);
    uint2 perShoot = pale ? uint2(12, 20) : uint2(7, 5);
    uint2 total = baseCounts + perShoot * shoots;
    SetMeshOutputCounts(alive ? total.x : 0, alive ? total.y : 0);
    if (!alive) return;
    if (lane < points) vertices[lane] = tuftVertex(at, n, h, CUSHION);
    for (uint i = lane; i < faces; i += 32) triangles[i] = mossTriangle(i);

    // Anchor each spray to a displaced triangle.
    for (uint j = 0; j < hairs + shoots; j += 32) {
        uint i = lane + j;
        uint seed = hash(f.seed + min(i, hairs) * GOLDEN_HASH);
        uint3 tri = mossTriangle(seed % faces);
        float2 uv = unpackSeed(hash(seed)).xy;
        if (uv.x + uv.y > 1) uv = 1 - uv;
        float3 root = WaveReadLaneAt(at, tri.x) * (1 - uv.x - uv.y)
                    + WaveReadLaneAt(at, tri.y) * uv.x + WaveReadLaneAt(at, tri.z) * uv.y;
        float base = WaveReadLaneAt(h, tri.x) * (1 - uv.x - uv.y)
                   + WaveReadLaneAt(h, tri.y) * uv.x + WaveReadLaneAt(h, tri.z) * uv.y;
        float size = fibre * smoothstep(0.11, 0.46, base);
        float3 up = safeNormal(f.na + f.nb + f.nc + AXIS_Z);
        float3 shape = unpackSeed(hash(seed + i + 17));
        float2 dir = unitVector(2 * PI * shape.x);
        float3 side = normalize(cross(up, float3(dir, 0)));
        float3 outwards = cross(side, up);
        if (i < hairs) {
            float len = (0.006 + 0.020 * shape.y) * size;
            float3 lean = up + outwards * (shape.z * 0.78);
            float3 across = side * (len * 0.061);
            uint first = points + 3 * i;
            uint tag = (seed & (SPROUT - 1)) | CUSHION | SPROUT;
            vertices[first] = tuftVertex(root - across, lean, 0.45, tag);
            vertices[first + 1] = tuftVertex(root + across, lean, 0.45, tag);
            vertices[first + 2] = tuftVertex(root + lean * len, up, 0.98, tag);
            triangles[faces + i] = first + uint3(0, 1, 2);
        } else if (i < hairs + shoots) {
            uint2 offset = baseCounts + perShoot * (i - hairs);
            uint first = offset.x;
            uint tag = (hash(seed + i) & (SPROUT - 1)) | CUSHION | SPROUT;
            if (pale) {
                // A fluted cup on a shaded stalk.
                tag |= LICHEN;
                float span = (0.011 + 0.021 * shape.y) * size;
                float3 axis = normalize(up + (0.28 + 0.69 * shape.z) * outwards);
                float3 neck = root + (axis + 0.33 * outwards) * (0.66 * span);
                float3 tip = neck + axis * (0.34 * span);
                vertices[first] = tuftVertex(root, up, 0.15, tag);
                vertices[first + 11] = tuftVertex(tip - axis * (0.13 * span), axis, 0.66, tag);
                [unroll] for (uint k = 0; k < 5; k++) {
                    float2 angle = unitVector(k * (2 * PI / 5));
                    float3 around = side * angle.x + cross(side, axis) * angle.y;
                    float radius = 0.18 + 0.091 * shape.z + 0.056 * unit8(hash(seed + k));
                    uint a = first + 1 + k, b = first + 1 + ((k + 1) % 5);
                    vertices[a] = tuftVertex(neck + around * (0.058 * span), around, 0.40, tag);
                    vertices[a + 5] = tuftVertex(tip + around * (radius * span), around + axis, 1, tag);
                    uint t = offset.y + 4 * k;
                    triangles[t] = uint3(first, a, b);
                    triangles[t + 1] = uint3(a, a + 5, b);
                    triangles[t + 2] = uint3(b, a + 5, b + 5);
                    triangles[t + 3] = uint3(first + 11, b + 5, a + 5);
                }
            } else {
                float span = (0.058 + 0.13 * shape.y) * size;
                float3 bend = outwards * span * (0.53 + shape.z * 0.65);
                float3 across = side * (span * (0.012 + 0.058 * r.y * r.y));
                [unroll] for (uint k = 0; k < 7; k++) {
                    float t = (k >> 1) / 3.0;
                    float edge = (k & 1) != 0 ? 1 : -1;
                    float3 p = root + up * (span * t) + bend * (t * t) + across * (edge * (1 - t * t));
                    float3 leaf = up + outwards * (0.87 - t) + side * (edge * 0.32);
                    vertices[first + k] = tuftVertex(p, leaf, 0.30 + 0.7 * t, tag);
                }
                [unroll] for (uint k = 0; k < 5; k++)
                    triangles[offset.y + k] = first + k + ((k & 1) == 0 ? uint3(0, 1, 2) : uint3(1, 0, 2));
            }
        }
    }
}
