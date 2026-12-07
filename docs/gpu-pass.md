# GPU pass, phase 1: where the GPU time goes (2026-12-07, branch `gpu-pass`, from 42de0fb)

Goal (owner): less GPU, with every animation, every feature and the exact look. Phase 1 measures and ranks; it changes
no behaviour. What it adds: the `DBB_TRACE` GPU lines, `Scene::pass_sizes`, one `#[ignore]` bench, this file.

## 1. Short version

- **The pixels are not the cost.** One glass frame of the owner's scenes is 10 to 20 us of GPU time in the passes
  (blur H, blur V, glass), 35 to 60 us with the backdrop copy. At 270 frames a second the passes are 0.4 points of one
  second. The 3D engine's time per presented frame (about 180 us, `docs/qa/refraction-gpu.md`) is fixed cost per GPU
  packet and per DWM frame, plus the capture side (gate, ring copy), not shading. Blur levels, decimation, a cached
  blurred backdrop and smaller render targets can each save only microseconds per frame.
- **What scales is the number of frames**, on two axes:
  1. *Backdrop frames* (idle cost): every DWM mirror frame the capture delivers is read, reduced by the pixel gate and
     mostly thrown away. The owner's own log: popups' sources end with "os frames 78, published 16, same pixels 54" and
     "os frames 18, published 4, same pixels 11": two thirds or more of the capture work is for frames that change
     nothing visible.
  2. *Animation frames* (the "doubling"): a dock animation ticks at the compositor rate, about 270 a second on the
     owner's 279 Hz display (`dbb_win::frame_clock`: "DWM composed about 270 frames/s on a 240 Hz-class display"), and
     every tick is a draw, a submit, a present and a DWM frame. The 60 fps cap (`FPS_CAP`) applies to backdrop frames
     only. This is the one big lever and also the one that changes what the animation is; it is the owner's call (item 6).
- DWM (5.4 to 6.8 % of the 3D engine for everything on the PC) cannot be split by owner from this session's data:
  nothing could be toggled on the owner's live desktop (section 4).

## 2. What was added (all behind `DBB_TRACE`; an untraced run has no query set, no poll, one relaxed load per call)

Run the shell with `DBB_TRACE=1` (the log is `%LOCALAPPDATA%\desktop-but-better\logs\dbb-shell.log`). Once a second:

| Line | Meaning |
|---|---|
| `trace gpu window 0x.. : canvas WxH, N passes: label size, ...` (when the plan changes) | passes per frame and the render-target size each draws: blur H and V (with `1/d` decimation and the downsample size), `work`, `target` |
| `gpu window 0x..: canvas WxH presents=N backdrop-copies=C timed=T gpu=U us/frame (worst W) [pass us, ...]` | frames presented a second per glass window, how many carried a backdrop copy, GPU time per frame and per pass from timestamp queries (read one frame late; frames are skipped while a readback is pending, so `timed` can be less than `presents`; a plan over 16 passes is not timed) |
| `gpu source 0x..: os-frames= published= clean= same-pixels= unchecked= skipped=` | per refraction source: frames the OS delivered, frames handed to the glass, frames dropped (no dirty rect / same pixels after the gate / inside the 100 ms recheck / closed unread) |
| `gpu thumbs mirror 0x..: registered= shown= source=X Mpx dest=Y Mpx` (on change, and every 10 s) | DWM thumbnails of one mirror: registered, told to show, and the pixels DWM reads (`source`) and writes (`dest`) |
| `bd-taken`, `bd-stale`, `bd-uploaded` in the per-second counter line | backdrop frames taken from the sources, dropped as stale, uploaded to a glass |

Files: `crates/dbb-shell/src/trace/gpu.rs` (report), `glass_window/gpu/timing.rs` (per-window timer, wraps the existing
`dbb_glass::PassTimer`), `crates/dbb-win/src/backdrop/thumbs/gauge.rs`, `Scene::pass_sizes`
(`dbb-glass/src/scene/encode.rs`, text per pass, no GPU change). Test: `a_timed_window_reports_its_presents_and_pass_times`.

Offline bench (real `Items::sync`, real `Scene`, the owner's `settings.json` look; table on stdout):

    cargo test -p dbb-shell --bin dbb-shell gpu_cost -- --ignored --nocapture

Read-only live counters (no input, nothing activated):

    # 30 s of \GPU Engine(*)\Utilization Percentage, summed per process and engine type, for dwm and dbb-shell
    Get-Counter -Counter '\GPU Engine(*)\Utilization Percentage' -SampleInterval 1 -MaxSamples 30

## 3. Measurements

### 3.1 Offline: GPU time per frame (RTX 5080, DX12, timestamp queries, 200 frames after 10 warm-up)

Look: appearance 1, blur 1.08, refraction 1.05, edge_dark 1, opacity 1 (settings.json), dpi 96. The backdrop is a flat
grey texture (the cost does not depend on the content). Canvas = window grown by the blur reach in 32 px steps, as the
source does. The copy is the ring frame into the canvas texture (wall time of 200 queued copies, an upper bound).

| Scene (window) | Canvas | Passes (target size) | Passes us | Copy us | Frame us |
|---|---|---|---|---|---|
| top bar strip, flat (2560x29) | 2624x93, 0.24 Mpx | blur H 1282x41 (1/2, +down 1306x41) 5.5; blur V 1282x17 3.0; glass 2560x29 1.6 | 10 | 24 | 34 |
| dock at rest 476x121, bounds 600x160 (800x160) | 1184x544, 0.64 Mpx | blur H 63x55 (1/8, +down 99x55) 8.2; V 64x20 4.2; glass 800x160 1.5 | 14 | 33 | 46 |
| dock magnified 600x160 (800x160) | 1184x544 | H 80x61 (1/8) 8.3; V 80x25 2.3; glass 1.8 | 12 | 37 | 49 |
| dock at rest + label pill 120x36 (800x200) | 1184x584 | two chains (1/8 and 1/2): 9.2 + 2.7 + 2.6 + 2.5; glass 1.8 | 19 | 40 | 58 |
| popover 604x249 (640x285) | 1152x797, 0.92 Mpx | H 83x91 (1/8) 9.4; V 83x39 2.9; glass 2.4 | 15 | 39 | 54 |

Reading: with `appearance = 1` every glass blurs at 1/8 (the dock, the popover) or 1/2 (the strip), so the blur is a few
thousand texels. The glass pass (lens, edge, composite) is 1.5 to 2.4 us. "Refraction", "edge" and "composite" are one
pass in this renderer, so they have no cost of their own to cut. At 60 backdrop frames a second a source's frame costs
0.2 to 0.3 points; at 270 animation frames a second the passes alone cost 0.3 to 0.5 points. Numbers were taken
back-to-back at boosted clocks; real frames are sparse and run at lower clocks, so the live figure per frame is higher
(that is what the trace will show).

Canvas area: 3.2 times the strip's own area for the bar, about 11 times the dock's glass, 6 times the popover's. Part of
the dock's canvas is off the monitor (it sits at the bottom edge) and is filled by edge replication, not captured.

### 3.2 Live, read-only (the owner's running build 42de0fb, 30 s, 1 s samples, the owner using the PC)

| Process, engine | Mean % | Max % |
|---|---|---|
| dbb-shell 3D | 1.83 | 2.53 |
| dwm 3D | 6.81 | 8.58 |
| dwm copy | 0.04 | 0.07 |
| everything else 3D / video encode | 8.4 / 7.1 | 14.0 / 7.4 |

Not idle (a video encode ran, content moved behind the regions): dbb-shell was at 2.8 times the 0.65 % of the brief's
baseline, dwm at 1.3 times. It confirms that **dbb-shell's GPU use follows what changes behind its regions**, not what it
draws. No before / during split and no animation could be taken (section 4).

### 3.3 From earlier work (`docs/qa/refraction-gpu.md`, product code in a spike, 60 Hz change behind a dock region)

Engine time per presented frame about 180 us; the three glass passes about 10 us (now measured again: 10 to 14); gate
0.14 points of 1.1; capture + gate + ring copy 0.57 points of 1.1; fixed cost about 30 to 80 us of engine time per GPU
submission (inferred). A maximised Chrome window behind a region cost 0.52 % with 2 frames presented in 45 s.

## 4. What could not be measured, and why

- **No instrumented live run.** The owner's `dbb-shell` holds `Local\desktop-but-better.shell`; a second UI exits at
  once, and stopping the owner's shell is not mine to do (it restores the Windows taskbar and ends their session's bars).
  So no live idle run with `DBB_TRACE`, no GPU ms per frame, no `os-frames` against `presents`, no animation or popover
  open. The instrumentation is built and tested headless; the first thing phase 2 needs is **one traced run in the owner's
  session** (`DBB_TRACE=1` before `dbb`, 30 s idle, then 30 s of hovering the dock, then one popover open) or a window
  where the owner stops their shell for two minutes.
- `--sim-cursor` only scripts the dock's monitor-follow mode; it cannot drive a magnify or a slide without the real mouse.
  `--open-popover` takes the foreground (`boot.rs`), which the desktop rules forbid; `--pin-popover` does not, but needs
  the same free mutex.
- dwm's share cannot be split into dbb's and the rest by any offline method; an A/B needs the shell stopped and started
  with the owner's desktop otherwise the same (interleaved, at least three pairs).

## 5. Ranked plan

Estimates marked [M] rest on a measurement above, [E] on arithmetic from one, [U] are unmeasured guesses that the
trace settles. "Pixel" = visible pixels identical by construction; "gate" = no visible change, checked as written.

| # | Change | Saving idle / animating | Look risk and check | Files | Size |
|---|---|---|---|---|---|
| 1 | **Clip each thumbnail's source to the region** (`layout_thumbnail` today sends the whole grown window as `rcSource` and lets DWM clip the destination, so a change anywhere in a big window makes DWM re-render the mirror and the capture deliver a frame; the pixel gate then drops it). Clip `rcSource` and `rcDestination` by the same amount (1:1, so same texels); keep unclipped for a posed (animating) window. | Idle: the lever. Up to the "same pixels" share of capture frames, 54 of 78 and 11 of 18 in the owner's log [M], so up to about two thirds of the gate and ring work and a matching cut of DWM's mirror renders. Capture + gate are about half of a busy source's engine time [M, 3.3]: up to about 30 % of dbb-shell's 3D under a busy backdrop. Animating: none. Whether DWM tracks dirty rectangles per `rcSource` is **[U]**: do a 20-minute spike first (one animating window half outside a region, clipped against unclipped, count `os-frames`) before building more. | Pixel. Check: published frames equal before / after (the live-backdrop gates), trace `same-pixels` falls and `published` does not. | `dbb-win/src/backdrop/geometry.rs` (`layout_clipped`), `thumbs.rs` (`lay_out`), `geometry/tests.rs` | S code, M proof |
| 2 | **Drop capture frames beyond the 60 fps cap before the gate and the ring copy.** The cap is applied by the owner after the gate has read the frame and the ring has copied it; a source that changes at the display rate (up to about 270 a second: a game, a fast scroll behind the bar) pays 270 gate probes and ring writes for at most 60 draws. Reuse the quiet-spell mechanism (keep the newest frame, one timer, check it when the interval ends). | Idle: 0 on a quiet desktop. Busy backdrop above 60 Hz: up to 3/4 of the capture-side work [E: 60 of 270]. Animating: none (the backdrop is not changing while the dock animates). | Gate: nothing shows later than one cap interval (16.7 ms, what the cap already allows); the newest frame always shows. Check: `drag` gate of live-backdrop, `os-frames` against `published` with a 270 Hz change behind. | `dbb-win/src/backdrop/feed/handler/mod.rs`, `gate/pace.rs`, tests | M |
| 3 | **Gate by one reduction pass instead of copy + `GenerateMips`.** Today each probed frame is copied whole into a scratch texture and mipped (a third more writes) to read a 1/8 level. One shader pass over the capture texture into the small texture does the same job. | Gate was 0.14 points of 1.1 [M, 3.3]; this saves about half: 5 to 7 % of a busy source. Idle: proportional to the frames of item 1 and 2. | Not visible (it decides which frames to drop). Rounding differs by up to 1 level from the mip chain, tolerance is 3, so a borderline slow fade may show one frame earlier or later; check with the gate tests. | `dbb-win/src/backdrop/gate/mod.rs` | M to L |
| 4 | **Cull windows hidden by a union of opaque windows**, not only by one window that covers the whole region (`cull_occluded`). Two snapped windows side by side leave everything under them registered; a registered thumbnail may also keep a hidden window rendering at full rate [U], and its changes wake the mirror. | Idle and animating: only when a hidden window changes (a video under a snapped pair, a wallpaper engine). [U] until `gpu thumbs` shows `registered` against what is visible. | Pixel (a covered window shows nothing). Check: unit test on rectangles; the traced `shown` count falls, published frames equal. | `dbb-win/src/backdrop/fidelity.rs`, `windows_set.rs` | S to M |
| 5 | **Fold the luma read's copy into the frame's own submit** (`glass.scheme = auto`): `start_readback` records and submits its own command buffer, at most 4 times a second a window while the backdrop changes. | 4 packets a second a window while a backdrop animates: about 0.02 to 0.04 points [E: 4 x 30 to 80 us]. | Pixel (the luma is the same texels). | `glass_window/gpu/readback.rs`, `mod.rs` | S |
| 6 | **Animation ticks at the compositor rate** (about 270 a second here) **capped to a fixed rate**, for example the pace of a 144 Hz display. Every tick is a draw, a submit, a present and a DWM frame; this is the one change that cuts the "doubling" itself. | Animating: about half of the animation's GPU and DWM cost at 144 against 270 [E]. Idle: 0. | **Changes what the animation is** on a 279 Hz display (fewer steps a second); not "exact look" in motion. Needs the owner's decision; not planned. | `dbb-win/src/frame_clock/*`, dock and bar animators | S, owner's call |

Examined, not worth doing (numbers above):

- Cache the blurred backdrop during an animation, or a different blur chain: the blur is 5 to 12 us of a frame; during
  a magnify the region changes every frame anyway; a changed decimation grid would also change pixels.
- Smaller render targets or less magnification headroom at rest: the pass sizes are already 1/8 to 1/2 and the target
  pass is 1.5 to 2.4 us; reserve sizes cost memory, not time.
- Full-size blur chains: none exist (every chain in the owner's look is decimated).
- Skipping idle redraws: `draw_frame` already returns without a frame when nothing changed; a clock tick or a tray icon
  redraws one window for about 35 us once a minute or so.
- Present mode: `Mailbox` with the 60 fps cap; vsync would block, not save GPU time.
- Lower capture resolution, fewer ring slots, merging the ring write and the gate into one packet: measured and
  rejected in `docs/qa/refraction-gpu.md`.
- One source for two monitors' bars: each bar has its own region and its own changes behind it; the sources are
  independent by design.

## 6. Phase 2 starts with

1. One traced run (section 4) to turn [U] and [E] into numbers, and to read the idle split: `presents`, `os-frames`,
   `published`, `same-pixels` per source.
2. The spike of item 1 (the cheapest test with the biggest possible gain).
3. Items 2, 4, 5 as the traces justify them; item 6 only if the owner asks.

## 7. Phase 2 (2026-12-07, branch `gpu-capture`, from 0e484ab): items 1, 2 and 4

All spikes are `#[ignore]` tests that open their own windows on the secondary monitor (`WS_EX_NOACTIVATE`,
`SW_SHOWNOACTIVATE`, no input, nothing activated). Debug build, 240 Hz secondary monitor, RTX 5080.

| Item | Result | Built |
|---|---|---|
| 1 Clip `rcSource` | **Does not help. Not built.** | no |
| 2 Cap before the gate | **Costs more, not less. Not built.** | no |
| 4 Cull by a union of windows | **Works: 40 mirror frames/s to 0, pixels identical.** | yes |

### 7.1 Item 1: the spike says no

`capture::spike::clip` (`cargo test -p dbb-win --lib capture::spike::clip -- --ignored --nocapture`): a 400x300 stage
window repaints one half every 16 ms; a mirror shows 150x200 of the static half, once with the whole stage as `rcSource`
(what `layout_thumbnail` sends today), once with `rcSource` clipped to the shown part (destination moved by the same
amount).

| Stage repaints | `rcSource` whole | `rcSource` clipped |
|---|---|---|
| outside the shown part | 40.0 frames/s | 39.8 frames/s |
| inside the shown part | 39.8 frames/s | 39.8 frames/s |
| nothing | 0.0 | 0.0 |

No frame reported an empty dirty rectangle. DWM marks a mirror dirty when the source window changes anywhere, whatever
`rcSource` is. A clip would have no effect on `os-frames`, so `layout_thumbnail` stays as it is. (GDI stage window; a
flip-model app could differ, but the dirty unit is the window's redirection surface.)

### 7.2 Item 2: capping before the gate does not pay

Built and measured (a `max_publish_hz` option on the feed: a frame less than one interval after the last published frame
is kept unchecked and the newest is checked when the interval ends, through the existing recheck timer), then removed.
Test window changing every 4 ms (244 changes/s), two interleaved runs of each, 6 s:

| | os frames/s | published/s | unchecked/s | process Mcyc/s |
|---|---|---|---|---|
| no cap (today) | 35 / 39 | 26 / 30 | 0.2 / 0 | 189 / 164 |
| cap 60 | 243 / 245 | 54 / 54 | 191 / 192 | 236 / 227 |
| cap 20 | 244 / 245 | 20 / 20 | 224 / 225 | 209 / 199 |

Without a cap the source already limits itself: the gate's wait for the GPU holds the callback, and the frames that
arrive meanwhile coalesce in the capture's mailbox, so the owner sees 26 to 30 frames a second, not 244. With a cap the
callback returns at once, DWM delivers every frame (243 a second), each costs a retain and a timer check, and the owner
publishes 54 frames a second instead of 28: more glass draws and 20 to 40 % more CPU. The owner's trace (20 to 26
`os-frames` a second per top bar source) is far below 60 anyway. Nothing nearer the cap exists to save, so the option
was not kept (no unused code). Latency of a lone change after a burst was the same (mean 7 ms) in every row.

### 7.3 Item 4: union cull

`fidelity/cover.rs` (`cull_covered`, pure geometry, 9 unit tests in `fidelity/cover/tests.rs`): after the single-window
cull, a window is dropped when every pixel of its reach (frame + shadow) over the visible region lies inside the union
of the opaque windows above it that are kept. An opaque window hides its visible frame less the four 8 px (DPI
scaled) corner squares, so the notch between two rounded corners keeps what is below. Translucent, animating or
frame-less windows hide nothing. `windows_set::behind` calls it and reports `culled`; `ThumbTracker` rebuilds the list
(instead of moving one thumbnail) when an opaque window of the list moves while something was culled, because it may
uncover what was left out (`tracker/animate.rs`, `tracker/mod.rs`).

`capture::spike::cull` (own windows `A` repainting every 16 ms under `B` and `C`, opaque, side by side, together
covering the region): without the union cull 3 thumbnails registered and the mirror delivered **40 frames/s**; with it
2 registered and **0 frames/s**; 0 of 80000 bytes of the region differ between the two.

### 7.4 Live run for the owner (before and after)

Before (build 2882d0f, from the owner's trace): top bar sources `os-frames=20-26 published=11-18 same-pixels=7-9` a
second, about 13 us GPU per frame; dock source during magnify `os-frames=8-11 published=1-2 same-pixels=6-8`.

After: restart dbb with `DBB_TRACE=1` from this branch's build, and read `dbb-shell.log`:

- A scene with two windows snapped side by side over a bar (or the dock) and a third window changing under them (a
  video, a terminal) is where item 4 acts: the `gpu thumbs mirror` line's `registered`/`shown` falls by the hidden
  windows, and that source's `os-frames` (`gpu source`) falls with it. On an ordinary desktop (one maximised or no
  covering windows) nothing changes: item 4 only removes windows that are fully hidden.
- Items 1 and 2 changed no code, so `os-frames`, `published` and `same-pixels` of every other source stay as the baseline.
