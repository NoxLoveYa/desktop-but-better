# live-backdrop

Test harness for the live-backdrop work of [`docs/live-backdrop.md`](../../docs/live-backdrop.md): where the refraction
glass gets the pixels behind it, live, without `SetWindowDisplayAffinity`. **The code under test is not in this crate any
more**: since WP-L3 the thumbnail mirror (`--source mirror-thumbs`), its WinEvent tracker, the window animator, the GPU
path, the 60 fps cap and the fullscreen detection are `dbb_win::backdrop` (`crates/dbb-win`), and the glass is `dbb-glass`.
This crate is the harness that runs them on the real desktop and measures them: the glass window and its input window, a
stage window, the frame watcher, the self-tests and the tools that measured DWM's window animations. The results below
are the measurements of packages **LB0**, **LB1** (the host-backdrop mirror, a **negative result**: ["LB1
results"](#lb1-results-m1-host-backdrop-mirror); its code was removed in WP-L3 and is in the git history, commit 812bd38),
**LB2** (the thumbnail mirror, a **working live source with two known costs**: **read ["LB2
results"](#lb2-results-m2-thumbnail-mirror) first**), **LB4** (the GPU-only path, the 60 fps cap and the fullscreen switch to
option B: ["LB4 results"](#lb4-results-the-gpu-path-the-60-fps-cap-the-fullscreen-switch)), **LB2b-1** (window shadows through
grown thumbnails, and the fidelity rule: ["LB2b-1
results"](#lb2b-1-results-shadows-through-grown-thumbnails-and-the-fidelity-rule)), **LB2b-2** (DWM's window animations
measured at the compositor rate, and the Mica / acrylic gap: ["LB2b-2
results"](#lb2b-2-results-dwms-window-animations-measured-the-mica--acrylic-gap)), **LB2b-3** (the animator: open, hide,
close) and **LB2b-4** (minimise, restore, maximise, restore-down: gate not met). The numbers were measured on the spike's
own copies of the code; **WP-L3 moved that code into the library**, and the gates that fit the secondary monitor were run again
against the library code: ["Re-running the gates after WP-L3"](#re-running-the-gates-after-wp-l3) lists them and the ones still open. A member of the root workspace (shared `target/`).

```
cd E:\project\desktop-but-better
cargo build -p live-backdrop
target\debug\live-backdrop.exe --test drag --expect fail      # the snapshot must fail the latency test
target\debug\live-backdrop.exe --source mirror-thumbs --hide cloak --test cadence   # LB2 gate 0
target\debug\live-backdrop.exe --source mirror-thumbs --hide cloak --test drag      # LB4: GPU path, end-to-end latency
```

Stop a running `live-backdrop.exe` before rebuilding (Windows locks the exe). The tests open windows on the real desktop
(a topmost stage window and the glass bar, a few seconds to 30 s each): do not run them while someone uses the machine
(`--monitor secondary` keeps them off the primary one). Nothing here sets a display affinity; every window of ours is
checked for it (A1).

## Files

```text
src/
  main.rs, cli/            entry point; the command line (mod.rs: options, usage.rs: --help, tests.rs)
  harness/                 the glass and what drives it
    app/                   the winit application: start-up order (mod.rs), drawing, option B (draw.rs)
    glass/                 the glass window on dbb_win::surface (mod.rs), the pass-through and magenta looks (debug.rs)
    input_window.rs        the invisible input window shaped like the glass (dbb_win::hit_test::HitTest)
    layout.rs              glass, window and region rectangles, bar presets, probes, stage rectangle
    shared.rs              state shared with the test driver thread, UserEvent, ErrText
    registry.rs            the A1 affinity registry
    cpu.rs                 process and thread CPU time, the TSC calibration
    os.rs                  Win32 helpers the library does not have: force_foreground, click_at, message pumping
  sources/                 the sources the harness can run
    mod.rs                 SourceKind, create(); snapshot.rs (LB0, not live), leaky.rs (LB0, sees our glass)
    mirror.rs              the library's ThumbnailMirror with the handles the tests read; CLI -> MirrorOptions
    tap.rs                 the FrameTap of the tests: probe log and frame ring
  stage/                   the stage window: mod.rs (types, Stage), window.rs, popup.rs, script.rs, helpers.rs
  measure/                 the tools that measured DWM's animations (LB2b-2)
    anim_actor.rs          test windows of seven kinds on their own threads and the Win32 calls on them
    anim_trace.rs          raw screen lines of a frame -> a window's edges and opacity (pure)
    anim_fit.rs            Nelder-Mead fit of a start, an end, a delay, a duration and one cubic Bezier (pure)
    anim_hook.rs           a raw WinEvent recorder for the call-to-hook delay
    lines.rs               PixelProbe and LineProbe: single pixels and the rows and columns of a probe plan
  selftest/                the --test ... runs
    mod.rs                 TestEnv, Report, the driver thread
    support/               analysis.rs (pure), dump.rs (BMP), watch.rs (frame watcher), window_detail.rs
    latency/               lag.rs (drag, anim: A3), cadence.rs, order.rs, popups.rs
    fidelity/              frames.rs (fidelity), content.rs, purity.rs, visibility.rs, desktop.rs, mica.rs
    shadow/                gate.rs (the shadow gate), reach.rs (the margin measurement)
    anim/                  measure/ + report/ (anim-measure: DWM's curves), window/ + compare/ (the animator's acceptance)
    gates/                 idle.rs (A4), cap.rs, clicks.rs, fullscreen.rs
shaders/debug.wgsl         the pass-through and magenta looks
scripts/                   crop-bmp.ps1, fit-blur.py, gpu-usage.ps1
```

What the harness uses from the libraries: `dbb_win::backdrop` (`ThumbnailMirror`, `BackdropSource`, `MirrorOptions`, `FrameTap`,
`FrameCap`, `FullscreenWatcher`, the capture session and its readers, `anim`, `thumbs`, `tracker`, `windows_set`),
`dbb_win::surface::LayerDevice` (the DirectComposition surface, `Mailbox` present), `dbb_win::hit_test::HitTest`,
`dbb_win::{clock, dpi, input, monitor, window}` and `dbb_glass` (`GlassRenderer`, `PassTimer`, `Shape`). Deleted from the
spike in WP-L3 (now the library's): `sys/capture.rs`, `share.rs`, `wgc.rs`, `mirror.rs`, `mirror_thumbs.rs`, `thumb_tracker.rs`,
`windows_set.rs`, `shadow_margin.rs`, `pacing.rs`, `fullscreen.rs`, `hit_test.rs`, `anim.rs`, `anim_curves.rs`, `anim_clock.rs`,
`anim_settings.rs`, and the LB1 mirror (`mirror_backdrop.rs`, `--source mirror-backdrop`, `--poke`, `--hide alpha`).
Start-up order (matters for a clean first grab): stage created and painted → glass window and its input window created hidden, A1 logged →
source `start` with the glass never yet on screen → wait up to 2 s for the first frame, upload it → show the glass → first
frame drawn → the test driver thread starts. The loop sleeps; a frame is drawn on a source wake-up, a mode change or an
expose. Nothing polls (the stage script and the cursor sweep of the idle test are test tools). The wait for the first
frame **pumps the thread's messages** (LB1 change): a Windows.UI.Composition `Compositor` makes no progress while its
thread is blocked, so a blocking wait starved the mirror of its first frames.

## Options

```
--source snapshot|monitor|mirror-thumbs|per-window   (default snapshot; mirror-thumbs is the library's mirror, per-window LB3 and not built)
--monitor primary|secondary   which monitor the glass, stage and test windows are on (default primary; secondary refuses to start without a second monitor)
--list-monitors         print the primary and secondary monitor and exit (no window)
--bar topbar|dock       --scale 1|2      --appearance F (0..1, default 0.5; 1 = widest blur margin)
--hide cloak|under|offscreen   (passed to the source; ignored by snapshot and monitor)
--present mailbox|auto  the glass's present mode: Mailbox when the surface offers it (default, LB4), else vsynced (the LB2 and glass-preview default)
--passthrough           draw the backdrop 1:1 inside the glass instead of the glass shader
--gpu-path on|off       LB4: frames stay on the GPU (default on; only mirror-thumbs has the path; off = the LB2 CPU readback, for A/B)
--fps-cap N             LB4: at most N presents per second, newest frame always (default 60; 0 = off; the tests drag, anim, order and popups default to 0; `--test anim --anim-events ...` runs with 60)
--fullscreen-switch on|off   LB4: a fullscreen app on the bar's monitor stops the capture (option B) (default on without --test and for --test fullscreen, off for the other tests)
--test drag|anim|idle|purity|fidelity|content|clicks|visibility|cadence|order|popups|desktop|shadow|cap|fullscreen|anim-measure|mica   run a self-test and exit
--expect pass|fail      with --test: the exit code is 0 when the result matches
--b-outside             control for drag/anim: probe B on the real screen next to A (lag must be 0)
--runs N (30)  --steps N (12, below 16)  --secs N (idle: 10 per phase, purity: 30, cadence: 5)
--stage none|bars|anim|drag  a stage behind the glass without a test       --run-secs N   --out DIR
--anim-kinds K,K  --anim-events E,E  --anim-runs N (10)  --anim-other-runs N (3)  --anim-at X,Y  --anim-size W,H   LB2b-2, with --test anim-measure (see "LB2b-2 results")
--test anim --anim-events open,hide,close  --anim-cycles N (20)  --anim-backdrop white|bars   LB2b-3 acceptance, needs --source mirror-thumbs (see "LB2b-3 results")
```

The switches of the library's mirror (`MirrorOptions`; WP-L3 turned the old `LB_*` environment variables into these options,
the library reads no environment variable):

```
--anim on|off           play DWM's window animations (default on); off is the negative control of the animation acceptance (it was LB_ANIM=0)
--anim-play K,K|all|none   which animations play: open, hide, close, minimize, restore, maximize, restore-down. Default all (the four LB2b-4 kinds miss their numeric gate but were approved by eye, 2026-12-04).
                        The last four (LB2b-4) did not meet their gate and are off until the owner decides; `--test anim --anim-events ...`
                        turns on the kinds of the events it measures.
--shadows on|off        grow every thumbnail by its DWM shadow (default on); off is the LB2 layout, the negative control of --test shadow (it was LB_SHADOW=0)
--occlude on|off        drop the windows under an opaque window that covers the glass (default on; it was LB_OCCLUDE=0)
--thumb-only ours,Class only windows of this process (`ours`) and of the listed classes (idle measurements on a desktop where a game renders
                        continuously under the region; it was LB_THUMB_ONLY)
--thumb-skip Class,Class   leave classes out of the backdrop (it was LB_THUMB_SKIP)
```

Without `--test` it shows the glass until Ctrl+C (or `--run-secs`). Bars: `topbar` is full monitor width and 37 px tall
(×scale) flush with the top edge, `dock` is 790×79 (×scale) centred, 8 px (×scale) above the bottom edge; corner radius is
0.34 of the height. `drag`, `anim`, `fidelity`, `content`, `clicks` and `visibility` force pass-through, `purity` forces
magenta. `--out DIR` is relative to the current directory: run from the crate folder or give an absolute path.

Environment switches that stay in the harness (diagnostics of the spike, never needed for a normal run): `LB_STAGE_ALPHA=N`
(the stage as a layered window at alpha N, to see the mirror compose a partly transparent window: with N = 128 the fidelity
test must still pass, and fails with 20.7 dB when the thumbnail opacity is left at 255), `LB_LOG_EVENTS=1` (the animation
test prints the raw WinEvents of its test window), `LB_MIN_ANCHOR=x,y` (the taskbar button of the minimise measurement).
Removed with the code they switched (the library has no such switches): `LB_BRUSH`, `LB_VERIFY_DIRTY`, `LB_ALLOW_UNSETTLED`
(the LB1 mirror), `LB_MIN_UPDATE_US`, `LB_MIRROR_REDIRECT`, `LB_LOG_THUMBS`, `LB_VERIFY_GPU` (diagnostics of the capture
handler: the frame tap of the tests replaces the read-back of the slots), `LB_PRESENT` (now `--present`). The older results
below name those variables where they were used.

CSV and BMP output goes to `out/` (not tracked): `latency-<test>-<source>[-control].csv` (one row per step: time, palette
index, lag in ms and frames or `never`), `purity-<source>.csv` (magenta pixels per source frame), `fidelity-<source>-{source,clean}.bmp`.

## The `BackdropSource` trait

The trait, `SourceContext`, `BackdropFrame` and the frame types are in `dbb_win::backdrop` (`source.rs`, `frame.rs`); the harness
only implements it for the two LB0 controls. The shape, as of WP-L3:

```rust
pub trait BackdropSource {
    fn name(&self) -> &'static str;
    fn start(&mut self, ctx: &SourceContext, region: Region) -> Result<(), BackdropError>; // glass hidden; call ctx.wake when a frame is ready
    fn region(&self) -> Region;                                  // the rectangle delivered now
    fn set_region(&mut self, region: Region) -> Result<(), BackdropError>; // the glass moved or resized
    fn take(&mut self) -> Option<BackdropFrame>;                 // newest frame not yet taken; never blocks
    fn recycle(&mut self, bgra: Vec<u8>) {}                      // buffer give-back
    fn counters(&self) -> Arc<SourceCounters>;                   // os_frames, published, skipped, clean: read by the idle test
    fn glass_raised(&mut self) {}                                // the glass was re-raised: stack under it again
    fn suspend(&mut self) {}                                     // LB4, option B: stop capturing, drop per-window resources
    fn resume(&mut self) -> Result<(), BackdropError> { Ok(()) } // LB4: capture again; the next frame is live
    fn stop(&mut self) {}                                        // destroy windows and sessions; safe to call twice
}
pub struct SourceContext { monitor, glass_hwnd, own_windows, hide: HideMode, wake: Wake, gpu: Option<GpuHandles>, options: MirrorOptions, tap: Option<Arc<dyn FrameTap>> }
pub struct BackdropFrame { region: Region, data: FrameData, captured_at: i64 /* qpc 100 ns, 0 = unknown */, seq: u64 }
pub enum FrameData {
    Cpu(Vec<u8>),   // region.w*h*4, BGRA, edge pixels repeat off-monitor
    Gpu(GpuFrame),  // LB4: a slot of the shared ring; `Glass::upload` = one region-sized GPU copy into the backdrop texture
}
```

`Region` is a virtual-desktop rectangle in physical pixels. A source is created, started, polled and stopped on the UI (winit)
thread, the thread of the glass window; it may run its own threads and wake the UI thread with `ctx.wake.call()` (coalesced).
Rules: no display affinity on any window it creates (the harness registers the mirror window with the A1 registry after
`start`), event-driven delivery, frames never contain our own glass. Adding a source is one line in `sources::create`; the
harness, the glass and the tests do not change.

The tests need two things the product does not: the colour at a few points of **every** frame the compositor made, and the last
few whole frames. They get them from a `FrameTap` (`sources/tap.rs`: `ProbeLog`, `FrameRing`) that the source calls with the
pixels of every OS frame while a test has it on; on the GPU path the source reads the published slot back for it. The library
without a tap pays nothing.

Frames are CPU buffers on the CPU path (the glass uploads them with `write_texture`). The GPU variant for `mirror-thumbs` is
`FrameData::Gpu`, a slot of the shared ring, which the glass copies into its backdrop texture on its own queue. A GPU frame has
no CPU pixels: the tests that need pixels (purity, the frame ring of fidelity) read the glass's backdrop texture or the shared
slot back, which is also what proves the path.

### Re-running the gates after WP-L3

WP-L3 changed no behaviour on purpose, but no desktop run was made (the owner was using the machine), so the numbers above
stand for the spike's old copies. On the secondary monitor, when the owner is away, run: `--source mirror-thumbs --test
fidelity`, `--test cadence`, `--test drag` (A3, GPU path), `--test idle` (A4) with `--thumb-only ours`, `--test cap`, `--test
fullscreen`, `--test shadow` (and its negative control `--shadows off --expect fail`), `--test anim-window` for open, hide and
close (and `--anim off --expect fail`), `--test order`, `--test popups`, `--test desktop`, `--test mica`, `--test clicks`
and the A1 line of any of them. The LB2b-4 kinds are off by default now: their gate re-run needs `--anim-events
minimize,restore,maximize,restore-down` (which turns them on).

**Run on 2026-12-04** (commit 83eef09, debug build, idle priority, the owner gaming on the primary monitor). Every run used
`--monitor secondary --bar dock` (2560×1440 at (-2560, 0), 240 Hz; the top bar's region reaches 5 px onto the primary monitor, so it was not
used), `--source mirror-thumbs`; A1 `WDA_NONE` at start, running and exit in every run; the keyboard focus was the same before and
after the windows appeared in every run; nothing sent input. "Spike" is the number recorded on the spike's own code (README sections named).

| gate | spike | library (WP-L3) | |
|---|---|---|---|
| `cadence` (LB2 gate 0) | 99 % of compositor frames (266.4 of 269.4/s), 98 % of the changes (primary, 280 Hz) | 1399 mirror frames for 1398 compositor frames, 1397 of 1397 changes, interval median = p95 = max 3.57 ms | pass |
| `drag` (A3, GPU path, Mailbox) | 1 / 1 / 2 frames, 360/360 | **1 / 1 / 2** frames (3.6 / 3.6 / 7.1 ms), 360/360; source side 0 / 0 / 1; 0 lost by the glass path | pass |
| `drag --source snapshot --expect fail` | 0 of 360 steps reach B | 0 of 360, exit 0 (as expected) | pass |
| `order` | 0 / 1 / 2 frames (LB2b-1) | 30/30 swaps, p50 0 / p95 1 / max 1 frame | pass |
| `fidelity` (dock) | 33.3 dB, max 36 to 37, rows 0..48 inf dB (the translucent taskbar, LB2b-1) | 33.3 dB, max 36, rows 0..48 inf dB max 0; `GPU chain` check passes | same as spike (gate not met on a desktop with the taskbar showing, known) |
| `content` | pass | pass: std 41.84 over the stage, probe B equal to the screen | pass |
| `purity` (10 s) | 0 of 1 626 frames over the baseline | 0 of 581 frames, magenta seen at B in 2933 of 2942 watcher frames | pass |
| `cap` (`--thumb-only ours`) | 56.5 presents/s, intervals 17.2 / 17.7 / 18.1 / 18.5 ms | 55.8/s, 17.37 / 17.87 / 18.29 / 18.99 ms; newest wins; idle 0 presents, 0 wake-ups | pass |
| `desktop` | Progman thumbnail is a picture | std 47.65 | pass |
| `anim open,hide,close` (60 fps cap), framed open / hide / close | 8.4 / 9.4 / 8.3 levels (bar 12); PSNR min 43.0 / 42.8 / 44.1 dB | 7.6 / 9.7 / 9.3 levels; PSNR min 42.3 / 42.8 / 40.2 dB (bar 36) | pass |
| same, dialog open / hide / close | 6.8 / 7.0 / 6.7 levels | 7.5 / 6.6 / 10.4 levels | pass |
| same, popup and tool (exact, bar 2 levels) | 0 (popup), 1 (tool) | 0 and 1 in the final run, **but one earlier run failed `popup open` / `tool open` at 175 levels (one frame off), reproducibly in 3 runs back to back** | pass on the re-run, see below |
| same, cost per animation | tracker 1.19 ms, clock 0.84 ms | tracker 1.30 ms (not met in a debug build, as before), clock 0.82 ms (met); thumbnails 1 before and 1 after 20 cycles; clock parked, 0 idle wake-ups | pass / as before |
| `--anim off --expect fail` | worst 174.7 levels, PSNR 12.9 dB, pop-in 0.87 | 174.6 levels, 12.9 dB, pop-in 0.87, exit 0 | pass |

**The popup / tool failure was not caused by the lift.** The first run failed `popup open` and `tool open` (one mirror frame
that matched no screen frame, 175 levels = the window present in one picture and not in the other), and so did two re-runs
straight after. The spike's code (812bd38, built from `git archive` into a scratch folder) failed the same check under the same load:
`tool open` at 175 in one run and `tool hide` at 71 in two others (3 of 7 runs), while the library passed 3 of 3 alternating runs later and the
final full run. These windows have no animation, so the check is a race between the mirror's first frame and the screen's; it
fails when the desktop is busy (the owner switched windows during those runs: 7 chains were discarded as `FOREIGN`). Not fixed, no
code change. If it matters, give the check a tolerance of one frame for windows DWM does not animate.

**Not run (the owner, or when the machine is free):** `idle` (A4: `set_cursor_pos` moves the mouse), `clicks` (`SendInput`),
`fullscreen` (a monitor-sized window made the foreground window, covers the desktop for seconds), `shadow` and its negative
control `--shadows off --expect fail` (the active state calls `force_foreground`), `mica` (`force_foreground`), `popups` (a real
`TrackPopupMenuEx` menu, which captures mouse and keyboard), the top bar (its region reaches the primary monitor), the LB2b-4
kinds (the owner judges them by eye). `fidelity --bar topbar` and `shadow` need the primary monitor or activation.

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
Prints the number and bounding box of pixels over the limit; both images go to `out/` as BMP. LB2b-1: the comparison is taken again up
to 5 times while it fails (a live wallpaper can move between the two captures); when pixels differ it also prints the count per band of 8
region rows, the PSNR of the rows above the first differing band, and the detail line (`window_detail::describe_detail`: class, process,
rectangle, styles, affinity, cloak, layered attributes, owner) of every visible window that reaches the box that differs, with the verdict
of the filter (`in the mirror` or `SKIPPED: <reason>`).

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

**LB2 tests** (all take `--source mirror-thumbs`; `--hide cloak` unless said).

- **`--test cadence`** (gate 0): the stage changes colour once per compositor frame for `--secs` (5); the mirror session's own
  frames (every OS frame, not only the ones the glass takes: the probe log in the source reads probe B of each) are counted
  against the monitor watcher's compositor frames and against the changes at probe A (the real screen), with the frame interval
  distribution. Pass: mirror frames ≥ 90 % of the compositor frames and the series shows ≥ 90 % of the changes at A.
- **`--test order`**: two overlapping topmost stage windows below the mirror, swapped 30 times by
  `SetWindowPos(insertAfter)` (a swap that crosses neither the glass nor the mirror). Lag between the swap showing at A (screen)
  and at B (the mirror's own frames); A3 bars (p95 ≤ 2, max ≤ 3 frames, every swap reaches B).
- **`--test popups`**: a real `#32768` menu and a tooltip-style window (both topmost, so they open **above** the glass: correctly
  not behind it) over the probe column; the driver sends the glass a re-raise as soon as the popup shows at A (a stand-in for the
  shell keeping the bar above popups); lag from "popup at A" to "popup in the mirror" and back, with where the time went.
  A third variant opens a tooltip-style window directly below the mirror (behind the glass, no re-raise). Pass: ≤ 3 frames.
- **`--test shadow`** (LB2b-1): a framed window (title bar, rounded corners, DWM shadow) in up to three placements, each inactive
  and then active (made the foreground window with `force_foreground`): `left-edge` (its left edge in the middle of the region),
  `below-topbar` (top shadow reaches into a top bar's region; run with the default `--bar topbar`) and `above-dock` (bottom shadow
  falls into a dock's region; run with `--bar dock`); the placements that do not fit the bar are named and skipped, so the three
  need two runs. The mirror frame of the same compositor frame as a clean grab is compared zone by zone: clear of the window and its
  shadow reach, the shadow strip, the shadow corner (diagonal), the invisible resize border (inside the window rectangle, outside the
  visible frame) and the visible window. **Pass:** every shadow zone >= 50 dB and max difference <= 2 levels, the visible window max
  <= 1 (and >= 80 dB for zones of 10 000 px or more). Pixels that already differ from the screen *before* the test window is shown
  (a translucent taskbar, a live wallpaper) are excluded, and a measurement that fails is taken again up to 5 times (a live wallpaper
  moves between the two captures). It ends with `shadow_reach.rs`: the shadow reach per side, inactive and active, on a white
  backdrop window, held against the margin. `LB_SHADOW=0 ... --expect fail` is the negative control.
- **`--test desktop`**: the class tree under `Progman`/`WorkerW`, and a hidden off-screen window the size of `Progman` holding one
  thumbnail of it, captured to `out/desktop-progman.bmp` with the picture statistics.
- **Fidelity and content** now pair the clean monitor grab with the mirror frame of the **same compositor frame** (the source
  keeps its last 64 frames; of the ones within 2.5 frames of the grab's time the one closest in content is taken and its offset
  is printed): a game or a live wallpaper behind the glass would otherwise show up as a difference between two captures taken
  a few frames apart. **A3 drag/anim** also print the **source side only** lag: the mirror's own frames (probe B of every OS
  frame) against A, which separates the source from the glass path (readback, upload, present).

**LB2 tests** (all take `--source mirror-thumbs`; `--hide cloak` unless said).

- **`--test cadence`** (gate 0): the stage changes colour once per compositor frame for `--secs` (5); the mirror session's own
  frames (every OS frame, not only the ones the glass takes: the probe log in the source reads probe B of each) are counted
  against the monitor watcher's compositor frames and against the changes at probe A (the real screen), with the frame interval
  distribution. Pass: mirror frames ≥ 90 % of the compositor frames and the series shows ≥ 90 % of the changes at A.
- **`--test order`**: two overlapping topmost stage windows below the mirror, swapped 30 times by
  `SetWindowPos(insertAfter)` (a swap that crosses neither the glass nor the mirror). Lag between the swap showing at A (screen)
  and at B (the mirror's own frames); A3 bars (p95 ≤ 2, max ≤ 3 frames, every swap reaches B).
- **`--test popups`**: a real `#32768` menu and a tooltip-style window (both topmost, so they open **above** the glass: correctly
  not behind it) over the probe column; the driver sends the glass a re-raise as soon as the popup shows at A (a stand-in for the
  shell keeping the bar above popups); lag from "popup at A" to "popup in the mirror" and back, with where the time went.
  A third variant opens a tooltip-style window directly below the mirror (behind the glass, no re-raise). Pass: ≤ 3 frames.
- **`--test shadow`** (LB2b-1): a framed window (title bar, rounded corners, DWM shadow) in up to three placements, each inactive
  and then active (made the foreground window with `force_foreground`): `left-edge` (its left edge in the middle of the region),
  `below-topbar` (top shadow reaches into a top bar's region; run with the default `--bar topbar`) and `above-dock` (bottom shadow
  falls into a dock's region; run with `--bar dock`); the placements that do not fit the bar are named and skipped, so the three
  need two runs. The mirror frame of the same compositor frame as a clean grab is compared zone by zone: clear of the window and its
  shadow reach, the shadow strip, the shadow corner (diagonal), the invisible resize border (inside the window rectangle, outside the
  visible frame) and the visible window. **Pass:** every shadow zone >= 50 dB and max difference <= 2 levels, the visible window max
  <= 1 (and >= 80 dB for zones of 10 000 px or more). Pixels that already differ from the screen *before* the test window is shown
  (a translucent taskbar, a live wallpaper) are excluded, and a measurement that fails is taken again up to 5 times (a live wallpaper
  moves between the two captures). It ends with `shadow_reach.rs`: the shadow reach per side, inactive and active, on a white
  backdrop window, held against the margin. `LB_SHADOW=0 ... --expect fail` is the negative control.
- **`--test desktop`**: the class tree under `Progman`/`WorkerW`, and a hidden off-screen window the size of `Progman` holding one
  thumbnail of it, captured to `out/desktop-progman.bmp` with the picture statistics.
- **Fidelity and content** now pair the clean monitor grab with the mirror frame of the **same compositor frame** (the source
  keeps its last 64 frames; of the ones within 2.5 frames of the grab's time the one closest in content is taken and its offset
  is printed): a game or a live wallpaper behind the glass would otherwise show up as a difference between two captures taken
  a few frames apart. **A3 drag/anim** also print the **source side only** lag: the mirror's own frames (probe B of every OS
  frame) against A, which separates the source from the glass path (readback, upload, present).
- **Clicks** (`--test clicks`, LB1 gate 3) now send 5 clicks per point, each as ONE `SendInput` call (absolute move + press +
  release), and judge both the system hit test (`WindowFromPoint`, which skips layered transparent windows like the real hit
  test) and the clicks that reach the stage.

**LB4 tests** (both take `--source mirror-thumbs`; they are described with their numbers in "LB4 results").

- **`--test cap`**: the stage changes colour once per compositor frame; presents per second, the intervals between presents, newest
  frame wins (last published = last taken) and idle stays idle (no present, at most 2 event-loop wake-ups in 2 s). Run it with
  `LB_THUMB_ONLY=ours` on a desktop where something else keeps the mirror busy. Prints the UI thread's CPU per draw and per frame taken.
- **`--test fullscreen`**: a monitor-sized borderless window of ours is shown, made the foreground window and destroyed again `--runs`
  times (3 to 10); per cycle the WinEvent decision time, the time until the capture is stopped (option B on), the mirror OS frames and
  glass presents while fullscreen (must be 0), and the time until the first live frame is drawn after leaving. **It covers the desktop for
  about two seconds per cycle.**
- **A3** now also prints the lag in ms at 144 Hz and 60 Hz (projection in whole frames) and judges separately the lag over the steps that
  reached B and "the steps the mirror delivered reach B (at most 2 % lost)". **`fidelity`** has a `GPU chain` check (the glass's backdrop
  texture equals a frame of the shared ring). `LB_VERIFY_GPU=1` checks every GPU frame against the CPU reference.

**LB2b-2 tests** (they open, hide, minimise, maximise and close test windows on the real desktop: a topmost white stage over the work
area and windows of ours, a few seconds per run of the chain; run them when nobody uses the machine; nothing of anybody else's is touched).

- **`--test anim-measure`** (default source `snapshot`; the glass is cloaked): the chain open, hide, re-show, minimise, restore,
  maximise, restore-down, close on one window per run, per window kind (`--anim-kinds`), with the thumbnail of the window in a host
  window. Per frame of the monitor capture the window's edges, opacity and the thumbnail's; the numbers, the fits and their spread, the
  matrix, and a comparison with the curves stored in `src/anim_curves.rs`. Details, method and results: ["LB2b-2
  results"](#lb2b-2-results-dwms-window-animations-measured-the-mica--acrylic-gap). Snap is not measured.
- **`--test mica`** (`--source mirror-thumbs`): a framed window of ours with a system backdrop (Mica, Mica Alt, acrylic; on the title bar or
  on the whole window) at the top edge under the top bar; its title bar and interior in the mirror frame against a clean grab of the same
  compositor frame. Only the control (no material) must match.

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
   (Done in LB2, see below.)

## LB2 results (M2, thumbnail mirror)

**Verdict: M2 works.** A window of ours (`WS_EX_NOREDIRECTIONBITMAP`, layered, click-through) that holds one
`DwmRegisterThumbnail` per window behind the glass plus the desktop (`Progman`), captured with `CreateForWindow`, gives a **live,
sharp, feedback-free backdrop with no display affinity and no poke**: it delivers frames at the rate its content changes, even
when the mirror is **cloaked** or **off-screen**, the picture is **pixel-identical** to a clean monitor grab of the same
compositor frame, a z-order swap reaches it in 0 to 2 compositor frames, and the glass never gets into it. It has two
costs the doc predicted and one it did not: no window shadows and no DWM animations (the shadow of a window at the top of the
screen was 9 levels at most), **its frame rate follows every window under the region** (below), and the end-to-end latency of
this harness is 3 to 5 frames at 280 Hz because of the glass path, not the source (below).

Machine as LB0/LB1 (RTX 5080, driver 621.40, 2560×1440 at 280 Hz, Windows 11 26H2 build 26300.9974, debug build). The owner used
the desktop while the gates ran: a fullscreen game window (`UnrealWindow`) sat under the region, a Wallpaper Engine live
wallpaper (`WPEDesktopDX11Window` in `Progman`), a second monitor left of the primary one, Discord and Chrome windows: numbers
are marked "busy" when they depend on that. Top bar at scale 1 (region 2580×57) for the gates; scale 2 and the dock where
noted. Evidence in `out/` (gitignored): CSVs `order-`, `popups-`, `latency-*-mirror-thumbs[-source].csv`, `purity-`,
`desktop-progman.bmp`, `shadow-` and `fidelity-` BMPs, `lb2-*.png`.

### Gate 0: frame cadence without a poke (`--test cadence`, stage animating one colour per compositor frame, 4 s)

| `--hide` | compositor frames/s | mirror frames/s (`MinUpdateInterval` 1 ms) | changes at A / in the mirror series |
|---|---|---|---|
| `cloak` | 269.4 | **266.4** (99 %) | 1048 / 1029 (98 %) |
| `offscreen` | 279.7 | **278.5** (99.6 %) | 1109 / 1100 |
| `under` | 279.9 | **278.9** | 1100 / 1086 |
| `alpha` | 279.9 | **278.9** | 1100 / 1090 |

Median frame interval 3.57 ms (one 280 Hz frame), p95 3.57 ms. Four hide variants, same result: **a thumbnail that changes does
mark the mirror dirty**, so no poke is needed (the opposite of LB1's host backdrop). With `MinUpdateInterval` = one refresh
period (the LB1 setting) the session delivered only 218.9 frames/s (79 %): a cap equal to the period drops the frames that
arrive a little early, so the thumbnail source asks for 1 ms (`FeedOptions`, `LB_MIN_UPDATE_US` overrides). This also means LB1's
"215 frames/s with a poke" was probably that same cap, not a DWM limit (it does not change LB1's verdict).

**Busy compositor:** later runs, with the game and other windows making the compositor run at 330 to 364 frames/s (more than the
stage's 265 to 275 steps/s), gave 250 to 308 mirror frames/s: about one mirror frame per stage step (1061 frames for 1057 steps
at scale 1), but only 78 to 85 % of the steps are individually visible in the series (the others coalesce into the next frame).
The 90 % bars of the test then fail (`out/` shows both); every frame that arrives is current.

**What keeps the mirror busy.** `LB_THUMB_ONLY` and `LB_THUMB_SKIP` isolate it (8 s each, static stage, the rest of the set as
named): only our windows: **1 frame** in 8 s (event driven, silent when nothing changes); + `Progman` (the 60 fps live
wallpaper): 484 frames (60/s); + the Discord/Chrome windows that merely overlap the region by an 18 px sliver at the left edge
(their rectangle with the invisible resize border ends at x = 8): 1286 (160/s); + the game window: 1704 (213/s); + the NVIDIA
overlay window: 1. **DWM updates a thumbnail whenever its source window updates, whether or not the part inside the region
changed, and whether or not the window is hidden behind another one.** The region's own pixels are not what is counted. The
dirty rectangles of the capture frames (`DirtyRegionMode::ReportOnly`) were 1 or 2 on every frame, never 0.

### Gate: content (`--test content`) and fidelity (`--test fidelity`, PSNR ≥ 40 dB, max difference ≤ 8)

Both pass for `cloak`, `offscreen`, `under` and `alpha`: the source frame over the stage is the stage (luma std 41.84, same as the
screen), probe B matches the screen, and the whole region differs from the clean grab by **PSNR inf dB, largest difference 0**
(`--test fidelity` run per hide variant; the dock at scale 2, region 1638×216, also inf/0). The mirror frame is opaque from the
**first** frame (alpha 255, 69 to 107 ms after the session start): there is no fade-in. The frame is paired with the grab by
compositor frame (see "LB2 tests": offset 0.00 ms or −3.57 ms, one frame). Without that pairing a game behind the region made the
two captures differ by 31 dB (they are taken tens of milliseconds apart; fixed in the test, not a source property).

**Shadows and frames (`--test shadow`)**: a framed window (title bar, rounded corners, shadow) with its left edge in the middle of
the region, same compositor frame, rows on the monitor: visible window **83.7 dB, max difference 1**; the 7 px invisible resize
border (inside the window rectangle, `GetWindowRect` is 7 px wider than `DWMWA_EXTENDED_FRAME_BOUNDS` on the left, right and
bottom) inf/0, so the rectangle mapping (`GetWindowRect`, 1:1) is right; the region clear of the window 79.3 dB, max 1; **the
24 px shadow strip left of the window rectangle 41.4 dB, max difference 9, 13 of 1128 pixels over 8** (at the top of the screen
the Windows 11 shadow is faint); whole region 60.5 dB, max 9, 18 pixels over 8 (the window's rounded corners and the shadow rim).
So the "missing shadows" cost is real but small; the title bar and frame come through. The Win11 shadow below and beside a window
in the middle of the screen is larger (not in a top-bar region).

### Gate: order (`--test order`, 30 swaps of two overlapping windows)

**PASS:** lag p50 **0 frames**, p95 **1 frame (3.6 ms)**, max **2 frames (7.1 ms)**, 30 of 30 swaps reach the mirror. The draw
order of the thumbnails is the **registration order, first registered is the bottom one**, as the design assumed: the tracker
registers bottom to top, keeps the longest common bottom part of the list and registers the rest again (a swap costs two
registrations). **A finding for the product: a change of the z-order of top-level windows is not announced as an event of the
window that moved.** `SetWinEventHook` delivers it as `EVENT_OBJECT_REORDER` (0x8004) with `hwnd` = the desktop window (class
`#32769`) and `idObject` = `OBJID_CLIENT` (−4); the first version of the hook ignored it (it filtered `OBJID_WINDOW` on top-level
windows) and none of the 30 swaps reached the mirror (`LB_LOG_EVENTS=1` shows the events).

### Gate: popups (`--test popups`, 5 repetitions per variant, A = real screen, B = the mirror's own frames)

| variant | appear lag to the source | vanish lag |
|---|---|---|
| tooltip-style window opened directly **below the glass and its mirror** (no re-raise) | **0.0 ms, 0 frames** in 5 of 5 | p50 3.6 ms (1 frame), max 3.6 ms |
| real `#32768` menu, opened above the glass, glass re-raised on the show | p50 **10.7 ms (3 frames)**, max 14.3 ms (**4 frames**) | 0 to 3.6 ms |
| tooltip-style window, opened above the glass, glass re-raised | p50 10.7 ms (3 frames), max 14.3 ms (**4 frames**) | 0 to 3.6 ms |

Both popup kinds are top-level windows and get their own thumbnail; a real menu works (a `TrackPopupMenuEx` menu of a
non-activated window opens and is captured). Menus and tooltips are topmost windows, so they open **above** a topmost glass and
are, correctly, not behind it and not in the mirror; the product keeps the bar above them by raising it again (the driver stands
in for that), and the re-raise path costs the 7 to 15 ms in the table (the show at A, a hop to the UI thread, three
`SetWindowPos`, the tracker's rebuild, one compositor frame), **one frame over the "within 3 frames" bar at 280 Hz** (at 60 Hz
that is 17 to 50 ms of margin). A product would do the re-raise on the WinEvent thread without the hop. **Harness bug found and
fixed on the way:** the source's wake-up posted one event per frame, and a source at the compositor rate piled events up in the
winit queue: a re-raise then waited **seconds** behind hundreds of draws (first run 85 ms to 2.9 s). Wake-ups are now coalesced
(`Shared::wake_pending`), which is also what the doc said the harness did.

### Gate: desktop (`--test desktop`)

On this build `Progman` is **visible** (rectangle (−2560, 0)–(2560, 1440): both monitors) and holds `SHELLDLL_DefView` →
`SysListView32` (+ `SysHeader32`), a `WorkerW` child, `WPEDesktopDX11Window` (Wallpaper Engine, 0,0–2560,1440) and
`WPECloneView` (−2560,0–0,1440); the 16 top-level `WorkerW` windows are all invisible 136×39 helpers. **A thumbnail of `Progman`
shows the wallpaper and the icons** (`out/lb2-desktop-progman.png`: the live wallpaper on both monitors and the Recycle Bin icon),
captured through a hidden off-screen 5120×1440 window: luma mean 47.0, std 47.6, 345 523 distinct colours, alpha 255. `Progman`
is also in the `EnumWindows` list in its z-order position, so it needs no special case. Children cannot be thumbnailed
(`DwmRegisterThumbnail` wants top-level sources), which is fine: the top-level `Progman` already contains them. Not checked: a
build or a shell where the wallpaper lives in a separate top-level `WorkerW` (the tree is printed by every run: that case would
show as a visible `WorkerW` in the list).

### Gate: hide variants

`cloak` and `offscreen` are the two that put nothing on the screen and give a full-rate, opaque, exact mirror: **use `cloak`**
(the thumbnails of a cloaked window are still composed and captured, unlike the host backdrop of LB1). `alpha` (layered, 1/255)
also works and is invisible (`--test visibility`: 0 of 1096 watcher frames differ at the ring probe, baseline 0 of 561).
`under` (uncloaked under the glass) **leaves a trail**: 37 of 707 frames differ between the ring probe and the real screen
during a drag, because the thumbnails lag the real windows by a frame. `under` is rejected.

### A1, A3, A4, A5, A6

- **A1:** `WDA_NONE` for the stage, the glass, **the input window** and the mirror at start, running and exit in every run.
- **A3 latency** (pass-through glass, 30 runs of 12 steps, 280 Hz; frame = 3.57 ms; the harness is a debug build with a CPU
  readback and a CPU upload):

  | | steps seen at B | p50 | p95 | max |
  |---|---|---|---|---|
  | `drag`, end to end A → B (`cloak`) | 331 of 360 | 10.7 ms (3 frames) | 14.3 ms (4) | 14.3 ms (4) |
  | `drag`, **source side only** (the mirror's own frames) | 332 of 360 | **0 (0)** | 3.6 ms (1) | 3.6 ms (1) |
  | `anim`, end to end (`cloak`) | 257 of 359 | 10.7 ms (3) | 14.3 ms (4) | 17.9 ms (5) |
  | `anim`, **source side only** | 269 of 359 | **0 (0)** | 3.6 ms (1) | 3.6 ms (1) |

  `offscreen` and `alpha` give the same: end to end p50 3, p95 4, max 6 or 7; source side p50 0, p95 1, max 1 to 4 frames.
  **End to end FAILS the bar (p95 ≤ 2, max ≤ 3 frames) at 280 Hz; the source itself is at 0 to 1 frame.** The 3 frames in
  between are the harness's glass path: the capture handler's CPU readback (debug build), the wake-up and winit hop, the texture
  upload, `AutoVsync` present with frame latency 1, and the compositor frame that shows it. The steps that never reach B are not
  stale pictures: the stage moved twice within one compositor frame, or the first change after 150 ms of rest was delivered one
  frame late and the intermediate colour never existed in a frame (the next frame is current). LB4 (GPU path, no readback and
  upload) is what this number needs; it cannot be judged in a debug build.
  A cost seen on the way (`wgc.rs`): the per-frame statistics pass over the whole frame is skipped after the first 12 frames
  (a debug build spent about 3 ms on it); this took p95 from 5 to 4 frames.
- **A4 idle** (10 s phases, glass shader, top bar ×1; `LB_THUMB_ONLY=ours`, so only our own windows are behind the region, which
  is what "nothing moves behind the glass" means on a desktop with a game and a live wallpaper): still: **app threads 3.75 ms**
  (all of it the WinEvent thread), **0 event-loop wake-ups, 0 glass frames, 0 mirror frames**, whole process 16.55 ms of which
  the graphics driver's threads 12.8 ms (the budget as written, whole process ≤ 5 ms, is again not met by the driver, as in
  LB0/LB1): **PASS** at 10 s. Mouse moving elsewhere (125 moves/s, 1290 moves): the WinEvent thread **23.7 ms** (18 µs per mouse move:
  `EVENT_OBJECT_LOCATIONCHANGE` is also sent for the cursor and the caret and cannot be filtered at the hook), 0 glass frames.
  Mouse moving over the glass window: **205 ms** on the UI thread (1252 wake-ups: the input window takes the hit tests, the LB0
  finding, unchanged by the click-through fix) and 41 ms on the WinEvent thread. Animation elsewhere (video stand-in): 3.65 ms.
  Another run of the same test with the owner at the mouse showed 32 ms with 225 wake-ups in the still phase (the cursor was over
  the bar); the 3.75 ms run is the one with nothing moving. A second thread cost worth knowing: WinEvent callbacks arrive at about
  60 per second on an ordinary desktop (Chrome's child windows send show/hide/reorder events constantly) and 13 of 2782 were for
  top-level windows.
  **With the real desktop** (the game window under the region, the live wallpaper and Chrome culled by the occlusion rule below):
  441 mirror frames and 441 glass frames in 10 s, app threads 692 ms per 10 s (a debug build; most of it the glass draw and the
  readback); with the wallpaper alone the mirror would run at 60 frames/s. **The idle gate is only met when nothing under the
  region updates**, and a live wallpaper or a game under the bar always does.
  The thumbnail tracker itself: 41 rebuilds cost 45 ms (1.1 ms each: `EnumWindows`, filters, a diff, a few DWM calls), a moved
  window 56 µs (360 moves, 20 ms), in a debug build.
- **A5 GPU** (`scripts/gpu-usage.ps1`, 25 s, top bar ×2 = 2560×74 glass, region 2592×106, 3D engine; baseline `dwm.exe` with the spike
  closed 1.25 to 1.38 %). Spike running with `--source snapshot` (no mirror: the cost of the stage and the glass alone) against
  `--source mirror-thumbs` with only our windows behind the region (`LB_THUMB_ONLY=ours`):

  | state | `dwm.exe` snapshot | `dwm.exe` mirror | spike snapshot | spike mirror |
  |---|---|---|---|---|
  | idle | 1.39 % | **1.51 %** | 0.00 % | **0.00 %** |
  | stage animating behind the bar (1 colour per frame) | 7.37 % | 12.52 % | 0.00 % | 5.85 % |
  | stage dragged behind the bar | 4.40 % | 7.59 % | 0.00 % | 2.84 % |

  The mirror adds **+5.2** (animation) and **+3.2** (drag) points to `dwm.exe` and costs the spike 5.85 % and 2.84 % (the glass
  drawn at the source rate, the capture session, the upload). With the real desktop (occlusion on): `dwm.exe` 11.6 % idle, 13.3 %
  animating, 12.6 % dragging; spike 5.4 %, 6.2 %, 6.1 %: a game window under the region keeps the mirror and the glass running
  at its frame rate even when it is the only thing changing. 1080p60 video was not available to script; the animating stage
  stands in for it. Glass pass times: blur H 7 to 9 µs, blur V 2.6 µs, glass 2.8 µs.
- **A6 purity** (`cloak`, magenta glass, stage animating, 30 s): **PASS**, 0 of 8553 source frames over the baseline (0 magenta
  pixels), the magenta glass seen at probe B in 12 215 of 12 222 watcher frames. By construction: the glass and its input window are
  above the mirror and are excluded from the list.

### Click-through (the LB1 finding, fixed)

The glass window is now `WS_EX_LAYERED | WS_EX_TRANSPARENT` and an invisible input window above it, shaped like the glass with
`SetWindowRgn`, takes the clicks on the glass (approach and code of `tools/glass-preview`, copied: `hit_test.rs`, `input_window.rs`).
`WindowFromPoint` at the glass window's margin and at the mirror's reach ring returns the **stage**, inside the shape the **glass
input window** (every run, snapshot and mirror sources alike). Real injected clicks (`--test clicks`, 5 per point, one
`SendInput` per click) reached the stage in the runs where nobody touched the mouse (snapshot: 4, 5 and 5 of 5 at the control,
the ring and the margin; mirror with `--hide offscreen`: 2 and 5 of 5 at the ring and the margin) and 0 in runs where the owner's cursor was elsewhere
(the cursor was found at y ≈ 156 afterwards, also in a run with `--source snapshot`); they are **not conclusive on a desktop
someone is using**. Run `--test clicks` hands off the mouse to get the clean result.

### Not run, or not conclusive

- **A2 NVIDIA** (by hand, steps below). Not claimed.
- **Real clicks**, see above. **Transparency effects off / battery saver:** not run; M2 does not use the host backdrop or the
  transparency setting, so nothing is expected to change, but it was not toggled.
- **1080p60 video behind the bar** (no video to script) and a real window **drag** by the mouse (the stage's `SetWindowPos` stands
  in; the WinEvent cost of a real drag is 56 µs per location event).
- Fidelity with an **MPO video overlay** window behind the glass: not testable here.
- Second monitor, HDR, other DPI, windows on other virtual desktops (cloaked: skipped by the filter, not tried), a region that
  moves (`set_region` is wired through the tracker and untested).

### Recommendation

1. **M2 is viable as the live source** and M1 is dead: no poke, no affinity, exact pixels, frames at the content's rate, z-order
   in 0 to 2 frames, popups behind the glass in 0 frames. Use **`--hide cloak`** (or `offscreen`).
2. **Next step: LB4 (the GPU path), not LB3.** Both A3 and the popup re-raise miss their bars by about one frame at 280 Hz in a
   debug build whose glass path is a CPU readback and a CPU upload; the source side alone meets them. Per-window capture (LB3)
   is not needed: M2 passed gates 0, content, fidelity, order, desktop, purity.
3. **Decisions for the owner before LB4:** (a) the mirror runs at the frame rate of the busiest window under the region (a 60 fps
   live wallpaper, a game, a Chrome window that overlaps by a sliver): idle CPU and GPU are not near zero on such a desktop.
   Options: accept it; cap `MinUpdateInterval` to 16 ms when the busy window is not the one the user is working in; extend the
   occlusion cull (already built: an opaque window that covers the region on the monitor culls everything below it, 12 → 2
   windows here) to windows that overlap by less than the blur needs; fall back to option B while the busy window is a known
   wallpaper engine. (b) The loss of window shadows and DWM animations (small, see above). (c) How the bar keeps itself above
   popups (the re-raise on `EVENT_OBJECT_SHOW` costs 2 to 4 frames; doing it on the WinEvent thread without the UI hop should
   bring it to 1 to 2).
4. For the product, from the code: `windows_set.rs` and `mirror_thumbs.rs` are the pieces to lift (the list filter, the
   REORDER-on-the-desktop rule, the diff that registers only the top part of the list, the occlusion cull). The `windows` crate's
   `Win32_UI_Accessibility` feature is **not** in the workspace root (this spike declares `SetWinEventHook` itself through
   `user32`); the product adds the feature to the root `Cargo.toml`.

## LB4 results (the GPU path, the 60 fps cap, the fullscreen switch)

**Verdict.** The GPU path works: captured frames never touch the CPU (a shared-texture ring and two fences), the glass copies them
into its backdrop texture on the GPU, and the end-to-end latency gate is met at 280 Hz in a debug build: **drag p50 / p95 / max =
1 / 1 / 2 frames (3.6 / 3.6 / 7.1 ms), anim 1 / 2 / 2** against p95 ≤ 2, max ≤ 3 (LB2: 3 / 4 / 4 and 3 / 4 / 5). **But the GPU path
is not what bought the latency**: the swap chain's present mode is. The gate fails with the GPU path and `Fifo` (2 / 3 / 4) and passes with
the CPU path and `Mailbox` (1 / 1 / 2); the GPU path is what makes the capture side cheap (0.05 ms per frame instead of 0.8 to 1.5 ms) and
stops it losing frames. Also done: the 60 fps cap (56.5 presents per second behind a 280 fps source, idle stays idle) and the
fullscreen switch (capture stopped 12 ms after the foreground switch, 0 mirror frames while fullscreen, live again 68 ms after the
app closes). Nothing sets a display affinity (`WDA_NONE` logged at start, while running and at exit in every run).

Machine as LB0 to LB2 (RTX 5080, driver 621.40, 2560×1440 at 280 Hz, 1 frame = 3.57 ms, Windows 11 26300, **debug build**), top bar at
scale 1 (region 2580×57, 0.15 Mpx) unless noted, `--hide cloak`. The owner's desktop was in use: Wallpaper Engine, Chrome, Discord,
the NVIDIA overlay window. Numbers that depend on that are marked.

### The interop design, and why

```
WGC frame (D3D11, device on wgpu's adapter LUID)
  -> CopySubresourceRegion x (1 + 5 per off-monitor side)   pool thread, ID3D11DeviceContext4
  -> ring slot k: D3D11 texture SHARED | SHARED_NTHANDLE  --NT handle-->  ID3D12Resource --> wgpu::Texture (COPY_SRC only)
  -> Signal(fence A, n)                                                      |
  -> UI thread: Queue::add_wait_fence(A, n); copy_texture_to_texture(slot k -> backdrop); Queue::add_signal_fence(B, m); submit
  -> the writer's next use of slot k: ID3D11DeviceContext4::Wait(B, m)
```

* **Chosen: D3D11 device on wgpu's adapter, shared NT-handle textures, shared fences.** Documented cross-API route: `IDXGIResource1::
  CreateSharedHandle` + `ID3D12Device::OpenSharedHandle` for the textures, `ID3D12Device::CreateFence(D3D12_FENCE_FLAG_SHARED)` +
  `CreateSharedHandle` + `ID3D11Device5::OpenSharedFence` for the fences, `ID3D11DeviceContext4::Signal` / `Wait`. wgpu 30's DX12 hal
  has exactly the two hooks it needs: `Device::texture_from_raw` with `wgpu::Device::create_texture_from_hal`, and `Queue::add_wait_fence`
  / `add_signal_fence`, which enqueue `ID3D12CommandQueue::Wait` before and `Signal` after the lists of the next `queue.submit` on the
  queue wgpu submits to (read in `wgpu-hal-30.0.2/src/dx12/mod.rs`). No CPU wait anywhere; the only `unsafe` is COM calls and the hal
  wrapping (`share.rs`, each with a SAFETY comment).
* **Rejected: D3D11On12** (the WGC pool on a device over wgpu's D3D12 queue). No fence would be needed, but WGC on an 11on12 device is
  not a documented configuration, every WGC copy would be submitted to wgpu's queue from a pool thread, and wgpu's resource-state
  tracking would have to agree with 11on12's acquire / release states.
* **Four slots**, never one: the writer cannot touch what the glass reads (fence B), a newer frame replaces an unread one (the glass always
  gets the newest), and the slot bookkeeping (`SlotTable`) is plain code with unit tests. LB4's first run found a real bug there (an unread
  frame that was replaced kept its slot, so after 4 frames everything dropped); it is fixed and has a regression test.
* **Slot textures are `COPY_SRC` only**, declared to wgpu as already in `COPY_SRC`: wgpu never emits a barrier for memory it does not
  own; D3D12 promotes a shared (simultaneous-access) texture from COMMON to COPY_SOURCE implicitly and decays it back after the submit.
  wgpu reported 0 validation errors in every run; the D3D12 debug layer's own messages (debugger output) were **not** inspected.
* **The glass's backdrop texture stays `dbb-glass`'s** (`Gpu::backdrop_texture`, `COPY_DST | COPY_SRC | TEXTURE_BINDING`), so the
  renderer and its bind groups are untouched; the cost is one region-sized `copy_texture_to_texture` per frame (a few µs of GPU time).
* **The monitor edge is repeated on the GPU too**: the part of the region that sticks out of the monitor (10 px at scale 1, up to 135
  px for the dock at 200 %) is filled by doubling copies (`plan_copies`: 16 copies at scale 1, 25 for the widest top bar, 10 for the dock),
  bit-identical to the CPU path's `fill_off_monitor` (unit-tested against it, and checked live below). Alpha is left as DWM drew it; the
  shaders read RGB only.
* `--gpu-path off` is the LB2 CPU path, for A/B. The host-backdrop mirror (LB1) stays on it.

### A3 end-to-end latency (30 runs × 12 steps, pass-through glass, uncapped)

| path | present mode | `drag` p50 / p95 / max frames | steps at B | `anim` p50 / p95 / max | steps at B | pool thread CPU per frame |
|---|---|---|---|---|---|---|
| **GPU** | **Mailbox** (new default) | **1 / 1 / 2** (3.6 / 3.6 / 7.1 ms); a second run 1 / 1 / 1 | 360 / 360 | **1 / 2 / 2** (3.6 / 7.1 / 7.1 ms) | 293 / 348 | 0.06 ms |
| CPU readback | Mailbox | 1 / 1 / 2 | 342 / 360 | 1 / 2 / 3 | 291 / 350 | 0.81 ms (0.38 on anim) |
| GPU | Fifo (`AutoVsync`, LB2) | 2 / 3 / 4 | 358 / 360 | 1 / 3 / 3 | 290 / 352 | 0.06 ms |
| CPU readback | Fifo (= LB2) | 2 / 3 / 4 | 358 / 359 | 1 / 2 / 4 | 295 / 355 | 0.81 ms (0.35) |
| LB2 as recorded (README above) | Fifo | 3 / 4 / 4 | 331 / 360 | 3 / 4 / 5 | 257 / 359 | |

* **Pass bar: p95 ≤ 2 frames, max ≤ 3** (frame = 3.57 ms at 280 Hz): **met by the GPU path with Mailbox**, by the CPU path with Mailbox,
  missed by both with Fifo. `--test` now judges the lag over the steps that reached B, and, separately, that the steps the *mirror*
  delivered reach B (at most 2 % lost to newest-frame-wins): the steps of `anim` that never reach B are mostly steps the capture itself
  coalesced (two stage steps inside one compositor frame: 54 to 62 of 348, the same with every path), not the glass. With the GPU path
  the glass lost 0 to 2 steps of 360 (CPU path: 18 of 360 on `drag`).
* **Scale 2** (top bar 2560×74, region 2592×106): GPU + Mailbox `drag` 1 / 2 / 3 (357 / 360), `anim` 1 / 2 / 2; CPU + Mailbox `drag`
  1 / 2 / 2 but **63 of 360 steps lost by the glass path** (the handler took 1.5 ms per frame, 15 ms at worst, and frames coalesced).
* **What it would be at other refresh rates**, if the lag stays the same number of whole compositor frames (the capture hand-over is
  about 0.2 ms and does not scale): the 1 / 1 / 2 of `drag` is 6.9 / 6.9 / 13.9 ms at 144 Hz and 16.7 / 16.7 / 33.3 ms at 60 Hz; the
  1 / 2 / 2 of `anim` is 6.9 / 13.9 / 13.9 ms and 16.7 / 33.3 / 33.3 ms. The test prints these projections.
* **Where LB2's 3 to 4 frames went**: removing the CPU readback and upload alone changed nothing (Fifo rows); the present queue did.
  With `Fifo` (what `AutoVsync` picks, frame latency 1) every present waits for the previous one to be shown; `Mailbox` (DXGI flip model,
  sync interval 0 without the tearing flag: DWM shows the newest queued buffer, an older one is replaced) took 2 frames off.
  `Immediate` gave 1 / 1 / 1 on `drag` but needs `DXGI_PRESENT_ALLOW_TEARING` on a composition swap chain and was not adopted.
  **Product: use `Mailbox` for the refraction mode** (glass-preview and `dbb-win` use `AutoVsync` today).
* With `LB_VERIFY_GPU=1` (two readbacks per frame on the pool thread) the latency is worse (scale 2 `anim` p95 4, max 6): never run
  the latency test with it.

### CPU per captured frame (the pass bar is ≤ 0.3 ms; debug build; source at 280 frames per second)

| region | pool thread, GPU path | pool thread, CPU path | UI thread, take one frame (GPU copy + fences / CPU upload) |
|---|---|---|---|
| top bar ×1, 2580×57 (0.15 Mpx) | **0.05 ms** (max 0.2 to 0.4) | 0.8 to 0.9 ms | |
| top bar ×2, 2592×106 (0.27 Mpx) | 0.05 to 0.06 ms | 0.65 to 1.5 ms | |
| top bar ×2, widest blur, 2696×210 (0.57 Mpx) | **0.05 ms** (0.057 uncapped) | 1.23 ms (max 32 to 40) | 0.10 ms uncapped, 0.21 capped / 0.155, 0.30 |
| dock ×2, widest blur, 1886×464 (0.88 Mpx) | 0.05 ms (max 0.23) | | 0.22 ms capped |

* **The hand-over of a captured frame to the glass costs 0.05 + 0.10 = 0.16 ms at the 0.57 Mpx size** (CPU path 1.23 + 0.155 = 1.4 ms):
  the target is met, by a factor of two with room to spare, in a debug build. The cost does not depend on the region size any more
  (it did: the CPU copy was linear in pixels).
* A glass draw (take, render, present) costs the UI thread 0.39 ms uncapped and 0.70 ms capped per draw (the capped number includes a
  cold wake-up); per captured frame that is 0.44 ms uncapped (over the 0.3 target if every frame were drawn) and **0.19 ms with the 60 fps
  cap** (0.05 + 0.7 × 227 draws / 1120 frames). The cap is what makes the whole bar cheap behind a 280 fps source.

### The 60 fps cap (`--test cap`, run with `LB_THUMB_ONLY=ours`; stage at one colour per compositor frame for 6 s)

56.5 presents per second against a 280 fps source (1 681 mirror frames, 340 taken, 1 341 replaced by newer ones before they were
drawn): intervals min 17.2 / p50 17.7 / p95 18.1 / max 18.5 ms. **At most 60 holds; the effective cap is about 56 fps** because winit's
one-shot `WaitUntil` wakes up with about 1 ms of slack (a cap interval of 16.67 ms becomes 17.7). No interval shorter than the cap
interval. **Newest wins**: after the stage stopped, the last published frame was the last one the glass took (published 1 682, taken
#1 682). **Idle stays idle**: 0 presents and 0 event-loop wake-ups in 2 s once the stage stopped (the deadline timer exists only while a
frame waits). The first change after a pause is drawn at once. Without `LB_THUMB_ONLY=ours` this machine's wallpaper and games keep the
mirror delivering frames, so the last two checks cannot hold there (they did not, 113 presents in 2 s: that is the cap working, at 60
presents per second behind a busy desktop).

### The fullscreen switch (`--test fullscreen`, 4 and 5 cycles of a monitor-sized borderless window, in the foreground, held 1.5 s)

* **Detection: WinEvents plus a rectangle test, not `SHQueryUserNotificationState`** (`fullscreen.rs`): the hook thread (the same
  `SetWinEventHook` machinery as the thumbnail tracker, asleep in `GetMessageW`) reacts to foreground change, show / hide / destroy,
  minimise, cloak, move / size end and the location change of the foreground or fullscreen window; the decision is: the foreground
  window is visible, not minimised or cloaked, not one of the bar's windows, not a shell window (desktop, taskbar), not click-through,
  has no `WS_CAPTION`, and its `DWMWA_EXTENDED_FRAME_BOUNDS` cover the whole monitor of the bar. Why not the shell state: it has **no
  monitor parameter** (a game on this PC's second monitor reads `QUNS_BUSY` all day) and it is a query, so it would have to be polled. It
  is queried and printed at each transition as a cross-check: it read `QUNS_BUSY` for the test window, as expected. The rule is
  unit-tested (borderless window yes, maximised framed window no, a window that stops short, the other monitor, a click-through
  overlay no).
* **Option B in this spike** = `suspend()`: the capture session is closed and the thumbnails of the mirror are unregistered (the
  tracker thread acknowledges), the glass keeps its last frame (the shader over a frozen backdrop; the window title says `[OPTION B ...]` and
  the log says `OPTION B ON`). The product swaps in the DWM host-backdrop glass here. Leaving: `resume()` registers the thumbnails,
  waits one DWM frame, starts a new session; the first live frame is drawn and logged.
* **Measured** (p50 / max over 4 cycles, times from the QPC clock): the WinEvent thread decided **18.7 / 21.1 ms** after the window
  was shown (that includes the test's own window creation and `force_foreground`, about 6 to 25 ms; the clean number is the leave
  decision, **0.7 / 0.9 ms** after the window is destroyed); the capture was **stopped 31.8 / 46.6 ms after the window was shown, 11.9 / 25.0 ms
  after the foreground switch returned**; **mirror OS frames during the fullscreen period: 0 in every cycle (9 of 9 over the 5-cycle and
  4-cycle runs, with the stage animating behind at 280 steps per second); glass presents: 0**; leaving, the **first live frame was drawn 68.0 / 70.8 ms after the
  window was destroyed** (session start, first frame, glass draw). A stale wake-up (queued before the switch) used to present once
  during the hold; a wake-up with no new frame now presents nothing.
* Not covered: exclusive-fullscreen D3D and video players (the rule passes them by construction, not tried), a second monitor's fullscreen
  app (the rule is per monitor; unit-tested only), hysteresis (a game that flips between fullscreen and windowed makes the bar thrash;
  the product should wait ~150 ms before leaving option B), a shared hook thread (this watcher is a second one; the product should
  use the tracker's).

### A1, A4, A5, A6, fidelity

* **A1:** `WDA_NONE` for the stage, the glass, the input window and the mirror, at start, running and exit, in every run.
* **A4 idle** (GPU path, `LB_THUMB_ONLY=ours`, 10 s phases): still: **app threads 0.64 ms** (LB2 3.75 ms), 0 event-loop wake-ups, 0 glass
  frames, 0 mirror frames (1 at start), whole process 11.96 ms of which the graphics driver's threads 11.28 ms (the budget as written is
  again not met by the driver alone). Mouse elsewhere: win-events thread 10.7 ms; over the glass window: 158 ms of app threads (the input
  window's hit tests, unchanged); animation elsewhere: 0.60 ms, 0 glass frames. The ring, the fences and the cap add no timer and no
  wake-up.
* **A5 GPU** (`gpu-usage.ps1` logic, 20 s, top bar ×2, `LB_THUMB_ONLY=ours`, 3D engine; `dwm.exe` with the spike closed 2.82 %, with
  the snapshot source in the same session as the no-mirror reference):

  | state | `dwm.exe` snapshot | GPU, cap 60 | GPU, uncapped | CPU path, uncapped (LB2 config) | spike: GPU cap 60 | GPU uncapped | CPU uncapped |
  |---|---|---|---|---|---|---|---|
  | idle | 2.86 % | 3.05 % | 3.03 % | 3.06 % | 0.00 % | 0.00 % | 0.00 % |
  | stage animating behind the bar | 6.09 % | **8.84 %** | 10.47 % | 10.61 % | **2.86 %** | 5.16 % | 5.02 % |
  | stage dragged behind the bar | 4.28 % | **6.22 %** | 6.78 % | 6.55 % | **1.56 %** | 2.52 % | 2.54 % |

  The mirror adds **+2.8 / +1.9 points to `dwm.exe` and costs the spike 2.9 % / 1.6 % with the cap** (LB2, uncapped CPU path: +5.2 / +3.2 and
  5.85 % / 2.84 %; this session's uncapped CPU path: +4.5 / +2.3 and 5.0 % / 2.5 %). **The GPU path does not change GPU use** (uncapped 5.16 %
  against 5.02 %: the readback cost the CPU, not the GPU); **the cap does** (about 45 % less for the spike, 37 % less extra for `dwm.exe`).
  The shader pass times are unchanged (blur H 7 to 9 µs, V 2.6 µs, glass 2.8 µs). 1080p60 video was not available to script.
* **A6 purity** (GPU path, magenta glass, stage animating, 20 s): **PASS**, 0 of 1 104 frames over the baseline (read back from the
  glass's backdrop texture), the magenta glass seen at probe B in 5 930 of 5 942 watcher frames.
* **Fidelity of the GPU path: exact.** `LB_VERIFY_GPU=1` holds every slot (what the glass copies from) against the CPU reference (the
  frame read back, the edge repeated by `fill_off_monitor`): **0 of 6 084 frames differed** (purity run), 0 of 430 (top bar ×2, widest
  blur, 25 copies), 0 of 316 and 898 (dock ×2 and ×1, bottom margins), 0 of 1 329, 155, 1 122; and `--test fidelity` shows the glass's
  backdrop texture, read back, equal pixel for pixel to a frame of the shared ring (`GPU chain` check).
* **Fidelity against a clean monitor grab is NOT exact on today's desktop, for either path**: 11.6 dB (whole region, top bar ×1) on the
  GPU path and the same 11.2 to 11.6 dB on the CPU path; the dock ×2 33.5 dB (GPU) and 33.7 dB (CPU). LB2 measured inf dB. What changed
  is the desktop: the NVIDIA overlay window (`CEF-OSC-WIDGET`, "NVIDIA GeForce Overlay", 2560×1440) is now in the window list and its
  thumbnail is drawn black over the wallpaper (the left of the region, outside the stage, is black in the mirror and not on the screen).
  With `LB_THUMB_SKIP=CEF-OSC-WIDGET` only a 210×57 px box at the top left still differs (the cause is not identified; identical for both
  paths). This is an LB2 finding to fix before shipping (a window like that must be skipped or its thumbnail composed with its
  alpha), not an LB4 regression, and it also means the mirror can show black behind a bar on a PC with that overlay on.
  **Resolved in LB2b-1** (top bar inf dB again; the 210×57 box was the 16×16 layered message windows of Tao, winit and the like, whose
  thumbnails DWM fills with a "no preview" placeholder; the dock keeps a 33 dB gap that is the translucent Windows taskbar, not a
  thumbnail error of the kind above): see ["LB2b-1 results"](#lb2b-1-results-shadows-through-grown-thumbnails-and-the-fidelity-rule).

### What the product needs (library changes; none were made here)

* **`dbb-glass`: nothing required.** The glass already samples a texture the harness owns. Optional, saves one region-sized copy per
  frame: let the renderer take its backdrop as a view per ring slot (e.g. `GlassRenderer::with_backdrops(&[&Texture])` and a
  `set_backdrop(index)`), so the shader samples the shared slot directly.
* **`dbb-win`** (surface creation): its surface configuration hard-codes `PresentMode::AutoVsync` (`surface.rs:155`, asserted by
  a unit test); the refraction mode needs a **`Mailbox`** option there (check `caps.present_modes`, fall back to `AutoVsync`). The
  capture device is made from the wgpu device's adapter LUID (`share.rs` reads it through `Device::as_hal`), so dbb-win needs to hand out
  the `wgpu::Device` only; keep `Dx12SwapchainKind::DxgiFromVisual`.
* **`share.rs` and `wgc.rs` (`on_frame_gpu`) are the pieces to lift**, with `fullscreen.rs`, `pacing.rs` and the tracker's pause / resume.
  Root `Cargo.toml` got two `windows` features, `Win32_Graphics_Direct3D12` and `Win32_Security` (wgpu-hal already enables both).
  `Win32_UI_Accessibility` is still missing from the root (WinEvents stay declared by hand).
* **A resize of the region is not handled**: the ring's textures have the size of the region at start (`set_region` of the mirror is
  still untested, as in LB2). The product recreates the ring on a resize.

### Not run, or not conclusive

* **A2 NVIDIA** (steps below), not claimed. A real video behind the bar and a real mouse drag were not run (the stage stands in).
* A second monitor, HDR, other DPI. The fullscreen switch with a real game or video player. `--source mirror-backdrop` (LB1) was
  only compiled.
* The D3D12 debug layer's messages. Release-build numbers (everything above is a debug build).

## LB2b-1 results (shadows through grown thumbnails, and the fidelity rule)

**Verdict.** Both parts work. (1) **Shadows:** growing each thumbnail's `rcSource` by a per-side margin gives DWM's own shadow, exact:
every shadow zone **inf dB, max difference 0** (the doc asked >= 50 dB, <= 2), inactive and active, in the three placements; with
`LB_SHADOW=0` (the LB2 layout) the same test fails with up to 54 levels. (2) **Fidelity:** the mirror matches a clean monitor grab again,
**top bar inf dB / max 0** (scale 1 and 2), with a rule that names no class. **One gap remains and is not a thumbnail bug: the dock
reads 33.3 dB because the Windows 11 taskbar is translucent** (below). Machine as LB0 to LB4 (RTX 5080, 2560×1440 at 280 Hz, Windows 11
26300, **96 DPI on both monitors**, debug build, the owner's desktop in use: Wallpaper Engine, Chrome, Discord, the NVIDIA overlay).

### The fidelity rule (`windows_set::skip_reason`, `mirror_thumbs::is_placeholder`, `ThumbSet::lay_out`)

The mirror holds the windows DWM composes on the monitor, and a thumbnail draws what a window's DWM surface holds. Where those differ,
the mirror is wrong. Found on today's desktop, bisected with `LB_THUMB_ONLY` (windows of ours + one class at a time) and dumped with
`describe_detail` for every window that reaches the box that differs (`--test fidelity` prints that dump whenever a pixel differs):

| window | what it is | what DWM does on the screen | what its thumbnail drew | rule |
|---|---|---|---|---|
| `CEF-OSC-WIDGET` "NVIDIA GeForce Overlay", 2560×1440, process `NVIDIA Overlay.exe` | `WS_EX_LAYERED` + `LWA_ALPHA` **alpha 0**, tool window, visible, not cloaked, `WDA_NONE` | nothing | **opaque black** over the whole region (11.2 dB) | **skip a layered window with `LWA_ALPHA` and alpha 0** (it is invisible by definition); a partial alpha is **thumbnailed at that opacity** (`DWM_TNP_OPACITY` = alpha) |
| six 16×16 windows at (0,0): `Tao Thread Event Target` ×2, `Winit Thread Event Target` ×2 (one is ours), `dev.bettermic.app-sic`, `dev.bettercam.app-sic` | `WS_EX_LAYERED` with **per-pixel alpha that was never painted** (`GetLayeredWindowAttributes` fails), `WS_EX_TRANSPARENT`, `WS_EX_NOACTIVATE`, tool windows, visible | nothing (a layered window with no bitmap is not drawn) | DWM's **"no preview" placeholder**: a white-to-grey gradient with a window icon, **200×109 px regardless of the window's size**, drawn at the destination rectangle's origin: **exactly the 210×57 box** of the LB4 open issue (200 + the 10 px of the region left of the monitor, 57 rows) | **hide a thumbnail whose `DwmQueryThumbnailSourceSize` is 200×109 while the window is not about that size** (a window with a real surface reports its own size, less its invisible border) |

Evidence: with only our windows and `Progman` in the mirror the 210×57 box is absent; adding one of the 16×16 windows brings it back
(39 330 pixels = the stage's 27 360, which `LB_THUMB_ONLY` removes, + 11 970 = 210×57). `DwmQueryThumbnailSourceSize` reported
**(200, 109) for every one of them and the true size for every other window** (Chrome (2560, 1392) for a 2576×1408 window, `Progman`
(2560, 1440), the stage (480, 114)). `--test fidelity` after the rule, top bar: **inf dB, max 0**, in 1 of 1 comparison (scale 1 and 2).

* What the rule does **not** need: a class list. `LB_THUMB_SKIP` stays a diagnostic. The two causes above are two properties of a
  window, read from the window itself (the layered attributes) or from DWM's answer for its thumbnail (the source size).
* **Checked and not found on this desktop:** a display affinity (`GetWindowDisplayAffinity` was `WDA_NONE` for every visible window, ours
  included, since nothing here may set one: not testable, no rule added), a cloaked window that is visible (already skipped:
  `TextInputHost`, `ThumbnailDeviceHelperWnd`, `EdgeUiInputTopWndClass` are `DWM_CLOAKED_APP/SHELL`), off-monitor and zero-size windows
  (the rectangle test), owned tool windows that DWM never draws (the owned `SDL_app` windows of `steamwebhelper` are hidden, not visible).
* **Cost.** `DwmQueryThumbnailSourceSize` is about 50 µs for a window with content and **about 1 ms for a placeholder** (DWM makes the
  picture), so it is asked once per window and the answer is remembered (`ThumbSet::placeholders`, forgotten when the window leaves the
  list) and asked again when that window announces itself (any WinEvent for it: `recheck`). The tracker's 5 rebuilds of a start-up cost 7
  to 8 ms in the handler (10 ms before LB2b-1; 38 ms when the query was repeated at every rebuild). A thumbnail is laid out again only
  when its rectangle or layered opacity changed (an unchanged `DwmUpdateThumbnailProperties` would still make DWM produce a mirror frame).
* **Known limit.** A layered window's alpha and a placeholder window's first paint are **not announced by any WinEvent**: a window that goes
  from alpha 0 to 255 (the NVIDIA overlay appearing) stays out of the mirror until the next structural event (show, reorder, foreground
  change), and a placeholder window that starts painting stays hidden until it shows, moves or is uncloaked. The overlay is on screen for
  seconds and a foreground change comes with it, but this is not measured; the product should re-read the alpha of the few layered
  windows over the region on its own events.
* **Partial alpha, verified live** (`LB_STAGE_ALPHA=128`): with the opacity of the thumbnail set from the layered alpha the fidelity test
  gives **inf dB / max 0**; with it left at 255 it gives **20.7 dB / max 102**. So the thumbnail ignores `LWA_ALPHA` and the mirror must
  apply it.

### The remaining gap: a translucent taskbar (the dock)

`--test fidelity --bar dock`: **33.3 dB, max 36 to 37** in every run (LB4 recorded 33.5 dB and called it unexplained; LB2 recorded inf, so
the taskbar must have been solid or hidden then; not checked). **Every difference is in the rows of `Shell_TrayWnd`** (region rows 48 to
110 of 0..110; the 8-row bands above that have 0 pixels over 8 levels, and rows 0..48 are **inf dB, max 0**; in a run where the live
wallpaper moved between the two captures: 59.6 dB, max 7). The Windows 11 taskbar is composed over a **blurred backdrop** with the wallpaper's
colour in it (the clean grab shows a red tint under the red part of the wallpaper); its thumbnail is the window's own surface, a flat
dark grey (35, 35, 35): the thumbnail has no backdrop, and DWM does not apply one to a thumbnail. The mirror and the screen then differ by
the tint, up to 37 levels, in about 1 160 pixels per 8 rows (where the wallpaper is bright). `DwmGetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`
says `DWMSBT_AUTO` for it, so the window does not announce the effect, and a mirror with a redirection bitmap
(`LB_MIRROR_REDIRECT=1`) gives the same. Skipping the taskbar (`LB_THUMB_SKIP=Shell_TrayWnd`) is **worse** (22.5 dB, max 173): the wallpaper
then shows where the screen shows a dark bar. **Not fixed, and not fixable with thumbnails.** For the product, where the Windows taskbar is
hidden and the dock is ours, the gap goes away; any other window composed over a backdrop (Mica, acrylic, blur-behind: a translucent
Terminal, Settings) has the same error under the glass. The doc's gate (>= 40 dB at the dock) is therefore **not met on a desktop with the
taskbar showing**; it is met over the rows without a backdrop window. Owner decision: accept, or hide the taskbar for the dock runs.

### Shadows: the layout and the numbers

* **Layout** (`mirror_thumbs::layout_thumbnail(window, margin, region)`): `rcSource` = `(-m.left, -m.top, w + m.right, h + m.bottom)` (negative,
  past the window), `rcDestination` = the same rectangle in mirror coordinates, 1:1, **no hand clipping** (DWM clips the destination to the
  mirror; a window that sticks out keeps its whole rectangle). `behind()` and the move handler use the grown rectangle, so a window whose
  shadow alone reaches the region joins the list. Z-order is unchanged: a shadow is part of its own window's thumbnail.
* **The margin was too short at the top.** Measured from `GetWindowRect` on a white backdrop (`shadow_reach.rs`, 96 DPI, the outermost pixel
  darker than 255; levels below white at the darkest pixel in brackets):

  | window | left | top | right | bottom |
  |---|---|---|---|---|
  | inactive | 35 (17) | **13 (16)** | 36 (18) | 70 (44) |
  | **active** | 38 (32) | **30 (27)** | 38 (33) | 72 (68) |

  The design note had 37 / 13 / 35 / 69 and said active and inactive are identical. **They are not at the top**: an active window's top
  shadow is 30 px tall and twice as dark. With the note's margin of 16 the first run failed the active `below-topbar` case (clear zone,
  max 4 levels, 601 px, screen rows y 34..36 = 17 to 19 px above the window); the margin is now **48 / 40 / 48 / 88** (headroom 1.26 to
  1.33 over the active reach). `shadow_margin(dpi)` scales each side by `dpi / 96`, rounded up.
* **Shadow acceptance** (`--test shadow`, one run per bar; "px" are the pixels judged in the zone after the baseline exclusion; every
  line below is *inf dB, max difference 0* unless stated):

  | placement | state | clear | shadow strip | corner | invisible border | visible window |
  |---|---|---|---|---|---|---|
  | `left-edge` (top bar) | inactive / active | 88 500 px | 3 792 px | none in the region | 573 px | 17 090 px: 83.8 / 82.7 dB, max 1 |
  | `below-topbar` (top bar) | inactive / active | 94 407 px | 12 739 px | 2 809 px | none (window below the region) | none |
  | `left-edge` (dock) | inactive / active | 29 373 px | 5 546 px | none | 2 707 px | 30 169 px: 89.9 dB, max 1 |
  | `above-dock` (dock) | inactive / active | 24 453 px | **33 143 px** | 6 373 px | 2 690 px | 1 136 px: max 1 (PSNR 77.4 / 73.9 dB, not judged: under 10 000 px) |

  **Negative control**, `LB_SHADOW=0 --bar dock --test shadow --expect fail`: **fails as it must**: `above-dock` shadow strip **29.1 dB (inactive,
  max 35) and 25.0 dB (active, max 54)**, 18 996 and 20 511 px over 2 levels; corner 45.4 dB (max 13) and 41.4 dB (max 22); `left-edge`
  strip 38.0 dB (max 16) and 31.9 dB (max 27). The clear, border and window zones stay exact, so the failure is the shadow and only it.
  The `above-dock` window stands 10 px into the region, so its bottom shadow (up to 68 levels) covers the dock.
* **The baseline exclusion** is needed on the dock: before the test window is shown, 19 000 to 27 000 of 91 242 px already differ from the
  screen (the translucent taskbar and the wallpaper beneath it). Those pixels are left out of the zones (a difference of 1 level or more in
  any of three measurements), so the zones judge what the test window adds. Without it the dock's clear zone failed at 32 dB in every
  placement, with or without shadows (that run is how the taskbar was found). On the top bar the baseline excluded 0 to 13 000 px, all
  wallpaper noise.
* **DPI.** `shadow_margin` scaling and rounding are unit-tested at 96, 120, 144, 192 and 106 DPI (the reach at 96 DPI times the scale,
  rounded up). **No real run at another DPI:** both monitors are 96 DPI and a display scale cannot be changed without disturbing the owner's
  desktop. Whether the shadow really scales linearly with the DPI (DWM draws it from fixed layer assets in DIPs) is [U]; `shadow_reach.rs`
  re-measures it on any machine and prints measured / margin per side (run `--test shadow` at 125 %, 150 % and 200 %).
* **Gates rerun** (top bar, scale 1, GPU path, `--hide cloak`, final build): `drag` end to end **1 / 1 / 2 frames** (p50 / p95 / max, 3.6 / 3.6 / 7.1 ms),
  359 of 359 steps seen; `anim` **1 / 2 / 2** frames; `purity` **PASS**, 0 of 1 626 frames over the baseline; `order` **PASS**, lag
  0 / 1 / 2 frames; `content` **PASS**; `fidelity` top bar **PASS**; `A1`: `WDA_NONE` everywhere, in every run. **`popups` FAILS one of
  its four bars as it did in LB2:** the tooltip opened above the glass and the glass re-raised reaches the source in 4 frames (15.5 to 16 ms;
  bar: 3), the menu in 3, the tooltip below the glass in 0: the cost is the re-raise path, not the thumbnails (LB2: "max 14.3 ms (4 frames)").
* **Cost.** Idle is unchanged by construction (nothing new runs between events; a thumbnail is updated only when its rectangle or opacity
  changed). A5 and A4 were not rerun.

### Not run, or open

* A real run at another DPI (above). The `LB_STAGE_ALPHA` check covers one partial alpha (128), not a fading window. `--test idle` and the
  GPU runs (A4, A5) were not repeated. LB2b-2 to LB2b-5 (animations) are not part of this package.
* The three `--test shadow` placements need two runs (top bar, dock); one bar cannot hold both a window below it and above it.
* **For the design note** (docs not edited here): the margin is **48 / 40 / 48 / 88**, not 48 / 16 / 48 / 88; active and inactive windows
  differ at the top (30 vs 13 px); `Shell_TrayWnd` and every backdrop-composed window cannot be reproduced by a thumbnail; the fidelity
  rule above belongs in the recommendation; the file split is `shadow_margin.rs` (margin, scaling) and `window_detail.rs` (facts) instead
  of everything in `mirror_thumbs.rs`.

## LB2b-2 results (DWM's window animations, measured; the Mica / acrylic gap)

**Verdict.** DWM's window animations are measured at the full 280 Hz compositor rate and fitted: `src/anim_curves.rs` holds them as
data for the animator (LB2b-3, LB2b-4), with a unit test that every curve is monotone and hits its end values. Three results change
the design note: (1) **only windows with a system frame animate** (`WS_OVERLAPPEDWINDOW`, an owned dialog); `WS_POPUP` (with or
without a class drop shadow), `WS_EX_TOOLWINDOW`, layered windows and windows with `DWMWA_TRANSITIONS_FORCEDISABLED` open, close,
hide, minimise and maximise **in one frame**, and their thumbnail goes blank within 5 to 9 ms of a hide or a close; so the
animator must not synthesise an animation for them; (2) **the scale of open, hide and close is about a point, not the window's
centre**: the window rectangle's centre plus a constant offset of about (−63, −31) px; minimise and restore scale about the
window's taskbar button; (3) **maximise and restore-down are one S-curve of about 300 ms** whose steepest part (about 200 px
per frame) is at about 130 ms, not a 120 ms acceleration. **Mica and Mica Alt are not a gap** (a Mica window's thumbnail is exact);
**acrylic is** (8.8 to 9.2 dB), as is the Windows taskbar (33.3 dB). Snap and the settings matrix were not measured (below).

Machine as LB0 to LB4 (RTX 5080, 2560×1440 at 280 Hz = 3.57 ms per frame, **96 DPI**, Windows 11 26300, light theme, debug build, the
owner's desktop in use, the Windows taskbar visible at the bottom, translucent). Settings read, never changed:
`SPI_GETANIMATION.iMinAnimate = 1`, `SPI_GETCLIENTAREAANIMATION = 1` (printed by every run and in the header of every CSV).

### What was measured, and how

`--test anim-measure` (`selftest/anim_measure.rs`, `anim_report.rs`; `anim_actor.rs`, `anim_trace.rs`, `anim_fit.rs`, `anim_hook.rs`, `watch::LineWatcher`):

* A white stage window covers the work area (flat backdrop, transitions off for the stage and the thumbnail host). One test window per
  run, on its own thread, client area one flat red (204, 0, 0), 480×320 at (640, 300); it goes through **open, hide, re-show,
  minimise, restore, maximise, restore-down, close**, each a Win32 call made on the window's thread with the clock taken before and
  after (`SW_SHOWNOACTIVATE`, `SW_HIDE`, `SW_SHOWMINNOACTIVE` (not `SW_MINIMIZE`: that activates the next window in the z-order,
  which is a window of the person using the desktop), `SW_SHOWNOACTIVATE` on the minimised window, `SW_MAXIMIZE`, `SW_RESTORE`,
  `DestroyWindow`). The glass is cloaked; the source is the snapshot (nothing here needs a mirror).
* A monitor capture at the compositor rate (`MinUpdateInterval` 1 ms, 8 buffers) keeps **a grid of one-pixel rows and columns** of every
  frame from the call on (24 px apart around the window, 40 px over the band the window flies through, 56 px over the work area for
  maximise; 12 px near the taskbar button once a run has found it). The handler only copies (a debug build cannot scan a frame at 280
  Hz); `anim_trace.rs` then finds, per frame, the window's four edges and its opacity. A pixel's *chroma* ((R−G + R−B)/2) is 0 for the
  white stage, the grey shadow, the grey title bar and a grey taskbar, and `opacity × 204` for the window, so the shadow is not part
  of the box; an edge is where the opacity crosses half of the window's own level, interpolated between two pixel centres (sub-pixel
  for scaled, soft edges). Control, in every kind's first run: the static window is measured at **0.00 px** on all four edges, opacity
  1.000, and so is its thumbnail (`[pass] control (...)`). Unit tests drive the same code with synthetic frames (sub-pixel edges to
  0.1 px, partial opacity, clipped edges, a mixed grid).
* **Frames per run:** 124 to 127 for a 450 ms recording of an open (every compositor frame that changed), 200 to 276 for the longer
  ones; the pool hands the same frame twice now and then (dropped), and a one-frame gap shows up once in a while (7.1 ms seen).
  Frames come only when the screen changes, so a still screen gives none.
* **Thumbnails:** a second white window holds **one DWM thumbnail of the test window** (the whole window rectangle, 1:1, registered
  before the window is first shown), analysed in the same frames: when it first draws, whether it fades or scales, how long it keeps
  drawing after a hide, a minimise, a close. Hidden during maximise and restore-down (it would be in the way).
* **WinEvents:** `anim_hook.rs` records the raw events of the test window (a hook of its own: `windows_set::WinEventWatcher` drops an
  event of a window that is gone, see "LB2b-3 needs to know").
* **Fits:** per signal (opacity, scale, the translation of the window rectangle, or the four edges) a start, an end, a delay, a duration
  and one cubic Bezier (Nelder-Mead, control points in the unit square so the curve is monotone), pooled over the runs after lining
  the runs up on their own half-way time (the start of the animation varies by one to two frames from run to run; reported as the
  spread of the crossing times). rms is against the aligned samples (the unaligned one, which includes the start jitter, is in
  `out/anim-curves-*.txt`).

```
cargo build -p live-backdrop
target\debug\live-backdrop.exe --test anim-measure --anim-kinds framed --anim-runs 10        # about 3 min, windows on the desktop
target\debug\live-backdrop.exe --test anim-measure --anim-kinds popup,popup-shadow,tool,dialog,layered,no-transitions --anim-other-runs 3
target\debug\live-backdrop.exe --source mirror-thumbs --hide cloak --test mica               # the Mica / acrylic measurement
```

Options: `--anim-kinds`, `--anim-events`, `--anim-runs` (framed, default 10), `--anim-other-runs` (default 3), `--anim-at X,Y`,
`--anim-size W,H`. Output in `out/` (not tracked): `anim-<event>-<kind>.csv` (one row per frame of every run: time after the call,
edges, opacity, and the same for the thumbnail), `anim-curves-<kinds>.txt` (every fit and its spread), `anim_curves.generated.rs`
(the framed fits as constants). Each run also holds the stored curves against itself (`stored curve ... matches this run`, the delay
to the WinEvent, the anchor, the thumbnail's life, and `window kind ... animates as stored`): a Windows build or a setting that changes
the animations fails there.

### The curves (framed window, 10 runs; times in ms after the Win32 call)

Half-way is the time the signal is half-way from its start to its end: mean ± sd [min..max] over the 10 runs, **the spread of
DWM's start relative to the call**. Open, hide and close fit within the doc's bar (≤ 1 px, ≤ 0.02 opacity); the others are measured
against 1.5 % of their travel (the checks print both).

| event | signal | from → to | delay | duration | `cubic-bezier` | rms | half-way, mean ± sd [min..max] |
|---|---|---|---|---|---|---|---|
| open | opacity | 0 → 1 | 8.6 | 75.8 | (0.01, 0.11, 0.26, 0.33) | 0.011 (unaligned 0.020) | 42.7 ± 4.2 [32.1..48.4] |
| open | scale | 0.815 → 1 | 0 | 234.0 | (0.11, 0.72, 0.52, 0.97) | 0.0004 = 0.2 px (unaligned 1.2 px) | 37.4 ± 4.0 [27.3..42.8] |
| hide | opacity | 1 → 0 | 5.4 | 143.0 | (0.00, 0.05, 1.00, 0.93) | 0.0027 | 77.7 ± 2.0 [74.7..81.6] |
| hide | scale | 1 → 0.950 | 8.0 | 84.3 | (0.00, 0.12, 1.00, 0.35) | 0.0006 = 0.3 px | 72.3 ± 2.0 [69.3..75.7] |
| close | opacity | 1 → 0 | 6.5 | 142.0 | (0.00, 0.07, 1.00, 0.94) | 0.0060 | 74.1 ± 5.6 [65.4..82.1] |
| close | scale | 1 → 0.950 | 5.2 | 85.7 | (0.79, 0.46, 1.00, 0.58) | 0.0007 = 0.3 px | 68.4 ± 5.3 [60.1..75.5] |
| re-show | none | the window is there in one frame, 10 to 14 ms after the call | | | | | |
| minimize | scale | 1 → 0.056 (extrapolated) | 6.8 | 167.4 | (0.80, 0.00, 0.96, 0.68) | 0.0046 = 2.2 px | 150.8 ± 0.5 [149.6..151.3] |
| restore | scale | 0.156 → 1 | 9.8 | 172.7 | (0.02, 0.00, 0.08, 1.00) | 0.0026 = 1.2 px | 37.8 ± 1.8 [35.8..40.7] |
| maximize | `right` edge, 1120 → 2560 px | progress 0 → 1 | 13.7 | 276.5 | (0.80, 0.04, 0.00, 0.96) | 6.4 px of 1440 (unaligned 35 px) | 129.9 ± 4.1 [121.9..135.0] |
| restore-down | `right` edge, 2560 → 1120 px | progress 0 → 1 | 15.5 | 277.6 | (0.80, 0.03, 0.00, 0.97) | 6.1 px of 1440 (unaligned 53 px) | 129.9 ± 6.1 [119.3..136.5] |

Other numbers behind the table (framed, 10 runs, mean ± sd):

| event | first visible frame | WinEvent after the call | the call took | other |
|---|---|---|---|---|
| open | 13.0 ± 1.7 ms (opacity 0.07, scale 0.84), 18.9 frames mid-fade | 1.3 ± 0.1 ms (`Show`) | 2.1 ms | opacity ≥ 0.98 at about 84 ms; scale reaches 90 % of its way at 135 ± 4 ms |
| hide | the window is on screen from the call; 37.3 frames mid-fade | 0.6 ± 0.1 ms (`Hide`) | 1.1 ms | gone at about 148 ms; the scale animation ends at about 92 ms |
| re-show | 14.1 ± 4.1 ms, full opacity, full size | 1.4 ± 0.1 ms (`Show`) | 2.2 ms | no frame between 5 % and 95 % opacity in any run |
| minimize | the window is on screen from the call | 2.1 ± 0.1 ms (`MinimizeStart`) | 1.9 ms | **no fade**; the window vanishes in one frame at 172.2 ms (opacity step half-way at 173.6 ± 1.4 ms) |
| restore | 12.6 ± 2.0 ms, full opacity, scale 0.16 | 1.7 ± 0.2 ms (`MinimizeEnd`) | 1.5 ms | no fade; 90 % of the way at 105.4 ± 1.8 ms |
| maximize | the window is on screen from the call | 5.5 ± 2.4 ms (`LocationChange`) | 5.5 ms | 10 % of the travel at 95.6 ± 3.9 ms, 90 % at 180.6 ± 4.1 ms |
| restore-down | the window is on screen from the call | 2.8 ± 0.9 ms (`LocationChange`) | 2.8 ms | 10 % at 95.6 ± 6.0 ms, 90 % at 180.6 ± 6.1 ms |
| close | the window is on screen from the call; 36.8 frames mid-fade | 1.5 ± 0.1 ms (`Destroy`) | 3.6 ms | gone at about 148 ms |

**The scale anchor.** A window's scale is about a fixed point `P`, so its centre also moves. Measured per run as
`P = c_window + translation / (1 − scale)` (translation of the window rectangle's centre, from the client box and the window rectangle):

| event | `P` (px), mean ± sd over the 10 runs | meaning |
|---|---|---|
| open | **(−63.8 ± 0.10, −32.0 ± 0.13) from the centre of `GetWindowRect`** | start scale 0.815 to 0.866, translation (−9.5, −4.7) px at the start |
| hide, close | **(−62.7 ± 0.13 / 0.20, −30.6 ± 0.06 / 0.07) from the centre of `GetWindowRect`** | end scale 0.950, translation (−3.1, −1.5) px at the end |
| minimize | absolute **(1390.2 ± 0.15, 1391.5 ± 0.29)** | the window's taskbar button (x its centre, y the top of the taskbar = the bottom of the work area) |
| restore | absolute (1390.2 ± 0.22, 1391.7 ± 0.20) | the same point |

The offset from the window centre was checked at three more placements and sizes (`--anim-at 300,200`, `900,600`, `200,700 --anim-size
300,200`): (−64.0, −31.6), (−63.9, −31.6) and (−64.0, −31.4): **constant, independent of position and size** (a fourth placement, a
800×500 window, overlapped the thumbnail host and was discarded). At 96 DPI only: whether it scales with the DPI is not measured.
Hide and close are the same animation within noise (the dialog too: open opacity 78 ms, close 142 ms).

**Minimise with the taskbar visible.** The window shrinks about the taskbar button with an accelerating curve and is gone at 172 ms
at a scale of about 0.1 (the scale was followed down to 0.14, a window 67 px wide; the end value 0.056 is the fit's, extrapolated).
With the Windows taskbar hidden: **not measured** (hiding it would change the shell). Restore mirrors it: the window is on screen
10 to 14 ms after the call at scale 0.16, full opacity, and decelerates into its place (half-way at 38 ms, 90 % at 105 ms).

**Maximise and restore-down.** The edges of the client area follow one curve, `(0.80, 0.04, 0.00, 0.96)` over about 280 ms: **nothing
visible changes for the first 95 ms** (the window is 10 % of the way at 96 ms), then 80 % of the travel happens in 85 ms, and the
steepest frame moves the right edge by **207 ± 53 px (maximise) and 202 ± 35 px (restore-down) in one 3.6 ms frame at 130 ms**.
The curve is the same going back. Left, right and bottom follow it (rms 2.9, 6.4, 3.4 px of 640, 1440 and 772 px of travel); the top
edge of the *client area* does not (delay 91 ms, duration 159 ms, rms 3.8 px of 277 px): the title bar's picture changes under it. A
single Bezier does not follow a start that slow and a middle that steep: the aligned residual is 6 px, the unaligned one 35 to 53 px
(the start jitter of a frame or two times a slope of 7 % per ms). Whether DWM swaps the window's picture for the new one at the
steepest frame (the doc's "jump") cannot be told from the client box (its top edge jumped by 46 px in one frame at 107 ms in a run
looked at by hand); the animator should interpolate the window rectangle's four edges on this curve.

### Window kinds (the matrix; runs: framed 10, the others 3)

What DWM did on screen per event, and the thumbnail (`drawn` = still drawn when the recording ended: 2.5 s after a hide, 1.5 s after a
minimise, 0.9 s after a restore; `blank N ms` = the time after the call at which it went blank, an upper bound when it was gone in the
first captured frame):

| kind | open | hide | re-show | minimize | restore | maximize | restore-down | close |
|---|---|---|---|---|---|---|---|---|
| **framed** `WS_OVERLAPPEDWINDOW` | fade+scale [drawn] | fade+scale [drawn] | none [drawn] | scale [drawn] | scale [drawn] | morph | morph | fade+scale [**blank 174 ms**] |
| **dialog** (owned, `WS_CAPTION`, `WS_EX_DLGMODALFRAME`) | fade+scale [drawn] | fade+scale [drawn] | none [drawn] | scale [drawn] | scale [drawn] | morph | morph | fade+scale [blank 170 ms] |
| popup (`WS_POPUP`) | none [drawn] | none [blank 5 ms] | none [drawn] | none [drawn] | none [drawn] | none | none | none [blank 7 ms] |
| popup with `CS_DROPSHADOW` | none [drawn] | none [blank 9 ms] | none [drawn] | none [drawn] | none [drawn] | none | none | none [blank 7 ms] |
| tool (`WS_OVERLAPPEDWINDOW \| WS_EX_TOOLWINDOW`) | none [drawn] | none [blank 7 ms] | none [drawn] | none [drawn] | none [drawn] | none | none | none [blank 7 ms] |
| layered (`LWA_ALPHA` 255) | none [drawn] | none [blank 9 ms] | none [drawn] | none [drawn] | none [drawn] | none | none | none [blank 9 ms] |
| `DWMWA_TRANSITIONS_FORCEDISABLED` | none [drawn] | none [blank 7 ms] | none [drawn] | none [drawn] | none [drawn] | none | none | none [blank 6 ms] |

"none" means a window that appears, vanishes or jumps to its new rectangle in one frame (a maximise of those windows is 3 frames).
The doc's open question 3 (windows whose app disabled DWM transitions) is answered for that window kind: **they do not animate, and
neither do tool, popup and layered windows**. `anim_curves::kind_is_animated` is that table (`framed`, `dialog`); every run checks it.
Not measured: other styles of frame (`WS_CAPTION` only, `WS_POPUP | WS_THICKFRAME`), `WS_EX_NOACTIVATE` windows with a frame, apps that
start cloaked or paint late (Chromium), the virtual-desktop slide, Win+D, Task View, and **snap** (the keyboard shortcut is the only
way to start it without the mouse, and Win+Left acts on whatever window is in the foreground, which on a desktop in use is not
necessarily the test window: "not measured"; it can be tried by hand with `--anim-events maximize` standing in for the same
resize morph; the explorer-thread heuristic of the design note stays untested).

### Thumbnail lifetimes (the point of the "ghost" design)

| window | after a hide | after a minimise | after a close |
|---|---|---|---|
| framed, dialog (animated) | **stays drawn, with the last content, for as long as the window is hidden** (still drawn when the recording ended at 2.5 s; re-show: drawn) | **stays drawn** (1.5 s) | **blank at 173.9 ± 5.4 ms** [164.4..180.3] (n = 10), i.e. about 26 ms after the fade ends (148 ms); the dialog 170 ms |
| popup, popup with drop shadow, tool, layered, transitions disabled | **blank within 5 to 9 ms** (gone in the first or second frame after the call) | stays drawn | blank within 6 to 9 ms |

So the doc's "thumbnails keep drawing hidden and minimised windows" holds **only for windows DWM animates**. For the others the window
and its thumbnail vanish together, which is also what the screen shows: nothing to synthesise. The thumbnail never fades or scales
during any animation (no frame between 5 % and 95 % opacity, no size change, in any run) and **appears in the same compositor frame as
the window's first visible frame** when the window is new (open: 12.6 ± 1.1 ms against the window's 13.0 ± 1.7 ms), not before it (the
design note's probe: 15 ms before); after a re-show or a restore it was drawn all along. The thumbnail host was an on-screen window here, the mirror is cloaked; DWM's
lifetime of a thumbnail is a property of the source window, but this is not re-measured through the mirror.

### LB2b-3 needs to know

* **The hook.** `EVENT_OBJECT_DESTROY` reaches a hook thread **1.5 ms** after `DestroyWindow` and `EVENT_OBJECT_HIDE` 0.6 ms after
  `SW_HIDE` (`anim_hook.rs`, raw events). `windows_set::on_win_event` filters with `is_top_level` (`GetAncestor`), which fails for a
  window that has been destroyed by the time an out-of-context callback runs: by reading the code, **a `Destroy` of a window never
  reaches the tracker's handler** (not run). The tracker must remember the windows of its set and take the `Destroy` of one of them
  without that test (an ordinary child window's destroy is why the test is there).
* **Clock.** The animator starts from the hook, `call_to_hook_ms` after the call (0.6 to 2.8 ms, 5.5 ms ± 2.4 for the first
  `LocationChange` of a maximise): `EventCurves::call_to_hook_ms`.
* **Start jitter.** The start of one animation relative to the call varies by ±4 ms (one to two frames, sd 2 to 6 ms, the table); the
  animator cannot know it. It is the floor of the fidelity test's timing error (the acceptance bar of the design note, ≥ 36 dB and
  max ≤ 12 levels blurred, stands on the open and close curves; maximise and restore-down at 7 % of the travel per ms are the risk).
* **Opacity and scale are different animations.** Open: the fade ends at 84 ms and the scale at 234 ms. Hide and close: the fade ends at
  148 ms, the scale (to 0.95) at 92 ms. Minimise and restore have no fade at all; the window just disappears at 172 ms.
* A window that is **not in the animated kinds** gets no synthesised animation (`kind_is_animated`; the tracker can read the style and
  the extended style, `DWMWA_TRANSITIONS_FORCEDISABLED` is set-only and cannot be read, the doc's risk 3: those windows' thumbnail goes
  blank within 9 ms, which is the one visible sign).

### Mica and acrylic (`--source mirror-thumbs --test mica`)

A framed window of ours with `DWMWA_SYSTEMBACKDROP_TYPE` set, at the top edge of the monitor under the top bar, the material on the
title bar only or on the whole window (`DwmExtendFrameIntoClientArea` with margins of −1, black client); the mirror frame of the same
compositor frame as a clean monitor grab (the 386×31 px title bar and the 386×16 px of the interior that lie in the 2580×57 px region;
the best of three measurements):

| window | title bar: PSNR, max, mean RGB mirror / screen | interior |
|---|---|---|
| no material (control), inactive / active | 81.4 / 80.5 dB, max 1, (244, 246, 245) / (240, 242, 241), both equal | inf dB |
| **Mica**, title bar only | **80.5 dB**, max 1, (230, 229, 235) / (230, 229, 235) | inf |
| **Mica Alt**, title bar only | **80.5 dB**, max 1, (208, 204, 222) / (208, 204, 222) | inf |
| **acrylic**, title bar only | **9.2 dB**, max 176, 11 158 of 11 966 px over 8 levels, **(101, 100, 100) / (166, 165, 161)** | inf |
| **Mica**, whole window | 80.5 dB, max 1 | **inf dB** (243, 241, 248) / (243, 241, 248) |
| **Mica Alt**, whole window | 80.5 dB, max 1 | **inf dB** (219, 214, 233) / (219, 214, 233) |
| **acrylic**, whole window | **9.2 dB**, max 176 | **8.8 dB**, max 176, 6 144 px over 8 levels, (102, 102, 102) / (172, 171, 169) |

Inactive and active windows gave the same numbers for every material. **Mica is not a gap**: DWM puts it in the window's own visual
(it is the blurred wallpaper, not what is behind the window), so the thumbnail carries it; the mirror matches the screen to 1 level.
**Acrylic is**: it is composed at screen time over what is behind the window, a thumbnail carries only the window's surface, and the
mirror shows a dark grey (101, 100, 100) where the screen shows a light blurred one (166, 165, 161). That is the same gap as the
Windows taskbar (dock **33.3 dB**, LB2b-1) and the same cause. LB2b-1's sentence "any other window composed over a backdrop (Mica,
acrylic, blur-behind) has the same error under the glass" is **right for acrylic (blur-behind was not measured) and wrong for Mica**.
A window that uses acrylic leaves a wrong area under the bar the size of its overlap; the product can skip such a window or accept
it (`DWMWA_SYSTEMBACKDROP_TYPE` is set-only, so the cheap sign is the thumbnail's mean colour against the screen). Only windows
of ours were measured; another program's Mica or acrylic window was not.

### Checks

* `cargo test -p live-backdrop`: **128 tests pass** (new: `anim_trace` 9, `anim_fit` 9, `anim_curves` 5, `anim_report` 7, `anim_actor` 3,
  `anim_hook` 2, `anim_measure` 5, `mica` 2, `cli` 2). `cargo clippy -p live-backdrop --all-targets`: clean. Never `--release`.
* A1: `WDA_NONE` for the glass, its input window, the stages, every test window, the dialog's hidden owner and the mirror, at start, running
  and exit, in every run.
* Final runs, after the stored curves were written: framed 4 runs together with dialog, popup and tool 2 runs each, and framed 4 runs
  of maximise and restore-down: `RESULT ... PASS`, every check passes: the fit bars, `stored curve ... matches this run` (the time the
  run's fitted curve is half-way against the stored curve's, within 6 ms: open 45.0 / 42.8 ms, hide 79.5 / 78.2, close 77.5 / 77.0,
  minimise 150.8 / 150.2, restore 36.8 / 38.0, maximise 131.0 / 131.2, restore-down 131.2 / 133.5), the call-to-WinEvent delays, the
  scale anchors, the vanishing time of a minimised window, the thumbnail's life after a close (173.9 stored, 174.6 measured), and
  `window kind ... animates as stored` for framed, dialog, popup and tool.
* The 10-run framed run (the table): open, hide and close meet the doc's bars (1 px, 0.02 opacity); minimise, restore, maximise and
  restore-down have an rms of 1.2 to 6.4 px (the table) and fail the 1 px bar, so the test judges them against 1.5 % of their travel.
### Not run, or open

* **Snap** (above), **the settings matrix** (the owner toggles "Animation effects" and "Animate windows when minimizing and
  maximizing" by hand and runs `--test anim-measure` again; the header of each CSV and the first lines of the run say which values were
  read; rename `out/` between settings, the files are not named after them), **minimise with the Windows taskbar hidden**, other DPI
  (the anchor's offset in pixels is at 96 DPI), the dock bar and the second monitor, a window that opens activated (`SW_SHOW`:
  the shadow and the frame differ; not the scale or the fade as far as this goes), a **release build**.
* Shadows during the animations: whether the window's shadow scales with the window (the animator draws the thumbnail grown by the
  shadow margin, about the same anchor) was not measured; a shadow-grown thumbnail scaled by DWM's own transform would have to be
  compared with the screen (LB2b-3's acceptance test does it).
* Measured with a **flat red client**: a window whose content is not flat is the same animation (the picture is scaled), except at
  maximise and restore-down, where the client area is the picture that is swapped.

### For the design note (docs not edited here)

* LB2b-1: the margin is **48 / 40 / 48 / 88** (the active top shadow reaches 30 px, the inactive one 13); the code is in
  `shadow_margin.rs` and `window_detail.rs`, not in `mirror_thumbs.rs`; Mica is not a gap (above), the taskbar and acrylic are.
* The animation table of "DWM's window animations [P, coarse]", row by row, as measured at 280 Hz:
  open: first visible 13.0 ms [P: ≤ 17 ✓], opacity ≈ linear 84 ms [✓], **scale 0.82 to 0.84 at the first frame, settled (90 %) at 135 ms and
  ending at about 234 ms** [P: 0.89 → 1 in 215 ms], **the thumbnail appears in the same frame as the window, not 15 ms before**;
  re-show none [✓]; hide / close: fade 148 ms [✓], scale to **0.950 by 92 ms** [P: 0.945 at 100 ms ✓], thumbnail: hide ≥ 2.5 s [✓],
  close **173.9 ms**, 26 ms after the fade [✓ about 20]; minimise: no fade [✓], **pure scale about the taskbar button (1390, 1392)
  to about 0.1 over 172 ms, then gone** [P: end out of view]; restore: **on screen at 10 ms at scale 0.16, 90 % at 105 ms** [P: enters at
  70 ms]; maximise: **about 280 ms, nothing for 95 ms, 207 px in one frame at 130 ms** [P: 120 ms, accelerating, a jump at the end];
  restore-down: the same curve backwards [P: held 140 ms, shrinks in 150 ms]; snap: not measured.
* The design's `Transform { scale, centre, offset }`: **scale about `P` = the window rectangle's centre + (−64, −31) px** (open, hide,
  close; the offset does not depend on the window's size or position, 96 DPI) and about the taskbar button (minimise, restore).
* **Only framed windows and dialogs animate** (above): the animator's "Start" column applies to them alone; the thumbnail of a window
  that does not animate must not be kept after its hide or close (it goes blank within 9 ms by itself).
* "Settings": the animations of a frame are the only ones; with `iMinAnimate = 1` and `SPI_GETCLIENTAREAANIMATION = 1` all of the
  above; the matrix of the work package is open.
* Files of the work package: `src/anim_actor.rs`, `anim_trace.rs`, `anim_fit.rs`, `anim_hook.rs`, `anim_curves.rs`,
  `selftest/anim_measure.rs`, `anim_report.rs`, `mica.rs`; `watch.rs` (`LineWatcher`), `sys/capture.rs` (`LineProbe`), `sys/win.rs`
  (`AnimationSettings`, `work_area`), `stage.rs` (`Content::Black`), `snapshot.rs` (`Grabbed::read_lines`).

## LB2b-3 results (the animator: open, hide, close)

Files: `anim.rs` (poses from the LB2b-2 curves, the edge-exact layout `Pose::fit`), `anim_clock.rs` (the clock thread, parked
while nothing animates), `anim_settings.rs`, `thumb_tracker.rs` (the WinEvent handler: starts, ends and holds the animations),
`mirror_thumbs.rs` (`ThumbSet` lays thumbnails out with a pose), `selftest/anim.rs` and `anim_compare.rs` (the gate). The
tracker plays an animation for the first show of a framed window or dialog (open), for its hide and for its destroy (close);
the leaving window's thumbnail stays registered in its old z slot until the fade is over. Popups, tool windows, layered
windows and re-shows get none. The tick rate is the glass's 60 fps cap.

### The gate (`--test anim --anim-events open,hide,close`), the run that counts

Run on the **secondary monitor** (2560×1440 at (-2560, 0), **240 Hz**, frame 4.17 ms) with `--monitor secondary --bar dock`, the
shipped **60 fps cap** (the test now defaults to 60, not 0), flat white backdrop, glass cloaked, debug build, idle process
priority, a game running on the primary monitor:

```
live-backdrop --source mirror-thumbs --monitor secondary --bar dock --test anim --anim-events open,hide,close
```

`--monitor secondary` puts the glass, mirror, stage and every test window on the second monitor and refuses to start when
there is none; `--list-monitors` prints both and exits without a window. The **dock** bar, not the top bar: the top bar's
region is the monitor's whole width plus its margin, which reaches onto the primary monitor (the secondary is to its left).
Keyboard focus was unchanged before and after (`0x141B58`). Nothing in the test sends input.

| kind, event | runs | blurred PSNR min / median / max | max level after the blur (bar ≤ 12) | pop-in (bar ≤ 0.15) |
|---|---|---|---|---|
| framed, open | 10 | 43.0 / 53.4 / 67.6 dB | **8.4** | 0.01 |
| framed, hide | 10 | 42.8 / 55.6 / inf dB | **9.4** | 0.01 |
| framed, close | 10 | 44.1 / 52.9 / inf dB | **8.3** | 0.01 |
| dialog, open | 3 | 44.6 / 54.9 / 69.8 dB | 6.8 | 0.02 |
| dialog, hide | 3 | 46.2 / 55.4 / inf dB | 7.0 | 0.01 |
| dialog, close | 3 | 47.3 / 54.5 / inf dB | 6.7 | 0.00 |
| popup, tool (open, hide, close) | 3 each | exact: worst raw difference 0 (popup), 1 (tool) | no animation started | |

Bars: every frame ≥ 36 dB and ≤ 12 levels, median ≥ 42 dB. **PASS.** Idle: 0 clock wake-ups and 0 mirror frames in 3 s.
`WM_SETTINGCHANGE` reads the settings for `SPI_SETANIMATION` only. 20 open/close cycles: 40 animations, tracker thread
**1.19 ms CPU per animation**, clock thread 0.84 ms (debug build; the target of 1 ms is not met by the tracker in a debug build and
was not measured in a release build), registered thumbnails 1 before and 1 after, clock parked afterwards.
**Negative control** (`LB_ANIM=0 ... --expect fail`, framed and dialog, 5 and 3 runs): FAIL as it must, worst frame 174.7
levels, PSNR down to 12.9 dB, pop-in 0.87, exit code 0.

### Calibration (the lead and the per-kind trims)

The poses are evaluated `DEFAULT_LEAD_FRAMES` (1.5) compositor frames after the clock's tick plus a trim per kind
(`Kind::lead_trim_frames`), found from the paired offsets of `anim_compare` (how many mirror frames were closest to the screen's
state one frame earlier, the same, one frame later). They were found at 280 Hz uncapped (open 0.75, hide 0.25, close -0.25) and
**again for the shipped setting, the 60 fps cap on the 240 Hz monitor: open 0.0, hide -0.1, close -0.25.** Offsets -1/0/+1
(framed, 16 runs): open 0.75: 13/50/78 (ten runs), 0.25: 28/97/100, 0.0: 30/119/60; hide 0.0: 10/124/35, -0.15: 13/150/9. Worst
frame at the first trims (10 runs): open 13.0, hide 7.4, close 8.4; at 0.25 and 0.0, open 7.9 and 8.0 over 16 runs. The trims
are in frames, but the 280 and 240 Hz calibrations differ (and the tick interval changed from 3.6 ms to 16.7 ms), so whether the
difference is frames or milliseconds is still not known; both monitors have a different frame length, so it was not separated.
**Settled 2026-12-05** (`docs/live-backdrop.md`, "Anim gate failure at 280 Hz"): on the primary monitor, switched between 240 and 280 Hz, the best lead is about -1 frame at both rates
against +1.5 here, so the shift is the setup of the session, not the frame length.

### The open miss (open 16 to 24 levels, uncapped at 280 Hz, top bar on the primary monitor)

Not reproduced with the 60 fps cap on the dock on the secondary monitor, so the top-bar numbers are the only ones of that
failure. What was checked here: the worst frames of an open do **not** fall in the first 30 ms. In the one run that went over the
bar (13.0 and 12.8 levels, trim 0.75) the frames were at 47.9 and 65.8 ms, the middle of the scale curve; the frames before 30 ms
peak at 7.9 and the frames after 100 ms at 7.6. The one try of snapping `t0` to the compositor frame grid
(`DwmGetCompositionTimingInfo`: `qpcVBlank` plus a whole number of `qpcRefreshPeriod`s, Open only, 20 runs) moved the offsets to
55/200/6 (the mirror a frame late: a snap up adds half a frame on average) and the max stayed at 13.1; it was removed. DWM's start
is tied to the frame phase for an open (correlation +0.58, slope +0.76 ms per ms over 10 runs; a dialog +0.67 and +0.83) and not
for a hide or close (+0.08 and -0.13), which is a floor of about one frame on an open that the trim cannot remove. **The bar on the primary monitor with the
top bar (the region reaching the screen's top) was not run: it needs the primary monitor.** The owner decides whether the
bar (12 levels) stays for an open.

### Fixes from the review

* A rebuild that would unregister and register again the thumbnail of a **leaving** window (closing the foreground window
  activates the next one and reorders the windows under it) is held back (`ThumbTracker::dirty`) until the last exit animation
  is over: DWM refuses a destroyed window and the fade used to vanish. Pure test: `drops_leaving` and `deferred_rebuild_due`. While
  it is held back a window that opens or moves shows when the fades are over (at most 150 ms). **The desktop case (close an
  activated window) was not run: it needs activation.**
* The event's time `t0` is taken at the first line of the hook callback (`Event::Window { at }`), not when the handler runs.
* `anim_clock.rs` looks `DCompositionWaitForCompositorClock` up with `GetProcAddress` (no import that stops the program on a
  build without it; the clock then ticks on timeouts). The monitor is looked up again before a failed screen grab is retried.
  `Animator::expire` and the per-tick monitor query allocate nothing when no animation ends. `seen` is rebuilt on resume; a hide
  that a destroy turns into a close is counted as a close.
* Removed: `LB_ANIM_DUMP`, `LB_ANIM_TRACE`, `LB_ANIM_LEAD`, `LB_ANIM_DELAY` and `Animator::describe`.
* `Pose::fit` lets the far end of the source move inwards by up to 20 px (the start by 10, the length by 10): the bottom margin
  (88 px, shadow reach 72) loses 4 px of a shadow below one level. A clamp to 10 px raised the worst edge error from 0.2 to
  0.3 px, so it was not applied.

### Not run, or open

* **App cloaks** (`DWM_CLOAKED_APP`, a window that hides itself with `DWMWA_CLOAK`, Chromium): the design table counts them
  as a hide; the tracker does not (a cloak is a rebuild, the thumbnail goes at once). DWM's behaviour for a cloak was not
  measured, so no fade is invented for it. A gap, small for the bar.
* Needs the owner (activation, input or the primary monitor): `--test idle` (it moves the mouse), closing an **activated** (foreground)
  window behind the bar (the case of the held-back rebuild), the top bar on the primary monitor, and the LB2 regression gates
  (`order`, `popups`, `cadence`, `content`, `fidelity`, `shadow`, `purity`, A1, A3 to A6): none was re-run, only the animation
  gate and its own idle and cost checks.

## LB2b-4 results (the animator: minimise, restore, maximise, restore-down)

**Verdict: built, and the acceptance gate FAILS for all four events.** Minimise and restore are close in the median (51.6 and
50.6 dB blurred, bar 42) but about 45 % of their frames are over the 12-level bar and the worst ones (175 levels) are the frames
where the window vanishes or appears; maximise and restore-down miss the median too (38.4 and 37.4 dB) and 61 and 75 % of their
frames are over. The negative control fails as it must. Snap was not built (it needs the keyboard, see the end).

What was built (`anim.rs`, `anim_curves.rs`, `thumb_tracker.rs`, `mirror_thumbs.rs` unchanged in shape; `selftest/anim.rs`,
`anim_compare.rs`, `anim_actor.rs`):

* `anim::Kind` has `Minimize`, `Restore`, `Maximize`, `RestoreDown`. A minimise is an exit (its thumbnail stays registered in its
  old slot while the window is iconic, then goes at 172.2 ms, `vanishes_ms`); a restore shows nothing until 7 ms after the call
  (`appears_ms`, DWM's first frame is at 12.6 ms) and then grows from the button with no fade; both scale about the button.
* Maximise and restore-down are a **morph**: `Pose::frame` is the window's visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`)
  interpolated from the old frame to the new one on a **table** of the progress (`anim_curves::MAXIMIZE_TABLE`,
  `RESTORE_DOWN_TABLE`: median of 4 runs of the LB2b-2 CSVs, each lined up on its half-way time, sampled every 6 ms and every 2 ms in
  the knee at 100 to 150 ms). One Bezier does not follow it (6 px rms; the table keeps the 10 % at 96 ms and the 207 px frame).
  The thumbnail's source is the visible frame (`Pose::crop` cuts the 7 to 8 px invisible border: stretched with the window it
  would be 30 px thick), without the shadow margin (DWM shows none during the morph), and always holds the whole window.
* Events: `EVENT_SYSTEM_MINIMIZESTART` and `MINIMIZEEND`; for maximise and restore-down a location change of a window whose
  `IsZoomed` differs from the stored one, outside a move or size loop (a window dragged out of maximised gets no morph). The old
  frame is the last one seen (`rects`, `visibles`). A rebuild between the structural events of the call and the location change keeps
  the old rectangle of such a window (the list would show the new one a frame early: it had been the 175 and 255 level frames at
  maximise). **The minimise is announced after the window is already iconic**, so the first rebuild notices a registered window
  that is iconic and not in the list and starts the animation there; `MINIMIZESTART` then moves its start (`Animator::retime`).
* **The minimise target.** `RegisterShellHookWindow` was tried (a hidden window of ours, `HSHELL_GETMINRECT`): it is sent **only
  at the restore, and with a garbage rectangle** ((91290522, 94436251)-(0, 0)), never at the minimise, so it cannot give the
  button. Removed. The tracker uses `TrackerShared::button` when something sets it, else `fallback_button` (the middle of the
  top edge of the taskbar of the window's monitor, 48 px at 96 DPI). The acceptance test measures the real one from a minimise of
  its own window (`anim_compare::minimise_anchor`: scale anchor of the shrinking client box, 8 or 9 frames, spread 1.2 x 1.7 px):
  **(-1147.8, 1391.6)** on the secondary monitor against the fallback's (-1280, 1392): the button is 130 px off the middle, and
  there is no source for it in the product yet (open question 1 of the design note: the dock as shell hook window would answer it).
  What the fallback costs in fidelity was not measured (the gate runs with the measured button).
* Test windows (`--anim-events` with minimize, restore, maximize or restore-down): `WS_EX_NOACTIVATE | WS_EX_APPWINDOW`
  (`SW_SHOWMINNOACTIVE` for the minimise, `SW_SHOWNOACTIVATE` for the restore, **`SetWindowPlacement` with `SW_SHOWMAXIMIZED`
  and `SW_SHOWNORMAL`** for maximise and restore-down: `SW_MAXIMIZE` and `SW_RESTORE` activate), the window procedure vetoes
  z-order changes during those calls (`WM_WINDOWPOSCHANGING`; they raise a topmost window above the mirror), and the foreground
  window is read before and after every step (`GetForegroundWindow`). No input is sent and nothing is activated.

### The gate (`--test anim --anim-events minimize,restore,maximize,restore-down --anim-kinds framed,dialog`)

```
live-backdrop --source mirror-thumbs --monitor secondary --bar dock --test anim --anim-events minimize,restore,maximize,restore-down --anim-kinds framed,dialog --anim-cycles 0
```

Secondary monitor (the logged region was `822x111 at (-1691, 1337)`, x < 0: not the primary), 240 Hz, shipped 60 fps cap, dock,
flat white backdrop, debug build, idle priority, the owner playing on the primary monitor. Final code, one run.

| kind, event | chains | blurred PSNR min / median | max level median / worst (bar 12) | frames over the bars |
|---|---|---|---|---|
| framed, minimise | 14 | 20.1 / 51.6 dB | 10.0 / 175.0 | 66 of 144 (46 %) |
| framed, restore | 13 | 12.5 / 50.6 dB | 10.0 / 175.0 | 69 of 154 (45 %) |
| framed, maximise | 11 | 3.4 / 38.4 dB | 12.3 / 255.0 | 136 of 222 (61 %) |
| framed, restore-down | 11 | 8.2 / 37.4 dB | 17.5 / 175.0 | 161 of 214 (75 %) |
| dialog, maximise | 3 | 0.9 / 40.4 dB | 19.6 / 255.0 | not counted |
| dialog, restore-down | 3 | 4.9 / 5.7 dB | 227.0 / 230.4 | not counted |
| dialog, minimise, restore | not run | | | an owned dialog has no taskbar button |

`FAIL` on every row's two bars. Where the worst frames are (`out/anim-synth-<event>-framed.csv`): minimise 170 to 172 ms in 3 chains
(168 to 175 levels: the window vanishes in one frame, the thumbnail a tick or less off) and 154 to 155 ms in 6 (40 to 120 levels, the
last steep frames); restore 7 to 14 ms in every chain (130 to 175 levels: the first frame, the thumbnail comes before or after
it); maximise at 8 to 12 ms in 4 chains (175 and 255 levels: the first frame after the call) and at 84 to 105 ms (76 to 112, the
knee); restore-down at 6 to 7 ms in 3 chains (175) and at 47 to 49 and 172 to 174 ms (45 to 76). **Negative control** (`LB_ANIM=0 ...
--expect fail`, framed, 5 chains): FAIL as it must, exit code 0, medians 12.5 / 13.5 / 13.1 / 11.4 dB (minimise / restore / maximise
/ restore-down), worst 175 levels.

**The foreground window.** Not once did a window of ours become the foreground window. Five chains were discarded because the
foreground window changed to or from another program's window between two steps (VALORANT, Discord: the owner switching windows;
those are listed in the output as `chain N discarded: FOREIGN`), and a chain that finds the foreground window to be one of ours stops
the whole test (`ABORT`). The first version of the check stopped on any change and could not finish on a desktop in use; this is the
only change to the brief's rule (abort when the foreground window changed): a foreign change aborts the chain, not the test.

### What the numbers say, and what was not tried

* The error is **timing, not geometry**: in a frame the mirror's client box and the screen's differ by 1 to 8 px in the steep parts
  (minimise 154 ms: 381 against 385; maximise 88 ms: 100 against 105), and the blur turns a few px of a high-contrast box edge into
  12 to 80 levels. The 12-level bar was set on the open, hide and close curves; a morph that moves 7 % of 1440 px per ms is 1 level
  per 0.1 px of timing. The ticks are 16.7 ms apart under the 60 fps cap, a window that moves 15 px per frame is up to 16.7 ms stale,
  and a step (the vanish at 172.2 ms, the appearance at 12.6 ms, the first morph frame) lands between two ticks. An **uncapped** run
  (`--fps-cap 0`, 2 to 3 chains of each, before the foreign-foreground rule, which stopped it early) was no better (74 to 78 % of the frames
  over for minimise and restore, with trims that were found under the cap), so the cap alone does not explain it. **Not tried:**
  a tick placed on the step (a timer for `vanishes_ms` and `appears_ms`), trims per kind for the uncapped clock, a per-kind lead
  searched on the whole curve, and a judge bar for a step (one frame of a window of 100 px that is there or not).
* Trims found here: minimise 0.5 frame, restore 0.6 frame (`Kind::lead_trim_frames`), by the client boxes of the mirror and the
  screen at 3 to 4 chains; maximise and restore-down were **not calibrated** (left at 0.0).
* **Dialog restore-down is wrong from the start** (5.7 dB median, the thumbnail's box is far from the screen's all along): the
  cause was not found. The dialog's maximise is as bad as the framed window's. A dialog's frame bounds, owner or `WS_POPUP`
  placement (`SetWindowPlacement` of a popup with a caption) are the suspects; not checked.
* Not measured: **snap** (`SendInput` Win+Left is out of scope here: the keyboard); minimise with the top bar (the secondary
  monitor's region for a top bar reaches the primary monitor, as in LB2b-3); with the Windows taskbar hidden; **the real activating
  paths** (a title-bar click or a program's own `ShowWindow(SW_MAXIMIZE)`, which activates; here the test windows cannot activate);
  the CPU per animation of the four kinds (`--anim-cycles` is the open/close cost check); DPI other than 96.
* The idle checks pass (0 clock wake-ups, 0 mirror frames in 3 s). `cargo test -p live-backdrop`: **171 tests pass** (new: 4 for
  the poses of `anim`, 2 for the tables and `appears_ms` of `anim_curves`, 1 for `minimise_anchor`, 2 for `thumb_tracker`);
  `cargo clippy -p live-backdrop --all-targets`: clean.

Debug aid: `LB_LOG_*` switches used during the work were removed; `out/anim-synth-<event>-<kind>.csv` (one row per frame) has the
numbers behind the table.

## A2 NVIDIA check: steps for the owner

Not run, not claimed. M2 passed its gates, so this is the check that decides whether it can ship: does a window capture of a
non-affinity mirror window that holds DWM thumbnails disturb NVIDIA Instant Replay. Positive control first, otherwise the test
proves nothing.

1. NVIDIA app: Instant Replay **on**, Desktop capture **on**, notifications **on**. Note the driver version (the
   development machine runs 621.40).
2. Stop anything running and build both binaries:
   `cd E:\project\desktop-but-better`, `Stop-Process -Name live-backdrop,glass-preview -ErrorAction SilentlyContinue`,
   `cargo build -p live-backdrop` and `cargo build -p glass-preview`.
3. **Positive control:** run `target\debug\glass-preview.exe --live`. The "A protected app is preventing desktop capture"
   toast must appear and Instant Replay must turn off. Close it, turn Instant Replay on again (Alt+Z).
4. **The thumbnail mirror, 2.5 minutes, with a window being dragged behind the bar and a non-DRM video playing behind it:**
   `target\debug\live-backdrop.exe --source mirror-thumbs --hide cloak --stage anim --bar topbar --scale 2 --run-secs 150`
   (the alternatives are `--hide offscreen` and `--hide alpha`, which also work; do not use `--hide under`, it leaves a trail).
   The bar appears at the top edge of the main monitor with an animated stage window (a 480 px colour block) under it; it closes
   itself after 150 s. Drag a real window (a browser playing a non-DRM video is best) behind the bar for part of the time.
5. **Pass:** no toast during the run, Instant Replay still on afterwards (Alt+Z shows it active), and a replay saved with
   Alt+Shift+F10 shows the bar and the desktop. Report the result and the driver version. The program prints
   `A1 ok: every window of ours is WDA_NONE` at exit; if it prints anything else, stop and report that instead.
6. Optional, the closest thing to the product: the same line with `--stage drag` (the stage moves under the bar by itself) or with
   no `--stage` at all (the bar over whatever is on the desktop; a live wallpaper or a game keeps it running).

## Known limits

- `mirror-thumbs` frames stay on the GPU by default (LB4); `--gpu-path off`, the other sources and the host-backdrop mirror use
  CPU readbacks and uploads. The glass presents `Mailbox` with frame latency 1 (`LB_PRESENT=fifo` for glass-preview's `AutoVsync`);
  the present queue is part of every measured lag.
- Only the primary monitor, one glass, no moving or resizing (so `set_region` and the monitor-change paths are not
  exercised; the mirror's `set_region` moves and resizes the window, the sprite or the thumbnails (a command to the tracker
  thread) and is untested; the capture session is not re-made at the new size).
- `--hide` and `--poke` are parsed and passed to the source; snapshot and monitor ignore them; `--poke` is for the LB1
  host backdrop only (the thumbnail mirror needs none).
- The occlusion cull of the thumbnail set is a guess from window styles (not layered, not click-through, has a redirection
  bitmap, covers the region on its monitor): a window with a transparent part but none of these styles counts as opaque.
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
`Win32_System_Registry` and `Win32_UI_Input_KeyboardAndMouse`. LB4 needed no new crate; it added `Win32_Graphics_Direct3D12` and `Win32_Security` to the root
manifest's `windows` features (wgpu-hal already enables both, so no rebuild) and uses `wgpu::hal::api::Dx12` (`Device::texture_from_raw`,
`Queue::add_wait_fence` / `add_signal_fence`) and `wgpu::Device::create_texture_from_hal`. LB2 needed no new crate and no new `windows` feature
(`DwmRegisterThumbnail` and friends are in `Win32_Graphics_Dwm`, `EnumWindows` and the menu functions in
`Win32_UI_WindowsAndMessaging`, `SetWinEventHook` is declared by hand through `user32` because the root manifest, which this
spike does not edit, lacks `Win32_UI_Accessibility`; `SetWindowRgn` and `ExtCreateRegion` are in `Win32_Graphics_Gdi`).
LB2b-2 needed no new crate and no new `windows` feature (`SystemParametersInfoW`, `ANIMATIONINFO`, `AdjustWindowRectEx`, `DwmSetWindowAttribute` with `DWMWA_TRANSITIONS_FORCEDISABLED` and `DWMWA_SYSTEMBACKDROP_TYPE` are in features the root already has); `SetWinEventHook` is declared by hand again in `anim_hook.rs` (raw events, see above) and `DwmExtendFrameIntoClientArea` with its `MARGINS` in `selftest/mica.rs`, because `MARGINS` is behind `Win32_UI_Controls`, which the root does not enable (the product adds it there, with `Win32_UI_Accessibility`).
