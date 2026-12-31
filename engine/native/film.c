// Sky and weather, the shading of visible pixels, and the film that develops them.
#include "gpu.h"

// Atmosphere tables, aerial volume and cloud dome.

constexpr uint32_t RIPPLE_SIDE = 512, SNOW_SIDE = 2048;
/// Room for a `Look` of biomes.slang.
constexpr uint32_t LOOK_BYTES = 1024;
constexpr float DOWNPOUR_DROPS = 40000;
static struct { float sun[3]; bool cloudy, drawn; } last_sky;

static float dot3(const float a[3], const float b[3]) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }

/// Fills the tiling noise, the sheets of foam and the looks of the biomes, which only the shaders decide.
void bake_noise(void) {
    begin_setup();
    dispatch(LOOKS, 1, 1, 1);
    dispatch(NOISE, LAYOUT_NOISE_SIDE / LAYOUT_VOLUME_GROUP, LAYOUT_NOISE_SIDE / LAYOUT_VOLUME_GROUP,
             LAYOUT_NOISE_SIDE / LAYOUT_VOLUME_GROUP);
    dispatch(RIPPLES, RIPPLE_SIDE / LAYOUT_RIPPLE_GROUP, RIPPLE_SIDE / LAYOUT_RIPPLE_GROUP, 1);
    dispatch(SNOWS, SNOW_SIDE / LAYOUT_RIPPLE_GROUP, SNOW_SIDE / LAYOUT_RIPPLE_GROUP, 1);
    dispatch(LAY_FOAM, LAYOUT_FOAM_SIDE / LAYOUT_RIPPLE_GROUP, LAYOUT_FOAM_SIDE / LAYOUT_RIPPLE_GROUP, LAYOUT_FOAM_SHEETS);
    depend(COMPUTE, COPY | COMPUTE);
    dispatch(GALAXY, LAYOUT_GALAXY_WIDTH / LAYOUT_SKY_GROUP, LAYOUT_GALAXY_HEIGHT / LAYOUT_SKY_GROUP, 1);
    filter_mips(BIND_FOAM, LAYOUT_FOAM_SHEETS);
    end_setup();
    last_sky.drawn = false;
}

/// Refreshes a strip of the dome every other frame, and all of it on cuts and fast flights. Then takes the light at the camera,
/// whose haze the sky passes of the next frame read.
void draw_sky(const Globals *g) {
    static const struct { uint32_t image; Pipeline pipeline; } TABLES[] = {
        {BIND_TRANSMITTANCE, TRANSMITTANCE}, {BIND_SCATTERED, SCATTERED}, {BIND_SKYLIGHT, SKYLIGHT}}; // Each samples the ones before it.
    bool steady = g->history > 0 && sqrtf(dot3(g->motion, g->motion)) < fmaxf(1.5f, 0.01f * view.above), cloudy = g->weather_on > 0;
    bool same = last_sky.drawn && last_sky.cloudy == cloudy && dot3(last_sky.sun, g->sun) > 0.9999f; // Another lamp changes it at once.
    bool all = !steady || !same, odd = (uint32_t)g->jitter_index % 2;
    // The haze changes over kilometres, so one table a frame will do.
    for (uint32_t i = 0; i < COUNT(TABLES); i++)
        if (all || i == (uint32_t)g->jitter_index % COUNT(TABLES)) fill(TABLES[i].image, TABLES[i].pipeline);
    // Clouds drift by less than the texels of their shadows, so these take turns with the dome.
    if (g->sun[2] > 0 && (all || odd)) {
        fill(BIND_SHEET_SHADOW, SHEET_SHADOW);
        fill(BIND_CLOUD_SHADOW, CLOUD_SHADOW);
    }
    fill(BIND_SKY_VIEW, SKY_VIEW);
    dispatch(AERIAL, LAYOUT_AERIAL_SIDE / LAYOUT_VOLUME_GROUP, LAYOUT_AERIAL_SIDE / LAYOUT_VOLUME_GROUP, 1);
    static_assert(LAYOUT_DOME_SIDE % (LAYOUT_DOME_STRIPS * LAYOUT_SKY_GROUP) == 0);
    constexpr uint32_t SIDE = LAYOUT_DOME_SIDE / LAYOUT_SKY_GROUP;
    if (all || !odd) {
        dispatch(DOME, SIDE, SIDE / LAYOUT_DOME_STRIPS, all ? LAYOUT_DOME_STRIPS : 1);
        // Rough water mirrors it blurred.
        depend(COMPUTE, COPY);
        filter_mips(BIND_DOME, 1);
    }
    memcpy(last_sky.sun, g->sun, sizeof last_sky.sun);
    last_sky.cloudy = cloudy;
    last_sky.drawn = true;
    depend(COPY | SHADERS, SHADERS);
    dispatch(FRAME, 1, 1, 1);
    depend(COMPUTE, SHADERS);
}

/// Replaces the maps of the weather and of the relief, whose texels have four parts. An empty one stays as it is.
void gpu_upload_weather(const uint8_t *map, size_t map_bytes, const uint16_t *fog, size_t fog_count) {
    if ((map_bytes && map_bytes != WEATHER_LAYERS * WEATHER_BYTES) || (fog_count && fog_count != LAYOUT_FOG_LAYERS * 4 * FOG_MAP * FOG_MAP))
        die("a weather map has the wrong size");
    if (map_bytes)
        for (uint32_t l = 0; l < WEATHER_LAYERS; l++) upload(BIND_WEATHER, l, map + l * WEATHER_BYTES, WEATHER_BYTES);
    if (fog_count)
        for (uint32_t l = 0; l < LAYOUT_FOG_LAYERS; l++) upload(BIND_FOG_CEILING, l, fog + l * 4 * FOG_MAP * FOG_MAP, 4 * FOG_MAP * FOG_MAP * sizeof *fog);
}

// Visible pixels are sorted into a list for each kind of surface, then each list is shaded by an indirect dispatch. The first
// stage surveys the ground and sorts it once more, the second lays its materials, and the third lights them.

typedef struct { uint32_t kind; Pipeline pipeline; const char *pass; } Surface;
static const Surface FIRST[] = {
    {LAYOUT_KIND_TERRAIN, SURVEY, "survey"},      {LAYOUT_KIND_KEPT_GROUND, LIGHT_GROUND, "ground"},
    {LAYOUT_KIND_PLANT, RESOLVE_PLANTS, "leaves"},
    {LAYOUT_KIND_STONE, RESOLVE_STONE, "stone"},  {LAYOUT_KIND_CROWN, RESOLVE_CROWNS, "crowns"},
    {LAYOUT_KIND_GRAVEL, RESOLVE_GRAVEL, "gravel"}, {LAYOUT_KIND_MOSS, RESOLVE_MOSS, "moss"},
    {LAYOUT_KIND_SKY, RECALL_CLOUDS, "cumuli"}};
static const Surface SECOND[] = {
    {LAYOUT_KIND_SEA, GROUND_SEA, "sea"},         {LAYOUT_KIND_SHORE, GROUND_SHORE, "sea"},
    {LAYOUT_KIND_FROZEN, GROUND_FROZEN, "ground"}, {LAYOUT_KIND_SILT, GROUND_SILT, "ground"},
    {LAYOUT_KIND_SAND, GROUND_SAND, "ground"},    {LAYOUT_KIND_SNOWFIELD, GROUND_SNOWFIELD, "ground"},
    {LAYOUT_KIND_MEADOW, GROUND_MEADOW, "ground"}, {LAYOUT_KIND_CRAG, GROUND_CRAG, "ground"},
    {LAYOUT_KIND_ALP, GROUND_ALP, "ground"},      {LAYOUT_KIND_BANK, GROUND_BANK, "ground"},
    {LAYOUT_KIND_ICE, GROUND_ICE, "ground"},      {LAYOUT_KIND_CLOUD, MARCH_CLOUDS, "cumuli"}};
static const Surface THIRD[] = {
    {LAYOUT_KIND_SAND, LIGHT_GROUND, "ground"},   {LAYOUT_KIND_SNOWFIELD, LIGHT_GROUND, "ground"},
    {LAYOUT_KIND_MEADOW, LIGHT_GROUND, "ground"}, {LAYOUT_KIND_CRAG, LIGHT_GROUND, "ground"},
    {LAYOUT_KIND_ALP, LIGHT_GROUND, "ground"},    {LAYOUT_KIND_BANK, LIGHT_GROUND, "ground"},
    {LAYOUT_KIND_ICE, LIGHT_GROUND, "ground"}};
constexpr uint32_t KINDS = LAYOUT_KIND_CLOUD;
/// A `VkDispatchIndirectCommand`, then the exact pixel count.
typedef uint32_t Tally[4];

/// Runs the bound pipeline over all pixels of a kind.
static void over(uint32_t kind) { vkCmdDispatchIndirect(cmd, buffers[0][BIND_COUNTS].buffer, (kind - 1) * sizeof(Tally)); }

static void shade(const Surface *surfaces, uint32_t count) {
    for (const Surface *s = surfaces; s < surfaces + count; s++) {
        bind_compute(s->pipeline);
        push(s->kind);
        over(s->kind);
        if (s + 1 == surfaces + count || strcmp(s->pass, s[1].pass)) mark(s->pass);
    }
}

bool seen_lately(uint32_t kind) { return ((const Tally *)((const uint32_t *)host(COUNTERS) + LAYOUT_DISPATCH_BASE))[kind - 1][3] > 0; }

/// Leaves opaque radiance in this slot's history image.
void resolve(void) {
    Tally empty[KINDS];
    for (uint32_t k = 0; k < KINDS; k++) memcpy(empty[k], (Tally){LAYOUT_RESOLVE_ROW, 0, 1, 0}, sizeof(Tally));
    vkCmdUpdateBuffer(cmd, buffers[0][BIND_COUNTS].buffer, 0, sizeof empty, empty);
    depend(COPY, COMPUTE);
    dispatch(CLASSIFY, div_ceil(extent.width, LAYOUT_RESOLVE_SIDE), div_ceil(extent.height, LAYOUT_RESOLVE_SIDE), 1);
    depend(COMPUTE, COMPUTE | INDIRECT);
    mark("classify");
    shade(FIRST, COUNT(FIRST));
    depend(COMPUTE, COMPUTE | INDIRECT);
    shade(SECOND, COUNT(SECOND));
    depend(COMPUTE, COMPUTE | INDIRECT);
    shade(THIRD, COUNT(THIRD));
    depend(COMPUTE, SHADERS | INDIRECT | COPY);
    vkCmdCopyBuffer(cmd, buffers[0][BIND_COUNTS].buffer, buffers[slot][COUNTERS].buffer, 1,
                    &(VkBufferCopy){0, LAYOUT_DISPATCH_BASE * sizeof(uint32_t), sizeof(Tally[KINDS])});
}

/// Clouds and ground fog, then the air over the shaded scene and the rain or snow falling through it.
void draw_air(const Globals *g) {
    static struct { float sun[3]; bool cloudy; } drawn; // The last frame.
    bool cloudy = g->weather_on > 0 || g->eye[2] > g->cloud_base, steady = dot3(drawn.sun, g->sun) > 0.999995f;
    VkExtent2D fog = reduced(LAYOUT_FOG_SCALE);
    dispatch(GROUND_FOG, div_ceil(fog.width, LAYOUT_SKY_GROUP), div_ceil(fog.height, LAYOUT_SKY_GROUP), 1); // Beside the clouds, which need none of it.
    mark("fog");
    if (cloudy) {
        VkExtent2D half = reduced(2), rays = reduced(4);
        dispatch(CLOUD_RAYS, div_ceil(rays.width, LAYOUT_SKY_GROUP), div_ceil(rays.height, LAYOUT_SKY_GROUP), 1);
        depend(COMPUTE, COMPUTE);
        push((float){!drawn.cloudy || !g->history ? 0 : steady ? 12 : 3});
        dispatch(LAY_CLOUDS, div_ceil(half.width, LAYOUT_SKY_GROUP), div_ceil(half.height, LAYOUT_SKY_GROUP), 1);
    }
    memcpy(drawn.sun, g->sun, sizeof drawn.sun);
    drawn.cloudy = cloudy;
    mark("clouds");
    depend(COMPUTE, SHADERS);
    shade(&(Surface){LAYOUT_KIND_SKY, AIR_SKY, "air"}, 1);
    bind_compute(AIR_LAKES);
    // Lanes that look through more pixels each leave more passes to do.
    for (uint32_t pass = 0; pass < (g->ease > LAYOUT_LATE ? 4 : 2); pass++) {
        push(pass);
        over(LAYOUT_KIND_LAKE);
    }
    dispatch(AIR_LAND, div_ceil(extent.width, LAYOUT_RESOLVE_SIDE), div_ceil(extent.height, LAYOUT_RESOLVE_SIDE), 1);
    depend(COMPUTE, COMPUTE);
    shade(&(Surface){LAYOUT_KIND_LAKE, REST_LAKES, "air"}, 1);
    float flakes = 1 + (LAYOUT_FLAKES_PER_DROP - 1) * g->snow;
    uint32_t drops = DOWNPOUR_DROPS * (g->precipitation * flakes);
    if (drops) {
        depend(COMPUTE, TARGETS);
        begin_drawing(images[BIND_SCENE].view, nullptr, extent, true);
        bind_graphics(RAIN);
        vkCmdDraw(cmd, LAYOUT_DROP_VERTICES, drops, 0, 0);
        vkCmdEndRendering(cmd);
    }
    mark("air");
}

// The film: the two frame slots alternate as temporal history and current output.

/// History survives a frame that moves the eye less than this many metres, plus this share of its height above the
/// ground, and keeps the view direction's cosine above `STEADY_TURN`.
constexpr double STEADY_SHIFT = 100, STEADY_CLIMB = 0.5;
constexpr float STEADY_TURN = 0.85f;
static struct { float view_proj[4][4], time; bool drawn; } last;
static uint32_t jitter;

/// Drops temporal history so that the next frame starts the jitter cycle.
void forget_film(void) {
    last.drawn = false;
    jitter = 0;
}

/// Sets the frame's sub-pixel offset and how it reprojects the frame before.
void plan_film(Globals *g, bool restart) {
    if (restart || view.chart) forget_film();
    if (view.chart) return;
    // Eight samples of a lattice, in sixteenths. Those four frames apart lie opposite each other, so that what a pixel lays afresh
    // every fourth frame averages to its middle.
    static const int8_t OFFSETS[8][2] = {{-7, -5}, {1, 3}, {-3, 7}, {5, -1}, {7, 5}, {-1, -3}, {3, -7}, {-5, 1}};
    for (int k = 0; k < 2; k++) g->jitter[k] = OFFSETS[jitter % 8][k] / 16.0f;
    g->jitter_index = jitter;
    jitter = (jitter + 1) % 256;
    // The frame before saw through `last`, from straight places about its own eye.
    float then[4][4];
    for (int row = 0; row < 4; row++) {
        for (int col = 0; col < 4; col++) {
            double sum = col == 3 ? last.view_proj[row][3] : 0;
            for (int k = 0; k < 3; k++) sum += last.view_proj[row][k] * view.moved[k][col];
            then[row][col] = sum;
        }
    }
    D3 shift = {view.moved[0][3], view.moved[1][3], view.moved[2][3]};
    if (last.drawn && length(shift) < STEADY_SHIFT + view.above * STEADY_CLIMB && dot3(g->view_proj[3], then[3]) > STEADY_TURN) {
        memcpy(g->previous_view_proj, then, sizeof then);
        for (int k = 0; k < 3; k++) g->motion[k] = shift[k];
        g->previous_time = last.time;
        g->history = 1;
    }
    memcpy(last.view_proj, g->view_proj, sizeof last.view_proj);
    last.time = g->time;
    last.drawn = true;
}

/// Leaves the stable frame in this slot's history image, metered and with its glow.
void develop(const Globals *g) {
    // The slot's history image held the opaque scene that the air was drawn over.
    depend(TARGETS | SHADERS, SHADERS | TARGETS);
    fill(HISTORY_IMAGES + slot, TEMPORAL);
    bool struck = g->bolt[3] > 0.01f;
    if (g->splashing || struck) {
        // A drop or a stroke of lightning is nowhere long enough for the film to gather it, so it goes over what has settled.
        depend(TARGETS, TARGETS);
        begin_drawing(images[HISTORY_IMAGES + slot].view, nullptr, extent, true);
        if (struck) {
            bind_graphics(BOLT);
            vkCmdDraw(cmd, LAYOUT_DROP_VERTICES, LAYOUT_BOLT_TRUNK + LAYOUT_BOLT_BRANCHES * LAYOUT_BOLT_TWIG, 0, 0);
        }
        if (g->splashing) {
            bind_graphics(DROPS);
            vkCmdDraw(cmd, LAYOUT_DROP_VERTICES, LAYOUT_DROPS, 0, 0);
        }
        if (g->splashing & LAYOUT_SPLASH_RAIN) {
            bind_graphics(BEADS_DRAWN);
            vkCmdDraw(cmd, LAYOUT_DROP_VERTICES, LAYOUT_BEADS, 0, 0);
        }
        vkCmdEndRendering(cmd);
        depend(TARGETS, SHADERS);
    }
    dispatch(METER, 1, 1, 1);
    fill(BIND_BLOOM, BLOOM);
    fill(BIND_HALO_BLUR, HALO);
    dispatch(TONES, LAYOUT_TONES_WIDE, LAYOUT_TONES_HIGH, 1);
    depend(COMPUTE, SHADERS);
}

void make_pair(uint32_t pair, VkFormat format, uint32_t part, uint32_t out, uint32_t now, uint32_t last, VkImageUsageFlags usage) {
    VkExtent2D size = reduced(part);
    for (uint32_t s = 0; s < FRAMES; s++)
        make_image(pair + s, format, size.width, size.height, .usage = usage | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_STORAGE_BIT);
    VkImageView even = images[pair].view, odd = images[pair + 1].view;
    bind_views(out, even, odd, nullptr);
    if (now) bind_views(now, even, odd, samplers.clamp);
    bind_views(last, odd, even, samplers.clamp);
}

/// Every target sized by the window.
void make_targets(void) {
    constexpr VkImageUsageFlags COLOUR = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, READS = VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    uint32_t width = extent.width, height = extent.height;
    VkExtent2D third = reduced(LAYOUT_FOG_SCALE), quarter = reduced(4), sixteenth = reduced(16);
    make_image(BIND_SCENE, HDR, width, height, .usage = COLOUR, .stored = BIND_AIR_OUT);
    make_image(BIND_DEPTH, DEPTH, width, height, .usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | READS);
    make_image(BIND_VISIBLE, VISIBLE, width, height, .usage = COLOUR | READS);
    make_image(BIND_SPLATS, VK_FORMAT_R64_UINT, width, height);
    // The finest level, and the others in a column beside it.
    constexpr uint32_t CELLS = LAYOUT_DEPTH_TILE / LAYOUT_HORIZON_CELL;
    make_image(BIND_HORIZON, VK_FORMAT_R32_SFLOAT, div_ceil(width, LAYOUT_DEPTH_TILE) * CELLS * 3 / 2, div_ceil(height, LAYOUT_DEPTH_TILE) * CELLS);
    // `binAddress` in resolve.slang packs two lists into each layer.
    make_image(BIND_PIXELS, VK_FORMAT_R32_UINT, width, height, .layers = div_ceil(KINDS, 2));
    make_pair(HISTORY_IMAGES, HDR, 1, BIND_SCENE_OUT, BIND_STABLE, BIND_HISTORY, COLOUR);
    make_pair(CUMULI_IMAGES, HDR, 1, BIND_CUMULI_OUT, 0, BIND_CUMULI, 0);
    make_pair(SURFACE_IMAGES, VK_FORMAT_R32G32B32A32_UINT, 1, BIND_SURFACE, 0, BIND_LAST_SURFACE, 0);
    make_image(BIND_SITE, VK_FORMAT_R32G32B32A32_UINT, width, height);
    make_pair(COLOUR_IMAGES, HDR, 1, BIND_COLOUR_OUT, 0, BIND_LAST_COLOUR, 0);
    make_pair(TRACE_IMAGES, VK_FORMAT_R32_UINT, 1, BIND_TRACE_OUT, 0, BIND_LAST_TRACE, 0);
    make_pair(CLOUD_IMAGES, HDR, 2, BIND_CLOUDS_OUT, BIND_CLOUDS, BIND_LAST_CLOUDS, 0);
    make_pair(CLOUD_NOTES_IMAGES, VK_FORMAT_R16G16_SFLOAT, 2, BIND_CLOUD_NOTES_OUT, BIND_CLOUD_NOTES, BIND_LAST_CLOUD_NOTES, 0);
    make_image(BIND_CLOUD_RAYS, HDR, quarter.width, quarter.height, .stored = BIND_CLOUD_RAYS_OUT);
    make_image(BIND_CLOUD_AWAY, VK_FORMAT_R16_SFLOAT, quarter.width, quarter.height, .stored = BIND_CLOUD_AWAY_OUT);
    make_image(BIND_GROUND_FOG, HDR, third.width, third.height, .stored = BIND_GROUND_FOG_OUT);
    make_image(BIND_FOG_DEPTH, VK_FORMAT_R32_SFLOAT, third.width, third.height, .stored = BIND_FOG_DEPTH_OUT);
    make_image(BIND_BLOOM, HDR, quarter.width, quarter.height, .usage = COLOUR);
    make_image(BIND_HALO_BLUR, HDR, sixteenth.width, sixteenth.height, .usage = COLOUR);
    make_ray_targets();
    forget_film();
}

void open_film(void) {
    constexpr VkImageUsageFlags COLOUR = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, FILLED = VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    constexpr VkFormat BYTES = VK_FORMAT_R8G8B8A8_UNORM;
    make_image(BIND_NOISE, BYTES, LAYOUT_NOISE_SIDE, LAYOUT_NOISE_SIDE, LAYOUT_NOISE_SIDE, .stored = BIND_NOISE_OUT,
               .sampler = samplers.repeat);
    make_image(BIND_GALAXY, HDR, LAYOUT_GALAXY_WIDTH, LAYOUT_GALAXY_HEIGHT, .stored = BIND_GALAXY_OUT, .sampler = samplers.repeat);
    make_image(BIND_RIPPLE, BYTES, RIPPLE_SIDE, RIPPLE_SIDE, .stored = BIND_RIPPLE_OUT, .sampler = samplers.repeat);
    make_image(BIND_SNOW, VK_FORMAT_R16G16_SFLOAT, SNOW_SIDE, SNOW_SIDE, .stored = BIND_SNOW_OUT, .sampler = samplers.repeat);
    make_image(BIND_TRANSMITTANCE, HDR, LAYOUT_TRANSMITTANCE_WIDTH, LAYOUT_TRANSMITTANCE_HEIGHT, .usage = COLOUR);
    make_image(BIND_SCATTERED, HDR, LAYOUT_SKY_TABLE, LAYOUT_SKY_TABLE, .usage = COLOUR);
    make_image(BIND_SKYLIGHT, HDR, LAYOUT_SKY_TABLE, LAYOUT_SKY_TABLE, .usage = COLOUR);
    make_image(BIND_SHEET_SHADOW, HDR, LAYOUT_SHEET_SHADOW_SIDE, LAYOUT_SHEET_SHADOW_SIDE, .usage = COLOUR);
    make_image(BIND_CLOUD_SHADOW, HDR, LAYOUT_CLOUD_SHADOW_SIDE, LAYOUT_CLOUD_SHADOW_SIDE, .usage = COLOUR);
    make_image(BIND_SKY_VIEW, HDR, LAYOUT_SKY_SIDE, LAYOUT_SKY_ROWS, .usage = COLOUR);
    make_image(BIND_AERIAL, HDR, LAYOUT_AERIAL_SIDE, LAYOUT_AERIAL_SIDE, LAYOUT_AERIAL_SIDE, .stored = BIND_AERIAL_OUT);
    make_image(BIND_DOME, HDR, LAYOUT_DOME_SIDE, LAYOUT_DOME_SIDE, .mips = true, .stored = BIND_DOME_OUT,
               .usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT);
    make_image(BIND_WEATHER, BYTES, LAYOUT_WEATHER_MAP, LAYOUT_WEATHER_MAP, .layers = WEATHER_LAYERS, .usage = FILLED);
    make_image(BIND_FOG_CEILING, VK_FORMAT_R16G16B16A16_UNORM, FOG_MAP, FOG_MAP, .layers = LAYOUT_FOG_LAYERS, .usage = FILLED);
    make_buffer(BIND_FRAME_DATA, sizeof(FrameData), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_LOOKS, LOOK_BYTES * LAYOUT_LOOKS, 0);
    make_image(BIND_TONES, VK_FORMAT_R16G16_SFLOAT, LAYOUT_TONES_WIDE, LAYOUT_TONES_HIGH, LAYOUT_TONES_DEEP, .stored = BIND_TONES_OUT);
    make_buffer(BIND_EXPOSURE, sizeof(float[5]), VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    make_buffer(BIND_COUNTS, sizeof(Tally[KINDS]), VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT);
    // The first frame reads the haze and the exposure of the one before.
    begin_setup();
    vkCmdFillBuffer(cmd, buffers[0][BIND_FRAME_DATA].buffer, 0, VK_WHOLE_SIZE, 0);
    vkCmdFillBuffer(cmd, buffers[0][BIND_EXPOSURE].buffer, 0, VK_WHOLE_SIZE, 0);
    end_setup();
    make_targets();
    bake_noise();
}
