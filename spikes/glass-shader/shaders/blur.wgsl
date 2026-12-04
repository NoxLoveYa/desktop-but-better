// Separable Gaussian blur, one axis per draw, using the linear-sampling trick:
// two neighbouring Gaussian taps are fetched with ONE bilinear sample placed between
// them, so a kernel of radius R costs R/2 + 1 fetches per side instead of R + 1.
//
// The tap table (offset in full-resolution pixels, combined weight) is computed on the
// CPU when sigma changes and lives in the uniform buffer; nothing is evaluated per pixel.
//
// The pass is rasterised over `out_size` pixels only. `src_origin` / `src_extent` map the
// output uv rectangle [0,1]^2 onto a sub-rectangle of the source texture, so the same
// shader serves: backdrop -> horizontal target (region + vertical padding, optionally
// decimated 2x) and horizontal target -> vertical target.

const MAX_TAPS = 16u;

struct Blur {
    src_origin: vec2f,
    src_extent: vec2f,
    // Source uv covered by one full-resolution pixel along the blur axis.
    axis_uv_per_px: vec2f,
    out_size: vec2f,
    tap_count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
    // taps[0] = (0, centre weight); taps[1..=tap_count] = (offset px, weight), used at +/- offset.
    taps: array<vec4f, 17>,
};

@group(0) @binding(0) var<uniform> blur: Blur;
@group(0) @binding(1) var blur_sampler: sampler;
@group(0) @binding(2) var source_texture: texture_2d<f32>;

@vertex
fn vert_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4f {
    // One triangle that covers the whole viewport.
    let uv = vec2f(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn frag_main(@builtin(position) coord: vec4f) -> @location(0) vec4f {
    let uv = blur.src_origin + (coord.xy / blur.out_size) * blur.src_extent;
    var sum = textureSampleLevel(source_texture, blur_sampler, uv, 0.0) * blur.taps[0].y;
    for (var i = 1u; i <= blur.tap_count; i = i + 1u) {
        let tap = blur.taps[i];
        let step = blur.axis_uv_per_px * tap.x;
        sum += (textureSampleLevel(source_texture, blur_sampler, uv + step, 0.0)
              + textureSampleLevel(source_texture, blur_sampler, uv - step, 0.0)) * tap.y;
    }
    return sum;
}
