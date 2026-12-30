implementing orogen;

// How a surface answers the light that reaches it.

// A point being shaded: its place on the eye's map, then along the axes of that place the unit vectors towards the eye, towards the
// sun while its light gets there (else zero) and towards the sun in any case, and the width of the pixel in metres.
struct Shading {
    float3 at, view, sun, toSun;
    float pixel;
};

float fresnel5(float f0, float cosine) {
    float u = 1.0 - saturate(cosine);
    float squared = u * u;
    return f0 + (1.0 - f0) * squared * squared * u;
}

// The side of the sky towards the sun is brighter, which models the shaded side of things.
float3 diffuseLight(Light light, float3 bounce, float3 normal) {
    float3 traced = s_around.weight > 0 ? lightAround(normal) : 0;
    if (s_around.weight >= 1) return traced;
    float3 lean = frameData[0].skyEast * normal.x + frameData[0].skyNorth * normal.y;
    float3 rest = lerp(bounce, light.sky, 0.5 + 0.5 * normal.z) + light.sky * max(lean, -0.5 * saturate(0.5 + 0.5 * normal.z));
    return lerp(rest, traced, s_around.weight);
}

float ggxD(float nDotH, float alphaSquared) {
    float lobe = nDotH * nDotH * (alphaSquared - 1.0) + 1.0;
    return alphaSquared / (PI * lobe * lobe);
}

float dielectricGlint(float3 normal, float3 view, float3 sun, float roughness, float f0 = 0.04) {
    float alpha = roughness * roughness;
    float3 halfVector = normalize(view + sun);
    float spread = alpha * alpha + LAYOUT_SUN_ANGLE * LAYOUT_SUN_ANGLE * 0.25;
    return ggxD(saturate(dot(normal, halfVector)), spread) * fresnel5(f0, dot(view, halfVector));
}

// A small random facet per cell. Integrate its glint over the pixel footprint
// and fade to the continuous lobe before a cell falls below two pixels.
float iceGlint(Shading x, float3 normal, float nDotV) {
    float width = x.pixel * rsqrt(max(nDotV, 0.08));
    float weight = detailWeight(width, 0.0039, 5.5);
    if (weight <= 0) return 0;
    const int FLAKES = 128; // Per metre.
    float2 p = localAt(x.at).xy * FLAKES;
    uint seed = cellHash(int2(floor(p)) & (int(LAYOUT_DETAIL_PERIOD) * FLAKES - 1));
    float2 flake = frac(p) - 0.22 - 0.56 * unpackSeed(seed).xy;
    float2 axis = unpackSeed(hash(seed)).xy * 2 - 1;
    float3 facet = normalize(float3(axis + 0.6 * normal.xy, 0.78));
    float alignment = saturate(dot(facet, normalize(x.view + x.toSun)));
    float area = 0.014 + 0.25 * (FLAKES * width) * (FLAKES * width);
    return weight * (0.063 / area) * exp2(460 * (alignment - 1) - dot(flake, flake) / area);
}

// A smooth film reflects the sky above the horizon and nearby ground below it.
// Retain the local probe's occlusion and tint under trees.
// The mirrors of single leaves and ridges of bark are too small and too many for rays.
float3 filmLight(float3 sky, float3 bounce, float3 at, float3 dir, float roughness, float pixel, bool plant) {
    float weight = (1 - smoothstep(0.10, 0.82, roughness)) * detailWeight(pixel, 0.068, 92);
    if (weight <= 0) return sky;
    float horizon = smoothstep(-0.25 * roughness, 0.068 + roughness, dir.z);
    float3 upper = sky;
    if (dir.z > 0) {
        float3 dome = skyDome(sampleSkyView(dir).rgb, at, dir);
        upper *= clamp(dome * PI / max(frameData[0].camSky, 1e-5), 0.085, 7.0);
    }
    if (!plant && dir.z > 0 && (g.rays & LAYOUT_RAYS_MIRROR) != 0 && blocked(at, dir, 0.06, 60.03)) upper = 0.35 * bounce;
    return lerp(sky, lerp(bounce, upper, horizon), weight);
}

float filmRoughness(Material m) {
    return 0.04 + 0.08 * saturate(0.76 * m.roughness + 0.52 * m.height - 0.24);
}

// Light that has found its way into a hollow bounces between its walls before it is lost, so pale ones are less dark and coloured ones
// take on their colour. A fit to traced cavities by Jimenez and others.
float3 hollowLight(float open, float3 albedo) {
    float3 a = 2.0404 * albedo - 0.3324, b = 0.6417 - 4.7951 * albedo, c = 2.7552 * albedo + 0.6903;
    return max(open, ((open * a + b) * open + c) * open);
}

// A mirror sees only the part of a hollow's opening that its lobe points to.
float hollowMirror(float open, float nDotV, float roughness) {
    return saturate(pow(nDotV + open, exp2(-16 * roughness - 1)) - 1 + open);
}

float3 shade(Material m, Shading x, Light light, float3 bounce, float snow, bool plant = false) {
    float3 view = x.view, sun = x.toSun;
    float3 normal = m.normal;
    float roughness = m.roughness;
    float nDotL = saturate(dot(normal, sun));
    float nDotV = max(dot(normal, view), 1e-3);
    float k = (roughness + 1.0) * (roughness + 1.0) * 0.125;
    float masking = 4.0 * (nDotL * (1 - k) + k) * (nDotV * (1 - k) + k);
    // The blades and leaves of the roughest grounds shade each other's gloss.
    float glint = dielectricGlint(normal, view, sun, roughness) / masking * (1 - smoothstep(0.90, 0.96, roughness));
    float skyReflection = fresnel5(0.04, nDotV) * (1 - roughness) * (1 - roughness);
    if (m.film > 0) {
        // Separate water and mineral lobes. Unresolved slopes broaden the solar glint.
        float coat = filmRoughness(m);
        float width = saturate(x.pixel * 46);
        float wetGlint = dielectricGlint(normal, view, sun, coat + 0.23 * width, 0.0204);
        glint = lerp(glint, min(16, wetGlint / masking), m.film);
        float seen = sqrt(saturate(nDotV * nDotV + 0.023 + 0.14 * width));
        skyReflection = lerp(skyReflection, waterFresnel(seen), m.film);
        roughness = lerp(roughness, coat, m.film);
    }
    float3 diffuse = diffuseLight(light, bounce, normal) * m.albedo;
    float cavity = lerp(m.ao, 1, nDotL) * (1 - m.sunOcclusion);
    float3 direct = nDotL * (m.albedo / PI + glint);
    if (snow > 0 && any(light.sun > 0)) {
        float cosine = dot(normal, sun);
        float wrap = saturate((cosine + 0.19) / 1.19);
        float forward = saturate(-dot(view, sun));
        float scatter = (wrap - nDotL) * 0.32 + nDotL * (0.42 * pow(forward, 4) - 0.045);
        direct += snow * (scatter * m.albedo / PI + nDotL * iceGlint(x, normal, nDotV));
    }
    float3 reflection = filmLight(light.sky, bounce, x.at, reflect(-view, normal), roughness, x.pixel, plant);
    float3 colour = light.sun * direct * cavity + (diffuse * hollowLight(m.ao, m.albedo) + reflection * (skyReflection * hollowMirror(m.ao, nDotV, roughness))) / PI;
    if (m.puddle > 0) {
        float coverage = smoothstep(0, 0.0015 + 0.84 * x.pixel, m.puddle);
        colour = lerp(colour, puddleLight(m, x, light), coverage);
    }
    return colour;
}

static const float3 LEAF_SCATTER = float3(0.82, 1.20, 0.46); // Tint of sunlight through a green leaf.
static const float GLARE = 0.4; // Share of what leaves mirror that the filter before the lens lets through, by which they keep their green.

struct Foliage {
    float3 scatterTint; // Colour of the light that passes through.
    float wrapBias, transmission, roughness, specular, rim;
    float directAO, skyAO, film;
    float order; // How closely the leaves follow the normal.
    float through; // Sun that a crown's lit side returns after it has passed through leaves.
    float gloss; // Share of light that the wax of unresolved leaves reflects.
};

// `normal` may be shortened by averaging. `unitNormal` faces the viewer.
float3 shadeFoliage(float3 albedo, float3 normal, float3 unitNormal, Shading x, Light light, Foliage leaf,
                    float3 bounce) {
    float3 view = x.view, sun = x.toSun;
    float nDotL = dot(normal, sun);
    // The leaves that a shortened normal stands for face every way, and catch half the beam where it
    // reaches their side of the crown.
    float wrap = pow(saturate(leaf.wrapBias + (1.0 - leaf.wrapBias) * nDotL), 1.9)
               + 0.5 * saturate(1 - leaf.order * length(normal)) * saturate(0.35 + 1.1 * nDotL);
    float forward = saturate(-dot(view, sun));
    float back = leaf.transmission * saturate(0.22 - 0.78 * nDotL)
               * (0.82 + 1.35 * pow(forward, 5));
    // The wax of leaves that face every way returns a little of the beam as it came.
    float3 returned = albedo * (1 + leaf.through * leaf.scatterTint) + leaf.gloss;
    float specular = dielectricGlint(unitNormal, view, sun, leaf.roughness) * saturate(nDotL + 0.22) * leaf.specular;
    float3 ambient = diffuseLight(light, bounce, unitNormal)
                   + diffuseLight(light, bounce, -unitNormal) * (0.94 * leaf.transmission) * leaf.scatterTint;
    float3 dir = reflect(-view, unitNormal);
    float3 reflection = diffuseLight(light, bounce, dir);
    float wax = (0.024 + 0.092 * pow(1 - saturate(dot(view, unitNormal)), 4)) * leaf.specular;
    if (leaf.film > 0) {
        float seen = max(dot(view, unitNormal), 0.26);
        float3 wet = filmLight(light.sky, bounce, x.at, dir, 0.11, x.pixel, true);
        reflection = lerp(reflection, wet, leaf.film);
        wax = lerp(wax, waterFresnel(seen), leaf.film);
        specular += leaf.film * min(3, dielectricGlint(unitNormal, view, sun, 0.12, 0.0204)) * saturate(nDotL);
    }
    specular *= GLARE;
    return light.sun * ((returned * wrap + albedo * back * leaf.scatterTint) / PI + specular) * leaf.directAO
         + (albedo * ambient + GLARE * (reflection * (wax + leaf.gloss) + leaf.rim * light.sky)) * (leaf.skyAO / PI);
}
