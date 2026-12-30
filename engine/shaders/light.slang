implementing orogen;

// The light that reaches a point: daylight through the weather.
struct Light {
    float3 sun; // Illuminance facing the sun.
    float3 sky; // Illuminance on level ground.
    float rise; // How high the sun stands there: the sine of its elevation.
};

Light daylight(float altitude, float rise) {
    Light light = { g.lamp.rgb * sunlight(altitude, rise), g.lamp.rgb * lightIn(skylight, altitude, rise) + NIGHT, rise };
    return light;
}

// Sunlight on level ground, and all the light there.
float3 levelSun(Light light) { return light.sun * saturate(light.rise); }

float3 levelLight(Light light) { return levelSun(light) + light.sky; }

// The light that the frame pass found at the camera.
Light cameraLight() {
    Light light = { frameData[0].camSun, frameData[0].camSky, g.sun.z };
    return light;
}

// What a flash in the clouds sheds on the ground.
static const float3 LIGHTNING = 9000 * float3(0.78, 0.86, 1);

// A flash glows around the stroke and dies out over some kilometres.
float flashAt(float2 rel) {
    float2 off = (rel - g.bolt.xy) / 2600;
    return g.flash * (0.05 + 0.95 / (1 + dot(off, off) * dot(off, off)));
}

// The light on level ground beneath a sheet of clouds, by its optical depth.
float3 underSheet(Light light, float depth) {
    return levelSun(light) * sunThrough(saturate(light.rise), depth) + light.sky * skyThrough(depth);
}

// How much of the light of the sky altocumulus keeps, and of the sun's by how high that stands.
static const float MIDDLE_SKY = 0.72;
float middleSun(float rise) { return 0.55 + 0.45 * saturate(rise); }

Light lightAt(float3 at, float open, float cloudy = 1, bool even = false) {
    float altitude = g.eye.z + at.z;
    Light light = daylight(altitude, sunAt(at.xy).z);
    float column = cloudy * cloudDepth(at.xy, altitude);
    if (g.weatherOn > 0) {
        Conditions conditions = weatherAt(at.xy);
        Fair fair = fairAt(at.xy);
        float dust = fair.dust * saturate((g.landLevel + DUST_DEEP - altitude) / 500);
        float cover = conditions.cloud * saturate((cloudBase() + hangs(at.xy) + 300 - altitude) / 300);
        // Altocumulus hides so much of the sky, by the mean of what `middleClouds` draws, and sends the light of the sun down from there.
        float hidden = smoothstep(0, 1, fair.middle) * saturate((g.landLevel + MIDDLE - altitude) / 300);
        float3 greyed = light.sky * lerp(1, MIDDLE_SKY, hidden) + light.sun * (hidden * middleSun(light.rise) * (0.16 + 0.52 * smoothstep(1, 0.2, fair.middle)));
        // The clouds towards the sun tell how much comes through. While it is down, and close beneath a sheet, the mean of that does.
        float depth = even ? sheetAbout(at.xy, altitude, conditions) : lerp(sheetColumn(conditions), column * max(light.rise, LOW_SUN), smoothstep(0, LOW_SUN, light.rise));
        light.sky = lerp(greyed, underSheet(light, depth), cover) * lerp(1, float3(0.9, 0.75, 0.5), dust);
        light.sun *= exp(-3 * dust);
        light.sky += flashAt(at.xy) * conditions.tower * cover * LIGHTNING;
    }

    light.sun *= open * exp(-column) * (1 - smoothstep(OPAQUE_CLOUD - 1, OPAQUE_CLOUD, column));
    if (g.mist > 0) {
        // Mist spreads the beam that it takes over the sky.
        float depth = mistAbove(mistOver(at.xy, altitude, 0)), rise = saturate(light.rise), beam = exp(-mistSunward(depth, rise));
        light.sky = light.sky * skyThrough(depth) + light.sun * (rise * max(sunThrough(rise, depth) - beam, 0));
        light.sun *= beam;
    }
    return light;
}
