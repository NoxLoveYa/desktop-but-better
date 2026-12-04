// Adapter that turns the reference shader's output into a premultiplied-alpha layer.
//
// The reference shader (reference.wgsl, untouched) returns `mix(page_behind, glass, opacity)`:
// an opaque canvas, with the page copied through outside the glass shape. A transparent
// DirectComposition window needs the same picture as a layer, i.e. (glass * opacity,
// opacity) premultiplied, so that `layer over backdrop == reference output`.
//
// Given the reference canvas R and the backdrop pixel under it `page`:
//     R = page * (1 - opacity) + glass * opacity
//     layer.rgb = R - page * (1 - opacity)   (= glass * opacity), layer.a = opacity
// `opacity` is the reference's own mask, recomputed here with the same formula
// (`coverage` with MASK_SHARPNESS, then smoothstep). Limits: 8-bit round trip (+-1 level),
// and `glass` above 1.0 is clipped by the unorm canvas, so rgb is clamped to alpha.
// This file is original work of this repo; the maths it repeats come from the reference
// (MIT, see THIRD_PARTY_NOTICES.md).

struct Adapt {
    // xy: canvas origin on the render target (pixels), zw: canvas size (pixels).
    target_rect: vec4f,
    // xy: canvas origin on the backdrop texture (pixels), z: draw the debug outline when > 0.5.
    backdrop: vec4f,
    // Reference shape units: x width, y height, z radius, w sharp.
    shape: vec4f,
};

@group(0) @binding(0) var<uniform> adapt: Adapt;
@group(0) @binding(1) var canvas_texture: texture_2d<f32>;
@group(0) @binding(2) var backdrop_texture: texture_2d<f32>;

const MASK_SHARPNESS = 32.0;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn rounded_box_distance(point: vec2f, half_size: vec2f, corner_radius: f32) -> f32 {
    let from_corner = abs(point) - half_size + corner_radius;
    let outside = length(max(from_corner, vec2f(0.0)));
    let inside = min(max(from_corner.x, from_corner.y), 0.0);
    return outside + inside - corner_radius;
}

@fragment
fn frag_main(@builtin(position) coord: vec4f) -> @location(0) vec4f {
    let pixel = coord.xy - adapt.target_rect.xy;
    let size = adapt.target_rect.zw;

    if (adapt.backdrop.z > 0.5) {
        let edge = min(pixel, size - pixel);
        if (min(edge.x, edge.y) < 1.0) {
            return vec4f(1.0, 0.0, 1.0, 1.0);
        }
    }

    let aspect = size.x / size.y;
    var position = pixel / size - 0.5;
    position.x *= aspect;
    let half_size = vec2f(adapt.shape.x, adapt.shape.y) / 2.0 * aspect;
    let corner_radius = adapt.shape.z / 2.0 * aspect;
    let edge_distance = rounded_box_distance(position, half_size, corner_radius);
    let coverage = saturate(-edge_distance / adapt.shape.w * MASK_SHARPNESS);
    if (coverage <= 0.0) {
        return vec4f(0.0);
    }
    let opacity = smoothstep(0.0, 1.0, coverage);

    let texel = vec2i(floor(pixel));
    let ref_rgb = textureLoad(canvas_texture, texel, 0).rgb;
    let page = textureLoad(backdrop_texture, texel + vec2i(adapt.backdrop.xy), 0).rgb;
    let colour = clamp(ref_rgb - page * (1.0 - opacity), vec3f(0.0), vec3f(opacity));
    return vec4f(colour, opacity);
}
