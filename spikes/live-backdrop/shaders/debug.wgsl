// Debug looks of the glass window (LB0), drawn instead of the real glass shader.
//
// * pass-through (mode 0): the backdrop texel under each window pixel, 1:1, opaque, inside the
//   glass shape. A probe inside the glass reads the backdrop unchanged, so the latency tests
//   can compare it with a probe outside.
// * magenta (mode 1): the same shape, solid (255, 0, 255). If a source ever contains our own
//   glass, magenta shows up in its frames (purity check).
//
// Output is premultiplied; pixels outside the shape are transparent.

struct Debug {
    // xy: position of the window's top-left pixel inside the backdrop texture, zw: window size.
    window: vec4f,
    // x: half width, y: half height, z: corner radius (all px), w: mode (0 pass-through, 1 magenta).
    shape: vec4f,
};

@group(0) @binding(0) var<uniform> d: Debug;
@group(0) @binding(2) var backdrop: texture_2d<f32>;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Signed distance to the rounded box, negative inside.
fn rounded_box(p: vec2f, extent: vec2f, radius: f32) -> f32 {
    let r = clamp(radius, 0.0, min(extent.x, extent.y));
    let q = abs(p) - (extent - vec2f(r));
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn frag_main(@builtin(position) coord: vec4f) -> @location(0) vec4f {
    let pixel = floor(coord.xy);
    let centre = floor(d.window.zw * 0.5);
    let sd = rounded_box(pixel + vec2f(0.5) - centre, d.shape.xy, d.shape.z);
    let coverage = clamp(0.5 - sd, 0.0, 1.0);
    var rgb = textureLoad(backdrop, vec2i(pixel + d.window.xy), 0).rgb;
    if (d.shape.w > 0.5) {
        rgb = vec3f(1.0, 0.0, 1.0);
    }
    return vec4f(rgb * coverage, coverage);
}
