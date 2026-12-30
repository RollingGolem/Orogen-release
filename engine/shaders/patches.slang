implementing orogen;

// The grid of patches around the camera that grass and gravel are drawn on.
[[vk::push_constant]] ConstantBuffer<PatchGrid> patchGrid;

// Patches align with tile edges, so everything on one can use its resident raster.
Raster patchRaster(int2 cell) {
    Raster r = (Raster)0;
    r.layer = -1;
    if (any(cell < 0) || any(cell >= (1 << (LAYOUT_MAX_LEVEL + TILE_BITS)))) return r;
    return rasterOfCell(cell, 0, LAYOUT_MAX_LEVEL, FOREST_LEVEL);
}

// A point as the pass draws it: on screen, or in the grass shadow map while it casts.
float4 patchPosition(float3 at) {
    return patchGrid.cast != 0 ? float4(grassSunSpace(at), 1) : project(at);
}

// Task groups spiral out from the camera, alternating sides.
int2 spiralTile(uint2 group) {
    return int2((group + 1) >> 1) * (1 - 2 * int2(group & 1));
}

// Each of a task's 16 lanes stores where its mesh groups end. Find the lane that owns
// `group`, and count its batch back from that end.
uint payloadSlot(uint ends[16], uint group, out uint batch) {
    uint lane = WaveGetLaneIndex();
    uint slot = WaveActiveCountBits(lane < 16 && ends[lane & 15] <= group);
    batch = ends[slot] - group - 1;
    return slot;
}
