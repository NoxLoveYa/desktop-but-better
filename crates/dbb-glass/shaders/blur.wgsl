// Separable Gaussian blur, one axis per draw, plus the block-average pass that decimates. Two
// modes, chosen by `blur.block`:
//
// block == 0: the linear-sampling trick. Two neighbouring Gaussian taps are fetched with ONE
// bilinear sample placed between them, so a kernel of radius R costs R/2 + 1 fetches per side
// instead of R + 1. The tap table (offset in source pixels, combined weight) is computed on the
// CPU when sigma changes and lives in the uniform buffer; nothing is evaluated per pixel. The
// source is read at its own resolution: the backdrop at decimation 1, a decimated texture
// otherwise.
//
// block == d >= 2: the decimating first pass of a chain at decimation d. A bilinear fetch
// covers only 2 source pixels, so one fetch per decimated pixel (or per pair of them) would
// skip source rows and columns of the full-resolution backdrop. Instead every d x d block of
// source pixels is averaged exactly with (d / 2)^2 fetches, each placed on a pixel corner so
// it is the mean of its 2x2 pixels. Every source pixel then reaches the output with the same
// weight, and the Gaussian passes that follow read the decimated texture exactly.
//
// The pass is rasterised over `out_size` pixels only. In linear mode `src_origin` /
// `src_extent` map the output uv rectangle [0,1]^2 onto a sub-rectangle of the source
// texture, so the same shader serves: backdrop -> horizontal target (region + vertical
// padding), and the later passes between the chain's own textures. In block mode `origin_px`
// is the source pixel under the output's top-left corner and one output pixel is `block`
// source pixels wide.

const MAX_TAPS = 16u;

struct Blur {
    src_origin: vec2f,
    src_extent: vec2f,
    // Source uv covered by one source pixel along the blur axis.
    axis_uv_per_px: vec2f,
    out_size: vec2f,
    // Block mode: source pixel under the output's top-left corner, and the uv of one source
    // pixel on each axis.
    origin_px: vec2f,
    texel_uv: vec2f,
    tap_count: u32,
    // 0: linear mode, d >= 2: block-average mode at decimation d.
    block: u32,
    // Centre of the last output pixel. A pass drawn one texel past its size (a chain with a
    // reserve) clamps its fragment position to it, so that texel repeats the edge.
    coord_max: vec2f,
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

// Mean of the `block x block` source pixels under this output pixel.
fn block_average(coord: vec2f) -> vec4f {
    let block = f32(blur.block);
    let half_block = 0.5 * block;
    // Centre of this output pixel's block, a pixel corner (the block size is even).
    let centre = blur.origin_px + coord * block;
    let fetches = blur.block / 2u;
    var sum = vec4f(0.0);
    for (var row = 0u; row < fetches; row = row + 1u) {
        let y = centre.y + f32(2u * row + 1u) - half_block;
        for (var col = 0u; col < fetches; col = col + 1u) {
            let x = centre.x + f32(2u * col + 1u) - half_block;
            sum += textureSampleLevel(source_texture, blur_sampler, vec2f(x, y) * blur.texel_uv, 0.0);
        }
    }
    return sum / f32(fetches * fetches);
}

@fragment
fn frag_main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let coord = min(position.xy, blur.coord_max);
    if (blur.block > 1u) {
        return block_average(coord);
    }
    let uv = blur.src_origin + (coord / blur.out_size) * blur.src_extent;
    var sum = textureSampleLevel(source_texture, blur_sampler, uv, 0.0) * blur.taps[0].y;
    for (var i = 1u; i <= blur.tap_count; i = i + 1u) {
        let tap = blur.taps[i];
        let step = blur.axis_uv_per_px * tap.x;
        sum += (textureSampleLevel(source_texture, blur_sampler, uv + step, 0.0)
              + textureSampleLevel(source_texture, blur_sampler, uv - step, 0.0)) * tap.y;
    }
    return sum;
}
