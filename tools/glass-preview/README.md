# glass-preview

Live tuning tool for the Liquid Glass shader of the library [`crates/dbb-glass`](../../crates/dbb-glass/README.md) (its
offline checks are in [`../glass-lab`](../glass-lab/README.md)): a borderless glass
bubble floats on your real desktop and refracts what is behind it, and a small egui window has a slider for every
shader parameter. Member of the root Cargo workspace.

```
cd E:\project\desktop-but-better
cargo run -p glass-preview
```

All crates of the repo share the root `target/` (set in `.cargo/config.toml`), so the exe is
`E:\project\desktop-but-better\target\debug\glass-preview.exe`. It finds `settings.json` and `out/` next to this README
whatever the working directory is. Stop a running `glass-preview.exe` before rebuilding (Windows locks the exe).

The debug build is smooth enough (see "Cost"); `--release` is only needed for the lowest CPU numbers. A clean build
compiles wgpu and egui and takes about 1.5 minutes (see the root `AGENTS.md`, "Builds and tests").

## Findings

**`WDA_EXCLUDEFROMCAPTURE` makes NVIDIA ShadowPlay / Instant Replay stop.** While a window with a display affinity
exists, NVIDIA's overlay shows "A protected app is preventing desktop capture, close the app or disable desktop capture
and try again" and turns Instant Replay off: it treats any window with a display affinity as protected content. The
first version of this tool set `WDA_EXCLUDEFROMCAPTURE` on the bubble (to keep it out of its own capture) and triggered
exactly that. Consequences:

- **This tool sets no display affinity in any mode.** The default backdrop is a snapshot (below): grabbed while the
  bubble is off the screen, or around the bubble. The opt-in live backdrop no longer uses an affinity either: since the
  move to `dbb_win::backdrop` (WP-L2) it is a window of ours under the bubble that DWM fills with thumbnails of the
  windows behind it, and that window is what is captured, so the bubble is never in its own backdrop and nothing is
  excluded from capture. **Live mode does not affect NVIDIA Instant Replay** (chosen and measured in
  `docs/live-backdrop.md`; the desktop check of this tool, with Instant Replay on, is still to be run). Before L2 the
  live mode set `WDA_EXCLUDEFROMCAPTURE` on the bubble and did stop it.
- It matters for the production opt-in refraction mode in `docs/glass-rendering-options.md` (option C, "capture plus
  our own shader", with its feedback-loop answer `SetWindowDisplayAffinity`): that answer would pause NVIDIA Instant
  Replay and similar recorders for as long as it is on; the thumbnail mirror of `docs/live-backdrop.md` is the answer
  that does not.
- Not tested here, but the same class of side effect: other capture and streaming tools may refuse or blank on a
  protected window (this tool has none now).

## Using it

- **Bubble**: drag the glass with the left mouse button; the mouse wheel over the glass resizes (5 % per notch, corner
  radius scales with it); `Esc` (after clicking the glass, which gives it the keyboard focus) or closing either
  window quits. Only the glass shape takes input; the transparent frame around it passes every click to the program
  underneath (see "Hit testing").
- **Panel**: live numbers, switches, buttons and one slider per parameter (grouped, each with a numeric field and a
  "reset"). Groups: Appearance, Shape, Lens, Edge light, Dark edge, Shadow, Light (azimuth only: the shader uses the
  screen-plane part of the light direction, default 270 = up) and "Reference shader look" (the original's own values).
  The parameters are those of `docs/liquid-glass-look.md`; lengths named `... (x size)` are fractions of the shorter
  side of the glass.
- **Appearance** (0 ultra-clear, 0.5 default, 1 fully tinted): the macOS 27 slider. It sets the blur (sigma 1.5 / 3 /
  40 px on a 160 px tall glass, relative to the glass size), the veil amount and the chromatic fringe. The panel shows
  what it resolved to (sigma, decimation, reach) in a read-only line under the switches. The other Appearance rows
  scale or add to it: blur scale (0 skips the blur passes), veil scale, saturation, and **glass opacity** (0..1, the
  whole glass output including its dark edge and shadow; 1 = opaque glass, 0 = invisible).
- **Scheme mode** (auto / light / dark, default auto): the veil's light or dark colour. See "Scheme" below. The
  "Light scheme" slider is read-only: it shows the value being drawn.
- **Backdrop** (see below): "Refresh backdrop (Ctrl+Alt+R)", "Auto-refresh around bubble on drop" (default on), and the
  opt-in "Live backdrop".
- **Layers demo**: a group of four checkboxes that draws the bubble as a z-ordered scene (see "Layers demo" below).
- **Switches**: blur, reference shader (the original from the video, for A/B; disabled while the layers demo is on), show draw rect (magenta outline of
  glass + margin), pause capture (live backdrop only), test card off / dark / light (a flat grey drawn under the glass
  and used as its backdrop, to judge the lighting; the scheme follows its luma in auto mode).
- **Buttons**: Reset all to defaults, Save settings (`tools/glass-preview/settings.json`, pretty-printed, stable key
  order, every value), Load settings, Save frame PNG (`tools/glass-preview/out/frame-<UTC timestamp>.png`: the
  bubble composited over its backdrop, window-sized).
- `settings.json` is loaded at startup when it exists; otherwise the `dbb-glass` defaults apply. The live backdrop is
  a runtime mode and is never written to it. The file is `"version": 2`.
- **Settings migration**: a version 1 file (the old rim and specular look) still loads. Its removed keys are ignored;
  so are the three keys that exist in both versions but mean something else now (`rim_width_px`: old rim gradient width
  vs. Gaussian hairline width, `fresnel`: old lit-edge gain vs. overall brightening, `dispersion`: old spread factor
  vs. spread from the lens normal), because applying a v1 number to the v2 meaning would give a different look
  (the load prints which keys it kept at their defaults). The keys checked against the v1 table that kept their meaning
  (`size_w_px`, `size_h_px`, `corner_radius_px`, `margin_px`, `lens_height_px`, `f0`, `light_azimuth_deg`, the `ref_*`
  keys) load as before, and every missing key takes the new default. A file without a `version` key counts as the
  current version. **Every loaded number is clamped to its table row's `[min, max]`** (a hand-edited
  `"rim_width_px": 99` loads as 6), so no file can put a parameter outside what its slider allows.

Command line (all optional): `--snapshot PATH` (self-test), `--drop-test` (self-test: `--drop-runs N`, default 30;
`--drop-style around|clean|legacy`, default `around`), `--settings PATH` (use this file instead of
`settings.json`), `--centre X,Y` (bubble centre on the virtual desktop), `--live` (start in live mode),
`--hide-method cloak|hide`,
`--flushes N` (DWM frames to wait after hiding in a clean refresh, default 1).
`GLASS_PREVIEW_TRACE=1` prints how many events of each kind were handled per second (idle debugging).

### Logging, panics and why the process ended

- Everything is printed through `outln!` / `errln!` (`src/log.rs`), which ignore write errors. `println!` /
  `eprintln!` panic when the stream is gone (a closed pipe, a closed console), and that panic was the likely cause of a
  tool that ended without a word while its output was redirected.
- A **panic hook** appends the panic (time, thread, location, message, backtrace) to
  `tools/glass-preview/out/panic.log` and prints it to stderr when stderr still works.
- **Every way out of the program records a reason** with `log::exit_reason`: one line on stderr and one in
  `tools/glass-preview/out/exit.log` (UTC time, reason): `Esc key`, `the bubble window was closed`,
  `the input window was closed`, `the control panel was closed`, `error: ...` (a fatal error), `self-test ...`,
  `drop test ...`, `the event loop failed: ...`, a bad command line, and `a self-test check failed (exit code 1)`.
  When both streams are closed the file still says why the tool ended. A process that is killed from outside (task
  manager, power) cannot log; a missing last line in `exit.log` then means exactly that.

## Design decisions

### Backdrop: a snapshot (default, no display affinity)

- At start the bubble window is created hidden. One frame of the bubble's monitor is grabbed with
  Windows.Graphics.Capture (new session, wait for its first frame, copy it into a texture of our own, stop the
  session), then the bubble is shown. Nothing keeps capturing afterwards. The refraction and blur read their rect from
  that texture, so dragging over it is smooth and exact (the backdrop is just not live).
- The snapshot is refreshed when: the **Refresh backdrop** button or the global hotkey **Ctrl+Alt+R** is used (a
  hotkey thread sleeps in `GetMessageW`; if the key is taken the panel says so) -> clean refresh; the bubble moves to
  another monitor -> clean refresh; a drag ends, if **Auto-refresh around bubble on drop** is on (default; a plain
  click without moving does nothing) -> **drop refresh**.
- **Drop refresh: the bubble is never hidden, so there is no flicker.** (The first version cloaked the bubble on drop;
  for about one display frame the raw desktop showed where the blurred bubble had been.) The monitor is grabbed with
  the bubble on screen, and every pixel outside the bubble's window rect is taken from that frame; the pixels inside
  keep the previous (clean) snapshot, copied GPU-side into the new texture, so no bubble pixel ever enters the cache.
  "Inside" is the window rect (glass plus the stage frame, see "Stage size", in device pixels, per-monitor DPI v2) plus
  a 2 px margin, and also every rect the window had in the last 250 ms (united per 8 ms), because a captured frame can be a
  vblank or two older than the last move. The price: the pixels under the bubble are as old as the last time the bubble
  was elsewhere; Ctrl+Alt+R refreshes them. The bubble is drawn again 0.6 to 1.8 ms after the new backdrop is
  installed, with the blur running on it.
- **Clean refresh** (hotkey, button, monitor change): present the current frame, cloak the bubble, `DwmFlush`, start a
  new capture session (its first frame is the screen without the bubble), grab, upload the new backdrop, **render and
  present the new frame while still cloaked**, then uncloak, so the first visible frame is already blurred over the new
  backdrop. It is shown again whatever happens (a failed grab shows the bubble and reports in the panel). The control
  panel stays visible; if it overlaps the bubble it simply ends up in the backdrop. Starting the session before the
  cloak (to take its set-up off the hidden time) was tried and dropped: DWM can still compose one frame with the bubble
  after the hide call returned, and that frame put bubble pixels into the cache in 6 of 30 runs.
- Hiding: **`DWMWA_CLOAK`** (the default) or `ShowWindow(SW_HIDE)` / `SW_SHOWNOACTIVATE` (`--hide-method hide`, also the
  automatic fallback if cloaking is refused). Cloak changes no window state, sends no messages and has no animation,
  and the window comes back with the same swap chain. The numbers decided it, see "Cost": cloak left no trace of the
  bubble in the grab in any run (0, 1 and 2 `DwmFlush`), `SW_HIDE` did in some runs (up to 3.5 % of the window at 0 flushes; probably DWM's hide transition, not
  investigated), and cloak is also faster. After hiding, the tool calls `DwmFlush` once, then starts a **new** capture
  session: the first frame of a fresh session is the desktop as it is now, after the bubble is gone.
- Edge pixels are repeated where the bubble's window rect leaves the monitor.

### Live backdrop (opt-in, default off)

"Live backdrop". `running/live.rs` runs a `dbb_win::backdrop::ThumbnailMirror` (see `docs/live-backdrop.md` and the
module doc of `crates/dbb-win/src/backdrop/mod.rs`): a mirror window of ours sits directly under the bubble, covers the
bubble's window rect, shows one DWM thumbnail per window behind it (kept in z-order by WinEvents) and is captured on its
own with Windows.Graphics.Capture. **No window gets a display affinity**, so NVIDIA Instant Replay keeps running; the log
and the panel still print `WDA_NONE` for both windows.

- The mirror is started with the bubble's window rect as its region (virtual-desktop pixels) and the bubble, the input
  window and the panel as the windows that are never part of the backdrop (it adds its own). Moves and resizes of the
  bubble call `set_region`; a move to another monitor starts a new mirror for that monitor. A frame whose region is not
  the bubble's current one is dropped (shown as "stale" in the panel).
- Frames are CPU frames (BGRA read back, uploaded with `write_texture` through the same `install_backdrop` as the
  snapshot); the GPU path of `dbb-win` is not used here. A `FrameCap` of 60 fps holds a frame that arrives sooner than
  16.7 ms after the last present until one deadline (one `ControlFlow::WaitUntil`, no timer otherwise). The mirror's
  threads wake the winit loop through a `UserEvent::CaptureReady`, sent once per waiting frame. With nothing changing
  behind the bubble nothing is delivered and the loop is idle.
- Unchecking stops the mirror (its window is destroyed) and takes a fresh snapshot. **Pause capture** suspends the mirror
  (no frames, its thumbnails are dropped); the last frame stays on the glass, also when the bubble moves. In snapshot
  mode the backdrop is always frozen, so the checkbox is disabled there.

### Transparent window: DirectComposition, premultiplied alpha

wgpu 30's DX12 backend can present through DirectComposition: with
`BackendOptions { dx12: Dx12BackendOptions { presentation_system: Dx12SwapchainKind::DxgiFromVisual, .. } }` it creates
a DirectComposition device, target and visual for the window's HWND and a swap chain for composition. The surface then
reports `CompositeAlphaMode::PreMultiplied` (checked at start; the tool refuses to run if it is missing). The window is
created with `WS_EX_NOREDIRECTIONBITMAP` (winit `with_no_redirection_bitmap`) so the swap chain is the only content.
The glass pass already outputs premultiplied `(rgb * coverage, coverage)`, so the glass is drawn straight into the
swap chain over a transparent clear: pixels outside the shape are alpha 0 and the real desktop shows through, with no
need to re-draw the desktop 1:1. Nothing outside the shape is ever drawn, so DPI mismatches cannot show.
The opaque "draw the backdrop under the glass" fallback was therefore not built.

The same wgpu instance serves the control panel, whose surface is an ordinary opaque one (composite alpha Opaque).

### Reading the rect: CPU readback

Both modes read the bubble rect the same way: `CopySubresourceRegion` of the window rect into a staging texture,
`Map`, a row copy into a reusable buffer, `queue.write_texture` into the backdrop texture. CPU readback, not a shared
D3D11 -> D3D12 texture: the rect is about 500x260 px, the copy is cheap and the sync across two APIs is the hard part.
The captured rect is the whole window (glass + the transparent stage frame, next section), so the backdrop texture and
the render target line up 1:1 and the blur can read beyond the draw rect.

### Stage size: the frame follows the blur reach

The transparent frame around the glass (the "stage") is `max(48, margin + blur_reach_px)` on every side, from the
resolved parameters (`GlassParams::resolve()` of what the renderer gets, so the blur switch counts): `margin` is the
draw margin (18 px at the defaults: the shadow's reach) and `blur_reach_px()` is what the blur reads beyond the draw rect
(kernel radius times decimation, plus the rows and columns the chain rounds its region up by to a multiple of the
decimation, plus 1 px of safety). That is the largest rect the shader can touch, so
the capture never ends inside the blur and clamp-to-edge never repeats a stage edge into it (the old fixed 48 px stage
would have, from roughly appearance 0.65 up). At 400x160:

| appearance | sigma | decimation | blur reach | stage | window |
|---|---|---|---|---|---|
| 0 | 1.5 px | 1 | 7 px | 48 (25 needed) | 496x256 |
| 0.5 | 3 px | 1 | 11 px | 48 (29 needed) | 496x256 |
| 1 | 40 px | 8 | 133 px | **151** (151 needed) | 702x462 |

It is recomputed on every settings change. When it changes, the window is resized around the glass centre (the
glass does not move: `resized_origin` keeps `position + size / 2` exactly, unit-tested) with one `SetWindowPos` that sets
position and size together, the real window size is compared with the request (a mismatch is logged), the scene
(backdrop texture, blur chain) is rebuilt for the real size, the capture rect is read again and the bubble is
**rendered before `apply_settings` returns**, so a resized window never shows an old or empty frame; in live mode the
mirror is pointed at the new rect (`set_region`). A `ScaleFactorChanged` event (the bubble dragged to a monitor with another
scale) is answered with the size from the settings: the window size is in device pixels whatever the scale. The scheme
luma is measured after the backdrop has the new size, not before. The drop-refresh exclusion rect is built from
the window's real rect, so it follows. Moving the Appearance slider therefore resizes the window while it moves; the
`stage:` line printed at start and on each change, and the blur line in the panel, show the numbers.

### Hit testing: two windows, only the glass shape grabs input

The transparent stage frame (up to 151 px wide, at appearance 1 and 400x160)
must not catch clicks that belong to other programs. The first version answered `WM_NCHITTEST` on the bubble window
with `HTTRANSPARENT` outside the glass. That does not work across programs: Microsoft documents `HTTRANSPARENT` as
forwarding the hit test only to windows **of the same thread**, so a click on the frame was swallowed instead of
reaching the desktop icon, browser or game below. It is replaced by two windows:

- **The visible bubble** is `WS_EX_TRANSPARENT | WS_EX_LAYERED` (`Window::set_cursor_hittest(false)` in winit sets
  exactly these). The system hit test skips it at every point, whatever thread or program owns the window below
  (Microsoft, "Layered Windows": with `WS_EX_TRANSPARENT` the shape of a layered window is ignored and the mouse events
  go to the windows underneath). It still presents through the DirectComposition swap chain with
  `WS_EX_NOREDIRECTIONBITMAP` and stays visible (checked by the self-test's control grab: the bubble is on screen and
  seen by the capture). It takes no mouse or keyboard input at all.
- **The input window** (`src/input_window.rs`) is an invisible window of the same rect as the bubble, always on top,
  skipped by the taskbar, with no redirection bitmap and no swap chain, so DWM composes nothing for it. Its **window
  region** (`SetWindowRgn`) is the glass shape: `dbb_win::hit_test` turns `Shape::contains_pixel` (the one definition of
  "on the glass", the rounded box of `dbb_glass::shape` with half a pixel of slack for the anti-aliased rim) into a few
  rectangles (about one per corner row, merged) and builds the region with `ExtCreateRegion`. The unit test compares
  the rectangles with `contains_pixel` for every pixel of several window sizes and shapes. Only a click, wheel notch or
  key press on the glass reaches the app: **drag, wheel resize, Esc and the keyboard focus** are handled by the input
  window (`input_event`). It has no display affinity and is not excluded from anything.
- The layers demo needs nothing more: its panel is the bubble's own glass, so the same region fits (the demo's items lie
  inside the panel silhouette, unit-tested in `demo.rs`).
- Moves and resizes go through one synchronous `SetWindowPos` per window (`Running::place_bubble`), so the input window
  follows the bubble within the same call; the region is rebuilt only when the glass shape or the window size changes
  (a plain move keeps it: it is window-relative). If the system itself moves or resizes the bubble (a DPI change), the
  `Moved` / `Resized` events pull the input window along.
- The earlier reason against `SetWindowRgn` (it clips what DWM composes, so on the visible window it would cut the
  shadow and the dark film) does not apply: the region is on the invisible window only.

The `--snapshot` self-test proves it with real input, see "Verification (click check)".

### Scheme: light or dark veil

`scheme_mode` = auto | light | dark (default auto; `settings.json` key `scheme_mode`). Light and dark pin `scheme` to 1
and 0. Auto (`dbb_glass::scheme`):

- The mean Rec. 709 luma (0..1, display values) of the captured backdrop under the glass shape is measured on the CPU,
  only when the backdrop changes (snapshot, refresh, drag move, live publish), when the test card or the glass shape
  changes, never per frame. At most about 16 000 pixels are sampled (a grid on a big glass). A flat test card counts as
  its own backdrop.
- Hysteresis: light goes dark below 0.45, dark goes light above 0.55; the first measurement splits at 0.5. A luma
  that wobbles around 0.5 never flips it.
- A flip is a 0.25 s cross-fade (smoothstep) of the `scheme` float. The bubble redraws only for the frames of the fade
  (each drawn frame asks for the next while the fade runs, none after its last step). The fade advances at the start
  of every frame *attempt*, drawn or not: when a frame cannot be drawn (resize in flight, no backdrop, swap chain not
  ready) a one-shot 16 ms deadline retries it (not a spin, not a polling timer), so the fade always reaches its end
  and never stays stuck mid-way. The first value after start is taken at once.
- The panel shows the measured luma, what auto decides, and the scheme being drawn (`fading` during a fade).

`glass.scheme` is the value drawn right now, kept in step by the app, so the "Light scheme" slider and the `scheme` key
of `settings.json` are a readout, not an input (the mode is the input).

### Per-monitor DPI v2

`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` first thing in `main`. Every size and position (window, monitor,
capture texture, cursor) is in physical pixels, so "400x160 px" is 400x160 device pixels on any monitor.

### Render only when needed

One thread (winit), `ControlFlow::Wait`. A bubble frame is drawn on: a refreshed or moved backdrop, a settings change,
a resize (and, in live mode, a new capture rect). The panel redraws on egui input or egui's own repaint request; the
numbers refresh at most every 250 ms while the bubble is active, plus one more redraw 350 ms after the last frame so it
shows "idle". All of these are one-shot deadlines; nothing polls. GPU pass times come from timestamp queries read back
one frame late without stalling; the pass names are borrowed (no per-frame allocation), and the panel does one
non-blocking device poll before it reads the numbers, so the readback of an idle bubble's last frame still finishes.

Two redraw loops were found and fixed while measuring idle CPU (each pinned a core): egui-winit answers
`RedrawRequested` with "repaint", so the panel must not forward that event to it; and `Slider::max_decimals` re-rounds
f32 values every frame and reports "changed", so a change only counts when the value really differs.

### Parameters

`src/settings.rs` holds one table (key, label, range, getter, setter) that drives the sliders, the per-slider reset and
`settings.json`. The light direction is saved as an azimuth in degrees (the z component of `light_dir` stays as it was).
Numbers are rounded to 5 decimals. The table is the one of `docs/liquid-glass-look.md` ("`settings.rs` table") plus
`opacity`. Changing Appearance, the blur scale, the size, the draw margin or the shadow reach changes the resolved sigma,
decimation or margin, so the scene rebuilds (as a blur sigma change did before); every other row is a uniform write.

## Layers demo

The bubble drawn through the `dbb-glass` layer scene (`docs/glass-layers.md`): a dock-like panel with four icons and a
text label on it, and a glass button above them. Off by default; with it off the preview draws and behaves exactly as
before (the scene is not even built).

**Use it**: tick **layers demo** in the "Layers demo" group of the panel (or set `"layers_demo": true` in
`settings.json`, or in a file given with `--settings`). Four checkboxes, all saved in `settings.json` before
`test_card`:

| key (default) | checkbox | what it does |
|---|---|---|
| `layers_demo` (false) | layers demo | switches the scene on; turns the reference shader off (it has no scene path) |
| `demo_glass_button` (true) | glass button | the 112x56 glass capsule at z 20, over the panel's right end and the last icon |
| `demo_button_under_icons` (false) | button under icons | the button goes to z 5: the icons are drawn over it, sharp |
| `demo_icons_under_panel` (false) | icons under panel | the icons go to z -10: the panel refracts and blurs them, and the button sees them too |

Under the checkboxes a line shows the live plan from `Scene::stats()`: `passes 6 · dependent glass 1 · work region
138x82`. What each toggle should show (the plan numbers are checked by `--snapshot`; the pictures were looked at for
the default only):

- Default: the icons and the label are crisp and not refracted; the button bends and blurs the last icon below it
  (its look values are the panel's, at the button's size).
- Button under icons: that icon is drawn sharp over the button. Icons under panel: the panel is a *dependent* glass,
  so it refracts and blurs the icons below it, and the plan grows to 7 passes.
- Wheel over the bubble: everything re-lays out from the panel size (icons 0.35 x height, label font 0.1 x height) and
  the label is re-rasterised once per size, never per frame.
- The scheme (auto/light/dark) sets the label colour: near white (L 240 of 255) on the dark scheme, near black (L 26)
  on the light one, blended during the same 0.25 s cross-fade as the veil. The colour is the quad's fill, so no text is
  redrawn for it.

**How it is built** (`src/demo.rs`, `src/demo/icons.rs`; the label text is `dbb_win::text`):

- `Gfx::layers` holds the scene's pipelines (built once). `gfx::Scene` owns `demo: Option<LayersDemo>`, built when the
  setting is on and dropped when it is off. A resize rebuilds the whole `gfx::Scene`, demo included.
- The panel is the bubble's own glass (`settings.effective_glass()`, z 0), so the window size, the capture, `fits()`
  and the hit test (`dbb_win::hit_test` follows the panel shape) are unchanged. Every demo item lies inside the panel
  silhouette (unit-tested for panels from 40x24 to 1200x800 and on the rounded default shape), so clicks on the empty
  stage still pass through.
- The scene draws through `Scene::encode_layer` into the same DirectComposition swap chain and clears it itself
  (transparent, or the test card). `render_bubble` calls `prepare` first; the plan decides the pass list that
  `PassTimer` times (up to 16 passes). `Scene::upload` tells the demo that the backdrop pixels changed
  (`backdrop_changed`). While the demo draws, the plain glass and reference renderers are idle (their sync is skipped;
  it catches up when the demo is switched off). The magenta self-test probe always takes the plain path.
- Icons: four procedural 64x64 gradient squares with a white circle, triangle, bars or ring, made in code and uploaded
  once (no image files, no assets). The quad's corner radius rounds them.
- Label: "Layers demo", CPU-rasterised with **GDI** (Segoe UI semibold, grayscale antialiasing, white on a DIB section,
  coverage becomes alpha) and shown as a `Quad` image. GDI instead of DirectWrite because one solid-colour line needs
  nothing but a coverage mask, and GDI is already a feature of this crate; DirectWrite would add COM, a bitmap render
  target and several `windows` features. Redrawn only when its em height changes.
- Idle cost is zero by construction: `Scene::prepare` returns `false` when nothing changed, and no frame is requested
  without an event.

`--snapshot` with the demo on (a `--settings` file with `layers_demo: true`) adds a `demo check` per toggle: the plan
must have 6 passes with 1 dependent glass (button above icons), 6 / 1 (button under icons), 7 / 2 (icons under panel)
and 3 / 0 (no button), a frame must render, and a `prepare` right after it must have nothing to do. The `-layer.png`
and the composite PNG show the demo.

### Layers demo numbers

Same machine and conditions as "Cost" (RTX 5080, 2560x1440, debug build, 496x256 window, 400x160 glass, appearance 0.5,
sigma 3 px at decimation 1). GPU times are timestamp queries of the timed frame (one pair per pass, copies not timed);
CPU is `render_bubble` (encode, submit, present). From the `demo timing` lines of one `--snapshot` run:

| plan | passes | GPU per pass (us) | GPU total | CPU per frame |
|---|---|---|---|---|
| panel + icons + label, no button | 3 | blur H 5.4, blur V 2.8, target 1.9 | 10.1 us | 0.56 ms |
| + button above icons (default) | 6 | blur H 6.4, V 3.0, work 1.8, blur H 1.8, V 1.9, target 2.3 | 17.1 us | 0.52 ms |
| button under icons | 6 | blur H 6.1, V 2.8, work 1.5, blur H 1.6, V 1.7, target 2.2 | 16.0 us | 0.48 ms |
| icons under panel + button | 7 | work 4.6, blur H 3.2, V 2.6, work 2.0, blur H 1.5, V 1.7, target 1.8 | 17.4 us | 0.44 ms |

The button adds three passes (work, its blur H and V) and its own glass draw: about 7 us on top of the 3-pass panel
(`glass-layers.md` estimated 3 to 5 us). The work region of the default plan is 138x82 px (the button's footprint),
460x220 with the icons under the panel. Between two runs of the same plan the totals move by about 1 us (the default
plan read 16.6 us in an earlier run).

Idle CPU, bubble still: process time over consecutive 10 s windows, started 8 s after launch, `GLASS_PREVIEW_TRACE=1`,
same session, runs alternating between a settings file with the demo on and one with it off:

| run | window 1 / 2 / 3 (ms) |
|---|---|
| demo on, four runs | 0 / 0 / 0, 0 / 0 / 0, 0 / 0 / 0, 15.6 / 0 / 15.6 |
| demo off, three runs | 31.2 / 0 / 0, 0 / 0 / 0, 0 / 15.6 / 15.6 |

The process-time clock ticks in 15.6 ms steps, so 0 to 2 ticks per 10 s is the same noise floor as the "Cost" table
(one graphics-stack thread, no event delivered: the trace prints nothing after start-up). The demo adds nothing at idle.
Working set 187 to 188 MB with the demo on. One more demo-off run ended by itself during its third window (no error
output, not investigated; the process is a window on the owner's desktop).

## Cost

Measured on the owner's machine (RTX 5080, one 2560x1440 monitor, Windows 11 build 26300), **debug build**, bubble
496x256 window (400x160 glass, appearance 0.5, stage 48 px). Rows marked "LK5" were re-measured with the macOS 27 look
(`docs/liquid-glass-look.md`); the others are from before it and were not repeated.

| what | number |
|---|---|
| idle CPU, default (snapshot) mode, bubble still, 10 s windows (LK5) | **0 / 15.6 / 31.2 ms** in three consecutive 10 s windows, and 15.6 ms in 20 s on another run: 0 to 2 ticks of the 15.6 ms process-time clock. The event loop gets no event at all (`GLASS_PREVIEW_TRACE` prints nothing after the start-up second); the ticks come from one background thread of the graphics stack, not from a redraw. Before the macOS 27 look the same measurement read 0.0 ms. |
| scheme cross-fade, LK5 | redraws only for its 0.25 s, then idle again; nothing left running (no timer) |
| bubble window, stage at appearance 0.5 / 1, LK5 | 496x256 / 702x462 (stage 48 / 151 px) |
| GPU time of one frame at the default look, LK5 (timestamp queries) | blur H 6.9 + blur V 2.5 + glass 2.2 = 11.6 us (sigma 6, half resolution; the pre-LK5 sigma 2 full-resolution look was 6.4 + 2.0 + 2.1) |
| CPU time of one bubble frame, LK5 | 0.45 ms (encode, submit, present) |
| rect read out of the snapshot, LK5 (window 496x256) | 0.087 ms per drag move |
| luma measurement of a backdrop (about 16 000 samples) | not timed separately; it runs on every backdrop change and adds to the move cost above |
| idle CPU, live mode, 10 s (the desktop elsewhere is busy), **old affinity + monitor-capture version** | 62 ms, 0.6 % of one core (was 11 % before the unchanged-pixels check). Not measured for the thumbnail mirror (WP-L2): owner desktop check. |
| working set | about 190 MB before, 208 MB with the new look (LK5; debug, wgpu + egui) |
| snapshot grab (new session, first frame, copy, stop) | 12 to 25 ms: first frame 12 to 24 ms, rest about 1 ms |
| **drop refresh** (grab around the bubble), 30 drops | bubble hidden **0 ms** (0 cloaks); grab 15 to 27 ms; new backdrop drawn 0.6 to 1.8 ms after install |
| **clean refresh** (hotkey, button), cloak, 1 `DwmFlush`, new session, render + present before the uncloak, 5 runs | hidden by the app's clock min 31.2 / avg 32.9 / max 33.9 ms; the bubble is missing from the screen for 20.7 avg / 21.4 max ms (frame watcher, 15 runs) |
| same with `SW_HIDE`, 5 runs | hidden min 33.0 / avg 35.2 / max 38.2 ms |
| old drop (cloak, grab, uncloak, then render; `--drop-style legacy`), 15 hold runs | the bubble is missing from the screen for 23.6 avg / 28.6 max ms: the flicker the owner saw |
| rect read out of the snapshot (one drag move), before LK5 | 0.8 to 0.9 ms (GPU copy, map, row copy of 496x256) |
| CPU time of one bubble frame (encode, submit, present), before LK5 | 0.8 to 1.5 ms |
| GPU time of one frame (timestamp queries), before LK5 | blur H 6.4 + blur V 2.0 + glass 2.1 us; reference 6.1 + layer 1.7 us |
| live mode: copy of one changed rect, **old affinity + monitor-capture version** | 1.2 to 2.2 ms (GPU copy, map, copy), frame age at publish 0 to 1.5 ms. Not measured for the thumbnail mirror (WP-L2). |

"Hidden by the app's clock" is the hide call to the show call returning, and includes the grab, the upload and the
new frame; the frame watcher (a capture session reading probe pixels of every frame the compositor makes) measures what
is on the screen. Dragging is smooth in debug (the per-move cost is about 0.15 to 2 ms of CPU); `--release` was not
needed and was not measured.

## Verification (`--snapshot`)

`--snapshot PATH` is a self-test that exits 0 when everything holds and 1 otherwise. Default mode:

1. Logs `GetWindowDisplayAffinity` of both windows (`WDA_NONE (0x0)` required) at start, with the bubble visible, and
   after the refreshes.
2. The startup grab is taken before the bubble has ever been on screen (bubble hidden at creation).
3. Probe: the bubble is drawn as a solid magenta window. A control grab with the bubble on screen must show magenta
   (about 52 %: the part outside the glass shape), or the test proves nothing. Then the refresh path (hide, grab, show)
   runs N times (`--refresh-runs`, default 5) with cloak and with `SW_HIDE`; the grabbed backdrop must contain no
   magenta. The check ignores what the desktop looks like, so a moving desktop (video, game) cannot fool it.
4. Logs the time hidden per refresh and the cost of reading the rect.
5. **Click check** (default flow, runs first, before the proofs below): see "Click check" below.
5b. Hit points: `WindowFromPoint` (no input sent) at the glass point must give the input window, at points of the
   transparent frame (and the cut-off corners of the glass's bounding box) it must give neither the input window nor
   the bubble; at the default stage, at the tinted one and again after the refreshes.
5c. Input window draws nothing: the final grab (bubble cloaked, input window on screen) equals the startup grab (none of
   our windows on screen) under the glass, within 0.5 % of the pixels.
6. Scheme: after the settle, the scheme equals what the mode (or auto's decision on the measured luma) asks for and no
   fade is left running.
7. Stage: appearance goes to 1 and back; the window must be glass + 2 x (margin + blur reach), the scene and the
   capture must have that size, a frame must render, and the hit test must still hold.
8. Renders the real bubble offscreen over the final backdrop and writes `PATH` (composite),
   `PATH-stem-captured.png` (the raw backdrop rect), `-baseline.png` (the startup grab) and `-layer.png` (the
   straight-alpha glass layer).

### Click check (real input, a window of another thread)

`src/click_check.rs`. A nearly invisible window (`WS_EX_LAYERED` alpha 6, `WS_EX_NOACTIVATE`, not topmost) owned by a
**probe thread**, i.e. another thread than the bubble's, is put under the bubble covering its whole rect. The probe
thread then sends real input with `SendInput` (the cursor is placed with `SetCursorPos` and **restored afterwards**;
the mouse moves for about a second, so do not use it during the test) while the event loop keeps running as it does in
normal use:

- at every point of the transparent frame (edges, corners, the cut-off corners of the glass's bounding box): a left
  click must reach the other thread's window (its `WM_LBUTTONDOWN` counter goes up) and must not be taken by the
  input window. This is the case `HTTRANSPARENT` failed;
- on the glass: press and release must reach the input window and must not reach the window below;
- a wheel notch on the glass must arrive as a wheel event, and the app must have grown the glass;
- a drag (press, six moves, release) on the glass must arrive, and the app must have moved the glass centre by exactly
  the injected delta (30, 20); the glass is put back afterwards.

It runs at the default look and again at appearance 1, the widest stage frame. At the very end of the self-test the probe
thread clicks the glass (keyboard focus) and presses **Escape**; the app must quit by it (`escape check`), or the test
fails after 3 s. Why `SendInput` and not posted messages: only the real input path goes through the system hit test,
which is the thing under test. Cost: the cursor jumps for a moment and the click lands on the bubble's glass or on the
probe window; nothing else on the desktop receives a click (the probe window covers the frame points).

### `--drop-test` (the drop flicker)

`--drop-test [--drop-runs N] [--drop-style around|clean|legacy]` simulates 30 drops (6 move steps, then the release the
way a mouse-up does it: even runs hold still 60 ms first, odd runs release 2 ms after the last move) and exits 0 when
everything holds. The bubble is drawn solid magenta. Per run it logs, per presented bubble frame, whether the bubble was
cloaked or hidden, whether the blur passes ran and which backdrop generation the texture held (the first two runs, and
any suspicious run, print every frame). It checks:

1. **Cloaks**: `around` (the app's drop) must make 0 hide/cloak calls and never present a frame while cloaked.
2. **Blur and backdrop**: every presented frame ran the blur passes, and no frame drawn after a backdrop was installed
   still held an older one (no stale blurred texture or bind group); each drop gets a frame after the install.
3. **Cache purity**: the whole cached snapshot is read after each drop and its magenta pixels counted; it must be no more
   than the desktop's own count before the test (0.0000 % here). Bubble pixels in the cache would show.
4. **Visible gap**: the frame watcher looks at four probe pixels in the bubble's corners in every frame the compositor
   makes during the hold runs. A frame without magenta is a frame without the bubble. `around` must have none.
5. `WDA_NONE` on both windows at start and end; no wgpu validation errors.

`--drop-style clean` runs the hotkey refresh as the drop (cloaks on purpose; checks 2, 3 and 5 still apply, and it
reports the gap), `legacy` the first version.

`--live --snapshot PATH` runs the opt-in mode: the live mirror, the mirror check (a mirror frame taken with the bubble on
screen equals the first backdrop, taken before the bubble was shown: the bubble is not in its own backdrop), and the
checkbox path: uncheck (mirror stopped, `WDA_NONE`), check again (mirror running, still `WDA_NONE`), uncheck. The old
affinity proof and `--no-exclude` are gone with the affinity.

Results of the last run are in `out/` (not tracked): `snapshot.png` (default), `snapshot-reference.png` (run through a
`settings.json` with `"reference_shader": true`), `snapshot-live.png`.

## Known limitations

- The snapshot backdrop is not live: a window that moves or a video that plays under the bubble shows the desktop as
  it was at the last refresh (refresh on drop, button, hotkey, monitor change).
- After a drop the pixels under the bubble are as old as the last time the bubble was elsewhere (the drop refresh
  never hides it). Ctrl+Alt+R, the button or a monitor change refresh them with a clean refresh.
- A clean refresh (hotkey, button, monitor change) makes the bubble disappear for about 21 ms; it comes back already
  blurred over the new backdrop. Drops do not do this.
- Content from other apps that is protected from capture (some video players, other windows with a display affinity)
  is black or missing in every backdrop. The glass shows what the capture shows.
- A window rect that straddles two monitors is read from the monitor under the bubble centre; the part on the other
  monitor repeats that monitor's edge pixels.
- The transparent stage frame is part of the window and of every screenshot rect: the window is up to 702x462 at the
  tinted end. Clicks on it pass through to other programs (see "Hit testing"), but a
  screen reader or a tool that lists windows still sees the whole rect, and two windows now exist (the bubble and
  the invisible input window of the same rect).
- Only the glass takes input, so nothing can be dragged by its shadow or the blur frame outside the shape, and the
  bubble itself can never take the keyboard focus: click the glass first, then `Esc`. A click on the glass raises
  and focuses the input window, not the bubble (both are always on top).
- The click-through of the frame is proven with synthetic input (`SendInput`) and a window of another thread of this
  process; it was not exercised with a window of another *process* (clicking a desktop icon through the frame is the
  thing to check by hand). The system's hit test does not distinguish the two.
- The scheme luma is the mean under the glass shape: a backdrop that is half dark and half light flips on its mean,
  not per side (the shader's veil already adapts locally to the blurred luma).
- Moving the Appearance slider resizes the window while it moves (the stage follows the blur reach), which is more
  work per step than any other slider.
- The control panel is in the backdrop where it overlaps the bubble; the bubble is in the screenshots you take
  (default mode has no affinity).
- Live mode (thumbnail mirror): shows what DWM draws as thumbnails of the windows behind the bubble, so a window that
  DWM does not thumbnail, or that the mirror's fidelity rule hides, is not in it (rules in `docs/live-backdrop.md`). A
  move or resize of the bubble restarts the mirror's capture session at the new region (frames of the old region are
  dropped), which costs a `DwmFlush` per step; unmeasured for fast drags. Not run on the desktop yet (WP-L2 was built
  without a desktop run).
- Debug-build numbers only; a clean build takes about 1.5 minutes.
- The hotkey is global: if another app owns Ctrl+Alt+R the panel says "unavailable".

## Versions

wgpu 30.0.2 (same as `dbb-glass`), egui / egui-wgpu / egui-winit 0.38.0 (their wgpu dependency is `30.0`), winit
0.30.13, `windows` 0.62.

## Files

The shaders, parameters and render passes are in [`crates/dbb-glass`](../../crates/dbb-glass/README.md) (this tool turns
on its `reference` feature), and the Win32 plumbing is in [`crates/dbb-win`](../../crates/dbb-win) (DPI, window and
monitor helpers, clocks, the DirectComposition surface, the input window's region, GDI text, a hotkey thread). Under
`src/`:

- `main.rs` module doc, options list, `main`
- `cli.rs` `Args`, `DropStyle`, `parse_args`
- `app.rs` `UserEvent`, `App` (the winit handler that owns `Running`), trace counters, `quit`
- `running/mod.rs` `Running` and its small types; each child file adds one area in an `impl Running` block
- `running/startup.rs` `Running::new` and the first snapshot that shows the bubble
- `running/refresh.rs` reading the bubble's rect from the snapshot, installing a backdrop, clean refresh and drop refresh
- `running/live.rs` live backdrop: on/off, the `dbb_win::backdrop::ThumbnailMirror`, the 60 fps cap, following the bubble
- `running/apply.rs` scheme follow, `apply_settings`, resize around the centre, panel actions, frame export
- `running/bubble.rs` bubble and input window events, wheel resize, drawing and presenting a bubble frame
- `running/panel_window.rs` the control panel window: events, numbers, drawing with egui
- `running/schedule.rs` one-shot timers of the panel, the bubble retries and the self-tests
- `running/selftest/mod.rs` the self-tests: `--snapshot` and `--drop-test`
- `running/selftest/snapshot.rs` `--snapshot` state machine, timeouts, baseline and probe helpers
- `running/selftest/snapshot_checks.rs` proofs on the app's own state: hit points, scheme, stage size, demo plans
- `running/selftest/snapshot_files.rs` backdrop-purity proofs and the PNGs and numbers they write
- `running/selftest/click.rs` the click check of `--snapshot`: real input at the frame and on the glass, Escape probe
- `running/selftest/drop_test.rs` `--drop-test`: simulated drops, per-frame bookkeeping, summary
- `running/selftest/drop_analysis.rs` pure analysis of the drop test: visible gap, magenta counts
- `capture/mod.rs` Windows.Graphics.Capture for the snapshot mode: shared D3D11 types, constants, `Region`
- `capture/reader.rs` `Reader`: copies a rect out of a GPU texture into a CPU buffer
- `capture/snapshot.rs` the default backdrop: one full monitor frame grabbed while the bubble is hidden
- `capture/watch.rs` frame watcher (self-test only)
- `gfx/mod.rs` the preview's pipelines on the `dbb_win::surface` device, per-size sizing helpers, present info
- `gfx/bubble_scene.rs` the bubble's per-size scene: backdrop texture, glass and reference renderers, layers demo
- `gfx/offscreen.rs` offscreen render and the CPU compositing of the PNG exports
- `demo.rs` the layers demo: layout, scene items, sync; `demo/icons.rs` procedural icons (its label text comes from
  `dbb_win::text`, the GDI rasteriser)
- `panel/mod.rs` egui panel: `Action`, `PanelOut`, `show`; `panel/stats.rs` the stats and backdrop blocks;
  `panel/controls.rs` the switches, demo block, buttons and sliders
- `settings/mod.rs` everything tunable, `Settings`; `settings/fields.rs` the slider table;
  `settings/json.rs` `settings.json` (versioned, clamped); `settings/tests.rs` its tests
- `input_window.rs` the invisible input window (drag, wheel, keys): the winit window; its glass-shaped region is a
  `dbb_win::hit_test::HitTest`
- `click_check.rs` self-test probes: a window of another thread, `SendInput` clicks, wheel, drag, Escape
- `pixels.rs` CPU pixel helpers of the self-tests and the frame export
- `report.rs` yes/no, milliseconds, absolute paths, UTC stamp for log lines and file names
- `log.rs` `outln!` / `errln!` that cannot panic, the panic hook, the exit reasons
- `win.rs` what the preview adds to `dbb-win`: winit `Window` adapters over `dbb_win::window`, the hide
  counter of the drop test, the Ctrl+Alt+R hotkey (no display affinity is ever set)
- A unit test of `foo.rs` is in `foo/tests.rs`; a file has 500 lines at most.
- the light/dark scheme (`scheme`), the glass silhouette (`Shape`) and the GPU pass timer (`PassTimer`) are in
  `dbb-glass`
