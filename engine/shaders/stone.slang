implementing orogen;

// Scanned rock meshes, loose stones and their join with the ground. `plantRadiance` lights them.
[[vk::binding(BIND_SCAN_COLOR, 0)]] Sampler2DArray<float4> scanColor;
[[vk::binding(BIND_SCAN_NORMAL, 0)]] Sampler2DArray<float2> scanNormal;
[[vk::binding(BIND_SCAN_ROUGHNESS, 0)]] Sampler2DArray<float> scanRoughness;

float2 rockUV(Cluster c, uint local) {
    uint bits = packedUV(c, local);
    return float2(bits & 65535, bits >> 16) / 32768.0 - 0.5;
}

void scanRock(inout PlantSurface s, uint layer, Cluster cluster, Facet t, float weight) {
    float2 a = rockUV(cluster, t.index.x);
    float2 b = rockUV(cluster, t.index.y) - a;
    float2 c = rockUV(cluster, t.index.z) - a;
    AtlasFrame f;
    if (!atlasFrame(t, b, c, f)) return;
    float2 width = max(abs(f.dx), abs(f.dy));
    float detail = weight * smoothstep(0.09, 0.40, f.quality)
                 * (1 - smoothstep(0.003, 0.012, max(width.x, width.y)));
    if (detail <= 0) return;
    float3 uv = float3(a + t.weights.y * b + t.weights.z * c, layer);
    float4 texel = scanColor.SampleGrad(uv, f.dx, f.dy);
    float2 xy = scanNormal.SampleGrad(uv, f.dx, f.dy) * 2 - 1;
    // Add the atlas as a slope over the bedrock, as for a projected scan.
    float3 slope = (f.right * xy.x + f.up * xy.y) * rsqrt(max(0.32, 1 - dot(xy, xy)));
    s.atlas = detail;
    s.m.roughness = scanRoughness.SampleGrad(uv, f.dx, f.dy);
    s.relief = slope * detail;
    // The scan lends its light and dark. Its own colours are those of another cliff.
    float3 mineral = 0.04 + texel.rgb * (0.96 / 0.16);
    s.mineral = lerp(s.mineral, clamp(lerp(luma(mineral), mineral, 0.25), 0.2, 1.9), detail);
    s.light = lerp(s.light, texel.a, detail);
}

// `x` is in the frame that carries the stone's pattern.
Material cobbleMaterial(float3 normal, float3 tint, Shading x, bool talus, float raised = 0) {
    Footprint f = pixelFootprint(normal, x);
    f.parallax *= 1 - raised;
    // Scree shows the same broken faces as the cliff it fell from.
    if (talus) {
        return finishScan(breakage(f, normal, x.at, x.at, float2(1, 0)), 0.8 * tint, normal, 1);
    }
    Material base = plainMaterial(tint, normal, 0.64);
    float weight = detailWeight(x.pixel, 0.018, 24);
    if (weight <= 0) return base;
    Scan scale = ALPINE;
    scale.repeats *= 9;
    scale.relief = 0.003;
    Material pebble = finishScan(triplanar(scale, f, x.at), tint, normal, 0.72);
    pebble.albedo *= 0.73 + 0.52 * grain(x.at, 0.25, x.pixel).x;
    return mixMaterial(base, pebble, weight);
}

// Desert stones take the colour of the sand that scours them, and it settles on whatever faces up.
void dusted(inout Material m, uint tint, float4 hue, float3 normal, float3 local, float pixel) {
    float share = looks[zoneOf(tint)].dust;
    if (share <= 0) return;
    float2 drift = grain(local, 1, pixel) - GRAIN;
    float lying = smoothstep(0.15, 0.85, normal.z + 0.9 * drift.x + 0.5 * drift.y);
    m.albedo = lerp(m.albedo, lerp(0.72 * looks[zoneOf(tint)].pal.sandTint, hue.rgb, hue.a) * (1 + 0.5 * drift.y), share * (0.32 + 0.45 * lying));
}

void rockDetail(inout PlantSurface s, Instance p, Shading x, float moisture, float cold, float salt) {
    float3 at = x.at;
    float3 local = localAt(at);
    float pixel = x.pixel;
    float3 normal = safeNormal(s.m.normal);
    float4 hue = hueAt(g.rootUv * ROOT + sheetOf(at.xy));
    RockLook kind = measured(looks[kindOf(p.tintId)].rock, hue);
    if (looseStone(p)) {
        float3 pigment = unpackSeed(p.hash);
        float3 tint = s.m.albedo * lerp(0.38, 0.71, pigment.y);
        bool talus = p.form == Form.talus;
        if (talus) {
            // It fell from the rock above.
            tint = lerp(kind.dark, kind.light, 0.2 + 0.5 * pigment.x) * lerp(0.55, 0.85, pigment.y);
        }
        Shading own = { toPlant(p, at - p.foot) + pigment, toPlant(p, x.view), toPlant(p, x.sun), toPlant(p, x.toSun), pixel };
        Material pebble = cobbleMaterial(toPlant(p, normal), tint, own, talus, s.raised);
        dusted(pebble, p.tintId, hue, normal, local, pixel);
        pebble.normal = turned(p, pebble.normal);
        s.m = pebble;
        return;
    }
    float3 world = worldAt(at);
    uint zone = zoneOf(p.tintId);
    RockGrain n = rockGrain(world, local, pixel);
    Footprint f = pixelFootprint(normal, x);
    f.parallax *= 1 - s.raised;
    bool stack = p.form == Form.stack;
    float3 turfTint = ripe(looks[zone].pal.turfTint, curedAt(at));
    // The swell runs higher up a stack, which stands open to it on all sides.
    float washed = washedAt(stack ? 1 : salt, (stack ? 0.8 : 1) * (g.eye.z + at.z), n.warp.x - GRAIN.x);
    bool fallen = p.form == Form.boulder;
    float dries = stack ? 1 : -sunless(normal, x.at.xy);
    Hewn hewn = UNHEWN;
    if (!fallen && inBeds(kind)) hewn.built = walled(x, normal, normal, f, n.chips, kind.columns, dries, hewn.stair);
    Material rock = bedrock(x, normal, normal, f, n, kind, turfTint, looks[zone].ground, moisture, cold, s.shelf, normal.z, s.atlas, fallen, 2 * s.shoot, washed, dries, hewn);
    rock.roughness = lerp(rock.roughness, s.m.roughness, 0.90 * s.atlas);
    // A loose stone may be of another tint than the cliffs around it.
    float loose = fallen ? 0.12 : 0.0;
    float3 tint = s.m.albedo;
    s.m = rock;
    s.m.albedo = lerp(rock.albedo, tint * (0.40 + rock.albedo), loose);
    // The model of a stack is green where turf grows on it, rank and dark, for birds dung it and nothing crops it.
    float turfed = stack ? smoothstep(1.1, 1.4, tint.g / tint.r) * smoothstep(0.4, 0.8, moisture) : 0;
    if (turfed > 0) {
        float grown = luma(laidSod(PASTURE, f.dx.xy, f.dy.xy, local.xy, 1, 1).tone);
        s.m = mixMaterial(s.m, plainMaterial(float3(0.38, 0.56, 0.32) * turfTint * grown * grown, normal, 0.95), turfed);
    }
    dusted(s.m, p.tintId, hue, normal, local, pixel);
}

// Snow lies where the broad shape of a stone is `level` and on its ledges, down to where the slope of the
// face sheds it. It ends in a thick lip that turns under and shades the rock below, and thins to grains.
float stoneSnow(inout Material m, Shading x, float3 face, float level, float shelf, float height, float accumulation) {
    float3 local = localAt(x.at);
    float pixel = x.pixel;
    float2 broad = grain(local, 4, pixel) - GRAIN, fine = grain(local, 1, pixel) - GRAIN;
    // Drifts climb the sides of a low stone. Lobes hide the steps that `level` is stored in.
    float over = level - lerp(0.34, 0.58, saturate(height / 5)) - 0.5 * (1 - accumulation) + 0.05 * dot(face.xy, WIND_AXIS)
               + 0.14 * broad.x + 0.12 * fine.x;
    // Ledges hold a strip of their own.
    over = max(over, 0.5 * snowHold(face, shelf) - 0.04 + 0.05 * fine.y);
    // Faces past 55 degrees shed all but the grains in their cracks, and overhangs stay bare.
    over = min(over, 1.4 * (face.z - 0.57) + 0.10 * broad.y + 0.06 * fine.x);
    if (level < 0.12) over = -1;
    float edge = 0.008 + 0.05 * saturate(pixel) + 0.2 * smoothstep(0.6, 4, pixel);
    float snow = smoothstep(-edge, edge, over);
    float shade = max(0.10, 0.5 * pixel);
    float under = smoothstep(-shade, 0, over) * accumulation;
    m.ao *= 1 - 0.65 * under;
    m.sunOcclusion = max(m.sunOcclusion, 0.8 * under);
    float dusted = accumulation * max(dusting(m, face, worldAt(x.at), pixel, level < 0.02), 0.8 * smoothstep(-0.16, -0.01, over + fine.y));
    dust(m, dusted);
    if (over <= -edge) return 0;
    float rim = 1 - saturate(over / 0.16);
    float2 out = flatDirection(face);
    // Past the crown of the lip its surface turns down over the edge.
    float3 top = normalize(lerp(face, AXIS_Z, 0.72 * (1 - rim * rim)) + float3(out * (1.6 * rim * rim), 0)
                           + float3(0.7 * broad + 0.5 * fine, 0));
    Material cap = powder(x, pixelFootprint(top, x), groundUV(local, GRAIN, grain(local, 8, pixel)), local);
    cap.ao *= 1 - 0.35 * rim * rim;
    cap.height = m.height;
    m = mixMaterial(m, cap, snow);
    return snow;
}

// What its surroundings do to a surface: the terrain's shade of the sun, the snow lying on it and its scene alpha.
struct Setting {
    float open, snow, tag;
};

// Match the world-space material at the intersection, including deposited snow.
// Returns the share of the ground blended in. Loose `sand` ends at a crisp line round the foot of a stone,
// however level the stone is there.
float stoneContact(inout PlantSurface s, inout Setting site, Shading x, float3 face, float rain,
                   float height, float forest, float accumulation, float sand) {
    float3 at = x.at;
    float pixel = x.pixel;
    // The turf runs on over a back that barely clears the ground.
    float back = dot(s.facet, s.facet) > 0 ? 0 : smoothstep(0.90, 0.97, face.z);
    float band = min(lerp(0.14 + 5 * pixel, 1.6, back), clamp(height * 0.084, 0.034, 1.6));
    if (pixel > 2 * band) {
        soak(s.m, rain, 0);
        return 0;
    }
    TileInstance t;
    Raster r = underfoot(at, t);
    site.open = openAt(r.lattice, r.layer);
    Footing land = footing(r);
    float lift = at.z + g.eye.z - land.z - groundRise(at);
    float depth = -land.clearance - lift;
    site.tag = lakeTagAt(at.xy, land, depth, site.tag);
    // Splashes reach no higher than a man.
    wetten(s.m, max(rain, spattered(at, s.m.height) * smoothstep(2.2, 1.2, lift)), depth, localAt(at), pixel);
    if (rain > 0 && depth < 0 && height > 0.8 && face.z > 0.97) {
        float up = min(face.z, lerp(1, s.facet.z, saturate(dot(s.facet, s.facet))));
        float hollow = 0.025 * (1 - s.light) + 0.018 * (0.5 - s.m.height);
        s.m.puddle = standingWater(s.m, x, sqrt(saturate(1 - up * up)), hollow, rain);
    }
    site.open = raisedSun(r, lift, site.open);
    float slopeScale = rsqrt(1 + dot(land.slope, land.slope));
    float match = dot(face, float3(-land.slope, 1)) * slopeScale;
    band *= lerp(0.09, 1, smoothstep(0.16, 0.97, match)) * (0.7 + 0.6 * s.m.height) * (1 - sand);
    // Wind banks sand against the lee side.
    float bank = 0;
    if (sand > 0) {
        float2 lap = grain(localAt(at), 2, pixel) - GRAIN;
        bank = sand * min(0.5, 0.05 * height) * saturate(0.5 + 0.6 * dot(face.xy, WIND_AXIS) + 1.6 * lap.x + 0.8 * lap.y);
    }
    float crisp = 0.004 + 0.7 * pixel;
    // Wind packs powder higher against the sheltered side of an outcrop.
    float drift = accumulation * smoothstep(0.48, 0.91, slopeScale) * min(1.1, height * 0.22)
                * (0.75 + 0.43 * dot(face.xy, WIND_AXIS));
    float most = max(max(band, drift), sand > 0 ? bank + crisp : 0);
    if ((lift - SNOW_BOUND) * slopeScale >= most) return 0;
    if (pixel < SNOW_RANGE * g.pixelAngle && tileLevel(t) == LAYOUT_MAX_LEVEL && snowSeason() > 0)
        lift -= snowLift(r, float3(at.xy, land.z - g.eye.z));
    float gap = lift * slopeScale;
    if (gap >= most) return 0;
    // A downward-facing lip shelters a dark pocket. Transferring the
    // ground normal to that underside would light it through the stone.
    float alignment = smoothstep(-0.26, 0.48, match);
    float pocket = (1 - alignment) * (1 - smoothstep(0, most, gap));
    s.m.ao *= 1 - 0.8 * pocket;
    s.m.sunOcclusion = lerp(s.m.sunOcclusion, 1, pocket);
    if (alignment == 0) return 0;
    float blend = (1 - smoothstep(0, max(band, 1e-4), gap)) * alignment;
    float2 wide = grain(worldAt(at), 2048, pixel);
    BiomeBlend bio = biomeAt(at, wide);
    TerrainLod lod = terrainLod(t, r.lattice, x.view.z, length(at));
    if (lod.mix) site.open = lerp(site.open, openAt(lod.coarse.lattice, lod.coarse.layer), lod.blend * blend);
    Survey base = surveyed(t, r.lattice, lod, at, pixel);
    float lying;
    Material m = groundMaterial<ANYTHING>(x, base.shares, base.land, {}, hewnAt(x, base.shares, base.land, bio, forest), wide, bio, depth, 0, forest, lying);
    float rim = lying * (1 - smoothstep(drift - max(0.03, 0.8 * pixel), drift + 0.0001, gap));
    blend = max(blend, rim * alignment);
    blend = max(blend, sand * (1 - smoothstep(bank - crisp, bank + crisp, gap)));
    site.snow = lerp(site.snow, lying, blend);
    s.m = mixMaterial(s.m, m, blend);
    s.m.ao *= 1 - 0.32 * (1 - saturate(match)) * blend;
    s.light = lerp(s.light, 1.0, blend);
    return blend;
}
