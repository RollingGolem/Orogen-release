implementing orogen;

// The looks of the biomes and of the rocks as data, in linear RGB: one function to a biome, each naming what sets it apart. A place
// blends those around it. A texel of the map holds the biome in its low four bits, and the rock above them.
[[vk::binding(BIND_BIOMES, 0)]] Texture2D<uint> biomes;
// Roots of the light that the ground throws back where it lies bare, as satellites have measured it, and how sure that is.
[[vk::binding(BIND_HUES, 0)]] Sampler2D<float4> hues;

struct Palette {
    float3 sandTint;
    float3 canopyA, canopyB;
    float3 turfTint = 0; // The mean of its grass in summer, which `lookCompute` works out.
};

// The natural haze of the air: extinction per metre over the land, beyond that of a clear day,
// and the share of light its dust keeps. The light and the sky give it its colour.
struct Haze {
    float density = 0;
    float3 tint = 1;
};

struct GroundLook {
    float mossLoss = 0, rockBias = 0, sheen = 0;
    float wearLoss = 0; // Share of the bare, parched soil that turf covers.
    float frozen = 0; // How far frost keeps algae off the rock.
    float silt = 0; // How far its lakes and rivers lie in silt, which buries all but their cliffs.
    float moss = 0; // How far moss creeps over what falls in its woods.
    float needles = 0; // How much of that is needles.
    float winter = 0; // Share of the year that its plants rest through, and drink little.
    float swept = 0; // How far the wind off a sea keeps its plants down to a close mat.
    float sheds = 0; // How much of its woods lets its leaves go before winter. None of its trees does if that is nothing.
};

// Two tones that noise mixes and how far they replace the soil of the climate, then the colours
// of scattered patches and of watered ground.
struct SoilLook {
    float3 dark = 0, light = 0;
    float weight = 0;
    float3 patch = 0;
    float patchWeight = 0;
    float3 oasis = 0;
    float oasisWeight = 0;
};

// The root and the tip of a blade of grass.
struct GrassColours {
    float3 base, tip;
};

static const GrassColours GREEN_GRASS = { float3(0.023, 0.044, 0.014), float3(0.126, 0.176, 0.056) };
static const GrassColours DRY_GRASS = { float3(0.078, 0.056, 0.024), float3(0.28, 0.197, 0.082) };
static const GrassColours RIPE_GRASS = { float3(0.082, 0.056, 0.0205), float3(0.31, 0.200, 0.070) }; // Yellow and russet, before the sun bleaches it
static const GrassColours STRAW_GRASS = { float3(0.112, 0.087, 0.055), float3(0.34, 0.274, 0.180) }; // to straw.
static const GrassColours RUSSET_GRASS = { float3(0.055, 0.037, 0.029), float3(0.200, 0.135, 0.108) };
static const GrassColours COLD_GRASS = { float3(0.025, 0.046, 0.021), float3(0.118, 0.148, 0.067) };
static const GrassColours WOOD_GRASS = { float3(0.021, 0.051, 0.023), float3(0.112, 0.161, 0.068) };
static const GrassColours OASIS_GRASS = { float3(0.044, 0.061, 0.021), float3(0.169, 0.176, 0.069) };

struct GrassLook {
    GrassColours colours = GREEN_GRASS;
    float weight = 0; // How far it replaces the climate's grass.
    float height = 1;
    float flowers = 1; // Share of the flowers that remain.
};

// Rock from its shaded beds to its pale ones, the share of its beds that have parted into columns or blocks, how far it lies in beds, and how unlike
// these are.
struct RockLook {
    float3 dark, light;
    float columns = 0, bedded = 0, banded = 0;
};

struct Look {
    Palette pal;
    RockLook rock; // Of the kind of rock whose ID is the row's, whatever biome that is.
    Haze haze = {};
    GroundLook ground = {};
    SoilLook soil = {};
    GrassLook grass = {};
    float dust = 0; // How far sand scours its stones and settles on them.
    float3 petals[3]; // Of daisies, of cups and of stars.
};

static const float3 HILL_FLOWERS[3] = { float3(0.78, 0.62, 0.15), float3(0.82, 0.78, 0.70), float3(0.68, 0.35, 0.52) };
static const float3 MEADOW_FLOWERS[3] = { float3(0.84, 0.82, 0.75), float3(0.30, 0.17, 0.60), float3(0.84, 0.61, 0.066) }; // Only planted poppies are red.
static const float3 SPRING_FLOWERS[3] = { float3(0.86, 0.85, 0.78), float3(0.88, 0.66, 0.070), float3(0.90, 0.72, 0.16) };
static const float3 COLD_FLOWERS[3] = { float3(0.78, 0.64, 0.14), float3(0.55, 0.72, 0.86), float3(0.84, 0.84, 0.80) };
static const float3 LAUREL_FLOWERS[3] = { float3(0.76, 0.36, 0.46), float3(0.86, 0.70, 0.74), float3(0.58, 0.42, 0.68) };
static const float3 JUNGLE_FLOWERS[3] = { float3(0.82, 0.30, 0.12), float3(0.76, 0.22, 0.42), float3(0.86, 0.66, 0.13) };

// Coasts and islands: windblown turf over beds of dark lava.
Look seaLook() {
    Look l = {};
    l.pal = { float3(0.52, 0.45, 0.34),
              float3(0.030, 0.058, 0.030), float3(0.082, 0.110, 0.047) };
    l.soil = { float3(0.034, 0.058, 0.029), float3(0.122, 0.128, 0.058), 0.60, float3(0.150, 0.112, 0.058), 0.70 };
    l.grass = { { float3(0.029, 0.045, 0.0095), float3(0.121, 0.155, 0.036) }, 1, 0.5, 0.2 };
    l.ground.wearLoss = 0.6;
    l.ground.moss = 0.5;
    l.ground.needles = 0.2;
    l.ground.swept = 1;
    l.ground.sheds = 0.8;
    l.haze.density = 0.000002;
    l.petals = HILL_FLOWERS;
    return l;
}

// Bare till and frost-shattered peaks that stand out of the ice.
Look iceLook() {
    Look l = {};
    l.pal = { float3(0.235, 0.230, 0.215),
              float3(0.034, 0.048, 0.028), float3(0.076, 0.086, 0.042) };
    l.soil = { float3(0.082, 0.078, 0.070), float3(0.190, 0.180, 0.163), 0.90, float3(0.130, 0.120, 0.100), 0.50 };
    l.ground.frozen = 1;
    l.haze.density = -0.000005;
    l.petals = COLD_FLOWERS;
    return l;
}

// Beyond the trees, where summer is cool: grass, sedge and russet heath between frost-heaved stones.
Look tundraLook() {
    Look l = {};
    l.pal = { float3(0.37, 0.35, 0.32),
              float3(0.026, 0.036, 0.016), float3(0.060, 0.065, 0.024) };
    l.soil = { float3(0.042, 0.044, 0.023), float3(0.118, 0.097, 0.045), 0.75, float3(0.140, 0.092, 0.048), 0.72 };
    l.grass = { { float3(0.030, 0.036, 0.016), float3(0.135, 0.122, 0.050) }, 0.85, 0.7, 0.8 };
    l.ground.rockBias = 0.05;
    l.ground.wearLoss = 0.4;
    l.ground.frozen = 0.5;
    l.ground.moss = 0.6;
    l.ground.swept = 0.6;
    l.ground.sheds = 0.9;
    l.haze.density = 0.000002;
    l.petals = COLD_FLOWERS;
    return l;
}

// Spruce and pine over needles and feather moss, on the grey granite of old shields.
Look taigaLook() {
    Look l = {};
    l.pal = { float3(0.40, 0.38, 0.34),
              float3(0.023, 0.038, 0.018), float3(0.057, 0.069, 0.023) };
    l.soil = { float3(0.035, 0.061, 0.035), float3(0.118, 0.112, 0.062), 0.80, float3(0.140, 0.094, 0.050), 0.68 };
    l.grass = { COLD_GRASS, 0.85, 0.82, 0.8 };
    l.ground.frozen = 0.5;
    l.ground.moss = 0.9;
    l.ground.needles = 0.9;
    l.ground.sheds = 0.15;
    l.haze.density = 0.000006;
    l.petals = COLD_FLOWERS;
    return l;
}

// Conifers among broad leaves over dark slate, damp and mossy.
Look mixedLook() {
    Look l = {};
    l.pal = { float3(0.50, 0.45, 0.36),
              float3(0.016, 0.033, 0.012), float3(0.049, 0.069, 0.020) };
    l.soil = { float3(0.030, 0.056, 0.028), float3(0.110, 0.140, 0.056), 0.85, float3(0.108, 0.096, 0.047), 0.57 };
    l.grass = { WOOD_GRASS, 0.86, 0.74, 0.5 };
    l.ground.rockBias = 0.06;
    l.ground.sheen = 0.055;
    l.ground.wearLoss = 0.6;
    l.ground.silt = 0.4;
    l.ground.moss = 0.9;
    l.ground.needles = 0.55;
    l.ground.sheds = 0.5;
    l.haze.density = 0.000006;
    l.petals = HILL_FLOWERS;
    return l;
}

// Oak, beech and lime on deep loam, meadows between them, and pale limestone below.
Look broadleafLook() {
    Look l = {};
    l.pal = { float3(0.56, 0.49, 0.36),
              float3(0.014, 0.026, 0.006), float3(0.034, 0.048, 0.010) };
    l.soil = { float3(0.040, 0.080, 0.024), float3(0.142, 0.174, 0.052), 0.88, float3(0.200, 0.180, 0.068), 0.62 };
    l.grass = { { float3(0.035, 0.068, 0.016), float3(0.190, 0.240, 0.063) }, 0.79, 1, 1.24 };
    l.ground.wearLoss = 0.85;
    l.ground.silt = 1;
    l.ground.moss = 0.5;
    l.ground.needles = 0.1;
    l.ground.sheds = 0.95;
    l.haze.density = 0.000008;
    l.petals = MEADOW_FLOWERS;
    return l;
}

// Glossy evergreens on steep ground that mist keeps wet.
Look laurelLook() {
    Look l = {};
    l.pal = { float3(0.55, 0.47, 0.35),
              float3(0.015, 0.027, 0.011), float3(0.044, 0.052, 0.017) };
    l.soil = { float3(0.034, 0.062, 0.034), float3(0.108, 0.126, 0.058), 0.71, float3(0.142, 0.092, 0.052), 0.58 };
    l.grass = { WOOD_GRASS, 0.5, 1, 0.6 };
    l.ground.sheen = 0.055;
    l.ground.wearLoss = 0.6;
    l.ground.silt = 0.3;
    l.ground.moss = 0.9;
    l.ground.needles = 0.1;
    l.haze.density = 0.000014;
    l.petals = LAUREL_FLOWERS;
    return l;
}

// Grey-green scrub and open pine woods on bleached limestone.
Look maquisLook() {
    Look l = {};
    l.pal = { float3(0.56, 0.48, 0.35),
              float3(0.033, 0.046, 0.024), float3(0.081, 0.082, 0.042) };
    l.soil = { float3(0.052, 0.056, 0.034), float3(0.178, 0.146, 0.076), 0.75, float3(0.098, 0.104, 0.054), 0.82 };
    l.grass = { DRY_GRASS, 0.5, 0.9, 0.8 };
    l.ground.rockBias = 0.05;
    l.ground.needles = 0.35;
    l.haze.density = 0.000010;
    l.petals = MEADOW_FLOWERS;
    return l;
}

// Feather grass, bleached for most of the year, over chestnut soil.
Look steppeLook() {
    Look l = {};
    l.pal = { float3(0.50, 0.41, 0.27),
              float3(0.030, 0.041, 0.021), float3(0.074, 0.077, 0.034) };
    l.soil = { float3(0.058, 0.048, 0.028), float3(0.220, 0.172, 0.084), 0.80, float3(0.080, 0.094, 0.042), 0.90, float3(0.072, 0.097, 0.039), 0.65 };
    l.grass = { DRY_GRASS, 0.85, 1, 0.4 };
    l.ground.silt = 0.8;
    l.ground.sheds = 0.9;
    l.haze.density = 0.000004;
    l.petals = HILL_FLOWERS;
    return l;
}

// Tan sandstone and dunes. Only water brings out green.
Look desertLook() {
    Look l = {};
    l.pal = { float3(0.50, 0.370, 0.225),
              float3(0.047, 0.060, 0.026), float3(0.092, 0.095, 0.044) };
    l.soil = { float3(0.112, 0.080, 0.045), float3(0.300, 0.213, 0.127), 0.66, float3(0.160, 0.120, 0.063), 0.85, float3(0.063, 0.083, 0.042), 0.94 };
    l.grass = { DRY_GRASS, 1, 1, 0.12 };
    l.ground.mossLoss = 1;
    l.ground.silt = 0.6;
    l.dust = 1;
    l.haze = { 0.000024, float3(0.99, 0.97, 0.92) };
    l.petals = HILL_FLOWERS;
    return l;
}

// Tall golden grass and flat crowns on red earth.
Look savannaLook() {
    Look l = {};
    l.pal = { float3(0.50, 0.36, 0.22),
              float3(0.033, 0.044, 0.020), float3(0.081, 0.082, 0.035) };
    l.soil = { float3(0.066, 0.047, 0.028), float3(0.250, 0.182, 0.086), 0.78, float3(0.084, 0.094, 0.040), 0.88, float3(0.072, 0.097, 0.039), 0.65 };
    l.grass = { DRY_GRASS, 0.8, 1.35, 0.13 };
    l.ground.silt = 0.9;
    l.dust = 0.25;
    l.haze = { 0.000018, float3(0.995, 0.985, 0.96) };
    l.petals = HILL_FLOWERS;
    return l;
}

// Close crowns over dark clay, in air full of vapour.
Look jungleLook() {
    Look l = {};
    l.pal = { float3(0.54, 0.46, 0.33),
              float3(0.0135, 0.025, 0.0083), float3(0.035, 0.046, 0.0126) };
    l.soil = { float3(0.036, 0.066, 0.029), float3(0.095, 0.098, 0.045), 0.40, float3(0.120, 0.074, 0.042), 0.60 };
    l.grass = { { float3(0.050, 0.090, 0.018), float3(0.200, 0.270, 0.055) }, 1, 1.12, 0.08 };
    l.ground.silt = 1;
    l.ground.moss = 0.5;
    l.haze.density = 0.000016;
    l.petals = JUNGLE_FLOWERS;
    return l;
}

RockLook rockLook(uint id) {
    static_assert(ROCK_COUNT == 9, "rockLook needs a row for every kind of rock");
    switch (id) {
    case ROCK_SANDSTONE: { RockLook r = { float3(0.215, 0.128, 0.078), float3(0.46, 0.315, 0.200), 0.5, 0, 1 }; return r; }
    case ROCK_SHALE: { RockLook r = { float3(0.150, 0.136, 0.118), float3(0.40, 0.355, 0.285), 0, 0, 1 }; return r; }
    case ROCK_LIMESTONE: { RockLook r = { float3(0.255, 0.245, 0.220), float3(0.56, 0.535, 0.475), 0.25, 0, 0.7 }; return r; }
    case ROCK_BASALT: { RockLook r = { float3(0.071, 0.064, 0.060), float3(0.180, 0.164, 0.152), 0.8, 0, 0.25 }; return r; }
    case ROCK_TUFF: { RockLook r = { float3(0.190, 0.160, 0.135), float3(0.43, 0.37, 0.305), 0.3, 0, 0.6 }; return r; }
    case ROCK_GRANITE: { RockLook r = { float3(0.205, 0.198, 0.190), float3(0.45, 0.43, 0.40) }; return r; }
    case ROCK_GABBRO: { RockLook r = { float3(0.105, 0.108, 0.104), float3(0.26, 0.255, 0.235) }; return r; }
    case ROCK_GNEISS: { RockLook r = { float3(0.140, 0.138, 0.136), float3(0.37, 0.355, 0.335) }; return r; }
    default: { RockLook r = { float3(0.165, 0.150, 0.130), float3(0.38, 0.35, 0.30) }; return r; } // Loose ground holds stones of many kinds.
    }
}

Look biomeLook(uint id) {
    static_assert(BIOME_COUNT == 12, "biomeLook needs a row for every biome");
    switch (id) {
    case BIOME_ICE: return iceLook();
    case BIOME_TUNDRA: return tundraLook();
    case BIOME_TAIGA: return taigaLook();
    case BIOME_MIXED: return mixedLook();
    case BIOME_BROADLEAF: return broadleafLook();
    case BIOME_LAUREL: return laurelLook();
    case BIOME_MAQUIS: return maquisLook();
    case BIOME_STEPPE: return steppeLook();
    case BIOME_DESERT: return desertLook();
    case BIOME_SAVANNA: return savannaLook();
    case BIOME_JUNGLE: return jungleLook();
    default: return seaLook();
    }
}

// What a plant's tint id selects: a biome with its grass as it stands there, or a variant of one.
Look tintLook(uint id) {
    static_assert(TINT_COUNT == BIOME_COUNT + 3, "tintLook needs a row for every tint past the biomes");
    Look l = biomeLook(id == TINT_OASIS ? BIOME_DESERT : id == TINT_PARCHED ? BIOME_STEPPE : id == TINT_SPRING ? BIOME_BROADLEAF : id);
    l.grass.colours.base = lerp(GREEN_GRASS.base, l.grass.colours.base, l.grass.weight);
    l.grass.colours.tip = lerp(GREEN_GRASS.tip, l.grass.colours.tip, l.grass.weight);
    if (id == TINT_OASIS) l.grass.colours = OASIS_GRASS;
    if (id == TINT_PARCHED) {
        l.grass.colours = DRY_GRASS;
        l.ground.mossLoss = 1;
    }
    if (id == TINT_SPRING) l.petals = SPRING_FLOWERS;
    return l;
}

// Those rows, baked once: the biomes, then the tints. Read them field by field, or a whole row loads.
[[vk::binding(BIND_LOOKS, 0)]] StructuredBuffer<Look> looks;
[[vk::binding(BIND_LOOKS, 0)]] RWStructuredBuffer<Look> looksOut;
static const uint TINTS = BIOME_COUNT;

// The kind of rock that a stone is of, and the biome whose ground stands for that around it, from its tint.
uint kindOf(uint tint) { return tint & (1u << ROCK_KIND_BITS) - 1; }
uint zoneOf(uint tint) { return ROCK_ZONES[tint >> ROCK_KIND_BITS]; }

[shader("compute")]
[numthreads(LAYOUT_LOOKS, 1, 1)]
void lookCompute(uint3 id : SV_DispatchThreadID) {
    static_assert(LAYOUT_LOOKS == TINTS + TINT_COUNT, "the host has room for every row");
    Look l = id.x < TINTS ? biomeLook(id.x) : tintLook(id.x - TINTS);
    GrassColours grass = id.x < TINTS ? tintLook(id.x).grass.colours : l.grass.colours;
    l.pal.turfTint = 0.5 * (grass.base + grass.tip);
    if (id.x < ROCK_COUNT) l.rock = rockLook(id.x);
    l.rock.bedded = ROCK_BEDDED >> id.x & 1;
    static const float WINTERS[BIOME_COUNT] = BIOME_WINTERS;
    if (id.x < TINTS) l.ground.winter = WINTERS[id.x];
    looksOut[id.x] = l;
}

// Up to four active IDs blended from the four bilinear corners, sorted by ascending ID.
// Unused trailing slots carry zero weight.
struct Blend4 {
    uint4 id;
    float4 weight;
};

Blend4 blend4(uint4 ids, float4 weights) {
    if (all(ids == ids.x)) {
        Blend4 one = { uint4(ids.x, 0, 0, 0), float4(1, 0, 0, 0) };
        return one;
    }
    #define SWAP4(a, b) if (ids[a] > ids[b]) { uint ti = ids[a]; ids[a] = ids[b]; ids[b] = ti; float tw = weights[a]; weights[a] = weights[b]; weights[b] = tw; }
    SWAP4(0, 1); SWAP4(2, 3); SWAP4(0, 2); SWAP4(1, 3); SWAP4(1, 2);
    #undef SWAP4
    uint outId[4] = { 0, 0, 0, 0 };
    float outW[4] = { 0, 0, 0, 0 };
    uint count = 0;
    [unroll] for (uint k = 0; k < 4; k++) {
        float w = weights[k];
        if (w <= 0) continue;
        uint id = ids[k];
        if (count > 0 && outId[count - 1] == id) {
            outW[count - 1] += w;
        } else {
            outId[count] = id;
            outW[count] = w;
            count++;
        }
    }
    Blend4 out = { uint4(outId[0], outId[1], outId[2], outId[3]), float4(outW[0], outW[1], outW[2], outW[3]) };
    return out;
}

struct BiomeBlend {
    Palette pal;
    RockLook rock;
    Blend4 biomes;
    Cured cured; // Of its grass.
    float3 grit; // The tone that the rock around gives its sand, against that of rock of all kinds.
    float4 hue; // Of its bare ground, and how sure that is.
    float soil; // How much better than elsewhere it keeps water, over kilometres.
};

float biomeShare(BiomeBlend b, uint id) {
    return dot(float4(b.biomes.id == id), b.biomes.weight);
}

GrassColours curedGrass(Cured cured) {
    GrassColours dead = { lerp(lerp(RIPE_GRASS.base, STRAW_GRASS.base, cured.bleached), RUSSET_GRASS.base, 0.8 * cured.russet),
                          lerp(lerp(RIPE_GRASS.tip, STRAW_GRASS.tip, cured.bleached), RUSSET_GRASS.tip, 0.8 * cured.russet) };
    return dead;
}

// The mean tint of a sward by the time of year.
float3 ripe(float3 turfTint, Cured cured) {
    GrassColours dead = curedGrass(cured);
    return lerp(turfTint, 0.5 * (dead.base + dead.tip), cured.share);
}

// The four texels of their map around a place on the sheet, and the share of each.
uint4 biomesAround(float2 sheet, out float4 shares) {
    float2 coord = clamp(sheet / ROOT * LAYOUT_MAP - 0.5, 0, LAYOUT_MAP - 1.001);
    int2 base = int2(coord);
    uint4 ids;
    [unroll] for (int k = 0; k < 4; k++) ids[k] = biomes.Load(int3(base + int2(k & 1, k >> 1), 0));
    shares = bilinearWeights(coord - base);
    return ids;
}

// Where kinds of ground meet, each holds out in patches of its own rather than fade into the next over the eight kilometres from texel to texel.
Blend4 frayed(Blend4 b, float2 fray) {
    float4 way = 2.4 * b.id, lead = pow(b.weight * exp2(9 * (fray.x * cos(way) + fray.y * sin(way))), 5);
    lead = select(b.weight > 0, max(lead, 1e-20), 0); // A slot in use must not run out.
    b.weight = lead / dot(lead, 1);
    return b;
}

float4 hueAt(float2 sheet) {
    float4 hue = hues.SampleLevel(sheet / ROOT, 0);
    return float4(hue.rgb * hue.rgb, hue.a);
}

// Rock has most of the hue of the ground that it weathers to. Its kind tells better how dark it is, for shade and plants darken what is seen from above.
RockLook measured(RockLook rock, float4 hue) {
    float3 mean = lerp(rock.dark, rock.light, 0.35), seen = max(hue.rgb, 0.001);
    float3 tone = lerp(1, pow(seen / luma(seen) * luma(mean) / mean, 0.8), hue.a);
    rock.dark *= tone;
    rock.light *= tone;
    return rock;
}

// The biomes around a place. `warp`, of two kilometres' grain, frays the borders of them and of the kinds of rock. Biomes also reach into each other
// in fingers and patches kilometres long.
BiomeBlend biomeAt(float3 at, float2 warp) {
    float2 fray = warp - GRAIN, sheet = g.rootUv * ROOT + sheetOf(at.xy) + 4200 * fray;
    float4 shares;
    uint4 ids = biomesAround(sheet, shares);
    BiomeBlend result = (BiomeBlend)0;
    float2 far = 0;
    if (any((ids & 15) != BIOME_SEA)) {
        far = grain(float3(sheet, 0), 16384, 0) - GRAIN;
        fray += far;
        result.soil = far.x;
    }
    // Terrain lies in beds by the shares at the place itself, as `Patch::enter` has it in worldgen.
    float4 plain;
    uint4 kinds = biomesAround(g.rootUv * ROOT + sheetOf(at.xy), plain) >> 4;
    result.rock.bedded = dot(plain, float4(ROCK_BEDDED >> kinds & 1));
    Blend4 rocks = frayed(blend4(ids >> 4, shares), fray);
    for (uint c = 0; c < 4 && rocks.weight[c] > 0; c++) {
        RockLook rock = looks[rocks.id[c]].rock;
        result.rock.dark += rocks.weight[c] * rock.dark;
        result.rock.light += rocks.weight[c] * rock.light;
        result.rock.columns += rocks.weight[c] * rock.columns;
        result.rock.banded += rocks.weight[c] * rock.banded;
    }
    if (any(far != 0)) ids = biomesAround(sheet + 12000 * far, shares);
    // Ground that lies far below the lasting snow is tundra, though its pixel of the map is one of ice.
    if (any((ids & 15) == BIOME_ICE)) {
        float line = lerp(LAYOUT_LOWEST, LAYOUT_HIGHEST, snowMap.SampleLevel(sheet / ROOT, 0).x);
        if (line - g.eye.z - at.z > 700 + 500 * fray.x) ids = select((ids & 15) == BIOME_ICE, ids & ~15 | BIOME_TUNDRA, ids);
    }
    result.biomes = frayed(blend4(ids & 15, shares), fray);
    for (uint i = 0; i < 4 && result.biomes.weight[i] > 0; i++) {
        float w = result.biomes.weight[i];
        Palette pal = looks[result.biomes.id[i]].pal;
        result.pal.sandTint += w * pal.sandTint;
        result.pal.turfTint += w * pal.turfTint;
        result.pal.canopyA += w * pal.canopyA;
        result.pal.canopyB += w * pal.canopyB;
    }
    result.cured = curedAt(at);
    result.pal.turfTint = ripe(result.pal.turfTint, result.cured);
    float3 grains = lerp(result.rock.dark, result.rock.light, 0.7) / float3(0.316, 0.290, 0.249);
    result.grit = lerp(1, grains / max(1, luma(grains) / 1.1), 0.55);
    result.hue = hueAt(sheet);
    result.pal.sandTint = lerp(result.pal.sandTint * result.grit, result.hue.rgb, result.hue.a);
    result.rock = measured(result.rock, result.hue);
    return result;
}

// Stones that wind and wash have left on ground too dry for a sward: `close` on each other, with the varnish of ages, or strewn over pale dust.
float3 pavement(BiomeBlend b, float close) {
    float3 stones = lerp(b.rock.dark, b.rock.light, 0.35) * float3(1.04, 0.92, 0.78);
    return lerp(lerp(0.65, 1.15, b.hue.a) * b.pal.sandTint, lerp(stones, 0.85 * b.hue.rgb, b.hue.a), close);
}

// The tone of dry soil in a place against that of the looks.
float3 tanned(BiomeBlend b) { return lerp(1, b.hue.rgb / float3(0.260, 0.180, 0.107), b.hue.a); }
