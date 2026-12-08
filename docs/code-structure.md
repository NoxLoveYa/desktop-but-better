# Code structure: the glass library, its tools, and the plan to get there

Status 2026-12-04: WP0-WP7 done (commits cc4b9ba WP1, eefb6f0 WP2c, 150a236 WP5b, a35a209 WP2a, a9244ab WP4,
35c7294 WP2b, 78e89ee WP5a, a95a1de DX12 default, 7c805a2 WP3a, 9ee3690 WP3b, 535e26d WP6a, f297636 WP6b, e1da77f WP7);
WP8 verified except the desktop `--snapshot` run (the owner runs it); WP-L done (L1, L2 and L3; L3 uncommitted). See "As built" for the deviations
from the plan below. Next: "Style pass 2026-12" (planned 2026-12-06, at the end of this file).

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

## Style pass 2026-12

Status 2026-12-06: **done** (packages T, A to K and Z merged on `main`). Final numbers: 728 `.rs` files in `crates/` and
`tools/`, the largest has 495 lines (none over 500); no non-test function over 80 lines except `dbb-settings`
`rows.rs` `set` (104), a key table that feature work extends, left whole on purpose; the longest test function has 112
lines (limit 120). Z split the last stragglers: `backdrop/win_event_hub.rs` (hub thread to `win_event_hub/hooks.rs`),
`tray/mod.rs` (`tray/deliver.rs`) and nine long functions. `cargo test --workspace`, `cargo clippy --workspace
--all-targets` (0 warnings) and `cargo fmt -p <crate> --check` for the 9 crates pass; the glass-lab PNG hashes (52)
equal `png.sha256`; the test lists of `dbb-win` (438), `dbb-shell` (1082) and `dbb-settings` (55) are equal before and
after Z. `cargo fmt --all --check` still reports `spikes/`, which the pass never formats. The text below is the plan as
it ran. Measured on `main` at 61e40e6; another agent was still editing `dbb-taskbar/src/{sweep.rs,
os/windows/run.rs}` and `dbb-shell/src/appbar.rs`, so their numbers moved a little. **Move code by item name; line
numbers are hints only.**

### Decided by the owner

- Scope: every `.rs` file in `crates/` and `tools/` (sources, integration tests, examples). `spikes/` stay as they are.
- A file has about 500 lines at most, tests included. A function over about 80 lines is split too.
- Unit tests leave the code file: `foo.rs` keeps `#[cfg(test)] mod tests;` and the tests go to `foo/tests.rs`
  (`mod.rs`, `lib.rs` and `main.rs` use the `tests.rs` beside them), so they keep their private access.
- Every crate touched is `cargo fmt` clean and `cargo clippy --all-targets` clean.
- No behaviour change. Public APIs stay the same unless a rename is necessary (this plan needs none).

### Measured (2026-12-06)

The file measure is the one of the brief: `(Get-Content f | Measure-Object -Line).Lines`, which skips blank lines.
The function measure is raw lines from the `fn` line to its closing brace (`fnlen.py` below).

- 51 files are over 500 lines. 202 files hold an inline `mod tests { }`; 4 already use `mod tests;`.
- After moving the tests out, 33 code files are still over 500, and 7 test files are over 500: the new
  `tests.rs` of `dbb-taskbar` `sweep` (949) and `reactor` (942), `dbb-shell` `top_bar/compose` (797),
  `popover/calendar` (559) and `glass_window/gpu` (558), plus the existing `dbb-glass/src/scene/plan/tests.rs` (528)
  and `dbb-glass/tests/scene/support.rs` (549).
- 52 non-test functions are over 80 lines (the longest: `dbb-shell` `app_proc` 201, glass-lab `checks::edge::run`
  195, `dbb-win` example `comp_glass::run` 176). 5 test functions are over 80.
- Every other file is at or under 500 after the tests move out. The closest: `dbb-win/src/backdrop/win_event_hub.rs`
  498, `backdrop/share/ring.rs` 490, `dbb-glass/src/params/tests.rs` 494.

### Rules for the dev agents

**Limits.**

- A file has at most 500 lines (the measure above). Aim for 450 or less in every new file, so the next edit does not
  push it over.
- A function has at most 80 lines (`fnlen.py`). Aim for 60 or less per piece.
- Test functions may keep up to 120 lines: a test reads as one scenario. Above 120, move the setup and the repeated
  asserts into helpers in the same tests file.
- A file that cannot get under 500 without splitting one type's data in two: stop and report. Do not invent a
  layout the plan does not list.

**Layout and names.**

- A module that gets code children becomes a folder: `git mv foo.rs foo/mod.rs`, then cut the parts into
  `foo/<part>.rs`. This is the convention of `popup/mod.rs` and `scene/mod.rs`. The parent's `mod foo;` line does not
  change, so no package edits a parent `mod.rs`, `lib.rs` or `main.rs` it does not own.
- A module whose only child is `tests` stays `foo.rs`, with its tests in `foo/tests.rs`. After `git mv foo.rs
  foo/mod.rs`, the tests path `foo/tests.rs` stays the same.
- Tests over 500 lines become `foo/tests/mod.rs` (shared fakes and helpers, plus one topic) and
  `foo/tests/<topic>.rs`. Topic files start with `use super::*;`.
- New files are named after their domain, in snake case: `layout.rs`, `paint.rs`, `warm.rs`. Never `utils`,
  `helpers`, `misc` or `common`. Never `foo/foo.rs` (clippy `module_inception`).
- A new child must not take a name the file already uses for something else (a `use crate::dock::follow;` makes
  `follow` taken; that is why `app/` has `cursor.rs`, not `follow.rs`). If a planned name is taken, pick another
  domain name and say so in the commit body.
- New child modules are private (`mod paint;`). `pub mod` only where the plan says so (`tray/payload/synth.rs`).
- Inside a new file, items keep their old order.

**Visibility.**

- An item keeps its visibility. A private item, field or method that a sibling file or the parent now needs becomes
  `pub(super)`, never more. A child module sees its ancestors' private items, so code that moves down needs no edit to
  use them.
- An item that was `pub(crate)` or `pub` stays so, and the module root re-exports it at its old path with the same
  visibility (`pub(crate) use paint::glyph_quads;`). Callers outside the package's files do not change.
- No `pub(in path)`, no `#[allow(dead_code)]`, no glob re-exports (`pub use x::*`). Write the names out.
- Struct fields: keep a type in the file that reads its fields. When fields must still cross files, they become
  `pub(super)`.

**Moving code.**

- Move whole items with their doc comments, attributes (`#[cfg(..)]`, `#[allow(..)]`, `#[inline]`), `// SAFETY:`
  comments and plain comments. Each new file starts with one `//!` line saying what it holds.
- Change no function body, except for paths, `use` lines and the splits of long functions below. Do not rename,
  reformat by hand, reorder statements or "tidy" anything.
- Fix relative `include_str!` / `include_bytes!` paths when the file goes one folder down:
  `dbb-glass/src/blur.rs` (`../shaders/blur.wgsl` becomes `../../shaders/blur.wgsl`) and `dbb-win/src/text.rs`
  (`../fonts/...` becomes `../../fonts/...`).
- Test files get only `use` edits: `use super::*;` sees the parent's items and its private `use` imports. When a
  test needs an item that moved into a sibling, import it from there (`use super::paint::glyph_quads;`).
- `#[cfg(test)]` items in code files (for example `FORWARD_LOG` and `WM_APP_TEST_PANIC` in `tray/host.rs`) stay with
  the code they serve.
- `CREDITS.md`: no change. Nothing here comes from another project. `THIRD_PARTY_NOTICES.md`: no change either; no
  file it lists is split. If a package finds it must split one, the new file gets the same MIT header and the package
  stops and reports, so the notices are updated once.
- READMEs and `docs/`: no edits in the packages (several packages share one README). Package Z updates the "Files"
  sections once. Line references in dated design docs stay stale.

**Splitting a long function.** A long function becomes a short one that calls private helpers, in the same order, with
the same arguments. Recipes:

- **`match` dispatch** (window procedures, `Host::handle`, `Ctx::handle`): group the arms into helpers that return
  `Option<LRESULT>` (or `Option<Outcome>`), and call them in the original arm order. `None` falls through to the next
  group. Guards (`WM_TIMER if wp.0 == ...`, `m if owns(m)`) keep their order, so a message still meets the same arm
  first.
- **Paint / layout functions**: one helper per drawn element or group, in drawing order. Ids, z values and the order
  of `set_quad` / `set_text` calls stay the same.
- **Setup functions** (`new`, `start`, `run`, thread bodies): one helper per stage (open, create, wire, loop body,
  teardown). The stages return what the next one needs.
- **Linear check or bench code** (glass-lab, glass-preview self-tests): one helper per case or per printed block; the
  printed text stays the same byte for byte.

Hazards. Stop and report instead of forcing it:

- **Drop order.** A guard (`Finisher`, `DepthGuard`, `Selection`, `Dc`, a lock or a `scopeguard`) made inside an
  extracted helper drops when the helper returns. Never move a guard's creation into a helper unless the whole guarded
  scope moves with it.
- **Early exits.** A `return`, `break`, `continue` or `?` inside the moved block changes meaning in a helper. Carry it
  out as a value (`Option`, `ControlFlow`, `Result`).
- **Borrows.** If the borrow checker forces a clone, a new allocation in a per-frame path, or a change in what is
  borrowed when, leave the function whole and report it.
- **`unsafe`.** A helper stays a safe `fn` that holds the `unsafe` block and its `// SAFETY:` comment. No new
  `unsafe fn`.
- No `#[inline]` and no new generics on helpers. Performance is unchanged by construction; nothing is measured.

**Builds.** As in `AGENTS.md`: idle priority and 2 jobs (`cmd /c "start /low /b /wait cargo ... -j 2"`), `cargo check -p`
while editing, the package's checks once at the end, no `--release`, no `cargo update`, no `cargo clean`, foreground
shell with a 900000 ms timeout (300000 ms is not enough for a worktree's first build). No desktop tests.

**Commits** (Conventional Commits, as in the log): one commit per split source file, so a bisect lands on one file.

- `test(<crate>): move unit tests into tests.rs files` (package T, one per crate), and `style(<crate>): cargo fmt`
  before it when fmt changed anything.
- `refactor(<crate>): split <path> into <folder>/ (moves only)`, with the long-function splits of that file in the
  same commit. Body: one line per new file with what it holds.
- `refactor(<crate>): split <fn> into steps (no behaviour change)` for a function split in a file that is not split.
- `test(<crate>): split <path> tests by topic` for test-only splits.
- Commit with `git commit -- <paths>` after `git add` of the new files.

### Where the agents work: one worktree per package

Packages of one wave share crates (`dbb-shell` has seven packages). In one working tree, an agent's half-done move
breaks the other agents' `cargo check` of the same crate and of every crate above it. Options:

| option | cost | risk | verdict |
|---|---|---|---|
| **A worktree per running package** (4 worktrees, reused across waves), each with its own `target/` (the `.cargo/config.toml` default, nothing set) | one cold build per worktree (a few minutes at idle, 2 jobs); disk about the size of today's `target/` per worktree | none: every agent builds and tests only its own tree; merges are trivial because the files are disjoint | **recommended** |
| Same worktrees, `CARGO_TARGET_DIR` pointed at the main `target/` | no cold builds, less disk | breaks the `AGENTS.md` rule "never set `CARGO_TARGET_DIR`"; cargo's lock makes the four agents wait on each other | only with the owner's OK |
| One tree, one package per crate per wave | no setup | `dbb-shell` alone needs seven waves; upstream edits (`dbb-win`) still break downstream builds mid-move | rejected |

Setup and merge (coordinator):

```powershell
# Before wave 2, once (check free disk first):
git worktree add ..\dbb-style-1 -b style/A main      # and dbb-style-2..4 for the other packages of the wave
# Next wave, in a worktree whose branch is merged (its target/ stays warm):
git -C ..\dbb-style-1 switch -c style/B main
# End of a wave, one branch after the other:
git -C ..\dbb-style-1 rebase main; git merge --ff-only style/A
cmd /c "start /low /b /wait cargo check --workspace --all-targets -j 2"   # once per wave, on main
# After wave 4: git worktree remove ..\dbb-style-N, then delete its target/ if left.
```

### Split maps

Format: **target file**: what it holds (types and functions by name). The line counts are targets after the move. "Tests"
means the `tests.rs` that package T made.

#### Package A: `dbb-shell` `app.rs`, `menus.rs`

`app.rs` (1843 code + 56 tests) → `app/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | module doc, `mod` lines, constants, `TASKBAR_CREATED`, `REGISTERED`, `Mode`, `DevOpts`, `DevPopover`, `Quit`, `App`, `monitor_at`, `ReadyGate`, `Boot`, `with_app`, `wake_app`, `wake_later`, `arm_relayout`, `is_intl_change`, `post_clock`, `post_wallpaper_changed`, `create_app_window` | 330 |
| `proc.rs` | `app_proc`, split by the dispatch recipe: `os_message` (display, setting, time, app bar, power broadcast, WTS session, end session, `TaskbarCreated`), `app_message` (the `WM_APP_*` posts), `timer_message` (the `WM_TIMER` arms), `routed_message` (top bar, input, dock, hot key, menus, popovers), tried in today's arm order | 220 |
| `layout.rs` | `impl App`: `dock_message`, `sync_fronts`, `sync_animations`, `sync_follow_after_slide`, `start_bars`, `policy`, `monitor`, `reconcile`, `reconcile_bars`, `reconcile_docks`, `create_bar`, `retire`, `layout_all`, `layout_top`, `prepare_docks`, `layout_dock`, `finish_layout` | 270 |
| `boot.rs` | `impl App`: `on_boot`, `open_boot_popover`, `sync_guard`, `publish_registered`, `our_windows`, `restart_watchers`, `apply_z_order`, `report_ready`, `on_warm_deadline`, `on_power_change` | 190 |
| `look.rs` | `impl App`: `sync_refraction`, `retry_refraction`, `on_backdrop`, `on_backdrop_timer`, `after_backdrop`, `look`, `look_of`, `popup_look`, `popup_look_now`, `sync_popup_look`, `on_energy_saver` | 150 |
| `shell.rs` | `impl App`: `on_monitors`, `on_relayout_timer`, `on_explorer_answered`, `on_taskbar_created`, `on_fullscreen`, `on_foreground`, `sync_start_open`, `on_foreground_settle_timer`, `read_foreground`, `on_restore_timer`, `on_system`, `on_settings_signal`, `apply_settings`, `reveal_taskbar` | 280 |
| `cursor.rs` | `impl App`: `update_follow`, `apply_follow_wake`, `on_cursor_check`, `on_follow_timer`, `on_sim_cursor_timer`, `arm_sim_cursor`, `on_input` | 120 |
| `popovers.rs` | `impl App`: `sync_top_fronts`, `on_menu_open`, `on_menu_pick`, `on_popover_open`, `open_popover`, `open_popover_as`, `sync_pinned`, `fullscreen_devices`, `refresh_pinned`, `open_dev_popover`, `on_audio`, `sync_audio`, `on_network`, `sync_network`, `on_battery`, `listen_battery`, `sync_battery`, `on_tray`, `sync_tray`, `on_tray_host` | 230 |
| `run.rs` | `impl App`: `quit`, `shutdown`; `LOOP_WAKE`, `Wake`, `wait_set`, `pump`, `message_loop`, `run` (98 lines: one helper per start-up stage) | 270 |

`menus.rs` (626 + 439 tests) → `menus/`: `mod.rs` (constants, `Page`, `AppCmd`, `Cmd`, `row`, `grouped`, `clip`,
`dbb_menu`, `app_menu`, `dock_icon_menu`, `dock_empty_menu`; 330), `pick.rs` (`AppCtx`, `Ctx`, `Edit`, `Outcome`,
`resolve`, `app_steps`, `apply_edit`, `perform`, `settings_exe`, `launch_settings`; 150), `open.rs` (`Pending`,
`submit`, `dbb_anchor_point`, `take_pending`, `set_active`, `take_active`, `Opened`, `build`, `other_apps`,
`window_refs`, `identity_of`, `app_ref`; 150).

#### Package B: `dbb-shell` `dock/ui.rs`, `dock/input.rs`, `menu/paint.rs`, `menu/layout.rs`

`dock/ui.rs` (1699 + 265 tests) → `dock/ui/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | constants, `anim_id`, `Clock` + `ClockControl` impl, `DockUi`, `run_start`, `window_exists`, `each`, `View` (the struct) | 170 |
| `shared.rs` | `Label`, `label_changed`, `Drag`, `SlidePhase`, `Slide`, `SlideEnd`, `SlideCheck`, `slide_end`, `LAUNCHED`, `take_launched`, `launch_done`, `icon_request_px`, `Shared` + impl | 190 |
| `dock_ui.rs` | `impl DockUi` (all of it) | 350 |
| `view.rs` | `impl View`: `new`, `blank`, `layout`, `offset`, `is_hidden`, `rest_glass`, `covered_by`, `sync_cover`, `cover_out`, `update_geometry`, `glass_piece`, `replace`, `after_place`, `refresh_content`, `compute_frame`, `render`, `on_frame`, `set_animations`, `retarget`, `target_bounds`, `update_input` | 380 |
| `hide.rs` | `impl View`: `new_machine`, `sync_autohide`, `leave_after`, `sync_trigger`, `apply_out`, `finish_hide`, `step_hide`, `cursor_on_glass`, `sync_over`, `sync_hold`, `leave_due` | 170 |
| `slide.rs` | `impl View`: `sliding_to`, `move_to`, `end_slide`, `cut_slide`, `step_slide`, `apply_slide` | 110 |
| `icons.rs` | `impl View`: `sync_items`, `sync_bounce`, `apps_changed`, `ensure_images`, `on_icons` | 150 |
| `pointer.rs` | `impl View`: `on_mouse`, `effect`, `pinned_count`, `pinned_keys`, `strip`, `drag_start`, `drag_move`, `end_drag`, `save_order`, `cancel_drag`, `arm_escape`, `set_hover`, `click`, `context` | 290 |

Function splits, files stay whole: `dock/input.rs` `apply_with` (88), `menu/paint.rs` `paint` (117, one helper per row
part), `menu/layout.rs` `layout` (108, one helper per pass).

#### Package C: `dbb-shell` `glass_window/{mod.rs, gpu.rs, refraction.rs}`

`glass_window/mod.rs` (516) keeps `GlassWindow` and its setters (370). New `glass_window/draw.rs` (`impl GlassWindow`:
`draw`, `draw_frame`, `commit_sprites`, `refresh`, `check_device`, `draw_overlay`, `sync_sprites`, `report`; 170)
and its `mod draw;` line.

`glass_window/gpu.rs` (1024 + 558 tests) → `glass_window/gpu/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | `clear`, `Outcome`, `Render`, `READ_*`, `Refracting`, `impl Render`, `Drop for Render` | 360 |
| `device.rs` | `Shared`, `Active`, `ACTIVE`, `DISPLAY_CHECK*`, `track`, `display_changed`, `recheck_adapter`, `impl Shared`, `release`, `device_lost`, `build_shared`, `new_shared`, `ErrorsOnce` | 190 |
| `warm.rs` | `Warm`, `WARM*` statics, `WarmStep`, `warm_step`, `warm_restart`, `store`, `is_running`, `abandon`, `take`, `WarmFailure`, `failure`, `Finisher`, `warm_up`, `start_worker`, `warming`, `has_failed`, `settle_warm_failure`, `abandon_warm_up`, `acquire` | 260 |
| `items.rs` | `Canvas`, `Items` + impl | 140 |
| `readback.rs` | `ReadPart`, `Readback`, `rects_fit`, `begin_read`, `ReadLook`, `look_at_read`, `finish_read`, `ReadState` | 120 |
| `tests/mod.rs` | `Rig`, `rig`, `rig_sized`, `rect`, `impl Rig`, `alpha`, `gradient`, `collect`, the two readback tests | 150 |
| `tests/warm.rs` | `running` and the tests from `a_running_warm_up_...` to `an_uncaptured_error_is_logged_once_...` | 165 |
| `tests/scene.rs` | the tests from `two_islands_draw_in_one_pass_...` to the end, with `top_bar_pieces`, `Ruler`, `plan_top_bar`, `dock_piece` | 260 |

`glass_window/refraction.rs` (1155 + 406 tests) → `glass_window/refraction/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | constants, `Stats`, `Refraction`, `Default for Refraction`, `impl Refraction` | 260 |
| `throttle.rs` | `Go`, `Throttle`, `Animating` | 125 |
| `geometry.rs` | `pinned_blur`, `pin_size`, `piece_params`, `reserve_of`, `reach_px`, `grow_for`, `has_glass`, `luma_pieces`, `region_of`, `clamp_to_strip`, `frame_delay_for`, `paused`, `combine_luma` | 110 |
| `control.rs` | `impl GlassWindow`: `set_refraction` … `backdrop_deadline` (the setters and getters), `refraction_sync`, `grow_now`, `wanted_region`, `follow_region` | 190 |
| `source.rs` | `impl GlassWindow`: `on_backdrop_wake`, `poll_source_start`, `note_worker`, `on_backdrop_deadline`, `refraction_device_gone`, `run`, `start_source`, `resume_source`, `describe_source`, `describe_windows`, `stop_source` | 320 |
| `frames.rs` | `impl GlassWindow`: `take_and_draw`, `drop_source_frame`, `frame_delay`, `hand_over`, `present_first`, `hide_sprites`, `show_dwm`, `leave_overlay`, `note_backdrop_changed` | 160 |
| `scheme.rs` | `impl GlassWindow`: `measure_scheme`, `start_measure`, `poll_luma`, `finish_first`, `abandon_luma`, `step_fade`, `apply_scheme` | 130 |

#### Package D: `dbb-shell` `popup/mod.rs`, `apps/hook.rs`, `apps/identity.rs`

`popup/mod.rs` (1387 + 143 tests) stays the module root; the public functions are re-exported, so `crate::popup::open`
and the others keep their paths:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | module doc, `mod` lines, constants, `Context`, `Event`, `TimerRequest`, `Reply`, `Plan`, `CloseReason`, trait `Content`, `Raw`, `Msg`, `Host`, the `Tagged` / `Windowed` impls, `Outcome`, `FAR`, `Timer`, `HANDOVER_MS` | 330 |
| `control.rs` | `open`, `open_pinned`, `dismiss`, `dismiss_all`, `clear_pool`, `sweep_pool`, `release`, `close_pinned`, `pinned_ids`, `sync_pinned`, `time_changed`, `content_changed`, `set_look`, `redraw`, `set_backdrop_facts`, `on_backdrop_wake`, `on_backdrop_deadline`, `backdrop_deadline`, `retry_refraction` | 210 |
| `dispatch.rs` | `hwnd`, `held`, `holds_capture`, `release_capture_of`, `foreground_now`, `pinned_previous`, `take_handover`, `return_handover`, `restore_foreground`, `is_open`, `any_open`, `dispatch`, `dispatch_from`, `pump`, `step` | 180 |
| `host.rs` | `impl Host` except `handle` | 360 |
| `handle.rs` | `Host::handle` (103, dispatch recipe by `Raw` variant), `cancel_tracking`, `forget_messages_of` | 140 |
| `window.rs` | `park_windows`, `store_closed`, `Parkable for GlassWindow`, `take_parked`, `wake_parked`, `Gone` + `Content` impl, `feed`, `rounded_spans`, `point`, `input_proc` (84, dispatch recipe) and the items between `point` and the tests | 240 |

`apps/identity.rs` (638 + 357 tests) → `apps/identity/`: `mod.rs` (`TITLE_UNITS`, `is_explorer_class`, `resolve`,
`hwnd`, `process_id`, `class_name`, `title`, `is_cloaked`, `aumid`, `process_aumid`, `window_aumid`, `Aumid`, `probe`,
`image_path`, `monitor_device`, `candidate`, `read`; 280), `late.rs` (`AUMID_WAIT` … `SLOW_KEEP`, `Key`, `Slot`,
`Meeting`, `SlowSince`, `Begin`, `Late` + impl, `LATE`, `late`, `set_notify`, `take_ready`, `forget`, `tell`,
`finish`, `worker`, `worker_loop`, `watch`, `start_watcher`, `window_aumid_probe`; 370).

`apps/hook.rs` (671 + 101 tests) → `apps/hook/`: `mod.rs` (constants, `Raw`, `Action`, `classify`, `Shared`, `push`,
`take_queue`, `changes_placement` and the helpers after it, `is_top_level`, `root_owner`, `top_level_windows`,
`is_topmost`, `last_input_tick`, `bring_forward`, `create_hook_window`; 290), `tracker.rs` (`Tracker`, `ScopedHook`,
`Scope`, `scope_diff`, `thread_of`, `impl Tracker` with `run` (81) split in two, `Drop`; 400).

#### Package E: `dbb-shell` `popover/{calendar, volume, network, tray}.rs`, `top_bar/compose.rs`

`popover/calendar.rs` (667 + 559 tests) → `popover/calendar/`: `mod.rs` (constants, `Now`, `system_now`, the
`QUAD_*` / `IMAGE_*` / `TEXT_*` ids, `Calendar` + impl, `Content for Calendar` with `paint` (85) split into header and
grid helpers, `Pinnable`; 330), `date.rs` (`Date`, `Month`, `days_from_civil`, `civil_from_days`, `weekday`, `Cell`,
`month_grid`, `ms_until_midnight`, `State`; 150), `layout.rs` (`Target`, `Layout`; 80), `locale.rs` (today's inline
`mod locale { }`; 110). Tests: `tests/mod.rs` (`d`, `is_leap`, `days_in_month`, `m`, `days` and the date, grid and
navigation tests up to `the_midnight_timer_lands_just_after_the_boundary`; 180), `tests/layout.rs` (layout and locale
tests, from `the_layout_has_seven_columns_...` to `a_locale_with_its_own_calendar_...`; 115), `tests/popover.rs`
(`fixed_now` … `click` and the tests after them; 260).

`popover/volume.rs` (565 + 450) → `popover/volume/`: `mod.rs` (constants, ids, `Hooks`, `Volume` + impls,
`capped`, `styles`, `layout_of`, `open_sound_settings`, `Content` with `paint` (105) split into slider, device rows and
footer helpers, `Pinnable`; 400), `layout.rs` (`Target`, `Widths`, `Layout`, `volume_at`, `thumb_x`, `key_target`,
`thumb_size`, `next_focus`; 170).

`popover/network.rs` (558 + 440) → `popover/network/`: `mod.rs` (constants, ids, `Hooks`, `Network` + impl,
`capped`, `styles`, `layout_of`, `Content` with `paint` (110) split into connection, list and footer helpers,
`Pinnable`; 400), `layout.rs` (`Target`, `Widths`, `Layout`, `pressable`, `Key`, `key_of`, `find`, `header_text`,
`order`, `step_focus`; 150).

`popover/tray.rs` (534 + 438) → `popover/tray/`: `mod.rs` (everything else; 465), `layout.rs` (`columns`, `Layout`,
`Step`; 70).

`top_bar/compose.rs` (512 + 797 tests) → `top_bar/compose/`: `mod.rs` (everything but the fitting, with `compose`
(137) split into left group, centre, right group and plates helpers; 445), `fit.rs` (`Cursor`, `Fitted`,
`fit_texts`; 75). Tests: `tests/mod.rs` (`Fake`, `inputs`, `row`, `battery_item`, `frame`, `ink_end`, `all_on` and the
placement tests up to `the_volume_item_alone_takes_the_far_edge` /
`without_the_bell_the_clock_stays_in_the_middle_...`; 400), `tests/cuts.rs` (from `a_long_title_is_cut_before_the_clock`
to `the_strip_grows_to_hold_text_that_cannot_shrink`; 170), `tests/plates.rs` (from
`the_background_strip_is_the_whole_window_...` to the end, with `only`, `every_element`, `Proportional`; 220).

#### Package F: `dbb-shell` `top_bar/bars.rs`, `tray/host.rs`

`top_bar/bars.rs` (1174 + 278 tests) → `top_bar/bars/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | constants and ids, `owns_message`, `WallpaperRead`, `Reading`, `select`, `WALLPAPER_RESULT`, `Gdi`, `FrontView`, `Action`, `action`, `Geometry`, `GlyphPx`, `TrayView`, `TrayDraw`, `draw_key`, `Status`, `BarState`, `TopBars` | 320 |
| `top_bars.rs` | `impl TopBars`: `new`, `layout`, `forget`, `refresh`, `refresh_of`, `on_settings`, `sync_fronts`, `take_names`, `front_of`, `on_message`, `request_wallpaper`, `on_wallpaper_read`, `on_clock`, `on_audio`, `on_network`, `on_battery`, `run` | 290 |
| `pointer.rs` | `impl TopBars`: `on_mouse`, `plate_on_screen`, `tray_send`, `tray_hover`, `on_tray_dwell`, `tray_click`, `toggle_tray`, `drawn_icons`, `current_draw_key`, `take_tray`, `tray_leave`, `rehover`, `wheel_volume`, `on_tray` | 240 |
| `paint.rs` | `follow_setting`, `present`, `ink_of`, `strip_line`, `rect_f`, `glyph_quads`, `TrayPaint`, `tray_icon_quads`, `plate_quad`, `paint` (111, one helper per element group), `TIP_GAP` | 300 |
| `platform.rs` | `tick_ms`, `double_click_ms`, `open_start`, `start_is_front`, `close_start`, `open_power_menu`, `set_timer`, `post_to_app`, `kill_timer`, `arm_clock` | 70 |

`tray/host.rs` (1054 + 472 tests) → `tray/host/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | constants and statics, `guarded`, `end_session`, `wide`, `hwnd_of`, `raw`, `pid_of`, `process_alive`, `process_has_ended`, `Options`, `Counters`, `Shared`, `HostHandle` + impl, `EndedOnDrop`, `spawn`, `Watch`, `State`, `with_state`, `bump` | 300 |
| `steps.rs` | trait `Steps`, `run_steps`, `needs_raise`, `RaiseLimiter`, `RebroadcastGate`, `broadcast_target` | 110 |
| `forward.rs` | `SendMode`, `ForwardPlan`, `MAX_FORWARD_DEPTH`, `Payload`, `forward_plan`, `DepthGuard`, `FORWARD_LOG`, `forward`, `on_copydata`, `note_parse_error`, `handle_packet` | 190 |
| `win32.rs` | `Win32Steps` + `Steps` impl (`create` (87) split: class, window, announce), `find_explorer_tray`, `explorer_tray_not`, `first_tray`, `raise_to_top`, `raise_if_needed`, the WinEvent constants, `reorder_event`, `taskbar_created`, `broadcast_taskbar_created`, `on_taskbar_created`, `on_restart_timer` | 300 |
| `messages.rs` | `watch_process`, `unwatch_process`, `end_watch`, `on_process_ended`, `on_other`, `WM_APP_TEST_PANIC`, `handle_message` | 150 |

#### Package G: `dbb-taskbar` `os/windows/run.rs`, `sweep.rs`, `reactor.rs`; `dbb-shell` `appbar.rs`

These are the files the other agent edits. Re-measure them at the start and map new items by their neighbours.

`os/windows/run.rs` (1230 + 72 tests) → `os/windows/run/`:

| file | content | ≈ lines |
|---|---|---:|
| `mod.rs` | constants, `Flow`, `StartResult`, `retries_start`, `retries_restore`, `unanswered_after`, `START_RETRY_STEPS_MS`, `StartBackoff`, `Ctx`, `QUIT_GRACE_MS`, `set_exit_error`, `kill_timer`, `post`, `post_with`, `defer`, `pop_deferred` | 230 |
| `ui.rs` | `impl Ctx`: `start_ui`, `spawn_ui`, `ui_exited`, `after_ui_exit`, `respawn_if_due`, `give_up`, `release_hotkey`, `undo_tray_hosting`, `remove_stale_bars`, `stop_ui`, `maybe_hang_check`, `kill_ui`, `handle_ui` | 220 |
| `lifecycle.rs` | `impl Ctx`: `new`, `layout_changed`, `reveal_taskbar`, `foreground_changed`, `set_fg_hook`, `quiesce`, `restore_taskbar`, `spawn_watchdog`, `watchdog_exited`, `publish`, `arm_debug_fault`, `begin`, `try_start`, `resync`, `set_hook_mode`, `set_wait_pid`, `shutdown` | 340 |
| `dispatch.rs` | `impl Ctx`: `handle`, `apply`; `dispatch`, `dispatch_ui`, `pop_ui`, `run_deferred` | 190 |
| `window.rs` | `log_setting_change`, `fire_debug_fault`, `wndproc`, `win_event_proc`, `foreground_event_proc`, `create_window`, `allow_messages`, `register_message` | 210 |
| `message_loop.rs` | `wait_handles`, `wait`, `pump`, `message_loop`, `run`, `teardown`, `request_quit` | 140 |

`sweep.rs` (634 + 949 tests, growing) → `sweep/`: `mod.rs` (`StateStore`, `FileStore` + impls, `Identity`, `Started`,
`SweepOutcome`, `SweepReport`, `RestoreReport`, `on_off`; 210), `restore.rs` (`restore_taskbars`,
`restore_from_store`, `restore_with_wait`, `WatchdogOutcome`, `watchdog_restore`, `AppBarRestore`,
`end_session_restore`; 220), `guard.rs` (`Guard` + impl, `sweep_inner` (98) split into check, hide and focus
steps; 300). Tests: `tests/mod.rs` (`Ev`, `Win`, `World`, `world`, `FakeShell`, `FakeStore`, `start`, `take`,
`count`, `pos`, `put_file`, `add_taskbar`, `watchdog`; 200), `tests/guard.rs` (the sweep and guard tests, from
`state_file_is_written_before_the_first_change` to `fight_breaker_backs_off`; 270), `tests/restore.rs` (the
`restore_*`, `guard_restore_*` and `persisted_*` tests; 250), `tests/end_session.rs` (the `watchdog_*`,
`end_session_*`, `a_failed_read_*`, `restore_with_an_unanswered_get_state_*` and `file_store_*` tests; 280). A new
test goes to the file of its name prefix.

`reactor.rs` (344 + 942 tests) keeps its code. Tests: `reactor/tests/mod.rs` (`World`, `flush`, `FakeShell`,
`FakeStore`, `world`, `reactor`, `all_hidden`; 130), `tests/sweeps.rs` (from `start_requests_one_sweep_...` to
`incomplete_restore_is_an_error_...`; 350), `tests/reveal.rs` (`hidden_guard` and the reveal and focus tests up to
`explorer_restarting_ends_a_reveal`; 300), `tests/ui_wait.rs` (`waiting_guard` and the tests after it; 130).

`appbar.rs` (567 + 293 tests) → `appbar/`: `mod.rs` (the pure rules `cut` … `strip_reserved`, `call`, `Placed`,
`AppBar` + impl, `data`, `explorer_hung`, `remove_all_bounded`, `activate`, `window_pos_changed`, `notify`; 400),
`relayout.rs` (`gate`, `RELAYOUT_STEPS_MS`, `RelayoutStep`, `RelayoutBackoff`, `probe_explorer`, `Stall`,
`WORK_AREA_CHECK_MS`, `WorkAreaCheck`, `WORK_AREA_CHECK`, `check_work_area_reserved`; 170).

#### Package H: `dbb-win` `backdrop/{mirror, feed, win_events}.rs`, `backdrop/share/ring.rs`

`backdrop/mirror.rs` (869 + 258) → `backdrop/mirror/`: `mod.rs` (constants, `is_resize`, `Need`, `need_of`,
`Tracking`, `FeedConfig`, `TrackerSpec`, `JobSpec`, `JobDone`, `FeedBox`, `WatcherBox`, `Job`, `feed_may_go_live`,
`Unposted`, `ThumbnailMirror`, `Default`, `impl ThumbnailMirror`: `new`, the getters, `stop_feed`,
`end_feed_keeping_device`, `set_window_size`, `hooks`, `post`, `retry_unposted`, `post_now`, `stack_under_glass`;
400), `start.rs` (`impl ThumbnailMirror`: `ensure_job`, `spawn`, `poll_start`, `wait_start`, `adopt`, `adopt_feed`,
`settle_parked_feed`, `adopt_tracking`, `start_inner`, `stop_in_background`, `start_async`; `end_pieces`, `run_job`,
`start_tracking`, `finish_stop_in_background`; 340), `source.rs` (`BackdropSource for ThumbnailMirror`, `Drop`; 150).

`backdrop/feed.rs` (763 + 50) → `backdrop/feed/`: `mod.rs` (`POOL_BUFFERS`, `Steps`, `FeedKeep`, `FeedParams`,
`Target`, `Shared`, `Fit`, `frame_fit`, `WindowFeed`, `impl WindowFeed` except `start`, `Drop`; 330), `start.rs`
(`WindowFeed::start` (134) split into stages; 160), `handler.rs` (`Handler`, `Held`, `held_is_current`,
`HandlerCell` and its `Send` / `Sync` impls, `impl Handler`; 330).

`backdrop/win_events.rs` (718 + 295) → `backdrop/win_events/`: `mod.rs` (`Scope`, `Follow`, `FOREGROUND_RANGES`,
`thread_scope`, `follow_window`, `unhook_all`, `CALLBACKS`, `callback_slot`, `count_callback`, `callback_counts`,
`is_top_level`, `classify`, the `WM_*` and quit constants, `post_command`, `quit_retry_wanted`, `WinEventWatcher` +
impl + `Drop`; 300), `kind.rs` (`Kind`, the `EVENT_*` / `OBJID_*` / `WINEVENT_*` constants, `ALL_RANGES`,
`WM_EVENT_BASE`, `impl Kind`, `Event`, `EventStats`, `Handler`; 170), `threads.rs` (`shared_thread` (88) and
`hook_thread` (102), each split into setup, loop body and teardown; 230). Test `what_idle_hook_threads_cost` (134):
helpers for the setup and the per-thread measurement.

`backdrop/share/ring.rs` (490 + 146): split `make_slot` (88) into texture, shared handle and fence steps. The file
grows to about 495, so move `GpuFrame` (+ `Debug`, impl, `Drop`) to `ring/frame.rs` (75) with `git mv ring.rs
ring/mod.rs`, re-exported at its old path (420 left).

#### Package I: `dbb-win` `network.rs`, `text.rs`, `tray/payload.rs`, `frame_clock.rs`, `audio.rs`, examples, `glyph/tests.rs`

`network.rs` (933 + 385) → `network/`: `mod.rs` (`Job`, `Service`, the statics, `lock`, `state`, `start`, `stop`,
`set_wanted`, `publish`, `running`, `send`, `scan`, `scan_done`, `connect`, `NetworkEvents` and its two COM impls, the
re-exports of the public types; 200), `state.rs` (`MAX_NETWORKS`, `Connectivity`, `Kind`, `WifiNetwork`, `Attempt`,
`State` + impls, `bars`, `connectivity_of`, `classify`, `Candidate`, `pick`, `arrange`, `guid_string`, `ssid_text`,
`Wake`, `wake_for`, `resolve`, `attempt_done`, `attempt_failed`; 250), `wlan.rs` (`Backup`, `Wlan` + `Drop`s; 190),
`core.rs` (`Core` + `Drop`, `adapter_types`, trait `Backend`, `System`, `Backend for System`, `run`, `worker`; 300).

`text.rs` (622 + 190) → `text/`: `mod.rs` (constants, `Face`, `Weight`, the font files (fix the `include_bytes!`
paths), `mono_family`, `mono_available`, `load_mono`, `Shadow`, `TextStyle`, `TextImage`, `ShadowImage`,
`TextMetrics`, `TextError`, `measure`, `rasterize`; 320), `gdi.rs` (`Dc`, `Owned`, `Selection` and their `Drop`s,
`create_font_in`, `create_font`, `Context` + impl, `GDI_TEXT`; 150), `layout.rs` (`Layout`, `layout`, `trim_cut`;
80), `shadow.rs` (`white_with_alpha`, `shadow_image`, `gaussian_kernel`, `blur_axis`; 75).

`tray/payload.rs` (530 + 257) → `tray/payload/`: `mod.rs` (375), `synth.rs` (today's `pub mod synth { }`, still
`pub mod synth;`; 150).

`frame_clock.rs` (574 + 198) → `frame_clock/`: `mod.rs` (constants, `FrameClockOptions`, `Frame`, `Stats`, `Shared`,
`FrameClock` + impl + `Drop`; 290), `pacing.rs` (`PeriodEstimator`, `Pacer`, `RunCount`, `post_delay_100ns`,
`AckState`, `ack_state`; 140), `thread.rs` (`WaitForCompositorClock`, `compositor_clock_wait`, `ThreadContext`,
`wait_delay`, `clock_thread` (107) split into setup, one wait-and-post step, teardown; 160).

`audio.rs` (518 + 144) → `audio/`: `mod.rs` (`Device`, `State`, `Job`, `Service`, `Shared`, the statics, `lock`,
`state`, `start`, `stop`, `running`, `submit`, `set_volume`, `set_muted`, `DeviceEvents`, `VolumeEvents` and their COM
impls; 270), `core.rs` (`Endpoint`, `Core` + `Drop`, `coalesce`, `worker`, `device_id`, `friendly_name`; 250).

Function splits: `examples/comp_glass.rs` `run` (176), `examples/frame_clock.rs` `main` (94); test
`glyph/tests.rs` `writes_the_glyph_sheet` (125).

#### Package J: `dbb-glass` and `glass-lab`

`blur.rs` (688 + 75) → `blur/`: `mod.rs` (constants, `supported_decimation`, `max_sigma_px`, `pad_px`,
`source_reads`, `SLOT_*`, `Kernel`, `discrete_weights`, `BlurPass`, `BlurPipeline` (fix the `include_str!` path),
re-exports; 180), `plan.rs` (`RegionUpdate`, `UNIFORM_WORDS`, `PassGeometry`, `pack_head`, `pack_linear`,
`pack_downsample`, `Shape`, `TargetSizes`, `PassPlan`, `ChainPlan`, `plan_chain`, `span_writes`; 200), `chain.rs`
(`BlurChain` + impl, `build` (81) split in two; 310). Every `pub` path under `dbb_glass::blur::` stays.

`scene/prepare.rs` (515): `build_glass`, `create_glass`, `dest_binding`, `write_glass_uniforms` move to a new
`scene/glass.rs` (165; `mod glass;` in `scene/mod.rs`, which J owns).

`scene/plan/tests.rs` (528) → `scene/plan/tests/mod.rs` (helpers and the tests up to
`independent_blurs_go_first`; 340) and `tests/footprint.rs` (the `footprint_*`, `overlay_glass_*` and
`a_glass_that_reads_the_backdrop_*` tests; 190).

`tests/scene/support.rs` (549) → `tests/scene/support/`: `mod.rs` (constants, `Ctx` + impl, `make_backdrop`,
`view_of`, `glass`, `pair`, explicit `pub use` of the two children; 230), `layout.rs` (`QuadSpec`, `Spec`, `Layout` +
impl, `quad_of`, `MAGENTA`, `WHITE`, `flat`, `textured`, `BAND_QUAD`, `checker`, `icon`, `dock`, `sandwich`; 200),
`pixels.rs` (`differing`, `max_diff`, `over_on_cpu`, `LayerStats`, `layer_stats`, `crop`, `px`, `inside`,
`paint_rect`, `paint_checker`, `MAGENTA8`, `check_zone`, `solid_image`; 120).

Function splits: `scene::plan::plan` (130: one helper per phase), `params/pack.rs` `pack` (104: one helper per group
of `vec4`s, same write order), `params/resolve.rs` `resolve` (81), `renderer.rs` `with_pipelines` (81),
`examples/render_png.rs` `main` (82); test `tests/scene/images.rs` `quad_changes_cost_what_the_dirty_table_says` (157).
glass-lab: `checks/edge.rs` `run` (195), `bench/single.rs` `run` (139), `bench/layers.rs` `run_layers` (137),
`checks/look/sweep.rs` `appearance_sweep` (112), `layers_demo/verify.rs` `check_scene` (104),
`layers_demo/layout.rs` `populate` (100), `main.rs` `run` (96), `bench/mod.rs` `measure_timed` (92). The printed
tables and verdict lines stay the same byte for byte.

#### Package K: `glass-preview`, `dbb-settings`, `dbb-config`, `dbb`

`tools/glass-preview/src/panel.rs` (520) → `panel/`: `mod.rs` (`Action`, the stats structs, `READ_ONLY_KEYS`,
`PanelOut`, `show`; 170), `stats.rs` (`stats_block` (109) split by block, `backdrop_block`; 170), `controls.rs`
(`switches` (105) split by group, `demo_block`, `buttons`, `slider`, `ms`; 200).

glass-preview function splits: `running/selftest/snapshot_files.rs` `finish_snapshot_frozen` (174), `click_check.rs`
`run` (119), `running/panel_window.rs` `render_panel` (118), `running/startup.rs` `new` (116), `running/bubble.rs`
`draw_bubble` (112) and `input_event` (81), `running/selftest/drop_test.rs` `collect_drop_run` (102) and
`finish_drop_test` (93), `running/selftest/click.rs` `on_click_check_done` (98), `running/selftest/snapshot_checks.rs`
`check_demo` (84). Files that pass 500 after the split move the new helpers to a sibling file in the same folder.

`crates/dbb-settings/src/app.rs` (627, no tests) → `app/`: `mod.rs` (`UserEvent`, `WRITE_DELAY`, `RELOAD_DELAY`,
`App` + its two impls, `Running`; 190), `running.rs` (`impl Running`: `new` (107, split into window, settings and
preview stages), `start_wallpaper`, `check_monitor`, `window_event`, `close`, `user_event`, `update_preview`, `due`,
`render`; 300), `actions.rs` (`impl Running`: `select`, `set_status`, `perform`, `change`, `flush`, `reload`,
`apply_look`, `open_settings_file`, `reset`, `pick_program`, `pin_program`; 220). Function split: `ui/dropdown.rs`
`show` (153).

Function splits: `dbb-config/src/json.rs` `parse` (82), `dbb/src/diag.rs` `report` (99).

### Work packages and waves

| pkg | wave | owns (files and the folders they become) | crates checked |
|---|---|---|---|
| **T** tests out | 1 | every file with an inline `mod tests { }` in `crates/` and `tools/` (202) and the new `tests.rs` files; `cargo fmt` of the 9 crates | all 9: `dbb`, `dbb-config`, `dbb-glass`, `dbb-settings`, `dbb-shell`, `dbb-taskbar`, `dbb-win`, `glass-lab`, `glass-preview` |
| **A** app | 2 | `dbb-shell/src/{app.rs, menus.rs}` | `dbb-shell` |
| **C** glass window | 2 | `dbb-shell/src/glass_window/{mod.rs, gpu.rs, refraction.rs}`, new `draw.rs` | `dbb-shell` |
| **H** backdrop | 2 | `dbb-win/src/backdrop/{mirror.rs, feed.rs, win_events.rs}`, `backdrop/share/ring.rs` | `dbb-win`, then `cargo check --workspace --all-targets` |
| **J** glass | 2 | `crates/dbb-glass/**` (the files listed), `tools/glass-lab/src/**` (the functions listed) | `dbb-glass`, `glass-lab`, PNG check, `cargo doc -p dbb-glass --no-deps` with `RUSTDOCFLAGS=-D warnings`, then `cargo check --workspace --all-targets` |
| **B** dock | 3 | `dbb-shell/src/dock/{ui.rs, input.rs}`, `dbb-shell/src/menu/{paint.rs, layout.rs}` | `dbb-shell` |
| **D** popup, apps | 3 | `dbb-shell/src/popup/mod.rs` (+ new children), `dbb-shell/src/apps/{hook.rs, identity.rs}` | `dbb-shell` |
| **I** dbb-win rest | 3 | `dbb-win/src/{network.rs, text.rs, frame_clock.rs, audio.rs}`, `dbb-win/src/tray/payload.rs`, `dbb-win/examples/{comp_glass.rs, frame_clock.rs}`, `dbb-win/src/glyph/tests.rs` | `dbb-win`, then `cargo check --workspace --all-targets` |
| **K** tools and small crates | 3 | `tools/glass-preview/src/**` (the files listed), `crates/dbb-settings/src/{app.rs, ui/dropdown.rs}`, `crates/dbb-config/src/json.rs`, `crates/dbb/src/diag.rs` | `glass-preview`, `dbb-settings`, `dbb-config`, `dbb`, then `cargo check --workspace --all-targets` |
| **E** popovers, compose | 4 | `dbb-shell/src/popover/{calendar.rs, volume.rs, network.rs, tray.rs}`, `dbb-shell/src/top_bar/compose.rs` | `dbb-shell` |
| **F** bars, tray host | 4 | `dbb-shell/src/top_bar/bars.rs`, `dbb-shell/src/tray/host.rs` | `dbb-shell` |
| **G** taskbar | 4 | `dbb-taskbar/src/{sweep.rs, reactor.rs, os/windows/run.rs}`, `dbb-shell/src/appbar.rs` | `dbb-taskbar`, `dbb-shell`, then `cargo check --workspace --all-targets` |
| **Z** final | 5 | `crates/dbb-glass/README.md`, `tools/glass-lab/README.md`, `tools/glass-preview/README.md` ("Files" sections only), this section's status line | the final check below |

Why this order:

- T touches 202 files in every crate, so it runs alone. It goes first, so every later split works on code-only
  files and the test counts are taken once.
- Every split keeps the old paths (re-exports in the module root), so no package depends on another one's moved
  items. The waves only keep the files disjoint and the load even (about 2,000 to 3,300 moved lines per package).
- No package edits a `lib.rs`, `main.rs` or a parent `mod.rs` it does not own. The only module roots edited are
  `glass_window/mod.rs` (C), `popup/mod.rs` (D) and `dbb-glass/src/scene/mod.rs` (J), one package each.
- G holds the files the other agent is editing, so it runs last among the splits. Its agent starts from that work
  merged.
- Upstream crates (`dbb-glass`, `dbb-win`, `dbb-taskbar`) end with a workspace `cargo check`, so a path that a
  downstream crate or `spikes/live-backdrop` uses cannot break unseen.

**Package T in detail.** Preconditions: the release is out, the other agent's work is committed, `git status` is
clean. Then:

1. For each of the 9 crates: save the test list (below) to `target\style-pass\tests-<crate>-before.txt`, and run
   `cargo clippy -p <crate> --all-targets`. A crate that warns before the pass: stop and report.
2. `cargo fmt -p <crate>` for each of the 9 crates (never `--all`: that would format `spikes/`); commit
   `style(<crate>): cargo fmt` where it changed anything.
3. A throwaway script in the agent's scratchpad (not committed): for every `.rs` file, find the top-level
   `#[cfg(test)] mod tests {` (or `pub(crate) mod tests {`, as in `actions/lnk.rs`) and its matching brace, write the
   body without one indent level to `<folder>/<stem>/tests.rs` (`<folder>/tests.rs` for `mod.rs`, `lib.rs`,
   `main.rs`), and leave `#[cfg(test)] mod tests;` (same visibility, same outer attributes) in its place. Inner
   attributes (`#![allow(..)]`) stay first in the new file. Nested modules (`mod fake_explorer` in `tray/host.rs`)
   move with the body. Only the 4 files that already use `mod tests;` are left alone.
4. `cargo fmt -p`, `cargo check -p`, then the per-package check for each crate. The test lists must be **equal**
   to the before lists, full names included (the module paths do not change).
5. One commit per crate: `test(<crate>): move unit tests into tests.rs files`.

### The check per package

At the start, in the package's worktree, before any edit: save the test list of each crate the package touches. At the
end, once:

```powershell
# Test names of one crate, module path stripped (splits of test files change the path, not the name);
# doc tests are counted, since their names hold line numbers.
function Save-TestList([string]$crate, [string]$file) {
  cmd /c "start /low /b /wait cargo test -p $crate -j 2 -- --list" 2>$null |
    Where-Object { $_ -match ': test$' } |
    ForEach-Object { if ($_ -match ' - ') { 'doctest' } else { ($_ -replace ': test$', '') -replace '^.*::', '' } } |
    Sort-Object | Set-Content $file
}
$s = 'target\style-pass'; New-Item -ItemType Directory -Force $s | Out-Null
foreach ($c in $crates) {                                    # the package's crates, from the table
  cmd /c "start /low /b /wait cargo fmt -p $c --check"       # prints nothing
  cmd /c "start /low /b /wait cargo clippy -p $c --all-targets -j 2"   # 0 warnings
  cmd /c "start /low /b /wait cargo test -p $c -j 2"         # all pass
  Save-TestList $c "$s\tests-$c-after.txt"
  Compare-Object (Get-Content "$s\tests-$c-before.txt") (Get-Content "$s\tests-$c-after.txt")   # prints nothing
}
# Limits on the package's files (fnlen.py below, saved in the agent's scratchpad):
Get-ChildItem crates,tools -Recurse -Filter *.rs | Where-Object FullName -notmatch '\\target\\' |
  Where-Object { (Get-Content $_.FullName | Measure-Object -Line).Lines -gt 500 } | ForEach-Object FullName
python -I <scratchpad>\fnlen.py
```

The line and function lists may still name files of packages that have not run yet, but none of this package's
files. GPU tests (`dbb-glass`, `dbb-shell` `glass_window`) need the owner's adapter, as today.

**PNG check** (package J only, the hash function of "Migration plan", check P): before the first edit, run the three
glass-lab runs into `target\style-pass\png-before\out`; at the end, into `target\style-pass\png-after\out`;
`Compare-Object` of the two hash lists prints nothing. `target\restructure-baseline\nondeterministic.txt` lists no file
today, so every PNG must match.

`fnlen.py` (rough: counts braces outside comments, strings and chars; run from the repo root):

```python
# fnlen.py [LIMIT]: functions longer than LIMIT lines (default 80) in crates/ and tools/, longest first.
import os, re, sys

LIMIT = int(sys.argv[1]) if len(sys.argv) > 1 else 80
FN = re.compile(r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern\s+"\w+")\s+)*fn\s+(\w+)')
TOKEN = re.compile(r'//[^\n]*|/\*.*?\*/|b?r(#*)".*?"\1|b?"(?:\\.|[^"\\])*"|\'(?:\\.|[^\\\'\n])\'|[{}\n]', re.S)
found = []
for base in ("crates", "tools"):
    for folder, _, files in os.walk(base):
        if "target" in folder.split(os.sep):
            continue
        for name in files:
            if not name.endswith(".rs"):
                continue
            path = os.path.join(folder, name)
            text = open(path, encoding="utf-8").read()
            depth, starts = 0, [0]  # starts[i]: brace depth at the start of line i + 1
            for m in TOKEN.finditer(text):
                t = m.group(0)
                if t == "{":
                    depth += 1
                elif t == "}":
                    depth -= 1
                else:
                    starts.extend([depth] * t.count("\n"))
            lines = text.split("\n")
            test_from = next((i for i, l in enumerate(lines) if re.match(r"\s*(pub(\(crate\))? )?mod tests\b", l)), len(lines))
            is_test = name == "tests.rs" or os.sep + "tests" + os.sep in path
            for i, line in enumerate(lines):
                m = FN.match(line)
                if not m:
                    continue
                d, opened = starts[i], False
                for k in range(i + 1, len(starts)):
                    opened = opened or starts[k] > d
                    if opened and starts[k] <= d:
                        if k - i > LIMIT:
                            kind = "test" if is_test or i > test_from else "code"
                            found.append((k - i, kind, f"{path}:{i + 1}", m.group(1)))
                        break
                    if not opened and lines[k - 1].rstrip().endswith(";"):
                        break
for n, kind, where, fn in sorted(found, reverse=True):
    print(f"{n:4} {kind} {where} {fn}")
print(f"{len(found)} functions over {LIMIT} lines")
```

### Final check (package Z, on `main` after wave 4)

```powershell
foreach ($c in 'dbb','dbb-config','dbb-glass','dbb-settings','dbb-shell','dbb-taskbar','dbb-win','glass-lab','glass-preview') {
  cmd /c "start /low /b /wait cargo fmt -p $c --check"
}
cmd /c "start /low /b /wait cargo test --workspace -j 2"
cmd /c "start /low /b /wait cargo clippy --workspace --all-targets -j 2"
# The test lists of all 9 crates equal T's before lists (Save-TestList, module paths stripped on both sides).
# PNG check as in package J, against J's png-before hashes.
# No file over 500 lines:
$over = Get-ChildItem crates,tools -Recurse -Filter *.rs | Where-Object FullName -notmatch '\\target\\' |
  ForEach-Object { [pscustomobject]@{ Lines = (Get-Content $_.FullName | Measure-Object -Line).Lines; File = $_.FullName } } |
  Where-Object Lines -gt 500 | Sort-Object Lines -Descending
if ($over) { $over | Format-Table -AutoSize; "FAIL: $(@($over).Count) files over 500 lines" } else { 'OK: no file over 500 lines' }
python -I <scratchpad>\fnlen.py 80     # only test functions of 120 lines or less, and the exceptions a package reported
python -I <scratchpad>\fnlen.py 120    # 0 functions
git status --short                     # clean
```

`spikes/live-backdrop` is in the workspace and is checked by the two workspace commands, unchanged. Desktop
self-tests are not needed for moves; one normal start of the shell by the owner (bars, dock, taskbar hidden and given
back on exit) is the smoke test, when the owner is at the PC.

### Risks and open questions

- **Owner decision: worktrees.** The plan assumes one worktree per running package with its own `target/`. The
  alternative (a shared `CARGO_TARGET_DIR`) needs an exception to `AGENTS.md`.
- **Hidden behaviour changes in function splits.** Arm order in window procedures, drop order of guards and early
  exits are the three ways a "move" changes behaviour. The rules above forbid each; the tests cover the logic, not the
  window procedures. Package Z's smoke start covers those.
- **Concurrent work.** T and G touch the files the other agent edits. Both wait until that work is committed; G
  re-measures and maps new items by their neighbours.
- **Line counts in this plan are estimates** (blank lines dropped, a few lines of `use` and `//!` per new file). A
  file that lands over 500 moves its last group to a sibling, as `ring.rs` does in H.
- **Git history.** `git mv foo.rs foo/mod.rs` keeps history for the part that stays; the moved parts start new
  history. `git log --follow -M` and `git blame -C` still find their origin.
- **Docs that cite `file.rs:line`** (design records in `docs/`) go stale. They are dated records; Z does not rewrite
  them.
- **Recommended over the limit: none.** Every file over 500 has a split above. Left as they are because they are
  under 500: `backdrop/win_event_hub.rs` (498), `params/tests.rs` (494), `backdrop/share/ring.rs` until its split.


## `dbb-admin-helper` (2026-12-07)

A small crate that is both a library and a program (`crates/dbb-admin-helper`, dependencies `windows` and `dbb-activate`), made for the
opt-in elevated helper of `window-switching.md` §2.8. `dbb-shell` and `dbb-settings` depend on it.

```text
crates/dbb-admin-helper/
  src/
    lib.rs            crate docs and the module list
    protocol.rs       the wire format, version 4: Request (Hello | Command), Command (Activate { escalate, restored }, Minimize), Reply,
                      Status; 20-byte requests, strict encode and decode                       (pure)
    policy.rs         who may connect: Client, Expected, check (same session, the registered dbb-shell.exe)  (pure)
    registration.rs   admin-helper.cfg text: client path and SID                                (pure)
    names.rs          task, file and pipe names, SID text check                                 (pure)
    cli.rs            --serve | --install --sid S | --uninstall                                 (pure)
    state.rs          Status (off, on, out of date), exit codes and their sentences             (pure)
    pipe.rs           overlapped read and write on a message pipe, cancel on timeout            (Windows)
    server.rs         the helper's pipe: DACL for one SID, first instance, client check, serve until the client ends (Windows)
    client.rs         dbb-shell's pipe: connect (SECURITY_IDENTIFICATION, server image check, handshake), call (Windows)
    trust.rs          who may change what the helper runs: trusted SIDs, the verdict on one ACE or owner   (pure)
    fsid.rs           file identity (128-bit file ID, volume serial), the SQOS-flagged open of a user path,
                      canonical path, remote-file test                                          (Windows)
    setup/            install_dir, status, the UAC request (request.rs), the elevated install and removal (elevated.rs),
                      the task XML (xml.rs)                                                     (Windows)
      source.rs       the running exe opened by its mapped image name, locked and proven, network
                      redirectors refused (exit 10)                                             (Windows)
      acl.rs          owner and DACL walk of the install folder and file, set-owner to Administrators (Windows)
    winproc.rs        owned handle, image path and session of a process, the user's SID         (Windows)
    main.rs, run.rs   the program: the three modes as exit codes
    ops.rs            the two commands on a window (the helper's handler; Activate = the `dbb-activate` ladder)
  build.rs            link args for the exe: static CRT, /DEPENDENTLOADFLAG:0x800
  tests/imports.rs    the built exe imports KnownDLLs only (PE import table against the registry list)
```

In `dbb-shell`: `apps/admin/` (`mod.rs` entry points `activate` and `minimize`, `elevation.rs` the integrity read and its cache
per process, `route.rs` the pure routing, `state.rs` the helper's state, `worker.rs` the thread that starts the task and owns
the connection), called from `apps/focus.rs`; `app/admin.rs` wires `apps.admin_windows`. In `dbb-settings`: `admin.rs` (the
status lines) and the toggle in `os.rs` and `app/actions.rs`. In `dbb-config`: the `apps` section.

## `dbb-activate` (2026-12-07)

The activation ladder of `window-switching.md` §2.5 (owner decision 2026-12-07, option C of `proposals/fullscreen-activation.md`):
one escalating way to make a window the foreground window. A small crate (dependency `windows` only) because two programs run
it: `dbb-shell` and the elevated `dbb-admin-helper`. `dbb-shell` and `dbb-admin-helper` depend on it.

```text
crates/dbb-activate/
  src/
    lib.rs            crate docs and exports
    ladder.rs         the ladder over the trait Os: first (restore, plain call), finish (attach, keys, z-order raise),
                      run; Req, join_choice; the attach guard                                  (pure)
    ladder/report.rs  Join, Joined, Skip, Step, Report: the steps of an activation and their log text (pure)
    inject.rs         the Alt tap sequences, LADDER_TAG (the tag a keyboard hook skips them by), the held-modifier rule (pure)
    os.rs             WinOs: the Windows calls of the trait                                      (Windows)
```

In `dbb-shell`: `apps/focus.rs` (`Entitlement`, `plan`, `bring_to_front_as`, the thread of a queued activation),
`apps/focus/line.rs` (the activation's log line, pure), `glass_window/popup.rs` (`take_foreground`, the whole ladder on the UI
thread without pauses). Gone: `apps/focus/{retry,zorder}.rs`, `glass_window/raise.rs`, `switcher/fgkey.rs`, the
`TIMER_ACTIVATE_RETRY` timer, `fullscreen::{is_fullscreen_app, is_fullscreen_target, restored_is_fullscreen, is_cloaked_surface}`.

## `dbb-launcher` (2026-12-08)

The pure core of the Start launcher (`docs/start-launcher.md` §10): the shared types (`catalog`, `intent`, `view`), the Win
key machine, search and ranking, the calculator, the panel's model and its geometry. It has **no `windows` dependency** (it
compiles and tests on any OS; `dbb-win` reads the system and `dbb-shell` paints and wires) and carries
`#![forbid(unsafe_code)]`. `dbb-shell` depends on it. Its modules are filled by the work packages of §11 of the spec; the
matching `dbb-win` modules are `apps_folder`, `clipboard`, `control_panel`, `nls`, `recent`, `search_index`, `session`,
`settings_pages`.

## `dbb-trayhook` (2026-12-07)

A tiny DLL that runs **inside explorer**: one `WH_CALLWNDPROCRET` procedure that `dbb-shell` hooks onto the thread of explorer's
`Shell_TrayWnd` so every `Shell_NotifyIcon` call explorer receives is also reported to dbb (`shell-design.md` 6.5, the
explorer observer). `crate-type = ["cdylib", "rlib"]`: the cdylib is `dbb_trayhook.dll` (shipped next to `dbb-shell.exe`, loaded
from a copy named by its hash), the rlib gives `dbb-shell` the shared names. The one dependency is `windows`; `dbb-win` is a
dev-dependency (a test compares the payload bound).

```text
crates/dbb-trayhook/
  src/
    lib.rs          OBSERVER_CLASS, OBSERVED_TRAY_CALL, HOOK_EXPORT; the hook procedure dbb_tray_hook: no allocation, no
                    parsing, no panic path (lints deny unwrap, expect, indexing, arithmetic, panic)  (Windows)
    filter.rs       what is reported: dwData 1, 1..=64 KiB with data, class Shell_TrayWnd                (pure)
    tests.rs        the procedure on every path that must not report
  build.rs          link args for the DLL: static CRT, /DEPENDENTLOADFLAG:0x800
  tests/imports.rs  the built DLL imports KnownDLLs only (PE import table against the registry list) and exports the hook
```

In `dbb-shell`: `tray/host/observe/` (`mod.rs` the handle and the `hook`/`unhook` steps, `thread.rs` the observer thread, its
message-only window and the report, `hook.rs` load/install/remove and the elevation check, `cache.rs` + `sha256.rs` the copy
named by the content hash, `own.rs` our own forwards, `stamps.rs` the order of direct and reported calls, `plan.rs` when to
install or follow explorer, `apply.rs` the host side), `tray/host/refusals.rs` (the windows that refuse `TaskbarCreated`).
