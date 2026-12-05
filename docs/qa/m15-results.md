# M1.5 milestone results (W16, automated part)

Run 2026-12-05 (about 05:15 to 05:30 local) on the owner's PC (Windows 11 build 10.0.26300, 2 monitors 2560x1440, RTX 5080),
HEAD `d9718a9`. Spec: `shell-design.md` section 9 row W16. Tests, clippy and the PNG check ran on the **debug** build
(`target\debug`); the live measurements are of the owner's own run from `target\dist\dbb-d9718a9\` (`dbb-shell.exe` 12.7 MB;
the profile was not verified). Nothing was pushed. The owner's dbb was never stopped, explorer was never touched, no input was
sent, no window of ours was opened, and the only screen capture was of the secondary monitor (`DISPLAY2`). Builds and GPU runs ran at
idle priority with 2 jobs.

Caveats that apply to every number below:

- **The owner used the PC during the measurement** (OpenChamber on the secondary monitor, other apps). The idle numbers are
  "busy desktop" numbers, not a quiet-desktop idle.
- **My own work overlapped the idle window**: the test and clippy runs, the glass-lab PNG run and one screenshot ran during
  the first ~4 minutes (the build, the glass-lab GPU runs). The second half (t = 278 s on) had none of mine.
- The measurement began about 65 s after the shell started (05:15:02), not at its start.
- One run each; no repeat runs. Nothing in the tree was uncommitted at the start (`git status` clean).

## Summary

| Area | Result |
|---|---|
| `cargo test --workspace` | pass: 1330 passed, 0 failed (3 ignored in `dbb-shell`, they read the owner's PC) |
| `cargo clippy --workspace --all-targets` | pass: 0 warnings, 0 errors |
| glass-lab PNG hash check (DX12 default) | pass: 52 of 52 hashes equal `png.sha256`; 3 runs exit 0 |
| Dock follow, every-monitor, slide (unit tests) | pass: 3 + 6 + 14 tests, named below |
| `dbb --diag` | pass: both Windows taskbars hidden, auto-hide on, work areas as expected |
| Idle 10 min (live shell) | **target not met on a busy desktop**: numbers below |
| Startup line, WARN/ERROR since start | one WARN (`handler of message 0x0 took 888 ms`), no ERROR |
| Owner rows (input, settings window, popovers, reveal, hot-plug, game) | listed below, not run |

## Automated rows

| Row | Result | Evidence |
|---|---|---|
| Full suite: `cargo test --workspace` | **pass** | `target\m15-milestone\test.log`. 1330 tests, all result blocks `ok`, exit 0. Per crate below. |
| Full suite: `cargo clippy --workspace --all-targets` | **pass** | `target\m15-milestone\clippy.log`: no `warning` or `error` line, `Finished` in 6.44 s. |
| glass-lab PNG hash check | **pass** | Command as in `code-structure.md` check P, against `target\restructure-baseline\png.sha256` (the DX12 set; default backend). Three runs into a fresh `check-m15\out`: default (40 s), `--appearance-sweep` (2 s), `--layers` (1 s), all exit 0. 52 PNGs, `Compare-Object` printed nothing. Logs `check-m15-log-*.txt`. |
| Dock follow, every monitor, slide: unit tests | **pass** | `dock::follow::tests` (3): `a_script_moves_the_cursor_from_monitor_to_monitor_through_the_dwell_rule`, `only_follow_with_a_dock_two_monitors_and_no_fullscreen_runs_the_source`, `the_cursor_script_is_monitor_at_seconds_in_time_order`. `dock::ui::tests` (6): `a_slide_goes_on_only_in_follow_and_to_a_monitor_that_is_still_there`, `a_layout_for_another_monitor_ends_the_slide`, `the_items_are_built_once_and_the_drop_of_a_drag_reorders_them_for_every_dock`, and three others. `monitors::tests` (14): `dock_monitor_all_wants_a_dock_on_every_monitor_and_follow_or_primary_one`, `a_dock_that_slides_in_follow_and_switches_to_all_gets_one_dock_per_device`, `the_dock_of_a_removed_monitor_goes_to_the_primary_monitor`, `a_resolution_change_with_a_new_scale_is_moved_and_rescaled`, `hot_plug_order_is_added_then_removed`, `the_dock_plan_*`, and others. |
| Popover and reveal logic: unit tests | **pass** | `dbb-shell` `popover::` 50 tests (34 in `popover::calendar`: leap years, the title in the locale, midnight rollover, hover); `dbb-taskbar` `reveal::` and `reactor::` 61 tests (the bounded reveal on a hidden or gone foreground). |
| `dbb --diag` (read-only) | **pass** | Below. |
| `dbb-settings.exe --monitor secondary` | **not started** | It would take focus. Settings window rows are owner-only. |
| Idle 10 min, owner's `dbb-shell` and guard | **measured, target not met on a busy desktop** | Below. |
| Startup line and log WARN/ERROR | **measured** | Below. |

### Tests per crate (`cargo test --workspace`)

| Crate | Passed | Notes |
|---|---|---|
| `appbar-probe` | 5 | |
| `cursor-probe` | 4 | |
| `dbb` | 10 | |
| `dbb-config` | 33 | |
| `dbb-glass` | 119 | 64 unit + 3 `blur` + 11 `content` + 41 `scene` (GPU tests, on the owner's adapter) |
| `dbb-settings` | 44 | 27 lib + 17 bin |
| `dbb-shell` | 536 | 3 ignored (`dry_run_on_this_pc`, `taskband_dry_run`, `windows_dry_run`: read the owner's PC) |
| `dbb-taskbar` | 203 | |
| `dbb-win` | 194 | |
| `glass-lab` | 24 | |
| `glass-preview` | 41 | |
| `live-backdrop` | 96 | |
| `shell-host` | 11 | |
| doc-tests | 10 | `dbb_glass` 10; the other four crates 0 |
| **Total** | **1330** | M1 had 1131 |

### `dbb --diag` (05:17 local, owner's shell running, read-only)

- Windows 10.0.26300, shell pid 33028 (explorer, desktop window `0x40410`).
- Taskbars: `Shell_TrayWnd` `visible false` rect (0, 1438, 2560, 1486); `Shell_SecondaryTrayWnd` `visible false` rect
  (-2560, 1392, 0, 1440). Both owned by explorer (pid 33028), neither moved by us.
- `ABM_GETSTATE 0x1` (auto-hide on, our guard's state file present: pid 44284, `restore_autohide=0`). `instance running: yes`.
- Work areas: DISPLAY1 (0, 28, 2560, 1382); DISPLAY2 (-2560, 28, 0, 1382). Both monitors: 28 px top bar and a 58 px bottom strip,
  which matches `dock.monitor = "all"` in the owner's `settings.json` (a dock on each monitor).
- Secondary screenshot (`target\m15-milestone\secondary.png`, not tracked): top bar with the dbb glyph, app name, title, clock
  and a dock with 8 icons at the bottom edge; no Windows taskbar.

### Idle, 10 minutes (live, owner using the PC)

Method: `target\m15-milestone\scripts\idle.ps1` (same script as M1): one sample every 30 s for 10 min (`idle.csv`, 17 samples,
t = 9 to 617 s, 05:16 to 05:26 local): CPU time from `Get-Process`, private bytes, handles, threads, context switches = sum of the
per-thread raw counters (`Win32_PerfRawData_PerfProc_Thread`; cumulative, so a lower bound when threads exit). Per-thread
snapshots at the start and the end (`threads-start.csv`, `threads-end.csv`).

| Process | CPU over the run | Context switches | Private bytes | Handles | Threads |
|---|---|---|---|---|---|
| `dbb-shell` (pid 17828) | 672 to 1688 ms = **+1016 ms in 608 s (1.7 ms/s)** | 10 338 to 91 458 = +81 120 (133/s) | 379 028 to 373 668 KB (min 373 220, max 379 028; no growth) | 735 to 735 | 23 to 20 |
| `dbb.exe` guard (pid 44284) | 31 to 31 ms: **+0 ms** | 804 to 1118 (+314, 0.5/s) | 1356 to 1416 KB | 116 to 116 | 1 to 3 |
| watchdog (`dbb.exe --watchdog`, pid 48088) | 0 to 0 ms: **+0 ms** | 6 to 7 (+1) | 1204 to 1232 KB | 98 to 98 | 1 to 2 |

Reading it:

- Guard and watchdog are idle: 0 added CPU, a handful of context switches in 10 min.
- `dbb-shell` CPU is not flat. Per sample: +94 ms (t 9 to 47 s), then 15 to 32 ms per 38 s up to t = 163 s, **+156 ms and +609 ms**
  in the next two intervals (t 163 to 240 s; my glass-lab GPU run and the clippy run fell in this window, and the owner may have
  used a window too: I cannot separate them), then **flat at 1656 ms for four samples** (t 278 to 392 s), 1672 ms from
  t = 429 s and 1688 ms at the end.
- The quiet stretch (t = 278 to 617 s, 339 s, none of my work): **+32 ms CPU (0.09 ms/s, about 57 ms per 10 min)** and +31 680
  context switches (**93/s**). On the busy-desktop M1 run the quietest stretch gave about 1 ms/s and 290 switches/s, so this is about
  ten times less CPU and a third of the switches. Still not the target.
- Per-thread view over the whole run (`dbb-shell`): tid 45608 +42 446 switches (70/s) and +109 ms; tid 45816 (453 ms CPU at the start, probably the UI thread) +18 260 switches and **+797 ms**; tid 44616 +14 670 switches and +78 ms; tid 3876 +5 997 and 0 ms; all other threads
  under 2 000 switches. About 75 % of the switches are on three threads. The thread names were not read (no symbols), so which thread
  is which is open.
- The design target (`shell-design.md` section 9: 0 wake-ups except 1 per minute; CPU time under 10 ms in 10 min) is **not met**
  here. As in M1, a quiet run (owner away, one app open) is needed to say whether the 93 switches/s come from the desktop
  (`EVENT_OBJECT_NAMECHANGE` of other apps' titles, window events, ABN notifications) or from our own timers.

### Startup line and log WARN/ERROR

Logs: `%LOCALAPPDATA%\desktop-but-better\logs\dbb-shell.log` (appended across runs: this run is the last block, from
`dbb-shell starts (Guard(10814808)...)`), `dbb.log` (guard, timestamps in UTC: 04:15 UTC = 05:15 local).

| Item | Value |
|---|---|
| `dbb-shell` start | 05:15:02 local (guard and watchdog the same second) |
| Shell startup lines | monitors enumerated +0.058 s, `dock on DISPLAY1` +0.061, `dock on DISPLAY2` +0.063, `glass GPU: ... (Dx12), present mode AutoVsync` +0.477 s |
| `WARN handler of message 0x0 took 888 ms; the UI thread was blocked meanwhile` | +0.942 s after the shell start |
| WARN or ERROR since the start of this run | **only that one line** in `dbb-shell.log`; `dbb.log`: only the usual `WARN watchdog started without breakaway: a parent job that is killed also kills it (K10)` at the start, no ERROR |
| Fullscreen events since start | none logged in this run |

## Findings

1. **The UI thread is blocked about 0.9 to 1.1 s at every start.** The same WARN (`handler of message 0x0 took N ms`) is in the
   log for the last four starts: 1022, 1119, 1092 ms and now 888 ms, always about 1 s after the shell start, right after the GPU
   line. Message 0x0 is `WM_NULL`: it looks like the first message pass after the windows are created, which is when the first
   bars and docks draw (two docks and two top bars now). Not a failure, but the design target for startup (under 1 s to the first
   bar, M1 proposal) depends on it. Worth a look before the release numbers are taken.
2. **Idle target not met** (above): 1.7 ms/s over the run and 0.09 ms/s with 93 switches/s in the quiet half, against 10 ms in
   10 min. Needs the quiet run and the per-thread breakdown with names.
3. **Older log blocks (builds before `d9718a9`, same file) show a settings read race**: `WARN settings not applied: settings.json
   is not valid JSON: EOF while parsing a value at line 1 column 0` (12 lines, once every 3.4 s while the settings window was
   being used; each is followed by `settings changed: ...`, so the next read works) and one `The process cannot access the file ...
   being used by another process (os error 32)`. This is a reader seeing the file between the writer's truncate and write, or
   during the rename. It did not occur in this run (the settings window was not used). Owner row: "settings window applies each
   key live" should be watched for this in the log.
4. **Older log blocks also show `a handler was re-entered; the message is dropped`** (4 times) and **`popup: the foreground was not
   given to the popup, not even by joining the foreground thread; keyboard input will not reach it`** (once, at +1960 s of the
   previous run). Both are from earlier runs, not this one. The popup line is the open W11 finding from M1: the keyboard rows of the
   popover and About checks below must be tried by the owner with it in mind.

## Owner-only list (not run)

Everything that needs the mouse, keyboard, display setup, explorer or a game. Spec rows: `shell-design.md` section 9 W13, W12,
W15a/b, T4, W16, and `docs/qa/m0-checklist.md`. Run them on a build of the current HEAD; the dock (`dock.monitor`) and settings
window are the same ones the owner has.

- **Dock follow** (`dock.monitor = "follow"`): rest the cursor on the other monitor for 350 ms: the dock slides out and in on that
  monitor, the work area strip moves with it (check with `dbb --diag`). Expect: a quick pass (under 350 ms) leaves the dock where
  it is; dragging a window across does not move it; the slide is smooth and does not stutter; idle with a still mouse costs 0
  wake-ups.
- **Every-monitor mode** (`"all"`): a dock on each monitor; drag-reorder a pinned app on one dock and the other updates at once; switch
  the setting live between `primary`, `follow` and `all`, including while a slide is running: no stray dock, no stuck strip, no
  crash, work areas right after each switch.
- **Calendar popover** (click the clock): opens glass under the clock; arrows move by day or week, PageUp and PageDown by month,
  Home and `T` go to today, Esc closes, a click outside closes; today is highlighted; the first weekday follows the locale
  (Monday in a French locale, Sunday in en-US).
- **About popover** (dbb menu, About): shows version and licence; the Credits and Source links open in the browser; Tab, Enter and
  Esc work; focus returns to the previous window after it closes.
- **Show Windows taskbar** (dbb menu on each monitor): the taskbar appears and takes focus on that monitor; a right click on a tray
  icon keeps it open; a click on another app hides it again; it never sticks (also after Win key, after losing focus to a hidden
  window); the auto-hide state is restored afterwards.
- **Dock label pill on a bright wallpaper**: hover an icon; the label pill reads as glass, text legible on a white wallpaper.
- **Settings window**: opens with a glass base and a shadow that is click-through (clicks on the shadow reach the window below);
  maximise and snap hide the shadow; each key applied live to the bars and docks (scale, magnify, glass sliders, scheme,
  `dock.monitor`, pins); no `settings not applied` WARN in the log after use (finding 3).
- **Start and Search are not in the dock** (neither as a pinned nor as a running item).
- **App launch no freeze**: click a pinned app in the dock (cold and warm): the bounce runs, the shell stays responsive (the
  original bug).
- **Quiet idle 10 min**: owner away from the PC, one app open, no use of the bars: re-run `scripts\idle.ps1` (about 600 s) and take
  the per-thread view with names; target 0 wake-ups except 1 per minute, CPU under 10 ms in 10 min.
- **Hot-plug, DPI, fullscreen**: unplug and replug the second monitor; change the scale of one monitor; a fullscreen game or video on
  each monitor (bars drop out of topmost and come back; one cycle on DISPLAY1 was seen in earlier runs, not a pass).
- **M0 checklist**: `docs/qa/m0-checklist.md` rows (Q1 to Q32, including `--no-shell`, sleep and wake, lock and unlock) and the
  rows listed in `m1-results.md` as owner-only. Explorer restart stays skipped (AGENTS.md Safety).
- **Release build numbers**: startup, private memory and idle CPU, once (carried from M1).

## Files

`target\m15-milestone\` (not tracked): `test.log`, `clippy.log`, `idle.csv` (17 samples), `idle-run.txt`, `threads-start.csv`,
`threads-end.csv`, `secondary.png`, `scripts\` (`idle.ps1`, `threads.ps1`). `target\restructure-baseline\check-m15\out` (52 PNGs) and
`check-m15-log-*.txt`.
