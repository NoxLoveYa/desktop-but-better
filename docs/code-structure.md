# Code structure: the glass library, its tools, and the plan to get there

Status 2026-12-04: WP0-WP7 done (commits cc4b9ba WP1, eefb6f0 WP2c, 150a236 WP5b, a35a209 WP2a, a9244ab WP4,
35c7294 WP2b, 78e89ee WP5a, a95a1de DX12 default, 7c805a2 WP3a, 9ee3690 WP3b, 535e26d WP6a, f297636 WP6b, e1da77f WP7);
WP8 verified except the desktop `--snapshot` run (the owner runs it); WP-L done (L1, L2 and L3; L3 uncommitted). See "As built" for the deviations
from the plan below.

The sections below are the plan as written on 2026-12-04, before the work; the layout and commands of the finished tree
are in the READMEs, `AGENTS.md` and "As built". Line numbers below come from the tree as it was before the work and are
stale. **Move code by item name; line numbers are only hints.**

## As built

The packages followed the plan. Where they did not:

- **`WindowSurface`.** The preview's `SurfaceWin` is named `WindowSurface` in `dbb_win::surface`.
- **`HitTest` after the click-through fix.** `dbb_win::hit_test::HitTest` follows the preview's design after the
  click-through fix, not the `WM_NCHITTEST` subclass sketched in "`dbb-win`": the visible window is click-through
  (`WS_EX_TRANSPARENT`), and an invisible input window gets a window region built from the shape (`glass_spans`).
  `HitTest::new(hwnd)` manages that region and `follow` keeps the input window in step. It holds its own state with no
  global, so one process can host more than one hit-tested window. The API in "`dbb-win`" (`install`, `set_shape`) is
  not what was built.
- **`PassTimer::after_submit`** takes an iterator of pass labels (the plan listed no signature); the query-set label is
  a `PassTimer::new` argument, as planned.
- **Hotkey moved to `dbb-win`.** `spawn_hotkey` / `HOTKEY_NAME` are in `dbb-win`, not in the preview's `win.rs`. The
  preview's `win.rs` keeps the winit adapters, `set_capture_exclusion` and `HIDE_CALLS`.
- **The temporary `dbb_glass::glass` alias is gone.** WP3 left `#[doc(hidden)] pub mod glass` in `dbb-glass` for
  `spikes/live-backdrop`; WP-L3 moved the spike onto the crate-root re-exports and removed it.
- **No doc example on `scene::plan`.** `ItemId` has no public constructor, so a plan cannot be built from outside the
  crate in a doc example. The planner stays covered by its 13 unit tests.
- **Default backend.** glass-lab's default backend is DX12 (commit a95a1de), so `png.sha256` is the DX12 set
  (52 hashes); `--backend vulkan` is still available and has its own set.
- **WP8 check results.** `cargo check`, `cargo clippy` (0 warnings) and `cargo test` for the workspace; check P
  (52 hashes equal `png.sha256`); `render_png` (wgpu errors 0); `cargo doc` with `-D warnings`; the `dbb-glass` doc
  tests. One test of live-backdrop failed during WP8 (`sys::win::tests::absolute_mouse_coordinates_hit_the_pixel_centre`,
  work in progress of the other agent). `cargo fmt --all --check` is clean in `crates/` and `tools/glass-lab` but reports
  differences in `tools/glass-preview` and `spikes/live-backdrop`; WP8 did not reformat them.
- **Line counts.** The longest source file in `crates/` and `tools/` is
  `crates/dbb-glass/tests/scene/support.rs` (605 lines, test helpers); every other file is under 560.

Owner's words: "make sure that the code is well organized, not everything in a single file but rather structured like
an actual lib, exported as such etc., so I can maintain it by hand if needed, and we can use it for the actual taskbar
and top bar later."

## Recommendation

One root Cargo workspace, with libraries in `crates/`, developer tools in `tools/` and experiments in `spikes/`:

```text
desktop-but-better/
  Cargo.toml                 virtual workspace: members, shared package fields, [workspace.dependencies]
  Cargo.lock                 the only lock file
  .cargo/config.toml         unchanged rules (shared target/, rust-lld, dev profiles); one stale section removed
  crates/
    dbb-glass/               LIBRARY: the glass renderer. wgpu only: no Windows API, no unsafe, headless-testable
      shaders/               glass, blur, content, blit (+ reference, reference_layer behind the `reference` feature)
      src/                   geom, gpu, params, blur, renderer, content, scene (+ scene::plan), shape, scheme,
                             timer, reference (feature)
      tests/                 scene/ and content/ GPU integration tests (one test binary each)
      examples/render_png.rs one glass + one icon quad to a PNG, headless
    dbb-win/                 LIBRARY: Windows plumbing for the GUI: DPI, windows, monitors, clocks, composition
                             surface, per-window hit test, CPU text. Later: backdrop capture and sources
  tools/
    glass-lab/               BINARY (was the glass-shader CLI): PNG renders, look checks A-D, bench, --layers demo
    glass-preview/           BINARY: live preview and tuning tool (egui panel, bubble on the desktop)
  spikes/
    live-backdrop/           BINARY: the harness of the live backdrop (glass, stage, self-tests); runs on dbb-win and dbb-glass (WP-L3)
```

Phase 1 already fixed the names `crates/dbb` (binary) and `crates/dbb-taskbar` (library) in this same root workspace
(`taskbar-hide-restore.md`, section 9.1, decision D7). This plan uses the same `dbb-` prefix and the same `crates/`
folder. The phase 2 bars become another crate (for example `crates/dbb-bar`) that depends on `dbb-glass` and `dbb-win`.
The phase 1 binary `dbb` must not depend on either: it has a 512 KB size target.

Key choices, each argued below:

1. **One root workspace, one `Cargo.lock`, one dependency feature set.** It keeps the shared `target/` and builds
   wgpu, `windows` and egui once. Today the spikes ask for different feature sets, so they compile them more than once.
2. **`dbb-glass` exports a flat root API** (`dbb_glass::Scene`, `dbb_glass::GlassParams`, ...) plus its modules. It
   has **no prelude**, because glob imports hide where a name comes from, which hurts hand maintenance. It has **one
   feature, `reference`**, off by default, and **no `diagnostics` feature** (reasons in "Features").
3. **Domain module names** with no `utils`. Two renames clear up ambiguous names: `layers` becomes `scene` (because
   "layer" already means `OutputMode::Layer`) and `glass` becomes `renderer` (so no `glass::glass` stutter).
4. **Windows code moves into a second library, `dbb-win`,** in two steps. Now: the parts that are already shared and
   stable (Win32 helpers, hit test, GDI text, the DirectComposition surface). Later, once the live-backdrop spike has
   picked a source: capture and `BackdropSource`. Moving capture now would freeze a design that the spike is still
   changing.
5. **The migration is pure moves and splits, with no behaviour change.** Each work package proves this the same way:
   SHA-256 hashes of every CLI PNG must match a baseline, tests must pass, clippy must not warn, and `git mv` keeps the
   history. The desktop self-test runs once, at the end.

## Requirements and constraints found

From the brief: the code is structured as a real library and exported as one; no file holds everything; large files
are split; the future taskbar, dock and top bar use the library; no behaviour change; the PNG hashes stay unchanged;
`cargo test` and clippy are clean; the preview `--snapshot` test exits 0 (run once, at the end); `git mv`; the plan is
written to this file and nothing is committed.

From `AGENTS.md`:

- Clean room: nothing here comes from Seelen UI. The only third-party material is the MIT-derived glass code (see
  "Licensing").
- Performance first: event-driven, measure before and after. The restructure changes no runtime code path. One
  build-profile effect is measured (see "Risks").
- Build rules: one shared `target/` (never a per-crate `target-dir`); `cargo check` while iterating; `cargo test` and
  `cargo clippy` once at the end of each package; no `--release`; long foreground timeouts (300000 ms after a clean
  build, 900000 ms otherwise); no `Start-Sleep` polling; stop `glass-preview.exe` before a build; desktop self-tests
  once, at the end, never while the owner uses the preview.
- The taskbar must always be restorable. Not touched here: no taskbar code exists yet.

From the repo:

- Each spike is its own `[workspace]` with its own `Cargo.lock`. `.cargo/config.toml` shares `target/` and has a
  `[profile.dev.package.glass-shader]` override.
- The versions in the three lock files agree. The 13 packages that differ only add older major versions alongside
  (`bitflags 1/2`, `thiserror 1/2`, `objc2 0.5/0.6`, ...). wgpu 30.0.2, `windows` 0.62.2, image 0.25.10 and png
  0.18.1 are the same in all three locks.
- Feature sets differ. glass-shader builds wgpu with `vulkan`, while preview and live-backdrop build it without.
  preview and live-backdrop build `windows` 0.62 with different feature lists. `target/debug/build/` holds 13 wgpu and
  9 `windows` build directories (feature sets, check, test and clippy variants mixed).
- Shaders are loaded with `include_str!("../shaders/*.wgsl")`, relative to `src/`. glass.wgsl links to
  `../../../docs/liquid-glass-look.md`. `crates/dbb-glass/shaders/` sits at the same depth as `spikes/glass-shader/shaders/`, so the link still resolves.
- `out/` paths: the glass-shader CLI writes to `out` relative to the **current directory**. The preview and
  live-backdrop write to `CARGO_MANIFEST_DIR/out`. All tests make their pixels in code; there are no asset files.
- Many files are **untracked** today (`git status`: content.rs, layers.rs, plan.rs, tests/, demo/, shape.rs,
  scheme.rs, hit_test.rs, the whole live-backdrop crate, three docs). `git mv` refuses untracked files, so the current
  work must be committed before package 1 (owner decision 1).
- `dbb-glass` code has no `unsafe` (0 occurrences in `spikes/glass-shader/src`).
- `GlassParams::default()` is the 400x160 test glass (`GLASS_W`, `GLASS_H`).
- The phase 2 GPU API (wgpu or plain D3D11) is still open (`glass-rendering-options.md`, decision step 5).

## The code today (measured 2026-12-04)

Lines per file (`(Get-Content f).Count`; tests included):

| lines | file | verdict |
|---:|---|---|
| 3267 | glass-preview/src/main.rs (128 KB) | split into 19 files |
| 2173 | glass-shader/tests/layers.rs | split into one test binary with 9 modules |
| 1622 | glass-shader/src/layers.rs | split into `scene/` (6 files) |
| 1025 | glass-preview/src/capture.rs | split into `capture/` (5 files) |
| 908 | glass-shader/src/plan.rs (520 of them tests) | `scene/plan/` + `geom.rs` |
| 840 | glass-shader/src/params.rs (280 tests) | `params/` (5 files); `RefParams` to `reference/` |
| 789 | glass-shader/src/layers_demo.rs | `layers_demo/` (+3 files) |
| 744 | glass-shader/src/look_check.rs | `checks/look/` (4 files) |
| 716 | glass-shader/src/content.rs | `content/` (5 files) |
| 710 | glass-shader/tests/content.rs | one test binary with 3 modules |
| 698 | glass-preview/src/gfx.rs | `gfx/` (4 files) |
| 666 | glass-preview/src/settings.rs | `settings/` (3 files) |
| 599 | glass-shader/src/bench.rs | `bench/` (3 files) |
| 562 | live-backdrop/src/glass.rs | later (WP-L) |
| 541, 530 | glass-preview panel.rs, demo.rs | keep |
| 519 and less | everything else | keep (moved where noted) |

The longest functions (line counts from the brace match; under the 150-line mark they stay as they are):

| lines | function | plan |
|---:|---|---|
| 207 | preview `Running::new` (main.rs:524) | WP5a: extract `load_settings`, `create_bubble`, `create_panel` as private fns, same order of calls |
| 195 | glass-shader `edge_check::run` (edge_check.rs:36) | moved whole into `checks/edge.rs`; splitting it is optional |
| 156 | preview `finish_snapshot_frozen` (main.rs:2209) | WP5a: moved whole; optional extraction of the PNG and line writing |
| 139, 137 | `bench::run`, `bench::run_layers` | moved whole into `bench/single.rs` and `bench/layers.rs` |
| 129 | `plan::plan` | keep: it is the planner, already one pure function with 13 tests |
| 126, 112 | preview `render_bubble`, `render_panel` | moved whole |
| 112, 104, 101, 100 | `appearance_sweep`, `check_scene`, CLI `run`, `collect_drop_run` | moved whole |

Duplicated code today (each copy is our own GPL code):

| what | copies | resolved by |
|---|---|---|
| glass silhouette and `WM_NCHITTEST` hit test | preview shape.rs + hit_test.rs, live-backdrop hit_test.rs | `dbb_glass::Shape` (WP6a), `dbb_win::hit_test` (WP6b), live-backdrop in WP-L |
| Win32 helpers (DPI, monitors, cloak, QPC, cursor, DwmFlush) | preview win.rs, live-backdrop sys/win.rs | `dbb_win` (WP6b), WP-L |
| DirectComposition premultiplied surface setup | preview gfx.rs `Gfx::new`, live-backdrop glass.rs | `dbb_win::surface` (WP6b), WP-L |
| GPU pass timer | preview gfx.rs `GpuTimer`, live-backdrop glass.rs | `dbb_glass::timer::PassTimer` (WP6a), WP-L |
| WGC plumbing (D3D11 device, item, staging `Reader`, frame watcher) | preview capture.rs, live-backdrop sys/capture.rs + watch.rs | later: `dbb_win::capture` once LB picks a source |
| CPU pixel helpers (unpremultiply, CPU src-over, layer stats, magenta counts) | glass-lab, lib tests, preview, live-backdrop | **left duplicated on purpose**: each check keeps its exact rounding, so merging them could change check results |

## Workspace and build

### Root `Cargo.toml` (WP1)

```toml
[workspace]
resolver = "2"                     # members stay on edition 2021; a virtual manifest must name the resolver
members = [
    "crates/dbb-glass",
    "tools/glass-lab",
    "tools/glass-preview",
    "spikes/live-backdrop",
    # "crates/dbb-win",            added by WP6b
    # "crates/dbb-taskbar", "crates/dbb"   phase 1, when they are built
]

[workspace.package]
version = "0.1.0"
edition = "2021"
license = "GPL-3.0-only"
publish = false

[workspace.dependencies]
dbb-glass = { path = "crates/dbb-glass" }
dbb-win = { path = "crates/dbb-win" }
# One feature set for every member, so the shared target/ holds one wgpu build (owner decision 3).
wgpu = { version = "30.0.2", default-features = false, features = ["std", "parking_lot", "wgsl", "dx12", "vulkan"] }
winit = { version = "0.30.13", default-features = false, features = ["rwh_06"] }
egui = { version = "0.38", default-features = false, features = ["default_fonts"] }
egui-winit = { version = "0.38", default-features = false }
egui-wgpu = { version = "0.38", default-features = false }
bytemuck = "1"
pollster = "1"
image = { version = "0.25", default-features = false, features = ["png", "jpeg"] }
serde_json = { version = "1", features = ["preserve_order"] }
raw-window-handle = "0.6"
# Union of every member's needs; a new `windows` feature is added HERE, never in a member.
windows = { version = "0.62", features = [
    "Foundation", "Foundation_Collections", "Graphics", "Graphics_Capture", "Graphics_DirectX",
    "Graphics_DirectX_Direct3D11", "Win32_Foundation", "Win32_Graphics_Direct3D", "Win32_Graphics_Direct3D11",
    "Win32_Graphics_Dwm", "Win32_Graphics_Dxgi", "Win32_Graphics_Dxgi_Common", "Win32_Graphics_Gdi",
    "Win32_System_Console", "Win32_System_LibraryLoader", "Win32_System_Performance", "Win32_System_Threading",
    "Win32_System_WindowsProgramming", "Win32_System_WinRT", "Win32_System_WinRT_Direct3D11",
    "Win32_System_WinRT_Graphics_Capture", "Win32_UI_HiDpi", "Win32_UI_Shell", "Win32_UI_Input_KeyboardAndMouse",
    "Win32_UI_WindowsAndMessaging",
] }
```

Members inherit with `version.workspace = true` and the other `*.workspace = true` fields, plus
`wgpu = { workspace = true }`. `windows` stays target-gated in each member:
`[target.'cfg(windows)'.dependencies] windows = { workspace = true }`. Members never add features to `wgpu` or
`windows` locally, because a local feature would split the build again. Local features on `dbb-glass` (`reference`)
are fine: they change only our crate.

Why one workspace, not three:

| option | for | against | verdict |
|---|---|---|---|
| Keep three `[workspace]`s with path dependencies | no build-file change | three locks can drift; different feature sets compile wgpu and `windows` more than once; `dbb-glass` gets `opt-level 1` in some builds and 0 in others; no `cargo test --workspace` | rejected |
| **One root workspace** | one lock, one feature set, one command for every check; matches the phase 1 layout | one migration step; first build after it recompiles the variants once | **chosen** |

### Lock file (WP1)

1. `git mv tools/glass-preview/Cargo.lock Cargo.lock`. The preview lock is the superset (247 packages), and its
   versions equal the other two locks.
2. `git rm` the two other locks (`tools/glass-lab/Cargo.lock`, `spikes/live-backdrop/Cargo.lock`).
3. `cargo check --workspace` adds only the missing entries. **Do not run `cargo update`.** Check that
   `cargo tree -i wgpu`, `-i png`, `-i image` and `-i windows@0.62.2` print the same versions as before. A changed
   `png` or `image` version could change PNG bytes.

### `.cargo/config.toml` (WP1)

- Delete `[profile.dev.package.glass-shader]`. Once renamed it would match no package, and Cargo warns about that.
  `dbb-glass` is now a workspace member, so it gets the member profile anyway (`debug = "line-tables-only"`,
  `opt-level 0`).
- Reword the first comment ("found from spikes/* ...") to say that every member uses it.
- Leave everything else unchanged. Changing the linker or the global profiles would rebuild all dependencies.

### `out/` and other paths

- glass-lab: WP4 changes the default `--out` from `out` (current directory) to `CARGO_MANIFEST_DIR/out`, as the
  preview and live-backdrop already do. Until then, run it from `tools/glass-lab` (owner decision 4). Hash checks
  always pass an explicit `--out`.
- The preview keeps `CARGO_MANIFEST_DIR/out` and `CARGO_MANIFEST_DIR/settings.json`, now under `tools/glass-preview/`.
  `git mv` of the directory takes the ignored `out/` with it.
- Each tool keeps its own `.gitignore` (`/out`, `/target`). The crate-level `/target` lines become dead but harmless.
- The new `crates/dbb-glass/.gitignore` holds `/out` (written by the example).

## `dbb-glass`: the library

### Module tree (target)

```text
crates/dbb-glass/
  Cargo.toml          deps: wgpu, bytemuck, pollster (workspace); dev-deps: image (example only)
  README.md           what the crate does, the pipeline, the look, the scene, the API map, files
  shaders/            glass.wgsl (MIT-derived header), blur.wgsl, content.wgsl, blit.wgsl,
                      reference.wgsl (MIT header), reference_layer.wgsl
  src/
    lib.rs            crate docs, #![forbid(unsafe_code)], #![warn(missing_docs)], modules, root re-exports
    geom.rs           Rect (i32/u32 px), RectF (f32 px), is_empty, intersect, intersects, union, grow, clamp
    gpu.rs            Gpu, GpuError, FORMAT, textures, readback, copy_full, and the pass building blocks:
                      timestamp_writes, pass_bind_group_layout, clamp_linear_sampler, fullscreen_pipeline
    timer.rs          PassTimer: per-pass GPU time from timestamp queries, read back one frame late (WP6a)
    params/
      mod.rs          GlassParams, Default, draw_rect, with_blur, GLASS_W/H, GLASS_UNIFORM_FLOATS/BYTES
      resolve.rs      Resolved, GlassParams::resolve and its curves (sigma_rel, veil constants, margin rule)
      pack.rs         GlassParams::pack: the 13-vec4 uniform layout of glass.wgsl
      names.rs        GlassParams::set(name, value), ParamError: the CLI's --set
      tests.rs
    blur.rs           Kernel, BlurPipeline, BlurChain, decimation and pad rules
    renderer.rs       GlassPipeline, GlassRenderer, OutputMode: one glass, the fast path without a scene
    content/
      mod.rs          docs and re-exports
      quad.rs         Fill, QuadParams (uniform packing), View, quad_bounds
      image.rs        Alpha, ImageError, premultiply_rgba8, ContentImage
      binding.rs      ViewBinding, QuadBinding
      pipeline.rs     ContentPipeline, BlitPipeline, BlitBinding
    scene/
      mod.rs          Scene: construction, output and backdrop, item and image setters, stats, passes
      types.rs        LayerPipelines, SceneOutput, GlassItem, Quad, ImageId, ItemKind, SceneError,
                      PrepareStats, PassLabel
      custom.rs       CustomPaint, PaintView
      item.rs         private per-item state and the pure helpers (same_glass, plan_item, ...)
      prepare.rs      impl Scene: prepare and everything it allocates or writes
      encode.rs       impl Scene: encode_composite, encode_layer and the draw helpers
      plan/
        mod.rs        ItemId, footprint, PlanMode, PlanItem, GlassGeom, Source, GlassPlan, Step, Plan, plan()
        tests.rs
    shape.rs          Shape: the rounded-box silhouette (hit test, luma mask) (WP6a, from the preview)
    scheme.rs         SchemeMode, SchemeState, mean_luma, decide, glyph_level (WP6a, from the preview)
    reference/        #[cfg(feature = "reference")]
      mod.rs          ReferencePipeline, ReferenceRenderer
      layer.rs        ReferenceLayerPipeline, ReferenceLayer
      params.rs       RefParams (moved out of params.rs)
  tests/
    scene/main.rs     + support.rs, single_glass.rs, stacking.rs, layer_mode.rs, events.rs, errors.rs,
                        content_items.rs, images.rs, custom.rs
    content/main.rs   + support.rs, quads.rs, blit.rs
  examples/
    render_png.rs
```

`dbb-glass` depends on no Windows API. It builds and its CPU tests run on any OS. Its GPU tests and the example need
an adapter.

### Public API

The crate root re-exports what a consumer needs, so `use dbb_glass::{...}` is enough for a bar:

```rust
pub use wgpu;                                   // one wgpu version for every consumer

pub use geom::{Rect, RectF};
pub use gpu::{Gpu, GpuError, FORMAT};
pub use params::{GlassParams, ParamError, Resolved};
pub use renderer::{GlassPipeline, GlassRenderer, OutputMode};
pub use blur::BlurPipeline;
pub use content::{Alpha, ContentImage, Fill, ImageError};
pub use scene::{
    CustomPaint, GlassItem, ImageId, ItemId, ItemKind, LayerPipelines, PaintView, PrepareStats, Quad, Scene,
    SceneError, SceneOutput,
};
pub use shape::Shape;
pub use scheme::{SchemeMode, SchemeState};
pub use timer::PassTimer;
#[cfg(feature = "reference")]
pub use reference::RefParams;
```

Every module stays `pub` too, for the less common items (`blur::Kernel`, `scene::plan::plan`, `content::QuadParams`,
`gpu::fullscreen_pipeline`, ...). Visibility rules:

| item | visibility | why |
|---|---|---|
| everything re-exported at the root | `pub` | the bar's API |
| `gpu::{timestamp_writes, pass_bind_group_layout, clamp_linear_sampler, fullscreen_pipeline, copy_full}` | `pub` | building blocks for a custom pass; live-backdrop's debug pipeline uses them |
| `blur::{Kernel, discrete_weights, pad_px, max_sigma_px, supported_decimation, SLOT_*}`, `renderer::SLOT_GLASS` | `pub` | glass-lab's CPU blur check and bench |
| `content::{View, QuadParams, ViewBinding, QuadBinding, ContentPipeline, BlitPipeline, BlitBinding, quad_bounds, *_UNIFORM_SIZE}` | `pub`, documented as low-level | `tests/content` draws with them; the scene is the normal user |
| `scene::plan::*` | `pub` | pure; useful to tests and to explain a frame |
| `GlassPipeline` fields | `pub(crate)` (as today) | the scene builds bind groups with them |
| `ItemId(u32)` field | `pub(crate)` (as today) | ids are opaque |
| `scene::item::*`, the `Scene` fields, the `impl Scene` helpers in `prepare.rs` and `encode.rs` | private; fields and helpers that a sibling file uses become `pub(super)` | internal state |
| `params::resolve` curve helpers, veil constants | private | look internals |

Rule for the splits: an item that was private and is now used by a sibling file becomes `pub(super)`, never more. No
item becomes more public than it was, except the moves listed in this table.

Removed paths. There are no compatibility aliases: every consumer is in this workspace and is fixed in the same
package.

| old path (`glass_shader::`) | new path (`dbb_glass::`) |
|---|---|
| `glass::{GlassPipeline, GlassRenderer, OutputMode, SLOT_GLASS}` | `renderer::...` (root re-exports) |
| `layers::*` | `scene::*` (root re-exports) |
| `plan::{ItemId, PlanMode, ...}` | `scene::plan::...` |
| `plan::{RectF, intersect, intersects, union, grow, clamp, is_empty}`, `gpu::Rect` | `geom::...` |
| `params::RefParams` | `reference::RefParams` (feature `reference`) |
| preview `shape::Shape`, `scheme::*`, `settings::SchemeMode`, `demo::glyph_level`, `gfx::GpuTimer` | `dbb_glass::{Shape, scheme::*, SchemeMode, scheme::glyph_level, PassTimer}` |

### Errors

Each domain has its own error enum, hand-written as today: `Display` + `std::error::Error`, no `thiserror` and no
umbrella type. Each is `#[non_exhaustive]`. The `Display` texts stay word for word, so CLI output does not change.

| type | returned by | variants (Display text unchanged) |
|---|---|---|
| `GpuError` (new) | `Gpu::new` (was `String`) | `NoAdapter(String)` "no adapter: {e}", `NoDevice(String)` "no device: {e}" |
| `ParamError` (new) | `GlassParams::set` (was `String`) | `BadNumber { name, reason }` "{name}: {e}", `BadValue { name, expected }` (the two "wants ..." texts), `Unknown(String)` "unknown parameter {name}" |
| `SceneError` | `Scene::prepare`, image calls | unchanged, plus `#[non_exhaustive]` |
| `ImageError` | `ContentImage::new` | unchanged, plus `#[non_exhaustive]` |

Call sites that return `Result<_, String>` (the CLI, the tools) add `.map_err(|e| e.to_string())`.

### Features

| feature | default | what it gates | who turns it on |
|---|---|---|---|
| `reference` | off | `reference/` (port of the web demo's renderer and its layer adapter), `reference.wgsl`, `reference_layer.wgsl`, `RefParams` | glass-lab, glass-preview |

- `reference` is optional because the bars never draw the original demo look. Leaving it out keeps the shell smaller.
  It is **not** a licensing switch: `glass.wgsl`, which every build uses, is MIT-derived too (see "Licensing").
- **No `diagnostics` feature.** The checks live in glass-lab, not in the library. `PassTimer`, `Scene::stats` and
  `Scene::passes` are small, do nothing unless called, and the linker drops them when unused. Every feature doubles
  the build matrix that has to be checked. Add one only when something heavy needs gating.
- A `vulkan` pass-through feature is not offered: it would split the wgpu build (see the workspace table and owner
  decision 3).

### Docs

- `lib.rs` crate doc: what the crate is (the Liquid Glass-inspired look, no Apple assets) and the pipeline
  (backdrop, pre-blur, glass pass, content). It also covers the two outputs (Composite onto a backdrop copy, Layer for
  a DirectComposition swap chain), the contract (canvas pixels, `Rgba8Unorm`, gamma space, premultiplied alpha, and
  `prepare` returns `false` when nothing changed, so an idle app draws nothing), a module map, and one `no_run`
  example (the same code as `examples/render_png.rs`, shortened).
- Every module keeps or gets a `//!` paragraph. Most have one already.
- `#![warn(missing_docs)]`. WP7 brings the warning count to 0.
- Doc examples that compile **and run** (no GPU needed): `GlassParams::resolve` (sigma 1.5 / 3 / 40 px at
  appearance 0 / 0.5 / 1 on 400x160), `geom::intersect`, `scene::plan::plan` (a glass with a quad below becomes
  dependent), `SchemeState` (hysteresis and cross-fade with fixed `Instant`s), `Shape::contains_pixel`. Doc examples
  that need a GPU are `no_run`: they compile, and the example binary runs them.

### Example: `examples/render_png.rs`

A headless program of about 80 lines. It is the template for a new user of the scene API:

```rust
// cargo run -p dbb-glass --example render_png [-- OUT.png]   (default: crates/dbb-glass/out/example.png)
use dbb_glass::{wgpu, Alpha, Fill, GlassItem, GlassParams, Gpu, ItemKind, LayerPipelines, Quad, RectF, Scene, SceneOutput};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let gpu = Gpu::new(wgpu::Backends::PRIMARY)?;
    let (w, h) = (640, 360);
    let backdrop = gpu.upload_rgba8("backdrop", &stripes(w, h), w, h);     // procedural, opaque
    let target = gpu.target("target", w, h);                               // Composite: starts as a copy of the backdrop
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    dbb_glass::gpu::copy_full(&mut enc, &backdrop, &target);
    gpu.queue.submit([enc.finish()]);

    let pipelines = LayerPipelines::new(&gpu.device, &gpu.queue);
    let mut scene = Scene::new(&gpu, &pipelines, &backdrop, SceneOutput::Composite { target: target.clone() });
    let params = GlassParams { size_px: [360.0, 120.0], corner_radius_px: 40.0, ..Default::default() };
    scene.insert(0, ItemKind::Glass(GlassItem { centre: [320, 180], params }));
    let icon = scene.add_image(&gpu, &disc_icon(64), 64, 64, Alpha::Straight)?;
    scene.insert(10, ItemKind::Quad(Quad {
        rect: RectF { x: 288.0, y: 148.0, w: 64.0, h: 64.0 },
        corner_radius_px: 14.0, fill: Fill::Solid([1.0; 4]), image: Some(icon), opacity: 1.0,
    }));

    if scene.prepare(&gpu)? {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        scene.encode_composite(&mut enc, None);
        gpu.queue.submit([enc.finish()]);
    }
    let rgba = gpu.read_rgba8(&target);
    image::save_buffer(out_path(), &rgba, w, h, image::ColorType::Rgba8)?;
    println!("wgpu errors: {}", gpu.error_count());
    if gpu.error_count() > 0 { return Err("wgpu errors".into()); }
    Ok(())
}
```

`cargo test` compiles it, so it cannot silently rot. Running it is a WP7 and WP8 acceptance step.

### Licensing

- `glass.wgsl` and `reference.wgsl` keep their MIT-derived headers word for word. Their relative link to `docs/` still
  resolves at the new depth.
- The Rust files listed as derived in `THIRD_PARTY_NOTICES.md` (today `params.rs`, `reference.rs`, `glass.rs`) carry
  no header. When WP1 and WP3 move them, each derived file gets the same two-line header as the shaders ("Derived
  from ... MIT License. See THIRD_PARTY_NOTICES.md at the repo root."). That is a comment-only change.
- `THIRD_PARTY_NOTICES.md` "Files in this repository derived from it" is rewritten in WP1 (new folders) and in WP3
  (new modules). After WP3 it reads:

  | File | Derived from | How |
  |---|---|---|
  | `crates/dbb-glass/shaders/reference.wgsl` | `src/glassPassShader.ts` | as today |
  | `crates/dbb-glass/shaders/glass.wgsl` | `src/glassPassShader.ts` | as today |
  | `crates/dbb-glass/src/reference/params.rs` | `src/glassUniforms.ts` | default values and the 15-float uniform packing of the reference (`RefParams`) |
  | `crates/dbb-glass/src/params/mod.rs` | `src/glassUniforms.ts` | default shape values (kept listed to be safe; remove only if the owner confirms the current `GlassParams` defaults are all original) |
  | `crates/dbb-glass/src/reference/mod.rs`, `crates/dbb-glass/src/renderer.rs` | `src/GlassRenderer.ts` | pipeline, sampler and uniform-buffer layout of the glass pass |

- Crate license field: `GPL-3.0-only` (workspace), as today. The notices file covers the MIT parts.
- For the future shell's packaging: the MIT notice has to ship with the binary (`glass.wgsl` is embedded by
  `include_str!`). That is a release task, noted here so it is not lost.
- `CREDITS.md`: no change. Nothing here is learned from another project.

## `dbb-win`: Windows plumbing (WP6b)

```text
crates/dbb-win/
  Cargo.toml          deps: dbb-glass, wgpu, windows, raw-window-handle (workspace)
  src/
    lib.rs            crate docs; `pub use windows;`
    dpi.rs            make_dpi_aware, per_monitor_v2                    (preview win.rs)
    window.rs         hwnd_of(&impl HasWindowHandle), Edges, window_rect, is_cloaked, is_visible,
                      HideMethod, hide, show, window_from_point, hwnd_value, display_affinity (read only) (preview win.rs)
    monitor.rs        MonitorInfo, monitor_at, monitor_info              (preview win.rs)
    clock.rs          qpc_100ns, dwm_flush                               (preview win.rs)
    input.rs          cursor_pos                                         (preview win.rs)
    hit_test.rs       HitTest: click-through outside a Shape, per window (preview hit_test.rs)
    text.rs           rasterize(text, px) -> Option<TextImage>: GDI grayscale coverage, straight-alpha white (preview demo/text.rs)
    surface.rs        LayerDevice (instance with DxgiFromVisual, adapter, Gpu), LayerSurface (premultiplied
                      swap chain config, resize, reconfigure), opaque_surface for ordinary windows (preview gfx.rs Gfx::new, panel_surface, SurfaceWin)
```

API notes:

- Functions take `HWND`, not a winit `Window`. The phase 2 bars are planned as plain Win32 windows hosting a
  composition tree, so they may not use winit. `hwnd_of` accepts anything with a raw window handle, which covers winit.
- `HitTest::install(hwnd, shape) -> Result<HitTest, String>`, `HitTest::set_shape(&self, shape)`. The preview stores
  the shape in three `static` atomics, so only one window per process can be hit-tested. The bars need two (top bar
  and dock), so the shape moves into a per-subclass box passed as `dwRefData`, and `Drop` removes the subclass. One
  window behaves exactly as before. This is the only API change in the plan that is not a pure move, and it is needed.
- Stays in the preview (`tools/glass-preview/src/win.rs`, about 80 lines): `set_capture_exclusion` (the legacy live
  mode with display affinity, which the product rejects), `HIDE_CALLS` (a self-test counter around
  `dbb_win::window::hide` and `show`), and `spawn_hotkey` / `HOTKEY_NAME` (a tool hotkey).
- Later, not part of this plan's packages: `capture/` (D3D11 device, capture item, staging `Reader`, a generic
  session, one-shot grab), `watch.rs` (frame watcher, a test tool), `backdrop.rs` (`BackdropSource`, `BackdropFrame`,
  `SourceContext`, `Wake`, from live-backdrop `source.rs`). They move once the live-backdrop spike has picked a source
  and reconciled its `sys/capture.rs` with the preview's `capture/` (WP-L).

## Module split maps

Format: **target file**: content (old line range in the 2026-12-04 snapshot). "+ re-exports" means the parent module
re-exports every name that was `pub` at the old path, so wave 2 changes no caller.

### dbb-glass (WP2a, WP2b, WP3)

`layers.rs` (1622) → `layers/` in WP2a, renamed to `scene/` in WP3:

| target | content (old lines) |
|---|---|
| `mod.rs` | module doc (1-21), `Scene` struct (336-363), `impl Scene` public: `new`, `set_output`, `set_backdrop`, `backdrop_changed`, `insert`, `remove`, `set_z`, `set_visible`, `set_glass`, `set_quad`, `invalidate`, `add_image`, `replace_image`, `remove_image`, `image`, `item`, `item_mut`, `passes`, `stats` (581-884, 1349-1356) |
| `types.rs` | `PassLabel`, `LayerPipelines`, `SceneOutput`, `GlassItem` (+ `draw_rect` 391-399), `ImageId`, `Quad`, `ItemKind` + Debug, `SceneError` + Display, `PrepareStats` (39-123, 158-232, 391-399) |
| `custom.rs` | `PaintView`, `CustomPaint` (124-157) |
| `item.rs` | `Dirty`, `DestBinding`, `GlassKey`, `GlassGpu`, `QuadGpu`, `CustomGpu`, `ItemGpu`, `ImageEntry`, `Item`, `Work`, `Dest` (236-335); `GlassSetup`, `same_glass`, `quad_params`, `quad_pixel_bounds`, `same_quad`, `quad_draws`, `in_order`, `plan_item` (400-529) |
| `prepare.rs` | `impl Scene`: `prepare`, `write_dirty_uniforms`, `validate`, `plan_mode`, `separate_work`, `replan`, `ensure_work`, `composite_so_far`, `refresh_item`, `create_quad`, `sync_quad`, `prepare_custom`, `build_glass`, `create_glass`, `dest_binding`, `write_glass_uniforms` (885-1348) |
| `encode.rs` | `output_view`, `composite_view_of`, `clip`, `paint_view`, `texture_view`, `pass_labels` (364-385, 530-580); `impl Scene`: `encode_composite`, `encode_layer`, `encode`, `glass_gpu`, `encode_snapshot`, `draw_item`, `draw_glass` (1357-1594); `reset_viewport`, `begin_pass` (1595-1622) |

`plan.rs` (908) → WP2a:

| target | content (old lines) |
|---|---|
| `geom.rs` (crate root, new) | `RectF` + `pixel_bounds`, `right`, `bottom`, `is_empty`, `intersect`, `intersects`, `union`, `grow`, `clamp` (18-135); `Rect` moves here from `gpu.rs` (10-17), and `gpu.rs` re-exports it until WP3; tests `rect_helpers`, `pixel_bounds_of_float_rects` (875-908) |
| `plan/mod.rs` | `ItemId` (13), `footprint`, `PlanMode`, `GlassGeom`, `PlanItem`, `sort_items`, `Source`, `GlassPlan`, `Step`, `Plan`, `plan` (136-384); re-exports the geom helpers until WP3 |
| `plan/tests.rs` | the other tests (385-874) |

WP3 then moves `layers/` to `scene/` and `plan/` to `scene/plan/` with `git mv`, deletes the wave-2 re-exports, and
fixes the imports.

`params.rs` (840) → WP2b:

| target | content (old lines) |
|---|---|
| `params/mod.rs` | `GLASS_W`, `GLASS_H`, uniform size constants (9-10, 87-89), `GlassParams` + `Default` (100-224), `min_side`, `with_blur`, `draw_rect` (308-314, 374-418); `RefParams` (11-86) stays here until WP3 moves it to `reference/params.rs` |
| `params/resolve.rs` | `MIN_MARGIN_PX`, the veil constants (91-99), `Resolved` + methods, `sigma_rel`, `lerp`, `smoothstep` (225-307), `resolve` (315-373) |
| `params/pack.rs` | `pack` (419-506) |
| `params/names.rs` | `set` (507-558); WP3 adds `ParamError` |
| `params/tests.rs` | tests (561-840) |

`content.rs` (716) → WP2b: `quad.rs` (19-162 with `View`, `quad_bounds`, `Fill`, `QuadParams`, `premultiplied`; tests
`scissor_clips_to_destination`, `quad_bounds_floor_and_ceil`, `quad_pack_layout`), `image.rs` (163-275; test
`premultiply_rounds_to_nearest`), `binding.rs` (276-358), `pipeline.rs` (359-638), and `mod.rs` (module doc 1-17 +
re-exports).

`reference.rs` (354) → WP3: `reference/mod.rs` (1-166), `reference/layer.rs` (167-354), `reference/params.rs`
(`RefParams` from `params/mod.rs`). `glass.rs` (268) → `renderer.rs` in WP3, unsplit.

`tests/layers.rs` (2173) → WP2c, `tests/scene/` as **one** test binary (`tests/scene/main.rs` declares the modules), so
the link cost of a test binary is paid once:

| target | content (old lines) |
|---|---|
| `support.rs` | constants, `Ctx` + methods, `make_backdrop`, `view_of`, `glass`, `pair`, `QuadSpec`, `Spec`, `Layout`, `quad_of`, `flat`, `textured`, `checker`, `icon`, `dock`, `sandwich`, `differing`, `max_diff`, `over_on_cpu`, `LayerStats`, `layer_stats`, `crop` (1-562); `px`, `inside`, `paint_rect`, `paint_checker`, `MAGENTA8`, `check_zone` (1300-1357); `solid_image` (1635-1639) |
| `single_glass.rs` | 565-724 |
| `stacking.rs` | 725-827 |
| `layer_mode.rs` | `layer_scenes` and 828-1035 |
| `events.rs` | 1036-1227 |
| `errors.rs` | 1228-1299 |
| `content_items.rs` | 1358-1634 |
| `images.rs` | 1640-1981 |
| `custom.rs` | 1982-2173 |

`tests/content.rs` (710) → WP2c, `tests/content/`: `support.rs` (1-106), `quads.rs` (108-563), `blit.rs` (564-710).

### glass-lab (WP4)

| target | content (old file and lines) |
|---|---|
| `main.rs` | module doc, mods, `main`, `run` (main.rs 1-40, 98-208) |
| `cli.rs` | `Args`, `parse_args` (main.rs 42-96); default `--out` becomes `CARGO_MANIFEST_DIR/out` |
| `default_run.rs` | `render_set`, `print_edge_profiles`, `changed_outside` (main.rs 210-282, 385-472) |
| `checks/mod.rs` | the check modules |
| `checks/blur.rs` | `BlurCheck`, `BLUR_CHECKS`, `blur_checks` (main.rs 284-384) |
| `checks/edge.rs` | edge_check.rs, whole |
| `checks/diagnose.rs` | diagnose.rs, whole (the CPU replica; name kept, docs refer to it) |
| `checks/look/mod.rs` | `LUMA`, `luma_of`, `verdict`, `glass_rect`, `inner_half`, `mean_rgb`, `luma_rgb`, `saturation` (look_check.rs 1-89) + their tests |
| `checks/look/adaptivity.rs` | `Measure`, `Case`, `ADAPTIVITY`, `adaptivity` (90-227) |
| `checks/look/bands.rs` | `box_filter`, `Bands`, `BAND_CONTEXT`, `bands`, `blurred_mean_luma` (228-367) + tests |
| `checks/look/sweep.rs` | `Limit`, `SWEEP`, the sweep constants, `straight_inset`, `appearance_sweep` (368-581) + tests |
| `bench/mod.rs` | `FRAMES`, `WARMUP`, `Stats`, `stats`, `Timings`, `measure`, `measure_timed` (bench.rs 1-148) |
| `bench/single.rs` | `Row`, `bench_final`, `bench_reference`, `bench_floor`, `cell`, `run` (149-398) |
| `bench/layers.rs` | `L1_TOLERANCE_US`, `SceneRow`, `bench_scene`, `run_layers` (20, 399-599) |
| `layers_demo/mod.rs` | doc, z constants, `centre_of`, `SCENES`, `work_region`, `run` (layers_demo.rs 1-60, 560-643) |
| `layers_demo/layout.rs` | `Placed`, `Dock`, `Layout`, `Builder`, `WHITE`, `populate`, `extra`, `quad_below`, `composite_scene`, `layer_scene` (61-423) |
| `layers_demo/render.rs` | `Ctx`, `Rendered`, `scene_error`, `composite`, `layer`, `canvas_rect` (424-524) |
| `layers_demo/verify.rs` | `exact_pixels`, `check_scene`, `check_refraction` (525-559, 644-789) |
| unchanged | `layers_demo/art.rs`, `layers_demo/checks.rs`, `render.rs`, `backdrop.rs`, `imageio.rs` |

### glass-preview `main.rs` (3267) → WP5a

All `impl Running` blocks go under one parent module `running/`. `Running` is defined in `running/mod.rs`, so the
child files can use its private fields without visibility edits. Types that leave `main.rs` for `cli.rs` and `app.rs`
become `pub(crate)`.

| target | content (old lines) | about |
|---|---|---|
| `main.rs` | module doc and options (1-28), `mod` lines, `main` (194-227) | 80 |
| `cli.rs` | `USAGE`, `DropStyle`, `Args`, `parse_args` (64, 87-98, 109-192) | 140 |
| `app.rs` | `UserEvent` (79-85), `Trace`, `App`, `impl ApplicationHandler` (396-521) | 140 |
| `running/mod.rs` | `Drag`, `Bubble`, `PanelWin`, `Backdrop`, `Timing`, `Applied` (233-281), `FrameRec`, `Running` (327-394), small accessors `window_pos` … `failure_exit` (737-815) | 230 |
| `running/startup.rs` | `Running::new` (524-736), split into private `load_settings` (529-552), `create_bubble`, `create_panel`, then the existing tail; `initial_snapshot`, `show_first_time` (816-850) | 260 |
| `running/refresh.rs` | `EXCLUDE_*` (70-77), `RefreshOrder` (99-107), `RectHistory` (283-325), `read_snapshot_region`, `install_backdrop`, `restore_backdrop` (851-910), `exclude_margin`, `record_rect`, `exclusion_regions`, `refresh_backdrop`, `refresh_with`, `refresh_around`, `end_drag` (951-1147) + the `rect_history` test | 370 |
| `running/live.rs` | `set_live`, `start_live`, `on_capture`, `follow_bubble` (1148-1251) | 105 |
| `running/apply.rs` | `scheme_measure`, `scheme_retarget`, `apply_scheme_value` (911-950), `apply_settings`, `resize_bubble`, `run_action`, `save_frame` (1252-1365) | 160 |
| `running/bubble.rs` | `bubble_event`, `wheel_resize`, `render_bubble` (1366-1589), `surface_state` (3142-3153) | 240 |
| `running/panel_window.rs` | `panel_stats_changed`, `panel_event`, `refresh_stats`, `render_panel` (1590-1784) | 195 |
| `running/schedule.rs` | `STATS_INTERVAL`, `IDLE_AFTER`, `INITIAL_SNAPSHOT_DELAY` (66-68), `schedule` (1785-1840) | 65 |
| `running/selftest/mod.rs` | module list | 5 |
| `running/selftest/snapshot.rs` | `Snapshot`, `SnapPhase`, `SNAPSHOT_TIMEOUT`, `SNAPSHOT_FAILED` (`pub(crate)`, read by `main`), `fail_snapshot`, `snapshot_on_live_capture`, `snapshot_on_render`, `snapshot_wake` (1841-1970), `snapshot_baseline`, `show_probe` (2182-2208) | 165 |
| `running/selftest/snapshot_checks.rs` | `glass_rect`, `check_hit_test`, `check_scheme`, `check_stage_follows_appearance`, `check_demo` (1971-2181) | 210 |
| `running/selftest/snapshot_files.rs` | `finish_snapshot_frozen`, `finish_snapshot_live`, `write_snapshot_files` (2209-2529) | 320 |
| `running/selftest/drop_test.rs` | `DropTest`, `DropPhase`, `DropRun`, `DROP_*`, `impl DropTest` (2530-2597, 2635-2680), `impl Running` drop test (2704-3049) | 450 |
| `running/selftest/drop_analysis.rs` | `Gap`, `analyse_gap`, `count_magenta`, `magenta_bbox` (2598-2634, 2681-2703) + the three gap tests | 110 |
| `pixels.rs` | `DiffStats`, `diff_stats`, `magenta_fraction`, `layer_coverage`, `unpremultiply`, `save_png` (3058-3137) + tests `unpremultiply_restores_colour`, `diff_counts_only_big_changes` | 110 |
| `report.rs` | `yes_no`, `abs`, `ms`, `utc_stamp` (3050-3057, 3138-3141, 3154-3183) + test `stamp_is_well_formed` | 60 |

### glass-preview other files → WP5b

| old file | target files (keep every old `pub` path through re-exports in `mod.rs`) |
|---|---|
| `capture.rs` (1025) | `capture/mod.rs`: doc, constants, `Region`, `D3d`, `capture_item`, `frame_texture`, `lock` (1-135, 880-883). `capture/reader.rs`: `Reader` (136-227). `capture/snapshot.rs`: `Frozen`, `GrabInfo`, `Session`, `SessionShared`, `PendingGrab`, `Snapshotter` (228-545). `capture/watch.rs`: `WatchFrame` … `FrameWatcher` (546-675). `capture/live.rs`: `Captured`, `CaptureStats`, `CaptureInfo`, `Shared`, `Held`, `Inner`, `InnerCell`, `Capture`, `impl Inner` (676-879, 884-1025) |
| `gfx.rs` (698) | `gfx/mod.rs`: `MIN_STAGE_PX`, `stage_px`, `window_size`, `BACKDROP_FORMAT`, `Gfx`, `SurfaceWin`, `PresentInfo` + tests (1-220, 654-698). `gfx/bubble_scene.rs`: `clear_colour`, `Scene` (221-494). `gfx/offscreen.rs`: `render_offscreen`, `composite_over`, `bgra_to_rgba_opaque` (495-541). `gfx/timer.rs`: `GpuTimer` (543-652), which moves on to `dbb_glass::timer` in WP6a |
| `settings.rs` (666) | `settings/mod.rs`: paths, `Card`, `SchemeMode`, `Settings` + methods (1-192). `settings/fields.rs`: `Group`, `Field`, `FIELDS`, `is_default` (193-388). `settings/json.rs`: `number`, `FILE_VERSION`, `to_json`, `from_json`, `load_file`, `save_file` (389-492). Tests go with what they test |

Optional, not planned: renaming the preview's `gfx::Scene` to `BubbleScene` (it clashes with `dbb_glass::Scene` when
read). It would touch WP5a's and WP5b's files at once, so do it in WP6b or not at all.

## Migration plan

### Common rules (every package)

- Precondition for everything: the audits and the live-backdrop work are finished and committed, and `git status` is
  clean. No `glass-preview.exe` is running.
- Moves use `git mv` (files keep their history). New files are added only for content split out of a moved file. Do
  not rewrite a file and delete the old one.
- No behaviour change. Allowed changes: paths, `mod` / `use` lines, visibility needed by a split (`pub(super)`,
  `pub(crate)`), doc comments, and the changes a package lists explicitly.
- Build rules of `AGENTS.md`: `cargo check` while iterating; at the end, once: `cargo test --workspace` and
  `cargo clippy --workspace --all-targets`. Use a foreground shell with a 900000 ms timeout (WP1: the first build
  recompiles the unified variants). No `--release`, no `cargo update`, no `cargo clean` (it would delete the baseline
  in `target/`).
- Each package ends with its own commit by the coordinator (agents do not commit unless the owner says so), so the
  next package starts from a clean tree.

Shared acceptance block **A** (after WP1 all commands run from the repo root unless stated):

```powershell
cargo check --workspace --all-targets
cargo test --workspace                     # GPU tests need the owner's adapter, as today
cargo clippy --workspace --all-targets     # warnings: no more than the WP0 baseline (expected 0)
```

PNG check **P** (needed when a package touches `dbb-glass` or `glass-lab`):

```powershell
function Get-PngHashes([string]$dir) {      # $dir holds the out/ folder
  Push-Location $dir
  try {
    Get-ChildItem out -Recurse -Filter *.png | Sort-Object FullName | ForEach-Object {
      "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash, $_.FullName.Substring((Get-Location).Path.Length + 1)
    }
  } finally { Pop-Location }
}
$b = 'E:\project\desktop-but-better\target\restructure-baseline'
$o = "$b\check-<WP>\out"                    # a fresh folder per package, so no stale PNG can pass
# from tools/glass-lab (from spikes/glass-shader in WP0, with plain `cargo run --`):
cargo run -p glass-lab -- --out $o
cargo run -p glass-lab -- --out $o --appearance-sweep
cargo run -p glass-lab -- --out $o --layers
Compare-Object (Get-Content "$b\png.sha256") (Get-PngHashes "$b\check-<WP>")   # must print nothing
```

All three runs must exit 0. Run on the owner's machine: the wallpaper backdrop is the Windows stock image.

### Packages

| WP | wave | owns (files) | content | acceptance |
|---|---|---|---|---|
| **0 Baseline** | 0 | `target/restructure-baseline/*` only | In each spike, run `cargo test` (plus `cargo test -- --list`) and `cargo clippy --all-targets` and save the test names, pass counts and warning counts (`tests.txt`, `clippy.txt`). Run the three glass-shader runs twice, into `run1\out` and `run2\out`, then hash both. `png.sha256` = run1. Files that differ between run1 and run2 are nondeterministic: list them in `nondeterministic.txt` and leave them out of `png.sha256`. Diff `png.sha256` against the given `png-baseline-retune.sha256` (other session's scratchpad) and report the differences: the audits may have changed the look on purpose. Also save `lines.txt` (line counts), `outline.txt` (the item outline of every file in the split maps, to find items by name), `features.txt` (`cargo tree -e features -i wgpu` per spike) | Files exist; run1 = run2 apart from the listed files; every run exits 0 |
| **1 Workspace and moves** | 1 | root `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `AGENTS.md` (build section), the four `Cargo.toml`s, `THIRD_PARTY_NOTICES.md` (paths), a one-line pointer note at the top of the four docs that cite `spikes/` paths, `use glass_shader` lines everywhere | 1) `git mv spikes/glass-shader tools/glass-lab`, then `git mv` the library parts (`shaders/`, `tests/`, `src/{lib,blur,content,glass,gpu,layers,params,plan,reference}.rs`) to `crates/dbb-glass/`. `out/` stays with the tool. 2) `git mv spikes/glass-preview tools/glass-preview`. 3) Root workspace as sketched; members use `workspace = true`; packages `dbb-glass` (lib), `glass-lab` (bin, was `glass-shader`), `glass-preview`, `live-backdrop` (joins). 4) Lock merge as in "Lock file". 5) Replace `glass_shader` with `dbb_glass` in every `use` (live-backdrop included). Fix `live-backdrop`'s path dependency. 6) Fix `.cargo/config.toml`. 7) READMEs: glass-shader README goes to `tools/glass-lab/README.md`; a 10-line `crates/dbb-glass/README.md` points to it until WP7; fix the run commands (`cargo run -p ...`). 8) `AGENTS.md`: build section paths and commands; add "Code layout: see docs/code-structure.md" | A; P; `cargo tree -e features -i wgpu --workspace` shows **one** wgpu 30.0.2 with one feature set; `cargo tree -i png` / `-i image` versions as in WP0; `glass-preview` and `live-backdrop` build; `target/` is the only target dir |
| **2a Scene split** | 2 | `crates/dbb-glass/src/{lib.rs, gpu.rs, layers.rs → layers/, plan.rs → plan/, geom.rs (new)}` | Split maps "layers.rs" and "plan.rs". Old paths stay valid through re-exports | A; P |
| **2b Params and content split** | 2 | `crates/dbb-glass/src/{params.rs → params/, content.rs → content/}` | Split maps "params.rs" and "content.rs". `lib.rs` is untouched (`pub mod params; pub mod content;` stay valid) | A; P; same test count as WP0 |
| **2c Library tests split** | 2 | `crates/dbb-glass/tests/**` | `tests/layers.rs` → `tests/scene/`, `tests/content.rs` → `tests/content/`, using today's public paths | A; same GPU test names and count as WP0 (`cargo test -p dbb-glass -- --list`) |
| **4 glass-lab split** | 2 | `tools/glass-lab/src/**` | Split map "glass-lab". The default `--out` becomes manifest-relative (owner decision 4) | A; P; `cargo run -p glass-lab -- --bench --no-render` prints the table (numbers are not compared) |
| **5a Preview main split** | 2 | `tools/glass-preview/src/main.rs` + new `cli.rs`, `app.rs`, `running/**`, `pixels.rs`, `report.rs` | Split map "main.rs". `Running::new` gets its three private helper fns. Uses `capture::`, `gfx::`, `settings::` paths as they are | A; preview unit tests the same names and count; `main.rs` under 100 lines; no file over 600 |
| **5b Preview capture, gfx, settings split** | 2 | `tools/glass-preview/src/{capture.rs, gfx.rs, settings.rs}` → folders | Split map "other files"; every path `main.rs` and `running/` use stays valid | A; the same preview tests pass |
| **3 Public API** | 3 | all of `crates/dbb-glass/**` (not `tests/` content beyond imports), import lines in `tools/**`, `spikes/live-backdrop/**` and lib tests, the `Cargo.toml`s (features), `THIRD_PARTY_NOTICES.md`, the "Files" sections of the three READMEs | `git mv layers/ scene/`, `plan/ scene/plan/`, `glass.rs renderer.rs`, `reference.rs reference/` (+ `RefParams` into `reference/params.rs`); delete the wave-2 compatibility re-exports; root re-exports + `pub use wgpu`; `#![forbid(unsafe_code)]`; `GpuError`, `ParamError`, `#[non_exhaustive]` on the four errors; feature `reference` (glass-lab and preview turn it on); MIT headers on the derived `.rs` files; notices table; fix every consumer | A; P; `cargo check -p dbb-glass --all-targets` (feature off) and `cargo check -p dbb-glass --all-targets --features reference` both clean; `cargo doc -p dbb-glass --no-deps` builds |
| **6a Shared pure pieces into dbb-glass** | 4 | `crates/dbb-glass/src/{lib.rs, shape.rs, scheme.rs, timer.rs}` (new by `git mv`), preview: `shape.rs`, `scheme.rs`, `settings/mod.rs` (SchemeMode), `gfx/timer.rs`, `gfx/mod.rs`, `demo.rs` (`glyph_level`), `hit_test.rs` and `running/*` import lines | `git mv` preview `shape.rs` → `dbb-glass/src/shape.rs`, `scheme.rs` → `dbb-glass/src/scheme.rs` (with `SchemeMode`, `glyph_level` and the two glyph constants), `gfx/timer.rs` → `dbb-glass/src/timer.rs` (`GpuTimer` renamed `PassTimer`; the query-set label becomes a `new` argument, and the preview passes its old label). Their unit tests move with them | A; P; the moved tests run under `cargo test -p dbb-glass` |
| **6b dbb-win** | 5 | `crates/dbb-win/**` (new), root `Cargo.toml` (members), preview: `win.rs`, `hit_test.rs` (moved away), `demo/text.rs` (moved away), `demo.rs`, `gfx/mod.rs`, `running/*` call sites | New crate as in "dbb-win". `git mv` preview `hit_test.rs` → `dbb-win/src/hit_test.rs` (per-window state), `demo/text.rs` → `dbb-win/src/text.rs`; the rest of `win.rs` is split as listed; `Gfx::new` / `panel_surface` / `SurfaceWin` → `dbb_win::surface` | A; `cargo test -p dbb-win` (text and hit-test shape tests); preview compiles; no desktop run yet |
| **7 Library docs and example** | 5 | `crates/dbb-glass/src/**` doc comments only, `crates/dbb-glass/{README.md, examples/, .gitignore, Cargo.toml (dev-deps)}`, `tools/glass-lab/README.md` (library sections move out), root `README.md` (a "Layout" section) | Crate and module docs, `#![warn(missing_docs)]` with 0 warnings, the runnable doc examples, `examples/render_png.rs`, README split (library parts: pipeline, look, parameters, layers semantics, library target, files; tool parts: usage, checks, cost, bench rows), root README layout tree | A; P; `$env:RUSTDOCFLAGS='-D warnings'; cargo doc -p dbb-glass --no-deps --all-features`; `cargo test -p dbb-glass --doc`; `cargo run -p dbb-glass --example render_png` exits 0 and prints `wgpu errors: 0` |
| **8 Final verification** | 6 | `docs/code-structure.md` (status line), the READMEs (numbers only) | Full block A and P. Line-count table: no source file over about 600 lines except the ones this doc lists as kept. Then, **once**, while the owner is not using the desktop, from `tools/glass-preview`: `cargo run -p glass-preview -- --snapshot out/snapshot.png`. Compare its "render: last frame CPU" line with the preview README (see "Risks", profile). Report | A; P; `--snapshot` exits 0; `git status` shows only moves and the listed edits |
| **L live-backdrop onto the libraries** | later (done, see status) | `spikes/live-backdrop/**`, then `crates/dbb-win/**` | Only when the live-backdrop work pauses. Replace its `sys/win.rs` helpers, `hit_test.rs` + `Shape`, the surface setup and the timer in `glass.rs` with `dbb-win` and `dbb-glass` versions. When LB1 or LB2 has picked a source: reconcile its `sys/capture.rs` with the preview's `capture/` into `dbb_win::capture`, and move `source.rs` (`BackdropSource`, `BackdropFrame`, `Wake`, `SourceContext`) and the chosen source into `dbb_win::backdrop`; the preview's snapshot mode then uses it | its own self-tests (A1, A4) as in `live-backdrop.md`; A |

**WP-L status.** *L1 done (uncommitted):* `dbb_win::backdrop` (`crates/dbb-win/src/backdrop/`, 19 files, none over 415 lines) holds what the spike proved, lifted from the committed spike code (HEAD), behaviour unchanged: the `BackdropSource` trait, `SourceContext`, `Wake`, `BackdropFrame` / `FrameData` (CPU and GPU frames), `ThumbnailMirror` (mirror window, `ThumbTracker` on a WinEvent thread, `ThumbSet`, the fidelity rule in `fidelity.rs`, grown thumbnails with DPI-scaled shadow margins 48 / 40 / 48 / 88), `WindowFeed` (WGC window capture, CPU readback or GPU path), `share` (`SharedRing`, `GpuFrame`, `GpuHandles`: shared NT-handle textures and two shared fences wrapped for wgpu through the hal), `FrameCap` (60 fps pacing), `FullscreenWatcher` / `current` (fullscreen detection, a callback instead of a winit proxy), errors as `BackdropError`. `dbb_win::surface` gained `PresentRequest` / `LayerDevice::with_present` (`Mailbox` when offered, else `AutoVsync`, reported in `PresentChoice`); `LayerDevice::new` is still `AutoVsync`. Root `Cargo.toml` gained `Win32_UI_Accessibility` (typed `SetWinEventHook`). Left out on purpose: LB1 (host backdrop mirror), probes, frame ring, FeedStats timing, env-var diagnostics, selftest code, `HideMode::Alpha`, `PokeMode`, the desktop-tree log. Two changes beyond a lift: `BackdropSource::set_region` returns `Result` and now restarts the capture session at the new size (the spike never did; unmeasured), and the tracker acknowledges `Region` as well as `Pause` / `Resume`. *L2 done (uncommitted, built and unit-tested, not run on the desktop):* glass-preview's live mode runs `ThumbnailMirror` (CPU frames, 60 fps `FrameCap`, `set_region` on move and resize); `set_capture_exclusion`, `--no-exclude` and `capture/live.rs` are gone. Not done, on purpose: `LayerDevice::with_present(.., Mailbox)` and the GPU path (`GpuFrame`) for the preview. *L3 done (uncommitted, built, unit-tested and clippy-clean; no desktop run, the owner was using the machine):* the animator moved into the library and the spike runs on the libraries.

* **Library, `dbb_win::backdrop::anim`** (`mod.rs` Kind / Animation / Animator, `pose.rs` the integer layout of a pose, `curves.rs` + `measured.rs` DWM's measured curves as data, `clock.rs` the compositor-frame clock thread that runs only while an animation does, `settings.rs` `AnimOptions` / `KindSwitches` / the user's two animation settings, `eligibility.rs` which windows DWM animates). **Minimise, restore, maximise and restore-down** (LB2b-4, gate not met) are in the library behind `KindSwitches`, **off by default**; open, hide and close are on. The owner decides later.
* **Library, merged from the spike:** `tracker/` (`mod.rs` the core and events, `animate.rs` starting and ticking animations, `exit.rs` the pure rules for leaving windows, `stats.rs`, `command.rs`) with held-back rebuilds while a window leaves, the animation start time taken from the hook (`Event::Window::at`), and the `Destroy` fix (a destroyed window is not top-level any more when the callback runs); `thumbs.rs` with poses, the fit, `would_drop_leaving`; `windows_set.rs` (`Behind { entries, order }`, `Rules`, `frame_bounds`, `visible_region`); `mirror_window.rs` (the mirror window, which forwards `WM_SETTINGCHANGE`); `tap.rs`.
* **New public API:** `MirrorOptions` (`shadows`, `occlusion_cull`, `window_filter`, `anim`) and `AnimOptions` (`enabled`, `kinds`, `fps_cap`, `lead_frames`) in `SourceContext::options`, replacing the spike's environment variables (the library reads none); `FrameTap` / `TapFrame` in `SourceContext::tap` (every OS frame's pixels for tests, nothing in the product); `ThumbnailMirror::{tracker, window, event_stats}`; `MonitorInfo::refresh_hz` and `monitor::secondary_monitor`; `capture::{item_for_monitor, bgra_staging, SessionOptions::every_frame}`; `clock::thread_cycles`; `share::fill_off_monitor` public; `mirror_window::create_hidden_window`.
* **Spike:** deleted `sys/capture.rs`, `share.rs`, `wgc.rs`, `mirror.rs`, `mirror_thumbs.rs`, `thumb_tracker.rs`, `windows_set.rs`, `shadow_margin.rs`, `pacing.rs`, `fullscreen.rs`, `hit_test.rs`, `anim*.rs` (the animator), and the LB1 host-backdrop mirror (`mirror_backdrop.rs`, `--source mirror-backdrop`, `--poke`, `--hide alpha`; a negative result, in the git history). The glass uses `dbb_win::surface::LayerDevice` (`Mailbox` present) and `dbb_glass::PassTimer`, the input window `dbb_win::hit_test::HitTest`. The rest is grouped by domain: `harness/`, `sources/`, `stage/`, `measure/`, `selftest/{support,latency,fidelity,shadow,anim,gates}`; no file over 600 lines (see the spike README, "Files"). The environment switches became CLI options (`--anim`, `--anim-play`, `--shadows`, `--occlude`, `--thumb-only`, `--thumb-skip`, `--present`).
* **The temporary `dbb_glass::glass` alias is removed.**
* **Gates that must be re-run against the library code** (the spike's numbers for LB2, LB4, LB2b-1 and LB2b-3 stand for the old copies; list in the spike README, "Re-running the gates after WP-L3"): fidelity, cadence, drag (A3, GPU path), idle (A4), cap, fullscreen, shadow (and its negative control), anim-window for open, hide and close (and its negative control), order, popups, desktop, mica, clicks, A1.

### Order and parallel work

```text
wave 0   WP0
wave 1   WP1
wave 2   WP2a | WP2b | WP2c | WP4 | WP5a | WP5b        six packages, disjoint files
wave 3   WP3
wave 4   WP6a
wave 5   WP6b | WP7                                   disjoint: dbb-win + preview  vs  dbb-glass docs + READMEs
wave 6   WP8
done     WP-L
```

Why the waves look like this:

- WP1 touches every crate's manifest and every `use glass_shader` line, so it runs alone.
- In wave 2, each package owns its files. Each keeps every path its neighbours use: `pub use` re-exports in
  `dbb-glass`, and `mod` names unchanged in the preview. The only shared file, `dbb-glass/src/lib.rs`, belongs to
  WP2a. READMEs are not touched in wave 2; WP3 rewrites the "Files" sections once the names are final.
- WP3 renames modules that glass-lab, the preview and live-backdrop import, so it runs after the splits and alone.
- WP6a and WP6b both edit preview call sites, and 6b's hit test needs 6a's `Shape`, so they run in sequence.
- WP7 edits only doc comments in `dbb-glass` and the library README, while WP6b edits `dbb-win` and the preview, so
  they can run side by side. If WP7 grows too large, split off "README split" as WP7b, also in wave 5.
- If WP3 is too large for one session, split it in the same wave and in sequence. WP3a: renames, re-exports and
  consumer imports. WP3b: errors, `reference` feature, headers, notices.

## What the top bar and dock import (usage sketch)

Types and calls only. This checks that the API fits: a bar with a glass panel, icons, a CPU text label, a live backdrop
source, automatic scheme and the appearance setting. Names marked *(later)* arrive with WP-L.

```rust
use dbb_glass::{
    wgpu, scheme, Alpha, Fill, GlassItem, GlassParams, ItemId, ItemKind, LayerPipelines, Quad, RectF, Scene,
    SceneOutput, SchemeMode, SchemeState, Shape,
};
use dbb_win::{dpi, hit_test::HitTest, surface::{LayerDevice, LayerSurface}, text, window};
use dbb_win::backdrop::{BackdropSource, BackdropFrame};          // (later)

struct Bar {
    dev: LayerDevice,             // wgpu instance (DX12, DirectComposition swap chains), adapter, dbb_glass::Gpu
    surface: LayerSurface,        // premultiplied-alpha swap chain of the bar window
    backdrop: wgpu::Texture,      // the region behind the bar: window grown by the blur reach, BGRA
    scene: Scene,
    panel: ItemId,
    icons: Vec<ItemId>,
    clock: ItemId,
    params: GlassParams,
    scheme: SchemeState,
    mode: SchemeMode,             // Auto | Light | Dark, from the user's settings
    hit: HitTest,
    source: Box<dyn BackdropSource>,                          // (later)
}

impl Bar {
    fn new(hwnd: windows::Win32::Foundation::HWND, window: [u32; 2], reach: u32, appearance: f32) -> Result<Self, String> {
        dpi::make_dpi_aware();
        let (dev, surface) = LayerDevice::new(window::surface_target(hwnd), window)?;
        let gpu = &dev.gpu;
        let pipes = LayerPipelines::new(&gpu.device, &gpu.queue);           // once per device
        let region = [window[0] + 2 * reach, window[1] + 2 * reach];
        let backdrop = gpu.backdrop_texture("bar backdrop", region[0], region[1], wgpu::TextureFormat::Bgra8Unorm);
        let mut scene = Scene::new(gpu, &pipes, &backdrop, SceneOutput::Layer {
            origin: [reach as i32, reach as i32], size: window, clear: wgpu::Color::TRANSPARENT,
        });

        let params = GlassParams {
            size_px: [1280.0, 37.0], corner_radius_px: 18.5, appearance,      // the user's Appearance setting
            ..GlassParams::default()
        };
        let centre = [(region[0] / 2) as i32, (region[1] / 2) as i32];
        let panel = scene.insert(0, ItemKind::Glass(GlassItem { centre, params: params.clone() }));

        let mut icons = Vec::new();
        for (i, rgba) in app_icons_rgba(32).iter().enumerate() {              // shell icons, rasterised at DPI
            let img = scene.add_image(gpu, rgba, 32, 32, Alpha::Straight).map_err(|e| e.to_string())?;
            icons.push(scene.insert(10, ItemKind::Quad(Quad {
                rect: RectF { x: 24.0 + 40.0 * i as f32, y: 2.5 + reach as f32, w: 32.0, h: 32.0 },
                corner_radius_px: 7.0, fill: Fill::Solid([1.0; 4]), image: Some(img), opacity: 1.0,
            })));
        }

        let label = text::rasterize("12:41", 15).ok_or("no text")?;          // CPU text, white + coverage alpha
        let label_img = scene.add_image(gpu, &label.rgba, label.size[0], label.size[1], Alpha::Straight)
            .map_err(|e| e.to_string())?;
        let ink = scheme::glyph_level(1.0);                                   // near black on the light veil
        let clock = scene.insert(10, ItemKind::Quad(Quad {
            rect: RectF { x: 1200.0, y: 10.0 + reach as f32, w: label.size[0] as f32, h: label.size[1] as f32 },
            corner_radius_px: 0.0, fill: Fill::Solid([ink, ink, ink, 1.0]), image: Some(label_img), opacity: 1.0,
        }));

        let hit = HitTest::install(hwnd, Shape::from_params(&params))?;      // clicks outside the glass fall through
        let source = dbb_win::backdrop::create(/* chosen source */)?;         // (later)
        Ok(Self { dev, surface, backdrop, scene, panel, icons, clock, params,
                  scheme: SchemeState::new(1.0), mode: SchemeMode::Auto, hit, source })
    }

    /// The source woke the UI thread: a new backdrop frame is waiting. Event-driven: nothing runs otherwise.
    fn on_backdrop(&mut self, now: std::time::Instant) {
        if let Some(frame) = self.source.take() {                            // (later)
            upload_bgra(&self.dev.gpu.queue, &self.backdrop, &frame);       // write_texture, same texture
            self.scene.backdrop_changed();
            if let Some(luma) = scheme::mean_luma(&frame.bgra, frame.region.size(), Shape::from_params(&self.params)) {
                self.scheme.measure(luma);                                   // CPU, once per changed frame
            }
            self.source.recycle(frame.bgra);
        }
        if self.scheme.retarget(self.mode, now) || self.scheme.advance(now) {
            self.params.scheme = self.scheme.value();                        // uniform write only, no rebuild
            let centre = /* unchanged */ [0, 0];
            self.scene.set_glass(self.panel, &GlassItem { centre, params: self.params.clone() });
        }
        self.draw();
    }

    fn set_appearance(&mut self, appearance: f32) {                         // a settings change
        self.params.appearance = appearance;                                 // rebuilds the blur chain inside prepare
        /* set_glass(panel, ...) as above */
    }

    fn draw(&mut self) {
        let gpu = &self.dev.gpu;
        if !self.scene.prepare(gpu).unwrap_or(false) { return; }            // nothing changed: no frame
        let frame = self.surface.current_texture();                         // swap chain image
        let view = frame.texture.create_view(&Default::default());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        self.scene.encode_layer(&mut enc, &view, None);
        gpu.queue.submit([enc.finish()]);
        frame.present();
    }
}
```

What the sketch shows:

- Everything the bar draws goes through `dbb_glass::Scene`. The bar never touches a blur chain, a shader or a
  uniform layout.
- The bar's only wgpu calls are device and texture plumbing (`write_texture`, an encoder, `present`). `GlassParams`,
  `Quad`, `Fill`, `RectF` and the ids hold no wgpu types. If phase 2 picks D3D11, only `Scene::new`, `prepare` and
  `encode_*` change shape (see "Risks").
- The live source, scheme auto and appearance are each a few calls, all event-driven. `prepare` returning `false`
  keeps idle at zero work.
- Helpers the sketch assumes, which phase 2 still has to write: `app_icons_rgba` (shell icons), `upload_bgra` (one
  `write_texture`), `window::surface_target(hwnd)`, a small adapter for a window that has no winit handle, and
  `LayerSurface::current_texture` (a thin wrapper over `surface.get_current_texture()` with the preview's
  outdated/lost handling).

## Risks

- **Untracked files.** `git mv` fails on untracked files, and history would start at the move. Mitigation: commit
  everything before WP1 (owner decision 1).
- **Lock merge changes a version.** A different `png` or `image` version could change PNG bytes. Mitigation: start
  from the preview lock, no `cargo update`, compare versions with `cargo tree` against WP0's `features.txt`; P catches
  the rest.
- **Profile change for the preview.** Today `glass-shader` builds at `opt-level 1` inside the preview (it matched
  `package."*"`, which applies only to non-members) and at 0 in its own CLI. As a member it builds at 0 everywhere. The
  CLI PNGs are unaffected: it was already at 0. The preview's CPU time per frame in debug builds may rise a little.
  WP8 compares the `--snapshot` "render: last frame CPU" line with the README. Do **not** add an `opt-level`
  override for `dbb-glass`: CPU-side `f32` maths built at another opt level could round differently and change the
  hashes.
- **Line numbers drift.** The audits are editing these files now, so every split map is keyed by item name. WP0's
  `outline.txt` gives the agent the current positions.
- **One `vulkan` feature for all** makes the preview and the future bar carry the Vulkan backend (binary size). This
  is fine for tools; for the shell, decide together with the phase 2 GPU API (owner decision 3).
- **The API exposes wgpu** (`wgpu::Texture` and the encoder in `Scene::new` and `encode_*`, `Gpu` fields). The phase 2
  choice between wgpu and D3D11 is open. If D3D11 wins, the renderer is ported and those signatures change. The item
  API (`GlassParams`, `Quad`, `Fill`, ids, `Shape`, `SchemeState`) stays as is.
- **Hit test per window** is the one API change that is not a pure move. It is small and covered by the snapshot
  self-test's `check_hit_test`.
- **GPU tests need an adapter.** They run only on the owner's machine (as today). There is no CI here.
- **`missing_docs`** may produce many warnings; WP7 can split off the README work.
- **Design docs go stale.** `glass-layers.md`, `liquid-glass-look.md`, `live-backdrop.md` and
  `glass-rendering-options.md` cite old paths. They are dated design records, so WP1 adds a pointer note at the top
  of each instead of rewriting them.
- **Concurrent work.** live-backdrop joins the workspace in WP1, and WP1 and WP3 edit its imports. Run them only while
  nobody is working on live-backdrop, and tell its next agent about the new layout (`AGENTS.md` points here).
- **Feature-off builds** (`dbb-glass` without `reference`) are only checked by the explicit `-p dbb-glass` command in
  WP3 and WP8. A workspace build always has the feature on through the tools.

## Owner decisions (2026-12-04)

The owner answered the list below:

- **Names: as proposed.** `crates/dbb-glass`, `crates/dbb-win`, `tools/glass-lab`, `tools/glass-preview`; module
  renames `layers` → `scene`, `glass` → `renderer`.
- **wgpu: DX12-only libraries.** `dbb-glass` and `dbb-win` enable only the `dx12` backend (plus what DirectComposition
  presentation needs). `vulkan` is enabled only by `glass-lab`, which accepts the second wgpu build in `target/`.
  The shell binary later builds without Vulkan. WP0 records the PNG baseline on the backend glass-lab uses by default
  after the move, and reports any byte difference between Vulkan and DX12 renders instead of hiding it.
- **Commits: local, one per step.** The coordinator commits the current work before WP1, then after each package.
  Nothing is pushed.
- **live-backdrop joins the root workspace in WP1.**
- **API details: as proposed.** No prelude, `reference` off by default, no `diagnostics` feature, glass-lab writes to
  its own `out/`.

### Former list (answered above)

1. **Commit the current work before WP1.** The tree must be clean and every file tracked, so `git mv` keeps history.
   Agents do not commit; the coordinator commits after each package.
2. **Names.** `crates/dbb-glass` (the brief's suggestion `liquid-glass` is Apple's product name; `dbb-` matches the
   phase 1 crates), `crates/dbb-win`, `tools/glass-lab` (the CLI, was `glass-shader`), `tools/glass-preview`. The
   module renames `layers` → `scene` and `glass` → `renderer`.
3. **wgpu features.** One shared set **including `vulkan`**, so that everything builds wgpu once and the CLI keeps
   its Vulkan default (the PNG baseline was made on Vulkan). The alternative is DX12-only for the libraries and
   `vulkan` only in glass-lab: a smaller shell binary later, but two wgpu builds in `target/`.
4. **glass-lab `--out` default** moves from "current directory" to the tool's own `out/`, so a run from the repo root
   does not write `./out`. PNG contents are unaffected.
5. **live-backdrop joins the root workspace in WP1** (its own lock removed), instead of staying a separate workspace
   until WP-L.
6. **No prelude; `reference` off by default; no `diagnostics` feature.**

## Alternatives considered

| option | verdict |
|---|---|
| One crate with the tools as `src/bin/*` | rejected: tools would drag egui, `image` and `windows` into the library's dependency list, and the shell would not get a clean library |
| `dbb-glass` + `dbb-win` + a third `dbb-capture` crate now | rejected for now: capture is still being designed in live-backdrop; it becomes `dbb_win::capture` when it settles |
| Keep old module paths as deprecated aliases after WP3 | rejected: every consumer is in this workspace and is fixed in the same package; aliases would only add clutter |
| Move the CPU pixel helpers into a shared module | deferred: each check relies on its own exact rounding; merging them risks changing check results for no runtime gain |
