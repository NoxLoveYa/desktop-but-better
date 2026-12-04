# glass-lab (was the glass-shader spike)

Headless Rust + wgpu 30.0.2 port of the Liquid Glass shader from
[liquid-glass-webgpu](https://github.com/arya3d/liquid-glass-webgpu) (MIT, see `../../THIRD_PARTY_NOTICES.md`),
reworked into a pixel-space glass pass with the macOS 27 look: edge light from above, a darkened edge, a luminosity
veil, one Appearance slider that drives the blur, a lens that bends the same amount all around, and a faint shadow.
Workspace member `tools/glass-lab` (binary `glass-lab`); the renderer it drives is the library `crates/dbb-glass`.

History: the first version of this spike (soft rim, diagonal specular, a fixed sigma 2 blur) was retuned on
2026-12-04 to values measured on public macOS 27 screenshots. The measurements, the model, the owner's decisions and
the build plan are in [`docs/liquid-glass-look.md`](../../docs/liquid-glass-look.md); this README describes what the
code does now and the numbers of a fresh run.

```
cd E:\project\desktop-but-better\tools\glass-lab       # or run `cargo run -p glass-lab -- ...` from the repo root; `out/` follows the working directory
cargo run                                   # PNGs for 7 backdrops -> out/<backdrop>/, then checks A, B and D
cargo run -- --appearance-sweep             # check C: pattern, wallpaper and night at appearance 0 / 0.5 / 1
cargo run -- --bench --no-render            # GPU timing table (timestamp queries), no PNGs
cargo run -- --layers                       # z-ordered layer demo scenes -> out/layers/, with checks
cargo run -- --bench --no-render --layers   # the timing table, then the layer rows L1-L5
cargo run -- --set appearance=0 --set scheme=0     # override any look parameter (names: the table below)
cargo run -- --image C:\path\to.jpg
cargo run -- --backend vulkan               # Vulkan instead of the default DX12
cargo test                                  # unit tests
```

The default backend is DX12 (the libraries are DX12-only); `--backend vulkan` is still available. Both give the same
PNGs except for differences of at most 1 level on a few pixels of 38 of the 52 files (WP0 measurement), so a baseline
hash set belongs to one backend.

The build output goes to the repo's shared `E:\project\desktop-but-better\target\` (set in `.cargo/config.toml`; the
exe is `target\debug\glass-lab.exe`), not to a `target\` next to this README. `out/` is relative to the working directory,
so run it from this folder. Every mode exits 1 on any FAIL row and on any wgpu validation error. `--quiet-diagnose`
skips the two CPU shading tables of a plain run (`src/diagnose.rs`).

Per backdrop a plain run writes `reference.png` (faithful port, reference defaults), `final.png` (the reworked look,
composited), `final-transparent.png` (premultiplied layer, saved un-premultiplied because PNG is straight alpha) and
`compare.png` (row 1: reference | final around the glass; row 2: 4x zoom of the top-left edge; row 3: 4x zoom of the
bottom-right edge; reference is always the left column). `--appearance-sweep` writes `appearance-{0,50,100}.png` and
`appearance-backdrop.png` (crops around the glass) into the same folders.

Backdrops: `pattern` (procedural), `wallpaper` (the Windows stock wallpaper, or `--image`), `lighting-flat` (uniform
grey: refraction and blur cannot change anything, so what remains is the edge model), and four procedural ones for
check B that get PNGs and the layer checks but not the blur self-test: `flat-dark`, `flat-light`, `night` (dark
wallpaper with stars and streaks) and `daylight` (sky, sand, horizon). `night` is also in the appearance sweep.

## Pipeline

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
parameter is a uniform write.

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

The reference's Fresnel factor and colour spread stay as options (`fresnel`, `dispersion`, both 0 by default). They
use a normal derived from the lens height field `h(t) = lens_height_px * t^0.25`; the reference's own normal is
tilted 0.115 degrees everywhere, so its Fresnel, Blinn specular and `(1 - facing)^3` rim are constants (the tables of
`src/diagnose.rs` print it).

## Parameters (`GlassParams`, `src/params.rs`)

Lengths are px, except `_rel` fields (fraction of the shorter side). Defaults are from `params.rs`. `params.rs` clamps
what the shader cannot take (`opacity`, `appearance`, `scheme`, the veil amount and `edge_dark` to 0..1, `lens_disp_rel`
to 0..1 so the lookup stays inside the blurred region, `dispersion` to 0..0.05, `rim_power` to at least 0.001, the
corner radius to half the shorter side); a NaN `size_px` is an empty glass, a NaN `appearance` the default. The ranges
below are those of the preview's sliders (`glass-preview/src/settings.rs`), which match the doc's table except where
noted.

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
| `debug_rect` | false | | outline the draw rect in magenta (for tools; the CLI never sets it) |

Removed with the retune (`--set` answers "unknown parameter"): `rim_falloff`, `rim_intensity`, `edge_highlight`,
`rim_strength`, `spec_strength`, `spec_power`, `spec_back`, `blur_sigma_px`, `lens_depth_px`, `blur_half_res`.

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
| 11 `misc` | spill distance px | debug rect | unused | unused |
| 12 `light` | key x | key y | unused | unused |

## Checks and self-tests

A plain run prints checks A, B and D, `--appearance-sweep` prints C, `--layers` the layer checks; each row ends in PASS
or FAIL and any FAIL exits 1. The numbers below are from these runs (RTX 5080, Vulkan, debug build, 1920x1080
backdrops, 400x160 glass at the look defaults); the bands come from the macOS 27 measurements of the doc.

| check | run | what it guards |
|---|---|---|
| A. edge profile | `cargo run` (`src/edge_check.rs`) | hairlines, glow, dark line and shadow on `lighting-flat` against bands measured on the macOS 27 dock, plus a CPU replica of the fragment (`src/diagnose.rs`) against the GPU values |
| B. adaptivity | `cargo run` (`src/look_check.rs`) | glass luma, lift and saturation over dark and light backdrops, light and dark scheme |
| C. appearance sweep | `cargo run -- --appearance-sweep` | blur at appearance 0 / 0.5 / 1 as band-contrast ratios of glass to backdrop |
| D. layer and blur self-tests | `cargo run` (`src/render.rs`, `src/main.rs`) | layer over backdrop equals Composite, nothing changes outside the draw rect, premultiplied validity, blur against an exact CPU Gaussian |
| layers | `cargo run -- --layers` | planner, idle, content above and below glass (see Layers below) |
| bench | `cargo run -- --bench --no-render` | GPU time per pass; printed only, no pass or fail (the doc's 4.4 µs glass-pass budget is read by eye) |
| unit tests | `cargo test` | parameter resolution and packing, the replica's edge profile, band maths of check C |

### Edge profile on the flat backdrop (check A)

Green levels added to the flat backdrop (G 122), `lighting-flat`, default look. k = pixels inside the edge, k = 0 is
the first inside pixel, k < 0 is outside. Each cell is GPU / CPU replica of the fragment:

| k | top | bottom | left | top-left arc (45°) |
|---|---|---|---|---|
| -16 | 0 / 0.0 | 0 / -0.4 | 0 / 0.0 | 0 / 0.0 |
| -12 | 0 / 0.0 | -2 / -2.4 | 0 / -0.6 | 0 / 0.0 |
| -8 | -1 / -1.0 | -5 / -4.8 | -3 / -2.9 | -1 / -1.7 |
| -3 | -4 / -4.0 | -6 / -6.1 | -6 / -5.6 | -4 / -4.3 |
| -1 | -27 / -26.6 | -27 / -27.4 | -27 / -27.4 | -7 / -6.8 |
| 0 | 96 / 96.4 | 97 / 96.6 | -49 / -49.4 | -7 / -6.8 |
| 1 | 67 / 66.8 | 69 / 69.6 | -4 / -3.4 | 28 / 28.1 |
| 2 | 41 / 41.6 | 46 / 45.8 | 22 / 21.9 | 30 / 30.0 |
| 3 | 30 / 30.0 | 34 / 34.0 | 23 / 23.3 | 26 / 25.8 |
| 4 | 28 / 27.9 | 31 / 31.3 | 23 / 23.3 | 26 / 25.8 |
| 6 | 26 / 26.5 | 29 / 28.9 | 23 / 23.3 | 25 / 24.7 |
| 8 | 25 / 25.5 | 27 / 27.2 | 23 / 23.3 | 24 / 24.4 |
| 15 | 24 / 23.9 | 24 / 24.4 | 23 / 23.3 | 24 / 23.6 |

`Check A, CPU replica vs GPU: 52 of 52 cells within 1.5 levels, largest difference 0.65 levels`. The body sits 23 levels
above the backdrop (the veil: G 122 -> 145). The top and bottom edges carry the hairline and the glow (bottom wider,
as measured on the dock); the sides show only the dark line (x0.50 of the body at k = 0, x0.81 at k = 1, x0.99 at k = 2,
and -27 levels = x0.78 of the backdrop just outside); the shadow takes 5 to 6 levels from the backdrop below the bottom
edge at k = -3 and has faded out by k = -16. The same values against the dock's bands (the macOS 27 dock, row means of the 9to5Mac screenshots):

| where | k | measured | band | dock |
|---|---|---|---|---|
| top, levels over centre | 0 / 1 / 2 | +73 / +44 / +18 | [55, 95] / [25, 55] / [4, 22] | +74 / +41 / +12 |
| top, levels over centre | 4 / 15 | +5 / +1 | [2, 12] / [-2, 3] | +5 / 0 |
| bottom, levels over centre | 0 / 1 | +74 / +46 | [55, 95] / [25, 55] | +76 / +43 |
| bottom, levels over centre | 3 / 4 / 5 / 6 | +11 / +8 / +7 / +6 | [4, 16], and >= top | +12 .. +6 |
| left and right, x centre | 0 / 1 / 2 | 0.503 / 0.814 / 0.993 | [0.40, 0.85] / [0.75, 1] / [0.95, 1.02] | 0.45 .. 0.85 / 0.86 / 0.97 |
| top-left arc, absolute | 0 | 115 | [73, 218] (between the side and the top) | |
| sides, outside, x backdrop | -1 | 0.779 | [0.70, 0.95] | 0.75 .. 0.80 |
| below, outside, x backdrop | -3 / -8 / -16 | 0.951 / 0.959 / 1.000 | [0.90, 0.98] / [0.94, 0.995] / [0.985, 1] | -4 % / -2.5 % / 0 |
| above, outside, x backdrop | -3 / -12 | 0.967 / 1.000 | [0.94, 1] / [0.985, 1] | -2.5 % / 0 |

`Check A: 29 of 29 rows pass`. For the old look on the same backdrop see `docs/liquid-glass-look.md`, "Our current
look" (the top and left edges were both +95 at k = 0 there, with no dark line).

### Adaptivity (check B)

Mean of the inner half of the glass, appearance 0.5:

| backdrop | scheme | measure | measured | band |
|---|---|---|---|---|
| flat-dark | light | glass luma | 64.1 (backdrop 30.0) | [50, 80] |
| flat-light | light | glass luma | 235.9 (backdrop 229.7) | [231, 245] |
| night | light | luma lift over backdrop | +33.5 (backdrop 35.3) | [15, 45] |
| daylight | light | luma lift over backdrop | +9.0 (backdrop 215.9) | [3, 25] |
| daylight | light | saturation glass / backdrop | 0.705 | [0.55, 0.90] |
| flat-light | dark | glass luma | 208.8 (backdrop 229.7) | [195, 225] |
| flat-dark | dark | glass luma | 34.0 (backdrop 30.0) | [28, 45] |

`Check B: 7 of 7 rows pass`.

### Appearance sweep (check C)

Rows top + 6 .. top + 26 of the glass over its straight part, band contrast (the box-filter method of
`tools\bands.py` of the doc) of the glass against the same rows of the backdrop:

| backdrop | appearance | mid band (5..25 px) ratio | band | coarse band (25..121 px) ratio | band |
|---|---|---|---|---|---|
| pattern | 0 | 0.565 | >= 0.55 | 0.805 | >= 0.6 |
| pattern | 0.5 | 0.235 | 0.2 .. 0.5 | 0.657 | 0.45 .. 0.9 |
| pattern | 1 | 0.004 | <= 0.12 | 0.062 | <= 0.3 |
| night | 0 | 0.628 | >= 0.55 | 0.914 | >= 0.6 |
| night | 0.5 | 0.300 | 0.2 .. 0.5 | 0.820 | 0.45 .. 0.9 |
| night | 1 | 0.013 | <= 0.12 | 0.031 | <= 0.3 |
| wallpaper | 0 / 0.5 / 1 | n/a | | n/a | |

(Appearance 1 now runs at decimation 8; the 2026-12-04 audit fix moved it from 0.017 / 0.056 and 0.015 / 0.030.)
`wallpaper` is smooth: its own band std is 0.20 (mid) and 0.27 (coarse) levels, below the 1 level floor, so those rows
print `n/a (backdrop band std < 1 level)` and count neither way. The mean luma over the three appearances may differ by
at most 10 levels plus the shift an ideal Gaussian blur at sigma 40 gives the same rows: pattern 19.95 (limit 25.6),
wallpaper 8.3 (12.1), night 5.5 (10.7). `Check C: 15 of 15 measured rows pass, 6 n/a`. At sigma 3 the GPU chain gives
0.235 / 0.300 where an ideal Gaussian of the same backdrops gives 0.313 / 0.309; the retune note in the doc has the
history.

### Layer and blur self-tests (check D)

On every backdrop: layer over backdrop (CPU) against the GPU composite, mean 0.000, max 0 levels; pixels changed
outside the draw rect 0; `rgb > alpha` 0 and dirty transparent pixels 0. Blur against an exact CPU Gaussian on `pattern`
(the worst case, all fine detail) and `wallpaper`:

| sigma | decimation | pattern: mean / max / PSNR | wallpaper: mean / max / PSNR | band |
|---|---|---|---|---|
| 6 | 1 | 0.267 / 1.05 / 58.1 dB | 0.254 / 0.83 / 58.7 dB | mean <= 0.5, max <= 1.1, PSNR >= 50 |
| 3.9 | 1 | 0.275 / 1.04 / 57.8 dB | 0.256 / 0.87 / 58.6 dB | same |
| 4 | 2 | 0.809 / 7.42 / 47.7 dB | 0.256 / 7.04 / 57.1 dB | mean <= 1.0, max <= 9, PSNR >= 45 |
| 6 | 2 | 0.326 / 2.44 / 56.0 dB | 0.231 / 4.46 / 58.8 dB | same |
| 12 | 4 | 0.398 / 2.78 / 54.0 dB | 0.236 / 6.75 / 57.7 dB | same |
| 40 | 4 | 0.224 / 2.02 / 59.2 dB | 0.200 / 1.71 / 60.3 dB | same |
| 36 | 8 | 0.319 / 4.91 / 55.3 dB | 0.232 / 4.62 / 58.1 dB | same |
| 40 | 8 | 0.295 / 4.46 / 56.0 dB | 0.225 / 3.94 / 58.6 dB | same |
| 80 | 8 | 0.237 / 2.07 / 58.6 dB | 0.186 / 1.82 / 60.9 dB | same |

At decimation 1 the linear-tap blur matches the exact Gaussian within 1.1 levels. At 2, 4 and 8 it is an approximation
by design (a downsample pass averages `d x d` blocks into an 8-bit texture first: a variance of `(d^2 - 1) / 12` px the
exact Gaussian lacks, and one more rounding); the bands are the worst case on `pattern` plus about 20 %. Before the
2026-12-04 audit fix (the first pass dropped 2 of every 4 source rows and columns at 4x) the rows read mean 1.8 / 1.1 /
2.9 / 1.2 on `pattern` (sigma 4 and 6 at 2x, 12 and 40 at 4x), max up to 26.8, PSNR down to 35.3 dB, and the bands were
3.5 / 35 / 33. `tests/blur.rs` is the stricter test of the same defect: a 1-px line moved across 8 rows and columns keeps
the same energy (spread 0.000 %, band 1 %) at every decimation, where it kept 0 to 1.98 times its energy at 4x.
`wgpu validation errors: 0` in every run.

## Cost (`--bench --no-render`)

RTX 5080, Vulkan, 1920x1080 backdrop, 400x160 glass (draw rect 436x196), 200 frames after 100 warm-up, timestamp
queries per pass, mean in µs (debug build; treat differences below about 0.2 µs as noise). Rows with a pinned blur
(`sigma 2`, `sigma 6`) set the resolved sigma and decimation by hand, whatever Appearance says:

| configuration | blur H | blur V | glass | all |
|---|---|---|---|---|
| floor: empty pass, clear 436x196 only | | | 0.4 | 0.4 |
| reference shader (400x160 canvas, no blur) | | | 2.4 | 2.4 |
| glass, sigma 0 (no blur), composite | | | 2.5 | 2.5 |
| appearance 0: sigma 1.5, decimation 1 | 2.7 | 2.5 | 2.7 | 8.0 |
| **appearance 0.5 (default): sigma 3, decimation 1** | 3.4 | 3.1 | 2.6 | 9.1 |
| appearance 1: sigma 40, decimation 8 | 14.4 (min 8.1) | 2.9 | 2.5 | 19.7 (min 13.2) |
| sigma 2, full-res, rect only | 2.7 | 2.5 | 2.5 | 7.7 |
| sigma 2, half-res, rect only | 11.3 (min 4.3) | 2.0 | 2.5 | 15.7 (min 8.5) |
| sigma 6, full-res, rect only | 5.0 | 4.0 | 2.5 | 11.5 |
| sigma 6, half-res, rect only | 7.0 (min 4.8) | 2.5 | 2.5 | 12.0 (min 9.4) |
| sigma 2, full-res, LAYER output | 2.7 | 2.6 | 2.5 | 7.7 |
| sigma 2, full-res, WHOLE 1920x1080 | 23.1 (min 17.0) | 19.2 (min 16.6) | 2.5 | 44.8 |
| sigma 2, half-res, WHOLE 1920x1080 | 9.1 | 4.7 | 2.6 | 13.8 |

Since the 2026-12-04 audit fix a decimated chain has a downsample pass before blur H, and the "blur H" column of the
decimated rows (appearance 1 and the half-res rows) times both (one timestamp slot spans the two passes). Those rows
show rare spikes (sd 28 to 95 µs), so read their minimum: against the figures before the fix (appearance 1: 5.2 + 4.6 + 2.5
= 12.4 at decimation 4; sigma 2 and 6 half-res 6.5 and 7.9; whole screen half-res 12.6) the extra pass costs about
1 to 2 µs. Folding the block averages into the Gaussian taps of the first pass instead was measured too: 91 µs for blur
H at appearance 1 (every output pixel re-averages the blocks its neighbours average), so it was dropped.

Half-resolution blur against the full-resolution one over the glass rect (mean error / max / PSNR): sigma 1:
1.99 / 35 / 36.0 dB, sigma 2: 1.87 / 29 / 36.7 dB, sigma 3: 1.55 / 25 / 37.8 dB, sigma 6: 0.65 / 11 / 45.9 dB. For
scale, a sigma 2 blur against no blur differs by mean 20.35 levels.

- The glass pass is 2.5 to 2.7 µs at every appearance, with one texture fetch in the body at appearance 0.5 and above
  and three at ultra-clear, within the doc's budget of 4.4 µs (2x the old look's 2.2 µs). It costs about as much as the
  reference's pass (2.4 µs), and the layer variant costs the same as the composite.
- The default frame is 9.1 µs (blur 6.5 + glass 2.6), ultra-clear 8.0, fully tinted 19.7 (13.2 at the minimum): the
  decimated passes are fixed-cost dominated.
- Blurring only the rect instead of the screen is the big win (44.8 -> 7.7 µs at sigma 2). Decimation pays off when the
  blurred area is large (whole screen: 44.8 -> 12.6 µs) or the sigma is large (sigma 6: 11.5 -> 7.9 µs); at sigma 2 on
  the rect it saves 1.2 µs and costs mean 1.9 levels of error, so the automatic rule keeps decimation 1 below sigma 4.
- The whole-screen full-resolution row has rare multi-hundred µs spikes (sd 69.8 on blur H), so use its minimum.

Caveats: blur runs in gamma space (8-bit unorm, no sRGB view); intermediate targets are `Rgba8Unorm`. Absolute times at
this size sit near per-pass fixed costs.

## Layers

`cargo run -- --layers` renders the demo scenes of the z-ordered glass renderer
([`docs/glass-layers.md`](../../docs/glass-layers.md), `src/layers.rs`) instead of the default run. The scenes use
procedural pixels only (no image files): five 56 px icon images (gradient rounded square, white disc / triangle / bars /
ring / diamond), a 160x20 label drawn on the CPU with a 5x7 bitmap font (stand-in for DirectWrite), and a striped poster.
The glass is the look defaults, 400x160 at the backdrop centre; `--set` changes it.

| scene (z in brackets) | items | planned passes |
|---|---|---|
| `dock` | panel glass (0), 5 icon quads (10), label quad (25) | 3, no dependent glass |
| `dock-button` | `dock` + a 112x56 glass button over the right icons (20) + a red badge quad on its corner (30) | 6, 1 dependent glass (work region 138x82) |
| `quad-below` | a striped quad (0) sticking out of the panel's left edge, panel glass (10) | 4, 1 dependent glass |

Each scene goes through both modes: Composite (onto the backdrop) and Layer (a transparent layer as big as the items'
bounds plus 30 px, at its place on the canvas: 496x256 for the dock, like the preview's bubble window). It writes, per
backdrop (`pattern`, `wallpaper`) into `out/layers/`:

- `<backdrop>-<scene>-composite.png`: the Composite result cropped to the layer window.
- `<backdrop>-<scene>-layer.png`: the Layer result, un-premultiplied for PNG (an image viewer shows the transparent
  parts as white or black).

Checks (PASS / FAIL lines; any FAIL, or any wgpu error, exits 1):

| check | rule |
|---|---|
| plan | pass count and dependent glass items of the table above, in both modes |
| idle | a second `prepare` after the frame returns `false` (nothing to redraw) |
| layer vs composite | layer over the backdrop on the CPU equals Composite: mean <= 0.3, max <= 2 levels (the doc's test 15) |
| layer valid | no pixel with rgb > alpha, no fully transparent pixel with rgb != 0 |
| nothing outside | Composite changes no pixel, and the layer fills no pixel, outside the items' bounds |
| content above glass is exact | opaque label glyph pixels and the badge disc equal their source colour, in both modes (`dock`, `dock-button`) |
| content below glass is refracted | `quad-below` equals `GlassRenderer` over a backdrop with the quad baked in (0 differing bytes), and differs from the glass over the plain backdrop (mean > 1 level) |

Current run: all rows PASS on both backdrops; layer over backdrop equals Composite exactly (mean 0.000, max 0) in the three
scenes. The scene builders (`src/layers_demo.rs`, `Layout`, `Dock`) are shared with the bench rows below.

### Layer bench rows

`--bench --layers` prints, after the existing tables, rows L1 to L5 of the design doc (the doc's measuring section), with
the same `measure()` as every other row: 200 frames after 100 warm-up, one timestamp pair per render pass, RTX 5080,
Vulkan, 1920x1080 backdrop, panel 400x160 (draw rect 436x196), look defaults (appearance 0.5: blur sigma 3, full-res).
Columns: passes, sum of the pass means, frame span (first pass begin to last pass end, copies and gaps included), and
the mean of each pass. Layer scenes use the window of the table above (496x256 at the centre of the 1080p canvas, so
`W` is the full 1920x1080 and only the work region is drawn); L1 uses a window equal to the draw rect.
µs, debug build (as every table here); two consecutive runs agree within 0.5 on the sums:

| row | scene | mode | passes | sum of passes | frame span (mean, min) | per pass |
|---|---|---|---|---|---|---|
| L1 | one glass | composite | 3 | 8.9 | 14.4, 13.7 | blur H 3.4, blur V 3.0, target 2.5 |
| L1 | one glass | layer | 3 | 8.8 | 17.2, 13.6 | blur H 3.3, blur V 3.0, target 2.5 |
| L2 | panel + 5 icons + label above | layer | 3 | 9.0 | 15.5, 13.8 | blur H 3.3, blur V 3.0, target 2.7 |
| L3 | L2 + glass button above the icons | layer | 6 | 15.0 | 30.0, 27.4 | blur H 3.2, blur V 3.0, work 2.2, blur H #1 1.9, blur V #1 1.8, target 2.9 |
| L3 | L2 + glass button above the icons | composite | 6 | 14.9 | 29.3, 27.4 | blur H 3.3, blur V 3.0, target 2.8, blur H #1 1.9, blur V #1 1.8, target 2.1 |
| L4 | icons under the panel + button | layer | 7 | 18.1 | 43.3, 32.9 | work 2.2, blur H 3.4, blur V 3.0, work 2.7, blur H #1 1.9, blur V #1 1.8, target 3.1 |
| L5 | panel + 32 quads above | layer | 3 | 8.8 | 15.3, 13.6 | blur H 3.3, blur V 3.0, target 2.5 |

L1 against `GlassRenderer` at the same look (printed by the bench, counted as a check): composite scene 8.9 vs 8.9
(delta -0.03), layer scene 8.8 vs 8.7 (delta +0.08); limit 0.2. The scene machinery costs nothing for one glass. In the
bench, L2 and L3 label z is 10 as in the doc (the demo scenes put it at 25, above the button, so it is exact); L2 to L4
have five icons, the doc's estimates assumed four (an icon costs less than the noise).

Against the estimates of the doc (made for the old sigma-2 look, 7.2 µs for one glass; the retuned look has a blur
sigma of 3 and a richer glass pass, 8.9 µs for the same scene, so compare the increase over L1):

| scene | doc estimate (total, increase over one glass) | measured (total, increase over L1) | |
|---|---|---|---|
| L2 panel + icons + label | 7.4 to 7.8, +0.2 to 0.6 | 9.0, +0.2 | inside |
| L3 + button, layer | 10 to 13, +2.8 to 5.8 | 15.0, +6.2 | above by about 0.4 to 3.4 |
| L3 + button, composite | 10 to 12.5, +2.8 to 5.3 | 14.9, +6.0 | above by about 0.7 to 3.2 |
| L4 icons under panel + button | 11 to 14, +3.8 to 6.8 | 18.1, +9.3 | above by about 2.5 to 5.5 |
| L5 32 extra quads | +0.5 to 1.5 | 8.8, +0.0 | below: 32 quads are inside the noise |

What the numbers say:

- Content is nearly free: five icons and the label add 0.2 µs, 32 gradient quads add nothing measurable. The estimate for
  quads was fine, a little pessimistic.
- A dependent glass costs more than the doc's pixel-rate model gave. The work pass is 2.2 µs (estimate 0.5 to 1) and the
  button's two blur passes are 1.9 and 1.8 µs each for 138x82 px (estimate 1 to 2.5 for both), so one dependent glass
  adds about 6 µs (estimate +2.8 to 5.8). The small passes cost 1.8 to 2.2 µs whatever their size: the fixed cost per pass is
  nearer 2 µs than the 0.3 µs of an empty pass. Not investigated further.
- Composite and Layer cost the same (15.0 vs 14.9), so the work texture is not a penalty.
- The frame span is the real GPU time of the frame and is larger than the sum of the passes: 13.6 to 14.4 against 8.9 for
  three passes, 27.4 against 15 for six, 32.9 against 18 for seven (minimums; the means carry rare spikes of tens of µs).
  About 2.5 µs go to each hand-over between dependent passes (from the minimums; 2.7 to 4 on the means). So the cost of a plan is better read as the span:
  roughly 14 µs for the dock, 28 µs with a dependent button. Both are still far below a 60 Hz frame, and nothing is
  drawn while idle.

## Library target

The crate is also a library (`src/lib.rs`: `blur`, `content`, `glass`, `gpu`, `layers`, `params`, `plan`, `reference`), so
[`../glass-preview`](../glass-preview/README.md) uses the same shaders and parameter packing instead of a copy.
Additions for a live tool, none of which changes the CLI output (the PNGs of `cargo run` are byte-identical to before):

- `BlurPipeline`, `GlassPipeline`, `ReferencePipeline`, `ReferenceLayerPipeline`: shader modules and pipelines built
  once per device; `BlurChain::with_pipeline`, `GlassRenderer::with_pipelines`, `ReferenceRenderer::with_pipeline`
  build the cheap per-size parts (textures, bind groups) on top. The old `::new` constructors still exist.
- `GlassRenderer::needs_rebuild` / `set_params`: a slider that only changes uniforms costs one 208-byte write; size,
  and the resolved margin, blur sigma and decimation (so Appearance, `blur_scale`, the shadow and spill settings) need
  a rebuild.
- `Gpu::from_parts` (wrap a device that can present to a window), `Gpu::backdrop_texture`.
- `debug_rect` (`GlassParams`, `misc.y` in the uniform): magenta outline of the draw rect. Off in the CLI.
- `shaders/reference_layer.wgsl`: adapter that turns the reference canvas into a premultiplied layer
  (`layer over backdrop == reference output`), so the original look can go through a transparent window too.
- `RefParams::for_glass`: maps a pixel shape onto the reference's normalised units.

## Files

- `shaders/reference.wgsl` faithful port (MIT header)
- `shaders/reference_layer.wgsl` reference canvas -> premultiplied layer (original work)
- `shaders/glass.wgsl` reworked glass pass, macOS 27 look (MIT-derived header)
- `shaders/blur.wgsl` one-axis linear-tap Gaussian, and the `d x d` block average of the downsample pass
- `shaders/content.wgsl` rounded-rect quad (solid or gradient fill, optional image) of the layer scene
- `shaders/blit.wgsl` backdrop copy into the Layer work texture
- `src/lib.rs` library root
- `src/gpu.rs` headless device, error counter, readback, shared pipeline helpers
- `src/params.rs` reference and reworked parameters, `resolve()`, uniform packing
- `src/blur.rs` kernel (linear trick), decimation and blur chain
- `src/glass.rs` glass renderer (Composite / Layer)
- `src/plan.rs` pure-CPU planner of the layer scene: rect helpers, footprints, dependencies, passes
- `src/content.rs` quad and blit pipelines, quad uniform packing, image upload
- `src/layers.rs` the z-ordered `Scene` (glass, quad and custom items, images, `prepare`, `encode_*`)
- `src/reference.rs` reference renderer and its layer adapter
- `src/render.rs` one-shot renders, diffs, layer checks, blur self-test
- `src/diagnose.rs` CPU replicas: the reference and lens normal tables, and `flat_composite`, the reworked fragment on a
  flat grey (what check A prints next to the GPU values)
- `src/look_check.rs` look checks C (appearance sweep) and B (adaptivity)
- `src/edge_check.rs` check A, the edge profile on the flat backdrop, and its CPU replica comparison
- `src/backdrop.rs` procedural pattern, flat greys, night and daylight, wallpaper loading
- `src/imageio.rs` PNG output, crops, compare sheet
- `src/bench.rs` timestamp-query benchmark, and the layer rows L1 to L5
- `src/layers_demo.rs` `--layers`: the demo scene builders (shared with the bench), rendering in both modes, PNGs
- `src/layers_demo/art.rs` procedural icons, bitmap-font label and striped poster
- `src/layers_demo/checks.rs` CPU checks on the rendered scenes
- `src/main.rs` CLI
- `tests/blur.rs` GPU tests of the blur chain (equal weight for every row and column at every decimation, reads exactly
  `blur::source_reads`, reach covers it); `tests/content.rs` and `tests/layers.rs` GPU tests of the quads and the scene
