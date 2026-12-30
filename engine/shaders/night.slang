implementing orogen;

// The night: the glow of the upper air, and past the air the stars, the band of the galaxy and the Moon.

// What a sky without a Moon sheds on level ground, most of it light that the upper air gives off, and the mean of its radiance. `airglow` comes to
// that mean over the hemisphere, once the air has taken its share.
static const float3 NIGHT = float3(0.68, 0.80, 1.0) * 0.0019;
static const float3 DARK = NIGHT / (0.84 * PI);

// How far the day has given way to it: the film and the eye change over then.
float nightfall() { return smoothstep(-0.12, -0.22, g.day.z) * (1 - aloft()); }

// It is brightest low down, where the view runs along the layer.
float3 airglow(float rise) { return DARK * lerp(0.7, 2.4, pow(1 - saturate(rise), 4)); }

float3 inGalaxy(float3 dir) { return float3(dot(g.galaxy[0].xyz, dir), dot(g.galaxy[1].xyz, dir), dot(g.galaxy[2].xyz, dir)); }

// The cell of a cube with `side` of them to an edge that a direction falls in, and where on its face.
struct CubeCell { int face; int2 cell; float2 at; };

CubeCell cubeCell(float3 dir, int side) {
    float3 size = abs(dir);
    float largest = max(size.x, max(size.y, size.z));
    int axis = size.x == largest ? 0 : size.y == largest ? 1 : 2;
    CubeCell c;
    c.face = 2 * axis + (dir[axis] < 0 ? 1 : 0);
    c.at = (axis == 0 ? dir.yz : axis == 1 ? dir.xz : dir.xy) / largest;
    c.cell = clamp(int2(floor((0.5 + 0.5 * c.at) * side)), 0, side - 1);
    return c;
}

// Light at the middle of a star's image by its magnitude, in units of DARK. A lens spreads it over a disc with wide wings, so that the
// brightest ones burn out to the largest.
static const float FIRST_LIGHT = 400;
float imageOf(float off) { return pow(1 + off * off, -2.5); }
float starWide() { return max(0.8 * g.pixelAngle, 4.2e-4); }

// The stars of the catalogue that assets/sky/stars.py lays out.
[[vk::binding(BIND_STARS, 0)]] Texture2D<uint2> starTable;
uint2 starWords(uint k) {
    uint2 size;
    starTable.GetDimensions(size.x, size.y);
    return starTable.Load(int3(k % size.x, k / size.x, 0));
}

float3 starsAt(float3 dir) {
    const int SIDE = 24;
    CubeCell c = cubeCell(dir, SIDE);
    uint2 list = starWords((c.face * SIDE + c.cell.y) * SIDE + c.cell.x);
    float3 sum = 0;
    float wide = starWide();
    [loop] for (uint k = 0; k < list.y; k++) {
        uint2 star = starWords(list.x + k);
        float2 xy = (star >> 8) * (2.0 / 0xFFFFFF) - 1;
        float3 at = float3(xy, 1 - abs(xy.x) - abs(xy.y));
        at.xy -= sign(at.xy) * saturate(-at.z);
        float magnitude = (star.x & 255) * 0.04 - 2, warm = (star.y & 255) * 0.01 - 0.75; // B - V, from that of a white one.
        sum += float3(exp2(0.6 * warm), 1, exp2(-1.1 * warm)) * (exp2(-1.3288 * magnitude) * imageOf(distance(dir, normalize(at)) / wide));
    }
    return FIRST_LIGHT * sum;
}

// Those too faint for the naked eye, which a film gathers all the same: one to a cell at most, down to the ninth magnitude.
float faintStars(float3 dir, float crowd) {
    const int SIDE = 420;
    CubeCell c = cubeCell(dir, SIDE);
    float3 random = unpackSeed(hash(c.cell.x + hash(c.cell.y + hash(c.face))));
    if (random.z >= crowd) return 0;
    float2 off = c.at - ((c.cell + 0.2 + 0.6 * random.xy) * (2.0 / SIDE) - 1);
    return FIRST_LIGHT * 1.6e-4 * pow(max(random.z / crowd, 0.056), -0.8) * imageOf(length(off) / (1 + dot(c.at, c.at)) / starWide());
}

// The light of the galaxy's other stars, baked by longitude about its centre and by the root of the latitude.
[[vk::binding(BIND_GALAXY_OUT, 0)]]
[[vk::image_format("rgba16f")]]
RWTexture2D<float4> galaxyOut;
[[vk::binding(BIND_GALAXY, 0)]] Sampler2D<float4> galaxy;
static const float2 GALAXY = float2(LAYOUT_GALAXY_WIDTH, LAYOUT_GALAXY_HEIGHT);

float3 galaxyAt(float3 dir) {
    float up = asin(clamp(dir.z, -1, 1)) / (PI / 2);
    return galaxy.SampleLevel(float2(0.5 + atan2(dir.y, dir.x) / (2 * PI), 0.5 + 0.5 * sign(up) * sqrt(abs(up))), 0).rgb;
}

float bump(float off, float wide) { return exp(-off * off / (wide * wide)); }
float bump(float2 off, float2 wide) { off /= wide; return exp(-dot(off, off)); }
float3 spun(float3 p) { return noiseVolume.SampleLevel(oblique(p), 0).xyz - float3(GRAIN, 0.5); }

// Clouds of stars that stand out of the band: longitude, latitude, how wide and how strong. The last are the Magellanic Clouds and the galaxy
// of Andromeda.
static const float4 STAR_CLOUDS[13] = {
    float4(2, -3.6, 3.4, 1.5), float4(12.7, -1.7, 1.3, 1.3), float4(27, -2.7, 3.0, 1.1), float4(74, 1.8, 5.5, 0.8), float4(-29, -1.2, 4.0, 0.7),
    float4(-73, -0.8, 2.2, 1.0), float4(-51, 0.4, 5.0, 0.6), float4(104, -1.5, 7.0, 0.25), float4(133, -3, 6.0, 0.25), float4(-105, -2, 9.0, 0.25),
    float4(-79.5, -32.9, 2.9, 1.6), float4(-57.2, -44.3, 1.2, 1.1), float4(121.2, -21.6, 0.6, 0.5)
};
// Glowing gas: in Carina, the Lagoon, the Omega, North America, about Orion's belt and sword, in Vela and in the Large Magellanic Cloud.
static const float4 GAS[7] = {
    float4(-72.4, -0.7, 0.8, 1.1), float4(6.0, -1.1, 0.5, 0.9), float4(15.1, -0.7, 0.4, 0.8), float4(85.3, -0.5, 1.1, 0.35), float4(209, -19.4, 0.5, 0.8),
    float4(-96, -3, 6, 0.08), float4(-80.5, -31.7, 0.3, 0.9)
};

float2 galacticOff(float l, float b, float4 spot) { return float2((l - spot.x - 360 * round((l - spot.x) / 360)) * cos(radians(b)), b - spot.y); }

[shader("compute")]
[numthreads(LAYOUT_SKY_GROUP, LAYOUT_SKY_GROUP, 1)]
void galaxyCompute(uint3 id : SV_DispatchThreadID) {
    float2 uv = (id.xy + 0.5) / GALAXY * 2 - 1;
    float l = 180 * uv.x, b = 90 * uv.y * abs(uv.y), far = abs(l);
    float3 dir = float3(unitVector(radians(l)) * cos(radians(b)), sin(radians(b)));
    // Each size of billow is bent by the next wider.
    float3 p = dir * float3(1, 1, 1.3), broad = spun(0.45 * p), bend = spun(p + 0.25 * broad), curl = spun(2.3 * p + 0.25 * bend), wisp = spun(5.3 * p + 0.3 * curl), grit = spun(12 * p + 0.3 * wisp);
    float fine = 0.8 * curl.z + 0.55 * wisp.z + 0.4 * grit.z, billow = 1.2 * broad.z + bend.z + fine;

    // Stars: the disc, which thins out away from the centre, and the bulge about that.
    float high = 4.2 + 4.5 * bump(l, 24) + 3 * saturate((far - 80) / 100);
    float disc = (0.32 + 0.95 * exp(-pow(far / 62, 1.4))) * pow(cosh((b + 0.7) / high), -1.3);
    float bulge = exp(-1.5 * length(float2(l / 13, (b + 1.6) / 6.5)));
    float light = 3.6 * disc * (1 + 0.9 * billow) + 6 * bulge;
    [unroll] for (int k = 0; k < 13; k++) light += 2 * STAR_CLOUDS[k].w * bump(galacticOff(l, b, STAR_CLOUDS[k]), STAR_CLOUDS[k].z * float2(1, 0.67)) * (1 + 1.2 * billow);

    // Dust before them: the great rift from the Swan over the Eagle to the centre and past it, the Coalsack, and wisps all along, highest over
    // the centre.
    float middle = 3.4 * bump(l - 27, 23) + bump(l - 62, 17) + bump(l, 10) - 0.4 + 4.8 * bend.y + 3 * curl.y, wide = 1.4 + 2.2 * bump(l - 20, 33) + 0.8 * bump(l - 78, 14);
    float deep = 0.4 + 1.9 * bump(l - 20, 42) + 1.1 * bump(l - 80, 13) + bump(l + 32, 30) + 0.7 * bump(l + 72, 26);
    float dense = exp(0.15 - 3.4 * (1.1 * bend.x + curl.x + 0.8 * wisp.x + 0.6 * grit.x));
    float dust = dense * (deep * exp(-pow(abs(b - middle) / wide, 1.6)) + (0.16 + 0.45 * bump(l - 2, 32) * bump(b - 7, 8)) * exp(-abs(b) / 9)) + 2.2 * bump(l + 57, 3.4) * bump(b + 0.6, 2.6);

    float3 colour = light * lerp(float3(1.0, 0.97, 0.97), float3(1.25, 1.0, 0.68), saturate(1.5 * bulge + 0.25 * bump(b, 5))) * exp(-dust * float3(0.78, 1.0, 1.3));
    [unroll] for (int k = 0; k < 7; k++) colour += float3(1.0, 0.22, 0.36) * GAS[k].w * bump(galacticOff(l, b, GAS[k]), GAS[k].z) * max(1 + 4 * fine, 0);
    galaxyOut[id.xy] = float4(max(colour, 0), 1);
}

// The Moon. Its seas by longitude, latitude and radius in degrees, and how dark they are.
static const float4 MOON_SEAS[16] = {
    float4(-17, 34, 19, 1.0), float4(18, 28, 11, 1.0), float4(30, 9, 14, 1.0), float4(59, 17, 8, 1.0), float4(51, -5, 12, 0.9), float4(34, -15, 6, 0.9),
    float4(-15, -20, 12, 0.9), float4(-39, -24, 7, 1.0), float4(-56, 20, 20, 0.95), float4(-48, 0, 14, 0.9), float4(-28, 6, 11, 0.7), float4(-23, -10, 9, 0.8),
    float4(3, 13, 7, 0.7), float4(0, 56, 7, 0.7), float4(-32, 55, 8, 0.7), float4(-62, 42, 12, 0.7)
};
// Young craters with bright rays, which reach as far as the third number.
static const float4 MOON_RAYS[5] = { float4(-11, -43, 34, 1.0), float4(-20, 10, 12, 0.7), float4(-38, 8, 8, 0.6), float4(-47, 24, 5, 0.8), float4(61, -9, 7, 0.4) };

float3 onMoon(float2 place) {
    place = radians(place);
    return float3(cos(place.y) * sin(place.x), sin(place.y), cos(place.y) * cos(place.x));
}

// Its radiance along a ray, and how much of the pixel it covers.
float4 moonAt(float3 dir) {
    float wide = g.moon.w;
    float3 off = dir - g.moon.xyz;
    if (dot(off, off) > pow(1.1 * wide + g.pixelAngle, 2) || wide <= 0) return 0;
    // It turns the same face to us, whose north is about that of the Earth's path around the Sun.
    float3 pole = 0.912 * g.stars[2].xyz - 0.409 * g.stars[1].xyz;
    float3 north = normalize(pole - dot(pole, g.moon.xyz) * g.moon.xyz), right = cross(g.moon.xyz, north);
    float3 face = float3(dot(off, right), dot(off, north), 0) / wide;
    float across = length(face.xy), covers = saturate((1 - across) * wide / g.pixelAngle + 0.5);
    face.xy /= max(across, 1);
    face.z = sqrt(saturate(1 - dot(face.xy, face.xy)));
    float3 rough = noiseVolume.SampleLevel(0.9 * face, 0).xyz - float3(GRAIN, 0.5), fine = noiseVolume.SampleLevel(4.1 * face, 0).xyz - float3(GRAIN, 0.5);
    float sea = 0, rays = 0;
    [unroll] for (int k = 0; k < 16; k++) {
        float apart = degrees(acos(clamp(dot(face, onMoon(MOON_SEAS[k].xy)), -1, 1))) + 14 * rough.x + 5 * fine.x;
        sea = max(sea, MOON_SEAS[k].w * smoothstep(1.12, 0.80, apart / MOON_SEAS[k].z));
    }
    [unroll] for (int k = 0; k < 5; k++) {
        float3 crater = onMoon(MOON_RAYS[k].xy), away = face - crater;
        float apart = degrees(length(away)), turn = atan2(away.y, away.x);
        rays += MOON_RAYS[k].w * (smoothstep(3, 1, apart) + saturate(1 - apart / MOON_RAYS[k].z) * smoothstep(0.54, 0.75, noiseVolume.SampleLevel(float3(0.9 * unitVector(turn), 0.17 * k), 0).y));
    }
    float pale = lerp(1.05 + 0.35 * rough.y + 0.45 * fine.x, 0.50 + 0.15 * fine.x, sea) + 0.28 * saturate(rays) * (1 - 0.6 * sea);
    // Dust sends light back as it came: the full Moon is as bright at its limb as in its middle. Craters stand out where the light ends.
    float3 day = float3(dot(g.day.xyz, right), dot(g.day.xyz, north), -dot(g.day.xyz, g.moon.xyz));
    float rise = dot(normalize(face + 0.35 * fine), day), lit = saturate(8 * dot(face, day) + 0.3) * saturate(rise) / max(saturate(rise) + face.z, 0.05);
    // No film holds it beside a land that it lights, but an eye does. The Earth lights its dark side, which a thin Moon shows.
    float most = min(5000, 1.5 / frameData[0].postScale);
    float3 radiance = pale * (most * 2 * lit * float3(1.06, 1.0, 0.88) + min(0.35, 0.05 * most) * saturate(0.5 - 0.5 * day.z) * float3(0.8, 0.95, 1.15));
    return float4(radiance * covers, covers);
}

// All that shines from past the air along a ray. By day none of it shows but the Moon; high over the air stars shine by day too, bright enough
// for a film that is set for the lit globe.
float3 beyondAir(float3 dir, float3 sky) {
    float4 moon = moonAt(dir);
    float high = smoothstep(40000, TOP, g.eye.z);
    float3 unit = max(DARK, high * 0.012 / frameData[0].postScale);
    float shows = (1 - moon.a) * smoothstep(3000, 1500, luma(sky) / luma(unit));
    if (shows <= 0) return moon.rgb;
    float3 fixed = inGalaxy(dir), band = galaxyAt(fixed);
    return moon.rgb + shows * unit * (band + (1 + 3 * high) * (starsAt(fixed) + faintStars(fixed, saturate(0.12 + 0.3 * luma(band)))));
}
