# Liquid Glass look: matching macOS 27

> **Layout note (2026-12-04):** the code moved. `spikes/glass-shader` is now the library `crates/dbb-glass` (renderer, shaders, tests) and the CLI `tools/glass-lab`; `spikes/glass-preview` is `tools/glass-preview`. This design record keeps the old paths and the crate name `glass-shader`. See `docs/code-structure.md`.

Status: look spec, 2026-12-04. Nothing in it is built yet. Scope: the glass pass of `spikes/glass-shader`
(`shaders/glass.wgsl`, `shaders/blur.wgsl`, `src/params.rs`, `src/glass.rs`, `src/blur.rs`) and the parameter table
of `spikes/glass-preview` (`src/settings.rs`). It covers the opt-in refraction mode (option C of
`glass-rendering-options.md`); a note at the end says what carries over to the default DWM mode (option B).

Legend: **[M]** measured on a reference screenshot (image and method given), **[O]** measured on our own render,
**[G]** guess or fit, to be checked by the acceptance tests and by eye.

## Recommendation

Keep the pipeline (pre-blur of the rect, then one glass pass, premultiplied output) and change the look model in
six places. In order of visual impact:

1. **Edge light follows a vertical light.** Replace the diagonal key/back specular lobes and the rim band with one
   edge-light term: a 1 to 2 px bright hairline that is strong where the edge faces up or down and absent where it
   faces sideways, plus a soft inner glow, stronger at the bottom. [M: dock, widgets, HIG discs]
2. **Darkened edge.** A thin dark line on the silhouette, partly outside it, visible on the sides (where no edge light
   covers it). This is the macOS 27 addition. [M]
3. **Veil (luminosity and tint).** Mix the refracted backdrop 25 % toward a veil colour that depends on the backdrop's
   own luminance and on a light/dark scheme. Over a mid-dark wallpaper the glass gets about 27 levels lighter and loses
   about 20 % of its large-scale contrast. [M]
4. **Appearance (0 = ultra-clear, 0.5 = default, 1 = fully tinted).** One parameter, mirroring the macOS 27 slider,
   drives the blur: sigma 1.5 / 3 / 40 px on a 160 px tall glass, relative to the glass size. The mean brightness hardly
   changes across the slider; the blur does. [M, +-50 %]
5. **Lens: the same displacement all around the edge.** Displace the lookup inward along the edge normal by an amount
   that depends only on the distance to the edge (0.35 h at the edge, 0 from 0.24 h inward), instead of scaling the
   position toward the centre. Today the end caps squeeze up to 200 px of content into the band; Apple's caps look
   like the long edges. [M, amount G]
6. **Faint drop shadow** outside the shape (about 4 % darker just below, 2.5 % above, fading over about 10 to 14 px),
   weaker over light backdrops. Needs a draw margin of about 18 px. [M, weak evidence]

Keep chromatic dispersion, but only toward ultra-clear: Apple's ultra-clear dock shows faint green/magenta fringes in
the lens band, and at the default blur they cannot be seen. At appearance 0.5 and above the pass then needs 1 texture
fetch instead of 3.

Estimated cost [G]: glass pass 2.5 to 3.2 µs at 400x160 (budget 4.4 µs = 2x today). Blur at the default appearance
about 6.3 µs (full resolution, sigma 3; `--bench` row of the 2026-12-04 retune) instead of 4.9 µs today. All look
values live in the uniform buffer, which grows from 144 to 208 bytes. Appearance changes the blur kernel, so it needs
a rebuild like a blur sigma change does today.

## Sources and method

Downloaded on 2026-12-04 into
`C:\Users\OBNOXI~1\AppData\Local\Temp\claude\51ba222487017a02\1db49140-543d-4a71-8044-a46f4000749d\scratchpad\refs\`
(called `<SP>\refs` below; `<SP>` is that `scratchpad` folder). **These images are press and Apple material. They
must never enter the repo.** The scratchpad is temporary; the URLs below fetch them again. Measurement scripts are in
`<SP>\tools` (Python, run with `-I`): `profile.py` (row/column RGB and luma), `radial.py` (luma along the rays of a
disc), `rowmean.py` (mean of each row), `bands.py` / `bandsim.py` (frequency-band contrast and its Gaussian
simulation), `blurfit.py`, `rowmatch.py` (which outside row an inside row correlates with), `boundary.py` (corner
fit), `ringstats.py` (disc inside vs ring outside), `crop.py`, `stack.py`, `sheet.py` (zoomed crops and contact
sheets).

| id | file in `<SP>\refs` | source | what it shows |
|---|---|---|---|
| D-U, D-D, D-T | `m27-dock-ultraclear.png`, `m27-dock-default.png`, `m27-dock-tinted.png` (3246x178) | 9to5Mac, [Ultraclear](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Dock-Ultraclear.webp), [Default](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Dock-Default.webp), [Fully Tinted](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Dock-Fully-Tinted.webp) | macOS 27 dock at the three slider positions, same wallpaper, pixel-aligned. The main reference. |
| D5-* | `m27-dock5-*.png` (655x178) | 9to5Mac, [Five-Apps-Ultraclear](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Dock-Five-Apps-Ultraclear.webp), [-Default](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Dock-Five-Apps-Default.webp), [-Fully-Tinted](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Dock-Five-Apps-Fully-Tinted.webp) | same, short dock |
| GG | `m27-goldengate-compare.jpg` | [9to5Mac](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Golden-Gate-Liquid-Glass-Comparison.webp) | whole desktop, Appearance settings with the Liquid Glass slider; too small for edge numbers |
| MU | `m27-music-compare.png` (1432x148) | [9to5Mac](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Music-Now-Playing-Comparison-01.webp) | capsule bar over album art and white page gaps: strong diffusion, no shadow over white |
| WI | `m27-widgets-compare.jpg` (714x352) | [9to5Mac](https://9to5mac.com/wp-content/uploads/sites/6/2026/09/macOS-27-Liquid-Glass-Widgets-Comparison-01.webp) | two tinted widgets: dark side hairline, bright top and bottom hairlines |
| SL | `m27-slider-compare.png` | [MacStories](https://cdn.macstories.net/images/uploads/2026/09/12/liquid-glass-slider-comparison-1789219103054-3a50da3f6a.png) | the slider: most transparent, default (thumb near the middle), most opaque |
| PH | `m27-photos-toolbar.png` | [MacStories](https://cdn.macstories.net/images/uploads/2026/09/12/photos-toolbar-tahoe-golden-gate-1789224483885-d740064450.png) | Photos toolbar, macOS 26 vs 27: small controls, near-opaque, dark outline, solid black glyphs |
| MR | `m27-opacity-macrumors.jpg` | [MacRumors](https://images.macrumors.com/t/jScmlB-bZ205-dw1JDBQ5GZHRNs=/2500x0/filters:no_upscale()/article-new/2026/06/macos-27-liquid-glass-opacity.jpg?lossy) | slider at both ends in System Settings |
| T-DOCK, T-MB, T-MU | `t26-dock-2x.png`, `t26-menubar.png`, `t26-music-pill.png` | MacStories ([dock](https://cdn.macstories.net/cleanshot-2025-09-03-at-14-34-42-2x-1756924522888.png), [menu bar](https://cdn.macstories.net/screenshot-2025-09-12-at-3-23-13-pm-1757705004022.png), [music](https://cdn.macstories.net/cleanshot-2025-09-03-at-13-55-58-2x-1756922225748.png)) | macOS 26 Tahoe, for comparison |
| H-DK, H-LT, H-CL | `hig-over-dark.png`, `hig-over-light.png`, `hig-clear.png` (466x466, disc diameter 314 px) | Apple HIG Materials (`developer.apple.com/tutorials/images/com.apple.HIG/materials-ios-liquid-glass-{over-dark,over-light,clear}@2x.png`) | iOS 26 regular glass over dark and light photos, and the clear variant. Clean close-ups of a disc edge at every angle. |
| CC | `t26-control-center.jpg` | [Apple Newsroom](https://www.apple.com/newsroom/images/2025/06/macos-tahoe-26-makes-the-mac-more-capable-productive-and-intelligent-than-ever/article/Apple-WWDC25-macOS-Tahoe-26-Control-Center-250609_big.jpg.large.jpg) | macOS 26 Control Center tiles: lensing of a streaked wallpaper, diagonal highlights |

All files decoded as PNG or JPEG despite some `.webp` URLs; they are named by their real type.

Caveats on every number below:

- **Scale.** The dock images have about 2 px per point (Retina; 96 px icons). The dock glass is 158 px tall, so our
  400x160 test glass is the dock at the same pixel scale, and the dock numbers apply 1:1 to our 160 px glass. On a
  Windows monitor at 100 % a dock is perhaps 64 to 80 px tall; see "Size and DPI".
- **Compression.** The press images are WebP/JPEG re-encodes. A 1 px hairline is smeared over 2 px and its peak can be
  off by 10 to 20 levels.
- **HIG discs are iOS 26**, not macOS 27. They are used for the angle dependence of the edge light, which the macOS 27
  dock and widgets confirm along their straight edges.
- **No clean backdrop.** No reference shows the same backdrop with and without glass, so blur and luminance are
  estimated by comparing the glass with the wallpaper just outside it (same photo, nearby rows).

## What the references show

### Geometry

| quantity | value | source |
|---|---|---|
| dock height | 158 px (rows 10 to 167) | D-D, column and row-mean profiles |
| dock corner radius | 54 px, r/h = 0.34 (circle fit to the left end, centre (65.5, 64.5)) | D-T, `boundary.py` |
| controls, Music bar, HIG disc | capsules, r = h/2 | PH, MU, H-* |

### Edge light (bright hairline and inner glow)

Row means over x = 200..3000 of D-D (the dock interior is about L 95 below the top edge and L 85 above the bottom
edge; L = Rec. 709 luma in 8-bit levels). k = pixels inside the edge, k = 0 is the first inside pixel:

| edge | k=0 | k=1 | k=2 | k=3 | k=4 | k=5 | k=6 | k=7 | k=8 | back to interior |
|---|---|---|---|---|---|---|---|---|---|---|
| top (row 10 down) | +74 | +41 | +12 | +7 | +5 | +4 | +3 | +3 | +2 | about k=15 |
| bottom (row 167 up) | +76 | +43 | +16 | +12 | +10 | +8 | +6 | +4 | +3 | about k=12 |

The three slider positions give the same edge profile within 2 levels (D-U, D-D, D-T). Bottom and top hairlines are
equally bright on the dock; the bottom has the wider glow.

Angle dependence, H-DK (`radial.py`, 30° steps, 0° = right, 90° = down, rim pixel minus interior L 28):

| angle | 270 (up) | 240 / 300 | 210 / 330 | 180 / 0 (sides) | 150 / 30 | 120 / 60 | 90 (down) |
|---|---|---|---|---|---|---|---|
| added at k=0 | +97 | +82 | +44 | +33 / +32 | +45 / +44 | +66 / +65 | +73 |

- Beyond a constant floor of about +32 (iOS; absent on the macOS 27 dock sides, see below), the term grows with the
  square of the vertical component of the edge normal: at |n_y| = 0.866 it reaches 0.77 of the top value, at 0.5 about
  0.2. A fit of `max(±n_y, 0)^2` matches within the noise. Bottom = 0.75 of top on the disc, about 1.0 on the dock.
- Inner glow on the disc: +13 at k=4 above and below, +4 on the sides, gone by k=12 (disc diameter 314 px).
- H-LT (over a bright beach): top +25, bottom +21, sides -2 (none). The hairline is relative to the backdrop, not a
  fixed white.
- WI (macOS 27 widgets): top +55, bottom +61, sides dark (next section).
- PH (macOS 27 small controls, near-opaque): bottom +12, top none (a dark line instead).
- MU (macOS 27 Music bar over a white page): top and bottom hairlines +25 to +30, inner glow +10 over the bottom 20 px.
- CC and T-DOCK (macOS 26): highlights sit on the top-left and bottom-right arcs, a diagonal light. macOS 27 and the
  HIG discs show a vertical one. Our current shader uses the diagonal one.

Colour: on the warm wallpaper the top hairline reads (255, 205, 187) over an interior of (222, 165, 135). The red
channel clips; the hairline is an addition to the backdrop colour, not a white overlay.

### Darkened edge

| where | darkest pixel | ratio | source |
|---|---|---|---|
| dock left side, row 89 | k=0: L 75 (outside 129, interior 165), k=1: 142, k=2: 160 | 0.45x interior at k=0, 0.86x at k=1 | D-D (same in D-U, D-T) |
| dock top / bottom, row means | none outside the hairline (row 9 = row 5 = 71.0; row 168 = 60.2 vs 62.8 at row 177, shadow) | 1.0 | D-D |
| widget sides | left L 68 (interior 121, outside 158), right 58 (interior 113) | 0.51 to 0.56x interior | WI |
| small control sides / top | 176 vs outside 208; top 2 px at 182, 170 vs 232 | 0.85x, 0.73x | PH |
| disc, just outside the lit pixel (k=-2) | over light: 0.75 (right), 0.80 (left, up), 0.90 (down); over dark: 0.70 to 0.85 | 0.7 to 0.9x backdrop | H-LT, H-DK |
| Music bar over white | 236 above, 229 below vs 255 | 0.90 to 0.93x | MU |

So: a line about 1 px wide at 2x, centred on or just inside the silhouette, multiplying by 0.45 to 0.9. Where the
edge light is strong (top and bottom) it covers the line; on the sides it shows. That is the "darkened edge" the
macOS 27 coverage describes.

### Shadow

| where | profile | source |
|---|---|---|
| below the dock, rows 168..177 | 60.2, 60.6, 60.8, 61.1, 61.5, 61.8, 62.3, 62.5, 62.7, 62.8: about -4 % at the edge, fading over 10+ px | D-D row means |
| above the dock, rows 9..0 | 71.0 ... 70.9 ... 72.7: about -2.5 % near the edge over 10 px | D-D |
| below widgets, below the disc over sand, around the Music bar over white | no darkening beyond the 1 px line | WI, H-LT, MU |

The shadow is faint and offset downward, and it disappears over light solid backgrounds (Apple: weaker over light
backgrounds, stronger over text). [M, weak: the wallpaper's own gradient is of the same size]

### Interior: luminosity, tint, saturation

| reference | backdrop | glass interior | reading |
|---|---|---|---|
| D-D top band (rows 16..36) vs rows just outside | L 60 to 73 | L 94 to 95 | +27 levels; large-scale contrast (box-121 std along x) 29 inside vs 41.5 / 31.7 outside: x0.70 to 0.84 |
| D-U, D-D, D-T same band | | L 94.4 / 94.2 / 91.5 | the slider barely changes the mean |
| H-LT bottom half vs the sand ring | L 198.4, saturation 0.178 | L 215.7, saturation 0.131 | +17 levels, lighter over light; the saturation drop is what a 25 % light veil gives |
| H-DK vs ring | L 21.9 (std 19.7) | L 28.4 (std 1.1), bluish (26, 28, 42) | dark glass stays dark; very diffused |
| H-CL (clear) vs ring | L 55.1, saturation 0.69 | L 80.6, saturation 0.46 | clear still lifts dark content and desaturates |
| MU over white page | L 255 | L 216 to 221, pink/teal from the album art 30+ px away | heavy diffusion: colour from far outside the bar's own footprint |

A linear veil fits the light-scheme numbers: `out = (1 - a) * B + a * V(l)`, with `a` = 0.25 and
`V(l) = 0.59 + 0.53 * l` (l = luma of the blurred backdrop, 0..1). Check: dock l = 0.25 gives 0.37 (measured 0.37);
sand l = 0.78 gives 0.83 (measured 0.85). [G: fitted on two points] Dark scheme (H-DK): `V(l) = 0.12 + 0.5 * l`
gives 0.11 to 0.16 over l 0.09 (measured 0.11). [G: one point, iOS]

### Blur per slider position

Contrast in frequency bands along x (box filters 5, 25, 121 px; `bands.py`), inside the dock top band (rows 16..36)
and outside (rows 0..8):

| image | fine (<5 px) | mid (5..25 px) | coarse (25..121 px) | very coarse (>121 px) | mean L |
|---|---|---|---|---|---|
| wallpaper above the dock | 2.41 | 8.59 | 14.36 | 41.5 | 68 |
| ultra-clear | 1.32 | 5.69 | 10.91 | 29.0 | 94.4 |
| default | 0.82 | 2.81 | 9.65 | 29.1 | 94.2 |
| fully tinted | 0.69 | 0.57 | 2.48 | 27.3 | 91.5 |

Dividing out the veil's contrast loss (x0.77) and matching against the same strip blurred by a known Gaussian
(`bandsim.py`): ultra-clear sigma 1 to 2 px, default 4 to 8 px (mid band says 5.5, coarse band 8), fully tinted 15 to
45 px (mid band 17, coarse band 45; the spread means the tinted end also adds some veil). In px of a 158 px tall glass.
[M, +-50 %] The bottom band (rows 142..160) gives the same order. Visual check:
`<SP>\crops\dock-3modes-mid-2x.png`.

### Lens

- Inside rows near the top and bottom edges never correlate with the wallpaper rows just outside the glass (NCC at
  most 0.18, `rowmatch.py`): the lens looks inward, as ours does.
- The ultra-clear right cap (`<SP>\crops\dock-rightcap-ultra-default-3x.png`) shows the content stretched into arcs
  that follow the corner, inside a band of about 35 to 40 px (0.22 to 0.25 h). The long edges show the same band: the
  displacement does not grow toward the ends. The lower band of D-U looks mirrored (folded) content. [M, visual]
- The same band shows faint green and magenta fringes in D-U; at the default blur they are gone. [M, visual; could
  also be the pebbles' own colours]
- How far the lookup travels: 4 to 5 stretched pebbles fit in the band, so the band shows roughly twice its width of
  content. [G]

### Content on glass

- Dock icons are drawn on top unchanged: full colour, sharp, not refracted (consistent with `glass-layers.md`).
- macOS 27 small controls (PH) have solid near-black glyphs on a near-opaque light fill. macOS 26 had white glyphs over
  darker, clearer glass. The contrast increase is in the fill, not in a glyph effect.
- Widgets (WI, tinted style) use white text with a slightly reduced opacity for secondary rows.

## Our current look

`cargo run` at HEAD (output kept in `<SP>\ours-baseline\`). Added green levels over the flat backdrop [O]:

| side | k=-1 | k=0 | k=1 | k=2 | k=3 | k=4 |
|---|---|---|---|---|---|---|
| top, left | 0 | +95 | +57 | +29 | +8 | +1 |
| bottom, right | 0 | +73 | +43 | +22 | +6 | +1 |
| top-left arc / bottom-right arc | 53 / 41 (AA) | 53 / 41 | 93 / 58 | 34 / 21 | 1 / 1 | |

Side by side: `<SP>\crops\sheet-leftend-ours-vs-dock-3x.png` (ours on wallpaper, pattern, flat | dock ultra-clear,
default, tinted; left end, same pixel scale).

### Gap list

| # | ours | macOS 27 | change |
|---|---|---|---|
| 1 | light from the top-left: left side as bright as the top (+95), bottom = right (+73) | vertical: top and bottom +74 / +76, sides 0 or dark | edge light by `max(±n·L, 0)^2` with L = up |
| 2 | no dark line | dark hairline, 0.45 to 0.9x, visible on the sides | `edge_dark` term, partly outside the shape |
| 3 | rim fades over 3 px, no glow | hairline 2 px (+74, +41, +12) plus glow over 8 to 15 px, stronger at the bottom | Gaussian core + exponential glow, top and bottom gains |
| 4 | no luminosity change (+1 level) | +27 levels over mid-dark, +17 over light, contrast x0.77 | veil |
| 5 | sigma 2 px | default sigma about 6 px, 1.5 to 40 px across the slider | appearance-driven sigma, relative to size |
| 6 | lookup = `position * sin(bend)`: up to 80 px of travel on the long edges, up to 200 px at the caps; folded, rainbow-ringed caps on the pattern | band about 0.24 h, same travel all around, mild | normal displacement, `lens_disp` |
| 7 | dispersion everywhere (fixed 0.98 / 1.02 split): strong rings | faint, only visible at ultra-clear | `chroma` from appearance; 1 fetch when 0 |
| 8 | no shadow, margin 4 px | faint, offset down, 10 to 14 px | shadow film, margin about 18 px |
| 9 | corner radius 60 px (0.375 h) | dock 0.34 h; controls are capsules | a default only; no shader change |

## Design

### Overview of the glass fragment

Same inputs as today (draw rect, blurred backdrop texture, one uniform buffer). Per pixel:

```text
s        = rounded_box_distance(p)                 signed, px, negative inside
cov      = saturate(0.5 - s)                       unchanged
grad     = rounded_box_gradient(p)                 outward unit vector, unchanged
depth    = max(-s, 0)

-- outside-only work (cov < 1): dark film + shadow ----------------------------------------
dark     = edge_dark * exp(-((s + dark_offset_px) / dark_width_px)^2)
s_sh     = rounded_box_distance(p - (0, shadow_offset_px))
sh       = shadow_opacity * (1 - smoothstep(0, shadow_radius_px, s_sh))
sh      *= 1 - shadow_light_cut * smoothstep(0.70, 0.95, luma(backdrop(p)))      (1 fetch, outside pixels only)
film     = 1 - (1 - dark) * (1 - sh)
if cov <= 0: return film > 1/512 ? vec4(0, 0, 0, film) : vec4(0)

-- glass body ------------------------------------------------------------------------------
t        = saturate(depth / lens_depth_px)
travel   = lens_disp_px * (1 - sin(t^0.25 * pi/2))                 0 for t >= 1, smooth at t = 1
B        = backdrop(p - grad * travel)                             1 fetch when chroma == 0
           (else r at travel*(1 - chroma - spread), g at travel, b at travel*(1 + chroma + spread))
l        = luma(B)
B        = mix(vec3(l), B, saturation)
V        = saturate(veil_base_rgb + veil_slope * l)
body     = mix(B, V, veil_amount)
body    *= 1 + fresnel * F(normal)                                  fresnel default 0 (kept for A/B)

-- light ---------------------------------------------------------------------------------
g        = dot(grad, key2d)                                         key2d = normalize(light_dir.xy), default (0, -1)
up       = max(g, 0)^rim_power          down = max(-g, 0)^rim_power
core     = exp(-(depth / rim_width_px)^2)
glow     = exp(-depth / glow_width_px)
light    = core * rim_peak * (up + rim_back * down) + glow * (glow_top * up + glow_bottom * down)
light   += spill * glow * backdrop(p + grad * spill_dist_px)          optional, default off (1 fetch)

colour   = saturate(body * (1 - dark) + light)
out      = vec4(colour * cov, cov + film * (1 - cov))              premultiplied; film under the glass
```

`dark` is evaluated for every pixel (inside too, where it darkens the body); `film` only matters where `cov < 1`.
In Layer mode the outside pixels become premultiplied `(0, 0, 0, film)`: DWM shows the desktop multiplied by
`1 - film`, which is exactly the darkening wanted. In Composite mode the existing `One, OneMinusSrcAlpha` blend gives
`colour * cov + dst * (1 - cov) * (1 - film)`. No blend state changes.

### 1. Edge light

Replaces `rim_band`, `edge_light`, `light_lobe`, `shine` and the `(1 - facing)^3` rim. Light comes from
`light_dir.xy` (screen plane; default straight up, azimuth 270°). Its elevation is no longer used.

- `rim_power` 2 reproduces the disc's angle curve (0.75 at 30° off vertical, 0.25 at 60°, 0 at the sides).
- The core is a Gaussian of the distance to the edge, in px: on our 160 px glass the dock's +74 / +41 / +12 profile
  comes out of `rim_width_px` 1.6 and `rim_peak` 0.59 together with the dark line (worked numbers under check A).
- Glow width is relative to the size (`glow_rel` x min(w, h)), because the HIG disc (314 px) and the dock (158 px)
  show glows of about the same relative length.
- The light is added to the refracted colour, so it carries the backdrop's hue, and clipping tints it like Apple's.

### 2. Darkened edge

`dark = edge_dark * exp(-((s + dark_offset_px) / dark_width_px)^2)`: a Gaussian line centred `dark_offset_px`
inside the silhouette (0.5 = on the first inside pixel). With `edge_dark` 0.5 and width 1.0: x0.50 at k=0, x0.82 at
k=1 and on the first outside pixel, x0.99 at k=2. Inside it multiplies the body (not the light), so the top and bottom
hairlines stay bright. Outside it is part of the film, so it needs `cov < 1` pixels, which the margin provides.

### 3. Veil and scheme

```text
veil_base_rgb, veil_slope = mix(DARK, LIGHT, scheme)       resolved on the CPU
LIGHT = base (0.59, 0.59, 0.60), slope 0.53                [M, fit on D-D and H-LT]
DARK  = base (0.12, 0.12, 0.14), slope 0.50                [G, one point on H-DK]
veil_amount = node value from appearance * veil_scale      0.22 / 0.25 / 0.27 at 0 / 0.5 / 1 [0.25 M; ends G]
```

`l` is the luma of the already blurred backdrop at the pixel, so the adaptation is local, like Apple's: a dock half
over a dark window and half over a light one is lighter on the light half. `scheme` is a float so the app can animate a
light/dark flip (Apple flips small elements by what is behind them). Choosing the scheme is app logic, not shader
work; see the open questions.

`saturation` defaults to 1.0 [G]: the measured saturation drop is what the veil alone gives on H-LT; the clear disc
desaturates more (x0.66), the default dock is unknown.

### 4. Appearance

```text
sigma_rel(a) = 0.009375 * 2^(a / 0.5)              for a <= 0.5     (1.5 px -> 3 px at h = 160)
             = 0.01875 * (40/3)^((a - 0.5) / 0.5)  for a >  0.5     (3 px -> 40 px)
sigma_px     = sigma_rel(a) * min(w, h) * blur_scale               blur_scale 0 skips the blur passes
decimation   = 1 if sigma_px < 4, 2 if < 12, 4 if < 36, else 8      per-pass sigma <= 10 (the kernel cap)
veil_amount  = lerp(0.22, 0.25, 0.27 over a = 0, 0.5, 1) * veil_scale
chroma       = chroma_max * (1 - smoothstep(0, 0.5, a))            0.015 at a = 0, 0 from a = 0.5
```

| appearance | 0 (ultra-clear) | 0.25 | 0.5 (default) | 0.75 | 1 (fully tinted) |
|---|---|---|---|---|---|
| sigma at h = 160 | 1.5 px | 2.1 | 3.0 | 11 | 40 |
| decimation | 1 | 1 | 1 | 2 | 8 |
| veil | 0.22 | 0.235 | 0.25 | 0.26 | 0.27 |
| chroma | 0.015 | 0.0075 | 0 | 0 | 0 |

One chain blurs at most 80 px (decimation 8, 10 per pass): a glass whose shorter side is above 320 px at appearance 1
(or any size with `blur_scale` above 1) resolves to more and gets 80 (`Resolved::chain_sigma_px`).

The geometric steps follow the three anchor points (1.5 / 3 / 40 px); the in-between values are [G]. The tinted end
uses sigma 40, the top of the measured range, because a stronger veil would raise the mean, which the slider does not
do (91.5 vs 94.2), and sigma 30 leaves too much coarse contrast for check C. Apple's "larger glass, softer scattering"
is why sigma is relative to the size.

*Retune, 2026-12-04.* The default sigma was 6 px (the mid-band estimate of the dock images, +-50 %). Check C then gave
a mid-band ratio of 0.065 (pattern) and 0.083 (night) at appearance 0.5, against 0.2 to 0.5 (dock 0.33). That is not a
shader error: an ideal Gaussian blur of the same backdrops gives 0.084 / 0.086 at sigma 6 and 0.313 / 0.309 at sigma 3,
and the GPU chain at sigma 3 gave 0.235 / 0.300. So the default moves to 3 px (`DEFAULT` 0.0375 -> 0.01875). The
ultra-clear end (1.5 px) and the tinted end (40 px) stay; each half keeps its geometric interpolation through the new
midpoint, so the slider is steeper above 0.5 (3 -> 40 px). The automatic decimation rule is unchanged (1 below 4 px,
2 below 12, else 4), so the default now runs at decimation 1. Measured with the new default: check C mid band 0.235 /
0.300, coarse 0.657 / 0.820 (pattern / night).

Decimation: the README found half resolution not worth it at sigma 2 but within 1.9 levels mean (PSNR 38.8 dB) at
sigma 6. `blur_half_res: bool` became `blur_decimation: u32` (0 = automatic, else 1 / 2 / 4) in `GlassParams` and in
`BlurChain::with_pipeline` (`sigma` stays in full-resolution px; kernel taps are built for `sigma / decimation`; `pad`
is the kernel radius times the decimation). The sigma 6 half-resolution figures now apply at about appearance 0.63, and
the quarter-resolution step served the tinted end.

*Audit fix, 2026-12-04.* The decimating first pass read the backdrop with one bilinear tap per decimated pixel, which
covers 2 source pixels: at quarter resolution rows 4j and 4j + 3 (and columns) never reached the blur (a 1-px line kept
energy 0 or 1.98 instead of 1), and the chain's sigma capped at 40 (10 per pass x 4). Now a downsample pass averages
every `d x d` block exactly (`(d/2)^2` bilinear fetches on pixel corners) into a 1/d texture and the two Gaussian passes
read that, so every source row and column weighs the same (`tests/blur.rs`); decimation 8 exists, and the automatic
rule takes it from sigma 36, which raises the cap to 80. The downsample pass shares the horizontal pass's timestamp
slot, so a frame still has the same timed passes. (Folding the blocks into the Gaussian taps of one pass was
tried: 90 µs against 5 at sigma 40, since every output pixel then re-averages the blocks its neighbours average.)

**Blur reach.** At sigma 40 the blur reads about 130 px beyond the draw rect (`Resolved::blur_reach_px`, 133 at the
default size: pad 128, the region's rounding up to a multiple of the decimation, 1 px). The CLI backdrop has room. The preview
captures its window rect, so its stage frame is `max(48, margin + blur_reach_px)`: 151 px at the tinted end and the
default size (window 702x462), and the clamp-to-edge sampler never repeats the stage edge into the blur.

### 5. Lens

```text
travel(depth) = lens_disp_px * (1 - sin(t^0.25 * pi/2)),   t = saturate(depth / lens_depth_px)
lookup        = p - grad * travel
lens_depth_px = lens_depth_rel * min(w, h)      default 0.24  -> 38 px at h = 160   [M]
lens_disp_px  = lens_disp_rel  * min(w, h)      default 0.35  -> 56 px              [G]
```

The profile is today's `bend`, so the flat centre and the smooth join at `t = 1` stay. What changes is the direction
and the amount: along the edge normal, the same at every point of the perimeter. Near the edge `d(depth + travel) /
d(depth)` goes negative, so content folds into a mirrored strip, as the D-U lower band looks. `lens_disp_rel` below
about 0.06 removes the fold. [G]

Constraint: `grad` jumps on the medial axis of the rounded box. The band stays clear of it when
`corner_radius_px >= lens_depth_px`; for smaller radii a crease appears on the corner diagonals. The dock (r = 0.34 h,
band 0.24 h) and capsules are fine. Document it in `params.rs`; a smooth fix (blending the gradient over a few px of the
medial axis) is only needed if small radii are wanted.

The Fresnel normal (`lens_normal`, `lens_height_px`) stays, for the Fresnel factor and the dispersion spread only.

### 6. Dispersion: keep, but only toward ultra-clear

- Replace the constants `RED_BEND 0.98` / `BLUE_BEND 1.02` by `chroma` (uniform): red travels `1 - chroma`, blue
  `1 + chroma`, plus the existing `spread` term (`dispersion * (1 - facing * 0.909)`), now multiplying `travel` instead
  of the position.
- `chroma_max` 0.015 [G]: less than today's 0.02, because D-U shows only faint fringes.
- When `chroma == 0 && dispersion == 0` take one fetch (`B = backdrop(lookup)`). At appearance >= 0.5 `chroma` is 0;
  set `dispersion` 0 by default too (its effect alone was 0.2 px of red/blue separation, below what blur 6 hides).
- Chromatic aberration is not confirmed by Apple. This keeps it as a subtle ultra-clear trait, off in the default look.

### 7. Shadow

```text
shadow_radius_px = shadow_radius_rel * min(w, h)     0.09  -> 14 px
shadow_offset_px = shadow_offset_rel * min(w, h)     0.02  -> 3 px (down)
shadow_opacity   0.05
shadow_light_cut 0.7   (x0.3 over backdrops brighter than about 0.95 luma; MU, H-LT show none there)
```

Expected over the flat grey (film = dark line and shadow together): below, -22 % on the first outside row (mostly the
dark line), -5 % at k=-3, -4 % at k=-8, under -0.5 % by k=-16; above, -21 % at k=-1, -3 % at k=-3, 0 by k=-12; sides
-22 % at k=-1.

"Stronger over text" (Apple) is not modelled. [G: open question]

### 8. Spill (optional, default off)

"Nearby colourful content spills light onto the surface": add `spill * glow * backdrop(p + grad * spill_dist_px)`
to the light. It costs one fetch in the glow band. Default `spill` 0 until someone sees the effect in a reference
pair; the Music bar's tint from far-away album art is better explained by its strong blur.

### 9. Size and DPI

- Size-relative (scale with min(w, h)): lens depth and travel, glow width, blur sigma, shadow radius and offset. The
  dock at 2x and our 160 px glass have the same pixel size, so the defaults are measured values there.
- Hairlines (`rim_width_px`, `dark_width_px`, `dark_offset_px`): device px at 2x. For the product, scale them by
  `monitor_scale / 2` with a floor of 0.7 px (a 1 px line at reduced strength). The spike's 400x160 glass needs no
  change.

## Parameters

### `GlassParams` (spikes/glass-shader/src/params.rs)

New or changed fields. Lengths in px unless `_rel` (fraction of min(w, h)).

| field | default | range | replaces / notes |
|---|---|---|---|
| `appearance` | 0.5 | 0 .. 1 | new: 0 ultra-clear, 0.5 default, 1 fully tinted |
| `scheme` | 1.0 | 0 .. 1 | new: 0 dark, 1 light (veil colour) |
| `blur_scale` | 1.0 | 0 .. 3 | replaces `blur_sigma_px` as the input; 0 skips the blur passes |
| `blur_decimation` | 0 | 0, 1, 2, 4, 8 | replaces `blur_half_res`; 0 = automatic |
| `veil_scale` | 1.0 | 0 .. 3 | new |
| `saturation` | 1.0 | 0 .. 2 | new [G] |
| `lens_depth_rel` | 0.24 | 0.05 .. 0.5 | replaces `lens_depth_px` (48 px = 0.30 h) |
| `lens_disp_rel` | 0.35 | 0 .. 0.8 | new [G] |
| `lens_height_px` | 48 | 1 .. 200 | unchanged (normal for Fresnel and spread only) |
| `f0` | 0.04 | 0 .. 0.2 | unchanged |
| `fresnel` | 0.0 | 0 .. 1.5 | default 0.1 -> 0 (it brightened the sides, which must be dark) |
| `dispersion` | 0.0 | 0 .. 0.05 | default 0.002 -> 0 |
| `chroma_max` | 0.015 | 0 .. 0.05 | new; replaces the 0.98 / 1.02 constants |
| `rim_width_px` | 1.6 | 0.5 .. 6 | meaning changes: Gaussian width of the hairline (was a linear band of 4) |
| `rim_peak` | 0.59 | 0 .. 1.5 | replaces `rim_intensity`, `edge_highlight`, `spec_strength` |
| `rim_back` | 0.95 | 0 .. 1.5 | replaces `spec_back` (bottom relative to top) |
| `rim_power` | 2.0 | 0.5 .. 8 | replaces `spec_power`, `rim_falloff` |
| `glow_rel` | 0.035 | 0 .. 0.2 | replaces `rim_strength` (inner glow); 5.6 px at h = 160 |
| `glow_top` | 0.04 | 0 .. 0.3 | new |
| `glow_bottom` | 0.07 | 0 .. 0.3 | new |
| `edge_dark` | 0.5 | 0 .. 1 | new |
| `dark_width_px` | 1.0 | 0.3 .. 4 | new |
| `dark_offset_px` | 0.5 | -1 .. 2 | new: centre of the line, px inside the silhouette |
| `shadow_opacity` | 0.05 | 0 .. 0.4 | new |
| `shadow_radius_rel` | 0.09 | 0 .. 0.3 | new |
| `shadow_offset_rel` | 0.02 | -0.1 .. 0.1 | new (positive = down) |
| `shadow_light_cut` | 0.7 | 0 .. 1 | new |
| `spill` | 0.0 | 0 .. 0.5 | new, optional |
| `spill_dist_px` | 6 | 0 .. 16 | new |
| `light_dir` | (0, -1, 0.2) | | default was (-0.7, -0.7, 0.2); only xy is used now |
| `margin_px` | 4 | 0 .. 64 | now a minimum, see below |
| `corner_radius_px` | 60 | | unchanged; 0.34 h (54 px) matches the dock |

Removed: `rim_falloff`, `rim_intensity`, `edge_highlight`, `rim_strength`, `spec_strength`, `spec_power`,
`spec_back`, `blur_sigma_px` (now resolved), `lens_depth_px` (now resolved), `blur_half_res`.

`GlassParams::resolve(&self) -> Resolved` computes, once per change: `sigma_px`, `decimation`, `veil_amount`,
`chroma`, `veil_base_rgb`, `veil_slope`, `lens_depth_px`, `lens_disp_px`, `glow_width_px`, `shadow_radius_px`,
`shadow_offset_px`, and

```text
margin = max(margin_px,
             2,                                                   dark film
             ceil(shadow_radius_px + |shadow_offset_px|) + 2     if shadow_opacity > 0
             ceil(spill_dist_px) + 1)                             if spill > 0
```

(18 px at the defaults). `draw_rect`, `pack`, `GlassRenderer::needs_rebuild` and the blur chain use the resolved
values; `needs_rebuild` compares resolved `sigma_px`, `decimation` and `margin`, so moving the appearance slider
rebuilds the blur chain (as a sigma change does today) and everything else is a uniform write.

`GlassParams::set` (the CLI `--set name=value`) accepts the new names; removed names give "unknown parameter".

### Uniform layout (glass.wgsl `struct Glass`): 9 -> 13 vec4, 144 -> 208 bytes

| vec4 | x | y | z | w |
|---|---|---|---|---|
| 0 `target_rect` | unchanged | | | |
| 1 `backdrop` | unchanged | | | |
| 2 `blur_region` | unchanged | | | |
| 3 `shape` | half w | half h | corner radius | **reserved**: glass opacity (`glass-layers.md`, open question 2) |
| 4 `lens` | lens_depth_px | lens_height_px | lens_disp_px | dispersion |
| 5 `rim` | rim_width_px | rim_peak | rim_back | rim_power |
| 6 `glow` | glow_width_px | glow_top | glow_bottom | chroma |
| 7 `edge` | edge_dark | dark_width_px | dark_offset_px | spill |
| 8 `veil` | veil_base r | g | b | veil_amount |
| 9 `tone` | veil_slope | saturation | f0 | fresnel |
| 10 `shadow` | shadow_opacity | shadow_radius_px | shadow_offset_px | shadow_light_cut |
| 11 `misc` | spill_dist_px | debug_rect (was y, stays y) | unused | unused |
| 12 `light` | key x | key y | unused (elevation) | unused |

`pack` returns `[f32; 52]`; `glass.rs` creates the buffer with 208 bytes. Still one `write_buffer` per change.

### `settings.rs` table (spikes/glass-preview)

Groups become: Appearance, Shape, Lens, Edge light, Dark edge, Shadow, Light, Reference. `settings.json` gets
`"version": 2`; old files still load (unknown keys are ignored, missing keys take the new defaults).

| key | label | group | min | max | kind | hint |
|---|---|---|---|---|---|---|
| `appearance` | Appearance | Appearance | 0 | 1 | lin | 0 ultra-clear, 0.5 default, 1 fully tinted (macOS 27 slider). Changes the blur, so it rebuilds. |
| `scheme` | Light scheme | Appearance | 0 | 1 | lin | 0 dark, 1 light: the veil colour. |
| `blur_scale` | Blur scale | Appearance | 0 | 3 | lin | Multiplies the blur from Appearance; 0 skips the blur passes. |
| `veil_scale` | Veil scale | Appearance | 0 | 3 | lin | Multiplies the veil amount from Appearance. |
| `saturation` | Saturation | Appearance | 0 | 2 | lin | 1 = unchanged. |
| `lens_depth_rel` | Lens band (x size) | Lens | 0.05 | 0.5 | lin | Width of the bending band, fraction of the shorter side. |
| `lens_disp_rel` | Lens travel (x size) | Lens | 0 | 0.8 | lin | How far the lookup moves inward at the edge. |
| `lens_height_px` | Lens height (px) | Lens | 1 | 200 | lin | unchanged |
| `f0` | Fresnel f0 | Lens | 0 | 0.2 | lin | unchanged |
| `fresnel` | Fresnel gain | Lens | 0 | 1.5 | lin | unchanged; default 0 |
| `dispersion` | Dispersion spread | Lens | 0 | 0.05 | lin | default 0 |
| `chroma_max` | Chroma at ultra-clear | Lens | 0 | 0.05 | lin | Red/blue travel split; fades to 0 at appearance 0.5. |
| `rim_width_px` | Hairline width (px) | Edge light | 0.5 | 6 | lin | Gaussian width of the bright edge. |
| `rim_peak` | Hairline brightness | Edge light | 0 | 1.5 | lin | Added at the edge where it faces the light. |
| `rim_back` | Bottom hairline | Edge light | 0 | 1.5 | lin | Edge facing away from the light, relative to the top. |
| `rim_power` | Hairline falloff by angle | Edge light | 0.5 | 8 | log | 2 = disc measurement; higher keeps the light on the top and bottom. |
| `glow_rel` | Glow width (x size) | Edge light | 0 | 0.2 | lin | |
| `glow_top` | Glow top | Edge light | 0 | 0.3 | lin | |
| `glow_bottom` | Glow bottom | Edge light | 0 | 0.3 | lin | |
| `spill` | Colour spill | Edge light | 0 | 0.5 | lin | Optional, off by default. |
| `spill_dist_px` | Spill distance (px) | Edge light | 0 | 16 | lin | |
| `edge_dark` | Dark edge | Dark edge | 0 | 1 | lin | macOS 27 darkened outline. |
| `dark_width_px` | Dark edge width (px) | Dark edge | 0.3 | 4 | lin | |
| `dark_offset_px` | Dark edge inset (px) | Dark edge | -1 | 2 | lin | Centre of the line, px inside the silhouette. |
| `shadow_opacity` | Shadow | Shadow | 0 | 0.4 | lin | |
| `shadow_radius_rel` | Shadow softness (x size) | Shadow | 0 | 0.3 | lin | Grows the draw margin. |
| `shadow_offset_rel` | Shadow offset (x size) | Shadow | -0.1 | 0.1 | lin | Positive = down. |
| `shadow_light_cut` | Less shadow over light | Shadow | 0 | 1 | lin | |
| `light_azimuth_deg` | Light azimuth (deg) | Light | 0 | 360 | lin | default 270 (up) |

Removed from the table: `rim_falloff`, `rim_intensity`, `edge_highlight`, `rim_strength`, `spec_strength`,
`spec_power`, `spec_back`, `light_elevation_deg`, `blur_sigma_px`, `lens_depth_px`. The "blur half-res" checkbox
becomes a read-only line with the resolved sigma and decimation. Shape and Reference groups are unchanged; `margin_px`
keeps its slider as the minimum. Tests to update: `light_angles_round_trip` (azimuth 270), `partial_file_keeps_defaults`
(`lens_depth_rel` 0.24); add one that `resolve()` gives sigma 1.5 / 3 / 40 at appearance 0 / 0.5 / 1 on 400x160.

## Cost budget

Today [README, M]: glass pass 2.2 µs (400x160, draw rect 408x168), blur H 2.6 + V 2.3 at sigma 2 full-res.

| item | estimate | note |
|---|---|---|
| draw rect 436x196 (margin 18) | +25 % pixels | outside pixels: one SDF, two exp, one fetch only within the shadow reach |
| inside ALU | +2 exp, +2 pow, +1 SDF | small next to the fetches |
| fetches inside | 1 at appearance >= 0.5 (today 3), 3 at ultra-clear | |
| glass pass, default | 2.5 to 3.2 µs [G] | budget: <= 4.4 µs (2x) |
| blur, default (sigma 3, full-res) | 6.3 µs [M, bench row "appearance 0.5": H 3.3 + V 3.0] | today 4.9 µs |
| blur, ultra-clear (sigma 1.5, full-res) | about 4.9 µs [G] | |
| blur, fully tinted (sigma 40, eighth-res, pad 128 px) | 3 to 6 µs [G]; measured 11 µs (3 passes, README) | small passes, fixed-cost dominated |
| frame total, default | about 9 µs | today 7.2 µs; within 2x |

Measure with `cargo run -- --bench --no-render`; add rows for appearance 0, 0.5 and 1 (see the checks).

## Fit with `glass-layers.md`

- `shape.w` is left free for the layer doc's glass opacity.
- The CLI PNGs change on purpose. The layer packages check SHA-256 hashes of `out/*/*.png` against a baseline. Run the
  look packages either before the layer baseline is taken or after layer package 4, and in both cases re-take the
  baseline right after each look package and say so in its report.
- Footprints: bounds come from `draw_rect`, which now includes the resolved margin, so the planner needs no change.
  The blur pad must follow `decimation` (today "rounded up to the half-res scale"). With the blur off, the new lookups
  move inward (no growth); spill reads up to `spill_dist_px` outside the shape, inside the margin.
- Layer validity (test 16): film pixels are `(0, 0, 0, a)`, valid premultiplied.
- Content above the glass is drawn sharp, after the glass, by the scene. The look needs nothing from the scene except
  the glyph colours below.

## Content on glass (note for the layer and UI work)

- App icons: draw unchanged, full colour, no vibrancy. [M: D-*]
- Monochrome glyphs and text: solid colours from the scheme, not blended effects. Light scheme near black (L <= 30),
  dark scheme near white (L >= 235); secondary text at about 60 % opacity. [M: PH, WI; opacity G]
- Contrast: check glyph vs glass interior at the 5th and 95th percentile of the glass luma. With the light veil over a
  dark wallpaper the glass sits near 0.25 luma, where black text fails 4.5:1. Apple avoids this by flipping small
  elements to the dark scheme over dark content. So a top bar with text needs the scheme to follow its backdrop
  (open question 2); a dock with icons only does not.
- No refraction, blur or edge light on content; no drop shadow under glyphs (none seen).

## Acceptance checks (headless)

All from `spikes/glass-shader`, `cargo run` (foreground, timeout 300000 ms for a first build, 900000 otherwise; no
`--release`). Each check prints PASS / FAIL with the measured value and the band; the run exits 1 on any FAIL.

### A. Edge profile on `lighting-flat`

Extend `print_edge_profiles`: values relative to the glass centre level (inside rows) and as a ratio of the backdrop
(outside rows), k from -16 to 16, at appearance 0.5, light scheme. Targets come from the dock (D-D) unless noted:

| where | k | target | band |
|---|---|---|---|
| top middle | 0 / 1 / 2 | +74 / +41 / +12 | [+55, +95] / [+25, +55] / [+4, +22] |
| top middle | 4 / 15 | +5 / 0 | [+2, +12] / [-2, +3] |
| bottom middle | 0 / 1 | +76 / +43 | [+55, +95] / [+25, +55] |
| bottom middle | 3..6 | +12 .. +6 | [+4, +16], and >= top at the same k |
| left and right middle | 0 / 1 / 2 | x0.45 .. x0.85 / x0.86 / x0.97 (D-D, WI, PH) | [0.40, 0.85] / [0.75, 1.0] / [0.95, 1.02] |
| arc at 45° | 0 | between the side and the top values | |
| sides, outside | -1 | x0.75 .. x0.80 (H-LT) | [0.70, 0.95] |
| below, outside | -3 / -8 / -16 | about -4 % / -2.5 % / 0 | [0.90, 0.98] / [0.94, 0.995] / [0.985, 1.0] |
| above, outside | -3 / -12 | about -2.5 % / 0 | [0.94, 1.0] / [0.985, 1.0] |

Expected with the defaults (worked by hand from the formulas, flat G = 122, body = 145): top +74 / +44 / +18 / +7;
bottom +73 / +47 / +23 / +11; sides x0.50 / x0.82 / x0.99. The bands allow for that.

### B. Adaptivity backdrops (new in `backdrop.rs`)

Procedural, no images:

- `flat-dark`: (28, 30, 36), L about 0.12 (the preview's dark test card).
- `flat-light`: (228, 230, 232), L about 0.90 (the light test card).
- `night` (dark wallpaper, 1920x1080): vertical gradient (10, 12, 24) at the top to (40, 30, 60) at the bottom; a soft
  violet blob (Gaussian, radius 300 px, (90, 60, 140), 50 % at the centre) offset from the glass; 600 seeded "stars"
  of 1 to 2 px, value 180 to 255; two thin diagonal light streaks crossing the glass position (to see refraction).
- `daylight` (light wallpaper): top half a sky gradient (110, 165, 225) to (230, 238, 245), bottom half sand (226, 212,
  182) with low-amplitude noise (+-8); a horizon line at y = 0.5 h crossing the glass; three dark diagonal 6 px lines
  (driftwood) under the glass.

Checks (mean luma of the glass centre region, the inner 50 % of the shape; appearance 0.5):

| backdrop | scheme | target | band |
|---|---|---|---|
| flat-dark (31) | light | lighter, as the dock (+27 at L 65) | [50, 80] |
| flat-light (230) | light | lighter (H-LT +17 at 198) | [231, 245] |
| night | light | lift over the backdrop mean under the glass | [+15, +45] |
| daylight | light | lift | [+3, +25]; saturation ratio glass / backdrop in [0.55, 0.9] (H-LT 0.74) |
| flat-light | dark | darker | [195, 225] |
| flat-dark | dark | about the same | [28, 45] |

### C. Appearance sweep

`cargo run -- --appearance-sweep` renders `pattern`, `wallpaper` and `night` at appearance 0, 0.5 and 1 into
`out/<backdrop>/appearance-{0,50,100}.png` and also writes the raw backdrop crop. For the rows top + 6 .. top + 26 of
the glass, x over its straight part, compare band contrast (the method of `bands.py`) with the same rows of the
backdrop:

| appearance | mid band (5..25 px) ratio | coarse band (25..121 px) ratio | D-* value |
|---|---|---|---|
| 0 | >= 0.55 | >= 0.6 | 0.66 / 0.76 |
| 0.5 | 0.2 .. 0.5 | 0.45 .. 0.9 | 0.33 / 0.67 |
| 1 | <= 0.12 | <= 0.3 | 0.07 / 0.17 |

Two rules keep the check honest on any backdrop (2026-12-04):

- **n/a rows.** A ratio is only meaningful against backdrop structure. When the backdrop's own band std in the measured
  rows is below 1 level (the `wallpaper` backdrop: 0.20 mid, 0.27 coarse), the row is at the 8-bit noise floor and prints
  `n/a (backdrop band std < 1 level)`. It counts neither as PASS nor as FAIL. The summary line reports the number of n/a
  rows.
- **Mean-luma spread.** The mean luma over the glass may differ between the three appearances by at most 10 levels
  (D-*: 94.4 / 94.2 / 91.5) plus the shift an ideal CPU Gaussian blur at sigma 40 (the tinted sigma) gives the mean of
  the same backdrop rows: `10 + |blurred mean - plain mean|`. A blur pulls in whatever lies outside the strip (the
  pattern's band mean moves by -15.6 with no veil involved), so the plain 10 punished the backdrop, not the look. The
  check prints both numbers.

Result with the new default (pattern / wallpaper / night): mid band at 0.5 is 0.235 / n/a / 0.300, spread 19.2 / 8.2 /
5.5 against limits 25.6 / 12.1 / 10.7.

### D. Layer and existing checks

Unchanged and still required: layer over backdrop vs composite max 0 levels, "pixels changed outside the draw rect" 0
(the draw rect is now larger), no `rgb > alpha`, no dirty transparent pixel, blur vs CPU Gaussian within 1.1 levels
at decimation 1 and the README's error figures at 2 and 4, 0 wgpu validation errors.

### E. Cost

`cargo run -- --bench --no-render` with three new rows (appearance 0, 0.5, 1): glass pass <= 4.4 µs at 400x160 at
every appearance; record blur H / V. Fail above 4.4 µs.

### F. Contact sheet vs the references (by eye, local only)

The references stay in the scratchpad. After a change:

```text
$SP = "C:\Users\OBNOXI~1\AppData\Local\Temp\claude\51ba222487017a02\1db49140-543d-4a71-8044-a46f4000749d\scratchpad"
cd E:\project\desktop-but-better\spikes\glass-shader
cargo run -- --out "$SP\ours-new"
python -I "$SP\tools\sheet.py" "$SP\crops\sheet-new.png" 3 110 178 `
  "$SP\ours-new\wallpaper\final.png" 750 451 "$SP\ours-new\pattern\final.png" 750 451 `
  "$SP\ours-new\lighting-flat\final.png" 750 451 `
  "$SP\refs\m27-dock-ultraclear.png" 0 0 "$SP\refs\m27-dock-default.png" 0 0 "$SP\refs\m27-dock-tinted.png" 0 0
```

Our glass spans x 760..1159, y 460..619 on the 1920x1080 backdrops, so the crop at (750, 451) frames its left end
the way (0, 0) frames the dock's. Reference crops to compare against, in `<SP>\crops\`:

| file | look at |
|---|---|
| `dock-ultraclear-leftend-4x.png`, `dock-default-leftend-4x.png`, `dock-tinted-leftend-4x.png` | hairlines, dark side line, lens band, blur per slider position |
| `dock-3modes-mid-2x.png` | right end of the dock, three modes stacked: blur and tint steps |
| `dock-rightcap-ultra-default-3x.png` | lens band at a cap, fringes at ultra-clear |
| `hig-over-dark-top-6x.png`, `hig-over-dark-bottom-6x.png`, `hig-over-light-right-6x.png` | top vs bottom vs side hairline, dark ring outside |
| `widgets-topleft-4x.png`, `widgets-bottomleft-4x.png` | macOS 27 dark side line with bright top and bottom |
| `photos-27-zoom-3x.png`, `photos-26-zoom-3x.png` | small controls, 27 vs 26 |
| `music-leftcap-4x.png`, `music-tilegap-4x.png` | heavy diffusion; no shadow over white |
| `cc-tiles-2x.png`, `hig-clear-left-3x.png` | lensing over streaks (26), clear variant |
| `sheet-leftend-ours-vs-dock-3x.png` | the "before" sheet |

## Build plan

One coding brief per step. Each ends with `cargo test` and `cargo clippy` once (iterate with `cargo check`), the
shared `target/`, no `--release`, and the PNG-hash note of "Fit with glass-layers.md".

| step | files | content | done when |
|---|---|---|---|
| LK1 Params | `params.rs`, `glass.rs`, `main.rs` (`--set` names only) | new fields, `resolve()`, `Resolved`, `needs_rebuild` on resolved values, the margin rule; still packs the old 144-byte layout (old shader, old look) | `cargo check`; unit tests for `resolve()` (sigma 1.5 / 6 / 40, margin 18) |
| LK2 Shader and layout | `glass.wgsl`, `params.rs` (`pack`), `glass.rs` (208-byte buffer) | the 13-vec4 layout and the fragment of "Design": edge light, dark line and film, veil, lens travel, chroma with the 1-fetch path, shadow, spill; shader header updated (what changed, link here) | `cargo run` exits 0; checks A and D pass |
| LK3 Blur decimation | `blur.rs`, `glass.rs`, `bench.rs`, `render.rs` (self-test) | `blur_decimation` 1 / 2 / 4 and automatic; pad = radius x decimation; bench rows for appearance 0 / 0.5 / 1 | blur self-test passes at each factor; check E passes |
| LK4 Backdrops and checks | `backdrop.rs`, `main.rs`, `render.rs` | `flat-dark`, `flat-light`, `night`, `daylight`; `--appearance-sweep`; checks A, B, C as PASS / FAIL lines; exit 1 on FAIL | checks A to E pass; contact sheet F made and looked at |
| LK5 Preview | `glass-preview/src/settings.rs`, `panel.rs`, `gfx.rs` (rebuild rule), `README.md` | the table above, version 2, read-only sigma line, stage size vs sigma (per the owner's answer) | preview unit tests pass; idle CPU still 0.0 ms over 10 s; one manual look per group |
| LK6 Docs | `glass-shader/README.md`, `diagnose.rs` | parameter table, new edge-profile and bench tables, CPU replica of the new edge model (or drop the old specular tables) | README numbers match a fresh run |

The uniform layout and the shader must change in the same step (LK2); LK1 is safe on its own because it keeps the old
packing.

## What is a guess

- 2 px per point for the dock images; the HIG discs being representative of macOS 27 (they are iOS 26).
- Veil: light fit on two points; dark scheme on one iOS point; veil at the slider ends (0.22, 0.27); saturation 1.0.
- Blur: +-50 % on every sigma; the in-between appearance values.
- Lens travel 0.35 h (counted pebbles); the fold.
- Dispersion: the D-U fringes might be wallpaper colour; `chroma_max` 0.015 is a taste value.
- Shadow numbers: the measured darkening is the same size as the wallpaper's own gradient.
- Spill: not observed in a clean pair.
- Hairline peaks: +-15 levels from compression.

## Risks

- **Over-fitting one wallpaper.** The dock numbers come from one warm, mid-dark wallpaper. Checks B and C use other
  backdrops with bands, not exact values.
- **Blur reach at the tinted end** in the preview and in phase 2 capture (120 px beyond the rect at sigma 40).
- **Corner radius below the lens band** shows creases on the diagonals.
- **Bigger draw rect** (margin 18): the preview window must hold glass + margin; its 48 px stage does.
- **Scheme flicker** if the app flips the scheme on a noisy luma without hysteresis.

## Default mode (option B): static overlay

Owner decision 7. Option B of `glass-rendering-options.md` (Windows.UI.Composition host backdrop brush with an effect
graph) is the default mode. It has no displacement and no custom shader, so the look of this document is split in
two: what DWM's effect graph can do to the backdrop, and a static overlay that our own content layer draws over it.
Legend here: **[U]** unverified (as in `glass-rendering-options.md`), **[C]** computed by hand from the formulas of this
document (check A numbers: G 122 flat backdrop, body 0.569).

### What maps to the effect graph (DWM does it, no app cost)

| term of the look | in option B | how |
|---|---|---|
| Blur per appearance | yes | Gaussian blur of the host backdrop brush, sigma 1.5 / 3 / 40 px at 160 px tall, relative to the size (section 4). [U: the blur effect's strength unit and its limit at sigma 40; `glass-rendering-options.md` also flags it unchecked] |
| Saturation | yes | saturate effect [V: in the composition effect list]. Default 1 = leave it out. |
| Veil, constant part `a * base` | yes | colour source blended over the blur at opacity `a` (0.22 / 0.25 / 0.27), colour from the scheme. |
| Veil, luma part `a * slope * luma(B)` | yes, as a guess | the veil `mix(B, V, a)` with `V = base + slope * luma(B)` is linear in `B` and `luma(B)`: `(1 - a) * B + a * slope * grayscale(B) + a * base`, an arithmetic composite of the blur and its grayscale (both are in the effect list [V]). [U: the same blur node feeding both inputs, and the arithmetic result not being clamped between nodes] What is lost is the `saturate` on `V`, which clips above luma 0.77: [C] up to about 6 levels too dark over near-white backdrops, nothing elsewhere. |
| Scheme, appearance, opacity | yes | effect parameters and visual opacity; a scheme cross-fade animates the veil constants. [U: which properties are animatable without rebuilding the graph] |
| **Lens** (inward displacement) | **no** | no displacement effect in composition [V: Win2D marks `DisplacementMapEffect` "not Windows.UI.Composition"]. A stepped magnification of edge bands is the only approximation (option B in the options note) and is out of scope here. |
| **Chroma** (ultra-clear fringes) | **no** | needs per-channel displacement. Ultra-clear in B is a sigma 1.5 blur with no fringes, which is also the default look (chroma is 0 from appearance 0.5). |
| **Shadow light cut** | **no** | the shadow's weaker alpha over bright backdrops needs the backdrop's luma at the pixel; a static overlay cannot see it. Ship one alpha per scheme (about x0.65 of the shader's 0.05 on the light scheme, x1 on the dark one) or none. [U: taste value] |
| Spill | no | off by default anyway. |

### What the overlay holds

Everything that does not depend on the backdrop's pixels, drawn by our content layer as one premultiplied texture in
a sprite above the backdrop visual (so it is an ordinary visual: it shows in screenshots and recordings):

- **Film outside the silhouette**: the dark line and the drop shadow, `(0, 0, 0, film)`, exactly as in Layer mode.
  The window must be the glass plus the margin (18 px at 160 px tall, about 9 px for a 79 px dock), and the backdrop
  visual must be clipped to the rounded rectangle, so the margin shows the desktop through the film. [U: a geometric
  clip or mask brush on the host backdrop visual, and its edge anti-aliasing; the film covers the edge pixel anyway]
- **Dark line inside** (`edge_dark`, `dark_width_px`, `dark_offset_px`): black at alpha `dark` over the DWM body. Exact
  on the sides, where no light covers it: `body * (1 - dark)`, the shader's own formula.
- **Hairlines and inner glow**, top and bottom: white at a computed alpha. The shader adds `L` (core + glow) to the
  body, which a premultiplied pixel `(C, alpha)` over the DWM body `b` reproduces as `out = C + b * (1 - alpha)`. Pick
  the single white (or black) layer that gives the shader's result at a reference body `b0`:

  ```text
  L     = core * rim_peak * (up + rim_back * down) + glow * (glow_top * up + glow_bottom * down)
  alpha = (L - b0 * dark) / (1 - b0)        white, premultiplied colour = alpha     where this is > 0
  alpha = dark - L / b0                     black, premultiplied colour = 0          otherwise
  ```

  Worked [C] at `b0` = 0.569 (the check A grey), top edge: k = 0 (`dark` 0.5, `L` 0.572): white at alpha 0.67, result
  0.857 (shader 218 / 255 = 0.855); k = 1 (`dark` 0.18, `L` 0.276): white 0.40, result 0.740 (shader 0.741); k = 2
  (`L` 0.077): white 0.17, result 0.641 (shader 0.639). Sides, k = 0: black 0.5, exact. `b0` is the typical body of the
  scheme: the veil mix at luma 0.35 for the light scheme (0.46), at luma 0.1 for the dark one (0.12). [U: taste]
- Over a body `b` other than `b0` the overlay is off by `(b - b0) * (dark - alpha)` [C]: 0 on the sides and in the
  shadow; on the top edge up to about 22 levels at k = 1 for a body 0.4 away from `b0` (11 for 0.2; 17 at k = 0, 16 at
  k = 2), under 5 from k = 4 on. Two reasons to accept it: a white layer is how the measured hairline behaves (H-DK +97 over L 28 and H-LT +25 over
  L 198 are the same white alpha 0.43 of the room left, `alpha * (255 - L)`; the shader's additive term over light
  bodies is the one that deviates), and nothing in it needs the GPU while idle.

### How the overlay would be produced

Once per change of size, DPI scale, scheme or appearance (the last two only move `b0`), not per frame:

1. Run the glass pass of `spikes/glass-shader` in Layer mode (`glass-layers.md`; its output is already a premultiplied
   texture with the film as `(0, 0, 0, a)`) with refraction off (`lens_disp_rel` 0, `chroma_max` 0), blur off
   (`blur_scale` 0), `veil_scale` 0 and a transparent backdrop. As it stands, the pass writes the body inside the shape
   with alpha 1, so this step needs one small shader variant, an overlay output that skips the body and writes
   `(C, alpha)` from the two formulas above. [U: the variant is not built; the formulas are the shader's own `dark`,
   `core`, `glow`, `up`, `down` terms, so `diagnose::flat_composite` in the spike (the CPU replica of the fragment) can
   check it on grey backdrops]
2. Keep the result as the overlay texture (an `ID3D11Texture2D` or composition surface under the sprite). One glass
   pass is 2.5 µs at 400x160 (README of the spike); the readback or the shared-surface copy, not the pass, is the cost
   to measure. [U]
3. Hairline widths follow the DPI rule of section 9 (`monitor_scale / 2`, floor 0.7 px); the other terms are relative
   to the size.

### Open points before building it

- The arithmetic-composite veil and the blur limit at sigma 40 (the two [U] rows above): prototype first, with the
  graph reading the same blur node twice.
- A clip or mask for the rounded backdrop visual, and where the 1 px silhouette is anti-aliased.
- What to show when "Transparency effects" is off or on battery saver (the options note: a plain translucent tint): the
  overlay still works, with `b0` taken from the tint.
- Acceptance, once built: overlay over a flat DWM-style body of the scheme's `b0` against the shader's Layer output on
  the same grey: 0 levels on the sides and outside, within 2 levels on the hairlines; over `b0 +- 0.4`, within the
  22 levels above.

## Owner decisions (2026-12-04)

1. **Target size: macOS-like.** Dock 79 px tall and top bar 37 px tall at 100 % scale. The 400x160 test glass is the
   dock at about 200 %. Size-relative terms follow from min(w, h); hairlines follow the DPI rule of "Size and DPI".
2. **Scheme: adapt to the backdrop, with an override.** Setting `scheme_mode` = auto | light | dark, default auto. Auto
   takes the mean luma of the captured rect on the CPU when the backdrop changes, with hysteresis 0.45 / 0.55 and a
   0.25 s cross-fade of `scheme`. Light and dark pin it.
3. **Appearance: full 0..1 slider for users**, default 0.5. The capture margin grows to cover the blur reach
   (about `3 * sigma_px + margin`, 120 px on a 160 px bar at the tinted end) instead of capping sigma.
4. **Darkened edge: on by default** (`edge_dark` 0.5).
5. **Dispersion: only toward ultra-clear** (`chroma` fades to 0 at appearance 0.5, `dispersion` default 0).
6. **Content-adaptive extras: skipped for v1** (more diffusion over busy content, a stronger shadow over text).
7. **Default mode (option B, DWM): write the note.** The hairlines, dark line and shadow become a static overlay
   drawn by our content layer over DWM's backdrop; blur, veil and saturation map to the composition effect graph.
8. **Credits: add the line** to `CREDITS.md`: look values measured from public screenshots (9to5Mac, MacStories,
   MacRumors, Apple HIG and Newsroom); no image is shipped.

Also from `glass-layers.md` owner decision 2: glass opacity goes in `shape.w` in LK2, default 1.0. It multiplies the
whole premultiplied output (glass and film).

## Former open questions (answered above)

1. **Target size.** Is 400x160 the dock at 200 %? What dock and top-bar heights at 100 % should the defaults assume?
   (Size-relative terms follow automatically; hairlines need the DPI rule of "Size and DPI".)
2. **Scheme.** Follow the Windows app light/dark mode, or follow the backdrop like Apple's small elements (mean luma of
   the captured rect, computed on the CPU when the snapshot changes, with hysteresis 0.45 / 0.55 and a 0.25 s cross-fade
   of `scheme`)? The top bar with text needs the second for contrast.
3. **Appearance for users.** Expose the 0..1 slider (default 0.5) in the product, or fix the default? The fully tinted
   end needs the quarter-resolution blur and a capture margin of about 3 sigma (120 px on a 160 px bar).
4. **Darkened edge.** It is what makes it macOS 27 rather than 26. Keep it on by default?
5. **Dispersion** only at the ultra-clear end, as proposed, or never?
6. **Content-adaptive extras** Apple describes but this spec leaves out: more diffusion over busy content, a stronger
   shadow over text. Skip for v1?
7. **Default mode (option B, DWM).** It cannot lens or vary the blur per pixel, but three parts of this look do not
   depend on the backdrop and can be a static overlay drawn by our own content layer: the edge hairlines (white at
   the computed alpha), the dark line and the shadow (black film). Blur, veil and saturation map to the composition
   effect graph. Should a note for B be written next?
8. **Credits.** Add a line to `CREDITS.md` ("Look values measured from public screenshots: 9to5Mac, MacStories,
   MacRumors, Apple HIG and Newsroom; no image is shipped")?
