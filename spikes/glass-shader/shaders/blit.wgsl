// Copies a backdrop texture pixel for pixel into the render target, alpha forced to 1.
//
// `textureLoad` makes it exact for any 8-bit source format (BGRA included: the hardware
// swizzles on load). A captured backdrop can carry alpha 0, but it is opaque by definition.

struct View {
    // xy: canvas position of the destination's top-left pixel, zw: destination size (pixels).
    origin_size: vec4f,
};

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var source: texture_2d<f32>;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    // One triangle that covers the whole target; the scissor limits the draw.
    let uv = vec2f(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn frag_main(@builtin(position) coord: vec4f) -> @location(0) vec4f {
    let canvas = vec2i(floor(coord.xy + view.origin_size.xy));
    return vec4f(textureLoad(source, canvas, 0).rgb, 1.0);
}
