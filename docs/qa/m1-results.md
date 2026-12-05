# M1 milestone results (W8, automated part)

Run 2026-12-05 (about 01:21 to 01:43 UTC, 02:21 to 02:43 local) on the owner's PC (Windows 11 build 10.0.26300, 2 monitors
2560x1440, RTX 5080), **debug build** (`target\debug`), `DBB_LOG=info`. Spec: `shell-design.md` section 9 row W8. Guard checks: W1
(commit c307dac, `crates/dbb-taskbar/src/supervise.rs`). Nothing was committed. No mouse or keyboard input was sent; our windows never
took the foreground.

Caveats that apply to every number below:

- **Debug build only.** The AGENTS.md rule forbids `--release` for iteration, so no release numbers exist yet.
- **The owner used the PC during the runs** (Valorant, Discord stream, Spotify, the settings window, menus). Idle numbers are
  therefore "busy desktop" numbers, not a quiet-desktop idle.
- **The working tree was not clean.** `git status` was clean at the start of the session, but other agents edited
  `dbb-shell`, `dbb-config`, `dbb-settings` and `dbb-win` (and `docs/shell-design.md`) while this ran. The binaries measured here
  include whatever was in the tree at 02:22 local.
- One run each; no repeat runs.

## Summary

| Area | Result |
|---|---|
| `cargo test --workspace` | pass: 1131 passed, 0 failed (3 ignored in `dbb-shell`) |
| `cargo clippy --workspace --all-targets` | pass after one trivial fix (test-only `manual_range_contains` in `dbb-shell/src/dock/magnify.rs:290`) |
| Windows taskbar hidden, bars on both monitors | pass |
| Guard checks (kill x4, restart, quit with UI) | pass, with two findings (below) |
| Startup | 0.70 s from `dbb.exe` start to the first visible bar (debug) |
| Idle CPU target (0 wake-ups, < 10 ms in 10 min) | **fail on a busy desktop**; needs a quiet run |
| Memory | 348 to 352 MB private for `dbb-shell` (debug); guard 1.3 MB, watchdog 1.2 MB |
| Owner rows (input, hot-plug, DPI, explorer restart, game) | listed below, not run |

## W8 rows

| Row | Result | Evidence |
|---|---|---|
| Full suite (workspace test and clippy) | **pass** | `target\m1-test.log`, `target\m1-clippy.log`: 22 test result blocks all `ok`, 1131 tests; clippy clean after the fix. The `cargo test` pipeline exited 1 only because PowerShell turned cargo's stderr into an error record; every result line is `ok`. The clippy fix was not followed by a second `cargo test` (assert rewritten as `(1.1..1.6).contains(&s)`, same condition). |
| Phase 1 smoke (S1 to S4 equivalent) with the shell present | **pass** | `dbb --diag` before: both taskbars visible, auto-hide off, work area 1392 tall, state file absent. During: `ABM_GETSTATE 0x1`, state file present with the guard pid. After `dbb --quit`: back to the "before" state (below). |
| Phase 1 QA Q1 to Q32 (Q3 with `--no-shell`) | **owner-only** | Needs input (Win key, maximise, flash, toast), sleep/lock, explorer kill, `--no-shell` runs. Not run. |
| Bars on 2 monitors, Windows taskbar hidden | **pass** | `run1-primary.png`, `run1-secondary.png`: no Windows taskbar on either monitor; a top bar (28 px) on each; one dock on the primary only (`DesktopButBetter.Dock` at (1006,1331,1554,1440) on DISPLAY1, none on DISPLAY2). `--diag`: both `Shell_TrayWnd` windows `visible false`. |
| Each top bar shows its own monitor's front app and title | **pass** | Primary: "dbb-settings, dbb Settings" (the settings window was in front). Secondary: "Discord, general assembly \| rawr - Discord". Two different apps at the same moment. (The primary name reads "Dbb-settings": it is the exe name, no `FileDescription`/display name; cosmetic, see findings.) |
| Work areas = monitor minus our strips | **pass** | Primary rcWork (0,28,2560,1389): 28 px top bar, 51 px bottom strip (dock scale 0.6: (79+6) x 0.6). Secondary (-2560,28,0,1440): 28 px top bar only. After quit both are (.., 0, .., 1392) again. |
| Hot-plug, DPI change, explorer restart, fullscreen game | **owner-only** (fullscreen: partial) | Explorer restart is skipped on purpose (AGENTS.md Safety). Fullscreen: the log shows `fullscreen app on DISPLAY2: bars drop out of topmost` and, in run 1, `fullscreen app left DISPLAY2: bars topmost again` (a Discord or Valorant fullscreen on the owner's own use). One observed cycle, not a QA pass; the game row stays with the owner. |
| Start; launch with bounce, activate, minimise all, close | **owner-only** | Needs mouse. |
| Magnification smooth at the monitor rate; 0 presents 1 s after the cursor leaves | **owner-only** | Needs mouse and a present counter. |
| Press; every menu by mouse and by keyboard; focus back after close; app menu actions | **owner-only** | Needs input. Side data: the owner opened a menu in run 1 and the log has `WARN popup: the foreground was not given to the popup; keyboard input will not reach it` (+89 s). That is a W11 focus finding to look at with the keyboard rows. |
| Pin import on a fresh `settings.json` | **owner-only** | Needs the owner's settings reset. Side data: pin sync on a normal start logged `0 added, 0 removed` (already in sync with the Windows taskbar). |
| Idle 10 min | **measured, target not met on a busy desktop** | Numbers below. |
| Startup time once | **measured** | Numbers below. |

## Startup (one run, debug)

Method: `target\m1-milestone\scripts\startup-probe.ps1` polls every 2 ms for visible windows of the new `dbb-shell` process.
`dbb.exe` process start 02:22:53.835, `dbb-shell` start +3 ms.

| Event | Time after `dbb.exe` start |
|---|---|
| UI process started | +3 ms |
| First visible bar window (top bar primary) | **+695 ms** |
| Top bar secondary | +710 ms |
| Dock | +726 ms |

Log view (UI clock, `dbb-shell.log`): monitors enumerated +0.06 to +0.11 s, glass GPU up +0.38 to +0.56 s, wallpaper-sampled
"top bar on" line +1.0 to +1.3 s (this is the worker result, after the first bar is already on screen). Respawns in the guard checks
(measured from the kill, so they include the respawn delay) reach a visible top bar 0.74 s (kill 1) and 0.87 s (restart) after
the trigger.

## Idle, 10 minutes (debug, owner using the PC)

Method: `scripts\idle.ps1`, one sample every 30 s for 11 min (`target\m1-milestone\idle.csv`): CPU time from `Get-Process`, private
bytes, working set, context switches = sum of the per-thread raw counters
(`Win32_PerfRawData_PerfProc_Thread.ContextSwitchesPersec`; it is cumulative, but it drops when a thread exits, so treat it as a
lower bound). No per-process context-switch counter exists in WMI.

| Process | CPU time over the run | Private bytes | Working set | Handles | Threads |
|---|---|---|---|---|---|
| `dbb-shell` | 906 ms at t=9 s to 25 000 ms at t=667 s: **24.1 s in 658 s (3.7 % of one core, average)** | 348 084 KB to 352 212 KB (+4 MB in 11 min) | 145 MB at start, then trimmed by Windows to 2 to 57 MB | 746 to 840 | 19 to 27 |
| `dbb.exe` guard | 47 ms to 78 ms (**31 ms in 11 min**) | 1.3 MB | trimmed to near 0 | 115 | 1 (3 while a check runs) |
| watchdog (`dbb.exe --watchdog`) | 31 ms, 0 added | 1.2 MB | trimmed to near 0 | 100 | 1 |

Reading it:

- Guard and watchdog are idle: 0 added CPU, few context switches (guard 924 to 4865 in 11 min).
- `dbb-shell` is **not** idle on a busy desktop. Quietest stretch (t=9 to 123 s, the owner not at the bars): 110 ms in 114 s (about
  1 ms/s) and about 290 context switches per second. A 10 s probe at the end (normal use): 31 ms CPU, about 760 context switches per
  second; the busiest thread alone 400 per second, the next two about 120 per second each. During the owner's settings-window
  session CPU rose to 40 to 100 ms/s (each slider step re-laid out the bars; the log has more than 150 `settings changed` lines in
  60 s).
- The design target (`shell-design.md` 9: "0 wake-ups except 1 per minute; CPU time under 10 ms in 10 min") is **not met** here.
  What it cannot tell is whether the wake-ups come from the desktop (title changes of Discord and Spotify arrive through
  `EVENT_OBJECT_NAMECHANGE`, window events from the tracker, ABN notifications) or from our own timers. A quiet run is needed
  (owner away, one app open) and a per-thread breakdown of the top thread.
- The first-minute "fight breaker" (below) and `re-show without event: settle check hid 1 taskbar window(s)` (6 times in 9 min of
  run 3: 01:33:11, 01:34:25, 01:35:23, 01:36:00, 01:37:37, 01:39:02) are guard-side wake-ups from explorer re-showing the taskbar.

Memory is dominated by the DX12 device (private bytes were 354 MB 5 s after start and stayed flat).

## Guard checks (run 3, `dbb.exe` plus `dbb-shell`)

Method: `scripts\kill-test.ps1` (`kill`: `TerminateProcess` on the running `dbb-shell`, exit code 0xffffffff; `restart`: posts
`WM_APP + 8` to the UI's `DesktopButBetter.Shell` window, the same message the dbb menu's "Restart dbb" posts, exit code 3). Times
are from a 2 ms poll, starting at the kill/post.

| # | Check | Expected | Measured | Result |
|---|---|---|---|---|
| 1 | Restart (exit 3, not counted) | respawn at once, taskbar stays hidden | old pid exited +246 ms, new pid +267 ms, top bar visible +872 ms; log `respawning the UI now (counted as a crash: false)`; `--diag` after: auto-hide on, taskbars hidden | pass |
| 2 | Kill 1 | respawn now, stale strips removed, new UI < 1 s | exit +76 ms, new pid +290 ms, top bar **+742 ms**; log `removed 3 stale app bar(s) of the UI` then `respawning the UI now (counted as a crash: true)` | pass |
| 3 | Kill 2 | about 1 s delay | new pid **+1138 ms**, top bar +1621 ms; `respawning the UI in 1000 ms` | pass |
| 4 | Kill 3 | about 5 s delay | new pid **+5117 ms**, top bar +5599 ms; `respawning the UI in 5000 ms` | pass |
| 5 | Kill 4 (4th abnormal exit in 5 min) | taskbar restored, guard alive without UI | log `ERROR the UI exited abnormally more than 3 times in 5 minutes; restoring the taskbar and staying alive without UI`, `restored (... shown: 2)`; no new `dbb-shell`; processes left: guard and watchdog; `--diag`: both taskbars visible, auto-hide off, rcWork 1392 on both, state file absent | pass |
| 6 | `dbb --quit` after give-up | ends the guard | `--quit` exit 0, no `dbb` left, `--diag` clean | pass |
| 7 | `dbb --quit` with the UI running (run 4) | stops the UI and restores | log `stopping the UI`, `removed 3 stale app bar(s)`, `restore: ... auto-hide off`, `restored`; every process gone after **316 ms**; taskbar secondary was still hidden and its work area still had the 28 px strip on the first `--diag` right after, both normal 3 s later | pass (see finding 2) |
| 8 | Ctrl+Shift+Win+F5 hotkey restart | restart | not run (needs input) | owner-only |
| 9 | UI hang check (`WM_NULL` unanswered, terminate) | UI replaced | not run (no safe way to hang the UI without a debugger) | not run |

Also seen in the owner's own run 1 (not driven by me): menu "Restart dbb" (`dbb-shell exits with 3`, respawn at once) and menu
"Quit dbb" (`DBB_QUIT_ALL: restoring and exiting`, restore ok, state file gone) both worked.

## Findings

1. **"fight breaker" fires on every UI start, and back-off grows over respawns.** Every start logs `WARN fight breaker: 9 hiding
   sweeps in the window, back-off 250 ms` about 1.2 s after the UI starts. Across the kill sequence the back-off doubled with each
   respawn: 250, 500, 1000, 2000, 4000, 8000 ms. The UI's own app-bar registration (`ABM_NEW`/`ABM_SETPOS`) probably makes
   explorer re-show its taskbar, which the guard counts as a fight with explorer. Effect: with a long back-off the taskbar can stay
   up longer (`--diag` right after kill 3 showed `visible true` with auto-hide on, rect y=1438, a 2 px sliver at the screen edge).
   A real fight is not the cause. Worth a look: do the UI's own `ABM_*` calls need to count toward the breaker, and should the
   back-off reset after a UI respawn?
2. **After `dbb --quit` the secondary taskbar needs about 1 to 3 s to come back.** Right after all processes were gone
   (316 ms): Shell_SecondaryTrayWnd `visible false` and DISPLAY2 work area still (.., 28, .., 1440). After 3 s: both visible, work
   area 1392. The restore itself reported `shown: 2` immediately; this is explorer catching up. Not a failure (end state
   correct), but the "within about 1 s" claim of the phase 1 checklist is about 3 s on the second monitor.
3. **Primary top bar shows "Dbb-settings" as the app name** (exe stem, capitalised) for the settings window. Cosmetic: `FileDescription`
   of `dbb-settings.exe` is not set or not read.
4. **`WARN popup: the foreground was not given to the popup; keyboard input will not reach it`** once, when the owner opened a menu
   (run 1, +89 s). Keyboard rows of W11/W8 must be checked by the owner with this in mind.

## State at the end of the run

After `dbb --quit` (run 4), 3 s later: `dbb --diag` shows both `Shell_TrayWnd` and `Shell_SecondaryTrayWnd` `visible true`
(rect y 1392 to 1440), `ABM_GETSTATE 0x0` (auto-hide off, as before), rcWork 1392 tall on both monitors, state file absent,
`instance running: no`, no `dbb.exe` or `dbb-shell.exe` left. **One `dbb-settings.exe` (pid 18964, started 02:36:54) is still
running: the owner opened it by hand during run 3; I did not start it and did not close it.** It is a separate process that does not
touch the taskbar. Nothing was hidden at any point of the cleanup; `dbb --restore` was never needed. The owner changed
`settings.json` during the run (dock scale, icon size, glass sliders, pins); `settings.json.bak` from an earlier session exists.

## Proposed targets (to confirm by the owner; update `shell-design.md` section 9 when set)

| Target | Measured | Proposal |
|---|---|---|
| UI private memory (debug) | 348 to 352 MB, +4 MB over 11 min | Budget **400 MB private** for the debug build (measured + about 15 %). Measure the release build once and set its number at measured + 10 %. Growth check: no more than +10 MB in 10 min idle. |
| Guard private memory | 1.3 MB (watchdog 1.2 MB) | **under 3 MB** each |
| Start to first bar (warm, debug) | 0.70 s (first bar), 0.73 s (dock) | **under 1.0 s** debug; re-measure release (expected faster) and tighten to measured + 30 %. |
| Respawn to new UI | 0.74 s after a kill (0 s delay) | **under 1.0 s** (as in the W1 list) |
| UI idle CPU | not measurable on a busy desktop | keep "under 10 ms per 10 min" only if a quiet run (owner away, one app) shows it is reachable; else set "under 1 ms/s with no window events" and state the window-event load separately. |

## Owner-only list (not run)

Everything that needs the mouse or keyboard, the display setup, explorer or a game. Spec rows are `shell-design.md` 9 W8 and
`docs/qa/m0-checklist.md`.

- Mouse and keyboard: Start (Windows glyph click); launch with bounce, activate, minimise all, close; magnification smooth at the
  monitor rate; 0 presents 1 s after the cursor leaves; press; every menu (dbb, app, dock icon, empty dock) by mouse and by
  keyboard (arrows, Enter, Esc, access keys); focus returns to the previous window after a menu closes (see finding 4); app menu
  actions (New window, Minimise, Hide others, Close window, Quit app); Ctrl+Shift+Win+F5.
- Settings: the settings window by hand (each page applies live), pin import on a fresh `settings.json`.
- Displays: monitor hot-plug (unplug and replug the second monitor), resolution change, DPI change.
- Explorer restart (`taskkill /f /im explorer.exe`, then restart through Task Scheduler as in AGENTS.md Safety): skipped by order.
- Fullscreen game or video entering and leaving on each monitor (one cycle seen in the log, not a pass).
- Phase 1 QA rows (`m0-checklist.md`): Q1, Q3 with `--no-shell`, Q2, Q4 to Q15, Q26 to Q32, sleep/wake, lock/unlock.
- A **quiet idle run** (owner away, nothing but the product and one app) for the idle CPU and wake-up target, with a per-thread view
  of the top thread (about 400 context switches per second on the busy desktop).
- Release build numbers (startup, private memory, idle CPU), once.

## Files

`target\m1-milestone\`: `run1-primary.png`, `run1-secondary.png` (both monitors with the product running), `backoff-primary.png`,
`backoff-secondary.png` (during the respawn back-off), `idle.csv` (the 11 min samples), `startup.txt`, `snap-early.txt`, copies of
`dbb-guard.log` and `dbb-shell.log`, `scripts\` (`capture.ps1`, `idle.ps1`, `snap.ps1`, `startup-probe.ps1`, `kill-test.ps1`).
`target` is not tracked.
