// Content quad: a rounded rect, solid or linear-gradient fill, optionally textured.
//
// pixel = image texel (white without an image) * fill * coverage * opacity
//
// Output is premultiplied alpha, to be blended with src-over (One, OneMinusSrcAlpha) in
// gamma space like the glass pass. Colours are packed premultiplied on the CPU, so the
// gradient interpolates premultiplied values. The rounded-box distance is the same formula
// as in glass.wgsl (Inigo Quilez's rounded box signed distance).

struct View {
    // xy: canvas position of the destination's top-left pixel, zw: destination size (pixels).
    origin_size: vec4f,
};

struct Quad {
    // Canvas rect: x, y, width, height (pixels).
    rect: vec4f,
    // x: corner radius (pixels), y: opacity, z: 1 when the image is used, w: unused.
    shape: vec4f,
    // Premultiplied fill colours at the start and at the end of the gradient axis.
    colour_a: vec4f,
    colour_b: vec4f,
    // Gradient axis in item-local pixels: xy start, zw end. Zero length means "colour_a".
    gradient: vec4f,
};

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var<uniform> quad: Quad;
@group(1) @binding(1) var image_sampler: sampler;
@group(1) @binding(2) var image_texture: texture_2d<f32>;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    // One triangle that covers the whole target; the scissor limits the draw.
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
    // A rect without area draws nothing (its bounds are empty on the CPU too). Without this a
    // zero-width rect at a fractional x covers half of a pixel column. `!(a && b)` catches NaN.
    if (!(quad.rect.z > 0.0 && quad.rect.w > 0.0)) {
        return vec4f(0.0);
    }
    let canvas = coord.xy + view.origin_size.xy;
    let local = canvas - quad.rect.xy;
    let half_size = quad.rect.zw * 0.5;
    let radius = clamp(quad.shape.x, 0.0, min(half_size.x, half_size.y));

    let distance = rounded_box_distance(local - half_size, half_size, radius);
    // One pixel wide anti-aliasing, so no pixel outside floor(rect)..ceil(rect) is touched.
    let coverage = saturate(0.5 - distance);
    if (coverage <= 0.0) {
        return vec4f(0.0);
    }

    let axis = quad.gradient.zw - quad.gradient.xy;
    let axis_length_squared = dot(axis, axis);
    var t = 0.0;
    if (axis_length_squared > 0.0) {
        t = saturate(dot(local - quad.gradient.xy, axis) / axis_length_squared);
    }
    let fill = mix(quad.colour_a, quad.colour_b, t);

    var texel = vec4f(1.0);
    if (quad.shape.z > 0.5) {
        texel = textureSampleLevel(image_texture, image_sampler, local / quad.rect.zw, 0.0);
    }
    return texel * fill * (coverage * quad.shape.y);
}
