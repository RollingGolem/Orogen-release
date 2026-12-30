implementing orogen;

[[vk::binding(BIND_QUADS, 0)]] StructuredBuffer<Quad> quads;
[[vk::binding(BIND_GLYPHS, 0)]] Sampler2D<float> glyphs;

struct Panel {
    float4 position : SV_Position;
    float2 at : AT;
    float2 uv : UV;
    nointerpolation uint index : INDEX;
};

[shader("vertex")]
Panel quadVertex(uint vertex : SV_VertexID, uint index : SV_InstanceID) {
    Quad quad = quads[index];
    float2 corner = float2(0x32 >> vertex & 1, 0x2c >> vertex & 1);
    float2 at = lerp(quad.low, quad.high, corner);
    float2 ndc = float2(2, -2) * at / g.screen + float2(-1, 1);
    return { float4(ndc, 0, 1), at, lerp(quad.uvLow, quad.uvHigh, corner), index };
}

[shader("fragment")]
float4 quadFragment(Panel panel) : SV_Target {
    Quad quad = quads[panel.index];
    float cover;
    if (quad.radius < 0) {
        cover = glyphs.SampleLevel(panel.uv, 0);
    } else {
        float2 side = (quad.high - quad.low) / 2;
        float2 corner = abs(panel.at - quad.low - side) - side + quad.radius;
        float edge = length(max(corner, 0)) + min(max(corner.x, corner.y), 0) - quad.radius;
        cover = saturate(0.5 - edge);
        if (quad.stroke > 0) cover *= saturate(edge + quad.stroke + 0.5);
    }
    return float4(quad.colour.rgb, 1) * (quad.colour.a * cover);
}
