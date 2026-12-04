# glass-shader spike

Headless Rust + wgpu 30.0.2 port of the Liquid Glass shader from
[liquid-glass-webgpu](https://github.com/arya3d/liquid-glass-webgpu) (MIT, see `../../THIRD_PARTY_NOTICES.md`),
with three changes: a soft pixel-width rim, directional edge specular, and a Gaussian pre-blur.
Standalone crate (own `[workspace]`), not part of any root workspace.

```
cd E:\project\desktop-but-better\spikes\glass-shader
cargo run                                   # PNGs for pattern, wallpaper and lighting-flat -> out/<backdrop>/
cargo run -- --bench --no-render            # GPU timing table (timestamp queries)
cargo run -- --set rim_width_px=6 --set blur_sigma_px=0     # override any look parameter
cargo run -- --backend dx12 --image C:\path\to.jpg
```

The build output goes to the repo's shared `E:\project\desktop-but-better\target\` (set in `.cargo/config.toml`; the
exe is `target\debug\glass-shader.exe`), not to a `target\` next to this README. `out/` is relative to the working directory,
so run it from this folder.

Per backdrop it writes `reference.png` (faithful port, reference defaults), `final.png` (all 3 changes,
composited), `final-transparent.png` (premultiplied layer, saved un-premultiplied because PNG is straight
alpha), `compare.png` (row 1: reference | final around the glass; row 2: 4x zoom of the top-left edge;
row 3: 4x zoom of the bottom-right edge; reference is always the left column).
`lighting-flat` is an extra backdrop of uniform grey: refraction and blur cannot change anything, so what
remains is lighting only. The run also prints checks (layer vs composite, blur vs exact CPU Gaussian,
pixels changed outside the draw rect) and fails if wgpu reports any validation error.

## Pipeline

1. Blur H: backdrop -> rect + `pad` rows (linear-sampling Gaussian, `R/2 + 1` fetches per pass).
2. Blur V: -> rect-sized blurred texture.
3. Glass: one draw (fullscreen triangle, viewport and scissor = draw rect = glass + `margin_px`), samples the
   blurred texture, outputs premultiplied `(rgb * coverage, coverage)`.
   - `Composite`: src-over blend onto the backdrop image.
   - `Layer`: written as-is into a transparent rect-sized texture (what a DirectComposition swap chain needs).

Only the rect is blurred, not the screen. Skipped (`blur_sigma_px = 0`): the two blur passes, and the glass
samples the sharp backdrop. Pipelines, bind groups, textures and kernel tables are built once; per frame
there is one 144-byte `write_buffer` and the command encoding.

## Change 2: the normal problem was real

Reference `surface_normal` = SDF differences with probe 0.001 -> slope 0.002 -> tilt **0.1153 degrees**,
facing 0.999998 everywhere (canvas 400x160, `cargo run` prints the table). Consequences in the reference:

| quantity | at every point of the shape |
|---|---|
| Fresnel | 0.0400 (= f0, the `(1-facing)^5` term is ~0) |
| Blinn specular | 0.319 to 0.329 (3 % spread over top / bottom / left / right / corners), so `shine` is a constant 0.16 * ring |
| rim `(1 - facing)^3` | 0 |
| colour spread | constant |

New normal: derived from the lens height field `h(t) = lens_height_px * t^0.25`, `t = depth / lens_depth_px`
(the same profile as `lens_bend`), slope `0.25 * lens_height_px / lens_depth_px * t^-0.75` along the analytic SDF
gradient, flat for `t >= 1`. Tilt on the top edge: 82.6 deg at 0.5 px, 77.6 at 1 px, 63.4 at 3 px, 39.0 at 10 px,
16.0 at 40 px, 0 at the centre. Fresnel becomes 0.52 / 0.33 / 0.09 at 0.5 / 1 / 3 px.

Effect on the other terms and the retune (look matched against the reference, numbers from `cargo run`):

- Fresnel gain `fresnel` 0.3 -> 0.1 and `edge_highlight` 2.0 -> 0.2: with real normals the same values lit the
  first pixel at +118 levels on a grey backdrop (reference peak: +66).
- Rim `(1-facing)^3`: no longer 0, so `rim_strength` 0.15 -> 0.03.
- Dispersion: the spread term was ~0.09 * dispersion before, up to 0.8 * dispersion now. Mean red/blue lookup
  separation on the top edge (px): reference 1.297, new with 0.008 -> 1.487, with 0.002 -> **1.301**. So
  `dispersion` 0.008 -> 0.002. (Most of the reference's colour split comes from the 0.98 / 1.02 bend factors, not the spread term.)
- Specular: a Blinn half-vector lobe cannot reach edge normals tilted 60-80 degrees from a light with z > 0 (its
  half-vector stays within ~40 degrees of the view axis), so the lobe is `pow(dot(n, L), spec_power)` with a low, near-grazing key light plus a weaker opposite light.
  Deviation from the reference's Blinn on purpose; documented in `glass.wgsl`.

Added brightness on the flat backdrop, green levels, k = pixels inside the edge (`out/lighting-flat`):

| side | look | k=0 | k=1 | k=2 | k=3 | k=4 | k=5 |
|---|---|---|---|---|---|---|---|
| top / left | reference | 7 | 43 | 66 | 66 | 34 | 1 |
| top / left | final | 95 | 57 | 29 | 8 | 1 | 1 |
| bottom / right | final | 73 | 43 | 22 | 6 | 1 | 1 |

Final: monotonic fade, no step inside or outside, top-left lit more than bottom-right (straight edges 95 vs 73,
corner arcs 93 vs 58 at k=1). The reference ring is not really a 1 px line: it is a flat plateau of height
`32 / canvas_height` and width `canvas_height / 32` px (0.20 and 5 px at 160 px, 0.03 and 34 px at 1080 px), so it
changes with the draw size. The new band is in real pixels.

## Parameters (defaults of `GlassParams`, all lengths in px)

| parameter | default | controls |
|---|---|---|
| `size_px` | 400 x 160 | glass size |
| `corner_radius_px` | 60 | reference radius 0.3 -> 0.15 * aspect * height |
| `margin_px` | 4 | extra pixels rasterised around the glass |
| `lens_depth_px` | 48 | distance from the edge over which the backdrop bends (reference 0.3 * height) |
| `lens_height_px` | 48 | apparent lens thickness; drives only the normal (Fresnel, specular, dispersion) |
| `f0` | 0.04 | Schlick base reflectance |
| `dispersion` | 0.002 | red/blue spread factor (retuned, see above) |
| `fresnel` | 0.1 | overall brightening `lit * (1 + fresnel * F)` |
| `rim_width_px` | 4 | width of the rim gradient (visible fade is about 3 px: 8 levels left at k=3) |
| `rim_falloff` | 1.3 | exponent of `(1 - depth/width)^falloff`; 1 = linear, higher = tighter |
| `rim_intensity` | 0.2 | peak brightness of the band before the Fresnel boost |
| `edge_highlight` | 0.2 | Fresnel boost of the band: `band * rim_intensity * (1 + F * edge_highlight)` |
| `rim_strength` | 0.03 | soft inner glow `(1 - facing)^3`, kept from the reference |
| `spec_strength` | 0.35 | directional specular intensity, limited to the band |
| `spec_power` | 2.5 | lobe width (higher = smaller hot spot) |
| `spec_back` | 0.35 | opposite (bottom-right) light relative to the key light |
| `light_dir` | (-0.7, -0.7, 0.2) | direction to the key light: x right, y down, z toward the viewer (top-left) |
| `blur_sigma_px` | 2 | Gaussian sigma on the backdrop before the glass; 0 skips the blur passes (max 10) |
| `blur_half_res` | false | run the blur at half resolution (see below) |
| `debug_rect` | false | outline the draw rect in magenta (for tools; the CLI never sets it) |

## Blur: full resolution at sigma 2, decided from numbers

RTX 5080, Vulkan, 1920x1080 backdrop, 400x160 glass (draw rect 408x168), 200 frames after 100 warm-up,
timestamp queries per pass, mean in microseconds (debug and `--release` agree within 0.2 us; the table is the debug run):

| configuration | blur H | blur V | glass | all |
|---|---|---|---|---|
| floor: empty pass, clear only | | | 0.3 | 0.3 |
| reference shader | | | 2.4 | 2.4 |
| glass, no blur | | | 2.2 | 2.2 |
| sigma 2, full-res, rect only | 2.6 | 2.3 | 2.2 | 7.2 |
| sigma 2, half-res, rect only | 2.3 | 2.0 | 2.2 | 6.6 |
| sigma 6, full-res, rect only | 4.4 | 3.4 | 2.2 | 10.0 |
| sigma 6, half-res, rect only | 3.2 | 2.9 | 2.2 | 8.4 |
| sigma 2, full-res, LAYER output | 2.7 | 2.4 | 2.1 | 7.2 |
| sigma 2, full-res, WHOLE 1920x1080 | 17.5 | 17.1 | 2.2 | 36.9 |
| sigma 2, half-res, WHOLE 1920x1080 | 6.5 | 5.7 | 2.2 | 14.5 |

- Half-res saves 0.6 us at sigma 2 (0.9 at sigma 6) on the rect, because a 68k-pixel pass is dominated by fixed cost,
  and it changes the result: vs full-res blur, mean 4.2 levels, max 24, PSNR 32 dB at sigma 2 (5.8 / 55 / 29 dB at sigma 1).
  Not worth it, so the default is full-res.
- Half-res pays off only when the blurred area is large (whole screen: 34.6 -> 12.2 us) or sigma is large
  (error at sigma 6: mean 1.9 levels, PSNR 38.8 dB).
- Blurring only the rect instead of the screen is the big win: 36.9 -> 7.2 us.
- The linear-tap blur matches an exact CPU Gaussian to 1.06 levels max (sigma 2).
- The glass pass costs the same as the reference pass (2.2 vs 2.4 us); the layer variant is the same cost as the composite.

Caveats: blur runs in gamma space (8-bit unorm, no sRGB view); intermediate targets are `Rgba8Unorm`.
Absolute times at this size sit near per-pass fixed costs, so treat differences below ~0.2 us as noise.

## Library target

The crate is also a library (`src/lib.rs`: `blur`, `glass`, `gpu`, `params`, `reference`), so
[`../glass-preview`](../glass-preview/README.md) uses the same shaders and parameter packing instead of a copy.
Additions for a live tool, none of which changes the CLI output (the PNGs of `cargo run` are byte-identical to before):

- `BlurPipeline`, `GlassPipeline`, `ReferencePipeline`, `ReferenceLayerPipeline`: shader modules and pipelines built
  once per device; `BlurChain::with_pipeline`, `GlassRenderer::with_pipelines`, `ReferenceRenderer::with_pipeline`
  build the cheap per-size parts (textures, bind groups) on top. The old `::new` constructors still exist.
- `GlassRenderer::needs_rebuild` / `set_params`: a slider that only changes uniforms costs one 144-byte write;
  size, margin, blur sigma and half-res need a rebuild.
- `Gpu::from_parts` (wrap a device that can present to a window), `Gpu::backdrop_texture`.
- `debug_rect` (`GlassParams`, `misc.y` in the uniform): magenta outline of the draw rect. Off in the CLI.
- `shaders/reference_layer.wgsl`: adapter that turns the reference canvas into a premultiplied layer
  (`layer over backdrop == reference output`), so the original look can go through a transparent window too.
- `RefParams::for_glass`: maps a pixel shape onto the reference's normalised units.

## Files

- `shaders/reference.wgsl` faithful port (MIT header)
- `shaders/reference_layer.wgsl` reference canvas -> premultiplied layer (original work)
- `shaders/glass.wgsl` reworked glass pass (MIT-derived header)
- `shaders/blur.wgsl` one-axis linear-tap Gaussian
- `src/lib.rs` library root
- `src/gpu.rs` headless device, error counter, readback, shared pipeline helpers
- `src/params.rs` reference and reworked parameters, uniform packing
- `src/blur.rs` kernel (linear trick) and blur chain
- `src/glass.rs` glass renderer (Composite / Layer)
- `src/reference.rs` reference renderer and its layer adapter
- `src/render.rs` one-shot renders, diffs, layer checks, blur self-test
- `src/diagnose.rs` CPU replica of both shading models (tables above)
- `src/backdrop.rs` procedural pattern, wallpaper loading, flat grey
- `src/imageio.rs` PNG output, crops, compare sheet
- `src/bench.rs` timestamp-query benchmark
- `src/main.rs` CLI
