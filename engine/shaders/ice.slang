implementing orogen;

// Ice that lies bare: glaciers below the line of their snow, and the cliffs in which they end.

// The colour of ice from white, full of air, over the grey blue that a summer leaves, to where it lies clear and deep.
float3 iceColour(float clear) {
    float3 worn = float3(0.33, 0.42, 0.47), deep = float3(0.020, 0.105, 0.175);
    return clear < 0.5 ? lerp(float3(0.66, 0.70, 0.72), worn, 2 * clear) : lerp(worn, deep, 2 * clear - 1);
}

// How a place on ice lies: its share, metres inside the margin as far as a raster tells, its slope and height at large, before it tears, the slope of
// some hundred metres about it, down which its water runs, and how far down between mountains, which shed rubble on it, the more of it the less snow.
struct IceLie {
    float share, inside;
    float2 fall;
    float height;
    float2 run;
    float strewn;
};

// Meltwater gathers into streams that wind down the `fall` and cut beds of clear ice: the share of a pixel that lies in one, and how deep that is, up to 1.
// They follow the troughs of waves like those of `furrows`, and dry up where these turn across the slope.
float2 meltStream(float2 p, float2 fall, GroundGrain n, float pixel) {
    // Where the ice lies level they all keep to one way.
    float2 way = normalize(fall + float2(0.005, 0.003)), side = float2(-way.y, way.x), best = 0;
    float2 bends[3] = { 120 * (n.broad - GRAIN) + 26 * (n.mid - GRAIN), 32 * (n.mid - GRAIN) + 7 * (n.knob - GRAIN), 8 * (n.knob - GRAIN) + 1.8 * (n.fine - GRAIN) };
    pixel = max(pixel, 0.03);
    [unroll] for (int k = 0; k < 3; k++) {
        float size = 512 >> 2 * k, width = 2.6 * exp2(-1.7 * k);
        if (width < 0.03 * pixel) break;
        float2 q = (p + bends[k]) / size, wave = 0;
        float4 lean = 0;
        int2 cell = int2(floor(q));
        [unroll] for (int j = 0; j < 9; j++) {
            int2 at = cell + int2(j % 3, j / 3) - 1;
            float3 own = unpackSeed(cellHash(at, uint(log2(CLOUD_PERIOD / size) + 0.5)));
            float2 off = q - at - 0.2 - 0.6 * own.xy, part = exp(-2.5 * dot(off, off)) * (0.3 + own.z) * unitVector(4 * PI * dot(off, side));
            wave += part;
            lean += float4(part * dot(off, side), part * dot(off, way));
        }
        // How fast the phase runs across the slope, and along it.
        float2 rate = float2(1, 0) - (5 / (4 * PI)) * (wave.x * lean.yw - wave.y * lean.xz) / max(dot(wave, wave), 1e-4);
        float strong = saturate(1.5 * length(wave) - 0.2) * smoothstep(0, 0.6, rate.x - abs(rate.y)), half = width * strong;
        float off = abs(atan2(wave.y, -wave.x)) * size / (4 * PI * max(length(rate), 0.3));
        float share = saturate((half - off) / pixel + 0.5) * saturate(2 * half / pixel);
        if (share > best.x) best = float2(share, strong * exp2(-0.8 * k));
    }
    return best;
}

// The surface of ice. `melt` is how far below the line of its snow it lies.
Material bareIce(Shading x, Footprint f, GroundUV uv, float3 p, float3 local, Ground land, IceLie lie, float melt, RockLook rock, GroundGrain n, float detail) {
    float pixel = x.pixel, grade = length(lie.fall), wall = smoothstep(0.9, 1.8, length(land.tilt));
    // Each year's snow, with the dust that fell on it, comes to light as a band along the contours of the surface.
    float bands = smoothstep(0.02, 0.10, grade) * (grain(float3(0.03125 * p.xy, 0.5 * lie.height), 32, 0.5 * pixel * max(grade, 0.06)).x - GRAIN.x);
    // Dust melts into it in specks, runs together in the hollows, and lies on it in patches of every size.
    float speck = clamp(48 * pixel, 0.125, 512);
    float2 specks = grainOf(speck < 16 ? local : p, speck, pixel) - GRAIN;
    float dusty = 0.40 + 1.4 * bands + 0.25 * (n.wide.x - GRAIN.x) + 0.25 * (n.broad.y - GRAIN.y) + 0.30 * (n.mid.x - GRAIN.x) + 0.45 * (n.knob.y - GRAIN.y) + 0.5 * (n.fine.x - GRAIN.x)
                + 0.45 * (n.tiny.y - GRAIN.y) + 0.14 * specks.x + 1.5 * clamp(land.curvature, -0.1, 0.1) + 0.2 * melt;
    float clear = 0.32 + 0.2 * (n.wide.y - GRAIN.y) + 0.35 * (n.knob.x - GRAIN.x) + 0.4 * (n.fine.y - GRAIN.y) + 0.35 * (n.tiny.x - GRAIN.x) + 0.12 * specks.y - 1.5 * clamp(land.curvature, -0.1, 0);
    float3 colour = lerp(iceColour(clear), float3(0.215, 0.215, 0.210), 0.75 * smoothstep(0.35, 1.05, dusty));
    float3 normal = f.face;
    float ao = 1, shadow = 0, washed = 0;
    if (wall > 0) {
        // Where a block has just come off the face is blue. The air soon turns it white, and dust lies in level layers. Where it never thaws it is packed
        // snow, white and clean all through.
        float clean = 1 - melt;
        float fresh = smoothstep(-0.03, 0.12, grain(float3(p.xy, 0.4 * p.z), 64, pixel).x + 0.5 * grain(float3(p.xy, 0.4 * p.z), 16, pixel).y - GRAIN.x - 0.5 * GRAIN.y);
        // Waves keep the foot of a wall in water clear and smooth.
        washed = wall * smoothstep(2.4, 0.5, land.height - land.level + 3 * (n.knob.x - GRAIN.x));
        fresh = lerp(fresh, 1.5, washed);
        float layers = grain(float3(0.03125 * p.xy, p.z), 16, pixel).y - GRAIN.y;
        float4 broken = brokenFace(f, f.face, local);
        float3 cliff = iceColour((lerp(0.12, 0.62, fresh) + 0.3 * (1 - broken.w)) * lerp(1, 0.3, clean)) * lerp(1, 0.68, smoothstep(0.06, 0.16, layers) * lerp(1, 0.25, clean)) * lerp(1, broken.w, 0.5);
        cliff = lerp(cliff, SNOW, 0.45 * clean * (1 - washed));
        colour = lerp(colour, cliff, wall);
        normal = normalize(normal + 0.8 * wall * (broken.xyz - f.face * dot(broken.xyz, f.face)));
    }
    if (grade > LAYOUT_STRAIN_0 && wall < 1) {
        float2 crack = crevasseAt(p, lie.height, grade);
        if (crack.y > 0) {
            float wide = max(0.7 * pixel, 0.12), open = saturate((crack.y - abs(crack.x)) / wide + 0.5) * saturate(2 * crack.y / wide) * (1 - wall);
            float deep = smoothstep(0, 0.8, 1 - abs(crack.x) / max(crack.y, wide));
            colour = lerp(colour, lerp(iceColour(0.72), iceColour(1) * 0.45, deep), open);
            ao = 1 - 0.55 * open * deep;
            shadow = 0.75 * open * deep;
            // One wall of it turns to the light and the other away.
            normal = normalize(normal + float3(lie.fall / grade * (sign(crack.x) * 1.2 * open * (1 - deep)), 0));
        }
    }
    // The crust is a froth of crystals that the sun has loosened, and wet. It thaws into hummocks.
    Material m = groundLayer(POWDER, f, uv, colour, 0.52, 0.8, detail);
    float2 hummocks = lerp(0.5, 0.9, melt) * (n.tiny - GRAIN) + lerp(0.35, 0.8, melt) * (n.fine - GRAIN) + 0.35 * melt * (n.knob - GRAIN);
    m.normal = normalize(normal + 0.9 * (m.normal - f.face) + float3(hummocks, 0) * (1 - wall) * smoothstep(0.004, 0.02, pixel));
    m.roughness = lerp(lerp(0.62, 0.45, melt), 0.25, washed);
    // Its water stands in shallow basins where it lies level, and runs off where it does not.
    float basin = (n.wide.x - GRAIN.x) + 0.6 * (n.broad.x - GRAIN.x) + 0.25 * (n.mid.x - GRAIN.x) + 0.08 * (n.knob.x - GRAIN.x) - 0.27 - 6 * max(grade - 0.02, 0);
    float2 water = melt > 0.4 && grade < LAYOUT_STRAIN_0 ? meltStream(p.xy, lie.run, n, pixel) : 0;
    float pond = melt > 0.4 ? smoothstep(0, 0.004 + 0.001 * pixel, basin) : 0;
    water = lerp(water, float2(1, saturate(14 * basin)), pond) * float2(smoothstep(0.4, 0.7, melt), 1);
    if (water.x > 0) {
        m.albedo = lerp(m.albedo, lerp(float3(0.21, 0.42, 0.49), float3(0.025, 0.150, 0.255), water.y), water.x);
        m.normal = normalize(lerp(m.normal, float3(0, 0, 1), water.x));
        m.roughness = lerp(m.roughness, 0.08, water.x);
    }
    m.ao = min(m.ao, ao);
    m.sunOcclusion = max(m.sunOcclusion, shadow);
    // Rubble that it has carried comes to light along its margin, and buries all but its ponds and cliffs down the valley where mountains shed it.
    float strewn = max(0.55 - lie.inside / 45, 1.9 * lie.strewn) + 2.2 * (n.broad.x - GRAIN.x) + 1.8 * (n.mid.y - GRAIN.y) + 1.0 * (n.knob.x - GRAIN.x);
    float rubble = patchCover(saturate(strewn * melt), saturate(0.5 + 1.2 * (n.fine.y - GRAIN.y) + 1.0 * (n.tiny.x - GRAIN.x)), 0.12 + 0.2 * saturate(pixel)) * (1 - wall) * (1 - water.x);
    if (rubble > 0) {
        float3 grit = lerp(rock.dark, rock.light, 0.38 + 0.3 * (n.knob.x - GRAIN.x)) * 0.68;
        m = deposit(m, groundLayer(SHINGLE, f, uv, grit, 0.86, 1.2, detail), rubble);
    }
    return m;
}
