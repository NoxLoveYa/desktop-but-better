# appbar-probe (spike S1b)

Answers the `[U]` items of `docs/shell-design.md` 4.2 (app-bar reservation) with measurements, and measures what
`docs/visual-design.md` 6 needs: one dock whose bottom strip is reserved only on the monitor where the dock sits.

Run on 2026-12-04, Windows 11 build 26300, two monitors, 2560x1440 at 100 % each (`\\.\DISPLAY1` primary at (0, 0),
`\\.\DISPLAY2` at (-2560, 0)), explorer's taskbar 48 px at the bottom of both. Probe windows are `WS_EX_NOACTIVATE`
popups with alpha 70, no input is sent, the foreground window never changed (checked in `move` and `fullscreen`).
Every run ended with the work areas equal to the baseline, the taskbar auto-hide value as before (off) and
`dbb --diag` clean.

```text
appbar-probe <command> [--dpi pmv2|system|unaware] [--autohide-taskbar] [--mon N] [--moves N] [--activate]
  info              monitors, taskbars, auto-hide state, owner of each autohide slot, maximised app windows
  reserve           QUERYPOS/SETPOS rects and work area per monitor and edge, events, 5th bar on a shared edge
  kill              holder process killed; ABM_REMOVE of the dead HWND; live foreign HWND ABM_REMOVE
  fullscreen        ABN_FULLSCREENAPP delivery (a near-transparent popup covering one monitor)
  autohide          ABM_SETAUTOHIDEBAREX / GETAUTOHIDEBAREX with explorer's auto-hide on and off
  move              the bottom strip moves between monitors, four approaches, timelines
  restart-explorer  kills explorer once (taskkill /f), starts it if it does not come back, re-registers
  restore-autohide  puts explorer's auto-hide back after a run that died (value saved in %TEMP%)
```

`--autohide-taskbar` runs a command with explorer's taskbar in auto-hide (the state the phase-1 guard creates) and
restores the old value at the end. Times come from a sampler thread polling `GetMonitorInfo` and
`DwmGetWindowAttribute(EXTENDED_FRAME_BOUNDS)`; `t0` is the first app-bar call of the step.

## Answers to the `[U]` items of 4.2

| Item | Answer |
|---|---|
| `APPBARDATA.rc` physical pixels for a per-monitor-aware process (100 % and 150 %) | **100 %: measured, identical** for `pmv2` and `unaware` (the rects are the monitor rects, 2560x1440). **150 %: not measured, owner step below.** |
| App bars on secondary monitors: `rc` on that monitor's edge | **Yes, works.** `rc` = `rcMonitor` of `\\.\DISPLAY2` (negative x) is accepted, QUERYPOS cuts only that monitor's taskbar (bottom 1440 -> 1392), the other monitor's work area does not change (checked for top 37 and bottom 85 on both monitors). |
| `TaskbarCreated`: explorer forgets app bars; re-register with `ABM_NEW` | **Yes.** After the restart the work area was back to "monitor minus taskbar", our windows still existed. `SETPOS` without `ABM_NEW` is accepted but reserves nothing. `ABM_NEW` + QUERYPOS + SETPOS on all four bars restored the exact earlier work areas (about 235 ms of calls for four bars). `TaskbarCreated` reached our top-level windows 1.3 s after `explorer.exe` was started. |
| Autohide dock on the bottom edge "free while explorer's taskbar is autohide on the same edge" | **No.** With explorer's taskbar in auto-hide, `GETAUTOHIDEBAREX(bottom)` returns the taskbar (`Shell_TrayWnd` on the primary, `Shell_SecondaryTrayWnd` on the secondary) and our `SETAUTOHIDEBAREX(bottom, TRUE)` returns **FALSE**, with or without `ABM_NEW`. The reverse also loses: with auto-hide off our bar can own the edge (TRUE; a second bar gets FALSE, so one per edge holds), but `ABM_SETSTATE` auto-hide on succeeds anyway and explorer takes the slot (`GET` then returns the taskbar). Top edge: always free, works. See "Hazard" below. |
| Killing the process: does the reservation stay? | **No.** Explorer drops it by itself: the work area was back **5.4 ms** after `TerminateProcess` of the holder (the window dies with the process). |
| `ABM_REMOVE` of the dead HWND from a second process (risk K3) | Explorer **accepts it** (returns TRUE, 0.1-0.3 ms) and nothing is left to clear (already gone). Also: `ABM_REMOVE` of a **live** HWND owned by another process **works** (reservation cleared in under 500 ms, 5 ms call), so the guard can clear a hung but alive UI's strips with the stored HWNDs. K3 is mostly moot for crashes. |
| `ABN_FULLSCREENAPP` | Sent with `lParam` 1 when a monitor-covering window appears (3.7 and 21.7 ms after show) and 0 when it closes (3 ms). **Delivered only to the bars on that monitor** (both of that monitor's bars, none of the other monitor's), so it does carry the monitor implicitly. It fired for a non-foreground `WS_EX_NOACTIVATE` popup. Both runs were non-foreground (`SetForegroundWindow` was refused, foreground unchanged); a real exclusive-fullscreen game is untested. The work area does not change. |
| `ABN_POSCHANGED` | Not a single notification: **5 to 10 per change** to every registered bar, on **every monitor** (also bars on the other monitor), spread over 100 to 500 ms after a registration, and up to ~40 in a burst after an explorer restart with four bars. Plus `WM_SETTINGCHANGE(SPI_SETWORKAREA)` broadcast to every top-level window (about 8 per change). |

### Rects (100 %, taskbar auto-hide off, as built by `reserve`)

| Bar | QUERYPOS (in: monitor rect) -> out | SETPOS strip | Work area after |
|---|---|---|---|
| top 37, `DISPLAY1` | (0,0,2560,1440) -> (0,0,2560,**1392**) | (0,0,2560,37) | (0,37,2560,1392) |
| bottom 85, `DISPLAY1` | same -> (0,0,2560,1392) | (0,**1307**,2560,1392) | (0,0,2560,1307) |
| top / bottom on `DISPLAY2` | (-2560,0,0,1440) -> (-2560,0,0,1392) | same shape | same shape |
| top + bottom together | bottom QUERYPOS ignores the top strip (still 1392) | | (0,37,2560,1307) |
| 5th bar, bottom 30 px | QUERYPOS -> (0,0,2560,1307): sits **above** the dock's strip | (0,1277,2560,1307) | |

With explorer's taskbar in auto-hide (what the guard sets): QUERYPOS returns the full monitor (bottom **1440**), the
dock strip is (0,1355,2560,1440) and the work area (0,0,2560,1355). The strip is reserved from the monitor's very
edge; the hidden taskbar reserves nothing.

Timing of one registration: ABM_NEW 1 ms, QUERYPOS 0.3 ms, SETPOS 4-7 ms, then `SetWindowPos` (the rest of the 18-28 ms
the four calls took together). The work area changes **2 to 5 ms** after the first call (35 ms once, on the first
registration on `DISPLAY2`, whose ABM_NEW took 29 ms).

## Moving the bottom strip between monitors (visual-design 6)

Maximised windows tracked: three real windows of other apps (one WinUI window on `DISPLAY1`, two
`Chrome_WidgetWin_1` windows on `DISPLAY2`, read-only) and one near-invisible maximised window of ours per monitor. 6 moves per approach, alternating
the monitors, explorer's taskbar auto-hide off (a 4-move run with auto-hide on gave the same picture: A 17.5 ms calls,
work areas 4.9 ms, other apps 21.8 ms, 4/4 clean).

| Approach | Calls took (median, max) | Work areas settle (median, max) | Other apps' maximised windows settle (median, max) | Clean moves |
|---|---|---|---|---|
| **A. same bar: QUERYPOS + SETPOS on the target monitor** | **16.8, 20.1 ms** | **5.2, 7.9 ms** | **21.0, 24.9 ms** | 6/6 |
| B. same bar: `ABM_REMOVE`, then `ABM_NEW` + QUERYPOS + SETPOS | 57.2, 104.4 ms | 43.8, 94.8 ms | 96.7, 292.8 ms | 6/6 |
| C. new bar registers on the target first, then the old bar is removed | 69.5, 85.1 ms | 67.6, 86.7 ms | 82.7, 163.0 ms | 6/6 |
| D. two bars, target SETPOS 85 px then source SETPOS 0 px | 79.9, 88.3 ms | 65.8, 77.4 ms | 91.6, 123.8 ms | 6/6 |

"Clean" = every maximised window changed rectangle exactly once per move (no intermediate size, no flash of the full
monitor), the source monitor's work area went back to the baseline and the target's to the strip, and our maximised
windows ended equal to their monitor's work area. (Own windows settle later, about 49 ms in A, because they sit in the
probe's own message loop.)

What happens in A (move 1, `DISPLAY1` -> `DISPLAY2`): +2.7 ms `DISPLAY1` work area grows back; +5.2 ms `DISPLAY2`
shrinks; +18.3 and +19.5 ms the two Chrome windows shrink; +20.9 ms the WinUI window grows. All windows of all apps
that are maximised follow, in one step each. `ABN_POSCHANGED` for the moving bar arrives 160-340 ms later (6 of them).

For the 200 ms slide of visual-design 6: the whole reservation change is done about 25 ms after the call, so it can be
issued at the point where the dock is off screen (between the two slides) without a visible gap beyond one frame.

## What W4a must do

1. **Moving the strip (one dock, bottom edge): approach A.** Keep the dock bar registered once (`ABM_NEW` at start). To
   move it: QUERYPOS on the target monitor's `rcMonitor` for that bar's HWND, cut to the height (`calc::strip`), SETPOS,
   `SetWindowPos`. Never `ABM_REMOVE` + `ABM_NEW` to move it (about 3x slower: windows settle after 97 ms median, 293 ms worst). Top bars (one per
   monitor) stay registered and are never touched by the dock move.
2. **Keep the stored bar HWNDs where the guard can reach them** (K3): killing the UI clears the reservation within ~5 ms
   by itself; for a hung-but-alive UI the guard's `ABM_REMOVE(hwnd)` works cross-process.
3. **Re-register on `TaskbarCreated`**: `ABM_NEW` first, then QUERYPOS + SETPOS for every bar (SETPOS alone does
   nothing). Do the re-registration on the next message loop turn after the broadcast, not inside the handler. The
   old reservation stays reserved while explorer is dead (6 s here), then disappears when the new explorer starts.
4. **Coalesce `ABN_POSCHANGED` and `WM_SETTINGCHANGE(SPI_SETWORKAREA)`**: bursts of 5-40 messages per change arrive on
   every bar of every monitor. Mark "dirty" and run one layout after the burst (for example 100 ms of quiet, a timer
   armed on the message), and only call SETPOS when the QUERYPOS result differs from the committed rect. A
   QUERYPOS/SETPOS reply per message risks a notification loop (not tried, avoided).
5. **Fullscreen**: `ABN_FULLSCREENAPP` is delivered to the bars on the fullscreen monitor only; treat it as a trigger
   for the 4.4 rule on that monitor. Do not rely on it alone (only tested with a non-foreground popup).
6. **Autohide dock mode through `ABM_SETAUTOHIDEBAREX` cannot coexist with the guard** (taskbar auto-hide on owns the
   bottom edge slot on every monitor, and the taskbar wins the slot again whenever explorer's auto-hide is set). Drop
   that mode from M3; `overlay` plus our own reveal (the dock's own trigger window) needs no app bar. If someone still
   wants it: do the `GETAUTOHIDEBAREX` read first and register only when it returns none.
7. **Hazard, never call `ABM_SETAUTOHIDEBAREX` (register or unregister) on an edge you do not own.** After a failed
   register on an edge owned by the taskbar, `GETAUTOHIDEBAREX` reported "none" for the taskbar's slot; explorer's
   registration came back only after an `ABM_SETSTATE` off/on toggle. Unregister from a non-owner returns TRUE and
   changes nothing visible but is not safe to rely on.
8. Phase 1 R3 text can say: work area = monitor minus our strips (and minus explorer's 48 px only when the taskbar is
   not in auto-hide; under the guard it is not reserved at all, our dock strip then starts at the monitor's edge).
9. Unrelated finding: a maximised window with `WS_EX_TOOLWINDOW` ignores the work area and covers the whole monitor.
   Not an issue for bars (they are not maximised), but do not use tool windows to emulate "a maximised app" in tests.
10. `taskkill /f /im explorer.exe` did **not** restart explorer by itself within 6 s here; the shell stayed gone until
    `explorer.exe` was started (the probe starts it after 6 s). After the restart `dbb --diag` showed both taskbars
    visible, auto-hide off, rcWork unchanged.

## 150 % scaling: owner step

Display settings were not touched. To measure 150 % on one monitor (Settings > System > Display > Scale, set the
monitor to 150 %, sign out and in if apps look wrong), run in `E:\project\desktop-but-better`:

```text
.\target\debug\appbar-probe.exe info
.\target\debug\appbar-probe.exe reserve --dpi pmv2   > reserve-pmv2.txt
.\target\debug\appbar-probe.exe reserve --dpi unaware > reserve-unaware.txt
.\target\debug\appbar-probe.exe move --moves 4        > move-150.txt
```

What to read: `rcMonitor` in the `reserve` header (3840x2160-equivalent physical vs 2560x1440 logical for `unaware`), the
QUERYPOS/SETPOS rects (physical for `pmv2`, 96-dpi logical for `unaware`), whether "work after ... : true" holds, and
for a mixed 100 %/150 % pair whether `move` stays clean (the strip height 85 px is then device pixels on one monitor and
must be scaled per monitor). Put the files next to this README. Restore the scale afterwards.

## Notes on the probe

- `AutohideGuard` (`--autohide-taskbar`, `autohide`) writes the original auto-hide value to
  `%TEMP%\appbar-probe-autohide.txt` and restores it on drop; `restore-autohide` redoes it after a crash.
- `hold` is the internal child command of `kill`; it removes its bar and exits after `--secs`.
- Not measured: 150 %, a real fullscreen game or video, the taskbar's own mouse-at-edge reveal under our dock (K7,
  needs input), more than two monitors, hot-plug.
