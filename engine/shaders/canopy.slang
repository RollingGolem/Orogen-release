implementing orogen;

// Stand density, and height in units of CANOPY_HEIGHT.
[[vk::binding(BIND_CANOPY, 0)]] Sampler2DArray<float2> canopy;
static const float CANOPY_HEIGHT = 63.75;
// Finer tiles carry individual trees and leave the canopy texture empty.
static const int FOREST_LEVEL = 14;
static const float STEMS = 0.044; // Crown-bearing stems per square metre at closure.
static const float CROWN_RADIUS = 0.20; // As a share of the stand's height.

struct Forest {
    float density, height; // Share of the ground under crowns, and their height in metres.
    float leaves; // How much of a ray their leaves and twigs stop, against crowns in full leaf.
};

Forest forestOf(float2 texel) {
    Forest forest = { texel.x, texel.y * CANOPY_HEIGHT, 1 };
    return forest;
}

// The shell replaces individual trees at the edge of their draw range.
float shellHeight(int2 at, int layer, float fade) {
    if (fade <= 0) return 0;
    Forest wood = forestOf(canopy.Load(int4(stacked(at + HALO, layer, S), 0)));
    return 0.73 * wood.height * smoothstep(0.03, 0.89, wood.density) * fade;
}

Forest forestAt(float2 lattice, int layer) {
    return forestOf(canopy.SampleLevel(tileUV(lattice, layer), 0));
}

// How high the skyline of a wood stands, which its tallest trees make, at its rim as well as a texel farther in.
float forestTop(float2 lattice, int layer) {
    float4 tops = canopy.GatherGreen(tileUV(lattice, layer));
    return 1.3 * CANOPY_HEIGHT * max(max(tops.x, tops.y), max(tops.z, tops.w));
}

// Far off only coarser tiles are at hand.
Raster forestRaster(float2 xy) { return rasterUnder(xy, FOREST_LEVEL); }

Forest nearbyForest(float2 xy) {
    Raster r = forestRaster(xy);
    return forestAt(r.lattice, r.layer);
}

Forest forestOver(TerrainLod lod, float3 at, float blend, float pixel) {
    if (lod.level > FOREST_LEVEL) return nearbyForest(at.xy);
    Forest wood = forestAt(lod.fine.lattice, lod.fine.layer);
    if (lod.mix && blend > 0.01) {
        Forest coarse = forestAt(lod.coarse.lattice, lod.coarse.layer);
        wood.density = lerp(wood.density, coarse.density, blend);
        wood.height = lerp(wood.height, coarse.height, blend);
    }
    // Over snow a far stand ends in a ragged line of crowns, where a thinning one would lie as a grey veil.
    float ragged = wood.density > 0.02 ? smoothstep(2, 7, pixel) : 0;
    if (ragged > 0) ragged *= lyingSnow(at);
    if (ragged > 0) {
        float2 edge = grain(worldAt(at), exp2(min(ceil(log2(32 * pixel)), 11)), 0.5 * pixel) - GRAIN;
        float whole = smoothstep(0.34, 0.62, wood.density + smoothstep(0.65, 0.3, wood.density) * (1.1 * edge.x + 0.6 * edge.y));
        wood.density = lerp(wood.density, whole, ragged);
    }
    return wood;
}

// How many crowns lie on a ray through a stand, on the mean.
float crownsMet(float density, float radius, float reach) { return STEMS * density * radius * (PI * radius + reach); }
float canopyGap(float density, float radius, float reach) { return exp(-crownsMet(density, radius, reach)); }
// How much of the sky a stand leaves to what lies under it.
float skyGap(Forest wood) { return canopyGap(wood.density, CROWN_RADIUS * wood.height, 1.55 * wood.height); }

// How much of the sun gets down to a height in a stand, on the mean over `tall` metres of it: the farther up, the fewer crowns stand above, and the
// narrower they are. An eye with the sun behind it sees what that reaches.
float sunWithin(Forest wood, float height, float tall, float3 sun, float3 view) {
    float met = crownsMet(wood.density * wood.leaves, CROWN_RADIUS * wood.height, wood.height * length(sun.xy) / max(sun.z, LOW_SUN)) * (1 - pow(0.5 + 0.5 * dot(view, sun), 40));
    float over = saturate(1 - height / max(wood.height, 1)), wide = 1 + met * tall * tall / (6 * wood.height * wood.height + 1);
    return exp(-met * over * over / wide) * rsqrt(wide);
}

// Projected area missing as plants shrink, averaged over instanceAt's uniform seed.
float missingCrowns(float distance, float range) {
    float t = 2 - 2 * rangeFade(distance, range);
    float a = saturate(t - 1);
    float b = saturate(t);
    return 1 - a - (b * b * b - a * a * a) / 3;
}

// A wood without the trees that are drawn at a distance. The `lower` share of them gives out first, which is more in one of conifers.
static const float LOWER = 0.44, LOWER_CONIFERS = 0.65;
Forest undrawn(Forest wood, float distance, float lower = LOWER) {
    float tall = missingCrowns(distance, g.treeRange);
    wood.density *= lerp(tall, missingCrowns(distance, g.canopyRange), lower);
    wood.height *= lerp(0.7, 1, tall);
    return wood;
}

// The wood that stands between a place and the sun, by what grows there and half way up the ray. It shades a clearing, and the edge that faces the
// sun is bright.
Forest sunward(Forest wood, float3 at, float3 sun) {
    Forest there = nearbyForest(at.xy + sun.xy * (0.4 * max(wood.height, 12) / max(sun.z, LOW_SUN)));
    Forest before = { 0.4 * wood.density + 0.6 * there.density, max(wood.height, there.height), wood.leaves };
    return before;
}

// Whether the maps of the sun hold all the shade of a wood. They know the trees that are drawn, as far as they reach.
bool mapped(float3 at, float beyond) { return beyond <= 0 && length(at) < 0.75 * min(g.canopyRange, g.treeRange); }

// The sun that a point some metres up in a wood takes.
float sunAmong(Forest wood, float3 at, float height, float tall, float shadow, float beyond, float3 view) {
    if (mapped(at, beyond)) return shadow;
    float3 sun = sunAt(at.xy);
    Forest before = sunward(wood, at, sun);
    if (before.density <= 0) return lerp(shadow, 1, beyond);
    return lerp(shadow * sunWithin(undrawn(before, length(at)), height, tall, sun, view), sunWithin(before, height, tall, sun, view), beyond);
}

float sunlitUnder(float3 at, float3 normal, Forest wood, float3 view, float contactLight) {
    float beyond;
    float lit = sunlit(at, normal, 0, beyond) * contactLight;
    return sunAmong(wood, at, 0, 0, lit, beyond, view);
}

// An unresolved crown casts a disc and a strip down the sightline. They stand closer in some `clumps`.
float treeCover(float3 at, float density, float radius, float reach, float2 clumps, float pixel) {
    float patch = density * (1 + (1 - density) * (1.30 * clumps.x + 0.73 * clumps.y));
    // Where its trees are too far to draw, an open stand is still made of whole crowns.
    float open = 9 * density * (1 - density) * smoothstep(0.4, 1.0, pixel);
    if (open > 0.3) patch += (open - 0.3) * (grain(worldAt(at), 16, 0.3 * pixel).x - GRAIN.x);
    return 1 - canopyGap(saturate(patch), radius, reach);
}

static const float3 TWIGS = float3(0.092, 0.079, 0.066);
static const float3 AMONG_LIMBS = float3(1.12, 1.01, 0.82); // What is left of the light of the sky that finds its way between them.
// The share of them that shows snow, which lies along their upper sides.
float snowOnTwigs(float3 view) { return 0.3 * smoothstep(-0.6, 1, view.z); }

// How much of a wood bears needles, by the share of that in its biomes. Conifers take the cold slopes of any land in the north, as `conifers` in worldgen.
float needleShare(float needles, float2 rel, float temp) { return max(needles, 0.9 * smoothstep(0.07, 0.24, sineLatitude(rel)) * smoothstep(7, 3, temp)); }

// The shares of a stand that bear needles and that let their leaves go.
struct Kinds { float needles, sheds; };

Kinds kindsOf(float3 at, float needles, float sheds) {
    if (needles < 0.9) needles = needleShare(needles, at.xy, climateAt(at.xy, g.eye.z + at.z).temperature);
    Kinds k = { needles, min(sheds, 1.05 - needles) };
    return k;
}

Kinds kindsOf(float3 at, BiomeBlend b) {
    float2 shares = 0;
    for (uint i = 0; i < 4 && b.biomes.weight[i] > 0; i++) shares += b.biomes.weight[i] * float2(looks[b.biomes.id[i]].ground.needles, looks[b.biomes.id[i]].ground.sheds);
    return kindsOf(at, shares.x, shares.y);
}

// How far a far stand has turned, and how much of it is bare.
Leafage standLeafage(float3 at, Kinds k) {
    Leafage l = leafageOf(at.xy, g.eye.z + at.z, 0);
    l.shed *= k.sheds;
    l.turned *= k.sheds;
    return l;
}

// The rough top of a wood as far as a pixel can tell it: crowns, `clumps` of them, and stands of other trees and ages. How far its leaves are of the
// paler kind, and how bright it is against its mean, for the gaps are dark.
float2 canopyRelief(float3 p, float3 view, float2 clumps, float pixel) {
    static const float PERIOD = 64, TALL = 13; // Of the crowns, in metres. They are some 16 m wide.
    float2 sum = float2(0.3, 1) + 0.6 * clumps + 0.6 * (grain(p, 1024, pixel) - GRAIN);
    float told = smoothstep(16, 5, pixel);
    if (told > 0) {
        // The eye's ray comes down through their domes. The first that it meets hides the rest, and at a slant only the tops show.
        float3 wave = windings(p, PERIOD), foot = mul(CUT, p / PERIOD + float3(0, 0, wave.x + wave.y + wave.z));
        float3 rise = mul(CUT, float3(view.xy / max(view.z, 0.1), 0)) * (TALL / PERIOD), dome;
        [unroll] for (int i = 0; i < 3; i++) dome[i] = 1.7 * noiseVolume.SampleLevel(foot + (0.8 - 0.3 * i) * rise, max(0, log2(0.6 * pixel))).y - 0.35;
        float top = dome.x > 0.8 ? dome.x : dome.y > 0.5 ? dome.y : dome.z;
        sum += told * (top - lerp(0.59, 0.46, smoothstep(0.3, 1, view.z))) * float2(0.5, 1.4);
    }
    return float2(saturate(sum.x), max(sum.y, 0.12));
}

// The same wood once its leaves have fallen.
Forest bared(Forest wood, Leafage l) {
    wood.leaves = 1 - 0.65 * l.shed;
    return wood;
}

// Grain some pixels wide for what stands upright on the ground, so many times as `tall`: the flatter the eye looks, the farther its cells reach along
// the ground. They are laid out for some ways to look and some lengths, and so keep their places as the eye moves. Where two of these meet each
// pixel takes one.
float standing(Shading x, float3 normal, float tall) {
    static const int WAYS = 64;
    float2 p = worldAt(x.at).xy, away = sheetOf(x.at.xy);
    float along = (abs(x.view.z) + tall * length(x.view.xy)) * normal.z / max(dot(x.view, normal), 0.05);
    float3 cell = float3(atan2(away.y, away.x) * (WAYS / (2 * PI)), log2(6 * x.pixel * float2(1, along)));
    cell = floor(cell + lerp(0.3, 0.7, unpackSeed(pixelSeed(uint2(screenUV(project(x.at)) * g.screen)))));
    float2 way = unitVector(cell.x * (2 * PI / WAYS)), q = float2(dot(float2(-way.y, way.x), p), dot(way, p)) * exp2(-cell.yz);
    // A cut that never meets the same place of the volume again.
    return noiseVolume.SampleLevel(q.x * float3(0.54, 0.16, 0.83) + q.y * float3(-0.61, 0.76, 0.25) + 0.37 * (int(cell.x) & (WAYS - 1)), 1).y - GRAIN.y;
}

// The same as it shades what stands in it. Between slender cones the sun finds its way down.
Forest shading(Forest wood, float3 at, Kinds k) {
    wood = bared(wood, standLeafage(at, k));
    wood.leaves *= lerp(1, 0.17, k.needles);
    return wood;
}

float3 crownColour(float pale, BiomeBlend b, Leafage l) {
    return lerp(lerp(b.pal.canopyA, b.pal.canopyB, pale), float3(0.130, 0.078, 0.024), saturate(l.turned * (0.35 + 1.3 * pale)));
}

// How much of the sun the crowns that an eye sees of a wood catch, past those `before` them. They stand upright, so that a low sun lights them from
// the side, and the eye sees the more of their shade the farther it stands from the sun. It passes through `bare` ones, and lights them all round.
float sidelit(Forest wood, Forest before, float bare, float3 view, float3 sun) {
    float along = dot(view, sun), radius = CROWN_RADIUS * wood.height;
    float seen = max(crownsMet(wood.density * wood.leaves, radius, wood.height * length(view.xy) / max(view.z, LOW_SUN)), 1e-3);
    float met = crownsMet(before.density * wood.leaves, radius, wood.height * length(sun.xy) / max(sun.z, LOW_SUN));
    // Of full ones some stand out above the rest.
    met *= lerp(0.5 * (1 - pow(0.5 + 0.5 * along, 40)), 1, bare);
    float lit = seen / (seen + met) * (1 - exp(-seen - met)) / (1 - exp(-seen));
    float turn = acos(clamp(dot(flatDirection(view), flatDirection(sun)), -1, 1)), round = ((PI - turn) * cos(turn) + sin(turn)) / PI; // Of a pillar.
    float top = 0.5 * view.z, side = length(view.xy);
    return lit * lerp(1.3 * (top * sun.z + 0.785 * side * round * length(sun.xy)) / (top + side), 0.40 + 0.15 * along, bare);
}

// A closed wood returns some 3.5, 4 and 1.5 % of red, green and blue to an eye above it. With the
// sun behind the eye no shade shows between its leaves.
float3 wooded(float3 bare, Forest wood, float3 normal, Shading x, Light light, BiomeBlend b) {
    float3 view = x.view, sun = x.toSun;
    Kinds kinds = kindsOf(x.at, b);
    float needles = kinds.needles;
    Leafage l = standLeafage(x.at, kinds);
    wood = bared(wood, l);
    Forest rest = undrawn(wood, length(x.at), lerp(LOWER, LOWER_CONIFERS, needles));
    float reach = rest.height * length(view.xy) * normal.z / max(dot(view, normal), 0.05);
    float2 clumps = grain(worldAt(x.at), 128, x.pixel) - GRAIN;
    float cover = treeCover(x.at, rest.density * rest.leaves, CROWN_RADIUS * rest.height, reach, clumps, x.pixel);
    if (cover <= 0) return bare;
    float2 relief = canopyRelief(worldAt(x.at), view, clumps, x.pixel);
    float3 crowns = crownColour(relief.x, b, l) / PI * lerp(1.45, 0.95, needles);
    float facing = saturate(0.6 * dot(normal, sun) + 0.4), behind = pow(0.5 + 0.5 * dot(view, sun), 8);
    float sheen = pow(saturate(dot(normal, normalize(view + sun))), 14.0) * 0.0027
                + pow(1.0 - saturate(dot(normal, view)), 4.0) * 0.0016;
    float3 direct = light.sun * (crowns * facing * facing * (0.59 * relief.y * (1 + 0.55 * behind)) + sheen * facing);
    float3 ambient = crowns * diffuseLight(light, 0, normal) * (0.69 * lerp(1, relief.y, 0.85));
    float3 colour = direct + ambient;
    float snow = lyingSnow(x.at);
    if (max(l.shed, snow) > 0) {
        // Limbs and snow show how crowns stand in the light. Groups of them stand out at every size, the less the more of them a pixel holds.
        float rough = max(1 + lerp(7, 10, l.shed) * standing(x, normal, lerp(1, 2, needles)) * min(rsqrt(x.pixel), 0.7), 0.15);
        float3 lit = (light.sun * (sidelit(wood, sunward(wood, x.at, sun), l.shed, view, sun) * rough) + AMONG_LIMBS * diffuseLight(light, 0, normal) * (0.65 + 0.65 * rough)) / PI;
        colour = lerp(lerp(colour, lit * TWIGS, l.shed), lit * SNOW, snow * lerp(0.25, lerp(0.4, snowOnTwigs(view), l.shed), max(needles, l.shed)));
    }
    return lerp(bare, colour, cover);
}

// Average sun over the forest floor before applying the receiver's own shadow.
// `below` is the light that the open country returns from under the horizon.
float3 underCanopy(inout Light light, Forest wood, float height, float sun, Ambient ambient,
                   float3 at, float3 ground, float3 below) {
    float under = 1 - smoothstep(0.30, 1.0, height / max(wood.height, 1));
    float gap = skyGap(wood);
    float3 beam = levelSun(light);
    // The horizon still lights a closed stand. Transmitted sunlight is greener.
    float3 transmitted = light.sky * float3(0.39, 0.40, 0.39) + beam * float3(0.076, 0.085, 0.062);
    // Loaded needles pass little. Snow scatters the sky and the sun between the trunks as they are.
    transmitted = lerp(transmitted, light.sky * 0.44 + beam * 0.030, saturate(1.6 * luma(ground) - 0.3));
    float3 floorSky = lerp(transmitted, light.sky, gap);
    float3 bounce = (floorSky + beam * lerp(gap, sun, 0.35)) * ground;
    bounce = lerp(bounce, below, gap);
    float3 sky = light.sky;
    light.sky = lerp(sky, floorSky, under);
    localLight(at, sky, light, bounce);
    // Unresolved gaps still transmit diffuse light in dense local volumes.
    const bool probed = (g.rays & LAYOUT_RAYS_CANOPY) != 0;
    if (!probed) light.sky = max(light.sky, transmitted * (0.59 * under * (1 - gap)));
    // Light goes on bouncing between the walls of a hollow, so one among snow is hardly darker.
    float3 open = ambient.visibility / (1 - ground * (1 - ambient.visibility));
    if (!tracesPixels()) s_around.tint *= open;
    light.sky = light.sky * open + ambient.transfer;
    light.sun *= sun;
    return bounce * open + ambient.transfer;
}

float3 forestFloor(float forest) {
    return lerp(float3(0.074, 0.108, 0.042), float3(0.062, 0.049, 0.032), forest);
}

// Bare soil, as it lights what stands beside it.
static const float3 TRODDEN = float3(0.29, 0.265, 0.215);

// The colour of the ground that light bounces from.
float3 groundBounce(float forest, Shares cover) {
    float3 pigment = lerp(lerp(forestFloor(forest), TRODDEN, cover.earth), float3(0.23, 0.21, 0.18), cover.rock);
    return lerp(lerp(lerp(pigment, float3(0.52, 0.42, 0.30), cover.sand), iceColour(0.3), saturate(3 * cover.ice - 1)), SNOW, cover.snow);
}
