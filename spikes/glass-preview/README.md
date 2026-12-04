# glass-preview

Live tuning tool for the Liquid Glass shader of [`../glass-shader`](../glass-shader/README.md): a borderless glass
bubble floats on your real desktop and refracts what is behind it, and a small egui window has a slider for every
shader parameter. Standalone crate (own `[workspace]`), not part of any root workspace.

```
cd E:\project\desktop-but-better
cargo run --manifest-path spikes/glass-preview/Cargo.toml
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

- This tool no longer sets any display affinity by default. The backdrop is a snapshot (below): grabbed while the bubble
  is off the screen, or around the bubble. The live backdrop is an opt-in checkbox, off at every start and never saved,
  and it says what it costs.
- It matters for the production opt-in refraction mode in `docs/glass-rendering-options.md` (option C, "capture plus
  our own shader", with its feedback-loop answer `SetWindowDisplayAffinity`): that mode, as designed, would pause
  NVIDIA Instant Replay and similar recorders for as long as it is on. A snapshot (or a hide-grab-show refresh) design
  avoids the affinity, at the price of a backdrop that is not live.
- Not tested here, but the same class of side effect: other capture and streaming tools may refuse or blank on a
  protected window.

## Using it

- **Bubble**: drag with the left mouse button; the mouse wheel over it resizes (5 % per notch, corner radius scales
  with it); `Esc` or closing either window quits.
- **Panel**: live numbers, switches, buttons and one slider per parameter (grouped, each with a numeric field and a
  "reset"). The light direction is azimuth + elevation. A "Reference shader look" group holds the original's own values.
- **Backdrop** (see below): "Refresh backdrop (Ctrl+Alt+R)", "Auto-refresh around bubble on drop" (default on), and the
  opt-in "Live backdrop (pauses NVIDIA Instant Replay / some recorders)".
- **Switches**: blur, blur half-res, reference shader (the original from the video, for A/B), show draw rect (magenta
  outline of glass + margin), pause capture (live backdrop only), test card off / dark / light (a flat grey drawn under
  the glass and used as its backdrop, to judge the lighting).
- **Buttons**: Reset all to defaults, Save settings (`spikes/glass-preview/settings.json`, pretty-printed, stable key
  order, every value), Load settings, Save frame PNG (`spikes/glass-preview/out/frame-<UTC timestamp>.png`: the
  bubble composited over its backdrop, window-sized).
- `settings.json` is loaded at startup when it exists; otherwise the glass-shader defaults apply. The live backdrop is
  a runtime mode and is never written to it.

Command line (all optional): `--snapshot PATH` (self-test), `--drop-test` (self-test: `--drop-runs N`, default 30;
`--drop-style around|clean|legacy`, default `around`), `--settings PATH` (use this file instead of
`settings.json`), `--centre X,Y` (bubble centre on the virtual desktop), `--live` (start in live mode),
`--no-exclude` (with `--live`: skip the affinity, a control for the self-test), `--hide-method cloak|hide`,
`--flushes N` (DWM frames to wait after hiding in a clean refresh, default 1).
`GLASS_PREVIEW_TRACE=1` prints how many events of each kind were handled per second (idle debugging).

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
  "Inside" is the window rect (glass plus the 48 px transparent frame, in device pixels, per-monitor DPI v2) plus a 2 px
  margin, and also every rect the window had in the last 250 ms (united per 8 ms), because a captured frame can be a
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

"Live backdrop (pauses NVIDIA Instant Replay / some recorders)". Sets `WDA_EXCLUDEFROMCAPTURE` on the bubble and keeps a
capture session running: the frame pool keeps the newest frame, and only when its dirty regions touch the bubble rect is
that rect copied, and it is republished only if its pixels differ from the last one (the excluded bubble's own redraws
still show up in the dirty regions; without that comparison live mode redraws itself about 58 times a second); a moved or resized bubble re-reads its rect from the held frame. Unchecking it sets
`WDA_NONE` right away, stops the session and takes a fresh snapshot. Pause freezes the live capture; in snapshot mode
the backdrop is always frozen, so the checkbox is disabled there. Cursor and capture border are switched off
(`IsCursorCaptureEnabled = false`, `IsBorderRequired = false`); the panel shows whether the OS accepted them.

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
The captured rect is the whole window (glass + a 48 px transparent stage frame), so the backdrop texture and the render
target line up 1:1 and the blur can read beyond the draw rect.

### Per-monitor DPI v2

`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` first thing in `main`. Every size and position (window, monitor,
capture texture, cursor) is in physical pixels, so "400x160 px" is 400x160 device pixels on any monitor.

### Render only when needed

One thread (winit), `ControlFlow::Wait`. A bubble frame is drawn on: a refreshed or moved backdrop, a settings change,
a resize (and, in live mode, a new capture rect). The panel redraws on egui input or egui's own repaint request; the
numbers refresh at most every 250 ms while the bubble is active, plus one more redraw 350 ms after the last frame so it
shows "idle". All of these are one-shot deadlines; nothing polls. GPU pass times come from timestamp queries read back
one frame late without stalling.

Two redraw loops were found and fixed while measuring idle CPU (each pinned a core): egui-winit answers
`RedrawRequested` with "repaint", so the panel must not forward that event to it; and `Slider::max_decimals` re-rounds
f32 values every frame and reports "changed", so a change only counts when the value really differs.

### Parameters

`src/settings.rs` holds one table (key, label, range, getter, setter) that drives the sliders, the per-slider reset and
`settings.json`. Light direction is saved as azimuth/elevation degrees. Numbers are rounded to 5 decimals.

## Cost

Measured on the owner's machine (RTX 5080, one 2560x1440 monitor, Windows 11 build 26300), **debug build**, bubble
496x256 window (400x160 glass).

| what | number |
|---|---|
| idle CPU, default (snapshot) mode, bubble still, 10 s | **0.0 ms** of process CPU time (0.000 %) |
| idle CPU, live mode, 10 s (the desktop elsewhere is busy) | 62 ms, 0.6 % of one core (was 11 % before the unchanged-pixels check) |
| working set | about 190 MB (debug, wgpu + egui) |
| snapshot grab (new session, first frame, copy, stop) | 12 to 25 ms: first frame 12 to 24 ms, rest about 1 ms |
| **drop refresh** (grab around the bubble), 30 drops | bubble hidden **0 ms** (0 cloaks); grab 15 to 27 ms; new backdrop drawn 0.6 to 1.8 ms after install |
| **clean refresh** (hotkey, button), cloak, 1 `DwmFlush`, new session, render + present before the uncloak, 5 runs | hidden by the app's clock min 31.2 / avg 32.9 / max 33.9 ms; the bubble is missing from the screen for 20.7 avg / 21.4 max ms (frame watcher, 15 runs) |
| same with `SW_HIDE`, 5 runs | hidden min 33.0 / avg 35.2 / max 38.2 ms |
| old drop (cloak, grab, uncloak, then render; `--drop-style legacy`), 15 hold runs | the bubble is missing from the screen for 23.6 avg / 28.6 max ms: the flicker the owner saw |
| rect read out of the snapshot (one drag move) | 0.8 to 0.9 ms (GPU copy, map, row copy of 496x256) |
| CPU time of one bubble frame (encode, submit, present) | 0.8 to 1.5 ms |
| GPU time of one frame (timestamp queries) | blur H 6.4 + blur V 2.0 + glass 2.1 us; reference 6.1 + layer 1.7 us |
| live mode: copy of one changed rect | 1.2 to 2.2 ms (GPU copy, map, copy), frame age at publish 0 to 1.5 ms |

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
5. Renders the real bubble offscreen over the final backdrop and writes `PATH` (composite),
   `PATH-stem-captured.png` (the raw backdrop rect), `-baseline.png` (the startup grab) and `-layer.png` (the
   straight-alpha glass layer).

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

`--live --snapshot PATH` runs the opt-in mode: live capture with the affinity, the old exclusion proof (capture with the
bubble on screen equals the capture taken with the bubble hidden), and the checkbox path: uncheck (affinity removed at
once, session stopped), check again, uncheck.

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
- The 48 px transparent frame around the glass is part of the window: clicks there grab the bubble.
- The control panel is in the backdrop where it overlaps the bubble; the bubble is in the screenshots you take
  (default mode has no affinity).
- Live mode: needs the bubble excluded from capture, which NVIDIA treats as protected content (see Findings).
  `IsBorderRequired = false` was accepted here; the OS may refuse it on other builds (the panel shows it).
- Debug-build numbers only; a clean build takes about 1.5 minutes.
- The hotkey is global: if another app owns Ctrl+Alt+R the panel says "unavailable".

## Versions

wgpu 30.0.2 (same as glass-shader), egui / egui-wgpu / egui-winit 0.38.0 (their wgpu dependency is `30.0`), winit
0.30.13, `windows` 0.62.

## Files

- `src/main.rs` app, event loop, windows, backdrop modes, self-test
- `src/capture.rs` Windows.Graphics.Capture: snapshot grab, live session, rect reader
- `src/gfx.rs` device, surfaces, scene, GPU timer, offscreen render
- `src/panel.rs` egui panel
- `src/settings.rs` parameter table, `settings.json`
- `src/win.rs` Win32 helpers: DPI, display affinity, cloak/hide, hotkey
