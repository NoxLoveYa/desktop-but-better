# M2 milestone results (R2, automated part)

Run 2026-12-05 (about 08:25 to 09:20 local) on the owner's PC (Windows 11 build 10.0.26300, **one** monitor 2560x1440 at 280 Hz,
RTX 5080), HEAD `c64fccc`. Spec: `shell-design.md` section 9 row R2, sections 5.3 to 5.5, `live-backdrop.md` gates A1 to A6.
The owner was asleep. Tests, clippy and the PNG check ran on the **debug** build; every product measurement is of the **release**
build `target\dist\dbb-c64fccc\` (`dbb.exe` 394 KB, `dbb-shell.exe` 13.0 MB, `dbb-settings.exe` 16.5 MB, built in a scratch worktree
that is removed). Nothing was pushed. No product code was changed.

How the product was run: the owner's dbb was quit (`dbb-185a046\dbb.exe --quit`, taskbar restored, explorer never touched), then
the guard `dbb-c64fccc\dbb.exe` was started through Task Scheduler with `LOCALAPPDATA=target\m2-milestone\localappdata` (a copy of
the owner's `settings.json` with `glass.mode = "refraction"`, written without BOM; the owner's file was not touched, last write
03:47) and `DBB_TRACE=1`. No input was sent: no `SendInput`, no `SetCursorPos`. Windows opened on the desktop: our harness stage
windows (non-activating colour windows) and, for the fullscreen row, one borderless monitor-sized window that was made the
foreground window for 8 s. At the end the owner's dbb was started again from `dbb-185a046` through Task Scheduler (below).

Caveats that apply to every number:

- **The desktop was not quiet.** OpenChamber (this very session, streaming) was maximised above the dock; the dock's mirror region
  (550x225 at 100 %) starts 55 px above the dock and reaches into its bottom edge. "Idle" below is "nothing touched, desktop as
  the owner left it".
- One run each, no repeats, except where a table says otherwise.
- `dbb-shell.log` writes INFO lines through a buffer: the trace lines reach the file in blocks and at exit, so the per-second trace
  was read after each quit.
- **Environment artefact:** `LOCALAPPDATA` points at an empty folder, so the driver's shader caches (`D3DSCache`, NVIDIA `DXCache`)
  start cold on the first start, and the File Explorer icon in the dock is a blank box in every run of this report (both modes; the
  owner's real run shows it). Neither is a refraction finding as far as I can tell; the first one is finding 2 below.

## Summary

| Area | Result |
|---|---|
| `cargo test --workspace` | pass: 1451 passed, 0 failed, 4 ignored (3 `dbb-shell`, 1 `dbb-win`: they read the owner's PC or need the compositor) |
| `cargo clippy --workspace --all-targets` | pass: 0 warnings, 0 errors |
| glass-lab PNG hash check (DX12 default) | pass: 52 of 52 equal `png.sha256`, 3 runs exit 0 |
| A1 affinity (product) | pass: 10 of 10 windows `WDA_NONE`, the mirror window included |
| A3 latency (product) | **pass under the restated bar** (owner 2026-12-05: p95 ≤ 2 frames at 60 Hz, ≤ 33 ms; worst p95 here 4.5 × 3.57 ms = 16 ms). Original reading, **partly**: a single change reaches the glass in the next desktop frame (1.3 to 2.1 ms); under a change every 16.7 ms or faster p95 is 2.8 to 4.5 frames at 280 Hz (the 60 fps cap), so "p95 <= 2, max <= 3 frames" is **not met** for continuous change |
| A4 idle (product) | **presents: pass** (10 in 10 min, the clock). **CPU: target not met**: 2.3 ms/s, 212 context switches/s (dwm mode 0.5 ms/s, 102/s) |
| A5 GPU (product) | pass: shell 1.24 to 1.26 % with a 60 Hz animation behind the dock (target <= 3 %), 0.05 to 0.07 % idle; `dwm.exe` +0.40 points |
| A6 purity | pass on the library at HEAD (spike gate, 0 of 1650 frames); not observable from outside on the product |
| Memory | refraction 147.9 MB private vs dwm mode 125.3 MB (+22.6 MB), GPU dedicated 56 vs 39 MB; flat over 10 min |
| First-start UI block | **cold driver caches: 17.8 s block**; warm starts: none (finding 2) |
| 20 mode switches | hand-over clean (60 of 60); **leak: handles +1 and GPU dedicated +0.28 MB per switch** (finding 1) |
| Magnification allocates nothing | pass by the GPU test; no input-free animation exists (below) |
| Fullscreen fallback | pass: 0 presents for 8 s, live again 34 ms after the window left |
| Owner rows (A2 NVIDIA, magnification by mouse, the look) | not run; screenshots listed |

## 1. Full suite

Logs: `target\m2-milestone\test.log`, `clippy.log`, `png-*.log`, `suite-exit.txt` (all four exit codes 0).

| Crate | Passed | Notes |
|---|---|---|
| `appbar-probe` / `cursor-probe` / `dbb` / `dbb-config` | 5 / 4 / 10 / 33 | |
| `dbb-glass` | 129 | 64 unit + 3 `blur` + 4 `blur_region` + 11 `content` + 47 `scene` (GPU) |
| `dbb-settings` | 45 | 28 lib + 17 bin |
| `dbb-shell` | 629 | 3 ignored (read the owner's PC) |
| `dbb-taskbar` / `dbb-win` | 203 / 211 | `dbb-win`: 1 ignored (`backdrop::feed::tests::start_steps_without_a_window`) |
| `glass-lab` / `glass-preview` / `live-backdrop` / `shell-host` | 24 / 41 / 96 / 11 | |
| doc-tests | 10 | `dbb_glass` |
| **Total** | **1451** | M1.5 had 1330 |

PNG check: `Compare-Object` of `png.sha256` against a fresh `target\restructure-baseline\check-m2\out` printed nothing; 52 PNGs; the
default run, `--appearance-sweep` and `--layers` all exit 0.

## 2. The product in refraction mode

State during all runs: one top bar and one dock on DISPLAY1 (`dock.monitor = "all"`, one monitor), `dock` mirror region 550x225 at
(1005, 1271) (grow 56), `present mode AutoVsync` for the bars, Mailbox for the refraction window. The top bar never starts a source
(`place_flat`).

### A1 affinity

`m2h affinity` (`GetWindowDisplayAffinity` on every top-level window of `dbb`, `dbb-shell`), 25 s after the start:
`target\m2-milestone\a1-running.txt`. 10 windows, all `0x0 (WDA_NONE)`: `DesktopButBetter.TopBar`, `.Dock`, two `.Input`,
`.Shell`, `.ShellHook`, the mirror window `dbb-backdrop-mirror` (1005, 1271, 1555, 1496), the guard's `.Dbb`, two IME windows. The
spike gates below log A1 at start, running and exit for every window they create: `WDA_NONE` in all six runs.

### A3 latency (drag/anim on the product)

The spike has no mode that watches the product's glass (its glass is its own window), so I measured with a harness of my own
(`target\m2-milestone\harness`, untracked, `m2h anim`): a non-activating stage window under the dock (900, 1200, 760x240) steps
through 12 saturated colours at a set rate; a DXGI desktop-duplication watcher reads probe A (980, 1410, real screen, left of the
dock window) and probe B (1112, 1410, inside the dock glass) in every desktop frame, timed by `LastPresentTime`. A step is "A shows a
new colour"; its lag is the time until B moves by 20 or more (sum of the channels) from where it was. Control: B on the real screen
(975, 1425) must read 0.

| Steps | Steps / reached B | p50 | p95 | max | In 280 Hz frames (3.57 ms), p95 / max |
|---|---|---|---|---|---|
| control, B outside the glass, 20/s | 233 / 233 | 0.00 ms | 0.00 | 0.00 | 0 / 0 |
| 20/s (isolated changes) | 233 / 233 | 1.31 ms | 1.86 | 2.09 | 0.5 / 0.6 |
| 20/s (again) | 234 / 234 | 1.40 ms | 1.82 | 2.08 | 0.5 / 0.6 |
| 30/s | 335 / 335 | 1.36 ms | 1.79 | 2.35 | 0.5 / 0.7 |
| 60/s (the cap rate) | 671 / 671 | 5.29 ms | 10.01 | 12.31 | 2.8 / 3.4 |
| 120/s | 767 / 766 | 8.20 ms | 15.90 | 16.98 | 4.5 / 4.8 |

Files: `a3-control-b-outside.txt`, `a3-rate20.txt`, `a3-rate20-again.txt`, `a3-rate30.txt`, `a3-rate60.txt`, `a3-rate120.txt` (+ `.csv` per
frame). Reading it:

- A change behind the glass shows in the glass in **the next desktop frame**: of the 233 steps of the first 20/s run, B reacted in
  the frame after A 221 times and two frames after 12 times.
- From 60 changes a second the 60 fps frame cap (`FrameCap`, 5.3) sets the lag: the glass cannot present more often than every
  16.7 ms, so B follows A within one cap period (max 17 ms at 120/s = 1.0 frame of 60 Hz). Counted in 280 Hz frames that is p95
  2.8 to 4.5 and max 3.4 to 4.8: **the bar "p95 <= 2 frames, max <= 3" of A3 and of the performance table (section 10) is not met for
  a continuous change** on this monitor. The same happens in the library under the same cap: `live-backdrop --test drag --fps-cap 60`
  (below) fails with p95 4 and max 5 frames, 242 of 360 steps never shown (newest frame wins); uncapped it passes with 0 / 0 / 0.
- The stage window itself reaches the screen only about 64 times a second whatever the step rate (GDI redraw through DWM), which is
  why the 120/s row shows 64 changes at A; a real window drag was not made (no input).

Library gates re-run at HEAD (debug build, `--source mirror-thumbs --monitor primary --bar dock`, owner's dbb and the product stopped,
logs `spike-*.log`, summary `spike-summary.txt`):

| Gate | Result |
|---|---|
| `--test drag` (uncapped, A3) | pass: 360/360 reach B, p50 / p95 / max **0 / 0 / 0** frames; 0 lost by the glass path |
| `--test drag --b-outside` (control) | pass: 0 frames |
| `--test drag --fps-cap 60` | fail as it must under the cap: 118 of 360 reach B, p95 4, max 5 frames (17.9 ms), 242 lost to newest-frame-wins |
| `--test anim` | harness fail, not a product result: "A shows every step: 100 changes at A for 360 steps" (the stage did not step every frame in this run); the 100 steps that did show reached B within 1 frame |
| `--test idle --thumb-only ours --no-cursor` (A4) | pass: still phase app threads 0.74 ms in 10 s, 0 glass frames, 0 wake-ups, 0 OS frames; whole process 5.58 ms (the number as `live-backdrop.md` words it is 5 ms); the three other phases pass |
| `--test purity --secs 30` (A6) | pass: 0 of 1650 frames over the baseline (0 magenta pixels), magenta glass seen at B in 3769 of 3784 watcher frames |

### A4 idle

`idle2.ps1`: a sample every ~39 s of the guard, the watchdog, `dbb-shell` and `dwm` (CPU, private bytes, handles, threads, summed
per-thread context switches); the UI wake-ups and presents come from the shell's `DBB_TRACE` line of every second
(`trace-sum.ps1` adds them over a window). Files `idle-refraction.csv`, `busy-away.csv`, `idle-static-cover.csv`, `analyze1.txt`.

| State | Length | `dbb-shell` CPU | Context switches | Presents | UI wake-ups (`loop:0x0`) | Private / handles / threads |
|---|---|---|---|---|---|---|
| **Untouched desktop** | 623 s | +1406 ms (**2.26 ms/s**) | 212/s | **10** (all `timer:0x60`, the clock) | 386 (0.6/s) | 155152 to 154976 KB, 823 to 807, 34 to 29 |
| A window redrawing at 60 Hz far from the dock (top left) | 200 s | +359 ms (1.80 ms/s) | 213/s | 4 | 150 | flat, 807, 29 |
| An opaque static window over the dock region | 201 s | +500 ms (2.49 ms/s) | 215/s | 5 | 128 | flat, 807 to 809, 29 |
| After the animation phase, nothing moving | 36 s | +78 ms | | 1 | 21 | |
| Guard and watchdog (all states) | | +0 ms | 0/s | | | 1364 / 1208 KB, 110 / 98 handles |

- **0 presents while nothing behind the glass changes: met** (all three quiet states: 1 present in about 40 s, which is the minute tick).
  The 386 UI wake-ups in the 10 minutes are other apps' window events (`winevent`, `shellhook`, `fs-hook`), as in M1.5. The 10 presents
  come with 10 `timer:0x60` ticks (one a minute: probably the clock, not checked).
- **CPU time is not at the design target** (under 10 ms in 10 min in dwm mode; the A4 gate says <= 5 ms in 10 s): 2.3 ms/s is
  about 23 ms per 10 s. It does not move with a busy window away from the dock or with an opaque cover, so it is a floor of the
  refraction mode on this desktop, not of the content behind it. Comparison on fresh starts, 30 s each, nothing moving
  (`threads-dwm.csv`, `threads-refraction.csv`): dwm mode 15.6 ms CPU and 3056 context switches (102/s); refraction 62.4 ms and 6735
  (224/s). The extra switches sit on threads without a name: dwm mode has two (72 and 24/s), refraction has five (72, 71, 30, 25 and
  15/s); the named threads (`main`, `win-events`, `dbb-trace`) add up to about 11/s. The first guess is the capture session's
  threads and the pixel gate (`source stops` of the 30 s `--show-label` run: 223 OS frames, 3 published, 220 "same pixels"; of the
  1737 s run: 22996 OS frames, 13768 clean), but that was **not** verified.

### A5 GPU engine utilisation

`gpu.ps1`: `\GPU Engine(*)\Utilization Percentage` summed over the 3D engines of the pid, 1 s samples for 30 s (all-engine sums are
equal in every row). The animation is `m2h stage ... rate:60` (a 760x240 window changing colour 60 times a second behind the dock).
Dock at 100 % scale: glass 438x113, source region 550x225, not the 200 % size of LB4.

| State | `dbb-shell` 3D | shell CPU in 30 s | `dwm.exe` 3D | shell GPU dedicated memory |
|---|---|---|---|---|
| no dbb at all, idle | | | 0.000 % | |
| no dbb at all, 60 Hz animation | | | 0.000 % | |
| dwm mode, idle (fresh) | 0.000 % | 0 ms | 0.000 % | 39.1 MB |
| dwm mode, 60 Hz animation | 0.000 % | 0 ms | 0.000 % | 39.1 MB |
| **refraction, idle** (run 1, after the animation) | 0.050 % | 62 ms | 0.056 % | 56.6 MB |
| refraction, idle (fresh) | 0.067 % | 125 ms | 0.077 % | 56.0 MB |
| **refraction, 60 Hz animation** | **1.256 %** | 2031 ms | **0.403 %** | 56.6 MB |
| refraction, 60 Hz animation (fresh) | 1.240 % | 1656 ms | 0.401 % | 56.0 MB |

Target `shell-design.md` section 10: app <= 3 % with content behind: **met** (1.26 %). `dwm.exe` costs +0.40 points over dwm mode
while the content behind animates (LB4: +2.8 at 200 %). `dwm.exe` reads 0.000 in the first four rows (the counter shows no activity
of its 3D engine for a window this small); its dedicated memory is 2.6 to 2.8 GB in every row.
The 60 Hz animation costs the shell 55 to 68 ms of CPU per second (about 6 % of one core). The trace counts 3397 presents in 38 s
(89 a second on average, at most 107 in one second) against the 60 fps cap: the counter is incremented for every present of any
window of the shell, so the dock's refraction presents plus the scheme cross-fade steps and the top bar are in it; I did not split it.

### A6 purity

- Library at HEAD: the spike's gate above passes (the glass is solid magenta for 30 s, the source never holds a magenta pixel).
  It runs the same `dbb_win::backdrop` mirror code, with `--thumb-only ours`.
- Product: the code excludes our windows by construction (`windows_set::behind` takes only the windows **below** the mirror and
  drops the ones in `own` = the bar's glass, input window and mirror; `refraction.rs` passes `own_windows: self.hwnds()`). Nothing
  outside the process shows the captured texture, so there is **no product-level measurement**. What was seen: the dock over a
  colour pattern and over white (screenshots below) shows the pattern, no feedback or trail of its own glass or icons.

### Memory, private bytes in refraction vs dwm

Fresh start, 60 s after the shell began, nothing touched (`baseline-dwm.txt`, `baseline-refraction.txt`):

| | private | working set | handles | threads | GPU dedicated | `dwm.exe` private |
|---|---|---|---|---|---|---|
| dwm mode | 125.3 MB | 127.3 MB | 695 | 21 | 39.1 MB | 465.8 MB |
| refraction | **147.9 MB** | 139.0 MB | 818 | 34 | 56.0 MB | 465.9 MB |

+22.6 MB private, +17 MB GPU, +123 handles, +13 threads for refraction. Over the 10-minute idle run private bytes stayed at 154976 to
155152 KB (flat), handles 823 to 807. `dwm.exe` did not move (465840 to 465900 KB). `wgpu allocator` (trace): 7.0 MB allocated in 3
blocks, 92 allocations, identical at 4 s, 20 s, 600 s and 1200 s.

### First-start UI-thread block (trace marks)

| Start | Marks |
|---|---|
| **Cold** (first start with an empty `LOCALAPPDATA`; `run1-cold-start-shell.log`) | bars created +0.12 s; `app-bar reserve (explorer round trips)` 1010 ms (WARN `handler of message 0x800c took 1052 ms`); `GPU warm-up still running after 4000 ms: the windows make their own device`; then `LayerDevice: adapter 17545.0 ms`, `Render::new 2560x28 took 17749.0 ms`, **WARN `handler of message 0x113/0x6 took 17765 ms; the UI thread was blocked meanwhile`**; refraction live at +21.946 s |
| **Warm** (4 starts: `run2-warm`, `run-dwm`, `run-refraction`, the label run) | `GPU warm-up (instance, adapter, device, pipelines) took 315 to 345 ms` (on its worker); `start_bars ends` +0.20 to 0.25 s; refraction `source start (UI thread) took 2.0 ms`, source starting +0.337 s, **live at +0.391 s** (0.385 to 0.397 in the other runs); the largest `took N ms` mark in the 31-minute `run2-warm` log is that warm-up (322 ms); **no WARN or ERROR** in any of the four logs |

## 3. Switching modes 20 times (and 60)

`toggle.ps1`: rewrites the temp `settings.json` (temp file + rename, no BOM) with `glass.mode` flipped, 1 s apart, starting with
`dwm`; the shell applies each one live. Files `toggle20.txt/.csv`, `toggle40.txt/.csv` (a second run of 40 right after, to see if
the growth continues), `run2-warm-shell.log`.

| After N switches (state) | Private | Handles | Threads | GPU dedicated | CPU |
|---|---|---|---|---|---|
| 0 (refraction) | 152.3 MB | 814 | 30 | 57.4 MB | 12500 ms |
| 5 (dwm) | 153.4 | 726 | 22 | 41.3 | |
| 10 (refraction) | 153.3 | 848 | 34 | 59.4 | |
| 15 (dwm) | 153.7 | 736 | 22 | 44.1 | |
| 20 (refraction), settled | 152.8 / 152.1 | 858 | 34 | 62.2 | 14141 ms |
| 40 (refraction) | 153.0 | 867 | 34 | 65.0 | |
| 60 (refraction), settled | 155.6 / 153.7 | **897** | 33 | **73.5** | 17344 ms |

- **Hand-over: clean.** 60 `settings changed ... glass.mode` lines, 31 `source starting`, 32 `live`, 30 `source stops: ...` (one `live` is the
  fullscreen resume), each start to `live` **54 to 91 ms (mean 78)**; 0 WARN/ERROR in the log. Every stop prints its counters
  (`os frames N, published N, clean N, skipped 0, size mismatches 0`). Whether the two glass trees showed together for one frame
  (the design's worst case) was not looked at (no screen capture during the switches).
- **Private bytes and threads: no growth beyond noise** (152.0 to 155.6 MB over 60 switches, threads 33 to 34 in refraction, 21 to
  22 in dwm).
- **Handles and GPU memory grow linearly: failure of "no leak".** Handles +1 per switch (814 to 897 in refraction states over 60
  switches; dwm states 726 to 775), GPU dedicated +0.28 MB per switch (57.4 to 73.5 MB; the dwm-state samples 41.3 to 55.4 MB grow at
  the same rate, so the source's memory is not given back when it stops). The wgpu allocator does not grow (above), so what grows is
  outside it; I did not find which handles (no handle tool on this PC; hypothesis, unverified: the capture side, such as the D3D11
  capture device, shared ring textures and fences, or the capture session, created per start).

## 4. Magnification allocates nothing per frame

- GPU test `glass_window::gpu::tests::the_magnifying_dock_in_refraction_allocates_nothing_after_its_first_frame`: **pass** (inside the full
  run, `test.log` line 942; `dbb-shell` 629 passed).
- On the product there is **no input-free way to animate the dock**: hover magnification needs the real cursor; `--sim-cursor` only
  drives dock-follow between monitors; `--show-label N` draws the name pill without a hover but does not animate it per frame. I ran
  `dbb-shell --standalone --show-label 3 --run-secs 30` in refraction: label pill drawn as glass (screenshot below), `wgpu allocator:
  allocated 8.6 MB ... 117 allocations` identical at 4 s and 20 s, private bytes 143.0 MB at 8 s and 22 s, handles 825 and threads 39 at both.
  This shows the pill adds nothing over time, not that magnification does: that is the test above and the owner's row.

## 5. Fullscreen fallback

`fullscreen.ps1`: a stage animates at 60 Hz behind the dock (presents 73 to 119 a second), then `m2h fullscreen 8` shows a borderless
2560x1440 window (foreground, no caption) for 8 s (08:59:10.9 to 08:59:19.0), then closes it. Trace around it (shell seconds):

| Time | Presents | Shell CPU |
|---|---|---|
| t 1566 to 1570 (animating, live) | 73 to 119 / s | 31 to 78 ms / s |
| t 1571 (window appears) | 22 | 0 ms |
| t 1572 to 1574, 1576 to 1578 | **0** | 0 ms |
| t 1575, 1579 (hook events at the edges) | 1 and 3 | 0 and 16 ms |
| t 1580 (window gone) | 89 | 31 ms |

`fullscreen app on \\.\DISPLAY1: bars drop out of topmost` at +1576.488 s, `fullscreen app left` at +1580.430 s,
`mirror start (worker thread): ... capture session 7.1 ms` at +1580.455 and `refraction ... live` at **+1580.464 s: 34 ms after the leave**. The
screenshot after (`fullscreen-after-bottom.png`) shows the dock live over the stage again.
Two things to know: (1) the "bars drop out" line comes about 4.5 s after the window appeared, while the presents had already gone to 0
within one second; the 0 presents may therefore be the opaque window covering the region as much as the fallback (the source *was*
paused and resumed: the resume start is in the log), and the 4.5 s delay of the topmost drop is unexplained (`on_fullscreen` logs
after the WinEvent message; I did not trace it further); (2) my window had no caption and covered the monitor exactly, the rule's
minimum.

## Findings

1. **Mode switching leaks.** +1 handle and +0.28 MB GPU dedicated per switch, linear over 60 switches, not freed when the source stops
   (table in 3). Not at fault: private bytes, threads, the wgpu allocator. Needs a look at what a source start creates that a stop
   does not close. Over a day of use at a few switches it is small; a settings slider that flips the mode repeatedly would add up.
   **Follow-up (branch `m2-leak`).** Two causes, measured in a loop of mirror starts and stops and on the product (60 switches,
   1 s apart, release build):
   - *Handles: fixed.* The display driver leaks two kernel handles (a mutant and a section named `{GUID}_v23`) for every D3D11
     device that made a shared NT-handle texture, and keeps them after the device is released (a device with a ring: +2 per device,
     whatever number of textures; no leak without a shared texture; `Flush` does not help). The mirror made a capture device per
     start. `backdrop/device_pool.rs` parks a stopped mirror's device for the next mirror and releases it after 60 s (its driver
     thread wakes 72 times a second while it lives). Handles 830 to 892 before, 830 to 834 after; `dbb-win` test
     `starting_and_stopping_a_mirror_again_and_again_leaks_no_handles` (ignored, needs the desktop): +0 over 30 rounds; with a device per mirror it grows by 2 a round.
   - *GPU dedicated memory: not fixed, not ours.* +0.56 MB of non-local (system memory) dedicated memory per capture session, 0.28 MB
     per switch as measured, `Local Usage` flat. A bare `Direct3D11CaptureFramePool` + `CreateCaptureSession` + `StartCapture` on any
     window, closed and released in any order, with or without reading its frames, leaks it (30 sessions: +16.9 MB); the shared ring,
     the pixel gate, the capture device and the wgpu allocator (flat after 40 switches) do not. It is paid at every session start: a
     switch to refraction, a resume after a fullscreen app, a resize of the region. Open: keep one session alive across a stop (the
     mirror window with its thumbnails removed produces no frames), a larger change.
   **Follow-up (branch `m2-session`): fullscreen fixed, mode switch not.** The mirror keeps its capture session while it is
   suspended (`WindowFeed::pause` / `resume`, `mirror.rs`): the tracker drops its thumbnails and its WinEvent hooks go
   (`WinEventWatcher::set_hooks`), the mirror window shrinks to 1x1 (an empty window makes no frame), the ring is kept; the
   resume waits for the thumbnails (one tracker acknowledgement and one `DwmFlush`, no session), lets the feed handle frames and
   gives the window its size back. That change of size is what makes the first frame: a frame pool delivers nothing while its
   window does not change (measured on a cloaked window: opacity, move, hide and show give no frame; a size change does, at the size
   of the pool's buffers), and a `Recreate` is no change. Release build, standalone with a temp `LOCALAPPDATA`,
   `glass.mode = "refraction"`, dock only, a borderless 2560x1440 test window brought to the foreground for 3 s and hidden, 60
   times (60 of 60 `fullscreen app on` in the log), then 60 switches 1 s apart (30 source starts); `\GPU Process Memory(pid_*)\Dedicated
   Usage` of `dbb-shell`:

   | | before (`fc62b10`) | after |
   |---|---|---|
   | 60 fullscreen cycles: GPU dedicated | 56.04 to 90.54 MB (**+34.5**, 0.57 per cycle, linear) | 56.48 to 57.10 MB (**+0.6**, in the first 10 cycles, then flat) |
   | 60 fullscreen cycles: handles / threads | 844 to 834 / 39 to 33 | 847 to 840 / 39 to 32 |
   | 60 mode switches: GPU dedicated | 90.54 to 107.98 MB (+17.4) | 57.10 to 75.23 MB (+18.1) |
   | 60 mode switches: handles | 834 to 852 (+18, then flat) | 840 to 863 (+23, then flat) |

   The suspend gate of the spike (`live-backdrop --test fullscreen`) passes with this: 10 of 10 cycles live again, the first live
   frame 17.1 ms (p50) and 20.6 ms (max) after the window is gone, 0 frames and 0 presents while it covers the monitor. At `fc62b10` it
   fails: the spike's source wrapper never called `poll_start` (the resume became a worker job in `0c6ce4e`; fixed in
   `sources/mirror.rs`), and the old code made 0 to 3 frames per cycle while the window was up. `--test drag --fps-cap 60` is as
   before (116 of 360 reach B, p95 4, max 5 frames; it fails under the cap, as it must).
   *Tried and not kept.* (1) `Recreate` of the pool for a new region size instead of a new session: it leaks as much as a session
   (60 rounds of `Recreate` plus a window resize: +13.1 MB; 60 rounds of a new session: +13.1 MB), and in the product it also
   left handles, threads and ALPC ports behind (about +2.7 handles per start). A new size still makes a new session. (2) Parking
   the mirror with its session across a switch to dwm (like the device pool, 60 s): it works (32 parked, 31 reused in 60 switches,
   handles flat at 846 to 848) but the GPU memory grows as before (+19.6 MB): at the switch back the shell asks for a region of
   508x145 (grow 16) and one draw later for 588x225 (grow 56), so two sessions are made anyway, and the parked mirror keeps its
   capture device's driver thread (72 wake-ups a second) alive for the 60 s. What would make it pay, in the shell: the region
   at the resume equal to the parked one, and the switch to dwm not resizing the source first (`apply_settings` relayouts, which
   changes `grow`, before `sync_refraction` tells the window the setting went off: a session is made for the dying source at
   every switch, one of the three per round trip). Not done here.
2. **Cold start blocks the UI thread 17.8 s.** With cold driver caches the GPU warm-up thread takes 17.5 s in adapter enumeration;
   after 4 s the windows "make their own device" on the UI thread and wait for the same slow call (`Render::new ... 17749 ms`, WARN
   `handler of message 0x113/0x6 took 17765 ms`). Four warm starts show none. The owner's own profile is warm, so this is probably
   only the first start after a driver update or on a clean profile: unverified. The 4 s fallback does not avoid the wait.
3. **Idle CPU in refraction is about 4.5 times dwm mode** (2.3 ms/s and 212 switches/s against 0.5 ms/s and 102/s; fresh runs 224/s
   against 102/s) and does not depend on what is behind the glass; 0 presents is met. Cause not found (five unnamed threads).
   Threads that live in a library (`dbb_win::backdrop`) have no names, which made the per-thread view unreadable.
   **Follow-up (branch `m2-leak`, nothing changed in the code).** Per-thread cycles (`QueryThreadCycleTime`, 30 s, release build,
   dock only; the 15.6 ms tick of the CPU times hid most of it) show two parts. *Floor:* the capture D3D11 device has a driver thread
   (`nvwgf2umx.dll`) that wakes 72 times a second, as the glass's device has in dwm mode; with nothing changing behind the glass
   (the one app that does excluded) refraction is 120 Mcycles and 176 switches/s against dwm 84 and 99/s (1.4 and 1.8 times).
   *Content:* about 8 frames a second (pairs, every 250 ms) reach the handler although nothing the glass shows changes; each is dropped by
   the pixel gate (1 to 2 published in 60 s: the first, and the clock's minute). They come from a text caret or spinner under the dock region (excluding the one window that owns it
   brings them to 1 in 16 s; excluding the NVIDIA overlay does nothing; the capture reports the whole region as dirty). Each costs
   about 1 Mcycle on three threads: the handler 0.32 (of which `ID3D11DeviceContext4::Signal`, which submits the gate's copies, is
   0.22; skipping `GenerateMips` saves nothing), the capture's own thread 0.33, the driver's fence thread 0.36. That is the 350 to
   435 Mcycles and 225 to 240 switches/s (about 4 times dwm) measured with the agent UI streaming behind the dock. Cutting it needs
   a design choice: probe at most once per N ms after an "unchanged" (adds up to N ms to the first change after a quiet spell, against
   the A3 bar), or a cheaper gate than a GPU round trip per frame. **Decision (owner, 2026-12-05): option B, N = 100 ms.** Built:
   `MirrorOptions::pixel_recheck` (default 100 ms); after an "unchanged" probe the capture thread drops frames unprobed (counter
   `recheck_skipped`, also in `clean`) until 100 ms of frame time have passed, then probes again; a "changed" probe publishes at once
   and every frame is probed until the next "unchanged"; a start, resume, region change or `frame_dropped` never waits. Unit tests
   only (`gate::skips_probe`); the live before / after measurement on the desktop is pending.
4. **A3 as worded cannot hold with the 60 fps cap** for a continuous change on a 280 Hz monitor (p95 2.8 to 4.5 frames); isolated
   changes are 1 frame. The doc bar (section 10, `live-backdrop.md` A3) was set for the uncapped glass. Decision for the owner or
   the design: state the bar in ms or in 60 Hz frames (p95 0.6 to 1.0 frames of 60 Hz here), or raise the cap while content moves.
5. **Spike `--test anim` precondition fails on this desktop** (the stage steps 100 times for 360 steps): the harness, not the
   product. Not chased.
6. Observations that are not findings: the File Explorer dock icon is blank in the runs with a temp `LOCALAPPDATA` (both modes);
   the first `app-bar reserve` takes 1010 ms on a cold start.

## Owner-only rows (not run)

- **A2 NVIDIA:** Instant Replay / Desktop capture with the protected-app positive control (`glass-preview --live`), then the product in
  refraction for 2 minutes with a window dragged behind and a video playing: no toast, Alt+Z still on, a saved replay shows the glass
  and the desktop. Driver version to record. Note: this run's tools (`GetWindowDisplayAffinity`, desktop duplication) do not answer
  this.
- **Magnification with the real mouse in refraction:** hover across the dock icons: smooth, glass follows the width, no stutter, no
  flicker of the DWM glass at the hand-over, label pill clean; watch `dbb-shell` private bytes and handles while doing it for a minute.
- **The look by eye** (below), also over a bright window and over a video, and the first-start behaviour on the owner's own profile.
- Dock drag-reorder, slide, popovers and menus stay option B by design; check they look right next to a refraction dock.
- Hot-plug of a monitor with refraction on; a real fullscreen game; sleep/resume and lock/unlock (retry triggers).

## Screenshots (`target\m2-milestone\shots\`, not tracked; crops are x 400, y 1240, 1760x200 unless noted)

- `refraction-over-pattern-bottom.png`: dock in refraction over 12 colour bars (the lens shows the bars, bent and blurred at the edges).
- `dwm-over-pattern-bottom.png`: the same pattern in dwm mode (option B: the frosted host-backdrop look) for comparison.
- `refraction-over-white-bottom.png`, `dwm-over-white-bottom.png`, `refraction-over-grey-bottom.png`: over a bright and a mid window.
- `refraction-over-wallpaper-bottom.png`, `first-refraction-bottom.png`: over the wallpaper (a plain black bitmap on this PC, so little to see).
- `refraction-label-pill-bottom.png` (700, 1240, 1160x200): name pill "Arc" above the refraction dock, with the Windows taskbar visible below
  (standalone run).
- `fullscreen-before-bottom.png`, `fullscreen-after-bottom.png`: live before the fullscreen window and again after.
- `owner-dwm-full.png`, `owner-dwm-bottom.png`: the owner's own dwm-mode desktop at the start, full screen and crop.
- `idle-start-full.png`, `idle-end-full.png`: the desktop at the start and end of the 10 minute idle run.

## Files

`target\m2-milestone\` (not tracked): `test.log`, `clippy.log`, `png-*.log`, `suite-exit.txt`; `a1-running.txt`; `a3-*.txt/.csv`;
`spike-*.log`, `spike-summary.txt`, `spike-out\`; `idle-*.csv`, `busy-away*.csv`, `gpu-*.csv`, `threads-*.csv`, `baseline-*.txt`,
`toggle20/40.*`, `analyze1.txt`, `phases-times.txt`, `phaseE-times.txt`, `fullscreen-times.txt`; the shell logs `run1-cold-start-shell.log`,
`run2-warm-shell.log` (31 minutes: idle, phases, fullscreen, 60 switches), `run-dwm-shell.log`, `run-refraction-shell.log`;
`scripts\` (`suite`, `ctl`, `idle2`, `gpu`, `phases`, `toggle`, `fullscreen`, `baseline`, `spike`, `threads2`, `trace-sum`,
`summarize`, `analyze1`, `shot`, `launch-new.cmd`); `harness\` (the `m2h` crate: `stage`, `anim`, `affinity`, `fullscreen`, `threads`).
`target\dist\dbb-c64fccc\` holds the release build for the coordinator.
