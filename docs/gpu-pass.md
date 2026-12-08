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
     only. This was the one big lever; done 2026-12-08: each animation window now draws at most half its monitor's refresh rate by default (`motion.fps_ratio`, floor 60 fps, `visual-design.md` 1).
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

## 7. Phase 2 (2026-12-07): items 1, 2 and 4, and a fix to the single-window cull

The spikes ran on branch `gpu-capture` (from 0e484ab), as `#[ignore]` tests that open their own windows on the
secondary monitor (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, no input, nothing activated). Debug build, 240 Hz secondary
monitor at 96 DPI, RTX 5080. Items 1 and 2 changed nothing in `main`; 7.3 and 7.4 are merged code.

| Item | Result | In `main` |
|---|---|---|
| 1 Clip `rcSource` | No gain. | no |
| 2 Cap before the gate | Costs more, not less. | no |
| 4 Cull by a union of windows | Works; 0 differing region bytes on real rounded windows. | yes (7.3) |
| Single-window cull, visible frame and rounded corners | Look fix. | yes (7.4) |

### 7.1 Item 1: clipped `rcSource` gives no gain

A 400x300 GDI stage window repaints one half every 16 ms; a mirror shows 150x200 of the static half, once with the whole
stage as `rcSource` (what `layout_thumbnail` sends today), once with `rcSource` clipped to the shown part (destination
moved by the same amount).

| Stage repaints | `rcSource` whole | `rcSource` clipped |
|---|---|---|
| outside the shown part | 40.0 mirror frames/s | 39.8 mirror frames/s |
| inside the shown part | 39.8 | 39.8 |
| nothing | 0.0 | 0.0 |

DWM marks a thumbnail dirty on any change of its source, whatever `rcSource` is, so a clip has no effect on
`os-frames` and `layout_thumbnail` stays as it is. Tested with a GDI stage only; a flip-model app could differ, but the
dirty unit is the window's redirection surface.

### 7.2 Item 2: an early 60 fps cap costs more

Built and measured (a `max_publish_hz` option on the feed: a frame less than one interval after the last published
frame is kept unchecked, and the newest is checked when the interval ends), then removed. Test window changing every
4 ms (244 changes/s), two interleaved runs of each, 6 s:

| | os-frames/s | published/s | process Mcyc/s |
|---|---|---|---|
| no cap (today) | 35 / 39 | 26 / 30 | 189 / 164 |
| cap 60 | 243 / 245 | 54 / 54 | 236 / 227 |

The gate's wait for the GPU already limits a source to about 30 frames a second: the callback is held, and the frames
that arrive meanwhile coalesce in the capture's mailbox. With a cap the callback returns at once, DWM delivers every
frame, each costs a retain and a timer check, and the owner publishes about twice as many frames: more glass draws and
20 to 40 % more CPU. The owner's trace (20 to 26 `os-frames` a second per top bar source) is far below 60 anyway.

### 7.3 Item 4: union cull

After the single-window cull (7.4), a window is culled when every pixel of its reach (frame and shadow) over the visible
region lies inside the union of what the opaque windows above it hide. `fidelity/cover.rs` (`cull_covered`, pure
geometry) does the judging; `windows_set::behind` reads the OS (`windows_set/shape.rs`) and calls it; `ThumbTracker`
(`tracker/cull.rs`) decides when the list must be made again. A culled window is **not unregistered**: its thumbnail
stays registered in its place of the z-order with `fVisible = false` (`WinEntry::culled`, `ThumbSet`), see "Hidden
thumbnails" below.

**What a cover hides.** The rules are the single-window cull's, applied to each cover:

- its frame is `DWMWA_EXTENDED_FRAME_BOUNDS` (`windows_set::judged_frame`); no frame, or one with no area (an inverted
  frame from another program gave a panic in the first version), hides nothing;
- a maximised or fullscreen window is square; any other leaves four corner squares open, 16 px at 96 DPI scaled by the
  larger of its DPI and its monitor's (`corner_size`);
- any other window also leaves its border ring open: the 1 px line DWM draws on the edge of the frame is translucent
  (`border_size`, scaled like the corners). **Measured, not guessed:** two rounded windows whose frames touch, a window
  below them, a region over the seam: 480 of 48000 region bytes differed, the two columns of the seam (a mirror pixel
  on the border is the border's grey at alpha 111 of 255 over what is below). So windows that only touch hide nothing
  at the seam, and the cull acts when the covers overlap by more than the border, or one covers the region alone;
- not covers: a window that is layered or has a transparent style, one with a window region (`GetWindowRgnBox`), one
  with the acrylic backdrop (`DWMWA_SYSTEMBACKDROP_TYPE` transient), one that animates, one in a move or size loop, one
  that changes its zoom state (the maximise morph is still drawn at the old frame), and one whose thumbnail is DWM's
  placeholder (the mirror shows nothing of it; known once it is registered, so a list that counted one is made again at
  once). The Mica (`MAINWINDOW`) and Mica Alt (`TABBEDWINDOW`) backdrops count as opaque: **measured** (`framed` spike,
  `DBB_CULL_BACKDROP=main` and `=tabbed` on window `B`, 8 regions each, one inside `B`'s title bar): 0 region
  bytes differ from the un-culled mirror in every case, and `A` was culled where it should be. The test windows are never
  activated, so this is Mica's inactive look; the active material is not compared. Window `B` with the acrylic type
  (`=transient`) is kept as a non-cover (the test's expectation that `A` is culled fails, as it should);
- the host backdrop brush (`DWMWA_USE_HOSTBACKDROPBRUSH`) is not asked: the attribute is write-only (`DwmGetWindowAttribute`
  returns `E_INVALIDARG`), so the query the first version made never fired. It is a residual risk, below.

**When the list is made again.** `Behind::cull` names the covers that touch a culled window's hidden part, with the
frame each hid it with. A location event makes a new list when the moved window is one of those covers and its frame
changed or it is no longer opaque (also when the cover is not registered, or no longer touches the region: a cover
whose registration DWM refused is still a cover), or when it is a culled window itself (it may have left its hiding
place); any other window moving moves one thumbnail, as before. A move or size loop of a cover makes one list at its
start (it is not a cover while the loop runs) and one at its end. Before, every move of any opaque window in the list
made a new list as soon as anything was culled. A cover moved by a program in steps (a tiling window manager) makes a
new list at every step, each seen after DWM drew it; the list is made of cheap property updates (below), 28 to 43 ms
for 100 steps (the drag table).

**Hidden thumbnails** (`WinEntry::culled`). The first version unregistered a culled window, so when a cover started to
close, hide or minimise, the list that had to register the window again below the cover's thumbnail was held back until
the exit animation was over (a re-registered leaving thumbnail loses its fade): for 150 to 250 ms the mirror showed the
cover fading over whatever was under the culled window. Measured (`capture::spike::cull::hidden`, `A` repaints every
16 ms under `B` and `C`, 4 s each, mirror frames a second):

| `A` | frames/s |
|---|---|
| registered and visible (no cull) | 36.5 |
| not registered | 0 |
| registered with `fVisible = false` | 0 |
| registered, no property set | 0 |

A hidden thumbnail costs DWM no mirror frame, so a culled window stays registered and uncovering it is a property
update (`fVisible = true`), never a reorder: the list `[A, W]` stays `[A, W]` when `W` starts an exit animation and
`A` stops being culled, so nothing is held back (`tracker::cull::tests::a_cover_that_starts_hiding_lists_what_it_hid_at_once`).
Costs: a culled window is registered (one `DwmRegisterThumbnail` when it first enters the list), not asked for its
source size (the placeholder test), opacity, DPI or animation flag until it is shown (the size is asked when the flag goes
from culled to shown), and counted in `stats.thumbs`, not in `last_list`. A culled window starts no exit animation
(`ThumbSet::info` says nothing of it).

**A culled window that leaves or is reordered.** `ThumbSet::apply` first unregisters, one by one, the thumbnails of the
windows that are not in the new list (that changes no draw order, as the end of an exit animation does with `remove`), then
diffs what is left against the list by the shared bottom. Before, one culled window that closed, or three that changed
order, re-registered everything above it, and `would_drop_leaving` held the list back while a cover was fading, leaving the
windows it had hidden hidden. Now `drops_leaving` looks at the order of what stays only, and a list that is still held back
runs `ThumbSet::refresh` (the per-window layout of `apply`, no registration): a window that is not culled any more shows in
its old slot until the real list goes in. Tests: `tracker::cull::tests::a_culled_window_that_leaves_registers_nothing_above_it_again`,
`minimising_every_window_keeps_the_cover_that_fades_and_drops_the_culled_ones`,
`a_reorder_under_a_fading_cover_is_held_back_but_shows_what_it_uncovers`; `thumbs::tests::a_rebuild_that_would_register_a_leaving_window_again_is_seen`.

**Flip-model sources.** The table above is a GDI window. With `A` a wgpu window presenting a flip-model swap chain
continuously (`capture::spike::cull::hidden::a_hidden_thumbnail_of_a_flip_model_window`, DX12, vsynced, 4 s each, secondary
monitor; two runs, ranges):

| `A` (flip model) | frames/s |
|---|---|
| registered and visible (no cull) | 240 to 280 |
| not registered | 0 to 0.5 |
| registered with `fVisible = false` | 0 to 0.5 |
| ten registrations, all `fVisible = false` | 0 |
| registered, no property set | 0 |

A hidden flip-model thumbnail, one or ten of them, produces no more mirror frames than none: a culled window stays
registered whatever it presents with. The CPU time of `dwm.exe` was not measured: a normal process cannot open it
(`OpenProcess` gives access denied).

**Measured** (`capture::spike::cull`, own windows on the secondary monitor, never activated):

| What | Without the cull | With it |
|---|---|---|
| `A` repaints every 16 ms under frameless `B` and `C` overlapping by 20 px: thumbnails shown (registered) | 3 (3) | 2 (3) |
| the same: mirror frames a second | 37.5 to 40 | 0 |
| the same: region bytes that differ (80000) | | 0 |
| framed windows (`WS_OVERLAPPEDWINDOW`), overlapping by 24 px, 3 regions (below the corners, just under the corner squares, C's corner over B): bytes that differ (48000, 1600, 64) | | 0, 0, 0 |
| framed windows, frames touching, region on the seam (48000) and at the seam's corners (480): `A` | | kept; dropping it by hand would change 480 and 160 bytes |
| one framed window, region on its frame edge (4800), and one pixel inside it | | kept (without the border rule: culled, 240 bytes differ) and culled, 0 differ |
| the same, region inside the title bar (6400), `B` with no backdrop, Mica or Mica Alt | | culled, 0 differ, 0 differ, 0 differ |

Drag of a window (100 steps of 1 px, the tracker driven with its location events, `stats.rebuilds` and `busy_ns`):

| Drag | Before (rule: any opaque window of the list, once something is culled) | After |
|---|---|---|
| `D`, in the list by its shadow, hides nothing | 100 new lists, 57 ms busy | 0 new lists, 100 thumbnail moves, 5 to 7 ms |
| `B`, hides `A`, moved by program | 100 new lists, 62 ms | 100 new lists, 28 to 43 ms (each step may uncover `A`; `A` is registered hidden, so a list is property updates) |
| `B` in a move loop | 100 new lists, 62 ms | 2 new lists, 100 thumbnail moves, 5 to 7 ms |

**Running the spikes together.** `cargo test -p dbb-win --lib capture::spike::cull -- --ignored --test-threads 1` ran the
four tests in one process and crashed with an access violation at the start of the second capture test. A stack of the
fault (a vectored exception handler printing a backtrace) put it in `GraphicsCaptureSession::IsSupported` called through
the `windows` crate's cached activation factory: every test runs on a thread of its own, the first test's thread ended,
its implicit multithreaded apartment went with it, and the cached factory was dead. It was not the capture teardown
(the old `Drop` also ran 6 single-test runs without a crash). The product is exposed to the same: no thread holds the
multithreaded apartment for the life of the process (the audio, network, media and tab-title workers uninitialise when
their items turn off, the `wallpaper` workers are one thread per request), and the `windows` crate asks for the apartment
(`CoIncrementMTAUsage`) only when the first load of a factory fails with `CO_E_NOTINITIALIZED`. So `dbb_win::apartment::keep_mta_alive`
counts one usage that is never given back: `dbb-shell` and `dbb-settings` call it at the start of `main`, and
`capture::item_for_window` and `item_for_monitor` call it too (tools and tests). The result is logged once at info; a
failure is a warning. The four spikes pass twice in a row.
`CaptureSession::drop` still had a race: it removed the handler and closed the pool before taking the state lock, so a
`FrameArrived` that was running used a closing pool; it now sets `stopped` under the lock first.

DPI: the secondary monitor is at 100 %; 150 % could not be set without changing the owner's display scale, so the
scaling of corner and border is covered by unit tests only (`windows_set::tests`, `fidelity::tests`).

**Residual risks.**

- A window that draws transparent pixels into a plain surface (no layered style, no region, no acrylic backdrop) counts
  as opaque. A window with its frame extended over the whole client area (`DwmExtendFrameIntoClientArea`), with blur
  behind (`DwmEnableBlurBehindWindow`, `SetWindowCompositionAttribute` with an accent policy) or with the host backdrop
  brush (`DWMWA_USE_HOSTBACKDROPBRUSH`, write-only: reading it returns `E_INVALIDARG`) cannot be told from an opaque
  one: none of them has a getter. Such a window that covers a culled window shows what is below the culled window in
  the mirror, as if the culled one were missing, until the cover moves.
- The border is assumed to be at most `ceil(dpi / 96)` px; measured at 96 DPI only.
- Mica and Mica Alt covers were compared in their inactive look only (the test windows are never activated): the active
  material was not compared.
- One frame: a cover moved by a program (`SetWindowPos`, no move or size loop) is seen by its location event, after DWM
  drew it at the new place, so what it uncovers shows one frame late. The same for a cover that turns translucent
  without moving: a style change sends no event; it is seen at the next location or structural event.
- A window manager that tiles by moving windows in steps (a program, no move loop) makes a new list at each step of a
  cover, as the second drag row shows: it is the price of seeing the uncovering at all.
- The gain stays narrow: covers that overlap, or one that covers alone, over a bar or the dock, with something that
  repaints behind them. Windows snapped side by side only touch, and the bars' app-bar strip is outside the work area.

### 7.4 Single-window cull: visible frame and rounded corners

Found by the same audit, in code that was already in `main`. The single-window cull (`cull_occluded`, now
`fidelity::occluder_index`, which only finds the place) decided that one opaque window hides the whole region from
`GetWindowRect`, which includes the invisible resize border (about 7 px at 96 DPI, more scaled) and ignores the Windows
11 rounded corners. A non-maximised window whose border or corner overlapped the region could cull windows that were
visible there: a hole in the glass.

Now the list is still pre-filtered by `GetWindowRect` (a window whose rectangle does not cover the region cannot cover
it with a smaller frame), and `windows_set::hides_region` then decides with `fidelity::frame_covers`:

- the frame is `DWMWA_EXTENDED_FRAME_BOUNDS`; a failed query or a frame of width or height 0 or less covers nothing;
- a maximised window, or one whose frame covers its monitor (fullscreen), is square and covers its whole frame;
- any other window must also leave the region out of a corner square at each frame corner: 16 px at 96 DPI, scaled by
  the larger of the window's DPI and its monitor's (`corner_size`), at most half the frame's shorter side.

The border ring (7.3) is judged here too: a non-maximised window covers a region only inside its frame less
`border_size`; found by the pixel comparison of the union cull (a region on a frame's edge showed 240 differing bytes).
It culls less than before, never more. A maximised window's frame is the work area, which never covers the bar's app-bar strip, so the case that
culls is fullscreen (frame = monitor). The monitor is the region's, read once per rebuild, and a frame that does not
cover the region is rejected before any other OS call. Tests:
`fidelity::tests` (`a_maximised_window_covers_the_region`, `an_invisible_border_does_not_cover_the_region`,
`a_region_touching_a_rounded_corner_is_not_covered`, `a_frame_without_area_covers_nothing`,
`the_corner_square_scales_with_the_dpi`).

## 8. Fixed cost per presented frame, and one write per frame (2026-12-08, branch `gpu-frame-cost`, from c3ae748)

The live trace (dock magnifying, 280 presents a second) showed dbb-shell's 3D engine at 3.9 %, about 140 us of engine
time a present, with the timestamp queries putting the passes at about 12 us. Where the rest goes was measured in a real
window with the real dock scene.

**Harness.** `cargo test -p dbb-shell --bin dbb-shell frame_cost --no-run`, then
`powershell -File tools\gpu-frame\measure.ps1 -Exe <the exe it prints>`. The `#[ignore]` test
`frame_cost_of_the_magnifying_dock` (`glass_window/gpu/tests/frame_cost.rs`) opens a `WS_EX_NOACTIVATE` window on the
secondary monitor (`SW_SHOWNOACTIVATE`; no input, no cursor move), puts a `Render` in refraction on a flat backdrop and
presents 280 frames a second for 16 s: the dock's glass (590 px wide, bounds fixed), 9 icon quads and 5 indicators, all
moving every frame as the magnification follows a sweeping cursor, with the owner's look; untraced. The script samples
the process's own `\GPU Engine(pid_*)\Utilization Percentage` (3D engines summed) for 10 s after 3 s of settling, and
`nvidia-smi` for the clock. RTX 5080, GPU clock 2865 MHz (P0) in every run.

**What a present costs, by construction** (same window, same 280/s):

| Frame | us of engine time per present |
|---|---|
| bare present: one cleared swap chain buffer, one submit (`DBB_FRAME_FLOOR=1`) | 70 to 79 |
| a trivial submit with 1 pass, no present | 60 to 64 |
| the same with 4 passes, or 2 or 4 submits | 63 to 69 |
| the same with 18 `write_buffer` calls to 18 buffers (or 18 offsets of one buffer) | 77 to 91 |
| the same with one `write_buffer` of the 18 slots' bytes | 63 to 67 |
| the dock frame, before this change | 111 to 117 (five runs, mean 114) |
| the dock frame, after | 96 to 99 (five runs, mean 97) |

- **About 60 to 65 us is a fixed cost per wake of the engine**, not per submit, pass or present: 4 passes or 4 submits
  in the same burst cost 3 to 5 us more than one. Nothing in the frame's recording changes it; only fewer frames do
  (the animation scheduling, not this change). It is why 280 presents a second cost 1.7 to 2 % with next to nothing drawn.
- **The present itself adds about 6 to 10 us**, the passes about 12 us (the timestamps).
- **Every `write_buffer` call costs about 1 us of engine time** (a copy command and its barriers), however few bytes it
  writes and whether the destinations are 18 buffers or 18 offsets of one. A dock frame made 18 of them: the glass
  uniform, 3 blur-pass uniforms, 14 quad uniforms. A top bar frame makes one per changed quad.
- No surface reconfigure, texture or bind group is made while the magnify animation runs: the dock window is sized for
  the widest glass and the raised icons (`dock::geometry`: `window_w = bound_w + 2 * margin`, `head`), so it does not
  change on hover, `Render::resize` returns at once on an unchanged size, and
  `the_magnifying_dock_in_refraction_allocates_nothing_after_its_first_frame` pins the scene. Per frame there is one
  encoder, one submit, one `get_current_texture` and one present
  (`glass_window/gpu/mod.rs`, `present`); the luma read is its own submit at most 4 times a second (item 5 above, not
  done: 0.02 to 0.04 points, below the noise here).

**Change.** `dbb-glass` keeps the uniforms of every item of a device in one arena of 16 KB pages (`arena.rs`): a slot is
a whole number of 256-byte strides (a buffer binding offset must be aligned), the bind groups bind `(page, offset,
size)`, and the data is kept in a CPU copy. `Scene::prepare` collects every uniform write of the frame (glass, blur
passes, quads) in the copy and uploads the changed span of each page in one `write_buffer` when it is done; a write of
unchanged bytes marks nothing. Outside a `prepare` (a standalone `BlurChain`, `QuadBinding`, tests) a write is uploaded
at once, as before. The shaders, the uniform bytes and the draw order are the same, so the pixels are: the 52 glass-lab
PNG hashes equal `png.sha256` (`out` from this tree, three runs of check P), and every `dbb-glass` test passes (106 unit, 71 integration; arena tests added).
A dock frame is now one uniform upload instead of 18: **about 17 us less engine time per present, 15 %**, which is
what the trace should show as 3.9 % falling to about 3.3 % at 280 presents a second (the live figure also carries the
fixed cost of waking the engine, which only fewer frames reduce; since `motion.fps_ratio` the dock presents at most half
the refresh rate, about 140 a second here). A page has one dirty span from its lowest to its highest change, so after
items come and go one frame may upload up to the whole 16 KB page: still one call per page.
