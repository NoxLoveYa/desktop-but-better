# dbb-glass

The glass renderer of desktop-but-better: a Liquid Glass-inspired look (no Apple assets) on wgpu. It holds the glass
parameters (`GlassParams`), the blur chain, the glass pass, the single-glass renderer and the z-ordered scene that puts
glass and sharp content in one frame. It uses no Windows API and no `unsafe`, so it builds anywhere wgpu does; only the
GPU tests and the example need an adapter.

The API is documented in the code: `cargo doc -p dbb-glass --no-deps --open`. This README is the overview a maintainer
reads first: how a frame is made, what the look computes, what each parameter does, how the scene plans, and where each
file is. The tool that renders, checks and benchmarks the library is
[`tools/glass-lab`](../../tools/glass-lab/README.md); the live tuning tool is
[`tools/glass-preview`](../../tools/glass-preview/README.md). The design and the measurements behind the look are in
[`docs/liquid-glass-look.md`](../../docs/liquid-glass-look.md), the scene's design in
[`docs/glass-layers.md`](../../docs/glass-layers.md), the layout of the repository in
[`docs/code-structure.md`](../../docs/code-structure.md).

```text
cargo run -p dbb-glass --example render_png [-- OUT.png]    # one glass and one icon to crates/dbb-glass/out/example.png
cargo test -p dbb-glass                                     # unit tests, doc tests, GPU tests (need an adapter)
cargo doc -p dbb-glass --no-deps --all-features --open
```

`examples/render_png.rs` is the template for a new user: open a device, upload a backdrop, build a `Scene`, insert a
glass and an icon quad, `prepare`, `encode_composite`, read the pixels back. It prints `wgpu errors: 0`.

## Contract

- **Pixels and format.** Coordinates are canvas pixels, y down. Every texture the library makes is `Rgba8Unorm`
  (`FORMAT`, no sRGB view), so blur and blending run on gamma-space values.
- **Premultiplied alpha.** Every pass outputs premultiplied colour and blends src-over. Images given as
  `Alpha::Straight` are premultiplied on upload. PNG is straight alpha, so a layer is un-premultiplied before saving.
- **Z order.** Items draw in ascending `(z, insertion order)`. A glass refracts and blurs everything below it: the
  backdrop and every item with a lower `z`. Content above it is sharp.
- **Event-driven.** Setters mark state dirty. `Scene::prepare` returns `false` when nothing changed, and then no frame
  is recorded: an idle application costs no GPU work. Only a changed Appearance, blur scale, size or margin-driving
  setting rebuilds a blur chain; every other look change is one uniform write.
- **Errors.** `GpuError`, `ParamError`, `SceneError` and `ImageError` are hand-written, `#[non_exhaustive]`, with
  `Display` and `std::error::Error`. No `thiserror`, no umbrella type.
- **Imports.** The crate root re-exports what a consumer needs (`dbb_glass::{Scene, GlassParams, Quad, Shape, ...}`,
  and `wgpu`, so every consumer uses one wgpu version). Every module stays `pub` for the less common items. There is no
  prelude.

## Modules

| module | what it is for |
|---|---|
| `params` | `GlassParams` (every look setting), `Resolved`, `GlassParams::pack` (the uniform), `GlassParams::set` (`name=value`) |
| `scene` | `Scene` and its items (`GlassItem`, `Quad`, `CustomPaint`); `scene::plan` is the pure CPU planner |
| `renderer` | `GlassRenderer`: one glass without a scene (the fast path), `OutputMode` |
| `blur` | the Gaussian pre-blur chain: kernel, decimation, downsample pass |
| `content` | quads, images and the blit: the low-level drawing blocks the scene wraps |
| `gpu` | `Gpu` (device, queue, error counter), texture helpers, the pass building blocks |
| `geom` | `Rect`, `RectF` and the rect algebra (intersect, union, grow, clamp) |
| `shape` | `Shape`: the glass silhouette for hit tests and measurements |
| `scheme` | light/dark scheme of the veil: backdrop luma, hysteresis, cross-fade |
| `timer` | `PassTimer`: GPU time per pass from timestamp queries |
| `reference` | feature `reference`: the port of the original web demo's renderer |

## Pipeline

One glass, one frame:

0. Downsample (decimation 2, 4 or 8 only): every `d x d` block of the backdrop over the rect plus `pad` on every side
   is averaged exactly (`(d / 2)^2` bilinear fetches on pixel corners per output pixel, each the mean of its 2x2
   pixels) into a 1/d texture. A bilinear tap per decimated pixel would cover 2 of every `d` source pixels and skip rows
   and columns (at 4, rows 4j and 4j + 3: a 1-px line kept energy 0 or 1.98 instead of 1, `tests/blur.rs`).
1. Blur H: backdrop (decimation 1) or the downsampled texture -> rect + `pad` rows (linear-sampling Gaussian, a kernel
   of up to 16 fetches per side, in decimated pixels).
2. Blur V: -> rect-sized blurred texture (decimated, then sampled up by the glass pass).
3. Glass: one draw (fullscreen triangle, viewport and scissor = draw rect = glass + resolved margin, 436x196 at the
   defaults), samples the blurred texture, outputs premultiplied `(rgb * coverage, alpha)`.
   - `Composite`: src-over blend onto the backdrop image.
   - `Layer`: written as-is into a transparent rect-sized texture (what a DirectComposition swap chain needs). Outside
     the glass the pixels are the shadow and dark-line film, `(0, 0, 0, a)`.

The downsample pass is timed with blur H (one timestamp slot spans both), so a frame has the same timed passes at every
decimation. Only the rect is blurred, not the screen. Skipped (`blur_scale = 0`): the blur passes, and the glass samples
the sharp backdrop. Pipelines, bind groups, textures and kernel tables are built once; per frame there is one 208-byte
`write_buffer` and the command encoding. Appearance changes the blur kernel (resolved sigma, decimation) and the draw
margin, so those rebuild the renderer (`GlassRenderer::needs_rebuild`, compared on the resolved values); every other
parameter is a uniform write (`GlassRenderer::set_params`).

## The look

What `shaders/glass.wgsl` computes per pixel (the design with the derivations is in `docs/liquid-glass-look.md`):

- **Silhouette and lens.** Rounded-box distance `s` (negative inside), coverage `saturate(0.5 - s)`. The backdrop
  lookup moves inward along the edge normal by `lens_disp_px * (1 - sin(t^0.25 * pi/2))`, `t = depth / lens_depth_px`:
  the same travel all around the perimeter, 0 from 0.24 of the short side inward. With `chroma` and `dispersion` both 0
  the body takes one texture fetch, else three (red and blue travel `1 -+ split`).
- **Veil and scheme.** Saturation, then `body = mix(B, V, veil_amount)` with `V = saturate(base + slope * luma(B))`; base
  and slope are mixed between a dark and a light scheme by `scheme`. `B` is the blurred backdrop, so the veil adapts
  locally: lighter over dark content, nearly neutral over light content.
- **Edge light from above.** `up = max(n . light, 0)^rim_power` (and `down` for the opposite side): a Gaussian hairline
  of `rim_width_px` plus an exponential inner glow of `glow_rel * min(w, h)`. None where the edge faces sideways.
  Added to the body, so it carries the backdrop's hue.
- **Dark edge.** A Gaussian line `dark_offset_px` inside the silhouette multiplies the body by `1 - dark`; on the top
  and bottom the hairline hides it, on the sides it shows.
- **Film and shadow.** Outside the shape: black with alpha `1 - (1 - dark) * (1 - shadow)`. The shadow is the glass's
  own SDF shifted down by `shadow_offset_rel`, fading over `shadow_radius_rel * min(w, h)`, weaker over bright backdrops
  (`shadow_light_cut`, one fetch of the backdrop at the pixel).
- **Appearance.** One 0..1 value: sigma, veil amount and chroma follow it (table below).
- **Opacity.** `opacity` (`shape.w`) multiplies the whole premultiplied output, film included.
- **Spill** (default off): `spill * glow * backdrop(p + n * spill_dist_px)`, one fetch in the glow band.
- **Overlay** (`overlay`, default off): what a static overlay over DWM's own backdrop brush needs (option B of the
  look doc, "Default mode (option B): static overlay"). The pass reads no backdrop and draws no body: inside the
  shape it writes one premultiplied layer, white at alpha `(L - b0 * dark) / (1 - b0)` where that is positive (the
  hairlines and the glow), else black at alpha `dark - L / b0`, with `L` the edge light above and `b0`
  (`Resolved::overlay_body`, 0.457 light and 0.118 dark at appearance 0.5) the body of the scheme at a typical
  backdrop luma; over a DWM body of `b0` that gives the shader's `b0 * (1 - dark) + L` (within the 8-bit rounding of
  the alpha). Outside it writes the same film as above. No lens, chroma, veil, blur or spill, and no shadow light cut
  (it needs the backdrop's luma): set `shadow_opacity` per scheme instead. The scene plans it as an independent glass
  with no blur chain, no snapshot and an empty footprint, so it is one pass, never dependent, and nothing drawn below
  makes it so. `--set overlay=true` in the CLI.

The reference's Fresnel factor and colour spread stay as options (`fresnel`, `dispersion`, both 0 by default). They
use a normal derived from the lens height field `h(t) = lens_height_px * t^0.25`; the reference's own normal is
tilted 0.115 degrees everywhere, so its Fresnel, Blinn specular and `(1 - facing)^3` rim are constants (glass-lab's
`checks/diagnose.rs` prints them).

## Parameters (`GlassParams`, `src/params/`)

Lengths are px, except `_rel` fields (fraction of the shorter side). Defaults are from `params/mod.rs`. The library
clamps what the shader cannot take (`opacity`, `appearance`, `scheme`, the veil amount and `edge_dark` to 0..1,
`lens_disp_rel` to 0..1 so the lookup stays inside the blurred region, `dispersion` to 0..0.05, `rim_power` to at least
0.001, the corner radius to half the shorter side); a NaN `size_px` is an empty glass, a NaN `appearance` the default.
The ranges below are those of the preview's sliders (`tools/glass-preview`, settings), which match the doc's table
except where noted.

| field | default | range | controls |
|---|---|---|---|
| `size_px` | 400 x 160 | | glass size (the preview: 40..1200 x 24..800) |
| `corner_radius_px` | 60 | 0..400 | 0.34 of the height matches the macOS dock; keep it at or above the lens band |
| `margin_px` | 4 | 0..16 in the preview (the doc says 0..64) | minimum extra pixels rasterised; the resolved margin is larger (18) |
| `opacity` | 1 | 0..1 | multiplies the whole output (`shape.w`; not in the doc's table, it came from `glass-layers.md`) |
| `appearance` | 0.5 | 0..1 | 0 ultra-clear, 0.5 default, 1 fully tinted: drives sigma, veil amount, chroma |
| `scheme` | 1 | 0..1 | veil colour: 0 dark, 1 light |
| `blur_scale` | 1 | 0..3 | multiplies the resolved sigma; 0 skips the blur passes |
| `blur_decimation` | 0 | 0, 1, 2, 4, 8 | blur resolution divisor; 0 = automatic from the sigma |
| `veil_scale` | 1 | 0..3 | multiplies the veil amount |
| `saturation` | 1 | 0..2 | 1 = unchanged |
| `lens_depth_rel` | 0.24 | 0.05..0.5 | width of the bending band (38.4 px at h = 160) |
| `lens_disp_rel` | 0.35 | 0..0.8 | how far the lookup moves inward at the edge (56 px) |
| `lens_height_px` | 48 | 1..200 | apparent thickness; only drives the normal (Fresnel, colour spread) |
| `f0` | 0.04 | 0..0.2 | Schlick base reflectance |
| `fresnel` | 0 | 0..1.5 | `body * (1 + fresnel * F)` |
| `dispersion` | 0 | 0..0.05 | red/blue spread from the lens normal |
| `chroma_max` | 0.015 | 0..0.05 | red/blue travel split at ultra-clear; fades to 0 at appearance 0.5 |
| `rim_width_px` | 1.6 | 0.5..6 | Gaussian width of the hairline |
| `rim_peak` | 0.59 | 0..1.5 | hairline brightness where the edge faces the light |
| `rim_back` | 0.95 | 0..1.5 | edge facing away from the light, relative to the top |
| `rim_power` | 2 | 0.5..8 | exponent of the angle falloff; 2 reproduces the HIG disc measurement |
| `glow_rel` | 0.035 | 0..0.2 | inner glow width (5.6 px) |
| `glow_top` | 0.04 | 0..0.3 | glow gain facing the light |
| `glow_bottom` | 0.07 | 0..0.3 | glow gain facing away |
| `spill` | 0 | 0..0.5 | colour spill from just outside the edge |
| `spill_dist_px` | 6 | 0..16 | spill distance |
| `light_dir` | (0, -1, 0.2) | | direction to the light, x right, y down; only xy is used (straight up) |
| `edge_dark` | 0.5 | 0..1 | strength of the dark line |
| `dark_width_px` | 1 | 0.3..4 | width of the dark line |
| `dark_offset_px` | 0.5 | -1..2 | centre of the dark line, px inside the silhouette |
| `shadow_opacity` | 0.05 | 0..0.4 | drop shadow strength |
| `shadow_radius_rel` | 0.09 | 0..0.3 | shadow fade length (14.4 px); grows the margin |
| `shadow_offset_rel` | 0.02 | -0.1..0.1 | shadow offset, positive = down (3.2 px) |
| `shadow_light_cut` | 0.7 | 0..1 | less shadow over bright backdrops |
| `overlay` | false | | overlay-only output for option B (see "The look"); the blur settings and spill are then ignored |
| `debug_rect` | false | | outline the draw rect in magenta (for tools; never set by a product build) |

Removed with the retune (`GlassParams::set` answers `ParamError::Unknown`): `rim_falloff`, `rim_intensity`,
`edge_highlight`, `rim_strength`, `spec_strength`, `spec_power`, `spec_back`, `blur_sigma_px`, `lens_depth_px`,
`blur_half_res`.

`GlassParams::resolve()` turns Appearance and the `_rel` fields into pixels once per change (`Resolved`). At 400x160:

| appearance | 0 (ultra-clear) | 0.25 | 0.5 (default) | 0.75 | 1 (fully tinted) |
|---|---|---|---|---|---|
| sigma | 1.5 px | 2.1 | 3.0 | 11.0 | 40 |
| decimation | 1 | 1 | 1 | 2 | 8 |
| veil amount | 0.22 | 0.235 | 0.25 | 0.26 | 0.27 |
| chroma | 0.015 | 0.0075 | 0 | 0 | 0 |
| blur reach beyond the draw rect | 7 px | 9 | 11 | 37 | 133 |

Sigma is `sigma_rel(a) * min(w, h) * blur_scale` with geometric steps through 1.5 / 3 / 40 px (the sigma was 6 px at
the default until the 2026-12-04 check C retune, see the doc, section 4). Decimation is automatic: 1 below sigma 4, 2
below 12, 4 below 36, else 8 (per-pass sigma 3 to 10 above 1). One chain blurs at most 80 px (10 per pass at
decimation 8, `Resolved::chain_sigma_px`): a glass with a shorter side above 320 px at appearance 1, or any size with
`blur_scale` above 1, resolves to more and gets 80. The reach is the pad (kernel radius times decimation: 128 at sigma
40), the rows and columns the chain's region is rounded up by to a multiple of the decimation (436x196 is 4 modulo 8,
so 4), and 1 px of safety (`Resolved::blur_reach_px`); the layer planner's footprint is the draw rect grown by it plus
1. The default margin is
`max(margin_px, 2, ceil(shadow radius + |offset|), ceil(spill distance) + 1, ceil(2.5 * dark_width_px - dark_offset_px)`
when the dark line is on) = 18 px, so the draw rect is 436x196.

Uniform buffer, 13 vec4 = 208 bytes (`GLASS_UNIFORM_BYTES`, `struct Glass` in the shader, `GlassParams::pack`):

| vec4 | x | y | z | w |
|---|---|---|---|---|
| 0 `target_rect` | render-target origin x | y | draw rect w | h |
| 1 `backdrop` | draw rect x on the backdrop | y | backdrop w | h |
| 2 `blur_region` | blurred region x | y | w | h |
| 3 `shape` | half w | half h | corner radius | opacity |
| 4 `lens` | lens band px | lens height px | lens travel px | dispersion |
| 5 `rim` | hairline width px | hairline peak | bottom relative to top | power |
| 6 `glow` | glow width px | gain facing light | gain facing away | chroma |
| 7 `edge` | dark strength | dark width px | dark inset px | spill |
| 8 `veil` | veil base r | g | b | veil amount |
| 9 `tone` | veil slope | saturation | f0 | fresnel |
| 10 `shadow` | opacity | radius px | offset px | light cut |
| 11 `misc` | spill distance px | debug rect | overlay flag | overlay body `b0` |
| 12 `light` | key x | key y | unused | unused |

## The scene

`Scene` (`src/scene/`) draws any number of glass and content items in one frame. The rules, in the order a maintainer
needs them:

- **Items.** `ItemKind::Glass` (a `GlassItem`: an integer centre and a `GlassParams`), `ItemKind::Quad` (a rounded rect
  with a solid or gradient fill and an optional shared image) and `ItemKind::Custom` (a `CustomPaint` hook for text
  or egui). Each has an integer `z`; ties draw in insertion order.
- **Dependent glass.** A glass is dependent when an item drawn before it has bounds that overlap its footprint (the draw
  rect grown by the blur reach plus 1 px; 2 px when the glass does not blur). An independent glass reads the backdrop
  and its blur runs first. A dependent glass reads the composite so far (`Source::Composite`), or a copy of it over its
  footprint when it does not blur (`Source::Snapshot`).
- **Outputs.** `SceneOutput::Composite { target }` draws onto a canvas-sized copy of the backdrop. `SceneOutput::Layer`
  draws a transparent premultiplied layer at a canvas position (the swap chain of a DirectComposition window). A layer
  over the backdrop equals the Composite result up to 8-bit rounding, because src-over is associative. In Layer mode
  a dependent glass cannot read the desktop, so the scene keeps a canvas-sized work texture `W` for the region the
  dependent glass items read, drawn first in `work` passes; the final `target` pass clears and draws every item.
- **Passes.** `Scene::passes()` names the timed passes of the current plan (`blur H #0`, `blur V #0`, `work`,
  `target`); a glass with nothing below it costs the three passes of `GlassRenderer`, a dependent one about 6 µs more
  (see the cost tables in the glass-lab README).
- **Frame loop.** Setters (`insert`, `set_glass`, `set_quad`, `set_z`, `set_visible`, `replace_image`, `invalidate`,
  `backdrop_changed`, ...) only mark state dirty. `prepare` re-plans and allocates only what changed and returns `false`
  when there is nothing to draw. `encode_composite` and `encode_layer` record the planned passes and allocate nothing.
  `stats()` says what the last `prepare` did.
- **Content.** A quad's pixel is `image texel (white without an image) * fill * coverage * opacity`. An item with opacity
  0, or a rect without area, draws nothing and causes no dependency. Images are shared by `ImageId`; replace the
  pixels (never per frame) to re-rasterise a label or an icon.

The planner, `scene::plan::plan`, is pure CPU with its own unit tests (`src/scene/plan/tests/`).

## Using the library from a live tool

A tool that moves sliders or follows a window uses the same pieces without a rebuild per change:

- `BlurPipeline`, `GlassPipeline`, `LayerPipelines`, `ReferencePipeline`, `ReferenceLayerPipeline`: shader modules and
  pipelines built once per device. `BlurChain::with_pipeline`, `GlassRenderer::with_pipelines` and
  `ReferenceRenderer::with_pipeline` build the cheap per-size parts (textures, bind groups) on top.
- `GlassRenderer::needs_rebuild` / `set_params`: a slider that only changes uniforms costs one 208-byte write; size,
  and the resolved margin, blur sigma and decimation (so Appearance, `blur_scale`, the shadow and spill settings) need
  a rebuild.
- `Gpu::from_parts` wraps a device made elsewhere (one that can present to a window); `Gpu::backdrop_texture` makes a
  texture a capture thread fills with `write_texture` (any 8-bit format, BGRA included).
- `GlassParams::debug_rect` (`misc.y` in the uniform): magenta outline of the draw rect, for tools.
- `shaders/reference_layer.wgsl`: adapter that turns the reference canvas into a premultiplied layer
  (`layer over backdrop == reference output`), so the original look can go through a transparent window too.
  `RefParams::for_glass` maps a pixel shape onto the reference's normalised units.
- `Shape`, `SchemeState` and `PassTimer` are the pure pieces the preview and the bars share: the silhouette for hit
  tests, the automatic light/dark scheme, and per-pass GPU time.

## Features

`reference` (off by default; glass-lab and glass-preview turn it on): `reference/`, `reference.wgsl`,
`reference_layer.wgsl` and `RefParams`. The bars never draw the original look. The feature is not a licensing switch:
`glass.wgsl`, which every build uses, is MIT-derived too (see `../../THIRD_PARTY_NOTICES.md`).

## Tests

`cargo test -p dbb-glass` runs the CPU unit tests (parameters, blur kernel, planner, geometry, scheme), the doc
tests, and the GPU tests in `tests/`, which need an adapter. `tests/blur.rs`: equal weight for every row and column at
every decimation, reads exactly `blur::source_reads`, reach covers it. `tests/content/` and `tests/scene/` are one test
binary each; the scene tests cover Layer against Composite, one glass against `GlassRenderer`, planning, idle frames,
images and custom items.

## Files

- `Cargo.toml` features: `reference` (off by default); dev-dependency `image` (the example)
- `examples/render_png.rs` one glass and one icon to a PNG, headless
- `shaders/glass.wgsl` reworked glass pass, macOS 27 look (MIT-derived header)
- `shaders/blur.wgsl` one-axis linear-tap Gaussian, and the `d x d` block average of the downsample pass
- `shaders/content.wgsl` rounded-rect quad (solid or gradient fill, optional image) of the scene
- `shaders/blit.wgsl` backdrop copy into the Layer work texture
- `shaders/reference.wgsl` faithful port of the web demo's shader (MIT header; feature `reference`)
- `shaders/reference_layer.wgsl` reference canvas -> premultiplied layer (original work; feature `reference`)
- `src/lib.rs` crate docs, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, modules, root re-exports
- `src/geom.rs` `Rect`, `RectF` and their helpers (intersect, union, grow, clamp)
- `src/gpu.rs` `Gpu`, `GpuError`, `FORMAT`, headless device, error counter, readback, shared pipeline helpers
- `src/timer.rs` `PassTimer`: per-pass GPU time from timestamp queries, read back one frame late
- `src/shape.rs` `Shape`: the rounded-box silhouette (hit test, luma mask)
- `src/scheme.rs` `SchemeMode`, `SchemeState`, `mean_luma`, `decide`, `glyph_level`
- `src/params/mod.rs` `GlassParams`, defaults, `draw_rect`, `with_blur`, uniform size constants
- `src/params/resolve.rs` `Resolved`, `GlassParams::resolve` and its curves
- `src/params/pack.rs` `GlassParams::pack`: the 13-vec4 uniform layout of `glass.wgsl`
- `src/params/names.rs` `GlassParams::set` (the CLI's `--set`) and `ParamError`
- `src/params/tests.rs` unit tests of the parameters
- `src/blur/mod.rs` kernel (linear trick), decimation constants, `BlurPipeline`
- `src/blur/plan.rs` the pure chain plan: pass geometry, uniform packing, `plan_chain`, `span_writes`
- `src/blur/chain.rs` `BlurChain`: the textures and bind groups of one chain, and its passes
- `src/renderer.rs` `GlassPipeline`, `GlassRenderer`, `OutputMode`: one glass (Composite / Layer), no scene
- `src/content/mod.rs` module docs and re-exports
- `src/content/quad.rs` `Fill`, `QuadParams` (uniform packing), `View`, `quad_bounds`
- `src/content/image.rs` `Alpha`, `ImageError`, `ContentImage`, premultiplying
- `src/content/binding.rs` `ViewBinding`, `QuadBinding`
- `src/content/pipeline.rs` `ContentPipeline`, `BlitPipeline`, `BlitBinding`
- `src/scene/mod.rs` the z-ordered `Scene`: construction, output and backdrop, item and image setters, stats, passes
- `src/scene/types.rs` `LayerPipelines`, `SceneOutput`, `GlassItem`, `Quad`, `ImageId`, `ItemKind`, `SceneError`, `PrepareStats`
- `src/scene/custom.rs` `CustomPaint`, `PaintView`
- `src/scene/item.rs` private per-item state and pure helpers
- `src/scene/prepare.rs` `Scene::prepare` and everything it allocates or writes
- `src/scene/glass.rs` the glass items' side of `prepare`: `build_glass`, `create_glass`, bindings and uniform writes
- `src/scene/encode.rs` `encode_composite`, `encode_layer` and the draw helpers
- `src/scene/plan/mod.rs` pure-CPU planner: `ItemId`, footprints, dependencies, passes
- `src/scene/plan/tests/` unit tests of the planner (`mod.rs` and `footprint.rs`)
- `src/reference/mod.rs` `ReferencePipeline`, `ReferenceRenderer` (MIT-derived; feature `reference`)
- `src/reference/layer.rs` `ReferenceLayerPipeline`, `ReferenceLayer`: the canvas as a premultiplied layer
- `src/reference/params.rs` `RefParams` and its uniform packing (MIT-derived)
- `tests/blur.rs`, `tests/blur_region.rs` GPU tests of the blur chain
- `tests/content/` GPU tests of the quads and the blit (one test binary: `main.rs`, `support.rs`, `quads.rs`, `blit.rs`)
- `tests/scene/` GPU tests of the scene (one test binary: `main.rs`, `support/` (`mod.rs`, `layout.rs`, `pixels.rs`) and
  one file per topic; `overlay.rs` is the overlay glass: one pass, no backdrop read, film equal to the glass's)
- A unit test of `foo.rs` is in `foo/tests.rs` (`mod.rs`, `lib.rs`: `tests.rs` beside it); a file has 500 lines at most.
