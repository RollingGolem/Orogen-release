// What the files of the GPU layer share. `gpu.rs` declares what the engine calls: `window_*` and `gpu_*`.
//
// There is one window, one device and one renderer, so all state is static. Every image stays in the general layout, which
// `VK_KHR_unified_image_layouts` makes as fast as any other, so a pass only says which stages it waits for.
#pragma once
#pragma STDC FP_CONTRACT OFF // Planes come out the same on every CPU.
#define VK_NO_PROTOTYPES
#include <math.h>
#include <stddef.h>
#include <stdio.h>
#include <unistd.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>
#include "shared.h"

#define COUNT(array) (sizeof(array) / sizeof *(array))
#define die(...) (fprintf(stderr, __VA_ARGS__), fputc('\n', stderr), _exit(1))
#define check(call) do { VkResult failed = (call); if (failed < 0) die("%s:%d: Vulkan error %d", __FILE__, __LINE__, failed); } while (0)
static inline uint32_t div_ceil(uint32_t n, uint32_t by) { return (n + by - 1) / by; }
static inline uint32_t bits(uint32_t word, uint32_t shift, uint32_t count) { return word >> shift & ((1u << count) - 1); }

#define INSTANCE_FUNCTIONS(X) \
    X(CreateDevice) X(CreateInstance) X(CreateWaylandSurfaceKHR) X(EnumerateDeviceExtensionProperties) X(EnumeratePhysicalDevices) \
    X(GetDeviceProcAddr) X(GetPhysicalDeviceMemoryProperties) X(GetPhysicalDeviceMemoryProperties2) X(GetPhysicalDeviceProperties2) \
    X(GetPhysicalDeviceQueueFamilyProperties) X(GetPhysicalDeviceSurfaceCapabilitiesKHR) X(GetPhysicalDeviceSurfaceFormatsKHR) \
    X(GetPhysicalDeviceSurfacePresentModesKHR) X(GetPhysicalDeviceSurfaceSupportKHR)
#define DEVICE_FUNCTIONS(X) \
    X(AcquireNextImageKHR) X(CmdBuildAccelerationStructuresKHR) X(CmdClearColorImage) X(CmdCopyAccelerationStructureKHR) \
    X(CmdWriteAccelerationStructuresPropertiesKHR) X(CreateAccelerationStructureKHR) X(DestroyAccelerationStructureKHR) \
    X(GetAccelerationStructureBuildSizesKHR) X(GetAccelerationStructureDeviceAddressKHR) X(GetBufferDeviceAddress) \
    X(AllocateCommandBuffers) X(AllocateDescriptorSets) X(AllocateMemory) X(BeginCommandBuffer) \
    X(BindBufferMemory) X(BindImageMemory) X(CmdBeginRendering) X(CmdBindDescriptorSets) X(CmdBindPipeline) X(CmdBlitImage) \
    X(CmdCopyBuffer) X(CmdCopyBufferToImage) X(CmdCopyImageToBuffer) X(CmdDispatch) X(CmdDispatchIndirect) \
    X(CmdDraw) X(CmdDrawMeshTasksEXT) X(CmdDrawMeshTasksIndirectEXT) X(CmdEndRendering) X(CmdFillBuffer) \
    X(CmdPipelineBarrier2) X(CmdPushConstants) X(CmdResetQueryPool) X(CmdSetScissor) X(CmdSetViewport) X(CmdUpdateBuffer) \
    X(CmdWriteTimestamp2) X(CreateBuffer) X(CreateCommandPool) X(CreateComputePipelines) X(CreateDescriptorPool) \
    X(CreateDescriptorSetLayout) X(CreateFence) X(CreateGraphicsPipelines) X(CreateImage) X(CreateImageView) \
    X(CreatePipelineCache) X(CreatePipelineLayout) X(CreateQueryPool) X(CreateSampler) X(CreateSemaphore) \
    X(CreateSwapchainKHR) X(DestroyBuffer) X(DestroyImage) X(DestroyImageView) X(DestroyPipeline) X(DestroyPipelineCache) \
    X(DestroyQueryPool) X(DestroySemaphore) X(DestroySwapchainKHR) X(DeviceWaitIdle) X(EndCommandBuffer) X(FreeMemory) \
    X(GetBufferMemoryRequirements) X(GetDeviceQueue) X(GetImageMemoryRequirements) X(GetPipelineCacheData) \
    X(GetQueryPoolResults) X(GetSwapchainImagesKHR) X(MapMemory) X(QueuePresentKHR) X(QueueSubmit) X(QueueWaitIdle) \
    X(ResetCommandPool) X(ResetFences) X(UpdateDescriptorSets) X(WaitForFences)
// Under names of their own to the linker, because the Vulkan loader would call these in place of its own.
#define X(name) extern PFN_vk##name vk##name __asm__("device" #name);
DEVICE_FUNCTIONS(X)
#undef X

// The pipelines, by what they draw into and their entry points in engine/shaders. The slowest to build come first.
// `VIEWS` makes two: one draws visibility ids for the camera and the next one, `_SHADOW`, depth for the sun.
typedef enum { COMPUTES, IDS, DEPTHS, LIGHT, LIGHT_OVER, SURFACE, SURFACE_OVER } Into;
#define SCREEN(X, name, into, fragment) X(name, into, "screenVertex", fragment)
#define VIEWS(X, name, fragment, shadow, ...) X(name, IDS, fragment, __VA_ARGS__) X(name##_SHADOW, DEPTHS, shadow, __VA_ARGS__)
#define PIPELINES(X) \
    X(RESOLVE_STONE, COMPUTES, "resolveStone") \
    X(RESOLVE_PLANTS, COMPUTES, "resolvePlants") \
    X(SURVEY, COMPUTES, "surveyGround") \
    X(GROUND_SAND, COMPUTES, "groundSand") \
    X(GROUND_SNOWFIELD, COMPUTES, "groundSnowfield") \
    X(GROUND_MEADOW, COMPUTES, "groundMeadow") \
    X(GROUND_CRAG, COMPUTES, "groundCrag") \
    X(GROUND_ALP, COMPUTES, "groundAlp") \
    X(GROUND_SHORE, COMPUTES, "groundShore") \
    X(GROUND_FROZEN, COMPUTES, "groundFrozen") \
    X(GROUND_BANK, COMPUTES, "groundBank") \
    X(GROUND_ICE, COMPUTES, "groundIce") \
    X(GROUND_SILT, COMPUTES, "groundSilt") \
    X(GROUND_SEA, COMPUTES, "groundSea") \
    X(LIGHT_GROUND, COMPUTES, "lightGround") \
    X(AIR_LAKES, COMPUTES, "airLakes") \
    X(AIR_SHORES, COMPUTES, "airShores") \
    X(REST_LAKES, COMPUTES, "restLakes") \
    X(AIR_SKY, COMPUTES, "airSky") \
    X(RECALL_CLOUDS, COMPUTES, "recallClouds") \
    X(MARCH_CLOUDS, COMPUTES, "marchClouds") \
    X(CLOUD_RAYS, COMPUTES, "cloudCompute") \
    X(LAY_CLOUDS, COMPUTES, "layClouds") \
    X(AIR_LAND, COMPUTES, "airLand") \
    X(RESOLVE_GRAVEL, COMPUTES, "resolveGravel") \
    X(RESOLVE_CROWNS, COMPUTES, "resolveCrowns") \
    X(RESOLVE_MOSS, COMPUTES, "resolveMoss") \
    X(CLASSIFY, COMPUTES, "classify") \
    X(SHADE_TILE, COMPUTES, "shadeCompute") \
    X(SKYLINE, COMPUTES, "terrainSkyline") \
    X(TERRAIN, IDS, "visibleFragment", "terrainTask", "terrainMesh") \
    X(LAY_RELIEF, COMPUTES, "layRelief") \
    X(CUT_GROUND, IDS, "visibleFragment", "cutTask", "cutMesh") \
    X(HORIZON, COMPUTES, "depthHorizons") \
    X(CULL, COMPUTES, "plantCull") \
    X(TALLY, COMPUTES, "plantCount") \
    X(CUT, COMPUTES, "plantCut") \
    X(RETRY, COMPUTES, "plantRetry") \
    VIEWS(X, CLUSTERS, "clusterFragment", "sunFragment", "clusterMesh") \
    X(CLEAR_SPLATS, COMPUTES, "clearSplats") \
    X(SPLAT, COMPUTES, "splatBricks") \
    X(SPLATTED, IDS, "splatVertex", "splatFragment") \
    X(BRICKS, DEPTHS, "sunFragment", "brickMesh") \
    VIEWS(X, LEAVES, "leafFragment", "leafShadow", "leafMesh") \
    X(OPENED, IDS, "openFragment", "openTask", "openMesh") \
    X(DICED, IDS, "visibleFragment", "diceTask", "diceMesh") \
    VIEWS(X, PICTURES, "viewFragment", "viewShadow", "viewMesh") \
    VIEWS(X, MOSS, "gravelFragment", "sunFragment", "mossTask", "mossMesh") \
    VIEWS(X, BLADES, "grassFragment", "sunFragment", "grassTask", "grassMesh") \
    VIEWS(X, GRAVEL, "gravelFragment", "sunFragment", "gravelTask", "gravelMesh") \
    X(LOOSE, IDS, "looseFragment", "looseTask", "looseMesh") \
    VIEWS(X, LITTER, "gravelFragment", "sunFragment", "litterTask", "litterMesh") \
    X(CROWNS, COMPUTES, "scatterCrowns") \
    X(INJECT, COMPUTES, "injectRadiance") \
    X(GATHER, COMPUTES, "gatherLight") \
    SCREEN(X, TRANSMITTANCE, LIGHT, "transmittanceFragment") \
    SCREEN(X, SCATTERED, LIGHT, "scatteredFragment") \
    SCREEN(X, SKYLIGHT, LIGHT, "skylightFragment") \
    SCREEN(X, SHEET_SHADOW, LIGHT, "sheetShadowFragment") \
    SCREEN(X, CLOUD_SHADOW, LIGHT, "cloudShadowFragment") \
    SCREEN(X, SKY_VIEW, LIGHT, "skyViewFragment") \
    X(AERIAL, COMPUTES, "aerialCompute") \
    X(DOME, COMPUTES, "domeCompute") \
    X(FRAME, COMPUTES, "frameCompute") \
    X(GROUND_FOG, COMPUTES, "groundFogCompute") \
    X(RAIN, LIGHT_OVER, "rainVertex", "rainFragment") \
    X(DROPS, LIGHT_OVER, "dropVertex", "dropFragment") \
    X(FLY_DROPS, COMPUTES, "flyDrops") \
    X(LAND_BEADS, COMPUTES, "landBeads") \
    X(BEND_LEAVES, COMPUTES, "bendLeaves") \
    X(RIDE_BEADS, COMPUTES, "rideBeads") \
    X(BEADS_DRAWN, LIGHT_OVER, "beadVertex", "beadFragment") \
    X(STIR_WAKE, COMPUTES, "stirWake") \
    X(PUSH_WAKE, COMPUTES, "pushWake") \
    X(LIFT_WAKE, COMPUTES, "liftWake") \
    X(DRY_MARKS, COMPUTES, "dryMarks") \
    X(RAISE_SEA, COMPUTES, "raiseSea") \
    X(CROSS_SEA, COMPUTES, "crossSea") \
    X(LAY_SEA, COMPUTES, "laySea") \
    X(LAY_FOAM, COMPUTES, "layFoam") \
    X(SOUND_COAST, COMPUTES, "soundCoast") \
    X(TRACE_COAST, COMPUTES, "traceCoast") \
    X(SPREAD_COAST, COMPUTES, "spreadCoast") \
    X(GAUGE_SWELL, COMPUTES, "gaugeSwell") \
    X(BEND_SWELL, COMPUTES, "bendSwell") \
    X(SHELTER_SEA, COMPUTES, "shelterSea") \
    X(STRIKE_COAST, COMPUTES, "strikeCoast") \
    X(LAY_COAST, COMPUTES, "layCoast") \
    X(FOCUS_LIGHT, COMPUTES, "focusLight") \
    X(LAY_CAUSTICS, COMPUTES, "layCaustics") \
    X(BOLT, LIGHT_OVER, "boltVertex", "boltFragment") \
    SCREEN(X, TEMPORAL, LIGHT, "temporalFragment") \
    X(METER, COMPUTES, "meterCompute") \
    SCREEN(X, BLOOM, LIGHT, "bloomFragment") \
    SCREEN(X, HALO, LIGHT, "wideFragment") \
    X(TONES, COMPUTES, "gatherTones") \
    SCREEN(X, TONEMAP, SURFACE, "tonemapFragment") \
    SCREEN(X, CHART, SURFACE, "mapFragment") \
    X(OVERLAY, SURFACE_OVER, "quadVertex", "quadFragment") \
    X(RAY_TILES, COMPUTES, "rayTiles") \
    X(RAY_PLANTS, COMPUTES, "rayPlants") \
    X(RAY_CHECK, COMPUTES, "rayCheck") \
    X(LIGHT_CELLS, COMPUTES, "lightCells") \
    X(FOLLOW_PATHS, COMPUTES, "followPaths") \
    X(LIGHT_PROBES, COMPUTES, "lightProbes") \
    X(DAY_SPANS, COMPUTES, "daySpans") \
    X(DAY_KNOTS, COMPUTES, "dayKnots") \
    X(DAY_LIGHT, COMPUTES, "dayLight") \
    X(TRACE_SUN, COMPUTES, "traceSun") \
    X(LOOKS, COMPUTES, "lookCompute") \
    X(NOISE, COMPUTES, "noiseCompute") \
    X(RIPPLES, COMPUTES, "rippleCompute") \
    X(SNOWS, COMPUTES, "snowCompute") \
    X(GALAXY, COMPUTES, "galaxyCompute")
#define X(name, ...) name,
typedef enum { PIPELINES(X) PIPELINE_COUNT } Pipeline;
#undef X

// The stages a dependency joins.
enum : VkPipelineStageFlags2 {
    COPY = VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT,
    INDIRECT = VK_PIPELINE_STAGE_2_DRAW_INDIRECT_BIT,
    COMPUTE = VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT,
    BUILD = VK_PIPELINE_STAGE_2_ACCELERATION_STRUCTURE_BUILD_BIT_KHR,
    SHADERS = COMPUTE | VK_PIPELINE_STAGE_2_TASK_SHADER_BIT_EXT | VK_PIPELINE_STAGE_2_MESH_SHADER_BIT_EXT |
              VK_PIPELINE_STAGE_2_VERTEX_SHADER_BIT | VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT,
    TARGETS = VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT | VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT |
              VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT,
};

// device.c

constexpr uint32_t FRAMES = 2;
constexpr VkMemoryPropertyFlags HOST = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                                HOST_READS = HOST | VK_MEMORY_PROPERTY_HOST_CACHED_BIT, NEAR = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
constexpr VkFormat HDR = VK_FORMAT_R16G16B16A16_SFLOAT, DEPTH = VK_FORMAT_D32_SFLOAT, VISIBLE = VK_FORMAT_R32G32_UINT;

typedef struct {
    VkImage image;
    VkImageView view;
    VkDeviceMemory memory;
    VkFormat format;
    VkExtent3D size;
    uint32_t mips;
    uint32_t rows; // Of each terrain layer, if it stacks them.
    bool fresh; // Has not entered the general layout.
} Image;

typedef struct {
    VkBuffer buffer;
    VkDeviceMemory memory;
    void *bytes; // Null unless the host can write it.
    VkDeviceSize size;
} Buffer;

// An image lives at the binding that samples it, or at one of these.
// Those kept from one frame to the next come in pairs, of which each frame slot writes one and reads the other.
enum { HISTORY_IMAGES = BINDINGS, CUMULI_IMAGES = HISTORY_IMAGES + FRAMES, CLOUD_IMAGES = CUMULI_IMAGES + FRAMES,
       CLOUD_NOTES_IMAGES = CLOUD_IMAGES + FRAMES, SURFACE_IMAGES = CLOUD_NOTES_IMAGES + FRAMES,
       COLOUR_IMAGES = SURFACE_IMAGES + FRAMES, TRACE_IMAGES = COLOUR_IMAGES + FRAMES, TARGET = TRACE_IMAGES + FRAMES, IMAGES };
extern Image images[IMAGES];
// So does a buffer. The engine writes one per frame slot; a device-local one is in the first.
enum { COUNTERS = BINDINGS, HEAP, BUFFERS };
extern Buffer buffers[FRAMES][BUFFERS];
extern VkPipeline pipelines[PIPELINE_COUNT];
extern VkCommandBuffer cmd;              // Records from `begin_frame` to `end_frame` and from `begin_setup` to `end_setup`.
extern VkPipelineLayout pipeline_layout;
extern VkExtent2D extent;                // Of every frame-sized target.
extern uint32_t slot;                    // The frame slot that records next. The device has finished with all it owns.
double gpu_took(void);                   // The milliseconds that the last finished frame took of the device.
extern struct Samplers { VkSampler clamp, repeat, shadow, material; } samplers;

typedef struct {
    VkFormat format;
    uint32_t width, height, depth, layers; // One slice unless `depth` or `layers` is given.
    bool mips;
    bool stacked; // Each layer is one of the terrain, and `LAYOUT_STACK` of them share one of the image.
    VkImageUsageFlags usage; // Beside what its bindings imply.
    VkSampler sampler;       // Clamps unless given.
    uint32_t stored;         // The binding through which compute passes write it.
} ImageInfo;

void open_device(bool vsync, const void *shaders, size_t shader_bytes, const void *cache, size_t cache_bytes, uint64_t room);
void build_pipelines(const void *shaders, size_t shader_bytes, const void *cache, size_t cache_bytes);
bool acquire_target(void);
void fit_window(void);

/// Replaces the image at a binding, once the device is idle.
void make_image(uint32_t binding, ImageInfo info);
/// An image for a binding that does not have it yet. Any thread.
Image create_image(uint32_t binding, ImageInfo info);
void destroy_image(Image *i);
#define make_image(binding, ...) make_image(binding, (ImageInfo){__VA_ARGS__})
VkImageView layer_view(uint32_t image, uint32_t layer);
/// Binds a view for the present frame slot alone.
void bind_view(uint32_t binding, VkImageView view, VkSampler sampler);
/// Binds one view in each frame slot's set.
void bind_views(uint32_t binding, VkImageView even, VkImageView odd, VkSampler sampler);
/// Binds one buffer in both sets.
void bind_buffer(uint32_t binding, const Buffer *buffer);
void bind_structure(uint32_t binding, VkAccelerationStructureKHR structure);
/// Where shaders and builds find a buffer that was made with this usage.
constexpr VkBufferUsageFlags ADDRESSED = VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT;
VkDeviceAddress address_of(const Buffer *buffer);
VkDeviceAddress structure_address(VkAccelerationStructureKHR structure);
/// The room that a build takes for structures of `counts` primitives.
VkAccelerationStructureBuildSizesInfoKHR structure_sizes(const VkAccelerationStructureBuildGeometryInfoKHR *build, const uint32_t *counts);
VkAccelerationStructureKHR create_structure(const Buffer *in, VkDeviceSize at, VkDeviceSize size, VkAccelerationStructureTypeKHR type);
void destroy_structure(VkAccelerationStructureKHR structure);
/// What structures that the device has built would take once compacted.
void compact_sizes(uint32_t count, const VkAccelerationStructureKHR *built, VkDeviceSize *sizes);
/// A device-local buffer in both sets, replacing the one at `binding`.
void make_buffer(uint32_t binding, VkDeviceSize size, VkBufferUsageFlags usage);
/// A zeroed buffer for each frame slot that the host writes at `host(binding)`.
void make_host_buffers(uint32_t binding, VkDeviceSize size);
static inline void *host(uint32_t binding) { return buffers[slot][binding].bytes; }

/// Runs `work` with `data` for every part up to `count`, on all cores.
void in_parts(size_t count, void (*work)(const void *data, size_t part), const void *data);
constexpr size_t PART_BYTES = 4 << 20;
/// Room for a one-off upload, which the next `load_*` copies from its start.
void *stage(size_t bytes);
void stage_bytes(const void *bytes, size_t size);
/// Square layers of blocks with their mip chains, layer by layer.
void load_layers(uint32_t binding, VkFormat format, uint32_t side, size_t staged);
/// Records a copy of such layers to those from `first` on.
void copy_chains(const Buffer *from, uint32_t binding, uint32_t first, uint32_t layers);
/// One image, volume or, with `mips`, an image whose other levels are filtered from the first.
void load_image(uint32_t binding, ImageInfo info);
#define load_image(binding, ...) load_image(binding, (ImageInfo){__VA_ARGS__})
/// Queues a copy that the next frame records first, to a layer of an image or an offset in a buffer.
void upload(uint32_t binding, uint32_t where, const void *bytes, size_t size);

/// Zeroes the first level of a layer.
void clear_layer(uint32_t image, uint32_t layer);
/// Records a copy of what a buffer holds from `at` on to a layer.
void copy_layer(uint32_t image, uint32_t layer, const Buffer *from, VkDeviceSize at);
void begin_setup(void);
void end_setup(void);
void begin_frame(void);
void end_frame(bool wait);
/// Ends the timed pass that began at the previous mark.
void mark(const char *pass);
/// Everything written in `from` before is seen in `to` after.
void depend(VkPipelineStageFlags2 from, VkPipelineStageFlags2 to);
/// Halves the first level of an image into all others, layer by layer.
void filter_mips(uint32_t binding, uint32_t layers);
/// Clears the views unless `keep`. Reversed depth clears to infinity, which is zero.
void begin_drawing(VkImageView colour, VkImageView depth, VkExtent2D size, bool keep);
/// Clears an area of a depth view of `size`, and draws only there.
void begin_part(VkImageView depth, VkExtent2D size, VkRect2D area);
void draw_screen(Pipeline pipeline);
/// Runs a full-screen pass over a whole image and lets shaders read it.
void fill(uint32_t image, Pipeline pipeline);
/// Copies an image back to the host once the frame has finished.
Buffer read_back(uint32_t image, uint32_t texel_bytes);
/// Memory with all of `wanted`, or failing that any other, which the host still sees if it asked to.
Buffer create_buffer(VkDeviceSize size, VkBufferUsageFlags usage, VkMemoryPropertyFlags wanted);
void destroy_buffer(Buffer *buffer);

static inline VkExtent2D reduced(uint32_t factor) { return (VkExtent2D){div_ceil(extent.width, factor), div_ceil(extent.height, factor)}; }
static inline void bind_graphics(Pipeline p) { vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipelines[p]); }
static inline void bind_compute(Pipeline p) { vkCmdBindPipeline(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipelines[p]); }
static inline void dispatch(Pipeline p, uint32_t x, uint32_t y, uint32_t z) { bind_compute(p); vkCmdDispatch(cmd, x, y, z); }
/// Push constants. Each record starts at byte zero, and this is the longest.
constexpr uint32_t PUSH_BYTES = sizeof(Shade);
#define push(...) push_bytes(&__VA_ARGS__, sizeof(__VA_ARGS__))
static inline void push_bytes(const void *record, uint32_t size) {
    vkCmdPushConstants(cmd, pipeline_layout, VK_SHADER_STAGE_ALL, 0, size, record);
}

// The view that `gpu_plan` was given, for the passes of the same frame. Metres are those of the ground, but for `sheet`.
typedef double D3 __attribute__((ext_vector_type(3)));
typedef double D2 __attribute__((ext_vector_type(2)));
static inline double dot(D3 a, D3 b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
static inline double length(D3 a) { return sqrt(dot(a, a)); }
extern struct View {
    D3 eye;        // How far it has travelled along its own two axes, and its altitude. All that outlasts a frame counts in these.
    D2 sheet;      // Where it lies on the sheet.
    double scale;  // Metres to a sheet metre there.
    double moved[3][4]; // From the straight space about the eye to that about the eye of the last frame.
    double above;  // Metres over the ground or water below.
    double wind;   // Seconds of wind since the last frame.
    float pixel;   // Radians subtended by one pixel.
    bool chart;    // The chart covers the world, which is not drawn.
    bool gather;   // Gather the light around the camera.
    uint32_t casts; // Shadow levels to redraw.
} view;

// world.c

typedef struct { uint32_t first, count; } Chunks; // A run of the frame's chunks.
constexpr uint32_t CASTS = 2;
void open_world(void);
void forget_world(void);
void plan_shadows(const float sun[3], double clearance, Plan *plan);
bool plan_light(void);
void plan_grass(Globals *g);
void plan_pictures(Globals *g);
void lay_pictures(void);
void shade_tiles(const Shade *shades, size_t count);
void cast_shadows(const Chunks casts[CASTS]);
void gather_light(Chunks nearby);
void cast_grass(void);
void draw_ground(const TileInstance *quarters, uint32_t count);
void draw_plants(Chunks camera, bool history);

// rays.c

void open_rays(void);
void mould_tile(uint32_t layer, const int32_t (*heights)[2], const uint16_t *canopy);
/// Builds the models that `gpu_mould` kept, once all are.
void build_models(void);
void make_ray_targets(void);
void gpu_forget_light(void);
/// Lights the cells that are in view, and traces the sun.
void trace_light(const Globals *g);
void light_probes(const Globals *g);
void light_day(const Globals *g, const Shade *shades, size_t count);
void check_rays(void);
/// Tells whether the world that rays meet has to be built again, and how rays get into it.
void plan_world(Globals *g);
/// Builds the new tiles and, where `seen`, the world again: all terrain quarters and the plants in the chunks.
void build_world(bool seen, uint32_t quarters, Chunks around, uint32_t plants);

// splash.c

void open_splash(void);
/// Moves the waves of the open sea on, and the light that they focus.
void raise_sea(void);
/// Drops all water in the air and on the ground.
void forget_splash(void);
void plan_splash(Globals *g, uint64_t tiles);
/// Moves on the drops, the waves and the wet marks around the eye, once the world that rays meet is there.
void stir_water(const Globals *g);

// film.c

void open_film(void);
void bake_noise(void);
void make_targets(void);
/// Images `part` times narrower than the frame, of which each frame writes one through `out`, may read it at `now`, if not 0, and reads the one
/// before through `last`. `usage` is what they serve for besides.
void make_pair(uint32_t pair, VkFormat format, uint32_t part, uint32_t out, uint32_t now, uint32_t last, VkImageUsageFlags usage);
void forget_film(void);
void plan_film(Globals *g, bool restart);
void draw_sky(const Globals *g);
void resolve(void);
/// Whether the frame that this slot drew last showed a kind of surface.
bool seen_lately(uint32_t kind);
void draw_air(const Globals *g);
void develop(const Globals *g);

// window.c

struct wl_display;
struct wl_surface;
extern struct Window { struct wl_display *display; struct wl_surface *surface; uint32_t size[2]; bool hidden; } window;
