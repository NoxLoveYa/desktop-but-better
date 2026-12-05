# Glass layers: a z-ordered scene for the Liquid Glass renderer

> **Layout note (2026-12-04):** the code moved. `spikes/glass-shader` is now the library `crates/dbb-glass` (renderer, shaders, tests) and the CLI `tools/glass-lab`; `spikes/glass-preview` is `tools/glass-preview`. This design record keeps the old paths and the crate name `glass-shader`. See `docs/code-structure.md`.

Status: design, 2026-12-04. Nothing in it is built yet. Scope: the `glass-shader` library
(`spikes/glass-shader`) and a demo in `spikes/glass-preview`. The future shell uses the same library API.

Legend: **[M]** measured (number from a README of this repo), **[E]** estimate, to be measured by the bench in
work package 4.

## Recommendation

Add a scene of z-ordered items to the library, rendered by a small planner that works out dependencies:

- A glass item with **nothing below it** in the area it reads (its *footprint*) reads the backdrop texture, exactly as
  today. It costs nothing extra and needs no copy. This is the common case: a dock panel with icons on top of it.
- A glass item with **something below it** in its footprint (a glass button on a glass bar) reads the *composite so
  far*. In Composite mode that composite is the target itself. In Layer mode it is a shared, lazily allocated work
  texture `W`: the backdrop and the items below, drawn there too. Its blur passes run at its place in the z order, so
  they see exactly the items below it.
- Content items (rounded rects with a solid or gradient fill, optionally textured with an image) are drawn with
  premultiplied src-over, in z order, in the same render pass as the glass when nothing forces a split.
- `glass.wgsl`, `blur.wgsl`, `GlassRenderer`, `BlurChain` and every existing CLI code path stay unchanged. The CLI
  PNGs stay byte-identical by construction. A new test also proves that a one-glass scene gives byte-identical output
  in both modes.

A one-glass scene therefore runs today's three passes. The dock demo (panel, 4 icons and a label above it) runs the
same three passes plus five small draws. Adding a glass button above the icons adds three passes and about 3 to 5 µs
[E].

## Requirements and constraints

From the brief (decided, not reopened):

1. A scene is a list of items, each with an integer `z`. Drawing goes in ascending `z`.
2. A glass item refracts and blurs everything below it: the desktop backdrop and every item with a lower `z`, glass
   included. Items with a higher `z` are drawn over it, sharp and not refracted.
3. Content kinds for now: a solid or gradient rounded rect, a textured quad (an RGBA image such as an icon), and a hook
   for text or egui later. Keep the kinds minimal and extensible.
4. The scene lives in the `glass-shader` library, shared by the preview and the future shell.
5. Composite mode (src-over onto a backdrop image) and Layer mode (a transparent texture for a DirectComposition swap
   chain) both keep working.
6. The existing CLI PNG outputs for a single glass with no content stay byte-identical.
7. Event-driven: no work per frame when nothing changes.

From the repo:

8. `AGENTS.md`: clean room (this design uses only the repo's own code, wgpu and Microsoft docs), performance first
   (no polling, near-zero idle CPU, measure before and after), `cargo check` to iterate, no `--release`, the shared
   `target/`.
9. wgpu 30.0.2. Every intermediate target is `Rgba8Unorm` (`gpu::FORMAT`), in gamma space, premultiplied. The preview
   backdrop is `Bgra8Unorm`, so a texture copy from the backdrop to an `Rgba8Unorm` texture is not allowed (copies
   must keep the format). Use a draw instead.
10. wgpu validation, checked in `wgpu-core` 30.0.1 `command/render.rs`: a **scissor** rect must lie inside the target.
    A **viewport** may lie outside it, up to twice the maximum texture size. A pass may not sample a texture it
    renders to.
11. The glass shader reads only `.rgb` of its source and ignores source alpha. Captures may carry alpha 0.
12. `GlassRenderer` builds its blur chain from the backdrop over the draw rect. Blur reads go `pad` rows above and
    below, and up to `radius + 1` px left and right (bilinear taps). `pad` is the kernel radius rounded up to the
    scale.
13. The preview draws into the swap chain of a `WS_EX_NOREDIRECTIONBITMAP` window: Layer semantics. The canvas (the
    captured backdrop) is the window rect, 1:1 with the target. It already uses the blend pipeline over a transparent
    or test-card clear.
14. Swap-chain buffers are not preserved between presents, so each presented frame redraws the whole scene. That is
    cheap (µs), and no damage tracking is needed now.

## Semantics, made precise

- **Coordinates**: canvas pixels. The canvas is the backdrop texture `B`: the CLI backdrop image, or the preview's
  captured window rect. Glass items are placed by an integer centre, as today (`GlassParams::draw_rect`). Content
  items take an `f32` rect, and its edges are anti-aliased by the shader.
- **Order**: ascending `(z, seq)`. `seq` is a counter assigned at insert. `set_z` keeps it, so items with equal `z` draw
  in insertion order, and a glass item sees an equal-`z` item inserted before it as "below". Give glass items distinct
  `z` values. The doc comment says so.
- **Excluded from the order**: items that are not visible, and content items with opacity 0. They draw nothing and
  cause no dependency.
- **Bounds** (used for dependencies and scissors): for glass, the draw rect. For a quad, `floor(x)..ceil(x + w)` by
  `floor(y)..ceil(y + h)`. Coverage is `saturate(0.5 - d)`, so no pixel outside that box is touched. Custom items
  report their own bounds.
- **Placement rules**: a glass draw rect must lie fully inside the canvas, which is the refraction source. `prepare`
  returns `SceneError::GlassOutsideCanvas` instead of letting wgpu fail. Content items may extend past the canvas or
  the target, and the scissor clips them.
- **What "below" means**: everything below, composited. Two glass items at different `z` that overlap: the upper one
  refracts the lower one, which already refracted the desktop. This is the same model as CSS `backdrop-filter` in a
  stacking context (a public spec, cited only as background, not a borrowed implementation).

## Data model

```rust
// glass-shader/src/layers.rs (sketch, not final code)

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ItemId(u32);            // never reused within a scene
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImageId { scene: u32, index: u32 }  // valid in the scene that made it only

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RectF { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

/// Colours are straight alpha, gamma space, 0..1; packed premultiplied.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fill {
    Solid([f32; 4]),
    /// Linear gradient; `start` / `end` in item-local pixels.
    Linear { from: [f32; 4], to: [f32; 4], start: [f32; 2], end: [f32; 2] },
}

/// The one content kind: a rounded rect, filled, optionally textured.
/// Pixel = image texel (white when `image` is None) * fill * coverage * opacity.
#[derive(Clone, PartialEq, Debug)]
pub struct Quad {
    pub rect: RectF,
    pub corner_radius_px: f32,     // also clips the image (rounded icons)
    pub fill: Fill,                // Solid(white) for an untinted image
    pub image: Option<ImageId>,
    pub opacity: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct GlassItem { pub centre: [i32; 2], pub params: GlassParams }

pub enum ItemKind {
    Glass(GlassItem),
    Quad(Quad),
    /// Extension hook (text, egui). See "Custom items".
    Custom(Box<dyn CustomPaint>),
}

struct Item {
    id: ItemId,
    z: i32,
    seq: u64,
    visible: bool,
    kind: ItemKind,
    gpu: ItemGpu,        // per-kind GPU state, see below
    dirty: ItemDirty,    // { uniforms: bool, resources: bool }
}
```

`Quad` with `image: None` is the solid or gradient rect. With `image: Some(..)` it is the textured quad. A tint, a
rounded clip and opacity come free. One kind, one shader, and a new look is a new `Fill` variant.

Storage: a `Vec<Item>` in insertion order, looked up by id with a linear search. A dock has fewer than about 64
items, so this takes nanoseconds and needs no map. The sorted order is kept in the plan and rebuilt only when it is
dirty.

Images: `Scene::add_image(gpu, rgba, w, h, Alpha::Straight | Alpha::Premultiplied) -> ImageId` uploads once into an
`Rgba8Unorm` texture, premultiplying on the CPU if needed, and keeps its view. There are no mipmaps: supply icons at
about the drawn size (see the risks). `remove_image` frees the texture. Removing an image still in use is an error.

### Dirty tracking

Every setter compares the new value with the old one and does nothing when they are equal. That guards against the
egui "changed every frame" trap that the preview README describes. Three levels:

| change | marks | `prepare` does |
| --- | --- | --- |
| backdrop pixels uploaded into the same texture (`backdrop_changed`) | frame | nothing; the next `encode` reads the new pixels |
| glass look values only (`needs_rebuild` is false), quad fill, opacity > 0 to opacity > 0, image swap | item uniforms, frame | one `write_buffer` per destination of that item (quad image swap: a new bind group) |
| `z`, visibility, insert, remove, opacity to or from 0, a move or resize of any item, glass `needs_rebuild`, the layer target, a new backdrop or composite texture | plan, frame | re-plan (sort, dependencies, work region), (re)build what changed: blur chains, snapshot textures, `W`, bind groups; write the uniforms of the affected items |

`prepare(&mut self, gpu) -> Result<bool, SceneError>` returns `true` when a frame must be drawn and clears the flags.
When it returns `false` the caller draws nothing. `encode` is `&self`: it records the planned passes and allocates
nothing. `Scene::stats()` reports what the last `prepare` did (re-planned, buffers written, textures created). Tests
use it to prove that nothing happens when nothing changed.

## Render graph per frame

### Terms

| name | what | owner |
| --- | --- | --- |
| `B` | backdrop texture, canvas-sized (any 8-bit format) | caller |
| `T` | Composite target: canvas-sized, `FORMAT`, holds the backdrop on entry (as `render::composite` does today) | caller, registered with the scene |
| `L` | Layer target: transparent, `FORMAT`, any size, at canvas position `origin` (swap chain, or the CLI's layer texture) | caller |
| `W` | work texture (Layer mode only): canvas-sized, `FORMAT`, allocated on the first dependent glass, kept afterwards | scene |
| `K` | "composite so far": `T` in Composite mode, `W` in Layer mode | |
| `S(g)` | snapshot of `K` over the footprint of glass `g` (only for an unblurred dependent glass) | scene |
| footprint `fp(g)` | canvas rect that glass `g` can read from its source | |
| dependent glass | a glass with an earlier item (in `(z, seq)` order) whose bounds intersect `fp(g)` | |
| `D` | work region: bounding rect of the footprints of all dependent glass items, clamped to the canvas | |

### Footprint

- Blur on: `fp = draw_rect` grown by `Resolved::blur_reach_px() + 1` on every side, clamped to the canvas. The reach is
  `pad` (the kernel radius in decimated px times the decimation: 128 at sigma 40), the rows and columns the chain
  rounds its region up by to a multiple of the decimation (the draw size modulo it, 4 at 436x196 and decimation 8),
  and 1 px of safety; the footprint adds one more. `blur::source_reads` is what the chain reads and `tests/blur.rs`
  checks it against the GPU. The glass itself reads only the blur output, which covers the draw rect.
- Blur off: the glass samples its source directly, with refraction lookups of up to `|position| * (1 + dispersion)`
  from the centre. So `fp = draw_rect` grown by `ceil(dispersion * half_diagonal) + 2`. At the preview's maximum
  dispersion of 0.05 on a 400x160 glass, that is 13 px.

Where a footprint is clamped at a canvas edge, the clamp-to-edge sampler gives the same values from `B`, `T`, `W` or a
snapshot.

### Why Layer mode is right: src-over is associative

The screen shows `L` over the desktop (DWM, premultiplied). Take a pixel where a glass `g` of coverage `c` lies over
an item `i` (premultiplied, alpha `a`):

- In `L`: `g + i * (1 - c)`.
- On screen: `g + i * (1 - c) + desk * (1 - c) * (1 - a)` = `g + (1 - c) * (i + desk * (1 - a))` =
  `g over (i over desk)`.

That is the Composite result. So Layer mode uses the same draws and blends as Composite mode, onto a transparent
start. Only the refraction source differs, because `L` does not hold the desktop. An independent glass reads `B`, a
dependent one reads `W`. 8-bit rounding at each blend makes the two differ by a level or two; the tests bound this.

### The planner (pure CPU, `src/plan.rs`)

Input: the visible items in `(z, seq)` order, each with its bounds and, for glass, its footprint and whether it
blurs. Also the mode: `Composite`, or `Layer { dest, clear_transparent }`.

1. `dep(g)`: some earlier item's bounds intersect `fp(g)` (rect intersection with a non-zero area).
2. Source of `g`:
   - not `dep`: `Backdrop`. The blur reads `B`, or the glass samples `B` when the blur is off: today's path.
   - `dep` and blurred: `Composite`. The blur passes read `K` at `g`'s place in the order; their output is frozen there.
   - `dep` and not blurred: `Snapshot`. Copy `K[fp(g)]` into `S(g)` at `g`'s place, and the glass samples `S(g)`.
     Needed in both modes: in Composite mode `g` draws into the `T` it would sample. In Layer mode `W` keeps changing
     after `g`'s place, while `g` itself is drawn later, in the final `L` pass.
3. Layer mode only:
   - `D` = union of `fp(g)` over the dependent `g`.
   - `to_work(i)`: item `i` comes before the last dependent glass and its bounds intersect `D`.
   - `write_target(g)`: `clear_transparent`, and no earlier item's bounds intersect `draw_rect(g)`. The glass is then
     drawn into `L` with today's no-blend Layer pipeline. Over a transparent clear that is the same result, and it
     keeps the one-glass Layer output byte-identical. Otherwise the glass uses the src-over pipeline.
4. Steps. Blur passes of independent glass items depend on nothing drawn this frame, so they all move to the front.

```text
Composite:
  Blur(g)                          for every independent blurred g
  TargetPass(load, items before the first dependent glass)
  for each dependent glass g_k:
      Blur(g_k) reading T   |   Snapshot(g_k) copy T[fp] -> S
      TargetPass(load, items from g_k up to the next dependent glass)

Layer:
  Blur(g)                          for every independent blurred g
  if any dependent glass:
      WorkPass(blit B -> W over D, then items before the first dependent glass with to_work)
      for each dependent glass g_k:
          Blur(g_k) reading W   |   Snapshot(g_k) copy W[fp] -> S
          WorkPass(items from g_k up to the next dependent glass with to_work)   (skipped when empty)
  TargetPass(clear, every item in order)          one pass on L, always
```

Empty passes are skipped, with one exception: Layer mode always records its `TargetPass`, even with no items, so the
swap chain is cleared.

`Plan` (sketch):

```rust
pub enum PlanMode { Composite, Layer { clear_transparent: bool } }  // the layer's place on the canvas does not change the plan
pub struct PlanItem { pub id: ItemId, pub z: i32, pub seq: u64, pub bounds: Rect, pub glass: Option<GlassGeom> }
pub struct GlassGeom { pub footprint: Rect, pub blurred: bool }
pub enum Source { Backdrop, Composite, Snapshot }
pub struct GlassPlan { pub id: ItemId, pub source: Source, pub to_work: bool, pub write_target: bool }
pub enum Step {
    Blur { glass: ItemId },
    Snapshot { glass: ItemId },
    WorkPass { blit: bool, draws: Vec<ItemId> },
    TargetPass { clear: bool, draws: Vec<ItemId> },
}
pub struct Plan { pub glass: Vec<GlassPlan>, pub work_region: Option<Rect>, pub steps: Vec<Step> }
pub fn plan(canvas: [u32; 2], mode: PlanMode, items: &[PlanItem]) -> Plan;  // items already sorted
```

The dependency check is O(n²) on bounding boxes. At 64 items that is 4096 rect tests, a few µs, and it runs only on
re-plan.

### Draw mechanics

- Every pass draws a full-target triangle (the existing `vert_main` style), and a **scissor** limits each draw:
  `bounds ∩ destination`, plus `∩ D` in `W`. A draw whose scissor is empty is skipped.
- Glass draws also set the viewport to `draw_rect - destination origin`, exactly as `GlassRenderer::encode` does in
  Composite mode, and the uniforms are packed by the existing `GlassParams::pack` with `origin = draw_rect.xy -
  destination origin`. For a one-glass scene the shader therefore gets the same uniforms and rasterises the same
  pixels as today. `glass.wgsl` does not change. A glass item has one uniform buffer and bind group per destination
  it is drawn into (`T` or `L`, plus `W`). The two share one buffer when the origins are equal, as in the preview,
  where `L` is the canvas.
- A glass `blur_region` uniform is in canvas coordinates. The blur chain is `BlurChain::with_pipeline(gpu, blur,
  source, draw_rect, sigma, half_res)` with `source = B` or `K`, and both are canvas-sized. So the blur's uv
  arithmetic does not depend on the source: equal input pixels give byte-equal blur output. The tests rely on this.
  Blur off: `blur_region` = the whole canvas (source `B`), as today, or `fp(g)` (source `S(g)`).
- Content draws use `content.wgsl` (below), with the same premultiplied blend `One, OneMinusSrcAlpha` for colour and
  alpha.
- The `W` blit uses `blit.wgsl`: `textureLoad` of `B` at the same pixel, alpha forced to 1. It is exact for any 8-bit
  format, BGRA included. Captured alpha can be 0, and the backdrop is opaque by definition.
- Composite mode needs `T` with `RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC` (`Gpu::target` has all three). `T`
  is registered with `Scene::set_composite_target(texture)` (`wgpu::Texture` is `Clone`), so the blur bind groups that
  read it are built once, in `prepare`.

### Pass sequences for the cases that matter

Layer mode in the preview (`L` = canvas). Panel `P` (glass, z 0), icons `I1..I4` and a label `Lb` (quads, z 10), glass
button `Btn` (z 20) over the panel's right end, overlapping `I4`.

| scene | dependent glass | passes, in order | count |
| --- | --- | --- | --- |
| one glass (today's bubble) | none | blur H P, blur V P, target(clear; P write) | 3 |
| P + icons + label | none | blur H P, blur V P, target(clear; P write, I1..I4, Lb) | 3 |
| + Btn above icons | Btn | blur H/V P, work(blit D; P, I4), blur H/V Btn (read W), target(clear; P write, I1..I4, Lb, Btn) | 6 |
| Btn under icons (z 5) | Btn | blur H/V P, work(blit; P), blur H/V Btn, target(P, Btn, I1..I4, Lb) | 6 |
| icons under panel (z -10), with Btn | P, Btn | work(blit; I1..I4), blur H/V P (read W), work(P, Lb), blur H/V Btn, target(clear; I1..I4, P, Lb, Btn) | 7 |
| same, Composite mode | P, Btn | target(load; I1..I4), blur H/V P (read T), target(P, Lb), blur H/V Btn, target(Btn) | 7 |

In the last two rows the order is icons (z -10), P (0), Lb (10), Btn (20). `fp(P)` covers the whole panel, so `D`
holds every icon and the label.

## Shaders

- `glass.wgsl`, `blur.wgsl`: **unchanged**.
- `content.wgsl` (new). Group 0: `View { origin: vec2f, size: vec2f }`, one small buffer per destination, owned by
  the scene. Group 1: `Quad { rect: vec4f (canvas px), shape: vec4f (corner radius, opacity, has_image, _),
  colour_a: vec4f, colour_b: vec4f (premultiplied), gradient: vec4f (start xy, end xy, local px) }`, a sampler (clamp,
  linear), and a texture (the image, or a shared 1x1 white). Fragment: `canvas = frag.xy + view.origin`, `local =
  canvas - rect.xy`, rounded-box distance (the same formula as the glass), `coverage = saturate(0.5 - d)`, `fill =
  mix(a, b, t)` with `t` the projection on the gradient axis, `texel = sample(local / rect.wh)`, out `= texel * fill *
  coverage * opacity`.
- `blit.wgsl` (new): `textureLoad(B, frag.xy + view.origin)`, then `vec4(rgb, 1)`.

Both pipelines use the `vert_main` triangle, target `FORMAT`, and no depth.

## Custom items (hook for text and egui)

```rust
pub struct PaintView { pub origin: [i32; 2], pub size: [u32; 2], pub scissor: Rect }   // destination, canvas px

pub trait CustomPaint: Send {
    /// Canvas-pixel bounds, conservative. Used for the dependency check and the scissor.
    fn bounds(&self) -> Rect;
    /// Called by `prepare` when the scene draws, with every destination this item will be painted into
    /// this frame (one or two). Upload buffers here; return true when the look changed.
    fn prepare(&mut self, gpu: &Gpu, views: &[PaintView]) -> bool;
    /// Record draws into `pass` for `views[index]`: premultiplied colour, src-over blend, format `FORMAT`.
    /// The scissor is already set; do not widen it.
    fn paint<'p>(&'p self, pass: &mut wgpu::RenderPass<'p>, view_index: usize);
}
```

This is a hook, not a finished API: its first real user (text or egui) fixes the details. Recommended first route for
dock labels: rasterise the text on the CPU (DirectWrite) into an RGBA buffer when the label changes, and show it as a
`Quad` image. That is event-driven and needs no new GPU code. egui output is premultiplied and fits the contract.
`egui-wgpu` needs one screen descriptor per destination, which is why `prepare` receives every view. Item changes
reported by a custom item (`invalidate(id)`) mark the frame dirty, and bounds changes mark the plan dirty.

## Library API sketch

```rust
pub struct LayerPipelines { /* glass blend + glass write (existing GlassPipeline), blur, content, blit */ }
impl LayerPipelines { pub fn new(device: &wgpu::Device) -> Self }

pub enum SceneOutput {
    /// Draw onto a canvas-sized FORMAT texture that holds the backdrop on entry.
    Composite { target: wgpu::Texture },
    /// Draw a transparent layer whose top-left sits at canvas pixel `origin`.
    Layer { origin: [i32; 2], size: [u32; 2], clear: wgpu::Color },
}

impl Scene {
    pub fn new(gpu: &Gpu, pipelines: &LayerPipelines, backdrop: &wgpu::Texture, output: SceneOutput) -> Self;
    pub fn set_output(&mut self, output: SceneOutput);
    pub fn set_backdrop(&mut self, backdrop: &wgpu::Texture);   // new texture (resize)
    pub fn backdrop_changed(&mut self);                          // same texture, new pixels

    pub fn insert(&mut self, z: i32, kind: ItemKind) -> ItemId;
    pub fn remove(&mut self, id: ItemId);
    pub fn set_z(&mut self, id: ItemId, z: i32);
    pub fn set_visible(&mut self, id: ItemId, visible: bool);
    pub fn set_glass(&mut self, id: ItemId, glass: &GlassItem);   // uniform write or rebuild, decided inside
    pub fn set_quad(&mut self, id: ItemId, quad: &Quad);
    pub fn invalidate(&mut self, id: ItemId);                      // custom items

    pub fn add_image(&mut self, gpu: &Gpu, rgba: &[u8], w: u32, h: u32, alpha: Alpha) -> ImageId;
    pub fn remove_image(&mut self, id: ImageId) -> Result<(), SceneError>;

    pub fn prepare(&mut self, gpu: &Gpu) -> Result<bool, SceneError>;
    pub fn encode_composite(&self, encoder: &mut wgpu::CommandEncoder, ts: Option<(&wgpu::QuerySet, u32)>);
    pub fn encode_layer(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView,
                        ts: Option<(&wgpu::QuerySet, u32)>);
    /// One label per timed render pass, in encode order ("blur H #3", "work", "target"). Copies are not timed.
    pub fn passes(&self) -> &[PassLabel];
    pub fn stats(&self) -> PrepareStats;
}
```

Timestamps: the `n`-th render pass writes slots `2n` and `2n + 1` from the given base. Blur chains get `base + 2n`,
and their existing slots 0 and 1 land on `n` and `n + 1`. Copies happen between passes, so the span from the first
pass's start to the last pass's end includes them.

Small changes to existing files, none of which changes behaviour: `glass.rs` makes the `GlassPipeline` fields
`pub(crate)`, and `lib.rs` gains `pub mod plan; pub mod content; pub mod layers;`.

## Demo in glass-preview

The bubble window stays the glass plus the 48 px stage, and every demo item lies inside the panel glass, so window
sizing, capture, drop refresh and `fits()` keep working as they are.

- `Gfx` gains `layers: LayerPipelines` (built once).
- The preview `Scene` (gfx.rs) gains `demo: Option<LayersDemo>`, built when the demo is switched on and dropped when it
  is off.

```rust
// spikes/glass-preview/src/demo.rs
pub struct LayersDemo { scene: glass_shader::layers::Scene, panel: ItemId, icons: [ItemId; 4],
                        label: ItemId, button: ItemId }
impl LayersDemo {
    pub fn new(gfx: &Gfx, backdrop: &wgpu::Texture, canvas: [u32; 2], clear: wgpu::Color, s: &Settings) -> Self;
    pub fn sync(&mut self, s: &Settings, clear: wgpu::Color);   // setters only; no-ops when equal
    pub fn backdrop_changed(&mut self);
    pub fn scene(&mut self) -> &mut glass_shader::layers::Scene;
}
pub fn icon_rgba(index: usize, size: u32) -> Vec<u8>;           // procedural, straight alpha
```

- Layout, derived from the panel glass (the bubble's own glass, `settings.effective_glass()`):
  - Icons: side `0.35 * panel height` (56 px at 160), gap a quarter of a side, a centred row 10 px above the
    centre, corner radius a quarter of a side, z 10.
  - Label: a gradient pill (160x20 at the default size, a stand-in for text), below the icons, z 10.
  - Button: a glass item 112x56 with radius 28 and the panel's look values, centred 80 px from the panel's right edge
    so it overlaps the last icon, z 20.
  - The wheel resize re-runs the layout.
- Icons: four procedural 64x64 RGBA images made in code: rounded-square gradients with a white circle, a triangle,
  bars and a ring. They have sharp edges, so refraction is easy to see, and there are no asset licences. Uploaded
  once.
- Settings (`settings.rs`, saved to `settings.json` before `test_card`, so the key-order test still holds):
  - `layers_demo` (default false).
  - `demo_glass_button` (true).
  - `demo_button_under_icons` (false): the button goes to z 5.
  - `demo_icons_under_panel` (false): the icons go to z -10, so the panel refracts them.
- Panel: a "Layers demo" group with those four checkboxes and one line of live facts from `Scene::stats()` and the
  plan: "passes 6 · dependent glass 1 · work region 136x80".
- Drawing: in `render_bubble`, when the demo is on, the reference look is off and the card is not `Probe`, call
  `demo.scene().prepare(gpu)` and then `encode_layer(view)`. The scene does the clear, with the card colour or
  transparent, so the separate clear pass goes away on this path. Otherwise draw today's code path unchanged.
- The "Reference shader" checkbox is disabled while the demo is on. The probe self-test always takes the old path.
- Backdrop uploads (`Scene::upload`) call `demo.backdrop_changed()`. `Scene::new` on a resize rebuilds the demo.
- `GpuTimer`: `MAX_QUERIES` goes from 6 to 32, and the pass names become `Vec<String>` from `Scene::passes()`. A plan
  with more than 16 passes is not timed.
- `render_offscreen`, Save frame PNG and `--snapshot` call the same encode, so they show the demo when it is on.

## Byte identity of the single-glass outputs

1. The CLI keeps calling `render::reference`, `render::composite`, `render::layer` and `GlassRenderer`, and none of
   them changes. `glass.wgsl` and `blur.wgsl` do not change either. The only edits to existing library files are a
   field-visibility change and three `pub mod` lines. So the PNGs of `cargo run` are byte-identical by construction.
   Proof: SHA-256 of every `spikes/glass-shader/out/*/*.png`, taken before work package 1 and after each package that
   touches `glass-shader`, must match. The wallpaper set uses the Windows stock wallpaper, so run on the same machine.
2. A scene with one glass item gives exactly the same passes, uniforms, pipelines and pixel sets as `GlassRenderer`.
   In Composite mode that means the blend pipeline, viewport and scissor equal to the draw rect, and `origin =
   rect.xy`. In Layer mode it means the write pipeline into a cleared transparent `L` of draw-rect size at `origin =
   rect.xy`. A test requires 0 differing bytes against `GlassRenderer` output.
3. What would break identity, and so is avoided:
   - Drawing the Layer glass with the blend pipeline. Over zero it is the same in exact arithmetic, but GPUs may round
     the source to the blend unit's precision before writing, which is not guaranteed bit-exact. Hence the
     `write_target` rule.
   - Reading the blur source from a footprint-sized copy. The different uv arithmetic can move a bilinear weight by
     about 1e-7 and flip a rounding. Hence canvas-sized `K` sources. Only an unblurred dependent glass reads a
     footprint-sized snapshot, and its tests allow 1 level.

## GPU cost

Baseline [M] (glass-shader README: RTX 5080, Vulkan, 1920x1080, 400x160 glass, draw rect 408x168): empty pass 0.3 µs;
blur H 2.6, blur V 2.3 and glass 2.2, so 7.2 µs; glass without blur 2.2 µs. The preview measured blur H 6.4, blur V
2.0 and glass 2.1 µs on DX12 [M].

Estimates [E]. The per-pixel rate is taken from the glass pass: (2.2 - 0.3) µs over 68.5k px, about 0.028 µs per
1000 px above the 0.3 µs pass floor. Quads are cheaper per pixel than glass. Small passes are dominated by fixed cost,
so these are rough:

| scene (Layer, preview sizes) | passes | estimate | delta vs today |
| --- | --- | --- | --- |
| one glass | 3 | 7.2 µs | 0 (identical passes) |
| panel + 4 icons (56x56) + label (160x20) above | 3 | 7.4 to 7.8 µs | +0.2 to 0.6: about 16k px of quads inside the existing pass, no new pass |
| + glass button above icons (draw rect 120x64, footprint 136x80) | 6 | 10 to 13 µs | work pass (blit, panel glass and icon over about 11k px) 0.5 to 1; 2 small blur passes 1 to 2.5; button glass 0.5 to 1 |
| same, Composite mode | 6 | 10 to 12.5 µs | no blit and no `W` draws; one extra target pass instead |
| icons under panel + button | 7 | 11 to 14 µs | panel blur reads `W`; one more work pass |
| 32 extra quads above the panel | 3 | +0.5 to 1.5 µs | draw-call overhead dominates |

Rules of thumb [E], to check against the bench: a content quad costs 0.02 to 0.1 µs; an independent glass item costs
3 to 7 µs depending on size (three passes); a dependent glass adds 1 to 2 µs over the same item independent (the work
pass or target split, plus copies only when the blur is off). Memory: `W` is canvas-sized only when a dependent glass
exists (preview 496x256 is 0.5 MB; CLI 1920x1080 is 8 MB). Each snapshot is footprint-sized, and each image is
`w*h*4`. CPU: re-plan is O(n²) bounding-box tests on changes only. Idle cost is 0: `prepare` returns `false` and no
frame is requested.

### Measuring it (bench addition, work package 4)

`bench.rs` gains `run_layers`, printed after the existing table when `--bench --layers` is given. The existing table
does not change. It uses the existing `measure()` (200 frames after 100 warm-up, timestamp queries per pass) and the
same backdrop and glass:

| row | mode |
| --- | --- |
| L1 one glass, scene | Composite and Layer: must match the "sigma 2, full-res" rows within 0.2 µs (the noise floor stated in the README) |
| L2 panel + 4 icons + label above | Layer |
| L3 L2 + glass button above icons | Layer and Composite |
| L4 icons under panel + button | Layer |
| L5 panel + 32 quads above | Layer |

Columns: passes, sum of pass means, frame span (first begin to last end, includes copies), and per-pass means. Record
the table in the glass-shader README. In the preview, record:

- the panel's per-pass times with the demo on;
- CPU time of one bubble frame (already shown);
- idle CPU over 10 s with the demo on and the bubble still. The preview README method must give 0.0 ms, as today.

## Test plan

CPU unit tests (`plan.rs`, `cargo test`, no GPU):

1. Empty scene: Composite gives no steps; Layer gives one `TargetPass { clear }` with no draws.
2. One blurred glass: `[Blur, TargetPass]`, source `Backdrop`; Layer with a transparent clear gives `write_target`,
   with an opaque clear it does not.
3. Glass and a quad above: independent, one target pass, draw order glass then quad.
4. A quad below, inside the footprint: dependent. Layer gives `[WorkPass{blit, [q]}, Blur(g), TargetPass[q, g]]` and
   `D = fp`. Composite gives `[TargetPass[q], Blur(g), TargetPass[g]]`.
5. A quad touching the footprint edge without overlap: independent. One pixel of overlap: dependent.
6. Glass over glass: the upper one is dependent and the lower one is drawn into `W`.
7. Ties: equal `z` draws in insertion order; `set_z` keeps `seq`.
8. Unblurred dependent glass: a `Snapshot` step in both modes.
9. Items after the last dependent glass are not in any work pass; items outside `D` are not either.
10. Footprints: sigma 2 grows by `pad + 2` = 8 px; clamped at the canvas edges; blur off uses the dispersion formula.

GPU integration tests (`spikes/glass-shader/tests/layers.rs`, library only, its own 640x360 procedural backdrop and
its own `GlassRenderer` reference renders; they fail when `Gpu::new` finds no adapter, because they must run on the
owner's machine). Every test also requires `gpu.error_count() == 0`.

11. **Single glass unchanged**: scene vs `GlassRenderer`, Composite and Layer, sigma 0, 2 and 2 at half-res. 0
    differing bytes.
12. **Content above is not refracted**: opaque magenta quad (integer rect, radius 0) at z 1, inside the glass over the
    lens band. Every pixel inside the quad is exactly `(255, 0, 255, 255)`, and every pixel outside the quad equals
    the glass-only render byte for byte. Same with a checker image quad: pixels equal the CPU src-over of the texels,
    exact (unscaled, integer-aligned, opaque texels).
13. **Content below is refracted**: the same quad at z -1. Reference: paint the quad into a CPU copy of the backdrop,
    upload it, render the single glass over it with `GlassRenderer`. The scene output must equal it with 0 differing
    bytes in Composite mode (canvas-sized sources make it exact). Also check that it differs from the glass-only
    render inside the glass, so the test can fail.
14. **Glass over glass**: `G1` z 0, `G2` z 1, overlapping. Reference: `GlassRenderer(G2)` over the read-back
    `GlassRenderer(G1)` composite. 0 differing bytes in Composite mode.
15. **Layer equals Composite**: for scenes 13, 14 and the dock scene, compare the CPU src-over of `L` on the backdrop
    (the existing `over_on_cpu` logic) with the Composite output. Max ≤ 2 levels, mean ≤ 0.3; report the values.
16. **Layer validity**: no pixel with rgb > alpha, no fully transparent pixel with rgb ≠ 0, and transparent outside
    every item's bounds.
17. **Unblurred dependent glass** (snapshot path): as test 13 with sigma 0. Max ≤ 1 level (footprint-sized
    snapshot, see "Byte identity").
18. **Events**: after a `prepare` that returned `true`, a second one returns `false` and `stats()` shows 0 buffers
    written and 0 textures created. A look-only `set_glass` writes the uniforms only (0 textures). A `set_z` that
    creates a dependency allocates `W` once; a second toggle reuses it.
19. **Errors**: a glass draw rect outside the canvas gives `Err(GlassOutsideCanvas)` and no wgpu error. A quad half
    outside the target draws its clipped part with no wgpu error.
20. **Content primitives** (work package 2): a solid rect is exact inside; rounded-corner coverage is monotonic; the
    gradient end texels are within 1 level of the colours; a straight-alpha upload equals CPU premultiplication; the
    blit from a `Bgra8Unorm` source is exact and has alpha 255.

CLI (`cargo run -- --layers`) writes `out/<backdrop>/layers.png` (dock demo, Composite) and
`layers-transparent.png` (Layer, un-premultiplied for PNG), prints test 15's numbers, and exits 1 on a wgpu error.
These files are for eyes, not hashes. The plain `cargo run` writes exactly the files it writes today.

Preview: unit tests in `settings.rs` (round trip with the new keys, `test_card` still last) and in `demo.rs` (layout
inside the panel for sizes 40x24 to 1200x800; icons do not overlap each other). At the end, one desktop self-test
with `--snapshot` and `layers_demo: true` in a `--settings` file, run only while the owner is not using the preview,
then one manual look at the toggles.

## Work packages

Each package is one coding brief. Build rules for every package: `cargo check` while iterating, `cargo test` and
`cargo clippy` once at the end, no `--release`, the shared `target/`. Stop `glass-preview.exe` before a preview build.
Before package 1, record the SHA-256 baseline of `spikes/glass-shader/out/*/*.png` from a fresh `cargo run` at
`HEAD`, kept in the scratchpad, not in the repo.

| WP | files (owner) | content | acceptance |
| --- | --- | --- | --- |
| 1 Planner | new `glass-shader/src/plan.rs`; `src/lib.rs` (one line) | `RectF`, rect helpers (intersect, union, grow, clamp), `PlanItem`, `GlassGeom`, `Source`, `Step`, `Plan`, `footprint(draw_rect, params, canvas)`, `plan(...)`. Pure CPU, no wgpu types. | Tests 1 to 10 pass; clippy clean; PNG hashes unchanged |
| 2 Content and blit | new `shaders/content.wgsl`, `shaders/blit.wgsl`, `src/content.rs`; `src/lib.rs` (one line); new `tests/content.rs` | `ContentPipeline`, `BlitPipeline`, `View` and `Quad` uniform packing, image upload with premultiply, the shared 1x1 white texture, a draw helper taking a pass, a scissor and bind groups | Test 20 passes; 0 wgpu errors; PNG hashes unchanged |
| 3a Scene, glass only | new `src/layers.rs`; `src/glass.rs` (fields `pub(crate)`); `src/lib.rs`; new `tests/layers.rs` | `LayerPipelines`, `Scene` with glass items, `SceneOutput`, the composite target, `W`, snapshots, blur chains per source, per-destination uniforms, `prepare` and `encode_*`, dirty flags, `stats`, `passes`, errors | Tests 11, 14, 15 (glass scenes), 16, 17, 18, 19 (glass part) pass; PNG hashes unchanged |
| 3b Scene, content | `src/layers.rs`, `tests/layers.rs` | `Quad` items and images in the scene, opacity 0 exclusion, the `CustomPaint` hook with a test implementation (a solid rect painted through the hook) | Tests 12, 13, 15 (dock scene), 16, 18, 19 (quad part) pass; the custom test item gives the same pixels as the equivalent `Quad` |
| 4 CLI and bench | `glass-shader/src/main.rs` (flag), new `src/layers_demo.rs`, `src/bench.rs`, `README.md` | `--layers` PNGs and checks; `run_layers` bench rows L1 to L5; README sections "Layers" and "Files" | `cargo run` hashes unchanged; `cargo run -- --layers` exits 0; `cargo run -- --bench --no-render --layers` prints the table; L1 within 0.2 µs of the single-glass rows; numbers and the comparison with the estimates in the README |
| 5 Preview demo | `glass-preview/src/demo.rs` (new), `gfx.rs`, `settings.rs`, `panel.rs`, `main.rs` (wiring only), `README.md` | `LayersDemo`, procedural icons, the settings keys, the panel group, `GpuTimer` sizes, the draw path, backdrop notifications | Preview unit tests pass; clippy clean; manual: each toggle changes the picture as the semantics say; idle CPU 0.0 ms over 10 s with the demo on; one `--snapshot` run with the demo on, exit 0; numbers in the README |

Order: 1 and 2 can run in parallel; each adds exactly one line to `lib.rs`, so whoever merges second rebases that
line. Then 3a, then 3b. Packages 4 and 5 can run in parallel after 3b: they touch different crates and each edits only
its own README. Package 5 is the largest. If it is too much for one brief, split it into 5a (`demo.rs`, `gfx.rs`,
`settings.rs`, with the demo on through `settings.json`) and 5b (panel, timer, README, self-test).

No package needs `CREDITS.md`: nothing here is taken from another project. If an agent adopts a technique from
another project, it adds a line there.

## Alternatives considered

| option | for | against | verdict |
| --- | --- | --- | --- |
| Always build the full composite in an offscreen canvas texture (Layer mode draws everything twice) | one code path | a canvas blit and double draws every frame, even for the dock with nothing under the glass | rejected: pays for the rare case on every frame |
| Per-glass snapshot of the footprint, rebuilt by redrawing every item below into it | no shared `W` | O(n²) redraws; a footprint-sized source breaks exact blur equality | rejected |
| **Dependency planner: independent glass reads `B`; dependent glass reads `K` (`T` or a shared `W`) at its place in the order** | today's path for the common case; exact tests; linear cost | a planner and two modes to test | **chosen** |

## Risks

- **Moving or animating glass** (done, M2 R0): `BlurChain::set_region` rewrites the pass uniforms
  (`queue.write_buffer`) and the draw sizes; a move, or a resize within the chain's reserve (the largest region size
  its textures were allocated for, `Scene::reserve_glass` / `BlurChain::with_reserve`), creates no buffer, texture or
  bind group (`PrepareStats::gpu_objects_created`, `blur_retargeted`). A region beyond the reserve reallocates once and
  the reserve grows, never shrinks. A move is bit-identical to a fresh chain; a resize can differ by one 8-bit level in
  a few pixels (uv rounding). The blur sigma follows the glass size unless pinned (`with_blur`, `blur_scale`), and a
  new sigma, decimation or source is still a rebuild: an animation that resizes pins them. The pass reaching one texel
  past the region repeats its edge (`coord_max` in `blur.wgsl`), so the glass shader's bilinear fetch near the edge
  equals the clamp of a chain with no reserve.
- **Many glass items scale linearly**: each costs 3 to 7 µs [E] in three passes. A dock with one glass per icon
  would want batched blurs later. Measure before designing it.
- **Conservative dependencies**: an icon with a transparent margin under a glass still makes the glass dependent.
  The result is still correct; it costs 1 to 2 µs [E].
- **No mipmaps** on images: an icon drawn at much less than its size aliases. Supply icons at about the drawn size,
  or add mip generation later.
- **The `CustomPaint` contract** (two destinations a frame) is untested until text or egui uses it.
- **Gamma-space blending**: everything blends in gamma space, like today's pipeline and DWM's 8-bit composition.
  Gradients and AA edges look slightly darker than linear blending would. This is consistent with the existing look.

## Owner decisions (2026-12-04)

1. **Glass on glass: refraction mode only.** These semantics are required for the opt-in refraction mode (option C),
   which this library renders. In the default DWM mode (option B) the host backdrop brush samples what is behind the
   window, so a glass item over glass there is not required to see the glass below.
2. **Glass opacity: add it now.** One uniform in `glass.wgsl` (`shape.w` is free), default 1.0, so existing outputs
   stay bit-identical at the default. It goes in with the look retune (`docs/liquid-glass-look.md`), which edits the
   glass shader anyway.
3. **Labels: CPU text first.** DirectWrite rasterises text into a `Quad` image, redrawn only when the text changes;
   GPU text later.
4. **Owner note: icons, textures and SVG come later.** Keep the content path open for them: every raster source (PNG
   icons, app icons from the shell, SVG rasterised on the CPU at the target size and DPI, text) becomes a premultiplied
   `ContentImage` drawn by a `Quad`. Images are shared by id, so many quads can use one texture. Re-rasterise on a size
   or DPI change, not per frame. Mipmaps or a per-size cache are a later choice for icons drawn at several sizes.
