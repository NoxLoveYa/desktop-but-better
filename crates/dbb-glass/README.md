# dbb-glass

The glass renderer of desktop-but-better: a Liquid Glass-inspired look (no Apple assets) on wgpu. It holds the glass
parameters (`GlassParams`), the blur chain, the glass pass, the single-glass renderer and the z-ordered layer scene
(`scene`, `scene::plan`), plus, behind the `reference` feature (off by default; glass-lab and glass-preview turn it on),
the port of the original web demo (`reference`). It uses no Windows API and no `unsafe`. Errors are `GpuError`,
`ParamError`, `SceneError` and `ImageError`: hand-written, `#[non_exhaustive]`.

The shaders are in `shaders/` and are compiled in with `include_str!`. The GPU tests are in `tests/` and need an adapter.

The documentation of the pipeline, the look, the parameters and the layers still lives in the tool README,
[`tools/glass-lab/README.md`](../../tools/glass-lab/README.md), until the library docs move here (see
[`docs/code-structure.md`](../../docs/code-structure.md), work package 7).

Run the CLI with `cargo run -p glass-lab`, the live tool with `cargo run -p glass-preview`, and the tests with
`cargo test -p dbb-glass`.

## Files

- `Cargo.toml` features: `reference` (off by default)
- `shaders/glass.wgsl` reworked glass pass, macOS 27 look (MIT-derived header)
- `shaders/blur.wgsl` one-axis linear-tap Gaussian, and the `d x d` block average of the downsample pass
- `shaders/content.wgsl` rounded-rect quad (solid or gradient fill, optional image) of the scene
- `shaders/blit.wgsl` backdrop copy into the Layer work texture
- `shaders/reference.wgsl` faithful port of the web demo's shader (MIT header; feature `reference`)
- `shaders/reference_layer.wgsl` reference canvas -> premultiplied layer (original work; feature `reference`)
- `src/lib.rs` crate docs, `#![forbid(unsafe_code)]`, modules, root re-exports
- `src/geom.rs` `Rect`, `RectF` and their helpers (intersect, union, grow, clamp)
- `src/gpu.rs` `Gpu`, `GpuError`, `FORMAT`, headless device, error counter, readback, shared pipeline helpers
- `src/params/mod.rs` `GlassParams`, defaults, `draw_rect`, `with_blur`, uniform size constants
- `src/params/resolve.rs` `Resolved`, `GlassParams::resolve` and its curves
- `src/params/pack.rs` `GlassParams::pack`: the 13-vec4 uniform layout of `glass.wgsl`
- `src/params/names.rs` `GlassParams::set` (the CLI's `--set`) and `ParamError`
- `src/params/tests.rs` unit tests of the parameters
- `src/blur.rs` kernel (linear trick), decimation, `BlurPipeline`, blur chain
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
- `src/scene/encode.rs` `encode_composite`, `encode_layer` and the draw helpers
- `src/scene/plan/mod.rs` pure-CPU planner: `ItemId`, footprints, dependencies, passes
- `src/scene/plan/tests.rs` unit tests of the planner
- `src/reference/mod.rs` `ReferencePipeline`, `ReferenceRenderer` (MIT-derived; feature `reference`)
- `src/reference/layer.rs` `ReferenceLayerPipeline`, `ReferenceLayer`: the canvas as a premultiplied layer
- `src/reference/params.rs` `RefParams` and its uniform packing (MIT-derived)
- `tests/blur.rs` GPU tests of the blur chain (equal weight for every row and column at every decimation, reads exactly
  `blur::source_reads`, reach covers it)
- `tests/content/` GPU tests of the quads and the blit (one test binary: `main.rs`, `support.rs`, `quads.rs`, `blit.rs`)
- `tests/scene/` GPU tests of the scene (one test binary: `main.rs`, `support.rs` and one file per topic)