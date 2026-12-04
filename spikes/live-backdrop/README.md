# live-backdrop

Test harness for the live-backdrop spike of [`docs/live-backdrop.md`](../../docs/live-backdrop.md): where the refraction
glass gets the pixels behind it, live, without `SetWindowDisplayAffinity`. This crate holds package **LB0** (the harness)
and package **LB1** (the host-backdrop mirror, `--source mirror-backdrop`): **LB1 is a negative result, read
["LB1 results"](#lb1-results-m1-host-backdrop-mirror) first**. The mirror sources of LB2 (DWM thumbnails) and LB3
(per-window capture) plug in through one trait and get measured by the tests below. Standalone crate (own `[workspace]`,
shared root `target/`).

```
cd E:\project\desktop-but-better
cargo build --manifest-path spikes/live-backdrop/Cargo.toml
target\debug\live-backdrop.exe --test drag --expect fail      # the snapshot must fail the latency test
```

Stop a running `live-backdrop.exe` before rebuilding (Windows locks the exe). The tests open windows on the real desktop
(a topmost stage window and the glass bar, a few seconds to 30 s each): do not run them while someone uses the machine.
Nothing here sets a display affinity; every window of ours is checked for it (A1).

## What it is

| piece | file | what |
|---|---|---|
| glass window | `src/glass.rs`, `src/hit_test.rs`, `shaders/debug.wgsl` | Borderless topmost `WS_EX_NOREDIRECTIONBITMAP` window, never activated, clicks outside the glass shape fall through. wgpu DX12 with `Dx12SwapchainKind::DxgiFromVisual` (DirectComposition, premultiplied alpha, `AutoVsync`, frame latency 1). Three looks: the real glass shader (`GlassRenderer`, Layer output), **pass-through** (backdrop texel 1:1, opaque, inside the shape) and solid **magenta**. GPU pass times from timestamp queries. |
| geometry | `src/layout.rs` | `glass` (the bar) ⊂ `window` (glass + draw margin, the swap chain size) ⊂ `region` (window + blur reach, what a source delivers). Bar presets, probes, stage rectangle. Pure, unit-tested. |
| source trait | `src/source.rs` | `BackdropSource`, `SourceContext`, `BackdropFrame`, `HideMode`, `Wake`, `create()`. |
| sources | `src/snapshot.rs`, `src/leaky.rs` | `snapshot`: one clean monitor grab at start (not live). `monitor`: a live monitor capture that contains our own glass (leaky control, must fail purity). |
| LB1 mirror | `src/mirror.rs`, `src/mirror_backdrop.rs`, `src/wgc.rs` | `mirror-backdrop`: the mirror window (styles, z-order under the glass, hide variants), its Windows.UI.Composition host-backdrop sprite, and the `CreateForWindow` capture session that turns it into frames (alpha settle gate, off-monitor edge repeat, dirty-region bookkeeping, diagnostics). |
| stage | `src/stage.rs` | A plain Win32 window on its own thread (sleeps in `GetMessageW`): vertical bars 8 px wide in a 16-colour palette, or a single colour that steps through the palette. Scripted per compositor frame (`DwmFlush`). Topmost, created before the glass. |
| frame watcher | `src/watch.rs` | WGC monitor session with `MinUpdateInterval` 1 ms, reads probe pixels of every compositor frame. A test tool: it runs during tests only. |
| tests | `src/selftest/` | `latency.rs` (drag, anim), `idle.rs`, `purity.rs`, `fidelity.rs`, LB1: `content.rs`, `clicks.rs`, `visibility.rs`; pure analysis in `analysis.rs`, BMP dump. |
| plumbing | `src/sys/` | Win32 helpers, the A1 affinity registry, process/thread CPU time, WGC capture sessions and GPU readers. |
| app | `src/app.rs`, `src/main.rs`, `src/cli.rs`, `src/shared.rs` | winit loop (`ControlFlow::Wait`), start-up order, CLI, state shared with the test driver thread. |

Start-up order (matters for a clean first grab): stage created and painted → glass window created hidden, A1 logged →
source `start` with the glass never yet on screen → wait up to 2 s for the first frame, upload it → show the glass → first
frame drawn → the test driver thread starts. The loop sleeps; a frame is drawn on a source wake-up, a mode change or an
expose. Nothing polls (the stage script and the cursor sweep of the idle test are test tools). The wait for the first
frame **pumps the thread's messages** (LB1 change): a Windows.UI.Composition `Compositor` makes no progress while its
thread is blocked, so a blocking wait starved the mirror of its first frames.

## Options

```
--source snapshot|monitor|mirror-backdrop|mirror-thumbs|per-window   (default snapshot; mirror-backdrop is LB1, the last two LB2/LB3)
--bar topbar|dock       --scale 1|2      --appearance F (0..1, default 0.5; 1 = widest blur margin)
--hide cloak|under|offscreen|alpha   (passed to the source; ignored by snapshot and monitor; alpha = layered window at 1/255)
--poke none|once|every  mirror-backdrop only: dirty the mirror window on purpose (default none, see LB1 results)
--passthrough           draw the backdrop 1:1 inside the glass instead of the glass shader
--test drag|anim|idle|purity|fidelity|content|clicks|visibility   run a self-test and exit
--expect pass|fail      with --test: the exit code is 0 when the result matches
--b-outside             control for drag/anim: probe B on the real screen next to A (lag must be 0)
--runs N (30)  --steps N (12, below 16)  --secs N (idle: 10 per phase, purity: 30)
--stage none|bars|anim  a stage behind the glass without a test       --run-secs N   --out DIR
```

Without `--test` it shows the glass until Ctrl+C (or `--run-secs`). Bars: `topbar` is full monitor width and 37 px tall
(×scale) flush with the top edge, `dock` is 790×79 (×scale) centred, 8 px (×scale) above the bottom edge; corner radius is
0.34 of the height. `drag`, `anim`, `fidelity`, `content`, `clicks` and `visibility` force pass-through, `purity` forces
magenta. `--out DIR` is relative to the current directory: run from the crate folder or give an absolute path.

Environment switches of the LB1 source (diagnostics, never needed for a normal run): `LB_BRUSH=solid` (an opaque orange
sprite instead of the host backdrop: control for "the capture sees this window's Composition content"),
`LB_BRUSH=orange-under-host`, `LB_VERIFY_DIRTY=1` (read and compare frames the OS reports as clean), `LB_ALLOW_UNSETTLED=1`
(publish frames while the host backdrop is still fading in; used for the idle test of the no-poke design).

CSV and BMP output goes to `out/` (not tracked): `latency-<test>-<source>[-control].csv` (one row per step: time, palette
index, lag in ms and frames or `never`), `purity-<source>.csv` (magenta pixels per source frame), `fidelity-<source>-{source,clean}.bmp`.

## The `BackdropSource` trait

```rust
pub trait BackdropSource {
    fn name(&self) -> &'static str;
    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), String>; // glass hidden; call ctx.wake when a frame is ready
    fn region(&self) -> Region;                                  // the rectangle delivered now
    fn set_region(&mut self, region: Region);                    // the glass moved or resized
    fn take(&mut self) -> Option<BackdropFrame>;                 // newest frame not yet taken; never blocks
    fn recycle(&mut self, bgra: Vec<u8>) {}                      // buffer give-back
    fn counters(&self) -> Arc<SourceCounters>;                   // os_frames, published: read by the idle test
    fn glass_raised(&mut self) {}                                // the glass was re-raised: stack under it again
    fn stop(&mut self) {}                                        // destroy windows and sessions; safe to call twice
}
pub struct SourceContext { monitor: MonitorInfo, glass_hwnd: isize, hide: HideMode, registry: Registry, wake: Wake }
pub struct BackdropFrame { region: Region, bgra: Vec<u8> /* region.w*h*4, BGRA, edge pixels repeat off-monitor */, captured_at: i64 /* qpc 100 ns, 0 = unknown */, seq: u64 }
```

`Region` is a virtual-desktop rectangle in physical pixels (`layout.rs`). A source is created, started, polled and stopped
on the UI (winit) thread, the thread of the glass window, so LB1 can make its dispatcher queue and `Compositor` there; it
may run its own threads and wake the UI thread with `ctx.wake.call()` (coalesced). Rules: no display affinity on any
window it creates, every window registered with `ctx.registry.register(name, hwnd)` (the A1 check logs all of them at
start, while running and at exit), event-driven delivery, frames never contain our own glass. Adding a source is one line
in `source::create`; the harness, the glass and the tests do not change.

Frames are CPU buffers in LB0 (the glass uploads them with `write_texture`); the GPU-shared path is LB4 and will extend
`BackdropFrame` (it is `#[non_exhaustive]`).

## The tests

**A1 affinity (every run).** `GetWindowDisplayAffinity` of every registered window is logged at start, while running and
at exit; any value but `WDA_NONE` fails the run (exit code 1).

**A3 latency: `--test drag`, `--test anim`.** The glass runs in pass-through, so a probe inside it (B) reads the source's
pixels unchanged; probe A is just outside the glass window, on the real screen, at the same x (below the bar for the top
bar, above it for the dock). The stage spans both. `drag`: bars 8 px wide, the stage moves 8 px per compositor frame, so
the colour at the probe column steps one palette entry per frame. `anim`: the stage is one colour that steps per frame.
The watcher records A and B in every compositor frame. A step is the moment A shows palette colour k; its lag is the time
until B shows k, in compositor frames (time / refresh period, rounded). A control first checks that A and B agree at rest.
30 runs of 12 steps with 150 ms between runs. **Pass:** every step reaches B, p95 ≤ 2 frames, max ≤ 3 frames (the reported
refresh rate sets the frame; ms are printed too). A source that is not live never shows k at B: the steps are unmatched
and B's staleness (frames since B last changed) grows with the length of the run. `--b-outside` moves B out of the glass:
the lag must read 0, which proves the measurement itself can report a pass.

**A4 idle: `--test idle`.** Real glass shader, no stage, no watcher, cursor parked away from the bar, three phases of
`--secs` seconds (10): (1) still, (2) cursor moving elsewhere then across the glass window (125 moves/s from the driver
thread, whose CPU is subtracted), (3) a stage animating per frame far from the glass (a stand-in for a video elsewhere; a
real video is run by hand while the test is running; the stage thread's CPU is subtracted). Reported per phase: process CPU
by `GetProcessTimes` (15.6 ms ticks, too coarse for a 5 ms budget) and by the cycle counter (TSC calibrated against QPC,
sub-millisecond), the CPU of every thread that did anything (named by description or by the module it started in),
event-loop wake-ups, glass frames, source frames (taken, OS-delivered, published). **Pass:** the app's own threads ≤ 5 ms
and 0 glass frames in the still phase. The budget as the doc words it (whole process ≤ 5 ms) is printed beside it.

**A6 purity: `--test purity`.** The glass is drawn solid magenta for `--secs` (30) while the stage animates. The UI thread
counts magenta pixels (R>240, G<16, B>240; the palette has none) in every frame the source delivers; the first frame, taken
before the glass was ever shown, is the baseline. **Pass:** no frame has more magenta than the baseline, and the watcher
saw the magenta glass on screen at probe B in ≥ 80 % of frames (otherwise the check proves nothing). A static source
delivers one frame and is pure by construction; `--source monitor` (the leaky control) must fail it.

**Fidelity: `--test fidelity`** (the LB1 content gate, built here for every source). Pass-through glass over a static stage;
the newest source frame is compared with a clean monitor grab of the same rectangle (glass cloaked, one `DwmFlush`, a new
WGC session whose first frame is composed after that): **PSNR ≥ 40 dB and largest channel difference ≤ 8** (threshold G).
Prints the number and bounding box of pixels over the limit; both images go to `out/` as BMP.

**Content: `--test content`** (LB1 gate 1). Pass-through glass over a static bar stage. The source frame and a clean
monitor grab are cut to the part of the region the stage covers: the source there must not be uniform (luma std > 2), the
screen must not be either (control), and the source pixel at probe B must be within 8 levels of the screen's. The
mirror source also prints the raw statistics of its first frames (alpha, luma mean and std) and dumps the first frame
as `out/mirror-first-frame.bmp` (colour) and `-alpha.bmp`.

**Clicks: `--test clicks`** (LB1 gate 3, input). `SendInput` left clicks at the probe column, from outside in: outside
every window of ours (control), in the mirror's reach ring (outside the glass window), in the glass window's margin
(outside the shape), inside the glass shape (reported only). Each must reach the stage window (its `WM_LBUTTONDOWN`
counter) and `WindowFromPoint` is logged. The stage ignores z-order changes, otherwise the first click would raise it
above the glass.

**Visibility: `--test visibility`** (LB1 gate 3, trail). Probe R sits in the mirror's reach ring (outside the glass
window), probe A two rows further out on the real screen; during a drag of the bar stage they must show the same palette
colour in every compositor frame. Run it with the mirror and with `--source snapshot` as the baseline.

**A5 GPU.** The glass logs GPU time per pass (timestamp queries). `scripts/gpu-usage.ps1 -Seconds 30` prints the average
3D-engine utilisation of `dwm.exe` and of the spike from the `GPU Engine` counters; run it per state with the spike running
and once with `-Process none` for the baseline.

**A2 NVIDIA (owner, by hand).** Procedure in `docs/live-backdrop.md`; the exact steps for LB1 are in
["A2 NVIDIA check: steps for the owner"](#a2-nvidia-check-steps-for-the-owner). Not run by this package.

## LB0 results

Machine: RTX 5080, one 2560×1440 monitor at **280 Hz** (1 frame = 3.57 ms: "≤ 2 frames" is 7.1 ms), Windows 11 build 26300,
debug build, top bar at scale 1 (glass 2560×37, window 2570×47, region 2580×57, reach 5 px at appearance 0.5).

- Build, `cargo test` (31 tests) and `cargo clippy --all-targets`: clean.
- **A1:** `WDA_NONE` for the stage and the glass at start, while running and at exit in every run below.
- **`--source snapshot --test drag --expect fail`:** FAIL as required. 0 of 360 steps reach B, B unchanged for 179 frames at
  the end of run 1, 234 at run 2, 289 at run 3 and **1783 frames (6.4 s) at run 30**: the lag grows without bound.
  `--test anim`: 0 of 343 steps, stale 181 → 1777 frames. Control `--b-outside`: drag 360/360 steps, anim 334/334, **p50 = p95 =
  max = 0 frames** (the test reports a pass when the lag is 0).
- **A6 purity:** snapshot passes (magenta at B in 8345 of 8345 watcher frames over 30 s, one source frame, baseline 0 px).
  The leaky control `--source monitor --secs 6 --expect fail` fails as it must: 1583 of 1584 frames over the baseline, worst
  frame 117 716 extra magenta pixels.
- **A4 idle, snapshot source** (10 s per phase, cursor parked): still: app threads **0.01 ms**, 0 event-loop wake-ups, 0 glass
  frames, 0 source frames; whole process **10.8 ms** by cycles (0.0 to 15.6 ms by ticks), all of it in three threads that
  started in `nvwgf2umx.dll` (the NVIDIA user-mode driver: 4.5 + 4.2 + 2.1 ms), none of them ours. So the budget as written
  (whole process ≤ 5 ms) is **not met** on this driver by anything that holds a D3D12 device; glass-preview's "0.0 ms" came
  from the 15.6 ms tick clock (it reported 0, 15.6 and 31.2 ms in different windows). The verdict of the test uses the app's
  threads. Cursor moving elsewhere: app threads 0.00 ms, 0 wake-ups. Stage animating elsewhere: app threads 0.18 ms (the
  stage thread itself used 190 ms and is subtracted). **Cursor moving across the glass window: 141 ms of the event-loop
  thread in 6.1 s (2.3 % of a core, 762 wake-ups, debug build; 0 glass frames)**: the window handles a hit-test message per
  mouse move while the cursor is over it. One earlier run with the owner's own cursor over the bar showed 553 ms in 10 s.
  Capture frames: none (the snapshot session is closed after its grab). Worth watching in LB1: capture frames while idle.
- **GPU:** `gpu-usage.ps1` over 8 s with the snapshot glass idle: `dwm.exe` 8.36 %, spike 0.00 %; baseline `dwm.exe` 8.42 %
  (the desktop itself is busy). Pass times: blur H 8.2 µs, blur V 2.4 µs, glass 2.9 µs (shader), pass-through 8.1 µs.
- **Fidelity, snapshot:** PSNR 50.2 dB but largest difference 109 on 104 pixels at screen x 429..2258, y 19..28: a busy
  spinner in the title bar of an application under the bar, not our capture. On a desktop with animation at the top the
  ≤ 8 level gate cannot be met by any source; run it with `--bar dock` or on a quiet area and read the printed box.
- **Layout presets** (unit-tested): top bar ×2 is 2560×74, dock ×2 is 1580×158; the glass renderer puts the draw rect exactly
  `reach` px inside the region (`draw_rect(centre of region)`), so the source region maps 1:1 onto the backdrop texture.

## LB1 results (M1, host-backdrop mirror)

**Verdict: M1 fails, and not by a margin.** A window of ours painted with `CreateHostBackdropBrush()` can be captured
with `CreateForWindow` (no refusal, no affinity, no border), and DWM does draw its host backdrop into the capture.
But what arrives is **not a raw copy of the desktop behind the window**: it is a Gaussian blur of σ ≈ 30 px that fades in
over 0.4 to 1.9 s, is not delivered when the backdrop changes, refreshes about 31 times per second when it is forced, and
is black when the window is cloaked. Fidelity is 19 dB where the gate wants 40.

Machine: as LB0 (RTX 5080, driver 621.40, 2560×1440 at 280 Hz, Windows 11 26H2 build 26300.9974, debug build, High
performance power plan, desktop PC), **Transparency effects ON** (`EnableTransparency = 1`; not changed, so the
"effects off" behaviour was not tested), top bar at scale 1 for the gates (region 2580×57), scale 2 for the GPU runs.
The dock was not run. Evidence is in `out/` (gitignored): `lb1-alpha-hide-source-crop.png` (the captured mirror) and
`lb1-alpha-hide-clean-crop.png` (the screen) side by side, `lb1-blur-fit.txt`, the BMPs and CSVs named below.

### Gate 1, content, per hide variant

| `--hide` | no poke (the design as written) | `--poke every` |
|---|---|---|
| `cloak` | one frame, **opaque black** (alpha 255, luma 0, std 0.00) at 58 ms: DWM draws no host backdrop for a cloaked window. FAIL | 194 frames, all opaque black (std 0.00). FAIL |
| `under` | 1 to 2 frames, alpha min 147 to 152, mean 217 to 220 (still fading in), never settles: no usable frame in 2 s | picture after **0.5 to 1.9 s** (alpha climbs 152 → 213 → 236 → 247 → 252 → 254 → 255), blurred. Content gate: std 14.6 over the stage (screen 13.2 because the mirror blurs it), probe B differs by 19 levels. FAIL (fidelity) |
| `offscreen` | alpha 0, black | 229 frames, alpha 0 throughout: DWM draws no backdrop where there is no desktop. FAIL |
| `alpha` (layered, 1/255) | alpha 0, black | picture after 0.4 to 0.7 s, blurred, **and the window is invisible on screen** (the clean grab shows the sharp stage, std 41.5). FAIL (fidelity) |

Control `LB_BRUSH=solid` (a plain orange sprite in the same window): captured as exact `[255, 128, 0]`, alpha 255, in all
four hide variants including cloaked and off-screen. So the capture does see the window's Composition content; only the
host backdrop is special. Frame 1 of every session is empty (alpha 0, black); the first real frame comes one DWM frame
later.

### Gate 2, fidelity: the host backdrop is a σ ≈ 30 px blur, not a raw copy

`--test fidelity`, glass pass-through, static bar stage: **`alpha` variant 19.1 dB PSNR, largest difference 252** (the
honest reference: the mirror is invisible on screen, so the clean grab is the sharp stage); `under` 30.4 to 31.6 dB,
largest difference 28 to 57 (the clean grab contains the visible, blurring mirror, so it is blurred too). Gate: ≥ 40 dB,
≤ 8. A 1D horizontal fit (`scripts/fit-blur.py`) of a Gaussian blur of the clean stage to the captured row reproduces it
at **σ = 30: 51.2 dB, MSE 0.49 with no gain or offset**; σ = 24 gives 25.3 dB and σ = 40 gives 23.6 dB. So DWM hands the
mirror the backdrop already blurred (acrylic-style, no tint, mean luma within 4 %). The 8 px bars of the drag
stage come out as a smooth hue gradient. The shader's lens and fine blur have nothing sharp to work with; the effect
cannot be asked off ("no effects" is what was asked for and what produced it). Not run: the video-window variant (a
blurred source fails before it matters).

### Gate 3, visibility and input (`--hide under`)

- **Trail (`--test visibility`)**: ring probe R vs real-screen probe A during a drag: **849 of 849 watcher frames differ**
  with the mirror, 0 of 829 with `--source snapshot` (baseline). The uncloaked mirror visibly smears the screen where it
  is not covered by the glass. FAIL. (`--hide alpha` is the exception: invisible, see above.)
- **Input (`--test clicks`)**: a click in the mirror's reach ring reaches the stage **only because the mirror is
  `WS_EX_LAYERED | WS_EX_TRANSPARENT`**; answering `WM_NCHITTEST` with `HTTRANSPARENT` from its window proc did not pass
  clicks to the stage (the stage runs on its own thread; consistent with the documented rule that `HTTRANSPARENT` only
  reaches windows of the same thread, and every window of another process is in the stage's position). Outside every
  window of ours the click arrives.
  **Finding about the LB0 glass, not about the mirror: a click in the glass window's margin outside the shape does not
  reach the stage, also with `--source snapshot`**, because `hit_test.rs` uses `HTTRANSPARENT`. The product needs a
  different approach (a click-through shadow window below an interactive bar window, or `WS_EX_TRANSPARENT` on a window
  that holds only the margin). The check passes for the mirror ring and fails for the glass margin.

### Frame cadence, latency (A3)

- **No frame follows the backdrop.** With the stage animating one colour per DWM frame behind the mirror for 4 to 8 s,
  the session still delivered exactly **2 OS frames** (start-up). Backdrop changes do not mark the mirror window dirty,
  so a pure event-driven mirror gets one picture and then nothing. `DirtyRegionMode = ReportOnly` is accepted and
  reports 1 rect on the frames logged; with `LB_VERIFY_DIRTY` it never missed a change but flagged 1136 identical frames
  as dirty, so it saves nothing here.
- **`--poke every`** (a Composition animation on a 1×1 sprite in the last pixel, off the monitor for a top bar) makes DWM
  produce capture frames at about 215 per second on the 280 Hz display: 868 frames in 4 s, 9029 in the 41 s idle test.
  `--poke once` gives one more frame, not live.
- **The backdrop itself refreshes at about 31 Hz**: with the stage changing every frame at 280 Hz, 1377 OS frames
  contained only **173 distinct pictures** in 6 s (`LB_VERIFY_DIRTY`, 1136 identical frames).
- **`--test anim`** (stripe survives the blur; poke every): of 359 steps **9 reach B**; lag p50 14.3 ms (4 frames), p95 and
  max 17.9 ms (5 frames) for `under`; 9 of 360, p50 21.4 ms (6), p95 and max 25.0 ms (7 frames) for `alpha`; gate is p95
  ≤ 2 frames, max ≤ 3 and every step reaching B. FAIL. B changes only 39 to 43 times in 6.5 s (`out/latency-anim-mirror-backdrop.csv`).
  **`--test drag`**: not measurable, the control fails ("A and B agree at rest": B reads a blurred colour that is no
  palette entry).

### Common checks

- **A1:** `WDA_NONE` for the stage, the glass and the mirror at start, running and exit in every run above.
- **A6 purity** (`under`, poke every, 30 s): PASS, 0 of 6932 frames over the baseline, the magenta glass seen at B in
  8650 of 8650 watcher frames. By construction the glass is above the mirror and not in its capture; the test is weak
  here because the content is blurred (a leak would be a dim wash, not a strict magenta pixel).
- **A4 idle**, 10 s phases: **no poke**: app threads 0.00 ms, 0 glass frames, **0 OS frames** in every phase (1 frame at
  start); whole process 10.9 ms, all in `nvwgf2umx.dll` threads as in LB0; mouse over the glass window 162 ms (the LB0
  hit-test cost). **Poke every**: FAIL by design: 2132 glass frames and 2132 source frames in 10 s, app threads **3427 ms**
  per 10 s (the GraphicsCapture pool thread 2068 ms, the UI thread 1378 ms; debug build, CPU readback of 0.15 Mpx per
  frame), the same with the mouse moving and with animation elsewhere (nothing is idle while a poke runs).
- **A5 GPU** (`gpu-usage.ps1`, 30 s, top bar ×2, 3D engine; the desktop is busy, so `dwm.exe` drifts between runs, 19.2 %
  and 14.4 to 14.7 % at baseline): no poke 20.35 % for `dwm.exe`, spike 0.00 %; poke every 19.55 % and spike **4.21 %**;
  stage animating behind the bar: 14.27 % without the mirror, 15.32 % with poke every and spike **4.37 %**. DWM's own cost
  is within noise; the spike's 4.2 % is the glass drawn 215 times per second plus the capture. Not run: 1080p60 video and a
  dragged window (no video available to script; the animating stage stands in for both).
- **Transparency effects off, battery saver:** not run (setting left ON; desktop PC). By the observed behaviour (a host
  backdrop that never settles reads as alpha < 250, or as opaque black when cloaked) the settle gate and the content gate
  would catch the fallback, but that is not measured.
- **First frame within 2 s** (poke every): settle times 0.4 to 1.9 s over the runs above (typically 0.5 to 0.75 s); with
  the stage animating at scale 2 one run took 1.9 s and another ran past the limit and aborted ("no frame within 2 s").
  Without a poke it is never met. A product would show option B for the first seconds.
- **Build:** `cargo test` 35 tests and `cargo clippy --all-targets` clean (new tests: `frame_stats`, `fill_off_monitor`,
  probe mismatch counting, `valid_rect`, `--poke` and `--hide alpha` parsing).

### Recommendation for LB2 (thumbnail mirror)

1. **Drop M1.** The host backdrop gives a blur, not the pixels the refraction needs, and no variant fixes it: cloaked and
   off-screen windows get no backdrop at all, the visible variants smear the screen (except the 1/255 layered one), and
   the frames neither follow nor settle without a per-frame poke. Do not spend LB4 (GPU path) on it. If an **already
   blurred, 31 Hz, fading** backdrop were ever acceptable for the pure blur mode (no lens), `--hide alpha --poke every`
   is the variant to look at, but it is a continuous 215 frames per second source and contradicts the idle rule.
2. **Run LB2 next, and measure the cadence first.** The same cadence trap can hit thumbnails: a window capture of the
   mirror only delivers frames when the mirror's own composition changes, and whether a changing DWM thumbnail counts is
   unknown. Gate 0 for LB2: with a stage animating behind the region and no poke, does the capture of the mirror deliver
   frames at the DWM rate? If not, the `--poke` trick of this crate (`mirror_backdrop.rs`) is the fallback and the idle
   rule needs the owner's decision.
3. Keep `--hide alpha` (layered at 1/255, `SetLayeredWindowAttributes`) in the LB2 hide matrix: it is the only variant
   where DWM kept rendering a window into the capture while the screen showed nothing of it. Cloaked windows draw
   Composition content (the solid control) but no backdrop, so thumbnails in a cloaked mirror must be tested separately.
4. Fix the glass click-through before any bar ships (see gate 3): `HTTRANSPARENT` does not reach windows of other threads.

## A2 NVIDIA check: steps for the owner

Not run, not claimed. LB1 failed its gates, so this is only worth doing if you want to know whether a window capture of a
non-affinity mirror disturbs Instant Replay. Positive control first, otherwise the test proves nothing.

1. NVIDIA app: Instant Replay **on**, Desktop capture **on**, notifications **on**. Note the driver version (the
   development machine runs 621.40).
2. Build and stop any running spike:
   `cd E:\project\desktop-but-better` then `cargo build --manifest-path spikes/live-backdrop/Cargo.toml` and
   `cargo build --manifest-path spikes/glass-preview/Cargo.toml`.
3. **Positive control:** run `target\debug\glass-preview.exe --live`. The "A protected app is preventing desktop capture"
   toast must appear and Instant Replay must turn off. Close it, turn Instant Replay on again (Alt+Z).
4. **The mirror, 2.5 minutes, with a window being dragged behind the bar and a non-DRM video playing behind it:**
   `target\debug\live-backdrop.exe --source mirror-backdrop --hide alpha --poke every --stage anim --bar topbar --scale 2 --run-secs 150`
   (`--hide under` is the visible variant; `--hide cloak` shows black). The bar appears at the top edge of the main
   monitor with the animated stage under it; it closes itself after 150 s.
5. **Pass:** no toast during the run, Instant Replay still on afterwards (Alt+Z shows it active), and a replay saved with
   Alt+Shift+F10 shows the bar and the desktop. Report the result and the driver version. The program prints
   `A1 ok: every window of ours is WDA_NONE` at exit; if it prints anything else, stop and report that instead.

## Known limits

- Frames are CPU readbacks and uploads (LB4 is the GPU path). The glass presents `AutoVsync` with frame latency 1 like
  glass-preview; that is part of every measured lag.
- Only the primary monitor, one glass, no moving or resizing (so `set_region` and the monitor-change paths are not
  exercised; the mirror's `set_region` only resizes the window and the sprite and is untested).
- `--hide` and `--poke` are parsed and passed to the source; snapshot and monitor ignore them.
- The stage covers part of the user's desktop for the length of a test (topmost, 480 px wide, up to the probes).
- `DwmFlush` paces the stage scripts: if DWM stopped composing, a script would wait for the next composition.
- Debug-build numbers only. The LB1 gates ran at scale 1 on the top bar; the GPU runs at scale 2; the dock, a second
  monitor, other DPI settings and HDR were not run.
- While `glass-shader` was being edited by another agent (it did not compile for about 20 minutes), the LB1 runs used a
  copy of its working tree without the unfinished `layers` module; the crate was then built, tested and clipped against
  the real `../glass-shader`, and the last gate runs (content, fidelity) were repeated with it with the same numbers.

## Versions

wgpu 30.0.2 (same feature set as glass-preview through glass-shader), winit 0.30.13, `windows` 0.62. Uses glass-shader
read-only: `GlassPipeline` / `BlurPipeline` / `GlassRenderer::with_pipelines` (Layer output), `Gpu::from_parts` /
`backdrop_texture`, `gpu::{fullscreen_pipeline, pass_bind_group_layout, clamp_linear_sampler, timestamp_writes}`,
`GlassParams`. No change to glass-shader or glass-preview was needed. LB1 adds `windows-numerics` 0.3 (the `Vector2` of
the Composition API; the version `windows` itself uses) and the `windows` features `UI_Composition`,
`UI_Composition_Desktop`, `System`, `Foundation_Numerics`, `Win32_System_WinRT_Composition`, `Win32_System_Power`,
`Win32_System_Registry` and `Win32_UI_Input_KeyboardAndMouse`.
