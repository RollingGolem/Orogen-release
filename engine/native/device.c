// The Vulkan device: memory, uploads, pipelines, frame slots, the swapchain and the timer.
#define VK_USE_PLATFORM_WAYLAND_KHR
#include "gpu.h"
#include <pthread.h>

#define X(name) extern typeof(*(PFN_vk##name)nullptr) vk##name; // Of the loader.
INSTANCE_FUNCTIONS(X)
#undef X
#define X(name) PFN_vk##name vk##name;
DEVICE_FUNCTIONS(X)
#undef X

/// The task and mesh shaders run groups of this many threads and share values across each as one subgroup.
constexpr uint32_t WAVE = 32;
static const VkDescriptorType KINDS[BINDINGS] = {BINDING_KINDS};

Image images[IMAGES];
Buffer buffers[FRAMES][BUFFERS];
VkPipeline pipelines[PIPELINE_COUNT];
VkCommandBuffer cmd;
VkPipelineLayout pipeline_layout;
VkExtent2D extent;
uint32_t slot;
struct Samplers samplers;

static VkInstance instance;
static VkPhysicalDevice gpu;
static VkPhysicalDeviceMemoryProperties memory_types;
static VkDevice device;
static VkQueue queue;
static uint32_t family;
static VkDescriptorSetLayout set_layout;
static VkDescriptorPool set_pool;
static VkDescriptorSet sets[FRAMES];
static VkPipelineCache pipeline_cache;
static double timer_tick, frame_ms; // Milliseconds.

typedef struct { VkCommandPool pool; VkCommandBuffer cmd; } Recorder;
static Recorder setup;

// Copies that a slot's next frame records.
typedef struct { uint32_t binding, where; VkDeviceSize source, size; } Copy;
#define PADDED(bytes) (((bytes) + 15ull) & ~15ull) // Every texel divides 16 bytes.
constexpr uint64_t TILE_TEXELS = LAYOUT_S * LAYOUT_S;
constexpr uint64_t TILE_BYTES = PADDED(TILE_TEXELS * 8) + PADDED(TILE_TEXELS * 4) + PADDED(TILE_TEXELS * 2) + PADDED(FLOW * FLOW * 8);
// A jump uploads a full chain of tiles.
constexpr uint32_t FRAME_TILES = UPLOADS > LAYOUT_MAX_LEVEL + 1 ? UPLOADS : LAYOUT_MAX_LEVEL + 1;
constexpr uint64_t STAGING_BYTES =
    FRAME_TILES * TILE_BYTES + UPLOADS * SLAB_PLANTS * sizeof(Plant) + WEATHER_LAYERS * WEATHER_BYTES + LAYOUT_FOG_LAYERS * FOG_MAP * FOG_MAP * 8;

constexpr uint32_t MARKS = 48;
static struct Slot {
    Recorder recorder;
    VkFence fence;
    VkSemaphore acquired;
    Buffer staging;
    VkDeviceSize staged;
    Copy copies[4 * FRAME_TILES + UPLOADS + WEATHER_LAYERS + LAYOUT_FOG_LAYERS];
    uint32_t copy_count;
    VkQueryPool marks;
    const char *passes[MARKS];
    uint32_t mark_count;
} slots[FRAMES];

static struct {
    VkSurfaceKHR surface;
    VkSwapchainKHR chain;
    VkSurfaceFormatKHR format;
    VkPresentModeKHR mode;
    struct { VkImage image; VkImageView view; VkSemaphore rendered; } images[8];
    uint32_t count, acquired;
    uint32_t fitted[2]; // The window size the images fit, or zero once presenting found them out of date.
} swap;

// Work for all cores

typedef struct { size_t next, count; void (*work)(const void *, size_t); const void *data; } Parts;

static void *take_parts(void *parts) {
    Parts *p = parts;
    for (size_t k; (k = __atomic_fetch_add(&p->next, 1, __ATOMIC_RELAXED)) < p->count;) p->work(p->data, k);
    return nullptr;
}

void in_parts(size_t count, void (*work)(const void *, size_t), const void *data) {
    Parts parts = {0, count, work, data};
    pthread_t threads[16];
    size_t helpers = sysconf(_SC_NPROCESSORS_ONLN) - 1;
    helpers = helpers < COUNT(threads) ? helpers : COUNT(threads);
    helpers = helpers < count ? helpers : count;
    for (size_t t = 0; t < helpers; t++) pthread_create(&threads[t], nullptr, take_parts, &parts);
    take_parts(&parts);
    for (size_t t = 0; t < helpers; t++) pthread_join(threads[t], nullptr);
}

// Memory

static uint32_t memory_type(uint32_t allowed, VkMemoryPropertyFlags wanted) {
    for (uint32_t i = 0; i < memory_types.memoryTypeCount; i++)
        if (allowed >> i & 1 && (memory_types.memoryTypes[i].propertyFlags & wanted) == wanted) return i;
    return UINT32_MAX;
}

/// Memory with all of `wanted`, or where there is none left, any other. What the host writes it must see there too.
static VkDeviceMemory allocate(VkMemoryRequirements needs, VkMemoryPropertyFlags wanted, VkImage image) {
    VkMemoryDedicatedAllocateInfo whole = {VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .image = image};
    VkMemoryAllocateFlagsInfo addressed = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO, .flags = VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT};
    VkMemoryAllocateInfo info = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, image ? (void *)&whole : (void *)&addressed, needs.size};
    VkDeviceMemory memory;
    info.memoryTypeIndex = memory_type(needs.memoryTypeBits, wanted);
    if (info.memoryTypeIndex != UINT32_MAX && vkAllocateMemory(device, &info, nullptr, &memory) == VK_SUCCESS) return memory;
    fprintf(stderr, "video memory is full: %zu MB go to system memory, which is slow\n", (size_t)(needs.size >> 20));
    for (info.memoryTypeIndex = 0; info.memoryTypeIndex < memory_types.memoryTypeCount; info.memoryTypeIndex++) {
        VkMemoryPropertyFlags has = memory_types.memoryTypes[info.memoryTypeIndex].propertyFlags;
        if (!(needs.memoryTypeBits >> info.memoryTypeIndex & 1) || (wanted & ~has & HOST)) continue;
        if (vkAllocateMemory(device, &info, nullptr, &memory) == VK_SUCCESS) return memory;
    }
    die("no memory is left");
    return memory;
}

Buffer create_buffer(VkDeviceSize size, VkBufferUsageFlags usage, VkMemoryPropertyFlags wanted) {
    Buffer b = {.size = size};
    VkBufferCreateInfo info = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size, .usage = usage};
    check(vkCreateBuffer(device, &info, nullptr, &b.buffer));
    VkMemoryRequirements needs;
    vkGetBufferMemoryRequirements(device, b.buffer, &needs);
    b.memory = allocate(needs, wanted, nullptr);
    check(vkBindBufferMemory(device, b.buffer, b.memory, 0));
    if (wanted & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) check(vkMapMemory(device, b.memory, 0, VK_WHOLE_SIZE, 0, &b.bytes));
    return b;
}

void destroy_buffer(Buffer *b) {
    vkDestroyBuffer(device, b->buffer, nullptr);
    vkFreeMemory(device, b->memory, nullptr);
    *b = (Buffer){};
}

void destroy_image(Image *i) {
    vkDestroyImageView(device, i->view, nullptr);
    vkDestroyImage(device, i->image, nullptr);
    vkFreeMemory(device, i->memory, nullptr);
    *i = (Image){};
}

static VkImageSubresourceRange whole(VkFormat format) {
    return (VkImageSubresourceRange){format == DEPTH ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT,
                                     0, VK_REMAINING_MIP_LEVELS, 0, VK_REMAINING_ARRAY_LAYERS};
}

static VkImageView create_view(VkImage image, VkFormat format, VkImageViewType type, VkImageSubresourceRange range) {
    VkImageViewCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO, .image = image, .viewType = type, .format = format,
                                  .subresourceRange = range};
    VkImageView made;
    check(vkCreateImageView(device, &info, nullptr, &made));
    return made;
}

static void bind(uint32_t binding, uint32_t set, const VkDescriptorImageInfo *image, const VkDescriptorBufferInfo *buffer, const void *next) {
    VkWriteDescriptorSet write = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, next, .dstSet = sets[set], .dstBinding = binding,
                                  .descriptorCount = 1, .descriptorType = KINDS[binding], .pImageInfo = image, .pBufferInfo = buffer};
    vkUpdateDescriptorSets(device, 1, &write, 0, nullptr);
}

void bind_view(uint32_t binding, VkImageView view, VkSampler sampler) {
    bind(binding, slot, &(VkDescriptorImageInfo){sampler, view, VK_IMAGE_LAYOUT_GENERAL}, nullptr, nullptr);
}

void bind_views(uint32_t binding, VkImageView even, VkImageView odd, VkSampler sampler) {
    bind(binding, 0, &(VkDescriptorImageInfo){sampler, even, VK_IMAGE_LAYOUT_GENERAL}, nullptr, nullptr);
    bind(binding, 1, &(VkDescriptorImageInfo){sampler, odd, VK_IMAGE_LAYOUT_GENERAL}, nullptr, nullptr);
}

static VkImageViewType view_type(ImageInfo info) {
    return info.depth ? VK_IMAGE_VIEW_TYPE_3D : info.layers ? VK_IMAGE_VIEW_TYPE_2D_ARRAY : VK_IMAGE_VIEW_TYPE_2D;
}

Image create_image(uint32_t binding, ImageInfo info) {
    uint32_t rows = info.stacked ? info.height : 0;
    if (rows) info.height *= LAYOUT_STACK, info.layers = div_ceil(info.layers, LAYOUT_STACK);
    bool stored = info.stored || (binding < BINDINGS && KINDS[binding] == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE);
    bool sampled = binding < BINDINGS && KINDS[binding] != VK_DESCRIPTOR_TYPE_STORAGE_IMAGE;
    Image made = {.format = info.format, .size = {info.width, info.height, info.depth ? info.depth : 1}, .rows = rows, .fresh = true,
                    .mips = info.mips ? 32 - __builtin_clz(info.width > info.height ? info.width : info.height) : 1};
    VkImageCreateInfo create = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                                .imageType = info.depth ? VK_IMAGE_TYPE_3D : VK_IMAGE_TYPE_2D,
                                .format = info.format, .extent = made.size, .mipLevels = made.mips,
                                .arrayLayers = info.layers ? info.layers : 1, .samples = VK_SAMPLE_COUNT_1_BIT,
                                .usage = info.usage | (stored ? VK_IMAGE_USAGE_STORAGE_BIT : 0) |
                                         (sampled ? VK_IMAGE_USAGE_SAMPLED_BIT : 0)};
    check(vkCreateImage(device, &create, nullptr, &made.image));
    VkMemoryRequirements needs;
    vkGetImageMemoryRequirements(device, made.image, &needs);
    made.memory = allocate(needs, NEAR, made.image);
    check(vkBindImageMemory(device, made.image, made.memory, 0));
    made.view = create_view(made.image, info.format, view_type(info), whole(info.format));
    return made;
}

void (make_image)(uint32_t binding, ImageInfo info) {
    check(vkDeviceWaitIdle(device));
    Image *made = &images[binding];
    destroy_image(made);
    *made = create_image(binding, info);
    if (binding < BINDINGS) bind_views(binding, made->view, made->view, info.sampler ? info.sampler : samplers.clamp);
    if (info.stored) {
        // Shaders write the first level alone.
        VkImageSubresourceRange first = whole(info.format);
        first.levelCount = 1;
        VkImageView out = info.mips ? create_view(made->image, info.format, view_type(info), first) : made->view;
        bind_views(info.stored, out, out, nullptr);
    }
}

VkImageView layer_view(uint32_t image, uint32_t layer) {
    VkImageSubresourceRange range = {whole(images[image].format).aspectMask, 0, 1, layer, 1};
    return create_view(images[image].image, images[image].format, VK_IMAGE_VIEW_TYPE_2D, range);
}

static VkBufferUsageFlags usage_of(uint32_t binding) {
    return KINDS[binding] == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER ? VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT : VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
}

void bind_buffer(uint32_t binding, const Buffer *b) {
    for (uint32_t s = 0; s < FRAMES; s++) bind(binding, s, nullptr, &(VkDescriptorBufferInfo){b->buffer, 0, VK_WHOLE_SIZE}, nullptr);
}

void bind_structure(uint32_t binding, VkAccelerationStructureKHR structure) {
    VkWriteDescriptorSetAccelerationStructureKHR one = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET_ACCELERATION_STRUCTURE_KHR,
                                                        .accelerationStructureCount = 1, .pAccelerationStructures = &structure};
    for (uint32_t s = 0; s < FRAMES; s++) bind(binding, s, nullptr, nullptr, &one);
}

VkDeviceAddress address_of(const Buffer *b) {
    return vkGetBufferDeviceAddress(device, &(VkBufferDeviceAddressInfo){VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO, .buffer = b->buffer});
}

VkDeviceAddress structure_address(VkAccelerationStructureKHR structure) {
    return vkGetAccelerationStructureDeviceAddressKHR(device, &(VkAccelerationStructureDeviceAddressInfoKHR){
        VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_DEVICE_ADDRESS_INFO_KHR, .accelerationStructure = structure});
}

VkAccelerationStructureBuildSizesInfoKHR structure_sizes(const VkAccelerationStructureBuildGeometryInfoKHR *build, const uint32_t *counts) {
    VkAccelerationStructureBuildSizesInfoKHR sizes = {VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_BUILD_SIZES_INFO_KHR};
    vkGetAccelerationStructureBuildSizesKHR(device, VK_ACCELERATION_STRUCTURE_BUILD_TYPE_DEVICE_KHR, build, counts, &sizes);
    return sizes;
}

VkAccelerationStructureKHR create_structure(const Buffer *in, VkDeviceSize at, VkDeviceSize size, VkAccelerationStructureTypeKHR type) {
    VkAccelerationStructureCreateInfoKHR info = {VK_STRUCTURE_TYPE_ACCELERATION_STRUCTURE_CREATE_INFO_KHR, .buffer = in->buffer,
                                                 .offset = at, .size = size, .type = type};
    VkAccelerationStructureKHR made;
    check(vkCreateAccelerationStructureKHR(device, &info, nullptr, &made));
    return made;
}

void destroy_structure(VkAccelerationStructureKHR structure) { vkDestroyAccelerationStructureKHR(device, structure, nullptr); }

void compact_sizes(uint32_t count, const VkAccelerationStructureKHR *built, VkDeviceSize *sizes) {
    constexpr VkQueryType SIZE = VK_QUERY_TYPE_ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR;
    VkQueryPool pool;
    check(vkCreateQueryPool(device, &(VkQueryPoolCreateInfo){VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = SIZE, .queryCount = count},
                            nullptr, &pool));
    begin_setup();
    vkCmdResetQueryPool(cmd, pool, 0, count);
    vkCmdWriteAccelerationStructuresPropertiesKHR(cmd, count, built, SIZE, pool, 0);
    end_setup();
    check(vkGetQueryPoolResults(device, pool, 0, count, count * sizeof *sizes, sizes, sizeof *sizes, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT));
    vkDestroyQueryPool(device, pool, nullptr);
}

void make_buffer(uint32_t binding, VkDeviceSize size, VkBufferUsageFlags usage) {
    check(vkDeviceWaitIdle(device));
    destroy_buffer(&buffers[0][binding]);
    buffers[0][binding] = create_buffer(size, usage | usage_of(binding), NEAR);
    bind_buffer(binding, &buffers[0][binding]);
}

void make_host_buffers(uint32_t binding, VkDeviceSize size) {
    for (uint32_t s = 0; s < FRAMES; s++) {
        Buffer *b = &buffers[s][binding];
        *b = create_buffer(size, usage_of(binding), HOST | NEAR);
        memset(b->bytes, 0, size);
        bind(binding, s, nullptr, &(VkDescriptorBufferInfo){b->buffer, 0, VK_WHOLE_SIZE}, nullptr);
    }
}

// Commands

static void barrier(const VkMemoryBarrier2 *memory, const VkImageMemoryBarrier2 *image, uint32_t count) {
    VkDependencyInfo info = {VK_STRUCTURE_TYPE_DEPENDENCY_INFO, .memoryBarrierCount = memory != nullptr, .pMemoryBarriers = memory,
                             .imageMemoryBarrierCount = count, .pImageMemoryBarriers = image};
    vkCmdPipelineBarrier2(cmd, &info);
}

void depend(VkPipelineStageFlags2 from, VkPipelineStageFlags2 to) {
    barrier(&(VkMemoryBarrier2){VK_STRUCTURE_TYPE_MEMORY_BARRIER_2, nullptr, from, VK_ACCESS_2_MEMORY_WRITE_BIT, to,
                                VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT}, nullptr, 0);
}

static VkImageMemoryBarrier2 entering(VkImage image, VkFormat format, VkImageLayout from, VkImageLayout to, VkPipelineStageFlags2 before,
                                      VkPipelineStageFlags2 after) {
    return (VkImageMemoryBarrier2){VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,
                                   .srcStageMask = before, .srcAccessMask = before ? VK_ACCESS_2_MEMORY_WRITE_BIT : 0,
                                   .dstStageMask = after,
                                   .dstAccessMask = after ? VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT : 0,
                                   .oldLayout = from, .newLayout = to, .image = image, .subresourceRange = whole(format)};
}

static Recorder create_recorder(void) {
    Recorder r;
    VkCommandPoolCreateInfo pool = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, .queueFamilyIndex = family};
    check(vkCreateCommandPool(device, &pool, nullptr, &r.pool));
    VkCommandBufferAllocateInfo buffer = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, .commandPool = r.pool, .commandBufferCount = 1};
    check(vkAllocateCommandBuffers(device, &buffer, &r.cmd));
    return r;
}

static void record(Recorder r) {
    check(vkResetCommandPool(device, r.pool, 0));
    cmd = r.cmd;
    check(vkBeginCommandBuffer(cmd, &(VkCommandBufferBeginInfo){VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                                                .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT}));
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline_layout, 0, 1, &sets[slot], 0, nullptr);
    vkCmdBindDescriptorSets(cmd, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline_layout, 0, 1, &sets[slot], 0, nullptr);
    VkImageMemoryBarrier2 fresh[IMAGES];
    uint32_t count = 0;
    for (uint32_t i = 0; i < IMAGES; i++) {
        if (!images[i].fresh) continue;
        images[i].fresh = false;
        fresh[count++] = entering(images[i].image, images[i].format, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_GENERAL, 0,
                                  VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT);
    }
    if (count) barrier(nullptr, fresh, count);
}

void begin_setup(void) {
    check(vkDeviceWaitIdle(device));
    record(setup);
}

void end_setup(void) {
    check(vkEndCommandBuffer(cmd));
    check(vkQueueSubmit(queue, 1, &(VkSubmitInfo){VK_STRUCTURE_TYPE_SUBMIT_INFO, .commandBufferCount = 1, .pCommandBuffers = &cmd},
                        nullptr));
    check(vkQueueWaitIdle(queue));
}

static void begin_area(VkImageView colour, VkImageView depth, VkExtent2D size, VkRect2D area, bool keep) {
    VkRenderingAttachmentInfo target = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO, .imageView = colour,
                                        .imageLayout = VK_IMAGE_LAYOUT_GENERAL,
                                        .loadOp = keep ? VK_ATTACHMENT_LOAD_OP_LOAD : VK_ATTACHMENT_LOAD_OP_CLEAR,
                                        .storeOp = VK_ATTACHMENT_STORE_OP_STORE};
    VkRenderingAttachmentInfo ground = target;
    ground.imageView = depth;
    vkCmdBeginRendering(cmd, &(VkRenderingInfo){VK_STRUCTURE_TYPE_RENDERING_INFO, .renderArea = area, .layerCount = 1,
                                                .colorAttachmentCount = colour != nullptr, .pColorAttachments = &target,
                                                .pDepthAttachment = depth ? &ground : nullptr});
    // A negative height keeps +Y up.
    vkCmdSetViewport(cmd, 0, 1, &(VkViewport){0, size.height, size.width, -(float)size.height, 0, 1});
    vkCmdSetScissor(cmd, 0, 1, &area);
}

void begin_drawing(VkImageView colour, VkImageView depth, VkExtent2D size, bool keep) {
    begin_area(colour, depth, size, (VkRect2D){.extent = size}, keep);
}

void begin_part(VkImageView depth, VkExtent2D size, VkRect2D area) { begin_area(nullptr, depth, size, area, false); }

void draw_screen(Pipeline pipeline) {
    bind_graphics(pipeline);
    vkCmdDraw(cmd, 3, 1, 0, 0);
}

void fill(uint32_t image, Pipeline pipeline) {
    begin_drawing(images[image].view, nullptr, (VkExtent2D){images[image].size.width, images[image].size.height}, false);
    draw_screen(pipeline);
    vkCmdEndRendering(cmd);
    depend(TARGETS, SHADERS);
}

// Uploads

static Buffer scratch;

void *stage(size_t bytes) {
    // In video memory, since the kernel takes longer to pin as much of its own than all cores to fill it.
    scratch = create_buffer(bytes, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, HOST | NEAR);
    return scratch.bytes;
}

typedef struct { char *to; const char *from; size_t size; } Bytes;

static void copy_part(const void *data, size_t part) {
    const Bytes *b = data;
    size_t at = part * PART_BYTES, left = b->size - at;
    memcpy(b->to + at, b->from + at, left < PART_BYTES ? left : PART_BYTES);
}

void stage_bytes(const void *bytes, size_t size) {
    in_parts(div_ceil(size, PART_BYTES), copy_part, &(Bytes){stage(size), bytes, size});
}

static VkImageSubresourceLayers level(uint32_t mip, uint32_t layer) {
    return (VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT, mip, layer, 1};
}

void load_layers(uint32_t binding, VkFormat format, uint32_t side, size_t staged) {
    uint32_t block_bytes = format == VK_FORMAT_BC4_UNORM_BLOCK ? 8 : 16, mips = 32 - __builtin_clz(side);
    size_t layer_bytes = 0;
    for (uint32_t mip = 0; mip < mips; mip++) {
        size_t row = div_ceil(side >> mip, 4);
        layer_bytes += row * row * block_bytes;
    }
    uint32_t layers = staged / layer_bytes;
    if (!layers || layers * layer_bytes != staged) die("the texture array of binding %u is not whole mip chains", binding);
    make_image(binding, format, side, side, .layers = layers, .mips = true, .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT,
               .sampler = samplers.material);
    begin_setup();
    copy_chains(&scratch, binding, 0, layers);
    end_setup();
    destroy_buffer(&scratch);
}

void copy_chains(const Buffer *from, uint32_t binding, uint32_t first, uint32_t layers) {
    uint32_t side = images[binding].size.width, mips = images[binding].mips, block_bytes = images[binding].format == VK_FORMAT_BC4_UNORM_BLOCK ? 8 : 16;
    VkBufferImageCopy *regions = malloc(layers * mips * sizeof *regions), *region = regions;
    size_t offset = 0;
    for (uint32_t layer = first; layer < first + layers; layer++) {
        for (uint32_t mip = 0; mip < mips; mip++) {
            size_t row = div_ceil(side >> mip, 4);
            *region++ = (VkBufferImageCopy){offset, .imageSubresource = level(mip, layer), .imageExtent = {side >> mip, side >> mip, 1}};
            offset += row * row * block_bytes;
        }
    }
    vkCmdCopyBufferToImage(cmd, from->buffer, images[binding].image, VK_IMAGE_LAYOUT_GENERAL, layers * mips, regions);
    free(regions);
}

void filter_mips(uint32_t binding, uint32_t layers) {
    const Image *i = &images[binding];
    VkOffset3D from = {i->size.width, i->size.height, 1};
    for (uint32_t mip = 1; mip < i->mips; mip++) {
        VkOffset3D to = {from.x > 1 ? from.x / 2 : 1, from.y > 1 ? from.y / 2 : 1, 1};
        VkImageSubresourceLayers source = level(mip - 1, 0), target = level(mip, 0);
        source.layerCount = target.layerCount = layers;
        if (mip > 1) depend(COPY, COPY);
        vkCmdBlitImage(cmd, i->image, VK_IMAGE_LAYOUT_GENERAL, i->image, VK_IMAGE_LAYOUT_GENERAL, 1,
                       &(VkImageBlit){source, {{}, from}, target, {{}, to}}, VK_FILTER_LINEAR);
        from = to;
    }
}

void (load_image)(uint32_t binding, ImageInfo info) {
    info.usage |= VK_IMAGE_USAGE_TRANSFER_DST_BIT | (info.mips ? VK_IMAGE_USAGE_TRANSFER_SRC_BIT : 0);
    (make_image)(binding, info);
    Image *made = &images[binding];
    begin_setup();
    vkCmdCopyBufferToImage(cmd, scratch.buffer, made->image, VK_IMAGE_LAYOUT_GENERAL, 1,
                           &(VkBufferImageCopy){.imageSubresource = level(0, 0), .imageExtent = made->size});
    depend(COPY, COPY);
    if (info.mips) filter_mips(binding, 1);
    end_setup();
    destroy_buffer(&scratch);
}

void upload(uint32_t binding, uint32_t where, const void *bytes, size_t size) {
    struct Slot *s = &slots[slot];
    if (s->copy_count == COUNT(s->copies) || s->staged + size > s->staging.size) die("a frame uploads more than its staging holds");
    s->copies[s->copy_count++] = (Copy){binding, where, s->staged, size};
    memcpy((char *)s->staging.bytes + s->staged, bytes, size);
    s->staged += PADDED(size);
}

void copy_layer(uint32_t image, uint32_t layer, const Buffer *from, VkDeviceSize at) {
    const Image *i = &images[image];
    VkBufferImageCopy copy = {at, .imageSubresource = level(0, layer), .imageExtent = i->size};
    if (i->rows) {
        copy.imageSubresource.baseArrayLayer = layer / LAYOUT_STACK;
        copy.imageOffset.y = layer % LAYOUT_STACK * i->rows;
        copy.imageExtent.height = i->rows;
    }
    vkCmdCopyBufferToImage(cmd, from->buffer, i->image, VK_IMAGE_LAYOUT_GENERAL, 1, &copy);
}

static void flush_uploads(void) {
    struct Slot *s = &slots[slot];
    if (!s->copy_count) return;
    for (Copy *c = s->copies; c < s->copies + s->copy_count; c++) {
        if (images[c->binding].image)
            copy_layer(c->binding, c->where, &s->staging, c->source);
        else
            vkCmdCopyBuffer(cmd, s->staging.buffer, buffers[0][c->binding].buffer, 1, &(VkBufferCopy){c->source, c->where, c->size});
    }
    depend(COPY, SHADERS);
    s->copy_count = s->staged = 0;
}

void clear_layer(uint32_t image, uint32_t layer) {
    vkCmdClearColorImage(cmd, images[image].image, VK_IMAGE_LAYOUT_GENERAL, &(VkClearColorValue){}, 1,
                         &(VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, layer, 1});
}

Buffer read_back(uint32_t image, uint32_t texel_bytes) {
    Image *i = &images[image];
    Buffer texels = create_buffer((VkDeviceSize)i->size.width * i->size.height * texel_bytes, VK_BUFFER_USAGE_TRANSFER_DST_BIT, HOST_READS);
    VkImageSubresourceLayers layers = {whole(i->format).aspectMask, 0, 0, 1};
    vkCmdCopyImageToBuffer(cmd, i->image, VK_IMAGE_LAYOUT_GENERAL, texels.buffer, 1,
                           &(VkBufferImageCopy){.imageSubresource = layers, .imageExtent = i->size});
    return texels;
}

// Pipelines

typedef struct { const char *name; VkShaderStageFlagBits stage; VkShaderModuleCreateInfo code; } Entry;
static Entry entries[2 * PIPELINE_COUNT];
static uint32_t entry_count;
static struct { Into into; const char *names[3]; } const PROGRAMS[] = {
#define X(name, into, ...) {into, {__VA_ARGS__}},
    PIPELINES(X)
#undef X
};

/// Finds the entry points of a SPIR-V module, which all come before its first function.
static void find_entries(const uint32_t *code, size_t bytes) {
    constexpr uint32_t ENTRY_POINT = 15, FUNCTION = 54;
    for (const uint32_t *op = code + 5, *end = code + bytes / 4; op < end && *op >> 16 && (*op & 0xFFFF) != FUNCTION; op += *op >> 16) {
        if ((*op & 0xFFFF) != ENTRY_POINT) continue;
        if (entry_count == COUNT(entries)) die("too many shader entry points");
        VkShaderStageFlagBits stage = op[1] == 0      ? VK_SHADER_STAGE_VERTEX_BIT
                                      : op[1] == 4    ? VK_SHADER_STAGE_FRAGMENT_BIT
                                      : op[1] == 5    ? VK_SHADER_STAGE_COMPUTE_BIT
                                      : op[1] == 5364 ? VK_SHADER_STAGE_TASK_BIT_EXT
                                                      : VK_SHADER_STAGE_MESH_BIT_EXT;
        entries[entry_count++] = (Entry){(const char *)(op + 3), stage,
                                         {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO, .codeSize = bytes, .pCode = code}};
    }
}

static VkPipeline build_pipeline(Pipeline p) {
    VkPipelineShaderStageCreateInfo stages[3];
    uint32_t count = 0;
    for (; count < 3 && PROGRAMS[p].names[count]; count++) {
        const Entry *entry = entries;
        while (entry < entries + entry_count && strcmp(entry->name, PROGRAMS[p].names[count])) entry++;
        if (entry == entries + entry_count) die("no shader has the entry point %s", PROGRAMS[p].names[count]);
        stages[count] = (VkPipelineShaderStageCreateInfo){VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, &entry->code,
                                                          .stage = entry->stage, .pName = entry->name};
    }
    Into into = PROGRAMS[p].into;
    VkPipeline made;
    if (into == COMPUTES) {
        VkComputePipelineCreateInfo info = {VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO, .stage = stages[0], .layout = pipeline_layout};
        check(vkCreateComputePipelines(device, pipeline_cache, 1, &info, nullptr, &made));
        return made;
    }
    bool deep = into == IDS || into == DEPTHS, over = into == LIGHT_OVER || into == SURFACE_OVER;
    VkFormat colour = into == IDS ? VISIBLE : into == LIGHT || into == LIGHT_OVER ? HDR : swap.format.format;
    VkPipelineRenderingCreateInfo targets = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, .colorAttachmentCount = into != DEPTHS,
                                             .pColorAttachmentFormats = &colour,
                                             .depthAttachmentFormat = deep ? DEPTH : VK_FORMAT_UNDEFINED};
    static const VkPipelineVertexInputStateCreateInfo NO_INPUT = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    static const VkPipelineInputAssemblyStateCreateInfo TRIANGLES = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
                                                                     .topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
    static const VkPipelineViewportStateCreateInfo ONE_VIEW = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1,
                                                               .scissorCount = 1};
    static const VkPipelineRasterizationStateCreateInfo BOTH_SIDES = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
                                                                      .lineWidth = 1};
    static const VkPipelineMultisampleStateCreateInfo ONE_SAMPLE = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
                                                                    .rasterizationSamples = VK_SAMPLE_COUNT_1_BIT};
    static const VkDynamicState SIZES[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
    static const VkPipelineDynamicStateCreateInfo SIZED_LATER = {VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
                                                                 .dynamicStateCount = 2,
                                                                 .pDynamicStates = SIZES};
    VkPipelineDepthStencilStateCreateInfo depth = {VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO, .depthTestEnable = deep,
                                                   .depthWriteEnable = deep, .depthCompareOp = VK_COMPARE_OP_GREATER};
    // Premultiplied alpha.
    VkPipelineColorBlendAttachmentState mix = {over, VK_BLEND_FACTOR_ONE, VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA,
                                               .srcAlphaBlendFactor = VK_BLEND_FACTOR_ONE,
                                               .colorWriteMask = over ? 7 : 15};
    VkPipelineColorBlendStateCreateInfo blend = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
                                                 .attachmentCount = into != DEPTHS,
                                                 .pAttachments = &mix};
    VkGraphicsPipelineCreateInfo info = {
        VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO, &targets, .stageCount = count, .pStages = stages, .pVertexInputState = &NO_INPUT,
        .pInputAssemblyState = &TRIANGLES, .pViewportState = &ONE_VIEW, .pRasterizationState = &BOTH_SIDES,
        .pMultisampleState = &ONE_SAMPLE,
        .pDepthStencilState = &depth, .pColorBlendState = &blend, .pDynamicState = &SIZED_LATER, .layout = pipeline_layout};
    check(vkCreateGraphicsPipelines(device, pipeline_cache, 1, &info, nullptr, &made));
    return made;
}

static void build_part(const void *, size_t p) { pipelines[p] = build_pipeline(p); }

/// Builds every pipeline from the modules of `shaders.pack`, on all cores, reusing what `cache` holds of them.
void build_pipelines(const void *shaders, size_t shader_bytes, const void *cache, size_t cache_bytes) {
    check(vkDeviceWaitIdle(device));
    for (uint32_t p = 0; p < PIPELINE_COUNT; p++) vkDestroyPipeline(device, pipelines[p], nullptr);
    // A cache that outlived its shaders would only ever grow.
    vkDestroyPipelineCache(device, pipeline_cache, nullptr);
    VkPipelineCacheCreateInfo info = {VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO, .initialDataSize = cache_bytes, .pInitialData = cache};
    check(vkCreatePipelineCache(device, &info, nullptr, &pipeline_cache));
    const uint32_t *word = shaders, *end = (const uint32_t *)shaders + shader_bytes / 4;
    entry_count = 0;
    for (uint32_t modules = *word++; modules; modules--) {
        uint32_t bytes = *word++;
        if (word + bytes / 4 > end) die("the shader pack is cut short");
        find_entries(word, bytes);
        word += bytes / 4;
    }
    in_parts(PIPELINE_COUNT, build_part, nullptr);
}

size_t gpu_pipelines(void *out, size_t capacity) {
    size_t size = capacity;
    return vkGetPipelineCacheData(device, pipeline_cache, &size, capacity ? out : nullptr) == VK_SUCCESS ? size : 0;
}

// The device

static bool has_extension(VkPhysicalDevice on, const char *name) {
    static VkExtensionProperties offered[1024];
    uint32_t count = COUNT(offered);
    vkEnumerateDeviceExtensionProperties(on, nullptr, &count, offered);
    for (uint32_t i = 0; i < count; i++)
        if (!strcmp(offered[i].extensionName, name)) return true;
    return false;
}

/// Takes a discrete GPU over any other of those that draw meshes to the window.
static void select_gpu(void) {
    VkPhysicalDevice found[8];
    uint32_t count = COUNT(found);
    vkEnumeratePhysicalDevices(instance, &count, found);
    VkPhysicalDeviceVulkan11Properties chosen = {};
    float tick = 0;
    for (uint32_t i = 0; i < count; i++) {
        VkPhysicalDeviceVulkan11Properties subgroups = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_PROPERTIES};
        VkPhysicalDeviceProperties2 about = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, &subgroups};
        vkGetPhysicalDeviceProperties2(found[i], &about);
        bool discrete = about.properties.deviceType == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU;
        if ((gpu && !discrete) || about.properties.apiVersion < VK_API_VERSION_1_4 ||
            !has_extension(found[i], VK_EXT_MESH_SHADER_EXTENSION_NAME) || !has_extension(found[i], VK_KHR_RAY_QUERY_EXTENSION_NAME) ||
            !has_extension(found[i], VK_EXT_SHADER_IMAGE_ATOMIC_INT64_EXTENSION_NAME)) continue;
        VkQueueFamilyProperties families[16];
        uint32_t family_count = COUNT(families);
        vkGetPhysicalDeviceQueueFamilyProperties(found[i], &family_count, families);
        for (uint32_t f = 0; f < family_count; f++) {
            VkBool32 presents = false;
            vkGetPhysicalDeviceSurfaceSupportKHR(found[i], f, swap.surface, &presents);
            if (!presents || !(families[f].queueFlags & VK_QUEUE_GRAPHICS_BIT)) continue;
            gpu = found[i], family = f, chosen = subgroups, tick = about.properties.limits.timestampPeriod;
            break;
        }
        if (gpu && discrete) break;
    }
    if (!gpu) die("no GPU has Vulkan 1.4, mesh shaders, ray queries, 64-bit image atomics and a queue that draws to the window");
    constexpr VkShaderStageFlags STAGES = VK_SHADER_STAGE_COMPUTE_BIT | VK_SHADER_STAGE_TASK_BIT_EXT | VK_SHADER_STAGE_MESH_BIT_EXT;
    constexpr VkSubgroupFeatureFlags FEATURES = VK_SUBGROUP_FEATURE_BASIC_BIT | VK_SUBGROUP_FEATURE_VOTE_BIT |
                                                VK_SUBGROUP_FEATURE_ARITHMETIC_BIT | VK_SUBGROUP_FEATURE_BALLOT_BIT |
                                                VK_SUBGROUP_FEATURE_SHUFFLE_BIT;
    if (chosen.subgroupSize < WAVE || STAGES & ~chosen.subgroupSupportedStages || FEATURES & ~chosen.subgroupSupportedOperations)
        die("the shaders need subgroups of %u threads with features %#x in stages %#x; this GPU has subgroups of %u with %#x in %#x", WAVE,
            FEATURES, STAGES, chosen.subgroupSize, chosen.subgroupSupportedOperations, chosen.subgroupSupportedStages);
    timer_tick = tick * 1e-6;
}

static void create_device(void) {
    bool unified = has_extension(gpu, VK_KHR_UNIFIED_IMAGE_LAYOUTS_EXTENSION_NAME);
    VkPhysicalDeviceUnifiedImageLayoutsFeaturesKHR layouts = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_UNIFIED_IMAGE_LAYOUTS_FEATURES_KHR,
                                                              .unifiedImageLayouts = true};
    VkPhysicalDeviceShaderAtomicFloatFeaturesEXT sums = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_ATOMIC_FLOAT_FEATURES_EXT,
                                                         unified ? &layouts : nullptr, .shaderBufferFloat32AtomicAdd = true};
    VkPhysicalDeviceShaderImageAtomicInt64FeaturesEXT wide = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_IMAGE_ATOMIC_INT64_FEATURES_EXT,
                                                              &sums, .shaderImageInt64Atomics = true};
    VkPhysicalDeviceMeshShaderFeaturesEXT mesh = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_FEATURES_EXT, &wide,
                                                  .taskShader = true, .meshShader = true};
    VkPhysicalDeviceRayQueryFeaturesKHR rays = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_QUERY_FEATURES_KHR, &mesh, .rayQuery = true};
    VkPhysicalDeviceAccelerationStructureFeaturesKHR structures = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_FEATURES_KHR, &rays,
                                                                   .accelerationStructure = true};
    VkPhysicalDeviceVulkan12Features v12 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES, &structures, .bufferDeviceAddress = true,
                                            .shaderBufferInt64Atomics = true};
    VkPhysicalDeviceVulkan14Features v14 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_4_FEATURES, &v12, .maintenance5 = true};
    VkPhysicalDeviceVulkan13Features v13 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES, &v14, .synchronization2 = true,
                                            .dynamicRendering = true};
    VkPhysicalDeviceVulkan11Features v11 = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES, &v13, .shaderDrawParameters = true};
    VkPhysicalDeviceFeatures features = {.geometryShader = true, .largePoints = true, .samplerAnisotropy = true,
                                         .vertexPipelineStoresAndAtomics = true, .fragmentStoresAndAtomics = true,
                                         .textureCompressionBC = true, .shaderInt64 = true,
                                         .shaderStorageImageExtendedFormats = true};
    VkDeviceQueueCreateInfo queues = {VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueFamilyIndex = family, .queueCount = 1,
                                      .pQueuePriorities = &(float){1}};
    const char *extensions[] = {VK_KHR_SWAPCHAIN_EXTENSION_NAME, VK_EXT_MESH_SHADER_EXTENSION_NAME,
                                VK_EXT_SHADER_IMAGE_ATOMIC_INT64_EXTENSION_NAME, VK_KHR_ACCELERATION_STRUCTURE_EXTENSION_NAME,
                                VK_KHR_DEFERRED_HOST_OPERATIONS_EXTENSION_NAME, VK_KHR_RAY_QUERY_EXTENSION_NAME,
                                VK_EXT_SHADER_ATOMIC_FLOAT_EXTENSION_NAME,
                                VK_KHR_UNIFIED_IMAGE_LAYOUTS_EXTENSION_NAME};
    VkDeviceCreateInfo info = {VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, &v11, .queueCreateInfoCount = 1, .pQueueCreateInfos = &queues,
                               .enabledExtensionCount = COUNT(extensions) - !unified, .ppEnabledExtensionNames = extensions,
                               .pEnabledFeatures = &features};
    check(vkCreateDevice(gpu, &info, nullptr, &device));
#define X(name) vk##name = (PFN_vk##name)vkGetDeviceProcAddr(device, "vk" #name);
    DEVICE_FUNCTIONS(X)
#undef X
    vkGetDeviceQueue(device, family, 0, &queue);
    vkGetPhysicalDeviceMemoryProperties(gpu, &memory_types);
}

static void create_layout(void) {
    VkDescriptorSetLayoutBinding bindings[BINDINGS];
    for (uint32_t i = 0; i < BINDINGS; i++) bindings[i] = (VkDescriptorSetLayoutBinding){i, KINDS[i], KINDS[i] != 0, VK_SHADER_STAGE_ALL};
    VkDescriptorSetLayoutCreateInfo set = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .bindingCount = BINDINGS,
                                           .pBindings = bindings};
    check(vkCreateDescriptorSetLayout(device, &set, nullptr, &set_layout));
    VkPushConstantRange range = {VK_SHADER_STAGE_ALL, 0, PUSH_BYTES};
    VkPipelineLayoutCreateInfo layout = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO, .setLayoutCount = 1, .pSetLayouts = &set_layout,
                                         .pushConstantRangeCount = 1, .pPushConstantRanges = &range};
    check(vkCreatePipelineLayout(device, &layout, nullptr, &pipeline_layout));
    constexpr uint32_t EACH = FRAMES * BINDINGS;
    VkDescriptorPoolSize sizes[] = {{VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, EACH}, {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, EACH},
                                    {VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, EACH},
                                    {VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, EACH}, {VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, EACH},
                                    {VK_DESCRIPTOR_TYPE_ACCELERATION_STRUCTURE_KHR, EACH}};
    VkDescriptorPoolCreateInfo pool = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, .maxSets = FRAMES, .poolSizeCount = COUNT(sizes),
                                       .pPoolSizes = sizes};
    check(vkCreateDescriptorPool(device, &pool, nullptr, &set_pool));
    VkDescriptorSetAllocateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, .descriptorPool = set_pool,
                                        .descriptorSetCount = FRAMES,
                                        .pSetLayouts = (VkDescriptorSetLayout[]){set_layout, set_layout}};
    check(vkAllocateDescriptorSets(device, &info, sets));
}

static VkSampler create_sampler(VkSamplerAddressMode mode, bool compare, float anisotropy) {
    VkSamplerCreateInfo info = {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO, .magFilter = VK_FILTER_LINEAR, .minFilter = VK_FILTER_LINEAR,
                                .mipmapMode = VK_SAMPLER_MIPMAP_MODE_LINEAR, .addressModeU = mode, .addressModeV = mode,
                                .addressModeW = mode,
                                .anisotropyEnable = anisotropy > 0, .maxAnisotropy = anisotropy, .compareEnable = compare,
                                .compareOp = VK_COMPARE_OP_GREATER_OR_EQUAL, .maxLod = VK_LOD_CLAMP_NONE};
    VkSampler sampler;
    check(vkCreateSampler(device, &info, nullptr, &sampler));
    return sampler;
}

static VkSemaphore create_semaphore(void) {
    VkSemaphore made;
    check(vkCreateSemaphore(device, &(VkSemaphoreCreateInfo){VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO}, nullptr, &made));
    return made;
}

static void choose_surface(bool vsync) {
    VkSurfaceFormatKHR formats[64];
    uint32_t count = COUNT(formats);
    vkGetPhysicalDeviceSurfaceFormatsKHR(gpu, swap.surface, &count, formats);
    // The tonemap pass writes eight-bit sRGB and a capture reads it.
    for (uint32_t i = 0; i < count && swap.format.format != VK_FORMAT_B8G8R8A8_SRGB; i++)
        if (formats[i].format == VK_FORMAT_B8G8R8A8_SRGB || formats[i].format == VK_FORMAT_R8G8B8A8_SRGB) swap.format = formats[i];
    if (!swap.format.format) die("the window offers no eight-bit sRGB format");
    VkPresentModeKHR modes[8];
    count = COUNT(modes);
    vkGetPhysicalDeviceSurfacePresentModesKHR(gpu, swap.surface, &count, modes);
    swap.mode = VK_PRESENT_MODE_FIFO_KHR;
    for (uint32_t i = 0; i < count && !vsync && swap.mode != VK_PRESENT_MODE_IMMEDIATE_KHR; i++)
        if (modes[i] == VK_PRESENT_MODE_IMMEDIATE_KHR || modes[i] == VK_PRESENT_MODE_MAILBOX_KHR) swap.mode = modes[i];
}

/// Waits up to two minutes until so many bytes of video memory are free, or most of a small GPU's.
static void await_room(uint64_t room) {
    if (!room || !has_extension(gpu, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME)) return;
    for (int tries = 0; tries < 240; tries++) {
        VkPhysicalDeviceMemoryBudgetPropertiesEXT budget = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT};
        VkPhysicalDeviceMemoryProperties2 all = {VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2, &budget};
        vkGetPhysicalDeviceMemoryProperties2(gpu, &all);
        uint64_t left = 0;
        for (uint32_t h = 0; h < all.memoryProperties.memoryHeapCount; h++) {
            VkMemoryHeap heap = all.memoryProperties.memoryHeaps[h];
            if (!(heap.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT)) continue;
            if (budget.heapBudget[h] > left) left = budget.heapBudget[h];
            if (budget.heapBudget[h] >= room || budget.heapBudget[h] >= heap.size / 4 * 3) return;
        }
        if (!tries) fprintf(stderr, "waiting for %zu MB of video memory, where %zu are free\n", (size_t)(room >> 20), (size_t)(left >> 20));
        nanosleep(&(struct timespec){.tv_nsec = 500'000'000}, nullptr);
    }
}

void open_device(bool vsync, const void *shaders, size_t shader_bytes, const void *cache, size_t cache_bytes, uint64_t room) {
    VkApplicationInfo app = {VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_4};
    const char *extensions[] = {VK_KHR_SURFACE_EXTENSION_NAME, VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME};
    VkInstanceCreateInfo info = {VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &app,
                                 .enabledExtensionCount = COUNT(extensions),
                                 .ppEnabledExtensionNames = extensions};
    check(vkCreateInstance(&info, nullptr, &instance));
    VkWaylandSurfaceCreateInfoKHR surface = {VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR, .display = window.display,
                                             .surface = window.surface};
    check(vkCreateWaylandSurfaceKHR(instance, &surface, nullptr, &swap.surface));
    select_gpu();
    await_room(room);
    create_device();
    create_layout();
    choose_surface(vsync);
    samplers.clamp = create_sampler(VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE, false, 0);
    samplers.repeat = create_sampler(VK_SAMPLER_ADDRESS_MODE_REPEAT, false, 0);
    samplers.shadow = create_sampler(VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE, true, 0);
    samplers.material = create_sampler(VK_SAMPLER_ADDRESS_MODE_REPEAT, false, 16);
    setup = create_recorder();
    for (struct Slot *s = slots; s < slots + FRAMES; s++) {
        s->recorder = create_recorder();
        s->acquired = create_semaphore();
        VkFenceCreateInfo signalled = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, .flags = VK_FENCE_CREATE_SIGNALED_BIT};
        check(vkCreateFence(device, &signalled, nullptr, &s->fence));
        // In video memory the bytes cross the bus as the host writes them, and not while the frame waits.
        s->staging = create_buffer(STAGING_BYTES, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, HOST | NEAR);
        VkQueryPoolCreateInfo marks = {VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = MARKS};
        check(vkCreateQueryPool(device, &marks, nullptr, &s->marks));
    }
    build_pipelines(shaders, shader_bytes, cache, cache_bytes);
    fit_window();
}

// The swapchain

static void destroy_swap_images(void) {
    for (uint32_t i = 0; i < swap.count; i++) {
        vkDestroyImageView(device, swap.images[i].view, nullptr);
        vkDestroySemaphore(device, swap.images[i].rendered, nullptr);
    }
    swap.count = 0;
}

/// Replaces the swapchain by one of the window's size, unless the surface dictates or limits it.
void fit_window(void) {
    check(vkDeviceWaitIdle(device));
    destroy_swap_images();
    VkSurfaceCapabilitiesKHR caps;
    check(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(gpu, swap.surface, &caps));
    memcpy(swap.fitted, window.size, sizeof swap.fitted);
    extent = caps.currentExtent;
    if (extent.width == UINT32_MAX) {
        VkExtent2D low = caps.minImageExtent, high = caps.maxImageExtent;
        extent.width = window.size[0] < low.width ? low.width : window.size[0] > high.width ? high.width : window.size[0];
        extent.height = window.size[1] < low.height ? low.height : window.size[1] > high.height ? high.height : window.size[1];
    }
    uint32_t count = caps.minImageCount > 3 ? caps.minImageCount : 3;
    if (caps.maxImageCount && count > caps.maxImageCount) count = caps.maxImageCount;
    VkSwapchainKHR old = swap.chain;
    VkSwapchainCreateInfoKHR info = {VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR, .surface = swap.surface, .minImageCount = count,
                                     .imageFormat = swap.format.format, .imageColorSpace = swap.format.colorSpace, .imageExtent = extent,
                                     .imageArrayLayers = 1,
                                     .imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT,
                                     .preTransform = caps.currentTransform,
                                     .compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR, .presentMode = swap.mode, .clipped = true,
                                     .oldSwapchain = old};
    check(vkCreateSwapchainKHR(device, &info, nullptr, &swap.chain));
    vkDestroySwapchainKHR(device, old, nullptr);
    VkImage made[COUNT(swap.images)];
    swap.count = COUNT(made);
    if (vkGetSwapchainImagesKHR(device, swap.chain, &swap.count, made) != VK_SUCCESS) die("the swapchain has too many images");
    for (uint32_t i = 0; i < swap.count; i++) {
        swap.images[i].image = made[i];
        swap.images[i].view = create_view(made[i], swap.format.format, VK_IMAGE_VIEW_TYPE_2D, whole(swap.format.format));
        swap.images[i].rendered = create_semaphore();
    }
}

/// False when the images no longer fit the window.
bool acquire_target(void) {
    if (memcmp(swap.fitted, window.size, sizeof swap.fitted)) return false;
    VkResult result = vkAcquireNextImageKHR(device, swap.chain, UINT64_MAX, slots[slot].acquired, nullptr, &swap.acquired);
    if (result == VK_ERROR_OUT_OF_DATE_KHR) return false;
    check(result);
    images[TARGET] = (Image){.image = swap.images[swap.acquired].image, .view = swap.images[swap.acquired].view,
                             .format = swap.format.format,
                             .size = {extent.width, extent.height, 1}, .mips = 1};
    return true;
}

// Frames

static struct { const char *name; double sum, most, now, slowest; } passes[MARKS]; // Since the last report.
static uint32_t pass_count, timed_frames;
static double slowest;

void mark(const char *pass) {
    struct Slot *s = &slots[slot];
    if (s->mark_count == MARKS) die("a frame has too many passes to time");
    vkCmdWriteTimestamp2(cmd, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, s->marks, s->mark_count);
    s->passes[s->mark_count++] = pass;
}

/// Adds up what the slot's last frame took, then starts timing the one being recorded.
static void start_timer(void) {
    struct Slot *s = &slots[slot];
    uint64_t ticks[MARKS];
    if (s->mark_count > 1 && vkGetQueryPoolResults(device, s->marks, 0, s->mark_count, sizeof ticks, ticks, 8,
                                                   VK_QUERY_RESULT_64_BIT) == VK_SUCCESS) {
        double all = (ticks[s->mark_count - 1] - ticks[0]) * timer_tick;
        frame_ms = all;
        for (uint32_t i = 1; i < s->mark_count; i++) {
            uint32_t p = 0;
            while (p < pass_count && strcmp(passes[p].name, s->passes[i])) p++;
            if (p == pass_count) passes[pass_count++].name = s->passes[i];
            passes[p].now += ticks[i] > ticks[i - 1] ? (ticks[i] - ticks[i - 1]) * timer_tick : 0;
        }
        for (uint32_t p = 0; p < pass_count; p++) {
            passes[p].sum += passes[p].now;
            passes[p].most = fmax(passes[p].most, passes[p].now);
            if (all > slowest) passes[p].slowest = passes[p].now;
            passes[p].now = 0;
        }
        slowest = fmax(slowest, all);
        timed_frames++;
    }
    vkCmdResetQueryPool(cmd, s->marks, 0, MARKS);
    s->mark_count = 0;
    mark("");
}

double gpu_took(void) { return frame_ms; }

/// The mean and the longest milliseconds of each pass, and those in the slowest frame.
size_t gpu_times(char *text, size_t capacity) {
    size_t length = 0;
    double sum = 0;
    for (uint32_t p = 0; p < pass_count && length < capacity; sum += passes[p++].sum)
        length += snprintf(text + length, capacity - length, " %s %.2f/%.2f/%.2f", passes[p].name, passes[p].sum / timed_frames,
                           passes[p].most, passes[p].slowest);
    if (length < capacity) length += snprintf(text + length, capacity - length, " all %.2f/%.2f", sum / timed_frames, slowest);
    memset(passes, 0, sizeof passes);
    pass_count = timed_frames = 0;
    slowest = 0;
    return length < capacity ? length : capacity;
}

void begin_frame(void) {
    struct Slot *s = &slots[slot];
    check(vkResetFences(device, 1, &s->fence));
    record(s->recorder);
    start_timer();
    // The last frame may still be drawing with what this one writes.
    depend(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT);
    VkImageMemoryBarrier2 target = entering(images[TARGET].image, images[TARGET].format, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_GENERAL,
                                            VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT,
                                            VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT);
    barrier(nullptr, &target, 1);
    flush_uploads();
}

/// Submits and presents the frame. With `wait`, the device has finished it on return.
void end_frame(bool wait) {
    struct Slot *s = &slots[slot];
    VkImageMemoryBarrier2 target = entering(images[TARGET].image, images[TARGET].format, VK_IMAGE_LAYOUT_GENERAL,
                                            VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
                                            VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT | COPY, 0);
    barrier(nullptr, &target, 1);
    // The host reads plant counters and captures after the fence.
    depend(COPY, VK_PIPELINE_STAGE_2_HOST_BIT);
    check(vkEndCommandBuffer(cmd));
    VkSemaphore rendered = swap.images[swap.acquired].rendered;
    VkPipelineStageFlags written = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
    VkSubmitInfo submit = {VK_STRUCTURE_TYPE_SUBMIT_INFO, .waitSemaphoreCount = 1, .pWaitSemaphores = &s->acquired,
                           .pWaitDstStageMask = &written,
                           .commandBufferCount = 1, .pCommandBuffers = &cmd, .signalSemaphoreCount = 1, .pSignalSemaphores = &rendered};
    check(vkQueueSubmit(queue, 1, &submit, s->fence));
    VkPresentInfoKHR present = {VK_STRUCTURE_TYPE_PRESENT_INFO_KHR, .waitSemaphoreCount = 1, .pWaitSemaphores = &rendered,
                                .swapchainCount = 1,
                                .pSwapchains = &swap.chain, .pImageIndices = &swap.acquired};
    VkResult result = vkQueuePresentKHR(queue, &present);
    if (result == VK_SUBOPTIMAL_KHR || result == VK_ERROR_OUT_OF_DATE_KHR) swap.fitted[0] = 0;
    else check(result);
    if (wait) check(vkQueueWaitIdle(queue));
    slot = (slot + 1) % FRAMES;
    check(vkWaitForFences(device, 1, &slots[slot].fence, true, UINT64_MAX));
}
