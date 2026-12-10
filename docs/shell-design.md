# Phase 2 design: the shell (top bar and dock)

Status: design, 2026-12-04. M0 (phase 1) is built; M1 wave 0 is in progress. Section 9 plans the owner's visual
decisions of `visual-design.md`. Audience: the coordinator and the coding agents of phase 2.
Inputs: `taskbar-hide-restore.md` (phase 1), `glass-rendering-options.md`, `live-backdrop.md`, `liquid-glass-look.md`,
`glass-layers.md`, `code-structure.md`, and their "Owner decisions" sections, which this design does not reopen.

Legend: **[V]** verified on Microsoft Learn (link given, or cited in the linked doc), **[U]** unverified (field knowledge
or inference; a spike or QA case checks it), **[M]** measured in this repo (the doc and section are named).

Clean room: nothing here comes from Seelen UI's code. Where a technique is known from another shell, the doc describes
behaviour only, and `CREDITS.md` gets a line when the technique is built.

---

## 1. Recommendation

| # | Topic | Decision |
|---|---|---|
| 1 | Process model | **Two binaries.** `dbb.exe` (phase 1, small) is the long-lived **guard**: it hides the taskbar, owns the watchdog, and **supervises** the UI. `dbb-shell.exe` is the **UI**: all bars on all monitors, one process, one UI thread. A UI crash never shows the taskbar; the guard respawns the UI. |
| 2 | Windows | Per monitor: one **top bar** (app bar, reserves the top strip). **One dock** for all monitors (app bar, reserves the bottom strip of the monitor it sits on; it follows the cursor from M1.5, `visual-design.md` §6; the `overlay` and `autohide` modes float instead of reserving, §4). Each bar is a visible click-through `WS_EX_NOREDIRECTIONBITMAP` tool window plus an invisible shaped input window (`dbb_win::hit_test`, as built). Topmost, never activated. Glass menus and popovers are separate popup windows that take the foreground while open (9, W11). |
| 3 | Rendering | Per bar window, **two composition layers on one HWND**: a Windows.UI.Composition tree (non-topmost target) holds the DWM glass of option B; a DirectComposition visual (topmost target) holds one wgpu swap chain drawn by `dbb_glass::Scene`. Option B: the swap chain draws the static overlay (film, dark edge, hairlines) and the content. Refraction: the same swap chain draws the full glass over the mirror backdrop, and the DWM glass sprite is hidden. Switching is a scene change plus one sprite visibility flag. Spike S1a proves the two-target setup; fallback: our own composition swap chain inside the Windows.UI.Composition tree. |
| 4 | Content | As decided in `visual-design.md`. Dock: pinned apps + running apps grouped by AppUserModelID, icons from the shell per DPI, bar indicators, magnification, bounce, press, plain-text labels, click to launch / activate / minimise, glass context menus. Top bar: three islands ("dbb" monogram + app name + window title; clock + notification icon; status items from M3), glass app menu and dbb menu. Text through `dbb_win::text`. No tray in M1/M2; M1.5 adds "show the Windows taskbar"; a tray host only if its spike passes (M3). |
| 5 | Settings | One JSON file, `%LOCALAPPDATA%\desktop-but-better\settings.json`, hand-mapped with `serde_json` (same pattern as glass-preview) in a small pure crate `dbb-config`, watched with a change-notification handle. M1 exposes the common toggles in the glass menus; the glass settings window (separate `dbb-settings.exe`) comes in M1.5. |
| 6 | Milestones | **M0** = phase 1 (built, QA pending). **M1** = daily driver: guard supervises UI, option B glass, top bar islands, one dock with its animations, glass menus, app actions, pin import. **M1.5** = visual completion: dock follows the cursor, calendar and About popovers, settings window, "show the Windows taskbar". **M2** = refraction mode (opt-in). **M3** = tray and status items, autohide, minimise target, UI Automation. Details: 9. |

---

## 2. Requirements and constraints

| Source | Requirement |
|---|---|
| `AGENTS.md` | Event-driven, near-zero idle CPU, small memory; measure before and after. Taskbar always restorable (exit, panic, crash, logoff). Clean room. `cargo check` while iterating; tests per touched crate; desktop runs only when the brief asks. |
| Phase 1 (`taskbar-hide-restore.md`) | Guard process + watchdog + state file + `--restore`; explorer safety rules 5.7 (never synchronous calls into explorer's windows, never restart explorer). Phase 2 seam 9.5: guard on a thread, or the guard as a separate core process. Windows 11 build 26100+. |
| `glass-rendering-options.md` | Option B (Windows.UI.Composition host backdrop + effect graph) is the default; refraction (option C) is opt-in; one visual tree can hold both; A (system backdrop) and a plain tint are fallbacks. |
| `live-backdrop.md` owner decisions | Refraction source = DWM-thumbnail mirror window captured with WGC `CreateForWindow`; GPU-only hand-over; `Mailbox`; 60 fps cap; fullscreen app on the bar's monitor -> option B; fallback B; window shadows (grown thumbnails) and DWM animations (synthesised) required; no display affinity ever; acrylic windows and the Windows taskbar are known gaps (the taskbar gap goes away once it is hidden). |
| `liquid-glass-look.md` owner decisions | Dock 79 px and top bar 37 px tall at 100 %; scheme auto (backdrop luma, hysteresis 0.45/0.55, 0.25 s fade) with light/dark override; appearance slider 0..1, default 0.5; dark edge on; dispersion only toward ultra-clear; option B = DWM effect graph + static overlay. |
| `glass-layers.md` owner decisions | Glass on glass only in refraction mode; glass opacity uniform; CPU text first; icons/SVG as `ContentImage` quads, re-rasterised on size/DPI change only. |
| `code-structure.md` | Bars are plain Win32 windows (no winit); they use `dbb-glass` and `dbb-win`; the phase 1 binary `dbb` must not depend on either (512 KB target); one `windows` feature set in the root `Cargo.toml`; DX12-only wgpu for the libraries. |
| Measured facts that shape this design | Host backdrop arrives **pre-blurred, σ ≈ 30 px**, refreshed at about 31 Hz, black when cloaked [M: live-backdrop README "LB1 results", seen through a window capture]. `HTTRANSPARENT` does not pass clicks to other threads; the as-built `HitTest` (click-through visible window + shaped input window) does [M: LB1 gate 3, LB2]. `Mailbox` takes 2 frames of latency off the refraction mode [M: "LB4 results"]. Fullscreen detection by WinEvents + rectangle test per monitor works (12 ms to stop the capture) [M: LB4]. |

Not yet existing: `crates/dbb-taskbar` and `crates/dbb` (phase 1 is specified, not built). M1 depends on them.

---

## 3. Process model

### 3.1 Options

| Option | UI crash | UI hang | Size of the guard | Verdict |
|---|---|---|---|---|
| A. One process: UI + guard thread (`dbb_taskbar::spawn`) + watchdog | Watchdog restores the taskbar; the user sees the Windows taskbar until they restart | Taskbar stays hidden, UI frozen; user has no bar | n/a | Rejected: every UI bug becomes a taskbar flash and a manual restart |
| **B. Guard `dbb.exe` supervises UI `dbb-shell.exe`** | Guard keeps the taskbar hidden, removes the stale app bars, respawns the UI (under 1 s) | Guard detects it on user-intent events (3.4) and restarts the UI | Phase 1 binary + about 300 lines; still no `dbb-glass`/wgpu | **Chosen** |
| C. UI supervises a guard child | Guard dies with the job or survives; same as B but inverted | same | same | Rejected: the long-lived, safety-critical process should be the small one |

### 3.2 Roles

| Process | Started by | Owns | Never does |
|---|---|---|---|
| `dbb.exe` (guard) | user, or the HKCU `Run` value | phase 1 everything (hide, re-hide, state file, end-session restore, watchdog child); the UI child; the list of the UI's app-bar windows; autostart value | load wgpu, COM UI, or anything that can crash on a driver |
| `dbb.exe --watchdog` | guard | phase 1 6.4, unchanged | — |
| `dbb-shell.exe` (UI) | guard (`--guard <hwnd>`), or a developer (`--standalone`) | bars, rendering, window tracking, icons, settings | touch the Windows taskbar (it asks the guard) |

### 3.3 Guard <-> UI link

Plain window messages; no shared memory, no pipes. The guard's hidden window (class `DesktopButBetter.Dbb`, phase 1)
receives registered messages (`RegisterWindowMessageW`), posted with `PostMessageW`:

| Message (registered name) | From | wParam / lParam | Guard action |
|---|---|---|---|
| `DBB_APPBAR_ADD` | UI | HWND of a bar registered with `ABM_NEW` | Store it, only if the window's process (`GetWindowThreadProcessId`) is the current UI child |
| `DBB_APPBAR_DEL` | UI | HWND | Forget it |
| `DBB_QUIT_ALL` | UI (menu "Quit") | — | Restore (phase 1 5.8), stop the UI, exit |
| `DBB_REVEAL_TASKBAR` (M1.5, T4) | UI | 1 / 2 + point in `lParam` / 0 | Pause hiding, focus the primary / a monitor's taskbar; resume (3.6) |
| `DBB_UI_READY` (3.7) | UI | any HWND of the UI process | A bar is visible: the Windows taskbar may be hidden. Accepted only for a window of the current UI child |

The UI keeps the guard's process handle (`OpenProcess(SYNCHRONIZE)` from the HWND's PID) in its wait set: if the guard
dies, the watchdog restores the taskbar and the UI exits. The guard keeps the UI's process handle in its wait set
(phase 1 5.4 C already waits on handles).

### 3.4 Crash, hang, quit

| Event | Guard does |
|---|---|
| UI exits with code 0 after `DBB_QUIT_ALL` | Restore, exit |
| UI handle signalled, any other exit (crash, kill) | 1. `ABM_REMOVE` for each stored bar HWND [U: explorer accepts a dead handle; S1b checks; if it does not, the reservation lingers until explorer re-lays out, see risk K3]. 2. Respawn the UI after 0 s, then 1 s, then 5 s. 3. More than 3 abnormal exits in 5 min: restore the taskbar, log `error`, stay alive without UI (`dbb --quit` ends it). Pure policy in `dbb-taskbar::supervise`, unit-tested with a fake clock. |
| UI hung | No timer polls it. The guard already wakes on user intent: explorer's taskbar re-show (the Win key, Win+T, Win+B), `TaskbarCreated`, resume, display change. On each such wake it sends `SendMessageTimeoutW(ui_hwnd, WM_NULL, SMTO_ABORTIFHUNG, 2000)` from a short-lived worker thread [V: phase 1 rule 6 pattern]. A timeout counts as a crash: `TerminateProcess`, then the crash row. Also a guard-owned hotkey (Ctrl+Shift+Win+F5) [U: free] forces the same restart. |
| Guard crash / kill | Watchdog restores (phase 1). UI sees the guard handle signalled and exits. |
| Logoff / shutdown | Guard: phase 1 6.5. UI: `WM_QUERYENDSESSION` returns `TRUE`; `WM_ENDSESSION` sends `ABM_REMOVE` for its bars (bounded 500 ms on a worker, as phase 1) and exits. |

### 3.5 Startup, single instance, updates

- Autostart: HKCU `Software\Microsoft\Windows\CurrentVersion\Run`, value `desktop-but-better` =
  `"<install dir>\dbb.exe"`; off by default, toggled from the dock menu (the UI calls `dbb.exe --autostart on|off`, so
  only the guard binary writes the registry). Startup delay of `Run` entries is [U]; the taskbar shows until then
  (phase 1 D2 accepts the flash).
- Single instance: guard mutex `Local\desktop-but-better.dbb` (phase 1). UI mutex `Local\desktop-but-better.shell`.
  A plain start of `dbb-shell.exe` without `--guard` or `--standalone` starts `dbb.exe` and exits.
- `--standalone` (developer mode): no guard, the Windows taskbar stays, the bars register their app bars next to it.
  This is the safe loop for M1 development: a crash leaves at most a stale reservation (K3), never a hidden taskbar.
- Updates: out of scope. Later: the guard restarts the UI when `dbb-shell.exe` changes on disk; the guard itself is
  replaced at the next sign-in.

### 3.6 "Show the Windows taskbar" (M1.5, T4)

The guard can pause hiding on request: restore the windows with `ShowWindowAsync(SW_SHOWNA)` but keep auto-hide on and
the state file as is, then resume on the next foreground change away from the taskbar. This gives tray access without
any undocumented API (section 6.4, option T4).

As built (`dbb-taskbar::reveal`, `reactor`):

- The dbb menu row "Show Windows taskbar" (only with a guard; hidden in `--standalone`) posts `DBB_REVEAL_TASKBAR(1)`.
  The guard shows every taskbar window, then gives the primary taskbar the focus on its first show event (explorer
  keeps a focused auto-hidden taskbar slid in, like Win+T). Hide sweeps do nothing while the reveal runs; nothing else
  changes (no `ABM_SETSTATE`, state file as is, no app-bar change). The revealed taskbar simply draws on top of the
  dock, which is an app bar on the same edge.
- The focus goes to the taskbar of the monitor the menu was used on: the UI sends the cursor position in `lParam`
  (`wParam` 2; `wParam` 1 is the primary taskbar), the guard picks the taskbar on that monitor, else the primary one.
  Before it posts, the UI calls `AllowSetForegroundWindow(guard pid)` (the menu click gave it the foreground), so the
  focus also works while an elevated app is in front; `AttachThreadInput` stays the last resort. A pending focus request
  is dropped when another (non-taskbar) window takes the foreground more than 200 ms after the start (no late focus
  theft), goes out again on a rediscovery or display change that came instead of a show event, and is limited to one
  per second (`Policy::try_reveal_focus`).
- A foreground hook (`EVENT_SYSTEM_FOREGROUND`) exists only while a reveal runs. The reveal ends when the foreground
  moves to a window that is not the taskbar's, after it had been on the taskbar's. The window is read when the guard
  handles the change (`reveal::classify`), and counts as the taskbar's by ownership, not by a class list:
  - a window of the shell process (the process of `Shell_TrayWnd`) is the taskbar's, except the classes `CabinetWClass`,
    `Progman` and `WorkerW` (file windows, desktop). This covers the taskbars, the overflow and thumbnail windows, the
    jump lists and the XAML right-click menus;
  - a window whose root owner (`GA_ROOTOWNER`) is `Shell_TrayWnd` or `Shell_SecondaryTrayWnd`;
  - the `Windows.UI.Core.CoreWindow` of `StartMenuExperienceHost`, `SearchHost`, `SearchApp`, `ShellExperienceHost` or
    `ShellHost` (checked by process name).

  A window that is not visible, is cloaked or no longer exists changes nothing: apps give a hidden window the foreground
  right before they show a tray icon's menu. The window the user came from getting the focus back (a closing menu) does
  not end the reveal either. A dialog of the shell process (Run, a properties window) counts as the taskbar's.
- Safety: if the foreground never reaches the taskbar, it ends after 10 s. It also ends on `DBB_REVEAL_TASKBAR(0)` and
  when explorer restarts. The hide that follows is an ordinary sweep, and is not fight evidence for the breaker.
- Crash and exit paths are untouched, because a reveal changes no persistent state: quit, UI crash, guard crash
  (watchdog), logoff and `give_up` restore as without a reveal. A UI crash does not end a reveal.

### 3.7 The Windows taskbar stays until a dbb bar is visible

The guard hides the Windows taskbar only once the UI has a bar on the screen. A GPU start with cold driver caches took
17.5 s in `request_adapter` (`docs/qa/m2-results.md`, finding 2): hiding at once would leave the user with no taskbar for
that time, and a UI that makes the device on its own thread would block for it.

- A UI start (`Reactor::ui_started`) sets the wait: hide sweeps do nothing (the first sweep after the guard started
  included, so auto-hide is not written either) and the taskbar windows are shown again. The UI posts `DBB_UI_READY` once,
  when its first layout is done and at least one bar window is shown (`App::report_ready`; with both bars disabled it
  posts at once). The guard then asks for one ordinary hide sweep (`Reactor::ui_ready`), which is no fight evidence.
  A guard without a UI (`--no-shell`, exe missing) has no wait.
- A UI that exits (any reason) sets the wait again (`ui_down`): the taskbar comes back until the respawn shows a bar.
  A restart (exit code 3) therefore shows the taskbar for the 0.4 s a warm start takes.
- The UI never builds the GPU device on its own thread. The warm-up thread is waited for off-thread: at 4 s
  (`WARM_SLOW_MS`) the UI logs it once; at 60 s (`WARM_FATAL_MS`) it leaves with exit code 1, the guard counts a crash
  and respawns or gives up and restores. A hung UI thread is covered by the guard: no `DBB_UI_READY` within 90 s
  (`UI_READY_TIMEOUT_MS`) terminates the UI the same way.
- "A bar is visible" is checked at the end of every layout (`finish_layout`: the first one, the retry after explorer's
  tray hung, `TaskbarCreated`, a monitor change) and at the end of the GPU warm-up, so a bar shown late still reports.
  "No bar to wait for" is decided from what the settings ask for (`monitors::none_wanted`), never from how many bars
  exist: bars wanted but none made (every `create_bar` failed, no monitor) send nothing, and the guard's 90 s timeout
  restarts the UI or gives up and restores.
- The guard's 90 s and the UI's 4 s / 60 s warm-up deadlines start over at a resume from sleep (`UiWait::resumed`,
  `WM_POWERBROADCAST`), because the tick count includes the time asleep.
- A GPU warm-up that fails (error, panic, no thread) is started again once on the worker; the second failure ends the
  UI with exit code 1. No device is ever made on the UI thread during start-up. A device lost after start-up is made
  again on the worker too, after every window let go of the old one; if that fails, the UI restarts with exit code 3,
  which the guard does not count as a crash (5.7). Left as it was: a warm device that cannot present to the first window is replaced by one
  made on that thread (its driver is warm by then).
- Known gap: after a UI crash the Windows taskbar is shown again (`ui_down`), but the auto-hide setting the guard wrote
  before the crash stays until the next hide sweep (`sweep.rs`), so the taskbar can be auto-hidden during the wait. Left as is.
- Not done: the bars register their app-bar strips as before, so during a slow GPU start the top and bottom strips are
  reserved and empty next to the visible Windows taskbar.

---

## 4. Windows and placement

### 4.1 Windows per monitor

| Window | Class | Styles | Content | Input |
|---|---|---|---|---|
| Top bar | `DesktopButBetter.TopBar` | `WS_POPUP`; ex `WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST \| WS_EX_NOREDIRECTIONBITMAP \| WS_EX_LAYERED \| WS_EX_TRANSPARENT` | Composition only (5.2) | Click-through everywhere |
| Top bar input | `DesktopButBetter.Input` | `WS_POPUP`; ex `WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST \| WS_EX_NOREDIRECTIONBITMAP` | none | Window region = glass shape (`HitTest::shape_to`) |
| Dock, dock input (one pair in total) | `DesktopButBetter.Dock`, `...Input` | same | same | same; the input region grows over the magnification headroom while the cursor is on the dock (W7a) |
| Menu, popover | `DesktopButBetter.Popup` | `WS_POPUP`; ex `WS_EX_TOOLWINDOW \| WS_EX_TOPMOST \| WS_EX_NOREDIRECTIONBITMAP` (activatable) | Composition only | Whole glass; takes the foreground while open (keyboard), gives it back on close (W11) |
| Pinned popover | same class | same, plus `WS_EX_NOACTIVATE` on the input window (set when pinned, taken off while the user holds it) | Composition only | Whole glass; mouse only (hover, click, wheel through `MA_NOACTIVATE`) until clicked |

- **Popup host contract** (`popup/`): one **active** popup (a menu or a popover: foreground and mouse capture, closed by an
  outside click, a focus loss or a display change) and any number of **pinned** popovers, each its own windows and
  content, in a list (`popup::pin::Hosts`). Opening a popup closes only the active one. Messages are routed by the
  input window they came from (`Msg { win, raw }`; 0 = every popup). Pinning (`Content::take_pin_request`): the capture
  is released, the input window gets `WS_EX_NOACTIVATE` and the foreground goes back to the window the user had (when the
  popup still holds it or nobody does: `should_restore`). A pinned popup is never dismissed by focus loss, an outside
  press or a system change (the app re-lays it out); a press on it **engages** it: it takes the foreground (the user just
  clicked us) and the keyboard works until the user goes elsewhere (`Lost::Disengage`, no close); a press holds the
  mouse capture until the button goes up (a slider drag goes on outside); the pointer leaving is learned from
  `TrackMouseEvent(TME_LEAVE)` (armed on the first move, no polling). Esc (the content's close) closes it; unpinning
  makes it the active popup again. `popover::open` for a widget that is pinned closes that popover instead. An active
  popup whose content answers `Content::holds_mouse() == false` (the launcher's panel, `start-launcher.md` 8.1) takes no
  capture at open, so the bars hear the cursor while it is open; a press inside it holds the capture until the button goes
  up, a click on another program closes it through the loss of the foreground, and a press on a bar closes it
  (`popup::dismiss_unheld`, called by the app before the bar handles that press).
  `popup::sync_pinned(present, fullscreen)` (called on every fullscreen or monitor change) closes the ones on a monitor
  that is gone and hides the ones on a monitor with a fullscreen app; `popover::relayout_pinned` makes them again at
  the new scale after a monitor change (from the latest request: the anchor is where the bar item was). Idle cost: none
  (no timer but the calendar's midnight one, a redraw only on a content or hover change).

- `WS_EX_TOOLWINDOW`: no taskbar button, not in our own dock [V: The Taskbar, "Managing Taskbar Buttons"]; not in
  Alt+Tab [U].
- `WS_EX_NOACTIVATE`: clicks never take focus from the user's window. A click still makes our process the one that
  received the last input event, which is one of the documented conditions that let `SetForegroundWindow` succeed, so
  the dock can activate apps [V:
  [SetForegroundWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow)
  remarks].
- `WS_EX_TOPMOST`: bars stay above normal windows; dropped while a fullscreen app runs on that monitor (4.4).
- `WS_EX_LAYERED | WS_EX_TRANSPARENT` on the visible window and a region on the input window: the as-built
  `dbb_win::hit_test` design, the only one that passed the click-through tests [M: LB1 gate 3, LB2].
- Window rectangle = glass rectangle + film/shadow margin (about 9 px below a 79 px dock, 4 px below a 37 px top bar
  at 100 % [U: from the look doc's 18 px at 160 px, scaled]). The margin is visible (film) but click-through.
- DPI: per-monitor-v2 manifest (`dbb_win::dpi`). All sizes are `base_px * dpi / 96`, rounded; hairlines follow the
  look doc's DPI rule. `WM_DPICHANGED` on a bar: recompute the bar's layout from the monitor, ignore the suggested
  rectangle (app bars place themselves), re-rasterise icons and text.

### 4.2 App-bar reservation

App-bar API facts [V: [Application desktop toolbars](https://learn.microsoft.com/en-us/windows/win32/shell/application-desktop-toolbars)]:
register with `ABM_NEW` (callback message); propose with `ABM_QUERYPOS`, commit with `ABM_SETPOS`, then move the
window; redo on `ABN_POSCHANGED`; send `ABM_ACTIVATE` on `WM_ACTIVATE` and `ABM_WINDOWPOSCHANGED` on
`WM_WINDOWPOSCHANGED`; drop to the bottom of the z-order on `ABN_FULLSCREENAPP` (open) and restore on close;
`ABM_REMOVE` before destroying. Any number of app bars may share an edge; the taskbar stays outermost on its edge.
Only one autohide app bar per edge.

| Bar | Edge | Reserved strip (`ABM_SETPOS` rect) | Window rect inside it |
|---|---|---|---|
| Top bar | `ABE_TOP` | full monitor width × 37 px (scaled) | the strip + film margin below (overlaps windows, click-through) |
| Dock, M1 mode `reserve` | `ABE_BOTTOM` of the dock's current monitor only | full width × (79 + bottom gap 6) px (scaled) [U: gap is a starting value] | centred, as wide as its content at full magnification, + margin; as tall as the strip + magnification headroom + label (the part above the strip overlaps windows, click-through at rest) |
| Dock, mode `overlay` (M3) | none (not an app bar) | — | floats over maximised windows |
| Dock, mode `autohide` (M3) | **Not `ABM_SETAUTOHIDEBAREX`** (S1b: explorer's auto-hide taskbar owns the bottom slot on each monitor, so the call fails while the guard runs; never call it on an edge we don't own). `overlay` + our own rule instead | — | hides **only while the foreground window covers the dock's glass on the same monitor** (below); while hidden, revealed by the `WM_MOUSEMOVE` of a topmost trigger window along the bottom edge (`dock.reveal_zone_px` tall, event-driven), hidden again on `WM_MOUSELEAVE` + 400 ms if the rule still says hide |

- `autohide` rule (as built, `dock/dodge.rs`, `dock/autohide.rs`): each dock is judged against the **front window of its
  own monitor**, and hides only while that window overlaps its glass at rest (shown position, not magnified). The front
  window of a monitor is the foreground (focused) window when it is on that monitor (it touches the monitor's rectangle;
  a window that spans two counts for both); for a monitor the focus is not on, it is the window last active there
  (the apps model's front app of the monitor, `Model::front_on`: the same "counts as a taskbar window" rule, not
  minimised; read when it is on the screen). Not the top of the z-order: a small always-on-top window that was never
  activated (picture in picture, a sticky note) is not the front. So a hidden dock stays hidden while its app is still maximised there, whichever
  monitor has the focus; with `dock.monitor = all` a window maximised on one monitor hides only that monitor's dock.
  The dock stays visible when other windows are behind its front one, when its monitor has no window (the front window
  was minimised, closed, hidden or cloaked: it comes back after the reveal delay below), and when the desktop, Start/
  Search or another shell surface has the focus **on its monitor** (the Start flyout or a taskbar: its frame says
  where; the desktop windows span every monitor and say nothing, the monitor's own front window decides, which is none
  while the desktop is in view). A shell focus on monitor A leaves the dock of monitor B judged by B's front window.
  Overlap uses `DWMWA_EXTENDED_FRAME_BOUNDS` (no invisible resize border). A focused window of ours (a menu, a
  popover) changes nothing: the docks keep their state. Holds (cursor on the dock or trigger, a drag, an open dock menu)
  keep the dock up as before; a dock revealed by the edge under a cover hides 400 ms after the cursor leaves only if the
  cover still holds. No new hook: the fullscreen watcher's foreground-scoped hooks (`Scope::Foreground`) also post
  `WM_APP_FOREGROUND`; the app reads the foreground window and walks the z-order once per message (foreground change,
  the foreground window's show/hide/minimise/restore/cloak, and the **end** of its move or resize,
  `EVENT_SYSTEM_MOVESIZEEND`). The apps tracker posts it too when a tracked window of **any** monitor is minimised,
  restored, destroyed, hidden, cloaked, shown or ends a move (the front window of an unfocused monitor goes away). No
  `EVENT_OBJECT_LOCATIONCHANGE` (idle cost): a window dragged over the dock hides it when dropped, not during the drag.
  A maximise or snap that runs no move/size loop (caption button, Win+Up) sends none of these events, but the apps
  tracker's shell hook window hears `HSHELL_GETMINRECT` / `HSHELL_MONITORCHANGED` and posts `WM_APP_FOREGROUND` (plus one
  second read 50 ms later through a one-shot timer set only by these two messages, the rectangle may not be final yet).
  Known gap: a window moved or resized by program alone (`SetWindowPos` from the app or a tool) says nothing, and the
  dock follows at the next foreground event [a `LOCATIONCHANGE` hook scoped to the foreground window would close it at the
  cost of wake-ups from busy windows]. The **root owner** of the focused window counts too (a Save As or Properties
  dialog of a maximised app does not bring the dock up: covered when either frame overlaps the glass). The Alt+Tab and
  Task View host (`XamlExplorerHostIslandWindow`, `MultitaskingViewFrame`, `TaskSwitcherWnd`) changes nothing (switching
  apps is not "the desktop has the focus"). A cover that **ends** brings a hidden dock back only after 150 ms
  (`autohide::REVEAL_MS`, one-shot through the dock's timer, cancelled when a cover returns): switching between two
  maximised apps, or minimising one with another maximised behind it, does not bounce the dock.

- `autohide` trigger (as built, `dock/autohide/zone.rs`, `dock/trigger.rs`): a band along the bottom edge of the
  monitor, `dock.reveal_zone_px` tall (1 to 40, default 8; logical pixels of the monitor's DPI, not scaled by
  `dock.scale`), across the glass at rest (`metrics.glass_w`, centred) plus 16 logical px on each side; the cursor does
  not have to touch the edge. One window, so a visit is still two messages (plus the coalesced moves below while the
  dock is up). The band takes no clicks of the windows
  below it, but only where the dock stands once it is up (scrollbars, status bars, resize borders of maximised windows
  elsewhere are as before). The glass stands `bottom_gap` above the edge and the band reaches into its lower rows: the
  band is whole while the dock is hidden or on its way (the cursor stays on it while the glass rises under it), and
  once the dock is settled shown the window gets a region without the rows of the glass at rest (`zone`'s `cutout`,
  the glass's own width, not the room the magnified glass grows into), so the dock takes the cursor and its clicks
  there. The gap rows under the glass and the 16 px margins stay the trigger's **while the dock is shown too**, so the
  cursor just under the dock still holds it up; they also lie under the grown icons of a magnified dock, so the trigger
  posts its button presses and releases (`wm::TRIGGER_BUTTON`) and the dock takes the ones that land on what takes its
  input (`View::route_click`, via `input_holds`): a click on a magnified icon works during the 200 ms reveal (the
  eased rectangle of the frame on the screen) and while the dock is hovered (the raised icons are in its input region).
  A button release is the dock's only when the dock holds the matching press (`State::holds`; a press that began on the
  dock and ends in the gap rows is settled, a release whose press was the band's opens no menu). A click that lands
  elsewhere in the band, the margins beside the glass included, is eaten, as the band always did. The trigger never activates. The band
  follows the dock's width, monitor and DPI with the layout (`View::sync_trigger`, which raises it over the topmost
  windows) and changes shape with the phase (`reshape_trigger`, `SWP_NOZORDER`: no raise per slide); `check_trigger`
  raises it when a hidden dock's trigger is covered. A topmost window that sits on the same edge, the touch keyboard
  for one, can therefore overlap the band after the layout raised it: it takes the cursor over its own pixels, and the
  next layout or a covered hidden trigger puts the band on top again. Nothing polls. `dock.reveal_zone_px` alone
  changes only the band (`DockUi::set_reveal_zone`, a hook), no layout. `REVEAL_MS` is not a
  reveal delay of the cursor: the cursor reveals at once (first move, or the dwell below); `REVEAL_MS` only holds the
  dock down for a cover that ends (150 ms, unchanged). The slide is 200 ms ease-out, and the hover effect of the icons
  rides the same value (visual-design.md 1, "Auto-hide reveal"). `View::sync_cursor` reads the cursor once per frame of
  the slide and when the trigger reports; Windows may post a synthetic move to the window that ends up under a cursor at
  rest, but not reliably (regions, layered windows), so the dock does not wait for it. The reading says "entered" or
  "left" by `hover_holds` (glass, raised icons and the strip under them, see the next item), which is false off the
  dock's monitor (the sliding window reaches below its bottom edge,
  over a monitor stacked there; the input region is cut to the monitor like the visible window's clip). **While the dock
  hides it only hears leaves**: an enter from the glass sliding down over a cursor at rest would turn the hide into a
  reveal and the glass would rise, pass the cursor, and go down again, for as long as the cursor stays (a lower
  monitor, or `reveal_zone_px` under the scaled `bottom_gap`). The same holds for the system's own echo: every
  `SetWindowPos` of the slide makes Windows post a move to the window under a cursor at rest, and the input window
  forwards it; the dock remembers where the cursor was when the hide began (`View::hide_cursor`) and drops a forwarded
  move to exactly that point while it hides (`View::is_echo`). A move to another point still brings it back. When the
  dock settles shown with the hover on, the input window's `TME_LEAVE` is armed (`GlassWindow::arm_leave`), because
  that window never saw the cursor move, but only when `WindowFromPoint` finds that input window under the cursor:
  armed from anywhere else (the gap rows, the click-through margin) Windows posts the leave at once, and the next move
  of the cursor arms it by itself.
  When another monitor lies right under the span (`autohide::monitor_below`) the band is an edge the cursor passes
  through on its way there: the reveal then waits for the cursor to rest `DWELL_MS` (150 ms, `TME_HOVER`,
  event-driven) instead of the first move, so a slow move down to the lower monitor does not flash the dock. A hidden
  dock that follows the cursor to another monitor jumps (no slide) and is not drawn while hidden; the reveal draws it
  once.
- Dock hover area, the strip (owner, 2026-12-07; `dock/ui/strip.rs`; auto-hide and reserve modes, not overlay: an
  overlay dock keeps the glass only, `View::strip_in_input`): a cursor below the dock, between the
  bottom of the glass and the monitor's bottom edge, counts as hovered and magnifies the icons from its x, exactly as on
  the glass (the curve depends only on x; the label of the icon above it shows too, with the same delays and preview
  rule). The area is the glass (and the raised icons while hovered, the same columns) down to the window's bottom, and
  below the window only the **band's columns** (`zone.bounds.left..right`, the glass at rest ±16 px; `View::band_below`)
  down to the monitor's edge: the trigger is all that reports those rows, so a column it does not cover would keep the
  hover on with nobody to end it. Who tells the dock: **the input window** for the rows of its own window under the
  glass, across the hover's columns (its region reaches the window's bottom, `View::strip_span`, only when the dock
  auto-hides or reserves; the window is the glass plus `min(film, bottom_gap)` rows below it, so a gap up to the 9 px
  film is covered whole and a taller one only that far; a reserve dock has nothing else there), and
  **the trigger** for its band while the dock is up (Revealing or Shown, `View::trigger_feeds`): the trigger window
  also posts its `WM_MOUSEMOVE` (`trigger::Event::Move`, `lParam` 2 of `wm::TRIGGER`, `Trigger::set_moves`, coalesced
  to one in flight per window through a user-data bit, `Trigger::take_move`; none while hidden or hiding, so nothing
  changes at rest). The handler reads the cursor from the system (`sync_cursor`, `View::cursor_moved`): an enter or
  leave as before, and a move at the cursor's column while the hover stays on. When the band touches the window's rows
  (`zone.top <= window.bottom`) the strip runs on to the monitor's edge across the band's columns; a small zone under a
  tall gap leaves dead rows between them, which are not the dock's. The trigger's own leave is heard when something other
  than the trigger or the dock's input window lies under the cursor (a window that went topmost over the band,
  `View::covered_leave`), so the hover cannot stay on with nobody reporting. The trigger's moves are skipped while the
  dock hides (it hears only leaves, which the slide's frames read); while it rises they follow the cursor's x, and its
  enter does too. A drag carried from the glass into the strip hears the input window's leave, which cancels it. The hand-over is seamless: the hover is "inside" on both sides of the border,
  so crossing it either way sends no leave and enter and resets no spring; the leave of the input window that the
  system posts when the cursor goes on to the trigger is dropped (`View::is_handover`: the dock is up, the window under
  the cursor is the trigger, the cursor is in the hover area), but heard when anything else is under the cursor (a
  menu, a window). Leaving the area downward (the next monitor) or sideways ends the hover with a trigger move, as
  before, including the leave timer. Everything of the reveal work stays: the echo filter, no enter while Hiding, the
  monitor clip, the leave arming (a cursor resting in the strip while the dock hides does not bring it back). **Clicks
  are not widened**: a press in the strip is eaten (the input window's `View::eats_strip_click`; the trigger's
  `route_click` as before), a release of a press the dock holds is still its own. A possible follow-up: let a click in
  the strip hit the icon above it.
- `autohide` log (info, `dock::autohide::notes`, at most 24 lines a minute for all docks, the rest counted into the next
  line): one line per phase change (`revealing: <reason>`, `shown`, `hiding: <reason>`, `hidden`; reasons: Start, the
  cursor, a hold, a cover that ended, the leave time), and `reveal refused` with every input of the rule when the cursor
  entered the trigger or Start opened and the dock is still hidden, or a trigger window belongs to no dock. Every reading
  of the front windows also checks that a hidden dock's trigger is what `WindowFromPoint` finds at its place (explorer's
  auto-hide taskbar leaves a 2 px sliver at the same edge, a picture-in-picture window can go topmost after it): when
  another window is there, the line `the trigger is covered by window ... (class)` is logged and the trigger is raised.
- All `SHAppBarMessage` calls are synchronous calls into explorer. Rule (as phase 1 5.7.6): skip them while
  explorer's `Shell_TrayWnd` is hung (`IsHungAppWindow`), retry on the next `ABN_POSCHANGED` or `TaskbarCreated`.
- `APPBARDATA.rc` is in physical pixels for a per-monitor-aware process [U: S1b at 100 % and 150 %].
- App bars on secondary monitors: `rc` on that monitor's edge [U: S1b with two monitors].
- `TaskbarCreated` (explorer restart): explorer forgets app bars [U]; re-register every bar (`ABM_NEW` again), but only when
  explorer's taskbar window or process differs from the one the bar registered with (`appbar::on_taskbar_created`). The
  message also comes from other senders (`tray-host --rebroadcast`, explorer after a DPI change, third-party tools): then
  the registrations stand (`ABM_NEW` answers FALSE for a registered window) and only `SETPOS` is sent again. An `ABM_NEW`
  that answers FALSE with explorer's window there is followed by one `ABM_REMOVE` + `ABM_NEW`. A `QUERYPOS` that got no
  answer commits nothing and the layout is retried (`Placed::Retry`).
- Phase 1 R3 ("work area = monitor") becomes "work area = monitor minus our strips" while the UI runs. QA Q3 of phase 1
  is then checked with `--no-shell`. (Follow-up edit to `taskbar-hide-restore.md`, not done here.)

### 4.3 Monitors

- The UI keeps `Vec<MonitorBars>` keyed by the monitor's device name (`MONITORINFOEXW.szDevice`). On
  `WM_DISPLAYCHANGE`, `WM_DPICHANGED` of any bar, `WM_SETTINGCHANGE(SPI_SETWORKAREA)` and `TaskbarCreated`, post one
  coalesced `WM_APP_MONITORS`; the handler enumerates (`EnumDisplayMonitors`), diffs (pure function, unit-tested:
  added, removed, moved, rescaled), creates or destroys bars, re-runs the app-bar placement.
- Default (`visual-design.md` §6): a top bar on every monitor, each showing the front app of its own monitor; **one
  dock** with all apps (pinned + running on any monitor). M1: the dock sits on the primary monitor (`dock.monitor =
  "primary"`). M1.5 (W13): `"follow"` moves it to the cursor's monitor after a 350 ms dwell, with a slide out and in
  (about 200 ms each); its app-bar strip moves with it (one `ABM_SETPOS` on the new monitor, S1b), so maximised windows
  on both monitors resize once. If the dock's monitor disappears, the dock goes to the primary monitor. `"all"`: one
  dock per monitor (each its own bar, strip, magnification, label and menus; same items on all; one frame clock; a
  drag-reorder on any dock writes `dock.pinned` once). Hot-plug adds or removes docks; the cursor source is off.
- Cursor-monitor source for `follow` (W13, decided after spike S1c): raw mouse input (`RIDEV_INPUTSINK`) on a
  message-only window of the UI thread (`dbb_win::cursor_monitor::CursorWake`). It is idle-free: 0 wake-ups with the
  mouse still. The WinEvent hook on `OBJID_CURSOR` was the first choice but cannot be filtered at the source and woke
  the thread 120 to 390 times a second from other windows' location changes (S1c). Raw input reads the position one
  event late and misses `SetCursorPos`, so a `WM_INPUT` only arms a 40 ms one-shot check (when none is armed); the
  check reads `GetCursorPos`, maps it to a monitor with the cached rects and drives the dwell rule
  (`cursor_monitor::Dwell`, pure): another monitor arms a 350 ms one-shot timer, going back cancels it, and the timer
  re-reads the cursor when it fires (so a jump by `SetCursorPos` is still caught). No move while a mouse button is
  down (the timer asks again every 100 ms). The source exists only with 2+ monitors and `follow` on, and is dropped
  while a fullscreen app is in front (`dock::follow::wanted`). Known gaps: a game with a captured mouse wakes it for
  device motion (it is paused while that game is fullscreen); pen and touch are not seen. Rejected: `WM_MOUSEMOVE`
  (reaches only our windows); `WH_MOUSE_LL` (every mouse event of the system waits for our UI thread, and Windows
  drops a hook that times out [V: LowLevelMouseProc remarks]); thin trigger windows on shared edges (eat clicks at the
  edge; a fast move skips them); polling (banned).
- The slide (`DockUi::move_to`): the window moves down until its top is at the monitor's bottom edge (200 ms,
  ease-out, the frame clock), the reservation moves (`placement::layout_with`: one `QUERYPOS` + `SETPOS` on the target,
  same registration), the window is placed below the new monitor's edge and slides up (200 ms). A window region
  (`GlassWindow::set_clip`) cuts the part below the monitor's bottom edge so it never shows on a monitor underneath [U:
  not seen yet with a vertical monitor layout]. With animations off the dock jumps. `--sim-cursor <monitor>@<s>,...`
  (`--standalone`) replaces the cursor by a script for desktop checks without the mouse.
- A per-monitor filter for the dock ("windows on this monitor only", via `HSHELL_MONITORCHANGED`) is a later setting.

### 4.4 Fullscreen apps

Per monitor, the rule of the spike's `fullscreen.rs` [M: LB4]: the **front window of the monitor** is visible, not
minimised or cloaked, not ours, not a shell window, not click-through, has no `WS_CAPTION`, and its extended frame bounds
cover the monitor (`dbb_win::backdrop::fullscreen::is_fullscreen_window`). The front window of a monitor is the one the
auto-hiding dock reads (4.3, `dock::dodge`): the foreground window when its centre is on the monitor, else the window last
active there (`Model::windows_on`, the first one that is on the screen). So a game on monitor B stays fullscreen while the
focus is on monitor A, on one of our bars, menus or popovers, or the desktop (owner, 2026-12-06: a click on
the tray chevron of the first monitor brought the bars of the second back over the game; log: `fullscreen app left` 1.7 s
after it began, with the game still running). A normal window that has the focus on B itself, in front of the game, does
bring B's bars back. So does a **shell surface that opens on B** (`Focus::Shell`: Start and search, the quick settings,
the input switcher, the tray overflow; classes `Windows.UI.Core.CoreWindow`, `ControlCenterWindow`,
`TopLevelWindowForOverflowXamlIsland`, `NotifyIconOverflowWindow`, `Shell_InputSwitchTopLevelWindow`; owner decision,
2026-12-06): its monitor is read with `MonitorFromWindow`, not the frame centre, and is not fullscreen while the surface
has the focus; every other monitor keeps its own front window. The desktop and the taskbars (`Progman`, `WorkerW`,
`Shell_TrayWnd`) say nothing about any monitor. A focused window that **covers** a monitor makes it fullscreen, so a
borderless window spanning two monitors makes both fullscreen; one that does not cover a monitor but has its centre on
it makes that monitor not fullscreen; a focused window whose centre is on another monitor leaves the monitor to its own
front window (the order in `fullscreen::judge`). Without the apps tracker only the foreground window decides.
`fullscreen::judge` is the pure rule; `fullscreen::Reading` reads the foreground window and the front window of every
monitor once per event, and `on_foreground` hands that one reading to both the fullscreen rule and the auto-hiding docks
(`dodge::read`). Every layout or settings pass
(`layout_all`, `apply_settings`) ends with `apply_z_order` from the monitors' states, and the states change only through
that rule, so a toggled tray row or a changed setting never puts a fullscreen monitor's bars back on top. Triggers: `EVENT_SYSTEM_FOREGROUND`, show/hide/destroy, minimise, cloak, move/size end, location change of the
foreground window (the dock's WinEvent hook, 6.2), the window model's changes that post `WM_APP_FOREGROUND` (a window of any monitor closed, hidden, minimised or moved: a game that ends behind the focus is noticed there, the foreground hooks never hear it; `on_foreground` judges every monitor again and the hysteresis below applies) and `ABN_FULLSCREENAPP` (S1b: `lParam` 1 on open, 0 on close, 3 to 22 ms
after the window appears; sent only to the bars on the fullscreen window's monitor, so it identifies the monitor; still
used as a trigger for the rule, not as its only input). While true on a monitor: its bars drop out of topmost (`SetWindowPos(HWND_BOTTOM, SWP_NOACTIVATE…)`) and switch
to option B (refraction source paused, owner decision). Leaving waits 500 ms before restoring topmost (LB4's hysteresis
note, 150 ms there; a game launcher that re-creates its fullscreen window left gaps just above that and the bars flapped).

**Start over a fullscreen app (owner, 2026-12-06: "the win key should bring the dock + win menu even if I'm focused in a
fullscreen app").** The hysteresis is for a game that goes away; Start opening on the monitor is not that. While Start or
search (`top_bar::start_monitor`: the host window of `start_is_front`, its monitor by `MonitorFromWindow`; read into
`fullscreen::Reading::start`) is the foreground window, the monitor is not fullscreen (`Focus::Shell`) and
`FullscreenState::observe_start` restores its bars **at once**, with no 500 ms wait: dock and top bar go back to topmost
(`apply_z_order`), above the game. When Start closes and the game is in front again the monitor is fullscreen again at
once (`observe(true)`, as always) and the bars drop below it. Other shell surfaces (quick settings, input switcher, tray
overflow) keep the delay. An exclusive-fullscreen game may minimise on the Win key; that is Windows' behaviour.

**A cloaked shell surface does not count (owner log, 2026-12-06, VALORANT on the primary monitor).** After Start closes
over a game that does not take the focus back, Windows leaves Start's host window (`SearchHost.exe`, class
`Windows.UI.Core.CoreWindow`) as the foreground window, closed and cloaked (`DWMWA_CLOAKED` = `DWM_CLOAKED_SHELL`). Such a
window says nothing about any monitor, like the desktop and the taskbars: `fullscreen::read_focus` gives `Focus::Clear`
for a shell surface that is cloaked, hidden or minimised (`surface_focus`), and `top_bar::start_window` (so
`start_is_front`, `start_monitor`, `Reading::start`) is `None` for a cloaked host (`start_front_of`, `StartFront::Closed`).
The monitor of the game stays fullscreen (no top bar over it), the auto-hiding dock is not held up as "Start open", the
hover labels are not held back, and a click on the top bar's Windows glyph opens Start instead of reading it as a toggle.
The cloak event is one of the foreground hooks' triggers, so the state is read again when Start closes.

**The launcher over a fullscreen app (owner, 2026-12-09: "Win summons the top bar, the dock and the launcher on the monitor
that has the mouse").** Our own launcher panel is treated like Start, but it follows the mouse. The rule is
`FullscreenState::observe_panel` (`fullscreen/summon.rs`, pure: `Input { reach, panel, here, away, start_here, hook_failed }`); the app
reads the panel (`launcher::summon`), the cursor and the last click once per judging (`App::summon_facts`).

- **Which monitor.** The panel opens on the monitor with the cursor (`panel::open`, `start::point`; the Win key, Win+Space,
  Ctrl+Esc and the logo all arrive there). A monitor with no fullscreen app only gets the panel, as before.
- **While the panel is open**, the bars of the monitor with the cursor are topmost at once (`Step::Restore`, no 500 ms wait),
  and an auto-hiding dock there is revealed (`DockUi::start_on`, the call Start uses); the bars of every other monitor with a
  fullscreen app stay down. When the cursor crosses to another monitor, the panel follows it
  (`start-launcher.md` 8.1) and so do the bars: the monitor it left drops out of topmost (`Step::Hide`), the one it entered comes
  up. A game on a monitor the cursor never enters keeps its bars hidden.
- **Any open panel holds its monitor's dock** (owner, 2026-12-10), with or without a fullscreen app there: while the panel is
  open, the auto-hiding dock of the monitor it is on (`App::follow_sent`: where it opened or was last told to follow) is
  revealed through `DockUi::start_on` with the reason "the launcher is open" (`summon::held_dock`: Windows' Start first, then
  the panel's monitor, then the summon's). When the panel follows the cursor, the hold moves with it (the new monitor's dock
  slides in, the old one goes back to its own rule); when it closes the dock does too. No new timer, hook or thread.
- **When the panel closes** with a click on one of our windows (the dismissing click landed on a bar: `Ports::press_on_ours`;
  that press closes the panel and the bar then acts on it: `start-launcher.md` 8.1) or with a pick that hands the
  foreground to an app (`gives_foreground`: also when the close arrives as a dismissal, the app having taken the focus during
  the close run), the bars **stay** (`Summon::Bars`). Windows then hands
  the foreground back to the game, and that is not the end of the summon (the trap: hiding there would leave the bars gone
  under the user's second click, and a menu of a bar that closes the same way would hide them under a pick). Any other close
  (Esc, a click anywhere else, the focus going away) ends the summon at once: the game is in front again, the bars drop
  (`observe(true)`, at once).
- **While the bars stay** (panel closed) they end when: the cursor leaves the monitor; a click lands on a window that is not
  ours (a click into the game); the game becomes the foreground window again after another window had it (Alt+Tab: a
  reading with the game behind another app, then the game in front); or no fullscreen app is the front window of the monitor
  any more (the app a pick started is: the plain rule goes on from there). The foreground the panel's close gives back, and the
  one a bar's menu gives back, are neither. An Alt+Tab from the game to itself cannot be told from them; the mouse rule ends
  it. A click on a menu item of a bar that closed the menu before the app read the click counts as a click into the game.
- **One mouse hook for all of it** (`fullscreen/mouse.rs`, `WH_MOUSE_LL` on a thread of its own, so a busy UI thread never
  makes Windows drop it): installed while the panel is open or a summon is active (`mouse::wanted`), removed when neither is.
  Its procedure compares the cursor with the monitor rectangle it was aimed at and posts one `WM_APP_FOREGROUND` when the
  cursor leaves it (once; the UI aims it at the monitor the cursor reached, or, when the cursor is on a monitor the app's
  list does not hold, at the monitor the system puts it on: never at another one, which would wake the UI at every move; a
  cursor that cannot be read leaves the aim as it is and summons no monitor), and records where a button went down and
  posts the same message. It never blocks, moves the cursor or sends input, and passes every event on. If the hook cannot be
  installed, a close never keeps the bars (nothing could end them). The thread runs at time-critical priority: Windows removes
  a low-level hook that misses its `LowLevelHooksTimeout` without any call or message that says so, so a removed hook cannot be
  detected cheaply (no polling is added); the priority is the defence. Starting it waits at most 100 ms for the hook; the
  thread and the UI settle a wait that runs out through one state (`PENDING` / `RUNNING` / `ABANDONED`), so a hook is never
  left installed with nobody to end it. The summon follows the cursor monitor read once per judging (`App::sync_summon` is
  given the cursor of the judging); the panel is told about a monitor only when it changes.
- **A game that is not in front: the bars follow the mouse** (owner, 2026-12-09: "if the mouse is not in the fullscreen game
  monitor the top bar and dock should hide on this screen and come back if the mouse comes back as long as we're not focused
  in the game"; `Summon::Hover` in the same state machine). While a monitor's front window is a fullscreen app that is **not
  the foreground window** (`Reach::Behind`: another app has the focus; `Reach::Ours`: a real window of ours has it; a transient
  reading, `Reach::Unsure`, is neither) and the panel is not open:
  - **the cursor enters the monitor**: the top bar and dock come up at once with the summon-in run (`Step::Restore`,
    `Move::In`) and an auto-hiding dock is revealed (`start_on`, as for the panel); `summoned()` is true even when the bars
    were never down (`Step::None`), so the dock is held;
  - **the cursor leaves it**: the summon-out run, then the topmost drops (`Step::Hide`, `Move::Out`);
  - **the game becomes the foreground window** (`Reach::Game`): the bars hide as always (the out run when they were up through
    this rule) and stay down whatever the mouse does, until the focus leaves the game again (Alt+Tab, a click on another
    app) with the cursor on its monitor; the launcher summon (panel open, `Summon::Bars` after a close) applies as above and
    the panel takes the hover over without a new run. A game that closes ends the rule without hiding anything.
  - **The mouse hook is wanted for it too** (`mouse::wanted(panel_open, summoned, watching)`): while any monitor has a
    fullscreen app that is not the foreground window. It is aimed at the monitor the cursor is on, so its one wake-up covers
    the cursor entering the game's monitor (leaving the other) and leaving it. No hook while the game has the focus and the
    panel is closed, and none without a fullscreen app: gaming does not pay for a hook.
- **A front window that is a pixel short still counts** (owner log, 2026-12-09: with our panel in the foreground a 2560x1440
  game read `0,0,2560,1439`, style `0x15030000`, ex style `0x200000`, so `covers` failed, the reach was `Clear`, the plain restore
  ran, nothing was summoned and the auto-hiding dock was never held; with the game focused it reads `0,0,2560,1440`: the game
  probably leaves a pixel for an auto-hiding taskbar when it loses the focus). Each monitor's `FullscreenState` remembers
  the window last judged fullscreen there (`Candidate::hwnd`, `FullscreenState::game`). That window, **as the front window
  only** (`Source::FrontNear`), may be up to `SLACK_PX` = 2 px short per edge (`fullscreen/judge.rs`). Any other window, and
  the foreground test, keep the exact cover, so a borderless window that leaves a pixel on purpose is never taken for a game.
  The memory is forgotten when no verdict is made and the monitor's front window is another one or none (the game closed or
  went behind another window); a shell surface over the game does not forget it. The memory is kept while the same window is the front window, even
  when it is focused and short (the game regrows to 1440 only after it took the focus, and `EVENT_OBJECT_LOCATIONCHANGE` is not
  watched); its known cost: a borderless app that was once exactly full-screen and is now 1 to 2 px short still counts as
  full-screen when it is behind. The restore timer uses the memory too (`App::known_games`).
- **A transient focus starts nothing** (`Focus::Ours` against `Focus::Keep`). `Focus::Ours` is a real, visible window of ours
  (a bar, a menu, a popover, the panel): it counts like another app for the cursor (`Reach::Ours`). `Focus::Keep` is a
  transient reading: no foreground window for a moment, the Alt+Tab or Task View host, `ForegroundStaging`, a window of ours
  that is hidden, minimised or cloaked but still the foreground one. It gives `Reach::Unsure`: no hover starts, no hover or
  held summon ends because of it (the cursor leaving still ends a hover, the hook wakes for it), and the mouse hook is kept as
  it was (`App::watching` is not recomputed from it). The open panel still summons.
- **No hook, no hover.** If the mouse hook could not be installed (`mouse::failed`) a hover never starts (`Input::hook_failed`):
  nothing would end it. The failure is read before a judging installs the hook, so the first hover may start anyway: a
  running hover ends at the next judging once the failure is known (`FullscreenState::hovered`). The hook sees a move before
  `GetCursorPos` reflects it, so on a crossing it stores the point (`mouse::take_crossing`); a judging uses it as the cursor
  while it is at most 100 ms old **and on a monitor of the list** (`pick_cursor`): the point comes before Windows clamps the
  cursor, so pushing into a screen edge with nothing beyond it can give `(x, -1)`, which is on no monitor; the `GetCursorPos`
  read is used then, and the bars do not drop as the user reaches for the top bar.
- **The same function judges and is tested.** `fullscreen::judge_monitor` (reading + panel/mouse facts + state, giving the
  verdict, `Reach`, `Input` and `Step`) is what `App::judge_fullscreen_with` calls for each monitor and what the chain tests
  (`fullscreen/panel_tests.rs`, with the real frames, among them the `0,0,2560,1439` one) call.
- **The panel's judging is logged** (`launcher open, judged: <device>: focus ..., front (<hwnd>: frame style ex), reach,
  remembered <hwnd>, slack used <bool>, here, summon, bars`): one line each time what it found changes while the panel is
  open (`App::note_panel_judging`), so a summon that does not come can be traced to the window the rule read
  (`Reading::describe`). The dock's own line says why it comes up (`dock autohide <device>: revealing: the launcher is open`,
  `... the cursor is on a game monitor`, or Start's reason).
- **The bars' motion** (owner, 2026-12-09: "animate in and out instead of popping"; `fullscreen/presence.rs` is the pure
  rule, `app/bars_anim.rs` the app's side; unit-tested, not yet seen on the desktop). Only what a summon does is animated; a
  game that starts, Start over a game and the 500 ms restore stay instant, as before.
  - **In** (`Step::Restore` of a summon): the bar goes topmost **out of sight** (value 0) and runs to 1. The top bar slides
    down from just above its monitor's top edge, the dock up from just below the bottom edge, both with opacity 0 to 1 on
    the glass and on the overlay (text, icons). An auto-hiding dock keeps its own reveal (`DockUi::autohides`, `start_on`).
    Timing and easing are the dock's reveal: `Anim::slide`, 200 ms, ease-out, scaled by `motion.speed`.
  - **Out** (`Step::Hide` of a summon: the cursor left, a click into the game, another monitor): the reverse run plays first
    **while the bar is still topmost** and the topmost drops when it ends (`Outcome::Arrived(Move::Out)`), also when the game
    already has the foreground. An auto-hiding dock goes out with the same run (its own hide would drop it at once).
  - **Turned round**: an `In` during an `Out` (or the other way) starts a run from the value the bar has, with no jump; its
    length is the share of the way left, at least a fifth of 200 ms.
  - **Instant**: motion off (`motion.animations`, Windows' animation setting, no frame clock), a bar that was not on top, a
    fullscreen app that is not a summon's doing, the summon-in of a dock with its own reveal.
  - **Opacity and shift, one mechanism.** The window never moves and nothing is drawn again: `GlassWindow::set_presence`
    sets an offset and an opacity on the **root of each of the two trees**: the glass sprites' root container (Windows.UI
    .Composition: `Visual::SetOffset`, `SetOpacity`, `dbb_win::comp::GlassTarget::set_presence`) and the overlay's root visual
    (DirectComposition: `SetOffsetY2` and `IDCompositionVisual3::SetOpacity2`, `OverlayTarget::set_presence`; the visual is
    asked for that interface once, and without it the overlay only slides). In refraction the glass is drawn in the overlay,
    so one opacity covers both modes. The window clips what leaves it, so a top bar shifted up by its height is gone and a
    dock shifted down by its height is under its monitor's edge, with no clip of ours and no `SetWindowPos` (no app-bar
    notification, the input window stays). Cost per frame: four property sets and two commits, no GPU frame. Not chosen:
    moving the windows (what the dock's reveal does; it needs the clip and the input region at every step), and a fade in the
    scene (it would draw every frame on the GPU).
  - **Frames.** The top bars' clock (`TopBars::frame_clock`, `WM_APP_TRAY_FRAME`) is shared: each bar's `Presence` has an
    `Animator` that holds it exactly while its run is on, `on_bars_frame` runs after the top bars' own handler for the same
    message, and `motion.fps_ratio` (`FrameLimit`, per monitor) decides which ticks draw; the tick that ends a run always
    draws. At rest nothing holds the clock: no timer, no thread wake.
  - **Where it hooks.** `judge_fullscreen_with` notes a move when `observe_panel` returns `Hide` for a monitor that was
    summoned, or `Restore` for one that is; `apply_z_order` settles each bar with it (`BarsAnim::settle`: value, then
    topmost). While a bar goes out, `sync_refraction` does not pause its refraction. A bar that is out is at value 1 behind
    the game again (reset after the drop), so a plain restore needs nothing.
  - **Hand check** (nothing here was run on the desktop): the in and out of both bars over a game on the primary and on a
    second monitor, in glass and in refraction mode; that the opacity interface exists on the target Windows (the log is
    silent, an overlay without it slides without a fade); no flash at the start of an in; the dock (not auto-hiding) with
    hover and magnification mid-run; a turn-round with the cursor going in and out; `motion` off.

---

## 5. Rendering

### 5.1 Pieces

| Piece | Where | Count |
|---|---|---|
| wgpu instance, adapter, device, `LayerPipelines` | `dbb_win::surface::LayerDevice` | 1 per process |
| Windows.UI.Composition `Compositor` + `DispatcherQueueController` (`DQTYPE_THREAD_CURRENT`, UI thread) | new `dbb_win::comp` | 1 per process |
| `DesktopWindowTarget` (non-topmost) + glass `SpriteVisual` with the host-backdrop effect brush, rounded clip | `dbb_win::comp` | 1 per bar |
| DirectComposition device; target (topmost = TRUE); one visual; wgpu surface from that visual (`SurfaceTargetUnsafe::CompositionVisual`, wgpu 30) | `dbb_win::surface` (new constructor) | 1 device per process, 1 target + visual + surface per bar |
| `dbb_glass::Scene` in Layer mode | `dbb-shell` | 1 per bar |
| Refraction source (mirror, WGC session, shared ring, tracker, animator) | `dbb_win::backdrop` after WP-L | 1 per bar, only in refraction mode |

Why two targets on one HWND: a window takes at most two composition targets, one topmost and one not; the topmost one
draws above the other [V: [CreateTargetForHwnd](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-createtargetforhwnd)].
wgpu's built-in `DxgiFromVisual` takes the non-topmost slot itself (`CreateTargetForHwnd(hwnd, false)` in wgpu-hal
30.0.2 `dx12/dcomp.rs`), so the shell creates the DComp target itself with `topmost = TRUE` and hands wgpu the visual.
Whether a Windows.UI.Composition target and a DirectComposition target share those two slots on one window is [U]:
spike S1a.

| Host option | Code | Risk | Verdict |
|---|---|---|---|
| **R1. WinComp target (glass) + DComp topmost target (wgpu swap chain)** | small: `dbb_win::surface` gains a "from visual" constructor | coexistence [U] | **Chosen if S1a passes** |
| R2. One WinComp tree: our own `CreateSwapChainForComposition` on wgpu's D3D12 queue, buffers wrapped with `texture_from_raw` (as LB4's `share.rs`), shown through `ICompositorInterop::CreateCompositionSurfaceForSwapChain` | about 300 lines of unsafe present code; we own resize, Mailbox (`Present(0, 0)`) | documented route [U for wgpu details] | Fallback |
| R3. Two windows (glass window under a content window) | z-order pairing, double app-bar logic | drift during moves | Rejected |

### 5.2 Option B (default)

```
bar window (HWND)
  WinComp target, non-topmost
    root ContainerVisual
      glass SpriteVisual          rect = glass rect; clip = CompositionRoundedRectangleGeometry (radius)
        brush = effect graph over CreateHostBackdropBrush()       (DWMWA_USE_HOSTBACKDROPBRUSH on the window)
        or   = CompositionColorBrush (tint)                        when transparency effects are off
  DComp target, topmost
    visual -> wgpu swap chain (premultiplied, AutoVsync)
      Scene: overlay-only glass item (film, dark edge, hairlines, shadow) + content quads (icons, dots, text)
```

- Effect graph: as the look doc's "What maps to the effect graph": optional extra blur, saturation, veil as an
  arithmetic composite of the blur and its grayscale plus a colour source. The effect descriptions are Win2D-style
  `IGraphicsEffect` objects that we implement in Rust (`IGraphicsEffect`, `IGraphicsEffectSource`,
  `IGraphicsEffectD2D1Interop`) [U: effort; S1a builds the smallest one]. Gaussian blur in composition [U, as in the
  options note].
- **Blur floor.** The host backdrop arrives pre-blurred at σ ≈ 30 px [M: LB1, through a window capture; on screen U].
  So option B cannot show the clear end of the appearance slider (σ 1.5 to 3 px at 160 px). In option B the slider
  maps to the veil and tint only; the clear look needs refraction. Owner question 2.
- **Scheme auto in option B.** The host backdrop cannot be read back [V: CreateHostBackdropBrush remarks, cited in the
  options note], so the backdrop-luma rule has no input. Option B follows the Windows app theme
  (`UISettings.ColorValuesChanged`) when the setting is `auto`. Owner question 1.
- Transparency effects off (`UISettings.AdvancedEffectsEnabled`, `AdvancedEffectsEnabledChanged` [V:
  [AdvancedEffectsEnabled](https://learn.microsoft.com/en-us/uwp/api/windows.ui.viewmanagement.uisettings.advancedeffectsenabled)])
  or energy saver on (`PowerManager.EnergySaverStatusChanged` [U]): the glass sprite gets the tint brush; the
  overlay stays (its `b0` comes from the tint, look doc). Refraction mode also falls back to B + tint in both cases
  (owner question 6).
- Overlay: needs the **overlay-only glass variant** in `dbb-glass` (look doc "How the overlay would be produced": the
  glass pass without the body, writing `(C, alpha)` for hairlines and film). It reads no backdrop and needs no blur
  chain; the `Scene` gets a 1×1 dummy backdrop. Redrawn only on a change of size, DPI, scheme, appearance or content.
- Present mode `AutoVsync` in B: one frame now and then, latency irrelevant.

### 5.3 Refraction mode (opt-in, M2)

- Source: the M2 thumbnail mirror with grown thumbnails (shadows) and the animator (`live-backdrop.md` LB2b), lifted
  into `dbb_win::backdrop` by WP-L. GPU-only hand-over (LB4 ring + fences); the capture's D3D11 device is made on the
  wgpu adapter's LUID.
- Per bar: `Scene` with full glass items reading the backdrop texture (glass on glass allowed), content quads on top;
  surface reconfigured to `PresentMode::Mailbox` (`dbb_win::surface::choose_present_mode` already offers it, with a
  fallback to `AutoVsync`); frames paced to 60 fps by a one-shot timer that exists only while a frame waits (LB4
  `pacing.rs` semantics).
- Scheme auto uses the backdrop luma on the CPU, as decided (`dbb_glass::scheme`). The read-back never blocks the UI
  thread: one copy of every piece's rectangle into one reused buffer, `map_async`, looked at with `PollType::Poll` a few
  milliseconds later or at the next frame; a result for an older canvas is dropped.
- The DWM glass sprite stays in the tree, hidden.
- The UI thread only makes the mirror window. The tracker thread, the capture device, the ring, the capture session and
  both `DwmFlush`es run on a worker (`ThumbnailMirror::start_async`, adopted with `poll_start` when the worker wakes the
  app); a suspension keeps the capture device and the ring, a move needs no wait for the tracker (frames carry the
  tracker's `laid_out` region), and a dock slide pauses the source. The capture keeps its 1 ms `MinUpdateInterval`
  (an interval near the refresh period drops frames); the 60 fps cap is the window's `FrameCap`. The first-frame
  deadline (2 s) runs from the end of the worker, which has its own limit of 10 s.
- **Menus and popovers refract too** (owner, 2026-12-05; before, they stayed option B and the calendar looked like a flat
  frosted panel next to a liquid dock). A popup window is a `GlassWindow` in popup mode and has the whole machinery of a
  bar window: the mode machine of 5.4, its own source, the scene with full glass items, the pixel gate, the luma scheme.
  What differs:
  - **When it has a source.** Only while the window is shown (`show_popup` starts or resumes it, `hide_popup` pauses it
    through the machine's `Paused` phase, as a fullscreen app does). A popup opens in option B at once and swaps to
    refraction at its first source frame (5.4, B -> refraction); a popup that closes before that cancels the start with
    its windows (the mirror's worker sees the flag), and nothing is left but the one-shot timer being set again. A
    cascade has **one source per level** (the simplest thing that stays correct: each level has its own region, its own
    scheme and its own hand-over); a submenu that closes is suspended, not destroyed, so opening it again resumes the
    session, and so does the next popup (see Cost, below). A level that never opens never has a source. The first frame takes as long as a dock's start (two `DwmFlush`es
    and the worker, 0.55 s measured for the dock): a menu is in option B for about that long. Not measured for popups
    yet.
  - **Never in its own capture.** The mirror lists the windows below it, and the popup is above the bars, so every bar
    and every other popup window is "behind" it unless left out. A popup's source therefore skips **every window of our
    process**, by process id, whatever the z-order and whenever the window was made (`MirrorOptions::skip_own_process`,
    `windows_set::is_left_out`; the tracker also ignores their events, so a popup shown or hidden rebuilds nothing). That
    covers the popup's own cascade (a submenu does not capture its parent, nor the parent's film and shadow), the popups
    opened before it (a pinned popover under a menu), the bars, and a bar made later by a hot-plug. A glass of ours is
    never what a popup refracts: the user sees the wallpaper and the programs through it. (Before, the list was fixed
    when the source started; with parked windows that reach a new popup it could not be right.) Our other processes
    (`dbb-settings`) are programs like any other and do show.
  - **Scheme.** With `glass.scheme = auto` the popup's window measures the backdrop under its own glass
    (`GlassWindow::look().scheme`) and the content draws with that (`Content::paint` gets the window's look, and the host
    paints again when it moves: `Host::after_backdrop`). Until the first frame it has the dock's scheme (`popup_look`,
    rounded to 0 or 1), which is also where its cross-fade starts, so the swap does not jump; `popup_look` applies to
    option B only. A submenu can be dark over a light parent when the window under it is dark.
  - **Legibility.** The popup's glass is the one of the dock (`glass_params` of the same `Look`: appearance, opacity, veil
    and tint by scheme), and the content quads are drawn over it with the plates and inks of the scheme in use, as the top
    bar's text is over its strip. No separate rule.
  - **Pinned popovers** keep their source while pinned. Frames and presents are the pixel gate's: none while nothing
    behind the popover changes. **Wake-ups are not**: a source is a tracker thread and a capture device whose driver
    thread wakes 72 times a second, so a pinned popover costs about what the dock's source costs at idle, and **not**
    "near zero" (docs/qa/m2-results.md finding 3: dock source 176 against 99 context switches/s; the capture device's
    wake-ups are not changed by anything below). **One hook thread for all sources** (owner decision, 2026-12-05;
    `dbb_win::backdrop::win_event_hub`): the system calls a hook thread for every window event and for the pointer's own
    location events, not only for the windows behind a popover, and each source used to have a hook thread of its own
    (measured on the owner's desktop while in use, one run: quiet, 1.6 to 1.8 Mcycles/s per thread; busy, about 690 to
    790 callbacks/s and 60 to 70 Mcycles/s per thread, so three sources cost three times as much). Now the
    process has **one hook thread** (a registry of subscribers: the hooks are on while at least one source is active
    and off when none is; a parked, one-pixel or fullscreen-paused source does not count), which drops what no tracker
    can use (pointer and child-window events, anything that is not a top-level window), asks the process of a window once
    for the sources that leave our own process out, and posts the rest as thread messages to the source's own tracker
    thread. A tracker keeps its window set, region and thumbnails; only the event intake is shared. Measured
    (`what_idle_hook_threads_cost`, 8 s per reading, one run, a handler that only counts, hub thread included, a
    synthetic load of about 505 callbacks/s and 59 top-level window events/s because the desktop was quiet at the time:
    `DBB_SYNTH_EVENTS=70 DBB_SYNTH_NOISE=700`): own hooks per source 61.6 / 127.4 / 193.0 Mcycles/s for 1 / 2 / 3
    sources; shared hub 69.5 / 74.3 / 79.0 (the hub 65 and about 4.5 for each source on top). The first source is about
    13 % dearer than before (one more hop); the second and later add about 4.5 instead of about 62. The tracker's
    own work per structural event (`EnumWindows` and a diff) is still paid by each tracker and is not in these numbers.
    Quiet desktop: nothing wakes any of the threads (0.0 Mcycles/s). They pause with a fullscreen app on their monitor
    (they are hidden then) and resume with it.
  - **Fallbacks** as for the bars: failure (no frame in 2 s, device lost, capture closed), a fullscreen app on the monitor,
    transparency effects off, high contrast and energy saver give option B or the tint, and a retry trigger (unlock,
    display change, any system change) starts a failed source again. The app tells the popups the same facts it tells the
    bars (`popup::set_backdrop_facts` in `App::sync_refraction`).
  - **Cost, and the pool of parked windows.** One source is one mirror window, one tracker thread, one capture session
    with its ring and a texture of the window's size plus the blur reach. Every capture session leaks about 0.56 MB of GPU
    memory inside Windows (docs/qa/m2-results.md finding 1), so a popup does not make its windows on open and destroy them
    on close: when it closes, the windows that hold a source are **parked** (hidden, the mirror suspended like a bar's
    under a fullscreen app: thumbnails dropped, hooks off, a window of one pixel, no frames) in a pool of at most six
    (`popup/pool.rs`), and the next popup takes them (`Host::build`). The pick is reported before any window is touched.
    - **Size buckets.** A session has the size of the region, and a new size needs a new session, so a popup window is the
      glass and its film grown to whole 128 px at the right and bottom (transparent, click-through, no input; the glass
      stays at the window's top left). A window a little larger than a popup needs (at most one bucket) serves it at its
      own size and never shrinks while the popup is open, so a submenu of another size over the same level costs no
      session and no swap to option B. Matching: same size and monitor, same size, smallest that fits, nearest.
    - **Release.** A parked window is released a minute after it was parked (the same minute as the capture devices of
      `device_pool`): menus come in bursts, and a parked capture device's driver thread wakes 72 times a second, which
      must not go on for ever. The one deadline timer of the app covers it (`popup::backdrop_deadline`); no polling. The
      pool is also released when refraction ends (setting, transparency, high contrast, energy saver), when the monitors
      change and when the app ends. A source that really stops (release, failure) ends its capture session and hook thread on
      a thread of its own; only the windows are destroyed on the UI thread.
    - **Measured** (unit level, `popup::pool` test `fifty_menus_need_far_fewer_capture_sessions_with_buckets_and_a_pool`,
      the same 50 menus with submenus of five sizes for both policies): 136 capture sessions before, 28 after. In the
      product `popup pool:` lines at debug level give the sessions started so far (`dbb_win::backdrop::capture::sessions_started`).
    - **Bars keep their sessions too** (`glass_window/refraction/hold.rs`). `glass.mode` leaving refraction parks a bar's
      source for a minute (suspended as under a fullscreen app) instead of ending it; coming back within the minute resumes
      it, and after it the source ends in the background (the one deadline timer covers it). A margin change (`glass.blur`,
      `glass.appearance`) is not a new session: the region's growth is the running session's, in 32 px buckets, and only
      a need above it makes a new one (with half as much again, so a slider dragged upward crosses few), or a need under
      half the area that has been the same bucket for 10 s. The trace counts `sessions` (id 0 a new source, 1 a new size).
    Not measured on the desktop (it was in use): the open-to-liquid time of a menu (a parked session resumes with a settle
    job, one `DwmFlush`, instead of a start: expected a few frames).

### 5.4 Switching modes at runtime

| From -> to | Steps |
|---|---|
| B -> refraction (setting on, or fullscreen ended) | Start the source. Keep B showing. On the first source frame: replace the overlay-only glass items with full glass items, draw, present, and hide the glass sprite one compositor frame later (commit). The worst case is both visible for one frame, never neither (the two trees commit separately). |
| refraction -> B (setting off, fullscreen, dock slide, source failure, transparency off, energy saver) | Show the glass sprite and commit; one compositor frame later swap the scene to overlay-only items, draw, present (`AutoVsync`); pause or stop the source (`CMD_PAUSE`, which also cancels animations and parks the clock). Both visible for one frame at worst. |
| Source failure detection | No frame within 2 s of a start, device lost, capture closed (secure desktop, UAC): B, then retry on the next trigger (unlock, display change, setting toggle). |

### 5.5 GPU device sharing and idle cost

- One wgpu device for every bar on every monitor (DComp composes across adapters [U]); one `LayerPipelines`; images
  are per `Scene`. Multi-adapter laptops: the capture device must sit on the wgpu adapter; a monitor on the other
  adapter costs DWM a cross-adapter copy [U]. Device lost: rebuild device, pipelines, scenes and swap chains from the
  model (the model holds no GPU objects).
- Device removal (a driver reset, TDR): 5.7.
- Idle, option B: 0 frames, 0 wake-ups except the clock (one-shot coalescable timer to the next minute,
  `SetCoalescableTimer` [U: tolerance value], re-armed on `WM_TIMECHANGE` and resume). DWM's cost for the host backdrop
  is [U]: measured in S1a and in the M1 milestone.
- Idle, refraction: 0 frames when nothing behind changes [M: LB4 A4]; `dwm.exe` +2.8 points and the app 2.9 % with
  content animating behind a 200 % top bar [M: LB4 A5]; accepted by the owner.

### 5.7 Device removal (driver reset, TDR)

Seen 2026-12-07: NVIDIA event 153 (`nvlddmkm`) eight times in a morning while gaming; the bars stayed white until the
owner chose "Restart dbb". wgpu only learns that its DX12 device is gone when one of its own calls fails, and an idle
bar makes none, so the log had no "device lost" line and nothing rebuilt. Now every layer that can notice a removal does,
and all of them end in one flag (`Shared::lost`, `gpu/device.rs` `flag_removed`), logged once at warn as
`GPU device removed (<where>, reason <…>): rebuilding`:

| Where | What tells | Notes |
|---|---|---|
| `device watch` | `dbb_win::gpu_watch::watch_removal`: a fence with an event registered for `u64::MAX` on the thread pool | The driver sets every fence to that value when it removes the device. Nothing runs and no thread waits while the device lives. The reason is `GetDeviceRemovedReason`. |
| `wgpu callback` | `set_device_lost_callback` | After any failed wgpu call. |
| `present` | the swap chain stays `Lost` after a reconfigure | `Outcome::Lost`. |
| `capture device` | `SourceCounters::device_removed` and `removed_reason` (the device pool's `RegisterDeviceRemovedEvent`, reason read from the device) | Logged once for all windows, with the real reason: `GPU device removed (capture device, reason <…>): the sources start again on a new one`. Each source fails and posts a retry (`msgs::post_retry_refraction`), not a system pass: the glass device is not touched; its own watch tells when that one goes too. |

The flag posts `WM_APP_SYSTEM`. D3D12 gives one device per adapter to a process, and `D3D12CreateDevice` for that adapter
does not give a new device while the removed one is still referenced (wgpu then falls back to the software adapter, or
fails). So the replacement waits until nothing holds the old device:

1. `App::on_system` (`app/shell.rs` `replace_lost_device`) takes the lost `Shared` out of `CURRENT` (`device::retire_lost`;
   the lost state lives in its own thread-local, as a `Weak`) and has every holder let go: each bar and dock window
   (`GlassWindow::drop_gpu`, also the ones not placed yet), the popups' windows and the pool of parked popup windows
   (`popup::drop_gpu`). Per window (`glass_window/draw.rs` `drop_lost_render`): the refraction source and a parked source
   stop (their textures live on the old device), the render is dropped, and when the driver removed the device the
   overlay visual is emptied (`OverlayTarget::clear_content`: the dead swap chain would show white), so the bar shows
   **option B** (the DWM glass, which does not depend on wgpu); the model stays dirty. Log, per window, at warn:
   `glass window 0x…: the GPU device was removed: dropping its GPU side`.
2. The replacement starts (`warm::rebuild_lost_device`, once for all windows) only when the old device has no holder
   left (`device::count_holders`): the renders (`Weak::strong_count` of the old `Shared`), plus every `GpuHandles` copy
   (each carries a `dbb_win::backdrop::holders::HolderToken`, one count of `Shared::holders`; the copies live in the
   `mirror-stop` threads, which take 0.45 to 1.4 s, and in cancelled `mirror-start` threads), plus the source threads
   running (`holders::running_workers`: the capture session's end drops ring textures that hold the device too). If
   something still holds it, nothing starts and the log says once per loss, at warn: `GPU device lost: N holder(s)
   (renders, device handles, source threads) still hold the old device; the new one waits for them`. Windows wait
   (`warming()`; `acquire` returns Err without a worker). The check runs again on events: a dropped token and an
   ending source thread post `WM_APP_SYSTEM` (`replace::holder_gone`; armed only while a replacement waits, so the
   normal stop of a source posts nothing, and coalesced), and in any case a one-shot app timer (`TIMER_REPLACE_RETRY`,
   200 ms) looks again: it is armed while a replacement waits or the popup list was in use (`popup::drop_gpu` returned
   false), for a holder that posts nothing, and it ends with the wait, at the latest at the 60 s deadline (item 4). Otherwise, at info: `GPU device lost: a new one is made on the worker thread; the bars show the DWM
   glass meanwhile` (a present that failed on a device the driver did not remove logs a neutral `GPU device replaced
   (not removed by the driver)`). A source is never started on a lost device: `retry_refraction` first drops a lost
   render (`check_device`) and does nothing while a device is lost, and `start_source` refuses a lost render.
3. The warm-up worker makes instance, adapter, device and pipelines after a wait of 750 ms (the driver may still be
   resetting; never on the UI thread, where the call can block; the wait is skipped when the old device is not removed,
   which is an adapter switch after a display change: no wait, the overlay keeps its last frame, nothing is logged as
   lost). It looks at the slot after the wait and builds nothing when the UI is already leaving. Its end posts
   `WM_APP_SYSTEM`, which redraws every bar; each makes its swap chain on the new device (`glass GPU: <adapter>`), the
   lost state ends, and refraction starts again at that pass (the retry trigger).
   **Never the software adapter, when hardware is there.** While a lost device is replaced the worker refuses a device
   that is on the software adapter (`wgpu::DeviceType::Cpu`, WARP) when the old one was hardware and DXGI still lists
   the old adapter or any hardware adapter, and (when the driver removed the old device) one on another LUID than the
   old one's while DXGI still lists the old adapter, unless that LUID is the adapter that drives the display now
   (`gpu_pick::display_adapter_luid`) (`device::Expect::rejects`, pure and tested; the LUID is kept in the lost state;
   DXGI is read only when the answer needs it). When DXGI lists no hardware adapter (a driver that does not come back,
   a remote session) the software device is the only one there is and is taken: a restart would take it too. A device
   made on the UI thread after the warm device could not present (`new_shared`) is judged the same way. The rejection
   is an `Err` of the warm-up, logged at warn (`GPU replacement rejected: adapter "…" (LUID …): …`): the retries run,
   and the fourth failure restarts the UI, whose fresh process gets the hardware device. An adapter switch after a
   display change has another LUID on purpose and is not refused for it; it has one retry.
   A failed install (the warm device cannot present and the device made on the UI thread fails too) is stored in the
   slot as a failed warm-up (`replace::fail_install`) and posts `WM_APP_SYSTEM`, so the retry or the restart applies and
   `warming()` never stays true for a worker that does not exist.
4. The worker is started again up to 3 times after a failure. The 4 s / 60 s warm-up deadlines also cover this warm-up
   and the wait for holders: `on_system` arms them once per loss (`replace::warm_deadline_due`; a pass per holder that
   lets go does not push the 60 s back). At the 60 s deadline, or at a fourth failure, with a device still lost the UI
   ends with **exit code 3** (restart, `Quit::Restart`, never `Fatal`): the guard respawns it at once and does not count
   it toward its three crashes in five minutes (`Supervisor::on_exit`; only a UI that lived under 1 s counts it as a
   crash). Restarts have a looser budget of their own, so that a GPU that never comes back cannot leave the user without
   a taskbar: more than 10 exits with code 3 in 10 minutes (`MAX_RESTARTS`, `RESTART_WINDOW_MS`) make the guard give up
   and restore the Windows taskbar, like the crash budget (`Action::GiveUp`). A first warm-up that fails twice, and a
   stuck first warm-up, still end with exit code 1 (counted).

Rebuilds are event driven: the holders post `WM_APP_SYSTEM` when they let go, the worker posts it when it is done, and the
one-shot 200 ms timer exists only while a replacement waits for a holder that posts nothing; there is no polling loop.
The capture-device removal retry (`post_retry_refraction`) is coalesced (one message in flight, like `post_foreground`) and
logged once per removal.

Hypothesis, not proven: dbb's GPU work is small (about 15 µs of GPU time per frame per bar, `DBB_TRACE`), so it is
unlikely to cause the resets itself; the recovery makes sure a reset by something else (a game, the driver) does not leave
the bars white.

Check on a development run (second instance, secondary monitor only):
`dbb-shell --standalone --only-monitor DISPLAY2 --simulate-removal 5 --run-secs 30` removes the glass device after 5 s
(`ID3D12Device5::RemoveDevice`, our own process only). The log must show `simulate-removal: the glass device was removed`,
`GPU device removed (device watch, reason DXGI_ERROR_DEVICE_REMOVED (0x887A0005)): rebuilding` once, one `the GPU device
was removed: dropping its GPU side` per window, `GPU device lost: a new one is made on the worker thread`, then `glass
GPU: …` for the new device on the same adapter, and the bars drawn again with no white bar in between.
Tests: `gpu_watch` in dbb-win and `glass_window::gpu::tests::removal` in dbb-shell; the two that remove a device are
`#[ignore]` (D3D12 gives one device per adapter to a process, so a removal reaches the other tests): run them alone with
`cargo test -p dbb-win gpu_watch -- --ignored` and `cargo test -p dbb-shell removal -- --ignored`. The shell's one builds
the new device in the order of the app (a device made while the old one is held is not on its adapter) and after the last
holder let go (the same adapter again).

---

## 6. Content

### 6.1 Dock layout and behaviour

Starting values at 100 % (all in `settings.json`): glass height 79 px, icon 56 px, spacing 8 px, side padding 12 px,
bottom gap 6 px, corner radius from the look defaults. Layout is a pure function `(items, dpi, monitor) -> rects`,
unit-tested. Pinned apps first, a separator, then running apps that are not pinned. With `dock.start_button` a Start item
comes before all of them (`dock::items::with_start`: first slot, no separator after it, no app, not pinned, key
`dbb:start`, label "Start"); the pinned part (drag, `pin_slots`) is counted after it (`items::lead`).

| Input | Action |
|---|---|
| Hover (`WM_MOUSEMOVE` on the input window, `TrackMouseEvent(TME_LEAVE)` [U]) | `dock.hover_effect`: magnification (default), lift, grow, none (`visual-design.md` §1); name as plain text with a shadow above the icon |
| Button down / up | Press: the icon shrinks to about 92 % while the button is down |
| Left click, not running | Launch: `ShellExecuteExW` on the pinned target (a `.lnk`, an exe, or `shell:AppsFolder\<AUMID>` [U]); the icon bounces (2 × about 0.8 s, repeating) until the app's first window appears, at most 10 s [U: tune] |
| Left click, running, one window | Not in front: bring it forward (`apps::focus`), restoring it if minimised. In front: minimise it |
| Left click, running, several windows | `dock.multi_window_click`: `list` (default) opens the glass window list above the icon (`popover::window_list`: pick a card to bring its window forward, the front window's card minimises it, middle click, the close glyph or Delete closes a window); `recent` activates the most recent window, or minimises them all when the app is in front. The press on the icon of an open list closes it and the click is dropped (`window-switching.md` §2.3, §2.4) |
| Middle click, or Shift + left click | A new instance (`Launch`), also while the app starts |
| Ctrl + left click, several windows | Cycle: the window after the one in front in the order they opened (else the most recent) |
| Ctrl + Shift + left click | Start as administrator (`runas`); only for a target with a file path, else ignored |
| Right click on an icon | Glass menu: window list (check on the active one), New window, Pin/Unpin, Show in Explorer, Close all windows, Quit (`visual-design.md` §3); with `dock.jump_lists` the app's jump list sections (pinned, recent or categories, tasks) above them, read by the `dbb-jump` worker within a 150 ms budget (`dock-extras.md` §3) |
| Left click on the Start item | Open Start by the code of the top bar's Windows glyph (6.4: `SC_TASKLIST` post, then the Win key check); the dbb launcher instead while `launcher.enabled` (`start-launcher.md` §2.9) |
| Right click on the Start item | Win+X as input (6.4); no menu of ours |
| Right click on the empty dock | Glass menu: Magnification, Refraction, Appearance (submenu), Light/dark, Hide automatically, Start button (checked), Dock settings… |
| Drag to reorder pinned | M3 |
| Left click on a stack (right of the apps, `dock.stacks`) | The glass popover above the icon: the newest items of the folder as a grid of thumbnails, "Open in Explorer" (`popover::stack`, `dock-extras.md` §4). Click an item: open it; drag it out: a shell drag (`ole::drag_paths`, started from the posted `WM_APP_DRAG_OUT` with no app state borrowed); Delete: to the Recycle Bin; right click: our item menu (Shift: Windows' menu) |
| Right click on a stack, on the Recycle Bin | Stack menu (Open, Sort by, Remove from dock); bin menu (Open, Empty Recycle Bin) |
| Click on the Recycle Bin | Open it in Explorer. Files dragged onto it (the dock's input window and the auto-hiding trigger are OLE drop targets, `WM_APP_DROP`) go to the Recycle Bin with Windows' own dialogs |
| Cursor resting in a screen corner (`hot_corners.*`, `corners`) | The corner's action after `hot_corners.delay_ms`, once per visit (`dock-extras.md` §6); a one-pixel window per enabled true corner, no hook and no polling; a press on that pixel goes on to our bar there |

The extras are wired in `app/extras.rs` and `app/proc.rs` (`extras_message`): `OleInitialize` once on the UI thread after
`CompHost::new` and `OleUninitialize` at the very end; `WM_APP_STACK`, `WM_APP_DRAG_OUT`, `WM_APP_DROP`,
`WM_APP_BIN_NOTIFY`, `WM_APP_BIN`, `WM_APP_JUMP`, `WM_APP_CORNER` and the timers 16, 17, 18 are posts and one-shots; the
open stack popover's folder handle is in the loop's wait set only while it is open. At rest none of it costs anything.

All calls into other processes are asynchronous (`ShowWindowAsync`, `PostMessageW`); nothing waits on another app.

**New window** (menu row, `Step::NewWindow`; `crates/dbb-shell/src/actions/jumplist/`). Starting a single-instance app
again only raises its window, so the row first looks for the app's jump list task, as the Windows taskbar does. On the
action's worker thread (no cache, nothing read at menu open) the `*.customDestinations-ms` files of
`%APPDATA%\Microsoft\Windows\Recent\CustomDestinations` are read, each up to 1 MiB. A file holds shell links, each
after the 16 bytes of `CLSID_ShellLink`; every link is loaded with `IPersistStream::Load` and read through `IShellLinkW`
and its property store (`System.Title`, `System.AppUserModel.ID`, `IsDestListSeparator`; separators and links that do
not load are skipped). The app's tasks are those with its AUMID (case-insensitive) that have no target or its image
path as target (a foreign target is rejected), else those whose target is its image path and whose AUMID is not set to
another one (a web app with its own AUMID does not get its browser's tasks). Titles like `@{...}` or `ms-resource:` go
through `SHLoadIndirectString` only for the app's tasks. The task is the first whose title holds "new window" or "new
browser window", else the first whose arguments hold `new-window` or are exactly `-browser`; a task whose title or
arguments hold "private", "incognito" or "inprivate" is never taken. A link with an AUMID and no
target (Arc, Dia) runs through `IApplicationActivationManager::ActivateApplication(aumid, arguments)`; any other link is
a `ShellExecute` of its target with its arguments and working directory. With no task, or when it does not start, the
row starts the app as before (pinned target, AUMID, else image path); the log says which path was taken. An app without
windows takes the same route.

Indicators: a bar under each running app (12a); wider and opaque for the foreground app; orange for attention
(`HSHELL_FLASH`), cleared on activation. Pinned and running apps are split by a 1 px line.

Animations (M1, W10 and W7a): an animation runs on frames from a compositor-clock thread that exists only while an
animation runs (the recipe of `dbb_win::backdrop::anim::clock`, generalised as `dbb_win::frame_clock`); when the last
animation ends the clock parks and the UI draws nothing. The clock ticks at the compositor rate, but each window draws on a tick only when its frame limit (`motion.fps_ratio`, default half the monitor's refresh rate, floor 60 fps; `anim::FrameLimit`) says a frame is due: the animators advance on every tick (time-based), the last tick of a run always draws, and so does a tick on which a dock's slide changes phase. `UISettings.AnimationsEnabled` off: animations jump to their
end. Magnification changes the glass width every frame (height constant, icons grow upward). In option B that is a
size and clip change of the composition sprite plus a uniform change of the overlay item, no blur chain; whether the
two trees change in the same compositor frame is S1a's question (risk K10). Refraction mode needs
`BlurChain::set_region` from the `glass-layers.md` risk list (M2, R0).

### 6.2 Window tracking (which windows count as running apps)

| Source | What it gives | Status |
|---|---|---|
| Shell hook window (`RegisterShellHookWindow`, message `SHELLHOOK`) | `HSHELL_WINDOWCREATED`, `WINDOWDESTROYED`, `WINDOWACTIVATED`, `RUDEAPPACTIVATED`, `FLASH`, `REDRAW`, `MONITORCHANGED`, `GETMINRECT`, `WINDOWREPLACING/REPLACED` [V: [RegisterShellHookWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registershellhookwindow)] | Documented but "not intended for general use; may be altered or unavailable" [V]. Primary source |
| Out-of-context WinEvent hooks | `EVENT_OBJECT_DESTROY..HIDE`, `EVENT_OBJECT_CLOAKED/UNCLOAKED` (virtual desktops), `EVENT_SYSTEM_MINIMIZESTART/END`, `MOVESIZEEND`, `EVENT_SYSTEM_FOREGROUND` on a **hook thread** of their own (`apps/hook/thread.rs`): it drops child windows (tooltips, menus: `GetAncestor`) and a `Destroy` of a window the tracker was not told of, and posts the rest to the UI thread, so only top-level windows wake it. `EVENT_OBJECT_NAMECHANGE` (titles): per front window's thread, on the UI thread | Same machinery as phase 1 and the spike; second source and fallback |
| Start-up scan | `EnumWindows` once, same filter | |

Filter = the taskbar-button rule [V: The Taskbar, "Managing Taskbar Buttons"]: visible, unowned (or
`WS_EX_APPWINDOW`), not `WS_EX_TOOLWINDOW`; plus not shell-cloaked on another desktop (`DWMWA_CLOAKED`), not ours, not a shell window (desktop, taskbars, and any top-level
`Windows.UI.Core.CoreWindow`: the Start/Search/ShellExperience hosts, which explorer gives no button).
Gaps [U]: `ITaskbarList::DeleteTab` and other taskbar-only overrides are invisible to us.

Identity and grouping: AppUserModelID from the window's property store (`SHGetPropertyStoreForWindow`,
`PKEY_AppUserModel_ID`) [U: availability per app; UWP frames]; else the process image path
(`QueryFullProcessImageNameW`, lower-cased). The model (`apps::Model`) is pure: events in, a sorted list of apps with
windows and states out; unit-tested with event scripts.

### 6.3 Icons

- Source: `IShellItemImageFactory::GetImage` at the exact pixel size, for the AUMID's `shell:AppsFolder` item or the
  exe/shortcut path [U: alpha format of the returned bitmap, premultiplied or straight; check once and convert].
- Thread: one STA worker, started on demand, parked on an event; results posted to the UI thread. Shell calls can be
  slow (disk, network shortcuts) and must never block the UI thread.
- Cache: memory, key `(identity, px)` -> `ImageId` in each dock's `Scene`; re-rasterise on a DPI change. No disk cache
  in M1 (measure start time first).
- Per-window icons (browser profiles, documents) later, with `SendMessageCallbackW(WM_GETICON)` (asynchronous) [U].

### 6.4 Top bar

| Item | M | How |
|---|---|---|
| Windows glyph | M1 | Our own vector drawing of four flat squares (12a, `Glyph::Windows`); no "dbb" text on the bar. Left click opens Start: `PostMessageW(Shell_TrayWnd, WM_SYSCOMMAND, SC_TASKLIST, 0)` [U]. Explorer re-shows its taskbar with Start; the guard re-hides it (phase 1 Q4). Start opens where explorer puts it [U]. Fallback if the post does nothing: a synthetic Win key tap on the user's click (owner decision 5). No separate search button: Start searches when typed into [U]. Right click: dbb menu (About, Windows Settings, Task Manager, Appearance, Settings…, Show Windows taskbar (M1.5), Restart dbb, Quit dbb). The dock's optional Start button (6.1, `dock.start_button`) calls the same code on a left click (`top_bar::open_start`: the post, and the Win key tap when Start is not in front 450 ms later and the foreground window is still the one of the click; every click or right click first cancels an earlier pending check, and no synthetic key is sent while Shift, Ctrl, Alt or Win is held. On a dock of a non-primary monitor the post goes to that monitor's `Shell_SecondaryTrayWnd` when explorer has one, else to `Shell_TrayWnd` [U: with explorer's taskbar hidden the secondary window may be missing or still open Start on the primary monitor]; the dock window is `WS_EX_NOACTIVATE` like the bar, so nothing here depends on our activation). On a right click it sends Win+X (`top_bar::open_power_menu`, `SendInput`): the real taskbar's Start right click opens the "power user" menu and no API opens it [U: Win+X reaches the shell hot key from `SendInput`]. Like the Win key fallback this is allowed only as a direct response to the user's click on the button, never otherwise. Whether the menu opened is not detected; if it did not, nothing else happens. No keyboard binding. With `launcher.enabled` the left click (and the dock's Start item) opens the dbb launcher instead (`top_bar::open_start` posts `WM_APP_LAUNCHER_START` to the app, `docs/start-launcher.md` §2.9); everything above is then `top_bar::open_windows_start`, which the launcher's footer button "Windows Start" calls (§2.10). |
| App name + window title | M1 | Per monitor: the front app of that monitor (W5). Name (semibold) from the AUMID display name, else the exe's `FileDescription` [U]; title (regular, about 70 % opacity) of that app's last active window, updated on `EVENT_OBJECT_NAMECHANGE`, truncated with an ellipsis before the centred clock (`top_bar/compose.rs`: 12 px gap at scale 1.0). Click on the name: app menu (header, New window, Minimise, Hide others, Close window, Quit app). Global app menus: out of scope (no documented way to read another app's menus; UI Automation is slow and fragile [U]). |
| Clock | M1 | Centred on the bar's width (owner, 2026-12-05; on a narrow bar the right group gives up items first, from the one nearest the clock; a clock that would touch the logo is left out), `GetDateFormatEx` short day + day + short month, then `GetTimeFormatEx` without seconds, user locale [U]; one text image per minute. Click: M1 opens the notification centre (it shows a calendar); M1.5 our calendar popover (W12). |
| Notification icon | M1 | At the far right edge, right of the status items. Click: `ms-actioncenter:` [U]; fallback Win+N on the user's click (open question). No unread badge (no known source [U]). |
| Background (optional) | 2026-12-05 | `top_bar.background` (default off) adds one full-width glass piece to the bar window (`bar::window::place_flat`, `top_bar::compose::background_piece`: 2 px in from the window edges, radius 10 px at scale 1.0), made in the current `glass.mode`: option B (DWM sprite + overlay, as the dock) or refraction (the bar's own R1 source, started by the piece, so a bar without the background has no source). `top_bar.background_opacity` (0..100 %, default 70) multiplies `glass.opacity` for the top bars only (`bar::render::top_bar_look`). Text and glyph colour follow the glass scheme (`top_bar::style::resolve`: `look.scheme`, which refraction's auto scheme drives from the backdrop luma) instead of the wallpaper luma. The input window takes the mouse on the item plates only, never on the glass. Off: nothing of this exists. |
| Item backgrounds | removed 2026-12-10 | The per-item glass plates (`top_bar.item_background.*`, 2026-12-06) are gone: the bar's glass is the strip alone, and the only plates left are the hover and pressed highlights. A `settings.json` that still holds the `item_background` object loads without a warning and loses it at the next write (`dbb-config` `RETIRED_KEYS`). |
| Tray | M3 | 6.5 |
| Volume, network, battery | M3 | Right island; one glass popover per item (`visual-design.md` §4). Our own items (Core Audio endpoint volume, network list manager, power status) [U], because these are explorer-internal in Windows 11, not `Shell_NotifyIcon` icons [U]. |
| Microphone | built (2026-12-10) | Right island, immediately left of the volume item (`top_bar.microphone`, default on; the speaker never moves when it comes or goes, the display item is left of it): a microphone glyph (slashed while muted) with an orange dot while an app that is not ignored captures. Shown while an app captures or the microphone is muted (`top_bar.microphone_show` `active`), or always. **Left click mutes (every target endpoint), right click opens the popover**, no wheel; optional mute hotkey (`top_bar.microphone_hotkey`, `RegisterHotKey` on the app window, `WM_HOTKEY` id `msgs::MIC_HOTKEY_ID`); the popover: level, current input and the other inputs (switching as the sound popover's, `IPolicyConfig`), the apps that capture with an ignore button (`top_bar.microphone_ignore`), links to Sound settings and the microphone privacy page. Service `dbb_win::audio::mic` (capture sessions of the active capture endpoints, **not** the consent store: not written on build 26300), one worker, `WM_APP_MIC` (`msgs/mic.rs`), level published only while the popover is open. Explorer's own microphone tray icon is still listed (its `uID` is not known; `tray::model` logs the icons explorer owns at `debug`). Spec: `docs/audio-items.md` |
| Display | planned (2026-12-10) | Right island, left of the microphone item, or of the volume item without one (`top_bar.display`): brightness per monitor (DDC/CI, WMI on laptop panels), HDR per monitor, display mode (the four Win+P modes with a 15 s keep-or-revert), "Display settings…"; one glass popover. Spec: `docs/display-item.md` |

#### Tab title of Arc and Dia (2026-12-06)

**Off (owner, 2026-12-07).** Any UI Automation client in Arc crashed Arc: first this watcher, which read the page's `Document`
(a YouTube tab selected while another video played); then a narrower version that read and listened only to the native toolbar's
address pill (`Button > ScrollViewer > TextBlock`, never inside `webContentsHost`) crashed Arc 1.6 s after a new tab opened
(branch `shelved/arc-site-pill`, not merged). The watcher stays off in releases (`WATCH_ENABLED = cfg!(test)` in
`apps/tab_title/mod.rs`); the bar shows "Arc". `spikes/tab-probe` can crash Arc too: run it only with the owner's OK. The text
below describes the first version.

Chrome, Edge and Firefox put the active tab in their window title; the window title path above shows it and is unchanged.
Arc and Dia keep the window title at "Arc" / "Dia", so for them (a table by image name, `apps/tab_title/browsers.rs`) the bar
shows the **active tab title** after the app name, read through UI Automation. Follows `top_bar.window_title`; no setting
of its own. Spike: `spikes/tab-probe` (owner's PC, Arc, tab switches and navigation driven through Arc's extension).

- **Where:** the `Name` of the shown `Document[RootWebArea]`, under `Pane[Chrome_RenderWidgetHostHWND]` below
  `Group[webContentsHost]`. Arc marks no tab as selected: `TabItem`/`ListItem` `IsSelected` is never used (a page's own
  `TabItem` matches). The one `Document` on screen is replaced on every tab switch and cross-site navigation; hidden tabs
  keep documents in the tree, so the shown one is the not offscreen `Document` with the largest area inside the client rect
  (`plan::shown_document`).
- **Signal:** UIA `PropertyChanged(Name)` (Arc's WinUI `TextBlock`/`ScrollViewer`) and `StructureChanged` `ChildAdded`
  (`WindowlessContentsControlAutomationPeer`) on the window, `TreeScope_Subtree`: both came in every change window and 0
  times outside it over the idle minutes; idle cost about 0. The handlers filter on the cached `ClassName` of the sender
  (`plan::is_name_signal`, `plan::is_structure_signal`): the page's own name changes and the other structure changes never
  reach the worker. What passes only signals the worker.
- **Thread and timing:** one worker thread (`dbb-tab-title`, COM MTA), started on the first need and parked on a channel; no
  UIA call on the UI thread. The UI thread sends "watch hwnd" / "stop" (`TabTitles::sync`, on every front change and on a
  `top_bar.window_title` change); the worker posts `WM_APP_TAB_TITLE` with the changed title (queue of owned strings). The
  first signal of a burst opens a 60 ms window, then one read; the worker acts once on whatever queued meanwhile (the last
  watch/stop/quit; signals only arm the window). A read is `FindAll(Document)` with a cache request under the
  `webContentsHost` element, which is found once per watch (`FindFirst` on `AutomationId`) and held; a stale or empty host is
  found again once. The search from the window root measured about 18 ms and the first call on a window about 10 ms; the
  host-scoped search is not measured separately. Two reads are at least 200 ms apart, so a signal that keeps coming costs at
  most one search per gap. A title is posted only when it changed; the post sets a flag that `take_ready` clears, and a
  failed post leaves it clear so the next title posts again. UIA is told to give up on a hung browser after 1 s to connect
  and 2 s per call (`IUIAutomation2`).
- **When it runs:** only while a front window of such a browser is on a monitor (the foreground one first); it reads once at
  the start and removes its two handlers by name and drops the UIA object when that window loses the front, the setting goes
  off or the app quits. One window is watched at a time: a second front Arc window on another monitor shows its window title
  only.
- **Failure:** no `Document` on screen or a UIA error: the bar shows the app name only, one debug line, no retry until the
  next signal or front change. Titles are never logged (debug logs show a length).
- **windows-rs bug:** `windows` 0.62.2's shim of `IUIAutomationPropertyChangedEventHandler`
  (`Win32/UI/Accessibility/mod.rs`, `HandlePropertyChangedEvent`, about line 14138) takes `newvalue` by value and drops it
  (`VariantClear`) on UIA's shallow copy: heap corruption (0xC0000374), 4 of 4 spike runs without a workaround. The
  first workaround wrote through the shim's `&VARIANT` (undefined behaviour). Now `apps/tab_title/uia/prop_handler.rs` is a
  hand-written COM object for that one interface: its vtable declares the parameter as `ManuallyDrop<VARIANT>` (same ABI),
  so nothing drops or reads it; the reference count is an `AtomicU32` and `QueryInterface` answers `IUnknown`, the interface
  and `IAgileObject`. `windows` is pinned to `=0.62.2` in the root manifest because that vtable copies 0.62.2's layout. The
  structure handler takes only borrowed arguments and still uses `#[implement]`.
- **Not confirmed live:** Dia's tree (not running in the spike); a front Arc window that is not the foreground one; Arc
  updates that rename the shell layer.

#### Start position and z-order (spike, 2026-12-05)

Probe: `spikes/start-pos` (`start-pos open [--reserve PX] [--ztest] [--move DY] [--shot PREFIX]`). Windows 11 build 26300,
primary monitor 2560x1440 at 100 % DPI, owner settings `dock.space = autohide`, scale 0.75, taskbar auto-hide (guard). Start
was opened by `SC_TASKLIST` and closed by the same post (a toggle); no input was sent. Foreground window found by
`EVENT_SYSTEM_FOREGROUND`, no polling.

**Facts**

- Start is one top-level window: class `Windows.UI.Core.CoreWindow`, image **`SearchHost.exe`** on this build (not
  `StartMenuExperienceHost.exe`; `top_bar::system::is_start_host` already accepts both), parent = desktop, ex style
  `WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP`, low integrity, AppContainer. It is cloaked until about 150 ms after the post,
  then shown. Size 858x890 (centred horizontally); its drawn panel is 13 px inside the window rect on every side (shadow
  margin).
- **Position rule (A).** Start's window bottom = `min(top of the taskbar rect, bottom of the monitor work area)`. Measured:
  no reservation: `rcWork` bottom 1440, `ABM_GETTASKBARPOS` rc (0,1392,2560,1440) even though the taskbar is hidden and
  not reserved: Start rect bottom **1392** (panel bottom 1379). With our own bottom app bar of 58 px (`rcWork` bottom
  1382, taskbar rect unchanged): Start rect bottom **1382** (same run, `GetWindowRect`). So Start **does** follow the work
  area (and never goes below the taskbar rect's top, which explorer keeps at monitor bottom minus 48 px while hidden).
  [U: a reserve smaller than 48 px was not run; the rule predicts no change.] Start recomputes its rect at every open
  (a rect we had moved was back at the computed value once Start was shown again).
- **The touching look.** Dock panel top is at `monitor bottom - bottom_gap - height` (here 1382); Start's panel bottom is
  1379: a 3 px gap. In autohide the free gap is `61 - (height + bottom_gap)` physical px (61 = 48 px taskbar rect + 13 px
  shadow margin; read the 48 from `ABM_GETTASKBARPOS` at run time). At scale 1.0 (71 + 6 = 77 px) Start's panel would end
  16 px **inside** the dock.
- **Moving Start (B).** `SetWindowPos(start, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)` from our medium-integrity
  process **succeeds** (UIPI does not block a low-integrity target): `GetWindowRect` shows the new rect immediately and it
  does not snap back while Start is open. But a screen capture 1.1 s later shows the **drawn panel at the old place**
  (same place as in an unmoved run, compared by eye): the window rect moved, the visual did not. The rect and the picture then disagree
  (hit testing is untested, probably off by the move). Dead end; not a product option.
- **Z-order (C).** A magenta `WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` window of ours, placed over Start's
  body, ended **below** Start: the pixel at its centre was Start's content, before and after a second
  `SetWindowPos(HWND_TOPMOST)`. `EnumWindows` listed our window above the dock triggers but **never listed Start** (not
  with the foreground hook's handle either), so Start sits in a band above the topmost band and is hidden from a
  non-UIAccess enumeration. The dock, bar, menus and popovers are all `WS_EX_TOPMOST` windows of the same kind, so they
  all go behind Start. Re-asserting topmost does not help.

**UIAccess (Microsoft Learn, "Security Considerations for Assistive Technologies" and the UAC "only elevate UIAccess
applications installed in secure locations" policy page).** Grants: bypass UIPI, set the foreground window, `SendInput`
to any window, and "run as the topmost application in the z-order at any time". Needs: `uiAccess="true"` in the manifest
(`requestedExecutionLevel`), an Authenticode signature that chains to the Trusted Root store, and an install under
`%ProgramFiles%` or `%WinDir%`. The same page says it should **not** be used "by applications that just want to appear
above other applications in the new Windows UI". Whether the UIAccess band is above Start's band is **unverified**: the
only signed UIAccess app at hand, `osk.exe`, needs elevation (`CreateProcess` error 740), so a check means a UAC prompt on
the owner's screen; from memory of the (undocumented) band order the UIAccess band is below the shell's immersive bands,
so it may not even be enough. Do not use `SetWindowBand` / `CreateWindowInBand` (undocumented, and gated to UIAccess or
system anyway).

**Recommendation**

1. *Start higher.* (a) `dock.space = reserve` already gives about a 13 px gap (the shadow margin; derived from the rule,
   not captured) at no cost. A larger gap is `strip = dock + extra` (a transparent reserved margin; cost: maximised windows
   stop `extra` px higher). (b) In `autohide` or `overlay` Start cannot be moved (B) and stays at taskbar top; the only
   levers are the dock's own size (`height + bottom_gap <= 61 - gap` px, so at most 53 px for an 8 px gap) or a permanent
   reserve (that is `reserve`). Changing the taskbar size setting in the registry moves Start but needs an explorer
   restart and edits the user's Windows setup: not recommended. Owner decision: reserve by default, or shrink the dock in
   autohide, or accept 3 px.
2. *Menu and labels above Start.* Impossible with a normal window (C). Cheap (about 40 lines in the dock, one test, no
   packaging): when Start is the foreground window (`start_is_front`, the foreground hook the dodge logic already runs) a
   right click first closes it with the documented `SC_TASKLIST` post and opens the menu when Start has left the
   foreground (event driven, one `EVENT_SYSTEM_FOREGROUND`); hover labels are not shown while Start is open (or the owner
   accepts closing Start on hover, which is aggressive; not recommended). Menu activation closes Start anyway in normal
   use [U: not tested, no input allowed in this spike]. The only way to really draw above Start is UIAccess, with the cost
   of a code-signing certificate trusted on the machine (public CA, or a self-signed root the user must install: admin),
   an admin installer to Program Files, a manifest in the build, no UIAccess when run from `target/` (a signed copy per
   test), the Microsoft guidance above, and an outcome that is unverified (UAC-prompted `osk.exe` test or a signed probe
   first).
3. Not possible: moving Start's panel, or any z-order trick without UIAccess.

**Chosen behaviour (owner, 2026-12-05; `dock/start_gate.rs`, `dock/menus.rs`)**

- *Dock menus.* A right click on an icon or on the empty dock while Start is the foreground window
  (`top_bar::start_is_front`: class `Windows.UI.Core.CoreWindow` of `SearchHost.exe` / `StartMenuExperienceHost.exe`)
  closes Start with the same `SC_TASKLIST` post the shell already uses (`top_bar::close_start`, posted to the dock's
  monitor taskbar window; no synthetic key; it also cancels a pending Win key check of an earlier Start click) and keeps
  the request. The menu opens when the foreground hook's `WM_APP_FOREGROUND` shows that Start left the foreground; a
  one-shot timer (`msgs::TIMER_MENU_START`, `start_gate::WAIT_MS` = 300 ms [U: tune on a desktop run]) opens it anyway if
  the event does not come, and also when the post was refused. Then the menu takes the foreground as usual. A second
  right click while waiting replaces the request and posts no second close (the post toggles). Start not in front: the
  menu opens at once, as before. The dock stays held open (`menu_held`) during the wait. "Start in front" means an
  **open** Start: a closed, cloaked Start host that is still the foreground window waits nothing.
- *Left click that activates a window (owner, 2026-12-06).* The same gate holds the click (`dock::menus::activate`, the
  `Held::Activate` request, the same 300 ms timer): an open Start is closed with the same post and the window is
  activated, with the click kept as its entitlement, when `WM_APP_FOREGROUND` shows Start left. The unlock step is in
  `window-switching.md` 2.5 (3b).
- *Hover labels.* No label is made while Start is open (`start_gate::start_open`, set from the same foreground event, so
  no query per mouse move). A label that is shown goes when Start opens (`DockUi::start_changed`); when Start closes the
  label of the icon under the cursor comes back.
- *Auto-hiding dock reveals with Start (owner, 2026-12-06).* With `dock.space = autohide`, Start or search taking the
  foreground slides in the dock on **Start's monitor** (`MonitorFromWindow` of its window, mapped to the bar's device),
  the same reveal as a pointer at the bottom edge, and it stays while Start is open, whatever covers it (a game
  included). It is put on top of the topmost windows once (`SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE)` at the reveal,
  never again, never above Start's own band). Other monitors' docks do not move; `dock.monitor = follow` reveals the dock
  only if it is on Start's monitor and never moves it; other `dock.space` modes change nothing. When Start closes, the
  normal rule decides: the leave time (`autohide::LEAVE_MS`) starts unless the cursor is on the dock or a menu or preview
  holds it. Event driven: `App::sync_start_open` from `WM_APP_FOREGROUND` calls `DockUi::start_on` (`Machine::start_open`);
  no timer or poll. Over a fullscreen app the monitor's bars are restored at once first (4.4), so the reveal is not
  blocked by the fullscreen paths; the refraction source of the bars resumes with the restore like for any restore.
- *Start button.* Left click: unchanged (the post toggles Start). Right click (Win+X): no close post and no wait. The
  power user menu is a shell window that takes the foreground, and Start closes when it loses it; a close post followed
  by Win+X could race and reopen it [U: not tested, no input allowed in this task]. The dock Start button has no menu of
  ours.

### 6.5 Tray (notification area)

`Shell_NotifyIcon` is documented as "a message to the taskbar" [V: The Taskbar, "Adding, Modifying, and Deleting
Icons"]; how it reaches the taskbar is not documented. `TaskbarCreated` tells apps to re-add their icons [V: same page].

| Option | How | Cost / risk | Verdict |
|---|---|---|---|
| T1. Host the tray | Own a top-level window of class `Shell_TrayWnd` that apps find before explorer's; parse the `WM_COPYDATA` payload (undocumented layout); forward every message to explorer's window so explorer stays consistent; broadcast `TaskbarCreated` so apps re-add icons; call back with the documented `uCallbackMessage` semantics (incl. version 4). Other shells do this [U]. | Undocumented; parsing untrusted `WM_COPYDATA` from any process (strict size checks); interplay with explorer's own tray; phase 1 must ignore our `Shell_TrayWnd` (it already filters by explorer's PID). | Spike S3 (time-boxed) in M3; ship only if it passes. **Spike result 2026-12-05: passes** (3 owner runs, `spikes/tray-host/README.md` "Results"): 248 of 248 calls reached our window first with dbb off, 0 parse errors, 0 timeouts, explorer's tray intact; with dbb running 117 of 123, the 6 misses in the first 0.14 s (explorer's taskbar briefly ahead in z-order around `TaskbarCreated`); our window `REJECTED` by the guard. Open item for the build: re-assert our topmost position after the initial `TaskbarCreated` broadcast and on explorer's re-shows. |
| T2. Read explorer's tray with UI Automation | Names and Invoke through UIA on the hidden XAML tray | No icon images; hidden windows may expose no tree [U]; slow | Rejected |
| T3. No tray | — | Tray icons unreachable (phase 1 state) | M1/M2 only |
| **T4. "Show the Windows taskbar" button** | Top bar button asks the guard to reveal explorer's taskbar until focus leaves it (3.6) | No undocumented API; looks like Windows for a moment | **M3 first step** |

#### 6.5 As built (M3, option T1, `top_bar.tray`)

Setting `top_bar.tray` (off in the code defaults, **on in the release defaults** (7.3); no longer experimental: the settings app's
Top bar > Items row says "dbb hosts the tray." and warns that third-party docks and bars don't reserve space while it is on).
Off: nothing runs, nothing is registered. Code: `dbb_win::tray` (pure: `payload` parser, `table`, `policy`, moved from
the S3 spike, which now uses them), `dbb-shell/src/tray/` (`host` the window and its thread, `icons`, `model`, `mod` the UI's API),
`popover/tray.rs`, the chevron in `top_bar/{compose,bars}.rs`, and the guard's `DBB_TRAY_HOSTING` (`dbb-taskbar`).

| Part | As built |
|---|---|
| **Thread** | The host window lives on **its own thread** (`tray-host`), not the UI's: an app waits in `Shell_NotifyIcon` until we answer and we wait for explorer (`SendMessageTimeout`, 2 s, `SMTO_ABORTIFHUNG`). The UI reads copies of the model (`tray::snapshot`) and is woken by `WM_APP_TRAY` (coalesced: one in flight). |
| **Window** | `Shell_TrayWnd`, `WS_POPUP`, `WS_EX_TOPMOST \| TOOLWINDOW \| NOACTIVATE`, 1 x 1, empty title, never shown; not in the shell process, so the guard's `discover()` and the window model leave it alone. Explorer's window is always found **by the shell window's process**, never `FindWindow`. |
| **Start** (setting on) | create the window, put it topmost, post `TaskbarCreated`: apps add their icons again, to us first, and every call is **forwarded to explorer** (`WM_COPYDATA`, `WM_COMMAND`, `WM_SYSCOMMAND`, `WM_USER..WM_APP+`; the reply of explorer is the app's reply, ours when explorer is not there). A payload we cannot parse is still forwarded. |
| **Stop** (setting off, quit, panic that unwinds, the session ending) | destroy the window, unregister the class, post `TaskbarCreated` again (`host::run_steps`: one place, a drop guard). The model is cleared; apps put their icons in explorer's tray again. **Only we stop the host**: the loop ends on a `WM_QUIT` posted to the thread (`HostHandle::close`), never on a window message. A `WM_CLOSE` or `WM_SYSCOMMAND` from another program is forwarded to explorer; `WM_ENDSESSION` counts only after the system's `WM_QUERYENDSESSION`; `WM_APP+1` ("process ended") only when that process's handle is signalled. |
| **Panics** | The code catches a panic of the host (`host::guarded`, the drop guard of `run_steps`) so that it does not unwind into the system. That only works where panics unwind: the **release profile has `panic = "abort"`** (`Cargo.toml`), so there a panic anywhere, the host's too, ends the process, and the **guard is the recovery** (the separate process that supervises the UI: it sees the exit, keeps the Windows taskbar restorable and starts a new UI). The catch is the dev and test behaviour. The tests that panic on purpose are built only with `#[cfg(panic = "unwind")]` (`cargo test` always unwinds). |
| **Lifecycle** (`tray::Lifecycle`, pure) | **Start and stop are asynchronous, nothing on the UI thread waits.** `tray::sync` only asks: it starts the thread or posts the close. The thread posts `WM_APP_TRAY_HOST` (`EV_READY` when its window exists, `EV_ENDED` when it is gone, also after a panic and when it ended on its own) and the UI's handler (`on_tray_host`) moves the lifecycle on. `DBB_TRAY_HOSTING` follows the window: 1 on `EV_READY`, 0 on `EV_ENDED`. One thread at most (the class cannot be registered twice): off then on while the old thread closes is one restart after its `EV_ENDED`; a stop asked for before the window exists is carried out when it does (never an orphan; no broadcast was made). A thread that ends unasked is not restarted by itself (a host that cannot start would spin): the next `sync` with the setting on starts a new one. A thread that finished without its `EV_ENDED` arriving (a lost post, logged) is found at the next `tray::sync` or host event (`JoinHandle::is_finished`) and taken as ended. The end of the process is the only wait: 4.5 s at most (two nested 2 s forwards and a margin); if the thread has not ended, the guard keeps 1 and tells the apps when the process goes. |
| **Forwarding** | `SendMessageTimeout` dispatches what is sent to the thread while it waits, so a forward made inside a forward would nest. The first one waits 2 s and dispatches; one made while another is in progress uses `SMTO_BLOCK`, 500 ms for a tray call (`dwData` 1: the app repeats it) and the full 2 s for any other payload (app bar calls, `ABM_NEW`/`QUERYPOS`/`SETPOS`: nobody repeats them; `appbar::AppBar` also keeps a strip uncommitted when `ABM_SETPOS` answers 0) (`forward_plan`), and one deeper than that is answered by us (`TRUE` for what we hold, 0 for the rest) and logged. |
| **Explorer restarts while we host** | `TaskbarCreated` reaches our window (any program can send it: it counts as a restart only when `find_explorer_tray` returns another window or process than the start or the last restart saw, `explorer::is_restart`): it is raised at once, explorer's window is looked up again, and one 400 ms timer later `TaskbarCreated` is posted once more to the other programs (they re-added their icons to explorer's new taskbar first), with our window above explorer's first and the same watch as at the start (next row). No loop: the broadcast skips this process and the guard, and a gate allows one start per 5 s. |
| **Counters** | The z-order hook's wake-ups (`EVENT_OBJECT_REORDER`, all calls and those of the desktop), raises, forwards (nested, answered), restarts, foreign closes and false process-exit messages are counted per host and logged at debug when the host stops; `DBB_TRACE` shows the hook's calls per second as `tray-reorder`. The owner's measurement of the hook's idle cost reads them. |
| **The broadcast** | `EnumWindows` + `SendNotifyMessageW` (a posted message until 2026-12-07; windows that refuse it with `ERROR_ACCESS_DENIED`, UIPI, are counted and named in the broadcast line: `k refused by UIPI (pid N (exe), … at most 8)`; the line now says "sent to N windows"), **not `HWND_BROADCAST`**: each window once; it skips this process (the UI would register its app bars again), the guard (it takes `TaskbarCreated` for a new explorer and sweeps) and **explorer's taskbar windows** (class `Shell_TrayWnd` and `Shell_SecondaryTrayWnd`, `steps::taskbar_class`). **Cause of "explorer's taskbar is above ours right after every broadcast"** (owner's run 2026-12-06: `right after false` four times in a row, 3 icons held): explorer's taskbar answers `TaskbarCreated` by taking the top of the z-order, so the apps' re-adds (made within 10 to 500 ms) went to it. Without the post to those windows: `right after true`, no rebroadcast needed, 13 icons held at the first settle (release `f6dd0c0`; 3 and 10 with the older fixes). Explorer's *other* windows (`SystemTray_Main`, the Bluetooth icon window, the volume one) are still told: skipping every window of explorer's process left its own icons out (observed). Before each post the lookup is checked and our window raised when another taskbar is first; the log says how many windows got the post. |
| **Z-order** (the race) | Apps find the taskbar with `FindWindow`, the first match in z-order. The window is raised (`SetWindowPos(HWND_TOPMOST, NOACTIVATE\|NOMOVE\|NOSIZE)`) at the start and whenever the desktop reports a z-order change: one `SetWinEventHook(EVENT_OBJECT_REORDER)` for explorer's process and one for `EVENT_SYSTEM_FOREGROUND`, a 25 ms debounce timer, then `FindWindow("Shell_TrayWnd") != ours` decides. At most 20 **needed** raises per 2 s (a fight with explorer stops instead of spinning; a check that finds ours first costs nothing: it used to, and a burst of foreground changes after a broadcast spent the budget, so the raise that mattered was refused). No polling; the hooks only wake the thread when the order may have changed. |
| **Icons that went to explorer** (owner, 2026-12-06: after a restart of dbb not all icons came back, a different set each time) | An app that re-adds its icon while explorer's hidden taskbar is above ours reaches explorer only: the call never comes to us. So **every broadcast** (the start's and the one after an explorer restart) is made with our window first (`settle::ensure_first`: up to 3 raises, then `FindWindow` is checked), the lookup is checked again right after it, and a timer chain checks it at 60, 400, 1000 and 2000 ms (the re-add window, 2.5 s). In that window nothing is rate-limited and a z-order event (explorer's reorder, a foreground change) is checked **at once**, not after the 25 ms debounce (`steps::check_when`); a check that finds explorer's window above ours raises ours and **broadcasts again**, at most 3 times per start (`RebroadcastGate::retry`; each opens the window again). A repeat is posted **only to processes that own no icon we hold** (`steps::window_target`): telling an app that is fine makes it delete and add its icon for nothing, and an add made in that churn lost icons (run `7af4833`: 4 held after three repeats). **An icon that went to explorer comes back by its next `NIM_MODIFY`**: one for an unknown icon that carries a window, `NIF_MESSAGE` with a callback and `NIF_ICON` with a picture, from a window whose process is known, is taken as an add (`table::adoptable`, outcome `Adoptable`, then `Added` and answered `TRUE`; the GUID and cross-process rules apply as for any call) **only when explorer's reply to the same forwarded call is `TRUE`** (it holds the icon; `forward::adopt_after_forward`), and never for a key deleted lately (32 kept): no ghost icon after an app's delete. An adopted icon starts at version 0, so its process gets one `TaskbarCreated` posted to the icon's own window (once per process and start, `steps::OncePerPid`) to add the icon again and set its version with us. A `NIM_SETVERSION` (3 or 4) for an unknown icon is remembered (64 at most, the oldest dropped, a process's forgotten when it ends, with the caller's process) and given to that process's adopted icon, never to a fresh `NIM_ADD`. G HUB, which updates its icon every second, comes back this way. When the window is over the log says how many icons we hold (`broadcast settled after 2000 ms: N icons held, k rebroadcast(s)`); the broadcast lines say whether our window was the one `FindWindow` returned before and right after. **Since 2026-12-07 an add that lands on explorer is seen anyway**: the explorer observer (the next sub-section) reports every call explorer receives, so the lost-to-the-z-order case and the icons added before the host are held too; the rebroadcast machinery above stays. Icons we still cannot get: an app that does not handle `TaskbarCreated` and never calls again, an elevated one that does not allow it through UIPI (`ChangeWindowMessageFilterEx`; the refusals are logged now), and any whose call does not parse (`payload not understood`, logged) or finds the table full. Every call that does reach us is applied **before** it is forwarded (the adoption of an update is the one exception, after it), so no icon is held by explorer only because of the forward. |
| **Icons of apps that ignore `TaskbarCreated`** (live case: Spotify added its icon with us, dbb restarted 16 s later, `TaskbarCreated` reached 355 windows and every app re-added within 1 s except Spotify, which made no tray call; explorer still held its icon because every call is forwarded) | While the host runs it keeps `%LOCALAPPDATA%\desktop-but-better\tray-icons.json` (`dbb_win::tray::saved`, `tray/saved.rs`; written like `tray-order.json`: atomic, one-shot 3 s timer on the host thread, a burst is one write, once more when the host ends, never by tests). Per held icon: window, pid, executable path, GUID, callback message, version, `NIS_*` state, `NIF_SHOWTIP`, tip and a picture of at most 32 x 32 (nearest-pixel shrink, base64 RGBA); at most 128. Only a change the restore needs makes a write (set of icons, window, pid, callback, version, state, whether there is a picture): a new tip does not (Spotify changes it with every track), and neither does a new picture (animated icons: CPU meters), which is written with the next real change or when the host ends. The file stores tooltips in plain text in `%LOCALAPPDATA%`. The lock of the model is held only to copy plain data; executable lookups, base64 and JSON are made outside it. Size is checked before a file is read (8 MiB here, 1 MiB for the order file); `ver` outside 0, 3, 4 reads as 0 and a callback below `WM_USER` drops the entry. **Restore** (`host/restore.rs`) runs **once per host start**, when the start's re-add window ends (`settle`: "broadcast settled after 2000 ms"), never after an explorer restart (the pass is dropped by `TaskbarCreated` when explorer's window is new: every app re-adds by itself then), never in an isolated host, and not when explorer has no tray window. The file is read when the host starts (before the first icon changes it). Each saved icon not held now is put back only when **both** hold, cheapest first: no icon has its key or its window and id and its key is not in the deleted block (`IconTable::can_restore`); its window exists, `GetWindowThreadProcessId` gives the saved pid and that process's image path equals the saved one (no case). **Explorer is not asked** (**[M]** 2026-12-06, owner's PC, live explorer pid 33028, Spotify's icon `hwnd 0x13801e6`, uid 0, added with us before the host's restart, its later `NIM_MODIFY` calls answered 1 by explorer; one `WM_COPYDATA` `NIM_MODIFY` straight to explorer's own `Shell_TrayWnd`, `SMTO_ABORTIFHUNG`, 2 s): `uFlags = 0` answered **0**, `NIF_STATE` with `dwState = dwStateMask = 0` answered **0**, and the same for a key that was never added (a window of ours, uid 12345) answered **0** for both flags. So explorer's reply to a call with no data is `FALSE` for a held icon too (the first version assumed `TRUE`; Microsoft's `NOTIFYICONDATA` says only that `uFlags` "indicate[s] which of the other members of the structure contain valid data"), and no probe without data tells held from unknown; `probe_payload` is gone. A call with data (a real update) is answered 1 for a held icon (the adoption above relies on it), but a probe with data would change the icon (**[U]** whether `NIF_MESSAGE` with the saved callback, an update that changes nothing, is answered 1 for a held icon and 0 for an unknown one: not measured). **Ghost risk:** an icon its app deleted while the host was down, from an app that keeps running, comes back until the process ends; a click on it reaches a window that does nothing with it. The icon enters the table like an adopted one (saved callback, version, tip, picture; a version the process set meanwhile wins), its process is waited on, and the process gets one `TaskbarCreated` (once per process and start, `OncePerPid`, shared with the adoption): an app that answers adds its icon again, which merges into the held one. The pass is one icon per step (the first at once, then `TIMER_RESTORE` every 10 ms, so posted messages and the stop request are handled between two icons) with an overall budget of 3 s from its start; past it the rest is not looked at. The entries stay in what is written (`Model::carry`) until the pass decides each: only a dead window, another pid or executable, or an icon already held (or deleted by its app) removes an entry, and the file is written again; an entry not looked at (budget) and one with no room stay for the next start. So a host that quits before the pass keeps them too. One line: `restored N of M saved icons (k gone, h already held or deleted, u kept for the next start)`, one `saved icon not restored (exe, uid N): reason` per entry not put back (reason: its window is gone, its window belongs to another process, its process runs another executable, already held, deleted by its app, or no room), and one per icon put back with pid, exe and uid. A missing file is no restore; a broken one is one warning. |
| **Dead apps** | One `RegisterWaitForSingleObject` per process that owns an icon (an event, thread pool): when it ends its icons go and the UI is woken; the wait goes with the process's last icon. A process that cannot be opened (an elevated one) is not waited on; a window that goes away while its process lives is found by `IsWindow` when the UI reads the icons (chevron, popover). |
| **Model** | Icons keyed `(hWnd, uID)` or GUID (`NIF_GUID` with a non-zero GUID); **each icon keeps the pid of its owner window**: a `NIM_MODIFY`, `NIM_DELETE` or `NIM_SETVERSION` from a window of another process is refused (`Outcome::Refused`, nothing changes) while the owner process lives. That guards against two programs picking the same GUID, not against deliberate spoofing (any process can name a window of its own and send); a call whose window has no readable process (a GUID call with a null `hWnd`) is never counted as another program's and leaves the icon's window alone; an owner that is gone gives the icon up (its `NIM_ADD` replaces the entry, another process's `NIM_MODIFY` takes it over). The call is still forwarded to explorer, which has its own rules; tip, `uVersion` (0, 3, 4), callback message, `NIS_HIDDEN` (not listed, kept), `NIF_SHOWTIP`; at most 4096. **Order of the row is remembered across restarts** (`dbb_win::tray::order`, file `%LOCALAPPDATA%\desktop-but-better\tray-order.json`, next to `settings.json` and not part of it or of the presets): an icon's identity is its GUID when it gave one, else the lower-cased path of its owner process's executable plus its `uID` (never the window or the pid; an icon whose executable cannot be read has none and is not remembered). Icons with a remembered place sort by it, the others after them in the order apps added them, and are appended when first seen; an icon that leaves keeps its place. At most 128 entries (the least recently seen leaves). Read once at start (a missing or broken file is an empty list, one warning); written atomically (`dbb_config::atomic_write`) only when a new identity came, by a one-shot 2 s timer on the host thread (a burst is one write) and once more when the host ends. Icons of several instances with the same executable and `uID` (AutoHotkey, pythonw, javaw) share one identity and fall back to arrival order. No UI to reorder yet. The picture is read **on the host thread while the app is still blocked in its call** (the `HICON` is valid then): `GetIconInfo` + `GetDIBits`, at most 256 x 256, straight alpha (the mask when the colour bitmap has none), cached by content (equal pictures share one `Arc`). |
| **Where an app's menu opens** (owner, 2026-12-06: it must open below the top bar, centred under the icon) | An app decides from what we tell it: **(a)** the v4 `wParam` anchor, which is the icon's horizontal centre on the **bottom edge of the bar** (`tray_row::app_anchor`, physical px; not the plate's edge, which is 2 px higher); **(b)** `Shell_NotifyIconGetRect`, the icon's plate; **(c)** the edge of the taskbar, `SHAppBarMessage(ABM_GETTASKBARPOS)`, which reaches our window as `WM_COPYDATA` `dwData` 0 and used to go to explorer, whose hidden taskbar is at the bottom, so apps aligned their menu above the point (off screen at y ≈ 26). While we host, **the host answers it** (`host::taskbar_pos`): `uEdge = ABE_TOP`, `rc` = the strip of the bar on the monitor of the last tray click, else the primary monitor's (`rects::taskbar_place`, published by each bar's layout). The caller made the shared block for our process (reverse of `appbar::explorer_call`): the host requires the call's process word to be **our own pid** (else it goes to explorer) and the caller not to be dbb itself (a call from our own process, whose window or `hWnd` is ours, goes to explorer: seen 2026-12-06, six calls after each dock click from a Windows component inside dbb-shell, answered "top edge, 29 px"; nothing of ours calls `ABM_GETTASKBARPOS`, the dock's own app bar calls go straight to explorer's window), checks the block's word 0 is 40 and word 1 the `hWnd` of the call's own words (else nothing is written), `SHLockShared(handle, process)`, writes `uEdge` (word 3) and `rc` (words 4 to 7) and unlocks; it never frees the block, locks nothing while dbb is elevated, checks the memory holds the 40 bytes and is writable, and sends any call it cannot answer (unknown layout, no bar yet, a lock that fails) on to explorer as before, with the reason in the log. **Checked 2026-12-06** with a block from `SHAllocShared` made by another process (PowerShell, shlwapi ordinals 7 to 10): the handle was a real one, the lock with our pid worked, the reply was `TRUE` and the block read back with the top bar (`cargo test -p dbb-shell cross_process -- --ignored`). **[U]** that shell32 writes our pid in the process word when the caller's `FindWindow` returned our window (its documentation in the wire layout says "the process the handle is valid in"; the host now answers only then and logs the word when it declines, rate limited per sender). Apps that use `TPM_CENTERALIGN` or centre on the rect or the anchor now open centred under the icon, below the bar. **Still not centred**: a menu built from `GetCursorPos` with left alignment opens at the cursor (we send no input and cannot move it), one that takes the rectangle of our window (`FindWindow`) uses the strip of `tray::rects::strip`, and an app that draws its own pop-up above the pointer regardless of the edge (Epic's Slate menu, **[U]**). |
| **Menu on the wrong monitor** (owner, 2026-12-06: G HUB's menu for an icon on the monitor left of the primary opened at (0, 0) of the primary; **[U]** it clamps negative coordinates to 0) | After each right-click we deliver (`WM_RBUTTONUP` or `WM_CONTEXTMENU` among the events; a left click, a key or a hover starts nothing), `deliver/menu.rs` watches the app's process for 1.5 s on the delivering (UI) thread: `SetWinEventHook` for `EVENT_OBJECT_SHOW` and `EVENT_OBJECT_LOCATIONCHANGE`, out of context, filtered to the pid, and one thread timer that ends the watch; a new click replaces it; nothing is hooked or timed at rest. The hooks are made before the callbacks are posted, and the visible windows of the process are noted (the app's own window is not a menu). A window counts as the menu when it is a top-level one (`OBJID_WINDOW`, no parent; an owner is fine), visible, not cloaked, looks like a menu (class `#32768`, or no `WS_CAPTION` and either `WS_POPUP` or `WS_EX_TOPMOST | WS_EX_TOOLWINDOW`: `rule::looks_like_menu`; G HUB's `WinUIDesktopWin32WindowClass` menu is the last kind, **[M]** 2026-12-06: style 0x04030000, ex style 0x88), smaller than half the icon's monitor in both directions and not a window that was visible at the click with another rectangle. **Only** when its monitor (`MonitorFromWindow`) differs from the icon's (`MonitorFromPoint(anchor)`) it is moved with `SetWindowPos(NOSIZE\|NOZORDER\|NOACTIVATE\|NOOWNERZORDER\|ASYNCWINDOWPOS)` (queued to the app's thread: a hung app cannot stall the UI thread): centred on `anchor.x`, top at `anchor.y` (the bar's bottom edge), clamped into the monitor's work area (physical pixels; `rule.rs`, pure and tested). An app that moves it back is moved again, at most 3 times per click; a window whose size changed after our move (the other monitor's DPI) is centred again with its new size, inside the same cap. An elevated app (UIPI refuses the move, and the queued call would not say so) is found out up front, from its token (`TokenElevation`): one warning, no watch. A move the queue refuses (the window is gone) logs one warning and ends the watch. One info line per move: `tray menu of pid N (exe) opened on another monitor at (x, y, w, h); moved under the icon to (x, y)`. The click probe is unchanged. **Unverified live:** whether G HUB's WinUI window takes the move without putting itself back. |
| **Guard** | The UI tells the guard `DBB_TRAY_HOSTING` (1 when the window exists, 0 when it is gone). If the UI process ends while it is 1 (a crash, a kill, a hang), the guard posts `TaskbarCreated` once (to windows of other processes) from its UI-exit path and from its own stop of the UI. |
| **Tray row** (`top_bar/tray_row.rs`, `compose`, `bars`) | The icons sit **in the top bar**, at the left end of the right group: the chevron, then (expanded) the icons, then a "more" item when they do not all fit. The chevron points left while collapsed ("show") and right while expanded ("hide"); a left click toggles `top_bar.tray_expanded` **of that bar's monitor** (default false; that bar changes at once and is the only one drawn again, the file is written with `dbb_config::update` by a worker that coalesces the clicks per monitor, the settings watch reads it back; an edit of the file wins, `follow_setting`, per monitor). `tray_row::fit` decides how many icons fit (pure, tested); the row takes room between the clock and the speaker, so the left text is cut only on a bar too narrow for the clock. Clicks, double click and hover on an icon use the popover's events (`tray_row::Gestures`) and the same `tray::deliver`; the anchor is the middle of the icon's plate on its lower edge. The tip (dwell 400 ms, any icon that does not draw its own pop-up) is the system tooltip control in tracking mode (`top_bar/tip.rs`). **Explorer's own volume icon is not listed** (`model::is_explorer_volume`: owned by the shell's process with `uID` 100; **observed live 2026-12-06**: `pid=explorer hwnd=0x50408 id=100 tip="Speakers (USB): 100%"`, not documented). |
| **Chevron and popover** | The popover (all icons, pinnable, same glass and refraction rules, `visual-design.md` §4 "Tray popover") opens from the row's "more" item and from a right click on the chevron. |

Decisions and limits. **(1) A click closes the popover first** (not pinned), in this order: the popover closes **without giving the foreground back**
to the window it came from (`Content::gives_foreground`, `popup::pin::should_restore(.., to_app, ..)`) and its windows are hidden **before** `Content::closed` runs
(`pool::close_and_report`), then `AllowSetForegroundWindow(pid)` (`ASFW_ANY` only when the process is unknown, never as a fallback for a refusal), then the posts (`Delivery::acts`: the grant first, never for a hover; one debug line per click lists the grant and each message with its `wParam` and
`lParam`). The app handles them on its own thread afterwards, so its menu is not behind our glass. **Cause of "right-click menus sometimes do not pop"** (by reading the code; not reproduced live):
the popup host restored the foreground to the user's window (`SetForegroundWindow(previous)`) in the same turn that posted the callbacks. An app opens its
tray menu with `SetForegroundWindow(own window)` then `TrackPopupMenu`; if the app ran first, our restore took the foreground from it and the menu closed at once (a menu
closes when its owner loses the activation); if our restore ran first, the app asked for the foreground with the foreground-lock rules against a window that was not ours any more.
Either order depends on thread timing: "sometimes". Inline icons have no popover to close: the foreground stays with the user's window and the grant and posts are made in the click's own turn. **(2) Version 4** gets the plain mouse messages in the version 4 encoding
(`wParam` = the anchor, `lParam` = event and id) and then the documented event: left `WM_LBUTTONDOWN`, `WM_LBUTTONUP`, `NIN_SELECT` (a double click: the second click sends `WM_LBUTTONDBLCLK`, `WM_LBUTTONUP` and no second `NIN_SELECT`); right
`WM_RBUTTONDOWN`, `WM_RBUTTONUP`, `WM_CONTEXTMENU`; a key sends `NIN_KEYSELECT` or `WM_CONTEXTMENU` only **[U: that the shell sends both is observed behaviour of apps that wait for one or the other, not documented]**. **(3) `Shell_NotifyIconGetRect`**: answered by us for the icons in our list
(`WM_COPYDATA`, `dwData` 3, 40 bytes; shell32 asks twice, op 2 for `MAKELONG(left, top)` and op 1 for `MAKELONG(width, height)`, 16-bit signed lanes in the
low 32 bits of the `LRESULT`; read off the real shell32 with a stand-in `Shell_TrayWnd` on a private desktop, 2026-12-06; layout in `dbb_win::tray::rect`).
The reply is the icon's plate on the bar of the last click, else on a bar that draws it, else the chevron's (the icon is in the popover); an icon not in our list
is forwarded to explorer as before (`tray::rects`, published by `present`). Before this, explorer answered with the position of the icon in its own hidden tray
**[U: which apps ask is not known; neither Epic's launcher nor G HUB imports it]**. A tray click now logs one `info` line (the grant, the posted messages with
`wParam`/`lParam`, the anchor, whether the app's process is elevated). **(3b) What the next log shows** (2026-12-06, `dbb-shell.log`, `info`; both apps work with explorer, not with us; the click log of the previous round named pid 23608 as G HUB, but that is Wallpaper Engine: **G HUB is `lghub_system_tray.exe`, v0, callback `0x500`; Epic is v0, callback `0x8054`**; the first `tray click` line carries the pid and the new `tray call from pid N (name.exe)` lines name the program). Every `WM_COPYDATA` that reaches the host writes one line, rate limited per sender (`dbb_win::tray::trace`: structural calls 24 at once then one per 2 s, a `NIM_MODIFY` 3 at once then one per 30 s): `NIM_*` with layout, tier, `cbSize`, window, id, flags, callback, state, the `uVersion`/`uTimeout` field (`u`), GUID, the table's outcome and explorer's reply; `Shell_NotifyIconGetRect` with its op, window, id, GUID and who answered with what; any other `dwData` (app bar calls are 0) with its size; messages to the window from the private range or registered ones. One click after `tray click` shows `tray click probe 400 ms later`: the windows the app's process has (class, rectangle, visible), the foreground window and the pointer, so an app that opens no menu is told apart from one that opens it off the screen or behind. **Cause of the G HUB menu at the origin, found by its imports (not reproduced): it imports `FindWindowW`, `GetWindowRect`, `GetSystemMetrics` and `MonitorFromWindow`, no cursor function and no `Shell_NotifyIconGetRect`; a v0 callback carries no position, so it reads the rectangle of `Shell_TrayWnd` to learn the edge and place the menu. Our window was 1 x 1 at (0, 0). It now has the strip of the bar the pointer is on** (`tray::rects::strip`: what the monitor's work area lost on its **top** edge to our bar, `dbb_win::tray::rect::strip_of`; a dock's strip at the bottom never counts, or apps would read a bottom taskbar while `ABM_GETTASKBARPOS` says top; set on hover and click, and for the primary monitor when the window exists; `SWP_ASYNCWINDOWPOS`, never shown). **[U]** how G HUB uses it. **Epic** imports `GetCursorPos`, `MonitorFromPoint`, `GetMonitorInfoW`, `AttachThreadInput`, `SetForegroundWindow`, no taskbar lookup, and draws its own Slate menu (`SystemTrayMenu.*`, with a down arrow: it is meant to open above the pointer); the cause is **not known**. Hypotheses the log tells apart: (a) Epic set version 4 before we hosted and did not send `NIM_SETVERSION` again after `TaskbarCreated`, so we deliver the version 0 encoding (no `WM_CONTEXTMENU`, no id in `lParam`), look for `NIM_SETVERSION` and the `u` of its `NIM_ADD`; (b) the menu opens above a pointer at the top edge, off the screen, look at the probe's rectangles. A call that names an icon added with a GUID by window and id only now finds it (`IconTable::resolve`). **(4) Balloons** (`NIF_INFO`) reach explorer through the
forwarding and show as it shows them; we draw none. **(5) Elevated apps**: their icons are in the popover (they call us), but our callback posts to
them are refused by UIPI unless the app allows them; explorer has the same limit **[U]**. **(6) `SHAppBarMessage`** looks the window up with `FindWindow` inside
shell32: while we host, the app bar calls of every program (ours, the guard's `ABM_SETSTATE`) pass through our forwarding. **Calls with shared data do not survive it** (found 2026-12-06; the spike's run 3 only saw explorer's `TRUE`): `QUERYPOS`/`SETPOS` carry a shared-memory handle made for the process of the window `FindWindow` returned (ours; from this very process it is not even a handle). Explorer cannot open it, answers `TRUE` and reserves nothing. Calls without shared data (`NEW`, `REMOVE`, `ACTIVATE`, `WINDOWPOSCHANGED`, `GETSTATE`, `SETSTATE`) work. So our own bars send their app bar messages to explorer's window themselves (`appbar::call`: `WM_COPYDATA`, `dwData` 0, 64 bytes, the data in a block from `SHAllocShared` for explorer's process, `SendMessageTimeoutW` with 2 s) whenever explorer's window is found, host or not (`SHAppBarMessage` waits without limit; it stays only as the fallback when explorer has no window and no host runs). Explorer's window is cached (`appbar::explorer_cache`: checked with `IsWindow` and its pid, looked up again on `TaskbarCreated` or when it is gone). A bar window's own `ABM_ACTIVATE`/`ABM_WINDOWPOSCHANGED` go out only while the bar is registered, and `WINDOWPOSCHANGED` once, 100 ms after the last move (`appbar::notice`), not per `SetWindowPos` of a slide. Open: other programs' `QUERYPOS`/`SETPOS` (and explorer's own, for its secondary taskbars) still go through the forward and reserve nothing while we host. A later option, not built: relay them, the way ManagedShell's `AppBarManager` does (the host takes the call, makes the shared block for explorer itself and sends it on). The guard's `ABM_SETSTATE`/`GETSTATE` (no shared data) go straight to explorer's window with `SendMessageTimeoutW` (2 s, `SMTO_ABORTIFHUNG`; `dbb_taskbar::os::windows::appbar_wire`), so a stalled host cannot block it; `SHAppBarMessage` is the fallback when explorer has no taskbar window. The first direct `SETPOS` is checked once: the monitor's `rcWork` must have lost the strip, else one warning is logged.
**(7) Explorer's own icons** (microphone, Bluetooth, Safely Remove Hardware) are listed like any app's; only its volume icon is left out
(owner decision 2026-12-06: our speaker is the volume control; rule in "Tray row" above). **(8)** An app whose window sends `NIM_*` for another process's window can make
the host post its callback messages to that window; a same-user process can post to it anyway, and the message set is small (the event ids, the id the app chose).

#### 6.5 Icons added to explorer before or around the host: the explorer observer (spec and build, 2026-12-07)

**Status: built (build steps 1 to 4); step 5, the owner's live run, is open.** What was built differs from the spec below in
these points only:

- `dbb-trayhook` is `crate-type = ["cdylib", "rlib"]`: the rlib gives `dbb-shell` the shared names (`OBSERVER_CLASS`,
  `OBSERVED_TRAY_CALL`, `HOOK_EXPORT`) and `dbb-win` is a dev-dependency (a test compares `MAX_PAYLOAD`). The DLL is built
  by `cargo build -p dbb-trayhook` or `--workspace`, not by building `dbb-shell` (the ignored live test says so). Its
  `build.rs` links the C runtime statically like `dbb-admin-helper`'s; imports measured: the release DLL imports
  `user32`, `kernel32` and `advapi32`; the debug DLL adds `api-ms-win-core-synch-l1-2-0` and `ntdll` (`tests/imports.rs`
  checks both against the KnownDLLs list).
- The observer is `host/observe/` (`mod.rs` the handle and the `hook`/`unhook` steps, `thread.rs` the thread, window and
  report, `hook.rs` the Win32 calls, `cache.rs` + `sha256.rs` the copy by content hash (SHA-256 written here: no dependency),
  `own.rs` the ring of recent forwards, `stamps.rs` the order of the two inputs, `plan.rs` when to install or follow,
  `apply.rs` the host side). `steps::Steps` gained `hook` (after `raise`, before the first `broadcast`) and `unhook` (first in
  the drop guard, before `destroy` and the last `broadcast`). `observe::start` waits for the thread (3 s at most) so the hook
  is in before the broadcast; a thread that is not up by then is **given up** (a shared cancel flag: it ends before it installs
  a hook, or removes the one it installed, and drops its window), so no hook is left that nobody holds. A reason not to observe
  (dbb elevated, no DLL, no hook) is one log line and the host runs as before. **Explorer with no tray window at the start does
  not stop the observer**: the thread runs without a hook (`Plan::WaitForTray`) and `follow` (at `TaskbarCreated`) installs it
  when a tray thread exists.
- **Audit fixes (2026-12-07), over the spec below.** (1) The hook is `WH_CALLWNDPROCRET`: it runs after explorer handled the call
  and sends explorer's answer (`CWPRETSTRUCT.lResult`) in the `wParam` of the report; the app that made the call is still
  blocked in `Shell_NotifyIcon` until the hook returns, so its `HICON` is valid. An unknown icon is adopted from a reported
  `NIM_MODIFY` only when explorer's answer was non-zero, exactly as for a forwarded call (`adopt_after_forward`); a reported
  call explorer answered 0 for is applied as the table sees it (an update of an unknown icon: refused, no ghost). (2) **Circuit
  breaker:** when `SendMessageTimeoutW` returns 0 the hook stores `GetTickCount64() + 5000` in a static and sends nothing until
  then (one load and one compare per tray call), so a stuck dbb costs explorer's tray thread one wait per five seconds, not one
  per call. The wait is 50 ms. Measured (in process, 300 hooked calls, debug build): median 0.14 ms, slowest 0.6 ms at normal
  priority; at idle priority, which starves the observer's thread, a tail of 20 to 26 ms; 25 ms was too close to that, 50 ms is
  not. (3) **Who owns the observer window.** On a cache hit the hook checks the class again with `GetClassNameW` (a raw import:
  the `windows` crate's wrapper unwraps, a panic path in explorer) and the cached handle is dropped when it no longer matches; a
  freshly found window is accepted only when its process's integrity level (`OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`,
  `OpenProcessToken`, `GetTokenInformation(TokenIntegrityLevel)`; `advapi32` is a KnownDLL) is at least explorer's own, checked
  once per new handle; a window of the class that fails it is walked past (`FindWindowExW` with `hwndChildAfter`, 8 candidates
  at most). (4) The hook checks the class of the target window **before** it reads `lParam` as a `COPYDATASTRUCT`. (5) **Own
  forwards** are a ring of the last 8 payloads, each consumed by the report that equals it (`own::Ring`): a forward that timed
  out (explorer still handles it) leaves its entry, so its late report is dropped as ours; a forward that was answered is
  forgotten at once (its report always comes before its answer); an entry also goes after 4 s (twice the forward's 2 s wait).
  (6) The cached DLL copy is held open, shared for reading only, from the hash check for as long as the observer lives
  (`cache::Verified`, kept in the thread's state after the library): dbb's own `LoadLibrary` and explorer's loads (the first
  hooked message, a follow after an explorer restart) map the file that was hashed, and nobody can write, replace or delete it;
  the temporary name of a write is unique (process id, a counter, the time). (7) A report lost because the observer's state
  was borrowed (a message sent to its window inside `follow`) is counted in `observed_lost`. (8) **A late report is not a fresh
  call.** The hook's `wParam` is `(low 32 bits of GetTickCount64 at the call) << 1 | (explorer's answer != 0)`
  (`filter::pack_report`). The observer takes the age of a report (`filter::report_age`); past `SEND_TIMEOUT_MS` (50 ms) the
  hook has given up and its sender may have been answered, so the report is never applied: when it equals an entry of the ring
  it is dropped as ours (`own_dropped`), else it is counted in `observed_late`. (9) The circuit breaker holds for the window
  whose send failed (`PAUSED_FOR`): a lookup that finds another window sends again. (10) A stop first posts `WM_APP_STOP` to
  the observer's window, which removes the hook while the loop still answers, then `WM_QUIT`; a `follow` that is still queued
  installs nothing after it.
- **Every message sent on explorer's tray thread passes through the hook** once it exists: the procedure is entered for all of
  them (one compare each; `GetClassNameW` only for a `WM_COPYDATA`). The owner's before and after idle measurement should include
  a message-heavy action on the taskbar (opening the notification overflow, hovering icons, a burst of `Shell_NotifyIcon`
  calls from a chatty app), not only a quiet desktop.
- **Explorer restart**: `WM_APP_FOLLOW` (no payload) to the observer's window at `TaskbarCreated` and again at the 400 ms timer;
  the observer looks explorer's tray window up itself and hooks its new thread when the window or thread changed
  (`plan::follow`). It takes nothing from the message: anyone can post it.
- A reported `NIM_SETVERSION` for an icon we do not hold is **remembered** (the table's pending version, as for a direct call)
  and given to the icon when its next `NIM_MODIFY` is adopted: a `NIM_SETVERSION` carries no callback or picture, so it cannot
  make an icon by itself.
- Reports reach the host through a bounded queue (512) and one coalesced `WM_APP_OBSERVED`, applied 64 at a time. The host
  window procedure and the observer's are under `guarded`.
- The log: `tray observer: hook installed on thread T of pid N (exe) (window W)` once per install, `tray observed from pid N
  (exe): … -> outcome` per call (same rate limits as `tray call`), `tray observer: no hook (reason)` and `not started (reason)`.
  Counters at debug when the host stops: `observed`, `own_dropped`, `stale_dropped`, `observed_lost`, `observed_late`, `hook_installs`,
  `uipi_refused`.
- Tests: `cargo test -p dbb-shell observe` (own-forward ring, `Stamps`, `plan`, SHA-256 vectors, the cached copy and its hold,
  the observer window procedure `observe::thread::tests`, the spawn timeout and the no-tray start `observe::tests::start`, the
  host side `host::tests::observed`), the `Refusals` tests, the steps order, `cargo test -p dbb-trayhook` (filter, breaker,
  owner check, hook procedure, import table of the debug **and** the release DLL, no panic text in the release DLL, export).
  The in-process tests are `observe::tests::live` and `live_start` (`#[ignore]`, run once after `cargo build -p dbb-trayhook`,
  with no dbb-shell running; `live` prints the measured round trip with `--nocapture`).

**Problem.** The NVIDIA icon and Riot Vanguard's icon never show in our tray. Seelen UI shows them.

**Evidence (owner's PC, 2026-12-07, read-only probes; nothing was sent to other programs).**

| What | Found |
|---|---|
| Integrity levels (`OpenProcessToken`, `TokenIntegrityLevel`, `TokenElevation`, `TokenElevationType`) | `vgtray.exe` (pid 14628), the five `NVIDIA Overlay.exe` (15596 …), explorer and dbb: **medium (0x2000), not elevated** (elevation type 3, limited). So UIPI does not explain Vanguard or the Overlay. `NVDisplay.Container.exe` pid 5384 runs **in session 1 but its token cannot be opened from medium** (`tasklist /v`: user N/A, a SYSTEM process started by the service pid 3464); same for `nvcontainer.exe` pid 13756. |
| Which NVIDIA program owns the icon | `HKCU\Control Panel\NotifyIconSettings` (explorer's per-icon settings) has **"NVIDIA Settings", uid 1051, `NVDisplay.Container.exe`** (and an older `nvcontainer.exe` entry), **no entry for `NVIDIA Overlay.exe`**. The live owner window is a **message-only** window of pid 5384, class `NotificationIconWindowClass` (`FindWindowEx(HWND_MESSAGE, …)`). An earlier host run logged the same icon reaching us when the container started **after** the host: `tray call from pid 49384: NIM_SETVERSION … hwnd 0x201be uid 1051 callback 0xb00` (no exe name: its process cannot be opened). So the icon works with us when its add comes after the host. |
| Vanguard's windows | `VanguardTrayWindowClass` (top-level, hidden, 0x80450), `VanguardPanelClass`, `VanguardTrayContextMenuHostClass`. Its exe is obfuscated: a string scan finds `Shell_NotifyIcon` but neither `TaskbarCreated` nor `ChangeWindowMessageFilter` (not conclusive). |
| Order | explorer 20:23:27, NVIDIA containers 20:23:29, Overlay 20:23:33, vgtray 20:23:36, **dbb-shell 20:23:59**. Both icons were added to explorer 23 to 30 s before our window existed. |
| What our host saw (`dbb-shell.log`, start at 20:23:59) | Broadcast `posted to 191 windows`; 9 icons held after 2 s (explorer's, better-mic, Discord ×2, memreduct, G HUB, Wallpaper Engine); **no call from vgtray or from pid 5384** in the 11 minutes logged. In the first 0.76 s the host logged **explorer's `Shell_TrayWnd` found before ours 9 times** (`was found before our window … raising it`) and spent its 3 rebroadcasts by 0.35 s. Any `Shell_NotifyIcon` made in one of those gaps went to explorer only, and our adoption path needs a later `NIM_MODIFY`, which static icons (Vanguard, NVIDIA Settings) never send. The run before showed the same for vgtray (only the saved-list restore put it back, never a call). |
| Our broadcast | `EnumWindows` + `PostMessageW`: a failed post is silently not counted, so a UIPI refusal (higher-integrity receiver that did not allow `TaskbarCreated` with `ChangeWindowMessageFilterEx`) is invisible in the log. Message-only windows are never enumerated (nor reached by `HWND_BROADCAST`). |

**Cause.** Not version or `NIF_GUID` handling: no call from either app reached our window at all, and nothing failed to parse. Not a
different channel: both use `Shell_NotifyIcon`, which goes to the first `Shell_TrayWnd` (spike S3). The cause is that **we only see
calls that reach our window**:

1. Both apps added their icon to explorer before our window existed (sign-in order).
2. After our `TaskbarCreated`, either they did not add again, or their add landed on explorer during one of the z-order gaps
   (explorer's taskbar puts itself above ours again and again right after a broadcast; 9 times in 0.76 s here). The log cannot tell
   the two apart; both end with the icon held by explorer only.
3. For the NVIDIA container (a SYSTEM-integrity process), our post is also subject to UIPI; whether NVIDIA lets `TaskbarCreated`
   through is unknown, and we do not log refusals.

**How Seelen UI gets them (its technique, in our words).** Seelen UI does not compete with explorer for `FindWindow`. It keeps
explorer as the only tray and **watches explorer's tray from inside**: it loads a small DLL of its own and installs a
`WH_CALLWNDPROC` hook (ours is `WH_CALLWNDPROCRET`, see below) limited to **the thread that owns explorer's `Shell_TrayWnd`** (`SetWindowsHookEx` with that thread id), so
the system maps the DLL into explorer and calls the hook before explorer's window procedure handles each sent message. The hook
ignores everything except `WM_COPYDATA` with `dwData` 1 sent to a window of class `Shell_TrayWnd`, checks the size, reads the
notify-icon data and passes add, modify, set-version and delete to the main process over IPC. When the hook is in place it
broadcasts `TaskbarCreated` (`SendNotifyMessage` to `HWND_BROADCAST`) so apps add their icons again, now in its view. A modify or
set-version for an icon it does not know is taken as an add (an icon added before the hook). Icons whose owner window is
destroyed are dropped (a window-destroyed event, then `IsWindow` and a pid check). Clicks go straight to the app's window with
`SendNotifyMessage` after `AllowSetForegroundWindow`. Seelen also copies the DLL to a file named by its content hash before
loading it, because explorer can keep a hook DLL mapped after the hook is removed. It does **not** read explorer's existing
icons: it reads only explorer's per-icon settings in the registry (order, pinned), never the live list. So Seelen also sees an
icon only if its add or a later call happens while the hook is in. Because every call goes to explorer, no call is lost to a
z-order race, and calls from elevated and SYSTEM processes reach explorer like any other (higher to lower integrity is allowed).

**Options.**

| Option | What | Cost / risk | Verdict |
|---|---|---|---|
| O1. Tune the host only | Deliver `TaskbarCreated` with `SendNotifyMessageW`, log UIPI refusals, start dbb earlier at sign-in | Small. Does not fix the race: an add made while explorer's window is first is still lost | Part of O3 (first two items) |
| O2. Observer only (Seelen's model) | Remove our `Shell_TrayWnd`; mirror explorer through the hook | Loses what only a host can answer: `ABM_GETTASKBARPOS` and `Shell_NotifyIconGetRect` (menus would open at explorer's hidden bottom taskbar again: G HUB, Epic, 6.5 "Where an app's menu opens"). Code inside explorer | Rejected |
| **O3. Host + explorer observer** | Keep the host as built. Add the hook on explorer's tray thread as a **second input**: every tray call that explorer receives **directly from an app** is applied to our model as if it had reached us | One small DLL in explorer (crash risk, below); ordering of two inputs | **Recommended** |

**O3 design.**

*Parts.*

- **`dbb-trayhook`** (new cdylib crate, x64): one exported hook procedure (`WH_CALLWNDPROCRET`, see "Audit fixes" above). For
  each call: if `code < 0` or the message is not `WM_COPYDATA`, call `CallNextHookEx` at once (one compare on the hot path).
  Else, if the target window's class is `Shell_TrayWnd` (checked before `lParam` is read), `dwData` is 1 and
  `1 <= cbData <= dbb_win::tray::payload::MAX_PAYLOAD` with a non-null `lpData`, and the circuit breaker is not open, find the
  observer window (`FindWindowExW(HWND_MESSAGE, hwndChildAfter, "DesktopButBetter.TrayObserver", None)`, accepted only when its
  process's integrity level is at least explorer's; cache the handle, re-check its class with `GetClassNameW`) and send it a
  `WM_COPYDATA` whose `dwData` is a private 64-bit magic (`OBSERVED_TRAY_CALL`), whose `wParam` is the tick the call was read
  at and explorer's answer to it (`filter::pack_report`) and whose bytes are explorer's received bytes unchanged, with `SendMessageTimeoutW(SMTO_ABORTIFHUNG | SMTO_BLOCK,
  50 ms)`; a send that returns 0 opens the breaker for 5 s. Then call `CallNextHookEx`. Nothing else: no allocation, no logging, no file or registry access, no parsing (parsing stays in dbb with the
  tested `payload::parse`). **It must not panic**: the release profile aborts on panic, which would end explorer. Lints
  `deny(clippy::unwrap_used, expect_used, indexing_slicing, arithmetic_side_effects, panic)` on the crate; raw pointers only after
  null and size checks; no `DllMain` work.
- **Observer** (`dbb-shell/src/tray/host/observe.rs`, new thread `tray-observe`, owned by the host): a message-only window of class
  `DesktopButBetter.TrayObserver`. On `WM_COPYDATA` with the magic: copy the bytes (size capped first), stamp them with the next
  value of a process-wide call counter, drop them if they are **one of our own forwards** (below), parse them, and if the call
  carries `NIF_ICON`, read the picture now with `icons::extract` (the app is still blocked in its call, so its `HICON` is valid).
  Push `(stamp, packet, image)` into an `mpsc` channel and post `WM_APP_OBSERVED` (no payload) to the host window. Reply 1.
  Nothing it does sends a message to explorer, so the hook's wait cannot deadlock.
- **Host side**: on `WM_APP_OBSERVED` drain the channel and apply each observed call through the same path as a direct call
  (`handle_packet`, watch the process, arm the order and snapshot saves, wake the UI), but **without a forward and without a reply**.
  A `NIM_MODIFY` for an unknown icon that carries a callback and a picture is taken as an add **only when explorer answered the
  call non-zero** (the report carries the answer; explorer handled the call before the hook ran, so an icon it holds answers
  `TRUE`, as for the forwarded call in `adopt_after_forward`); one explorer answered 0 for is not adopted. The deleted-keys block
  (32) still prevents ghosts; the adopted icon gets the same one `TaskbarCreated` per process (`tell_once`). A reported
  `NIM_SETVERSION` for an unknown icon is remembered and given to the icon when its `NIM_MODIFY` is adopted (it carries no
  callback or picture, so it never makes an icon). Log line: `tray observed from pid N (exe): NIM_* … -> outcome` (same rate
  limits as `tray call`).

*Own forwards.* Explorer's hook also sees every call our host forwards, **including one whose send timed out** (explorer may
handle it later: its report then comes after the host stopped waiting, and a stack of forwards in progress would not know it).
Before `forward()` sends a tray payload it puts the bytes in a ring of the last 8 forwards (`Ring`, with the time); a report equal
to an entry is ours, is dropped (counted) and **consumes the entry**; when the send is answered the entry is removed at once
(the hook reports a call before the sender gets its answer, so no report is still to come), when it timed out the entry stays
until its report, 4 s (`MAX_AGE`, twice the forward's wait), or the ring is full. A report older than the hook's own wait
(50 ms, by the tick it carries) is never applied: it is dropped as ours when it equals an entry, else counted (`observed_late`). Sequence tested: ADD forwarded and timed out, the app's DELETE reaches us, the late
ADD is reported: dropped as ours, the icon stays deleted. Pure: `Ring::push`, `take_match`, `settle`.

*Order of the two inputs.* A direct call is a sent message (handled at once on the host thread); an observed call reaches the host
as a posted wake, so it can be handled after a newer direct call of the same app. Example: an app answers `TaskbarCreated` with
`NIM_DELETE` (lands on explorer) then `NIM_ADD` (lands on us); applying the delete late would remove the fresh icon. So the host
stamps each direct tray call on entry with the same counter and keeps, per icon key (GUID, else window and id), the stamp of the
last direct call (bounded: 256 keys, oldest out). An observed call whose stamp is older than the last direct call of its key is
dropped (counted, logged at debug). Pure: `Stamps::note_direct(key, stamp)`, `Stamps::is_stale(key, stamp)`.

*Delivery of `TaskbarCreated`.* In `explorer::post_to` and `forward::tell_once`, use `SendNotifyMessageW` instead of
`PostMessageW` (same skip rules, still per window, never `HWND_BROADCAST`). To a window of another thread it returns at once like
a post, but the message is a sent one: `GetMessage` and `PeekMessage` dispatch it whatever filter the app's loop uses, before its
posted messages. When it fails with `ERROR_ACCESS_DENIED` (UIPI), count the window and remember its process; the broadcast line
adds `k refused by UIPI (pid exe, … at most 8)`. Pure: a `Refusals` collector and its formatter.

*Hook life.*

- Install when the host's window exists and **before the first broadcast** (so re-adds that land on explorer are seen), on the
  observer thread: `LoadLibraryExW` of the cached copy, `GetProcAddress`, `GetWindowThreadProcessId(explorer's Shell_TrayWnd)` from
  `find_explorer_tray`, `SetWindowsHookExW(WH_CALLWNDPROCRET, proc, module, that thread)`. One info line with explorer's pid and
  thread. A failure is one warning; the host runs as today.
- **DLL file**: never loaded from `target/` or the install folder directly. Copy `dbb_trayhook.dll` (next to `dbb-shell.exe`) to
  `%LOCALAPPDATA%\desktop-but-better\hook\dbb_trayhook-<sha256 first 16 hex>.dll` when no identical copy exists (atomic write),
  and delete other copies best effort (one still mapped by explorer fails and is retried at the next start). Reason: explorer may
  keep a hook DLL mapped after `UnhookWindowsHookEx` **[U: when user32 unloads it is not documented]**, which would lock the build
  output and the installed file. The verified copy stays open (shared for reading only) while the observer lives, so explorer's
  later loads of it by path get the file that was hashed.
- **Explorer restart** (`explorer::on_taskbar_created` with `is_restart`): the old hook died with explorer's thread; call
  `UnhookWindowsHookEx` on the old handle (a failure is fine) and install on the new tray thread before the 400 ms rebroadcast.
- **No tray window at the start** (explorer starting): the thread runs without a hook; the `TaskbarCreated` that follows makes
  `follow` look explorer's tray window up and install the hook then.
- **A start that is too slow** (the thread is not ready after 3 s): the starter sets a cancel flag and goes on without an
  observer; the thread checks it before it installs a hook and again after it says it is ready, and ends (removing the hook,
  destroying its window) when it is set. Nothing stays hooked that no handle holds. **The starter blocks its own thread**, so
  nothing the observer's thread calls during the start may send a message to a window of the host's thread. Live case: the
  start always took the full 3 s, because explorer's lookup (`explorer_primary_taskbar`) read the title of every
  `Shell_TrayWnd`, ours included, and `GetWindowTextW` on a window of the calling process sends `WM_GETTEXT`, which from
  another thread waits for the owner to pump. The lookup now skips windows of this process before it reads a title.
- **Stop** (setting off, quit, end of session): `UnhookWindowsHookEx` before the window is destroyed and before the final
  `TaskbarCreated`; then end the observer thread. A dbb crash: the system removes a thread's hooks when the thread ends
  **[U: observed behaviour; check live once]**; a hook left behind finds no observer window and returns at once.
- **Not installed** when dbb's own token is elevated (`TokenElevation`): explorer (medium) could not send to our window without
  opening it with `ChangeWindowMessageFilterEx`, which we do not want. One info line. Not installed in an isolated (test) host
  unless the test names a target thread.

**Edge cases.**

| Case | Behaviour |
|---|---|
| dbb starts after the apps (this report) | Broadcast after the hook: a re-add lands on us (direct) or on explorer (observed); both are held. An app that never re-adds is still missing: only the saved-list restore (same app instance) or an earlier start helps (open question 1). |
| Explorer restarts | Hook re-installed on the new thread; apps re-add to the new explorer (observed) or to us. |
| dbb restarts | New observer, new hook, same cached DLL; restore pass unchanged. |
| An app restarts | Its new add reaches us or explorer; either is held. |
| Elevated or SYSTEM app | Its calls to explorer are observed (higher to lower integrity is allowed). `TaskbarCreated` and click callbacks to it still need its own `ChangeWindowMessageFilterEx`; refusals are now logged. |
| Message-only icon window (NVIDIA) | No broadcast reaches it (by design of Windows); the app decides from its other windows. Observation does not depend on it. |
| Explorer hung | The hook is not called; nothing waits on our side. |
| dbb hung or slow | The hook's send ends after 50 ms or at once (`SMTO_ABORTIFHUNG`); the first failure opens the breaker and the hook sends nothing for 5 s, so explorer's tray thread waits at most 50 ms per 5 s. |
| A report spoofed by another program | Same trust as the host window: any same-user program can call `Shell_NotifyIcon` anyway. The bytes go through `payload::parse`. |
| A program that squats on the observer's class (the other direction: it receives explorer's tray calls, and can stall explorer's tray thread) | The hook sends only to a window whose process has an integrity level at least explorer's (a sandboxed or low-integrity process is refused), walks past an impostor to the next window of the class (`FindWindowExW` lists the **newest window first**, so an impostor made after dbb's is met first; at most 8 candidates are looked at, so 8 impostors newer than dbb's hide it: the observer is denied, explorer's work stays bounded), and re-checks the class of its cached handle. The cache is empty after an explorer restart (explorer's process is new), so the walk and the integrity check run again then. A same-user medium-integrity program can still create such a window before dbb does: it then sees the tray calls (its own `Shell_NotifyIcon` is the same data, but also other apps' tooltips and callbacks) and the breaker bounds the stall it can cause to 50 ms per 5 s. Not prevented, bounded. Negative verdicts are not cached: an impostor is judged again at each lookup (an `OpenProcess` and a token read per candidate, at most 8 per tray call while no trusted window is found). |

**Safety.** The DLL runs inside explorer: a fault there ends explorer, which AGENTS.md forbids us to cause. Hence the minimal,
no-panic hook above, reviewed line by line, and the in-process test below before any live run. We never unload anything from
explorer by force and never start, kill or restart explorer; the live check of an explorer restart uses only the Task Scheduler
route in AGENTS.md and only with the owner's OK. The taskbar restore paths (guard, `DBB_TRAY_HOSTING`, final `TaskbarCreated`)
are unchanged; the hook does not touch taskbar visibility. Note for the owner: Vanguard is an anti-cheat; a thread hook in
explorer is common (Seelen UI does it) but **[U]** whether any anti-cheat flags it.

**Performance.** Event-driven: the hook costs one compare per message on explorer's tray thread and real work only for tray
`WM_COPYDATA` (a few per second at most); the observer thread blocks in `GetMessage`; no timers, no polling. Counters (logged at
debug when the host stops): observed calls, own forwards dropped, stale dropped, hook installs, UIPI refusals. One before/after
idle measurement by the owner (same command as the hook counters run), **including a message-heavy action on explorer's taskbar**:
once the hook exists, every message sent on explorer's tray thread passes through it (see the status block above).

**Tests.**

- Pure (`cargo test -p dbb-shell`, `-p dbb-trayhook`): `is_own_forward`; `Stamps` (stale and fresh, bound of 256);
  `Refusals` formatting; the hook's filter as a pure function (message, class match, `dwData`, size bounds); cached file name from
  the content hash; the steps order (hook installed after the window and before the first broadcast, removed before the destroy and
  the final broadcast) in the `steps` fake.
- In-process, no explorer and no desktop window (`#[ignore]`, run once after `cargo build -p dbb-trayhook`): a test thread owns a
  message-only window of class `Shell_TrayWnd` (built like the existing `fake_explorer`, which uses a private class; a
  message-only window is never returned by `FindWindow`, so no app's call can reach it), the observer hooks **that** thread with the built DLL,
  the test sends a `NIM_ADD` `WM_COPYDATA` to it and checks the host model holds the icon; a second send while the test marks it
  as an own forward checks it is dropped.
- Live only (owner, once, at the end): sign out and in with dbb starting after vgtray and the NVIDIA container; the log shows the
  hook install, then `tray observed …` or `tray call …` lines from `vgtray.exe` and from the unnamed pid with uid 1051, or none
  (then answer open question 1). An explorer restart check only with the owner's OK, through the Task Scheduler route.

**Files.**

- New `crates/dbb-trayhook/` (`Cargo.toml` with `crate-type = ["cdylib"]`, `src/lib.rs`, `src/filter.rs`, `src/filter/tests.rs`);
  root `Cargo.toml`: workspace member (any new `windows` feature goes in `[workspace.dependencies]`).
- `crates/dbb-shell/src/tray/host/observe.rs` (+ `observe/tests.rs`): thread, window, install and removal, DLL cache, stamps,
  own-forward stack.
- `host/forward.rs`: stamp direct calls, push and pop the own-forward stack, a shared apply path for observed calls (the file is
  near the limit: move the observed path into `observe.rs` rather than grow it past 500 lines).
- `host/explorer.rs`: `SendNotifyMessageW`, UIPI refusals; re-install on restart. `host/steps.rs`, `host/win32.rs`: the two new
  steps. `host/mod.rs`: `WM_APP_OBSERVED`, the observer handle in `State`, counters.
- Shipping: `dbb_trayhook.dll` next to `dbb-shell.exe` (same folder as `dbb-admin-helper.exe`).
- Docs: the dev updates the 6.5 rows "The broadcast" and "Icons that went to explorer" when the code lands.

**Build plan.** Each step is one brief; each ends with `cargo test -p` and `cargo clippy -p` on its crates and
`tools\style\check.ps1` on the files touched.

1. Broadcast with `SendNotifyMessageW` and the UIPI refusal count and log (`explorer.rs`, `forward.rs::tell_once`). Check: the
   `Refusals` tests.
2. `dbb-trayhook` crate with the pure filter and its tests. Check: tests, clippy with the deny list, the DLL exports the hook
   (`LoadLibraryExW` + `GetProcAddress` in a dbb-shell unit test: loading it into our own process is harmless).
3. Observer: cache copy, thread, window, own-forward stack, stamps, channel, host apply path. Check: pure tests and the in-process
   `#[ignore]` test.
4. Life: install before the first broadcast, re-install on explorer restart, removal on stop, off when elevated; counters. Check:
   the steps-order test.
5. Owner's live run (above); then the doc rows.

**Microsoft documentation.**
[Hooks overview](https://learn.microsoft.com/en-us/windows/win32/winmsg/about-hooks),
[`SetWindowsHookExW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexw),
[`CallWndProc`](https://learn.microsoft.com/en-us/windows/win32/winmsg/callwndproc),
[`CWPSTRUCT`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-cwpstruct),
[`CallNextHookEx`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-callnexthookex),
[`UnhookWindowsHookEx`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-unhookwindowshookex),
[`LoadLibraryExW`](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw),
[`GetProcAddress`](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getprocaddress),
[`GetWindowThreadProcessId`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowthreadprocessid),
[`WM_COPYDATA`](https://learn.microsoft.com/en-us/windows/win32/dataxchg/wm-copydata),
[`COPYDATASTRUCT`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-copydatastruct),
[`SendMessageTimeoutW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendmessagetimeoutw),
[`SendNotifyMessageW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendnotifymessagew),
[`PostMessageW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-postmessagew) (UIPI failure and
`ERROR_ACCESS_DENIED`), [`GetMessageW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getmessagew)
(sent messages are delivered during the call),
[`FindWindowExW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-findwindowexw),
[message-only windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#message-only-windows),
[`Shell_NotifyIconW`](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw),
[taskbar creation notification](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar#taskbar-creation-notification),
[`ChangeWindowMessageFilterEx`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-changewindowmessagefilterex),
[Mandatory Integrity Control](https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control),
[`GetTokenInformation`](https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-gettokeninformation)
(`TokenIntegrityLevel`, `TokenElevation`),
[`GetIconInfo`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-geticoninfo).

**Open questions.**

1. Does vgtray (and the NVIDIA container) answer `TaskbarCreated` at all? Step 5 tells: if neither sends anything after our
   broadcast even to explorer, only being there first helps. Then the owner decides whether dbb should start at sign-in
   from a Task Scheduler logon task instead of the `Run` key (3.5), which Windows delays.
2. **[U]** Whether Seelen UI starts before these apps at sign-in on the owner's PC (it would explain its icons without any re-add).
3. Should the observer later replace the rebroadcast and z-order machinery of the start (6.5 "Icons that went to explorer")? It
   would make it redundant for apps that re-add; keep both until step 5 has data.

### 6.6 Accessibility basics

- M1: glass menus with full keyboard navigation (arrows, Enter, Esc, access keys; W11); high-contrast mode
  (`SPI_GETHIGHCONTRAST`, on `WM_SETTINGCHANGE`) switches bars, menus and popovers to opaque system colours; text size
  follows the scale; `UISettings.AnimationsEnabled` gates our animations (W10).
- M3: UI Automation provider on the input windows and the menus (`WM_GETOBJECT`, one fragment per dock item, top bar
  item and menu row), keyboard focus mode (a hotkey activates the dock, arrows move, Enter launches).

---

## 7. Settings

### 7.1 Storage

`%LOCALAPPDATA%\desktop-but-better\settings.json` (the phase 1 data folder, D7). UTF-8 JSON, hand-mapped with
`serde_json::Value` (the glass-preview `settings/json.rs` pattern) in the pure crate `crates/dbb-config` (shared by
`dbb-shell` and `dbb-settings`): unknown keys ignored, missing keys default, a bad value falls back to its default
with a `warn` log. Written atomically (temp + rename) by the UI and by the settings window (M1.5); each re-reads
before it writes one key. Watched with
`FindFirstChangeNotificationW` on the folder; the handle sits in the UI's wait set; a change re-reads the file and
applies the difference. No polling.

### 7.2 Keys

| Key | Default | Range | Exposed in the M1 menu |
|---|---|---|---|
| `glass.mode` | `"dwm"` | `"dwm"` (option B) \| `"refraction"` | yes (from M2) |
| `glass.appearance` | 0.5 | 0..1 | presets 0, 0.25, 0.5, 0.75, 1 |
| `glass.scheme` | `"auto"` | auto \| light \| dark | yes |
| `glass.opacity` | 1.0 | 0..1 | no |
| `top_bar.scale` | 0.75 | 0.5..1.5 | Settings window, Appearance > Size ("Top bar size") |
| `dock.scale` | 0.6 | 0.4..1.5 | Settings window, Appearance > Size ("Dock size") |
| `top_bar.enabled`, `top_bar.height_px` | true, 37 | 24..64 | no |
| `dock.enabled`, `dock.height_px`, `dock.icon_px` | true, 79, 56 | 40..128, 24..112 | no |
| `dock.space` | `"reserve"` | reserve \| overlay \| autohide (M3) | no |
| `dock.reveal_zone_px` | 8 | 1..40 px (logical, the monitor's DPI) | Settings window, Dock > Dock (only with `dock.space = autohide`); in presets |
| `dock.monitor` | `"primary"` (M1), `"follow"` (from M1.5) | primary \| follow \| all (a dock on every monitor) | no |
| `dock.hover_effect` | `"magnify"` | magnify \| lift \| grow \| none | Magnification on/off (magnify ↔ none) |
| `dock.magnification` | 1.6 [U: tune] | 1.1..2.0 (max scale) | no |
| `dock.label`, `dock.show_running` | true, true | bool | no |
| `dock.start_button` | false | bool (a Start button first in the dock, 6.1) | Settings window, Dock > Icons ("Start button"); empty-dock menu "Start button" |
| `dock.pinned` | `[]` | `[{ "aumid"?, "path"?, "args"?, "name"? }]` | Pin/Unpin in the item menu |
| `dock.pins_imported` | false | bool (set by the first taskbar pin sync; the sync runs every start, `docs/taskbar-pins.md`) | no |
| `dock.windows_pins` | `[]` | `[string]` keys of the Windows pins the last sync put in `dock.pinned` (record, not a preference) | no |
| `dock.unpinned` | `[]` | `[string]` keys of Windows pins the user removed from the dock (the sync does not re-add them) | no |
| `dock.jump_lists`, `dock.jump_list_items` | true, 8 | bool (jump list sections in the icon menu); 0..20 rows per section (`dock-extras.md` §3; the app passes both to `dock::menus::set_jump_options` at start and when they change) | Settings window, Dock > Menus; in presets |
| `dock.stacks`, `dock.stack_items` | `[{"known":"downloads"}]`, 20 | `[{ "known"?, "path"?, "sort"?, "name"? }]` folder stacks right of the apps (a reset keeps them, like the pins); 4..60 items shown (`dock-extras.md` §4) | Settings window, Dock > Stacks; empty-dock menu "Add folder to dock…", stack menu "Remove from dock"; `dock.stacks` not in presets |
| `dock.recycle_bin` | true | bool (the Recycle Bin item after the stacks, `dock-extras.md` §5) | Settings window, Dock > Icons; empty-dock menu "Recycle Bin"; in presets |
| `hot_corners.top_left`, `.top_right`, `.bottom_left`, `.bottom_right`; `hot_corners.delay_ms` | `"none"`; 300 | none \| launcher \| task_view \| show_desktop \| lock \| screensaver \| action_center; 0..1500 (`dock-extras.md` §6; the app applies them at start, on a change and on a monitor change) | Settings window, General > Hot corners; not in presets |
| `top_bar.window_title`, `top_bar.notification_icon`, `top_bar.volume`, `top_bar.network`, `top_bar.battery` | true, true, true, true, true | bool | no |
| `top_bar.tray`, `top_bar.tray_expanded` | false, false | bool; the second bool or object (the tray host, 6.5; whether each monitor's bar shows its icons, toggled by that bar's chevron). The object maps a monitor's device name (`"\\\\.\\DISPLAY1"`, as every per-monitor value) to a bool; `"*"` is the value of the monitors without an entry (only written when true); a monitor with no entry is false. The old single bool is read as the value of every monitor (migration), and written back while no monitor has an entry of its own. A write with an object counts as one key (`top_bar.tray_expanded`) for the change report | Settings window, Top bar > Items ("Tray icons"); the second only from the chevron |
| `top_bar.media`, `top_bar.media_artist`, `top_bar.media_cover`, `top_bar.media_volume` | true, true, true, true | bool (the media item and popover, its artist, its cover, the inline slider for the playing app's own volume; planned, `media-player.md` §7) | Settings window, Top bar > Items ("Media", "Media: artist", "Media: cover", "Media: volume") |
| `top_bar.volume_apps`, `top_bar.volume_switch` | true, true | bool (the Apps section of the sound popover and its worker; switching the output device through `IPolicyConfig`, off is the kill switch: read-only rows, no probe; `audio-items.md` §8. The second is local: never in presets) | Settings window, Top bar > Sound ("Apps in the sound popover", "Switch the output from the popover"; usable only while `top_bar.volume` is on) |
| `top_bar.volume_hidden`, `top_bar.microphone_hidden` | `[]`, `[]` | `[string]` render / capture endpoint ids hidden from the popover lists (local: ids are per PC; written only when they change) | the popovers' eye buttons |
| `top_bar.microphone`, `top_bar.microphone_show` | true, `"active"` | bool (the microphone item, its worker and popover, left of the speaker); `active` \| `always` (the icon shows while an app uses the microphone or it is muted, or always) | Settings window, Top bar > Items ("Microphone"); Top bar > Microphone ("Show the microphone icon"; usable only while `top_bar.microphone` is on) |
| `top_bar.microphone_hotkey` | `""` | text `[Ctrl+][Alt+][Shift+][Win+]<key>`, case-insensitive, key `A`-`Z`, `0`-`9`, `F1`-`F24`, `Pause`, `ScrollLock`, `Insert`, `Home`, `End`, `PageUp`, `PageDown` (`dbb_config::hotkey::parse`, registered with `RegisterHotKey`); empty is none; a bad text reads as empty with a warning. Local: never in presets | Settings window, Top bar > Microphone ("Mute shortcut"; usable only while `top_bar.microphone` is on) |
| `top_bar.microphone_ignore` | `["nvcontainer.exe"]` | `[string]` image file names, lower case, whose capture does not count as "in use" (same list as `dbb_win::audio::mic::DEFAULT_IGNORE`; an empty list is a choice and stays empty; local) | the microphone popover's Ignore button |
| `top_bar.stats_temp_unit` | `"celsius"` | celsius \| fahrenheit (the unit of the stats item's temperatures, bar and popover; `status-items-extra.md` 3.2, 6.4; no locale detection, no "Auto") | Settings window, Top bar > Items ("Temperature unit"; usable only while System stats is on) |
| `top_bar.background` | false | bool | Settings window, Top bar > Background ("Glass background") |
| `top_bar.background_opacity` | 70 | 0..100 (percent, whole) | Settings window, Top bar > Background ("Opacity"; usable only while the background is on) |
| `clock.format`, `clock.seconds` | `"system"`, false | system \| a `GetTimeFormatEx` picture; bool | no |
| `clock.date_format` | `"ddd d MMM"` | none \| a `GetDateFormatEx` picture, 1..32 characters (planned, `settings-presets.md` 1.2) | Settings window, Top bar > Clock ("Date") |
| `glass.blur`, `glass.refraction` | 1.0, 1.0 | 0..2 (`blur_scale`), 0..2 (times `lens_disp_rel`, refraction only) (planned) | Settings window, Appearance > Glass ("Blur", "Lens") |
| `dock.corner_radius` | 0.375 | 0.25..0.5, fraction of the glass height (planned) | Settings window, Dock > Dock ("Corner roundness") |
| `dock.gap_px`, `dock.padding_px`, `dock.bottom_gap_px` | 8, 18, 6 | 0..32, 0..48, 0..48 | Settings window, Dock > Dock |
| `dock.indicator_style`, `dock.indicator_color` | `"bar"`, `"ink"` | bar \| dot \| none; ink \| accent (planned) | Settings window, Dock > Indicators |
| `dock.magnify_spread` | 2.5 | 1.5..4.0 icon pitches (planned) | Settings window, Dock > Icons ("Magnification spread") |
| `dock.bounce` | true | bool (planned) | Settings window, Dock > Icons ("Bounce on launch") |
| `dock.multi_window_click` | `"list"` | list (a left click on an app with two or more windows opens its glass window list, like Windows' combined taskbar buttons) \| recent (activates its most recent window; minimises all of them when the app is in front: the 2026-12-04 rule) (planned, `window-switching.md` §2.3; in presets) | Settings window, Dock > Clicks ("Clicking an app with several windows") |
| `dock.hover_previews` | true (code and release defaults) | bool: the pointer resting on a running app's icon shows its windows as live thumbnail cards above the icon (`window-switching.md` §2.4b; in presets) | Settings window, Dock > Icons ("Window previews on hover") |
| `switcher.enabled`, `switcher.in_fullscreen` | false, false | bool, bool (planned, `window-switching.md` §3: the first replaces Windows' Alt+Tab with ours through a low-level keyboard hook; the second keeps the hook while a fullscreen app is in front, not recommended with anti-cheat games; both local, never in presets) | Settings window, General > Alt+Tab ("Use the dbb window switcher for Alt+Tab", "Also over full-screen games") |
| `launcher.enabled`, `launcher.win_key`, `launcher.file_search`, `launcher.recent_files`, `launcher.history`, `launcher.pinned` | false (code), true (release); true, true, true, true; absent | the search-first Start launcher (`start-launcher.md` §9): on/off, the Win key, Win+Space and Ctrl+Esc open it (also over a full-screen game), files from the Windows index, recent files, launch history; `pinned` is the launcher's own pin list, absent until copied once from the dock's pins (§6). All local, never in presets | Settings window, Launcher |
| `apps.admin_windows` | false (code and release defaults) | bool: bring windows of administrator programs (Task Manager) to the front, minimise and restore them through the opt-in elevated helper `dbb-admin-helper` (`window-switching.md` §2.8). The settings window's toggle installs the helper (one UAC prompt: a copy in `%ProgramFiles%\desktop-but-better\`, the task `desktop-but-better admin helper`, a registration of this `dbb-shell.exe`) and writes the key only when that worked; off removes it (one prompt). Local, never in presets | Settings window, General > Admin windows ("Control admin windows (such as Task Manager)"); a line at start says "out of date" or "not installed" |
| `motion.animations`, `motion.speed` | true, 1.0 | bool (Windows' "Animation effects" off wins); 0.5..2.0 (planned) | Settings window, Appearance > Motion |
| `motion.fps_ratio` | `{}` (half the refresh rate: `"*"` is written only when it is not the code default) | object: a monitor's device name (`"\\\\.\\DISPLAY1"`, as every per-monitor value) to the share of that monitor's refresh rate its dock and top bar animations may draw, 0.25..1.0; `"*"` is the value of the monitors without an entry and is written only when it differs from the code default (a star that repeated today's default would freeze it in the file); a single number is read as the value of every monitor; an entry that repeats the `"*"` is dropped on read and on write; a number outside the range is clamped with a warning. The object is one key (`motion.fps_ratio`) for the change report. The animations draw at most `max(ratio × refresh rate, 60)` frames a second (`dbb_config::target_fps`, `effective_ratio`): 60 Hz and below, and 1.0, are one frame per refresh of that monitor (not unlimited: on a clock faster than the monitor, mixed refresh rates, the monitor's own rate is the limit). A file without the key gets half. Local to the PC: not in presets and not in the release defaults (`settings-presets.md` §2.2). Read live (`motion.*` hook): `DockUi::set_fps_ratio` and, for the top bars, the settings at each layout and settings change; the refresh rate of each monitor comes from `MonitorDesc::refresh_hz`, enumerated again on every display change. The rule that drops frames is `anim::FrameLimit` (`visual-design.md` §1) | Settings window, Appearance > Motion > "Animation frame rate" (one slider per connected monitor, 25 %..100 % in 5 % steps) |
| `accent.color`, `accent.highlights` | `"default"`, false | default (#3D7BFF) \| system \| `#rrggbb`; bool (planned) | Settings window, Appearance > Accent |
| `monitors` | `"all"` | all \| primary | no |
| `start_at_signin` | false (stored by the guard in `Run`, mirrored here) | bool | yes |

Every key above marked "planned" is already in `dbb-config` (struct field, default, clamped or checked read, JSON write, `changed_keys`) and has its row in the settings window (`dbb-settings/src/rows/table.rs`). Only the apply sites in `dbb-shell` are planned. A number outside its range is clamped with a warning; an unknown choice name or a bad `accent.color` / `clock.date_format` takes the default with a warning. `clock.date_format` is trimmed, an empty text is the default.

Setting presets (planned, `settings-presets.md`): a preset holds the look and behaviour keys only; which keys is
decided there (2.2) by an explicit list in `dbb-config`, and every new key must be put in that list or in the excluded
one.

`top_bar.scale` and `dock.scale` multiply every size of the top bar and of the dock at layout time (the layout DPI is the
monitor's DPI times the bar's scale, `bar::ui_dpi`). The `*_px` keys keep their meaning as sizes at scale 1.0. A change
relayouts live. Until 2026-12-05 one `ui.scale` did both: a file that has `ui.scale` and no `top_bar.scale` reads it as
`top_bar.scale` (the dock takes its own default); the old key stays in the file, unused.

The shell and the settings window write only the keys that changed (`dbb_config::update` compares the settings before
and after the edit): a default is never written just because a program ran. The one exception is the first start, which
writes the release defaults (7.3). Unknown keys and keys already in the file stay as they are.

The glass settings window (`visual-design.md` §5) comes in M1.5 (W15a, W15b); until then "Settings…" opens
`settings.json` in the default editor. The full key table lives in `dbb-config` from W4a on, so later packages add no
keys.

### 7.3 Release defaults (2026-12-06)

Two sets of defaults exist, on purpose:

- **Code defaults** (`Settings::default()`): what a key takes when a user's `settings.json` does not mention it. They do
  not change, so an upgrade never moves a setting that an older file leaves out.
- **Release defaults** (`crates/dbb-config/defaults/settings.json`, bundled with `include_str!`; `dbb_config::release_defaults()`
  is that file read over the code defaults): the look a fresh install starts with, taken from the owner's own settings.
  The file holds preferences only: no `dock.pinned`, `dock.windows_pins`, `dock.pins_imported`, `dock.unpinned`,
  `version`, legacy `ui.*` or `start_at_signin`, and no user name or path; `top_bar.tray_expanded` only as the all-monitors
  default `{"*": true}`, never a monitor's device name. First-run autostart stays the user's choice. Owner decision,
  2026-12-06: the Alt+Tab switcher and `switcher.in_fullscreen` are **on** in the release defaults, so a fresh install
  sends the unassigned key 0xE8 on Alt+Tab and dock clicks over a fullscreen game (`window-switching.md` §3.3).
  `apps.admin_windows` is **off** in both sets (it installs an elevated program: only the user's own switch and one UAC
  prompt turn it on).

The release defaults are used in three places:

1. **First start.** `dbb_config::seed_first_run(path)` writes the bundled file (with `"version": 1` first) when
   `settings.json` does not exist. The shell calls it in `app::run`, before `actions::sync_pins` (the pin sync would
   otherwise be the first writer and leave a file with only the pins). `dbb_config::load_or_seed` (the shell's
   `settings_watch::load_initial` and the settings window's start) does the same and returns the release defaults when the
   file was missing, even if the write failed. A file that exists is read as before.
2. **Reset settings** in the settings window goes back to the release defaults and keeps what it kept before (the pins, their
   sync records and `start_at_signin`).
3. **The built-in "Default" preset** (`preset::builtin`) holds the preset keys of the release defaults. "Clear glass" and
   "Minimal" still list their changes against the code defaults.

---

## 8. Code layout

| Crate | New or changed | Contents |
|---|---|---|
| `crates/dbb-taskbar` (phase 1) | + `supervise.rs` (pure respawn policy), guard-side handling of `DBB_*` messages, `ABM_REMOVE` of stale bars | |
| `crates/dbb` (phase 1 binary) | + spawn and supervise `dbb-shell.exe` (`--no-shell` to skip), `--autostart on\|off` | still no `dbb-glass`, no wgpu |
| `crates/dbb-glass` | + overlay-only glass variant (flag on `GlassItem` or `GlassParams`, decided by its package) | |
| `crates/dbb-win` | + `comp/` (dispatcher queue, compositor, desktop window target, effect descriptions, host-backdrop glass sprite, tint fallback, settings events), `surface` constructor from a DComp visual, `text` styles (weight, ellipsis, shadow), `glyph/` (our own vector glyph set, CPU coverage), `frame_clock` (compositor-clock frames while animating); `backdrop/` exists (WP-L) | |
| `crates/dbb-config` (new, pure) | settings schema, defaults, parse, atomic write | used by `dbb-shell` and `dbb-settings`; no `windows` beyond the path lookup |
| `crates/dbb-shell` (new binary `dbb-shell.exe`) | `main.rs` (args, guard link, mutex), `app.rs` (message loop, wait set), `monitors.rs` (pure diff), `appbar.rs` (pure rect maths + calls), `glass_window/` (window pair + comp glass + scene, shared by bars, menus, popovers), `bar/`, `top_bar/`, `dock/` (layout and magnification pure, input, placement, follow), `apps/` (model pure, shell hook, WinEvents, identity, icons worker, launch, actions, pin import), `anim/` (pure curves, animator), `menu/`, `popup/`, `popover/`, `cursor_monitor.rs`, `clock.rs`, `settings_watch.rs`, `fullscreen.rs` | |
| `crates/dbb-settings` (new binary `dbb-settings.exe`, M1.5) | winit + egui + egui-wgpu window on a comp glass base; pages of `visual-design.md` §5 | separate process: a crash or its egui/winit weight never touches the bars |

Root `Cargo.toml`: add member `crates/dbb-shell`; `windows` features to add (adjust to what the compiler asks):
`UI_Composition`, `UI_Composition_Desktop`, `Graphics_Effects`, `System`, `System_Power`, `UI_ViewManagement`,
`Win32_System_WinRT_Composition`, `Win32_System_WinRT_Graphics_Direct2D`, `Win32_Graphics_DirectComposition`,
`Win32_UI_Accessibility`, `Win32_UI_Shell_PropertiesSystem`, `Win32_System_Com`, `Win32_Storage_EnhancedStorage`.
Only one package per wave edits the root `Cargo.toml` (the first that needs it in that wave); the others ask the
coordinator.

Threads of `dbb-shell`: the UI thread (all windows, composition, shell hook, WinEvent hooks incl. the cursor source,
timers, settings watch); the icon worker (on demand); the frame clock (parked unless an animation runs); in
refraction mode the tracker thread, WGC pool thread and animation clock of `dbb_win::backdrop` (each asleep while
idle).

---

## 9. Milestones and work packages

Verification follows the ladder in `AGENTS.md`. "Desktop (owner)" means a run that opens windows or touches the
taskbar: only when the brief asks, once. While the owner uses the PC, such a run may only use the secondary monitor,
never activate a window, never send input, and capture only that monitor (`AGENTS.md`). Under that rule S1a, S1b
(secondary monitor parts) and the W4b screenshot can run; anything that hides the taskbar, presses Start, launches
or activates apps, opens a menu (menus take the foreground), moves the mouse (S1c, W13) or needs the primary monitor
waits for the owner. Builds and GPU tests then run at idle priority with 2 jobs.

### Status, sizes and what moved

Status 2026-12-04: M0 is built (phase 1 steps 1 to 7, commits 697635a to 5190683); its owner QA is pending
(`docs/qa/m0-checklist.md`). WP-L is done: `dbb_win::backdrop` holds the capture, mirror, tracker, animator and
fullscreen watcher. M1 wave 0 is in progress (S1a, S1b and W2 in the working tree, uncommitted); their **Added**
items below arrive as follow-up briefs if a spike has already finished. M1 to M3 build the owner's visual decisions
(`visual-design.md`) on top of the decisions of 12.

Sizes: **S** = part of a session, **M** = one session, **L** = one full session; every L names a split point in case
it runs over. Every package ends with `cargo test -p` and `cargo clippy -p` for the crates it touched (ladder rung
"logic in one crate"). "(owner)" marks a desktop run the owner starts; "(milestone)" marks one that waits for the
milestone package.

| Item | Was | Now |
|---|---|---|
| Glass menus for every menu (dbb, app, dock icon, empty dock) | M1 native, glass in M3 | **M1** (W11, W14) |
| Dock magnification, bounce, press, lift/grow alternatives | after M3 | **M1** (W10, W7a) |
| Top bar islands, window title, notification icon | M1 had Start, name, clock; notification centre in M3 | **M1** (W7b) |
| App menu and dock icon menu actions (New window, Hide others, Quit app, Show in Explorer) | new | **M1** (W6b, W14) |
| Taskbar pin import | new | **M1** (W6b) |
| `UISettings.AnimationsEnabled` gate | M3 | **M1** (W10) |
| Dock count | one per monitor | **one dock**, on the primary monitor in M1 (W4a) |
| Dock follows the cursor | new | **M1.5** (S1c in wave 0, W13); pulled into M1 wave 4 if S1b and S1c pass cleanly |
| Calendar popover, About popover | new | **M1.5** (W12) |
| Glass settings window | after M3 | **M1.5** (W15a, W15b) |
| "Show the Windows taskbar" (T4) | M3 | **M1.5** (T4) |
| Status items + per-item popovers, tray chevron (S3), overlay/autohide, minimise target, drag-reorder, UI Automation, keyboard mode | M3 | stays **M3** |

Simpler first versions (each replaced later without rework):

- Clock click: M1 opens the Windows notification centre (it shows a calendar); M1.5 our calendar popover.
- Settings: in M1 the menus carry the common toggles and "Settings…" opens `settings.json` in the default editor;
  M1.5 the glass window.
- About: in M1 a submenu of the dbb menu with version and licence rows; M1.5 a glass popover.
- Dock follow: in M1 the dock stays on the primary monitor; M1.5 follows.
- Notification icon: a plain icon, no badge.
- Menus: keyboard navigation in M1; UI Automation in M3.
- Magnification ships in full in M1. Only if S1a shows that the glass body (composition tree) and the overlay (swap
  chain) cannot change size in the same frame does M1 default to `grow` while the fix is found (open question 1).

### Contracts fixed before wave 1

Parallel packages build against these. A package that needs a change asks the coordinator.

- **`GlassWindow`** (W4b, `glass_window/`): a visible click-through window + an input window (`HitTest`) + one comp
  glass sprite per glass shape + one `Scene` (overlay glass items + content quads). `new(kind, rect)`,
  `set_glass(i, rect, radius)` (sprite and overlay in the same UI-thread turn, in S1a's order), `set_quad`,
  `set_text`, `set_input(shape or rects)`, `draw()` (no-op if nothing changed), `move_to(rect)`. Bars, menus and
  popovers all use it.
- **Animation** (W10, `anim/`): `Animator::start(id, Anim)` / `cancel(id)`; `Anim` = tween (curve, duration), spring
  (target, stiffness) or bounce; `on_frame(now) -> bool` (still running). The animator switches
  `dbb_win::frame_clock` on with the first animation and off with the last.
- **Menus** (W11, `menu/`, `popup/`): `MenuModel { rows: Vec<Row> }`, `Row::{Item { id, label, access_key, glyph,
  shortcut, check, enabled, submenu }, Separator, Header}`; `menu::open(model, Anchor, owner_hwnd)`; the picked id
  comes back as `WM_APP_MENU`. `popup::Host` (activation, dismissal, placement) is reused by W12 and the M3 popovers.
- **Stubs**: W4a creates `dock/placement.rs` with `move_to(monitor, Transition::{Instant, Slide})` (Slide acts as
  Instant until W13). W7a creates `dock/menus.rs` and `dock/follow.rs`, W7b creates `top_bar/menus.rs`, each with the
  signatures that W14 and W13 then fill in.
- Spike members in the root `Cargo.toml`: `spikes/shell-host` and `spikes/appbar-probe` are in (working tree); the
  coordinator adds `spikes/cursor-probe` before S1c starts, so S1c does not edit it.

### M0: phase 1 (prerequisite)

Built. Owner QA per `docs/qa/m0-checklist.md` (desktop, owner); its result gates W1 only. Step 8 (performance) and the
phase 1 QA rerun with `--no-shell` belong to the M1 milestone. Owns `crates/dbb-taskbar`, `crates/dbb`.

### M1: daily driver (option B)

| WP | Wave | Size | Owns | Content | Done when |
|---|---|---|---|---|---|
| **S1a** Composition host spike | 0 | M | `spikes/shell-host/**` | One `WS_EX_NOREDIRECTIONBITMAP` tool window: WinComp target (non-topmost) with a host-backdrop sprite through one effect (blur + tint, rounded clip), plus a DComp topmost target whose visual hosts a wgpu surface (`CompositionVisual`) drawing one `Scene` quad. Measure on screen: blur floor (fit σ against a clean grab, as LB1), refresh while a window drags behind, `dwm.exe` GPU idle and during a drag; transparency effects off; a layered + transparent window still shows both trees. **Added:** animate the glass width 100 → 160 % and back over 300 ms on compositor frames, changing sprite size + clip and the overlay quad in one UI-thread turn (commit then present, and present then commit); count frames where body and overlay edges differ by more than 1 px. Move the window per frame with `SetWindowPos` while a window region clips it to its monitor: does the region clip both trees [U] (W13 slide). | `cargo check -p shell-host`; one desktop run (owner; secondary monitor allowed) with a report: R1 or R2, σ floor, GPU numbers, mismatched frames per order, region clip yes/no |
| **S1b** App-bar spike | 0 | M | `spikes/appbar-probe/**` | Top and bottom app bars on each monitor at 100 % and 150 %: `ABM_QUERYPOS/SETPOS` rects, work area after, `ABN_POSCHANGED` on explorer restart, `ABN_FULLSCREENAPP`; kill the process: does the reservation stay, and does `ABM_REMOVE` of the dead HWND from a second process clear it; `ABM_SETAUTOHIDEBAREX` on the bottom edge with explorer's taskbar in autohide. **Added:** move one bottom app bar from monitor A to B with one `ABM_QUERYPOS/SETPOS` (no `ABM_REMOVE`): is A's strip freed; time until a maximised window on each monitor has resized. | Report with each [U] of 4.2 answered; desktop run (owner) |
| **S1c** Cursor-monitor probe | 0 | S | `spikes/cursor-probe/**` | The 4.3 source: out-of-context WinEvent hook, `EVENT_OBJECT_LOCATIONCHANGE` + `OBJID_CURSOR`, on a message-loop thread; for comparison raw input with `RIDEV_INPUTSINK`. Log events per second while a 1000 Hz mouse moves, the thread's CPU time per 10 s of movement, delay from crossing a monitor edge to the event, behaviour with `SetCursorPos`, pen or touch if present, a game with a captured mouse, lock and UAC. | `cargo check -p cursor-probe`; desktop run (owner: needs the mouse) with a report: WinEvent source confirmed, or raw input chosen, with the numbers |
| **W2** Overlay glass | 0 | M | `crates/dbb-glass/**`, `tools/glass-lab/**` (overlay mode only) | Overlay-only variant per the look doc; `Scene` skips backdrop reads and blur chains for it; glass-lab renders it and checks the look doc's overlay acceptance (0 levels on sides and outside, ≤ 2 on hairlines over flat `b0`). **Added:** `set_glass` with a new size on an overlay-only item rewrites uniforms and vertex rects only (no texture, buffer or bind group), for per-frame magnification. | `cargo test -p dbb-glass` (incl. 100 size changes allocate nothing, from `PrepareStats`), `cargo clippy -p dbb-glass`; one glass-lab run of the overlay mode; PNG hashes of the existing outputs unchanged |
| **W9** Text and glyphs | 0 | M | `crates/dbb-win/src/{text.rs, glyph/**, lib.rs}` | `text::rasterize` takes a `TextStyle { px, weight: Regular or Semibold, max_width (ellipsis through GetTextExtentExPointW), shadow }`; the shadow is a second, blurred coverage image (dock labels); `text::measure` for layout. Glyph set: our own vector primitives (rounded rects, circles, arcs, strokes) rasterised to coverage at any size, no font or image assets; first set: check, chevron, window, minimise, close, quit, plus, pin, unpin, folder, gear, sun, moon, restart, info, bell, arrows. | `cargo test -p dbb-win` (ellipsis fits the width, glyph coverage stays in bounds, the shadow pads the image), clippy; a test writes one glyph-sheet PNG to `target/` that the owner looks at once |
| **W1** Guard supervises UI | 1 (after M0 QA) | M | `crates/dbb/**`, `crates/dbb-taskbar/**` | 3.2 to 3.5: spawn, wait, respawn policy, `DBB_*` messages, stale `ABM_REMOVE`, hang check on intent events, hotkey, `--no-shell`, `--autostart`. **Added:** UI exit code 3 = restart request ("Restart dbb"): respawn at once, not counted as a crash. | `cargo test -p dbb-taskbar -p dbb`, clippy; desktop (milestone): kill UI -> respawn with taskbar hidden; 4 kills -> taskbar restored; Restart dbb |
| **W3** `dbb_win::comp` | 1 (after S1a) | M | `crates/dbb-win/src/{comp/**, surface.rs, lib.rs}`, root `Cargo.toml` (features) | What S1a proved, as a library: compositor + dispatcher queue, glass sprite builder from `GlassParams` (effect parameters as a pure mapping, unit-tested), tint fallback, `AdvancedEffectsEnabledChanged`, `ColorValuesChanged` and `AnimationsEnabled` events; surface from a DComp visual (or R2 if S1a failed). **Added:** `GlassSprite::set_rect(rect, radius)` changes size, offset and clip without rebuilding the brush; several sprites per target (top bar islands). **From S1a/S1a-2 (`spikes/shell-host/README.md`):** thread setup `RoInitialize` + dispatcher queue controller before `Compositor`; `DWMWA_USE_HOSTBACKDROPBRUSH`; WinComp target non-topmost + DComp target topmost; the visual-surface constructor calls `Commit` after every configure (wgpu doesn't); veil = one blur + one `ColorMatrix` (an arithmetic composite fed by one blur is "non-tree shaped" and fails); extra blur σ_e = √(σ² − 29.5²); the opaque tint fallback is driven by `AdvancedEffectsEnabledChanged` (DWM keeps blurring with transparency off) and must be fully opaque; `set_rect` plus a **clip-only mode** (sprite at the maximum size, only an inset clip animates: keeps the blurred backdrop still; preferred for the dock); `commit()` exposed so the frame tick updates sprite and overlay together; never drive sprite geometry with WinComp keyframe or expression animations (S1a-2: moved on 26 % of frames). | `cargo test -p dbb-win`, clippy |
| **W4a** Shell skeleton | 1 (after S1b) | L | `crates/dbb-shell/**` (new: `main.rs`, `app.rs`, `monitors.rs`, `appbar.rs`, `bar/window.rs`, `dock/{mod,placement}.rs`, `top_bar/mod.rs`, `settings_watch.rs`, `fullscreen.rs`), `crates/dbb-config/**` (new), root `Cargo.toml` (members) | Message loop with the wait set; a top bar per monitor and **one dock** (window pairs with `HitTest`); app-bar placement; `placement::move_to(monitor)` moves the dock's reservation as S1b found (instant; `dock.monitor = "primary"`); DPI and hot-plug (dock's monitor gone -> primary); fullscreen rule per monitor (the dock hides while its monitor runs a fullscreen app; rule from `dbb_win::backdrop::fullscreen`); `dbb-config` with the full key table of 7.2, defaults, parse, atomic write; settings watch; `--guard`, `--standalone`; guard link messages. Bars draw a solid debug sprite. Split point: W4a-1 `dbb-config` + settings watch; W4a-2 the rest. | `cargo test -p dbb-shell -p dbb-config` (monitor diff, app-bar rects incl. the dock move, settings round trip, fullscreen rule), clippy |
| **W4b** Glass window host + bar rendering | 2 | M | `crates/dbb-shell/src/{glass_window/**, bar/render.rs, bar/mod.rs}` | The `GlassWindow` contract: comp sprites + `Scene` with overlay glass items; per-frame `set_glass` in S1a's order; redraw only on change; scheme from the Windows theme in B; transparency-off tint; high contrast opaque; device-lost rebuild. Bars use it (top bar: up to three islands in one window). | `cargo test -p dbb-shell`, clippy; desktop (milestone): bars visible in a screenshot, 0 presents while idle |
| **W5** App model and tracking | 2 | M | `crates/dbb-shell/src/apps/{model,hook,identity}.rs` | 6.2: shell hook window, WinEvents, filter, identity, grouping, foreground and flash state. **Added:** window titles (`EVENT_OBJECT_NAMECHANGE`); front app per monitor (the most recently active window whose monitor is this one; updated on activation, `HSHELL_MONITORCHANGED`, move end); `starting` state (set by a launch, cleared by the first window of that identity or after 10 s). | Model unit tests with event scripts (incl. front app per monitor and starting), clippy |
| **W6a** Icons and launch | 2 | M | `crates/dbb-shell/src/apps/{icons,launch}.rs` | 6.3 worker + cache; launch, activate, the click rules of 6.1 (foreground app: minimise all its windows). | Unit tests for cache keys and click-rule selection (pure), clippy |
| **W6b** App actions and pin import | 2 | M | `crates/dbb-shell/src/apps/{actions,pins}.rs` | Pin/Unpin (writes `dock.pinned`); New window (the jump list task for a new window, see 6.1; else launch the app's target again: pinned target, `shell:AppsFolder\<AUMID>`, else the image path without arguments [U: single-instance apps only activate]); Minimise; Hide others (minimise every window of every other app); Close window (`WM_CLOSE` to the front window); Close all windows and Quit app (`WM_CLOSE` to each window, never a kill); Show in Explorer (`SHOpenFolderAndSelectItems`); window list for the dock menu. Pin import once, while `dock.pins_imported` is false: the `.lnk` files in `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar`, AUMID from the link's property store, else its target; order as listed [U: explorer keeps its order elsewhere]; then `dock.pins_imported = true`. | Unit tests (action selection, import mapping from a list of parsed links), clippy; a read-only listing of the owner's TaskBar folder in the report |
| **W10** Animation core | 2 | M | `crates/dbb-win/src/{frame_clock.rs, lib.rs}`, `crates/dbb-shell/src/anim/**` | `frame_clock`: the backdrop clock's recipe as a general clock (compositor-clock wait, post delay **0 to 0.25 frame, not 0.5** (S1a-2: 0.5 gave 0.35–0.9 % frames where glass and overlay disagree by up to 2 px; 0 gave 0 of 10,974), frame period from measured clock ticks, not `refresh_hz`; per-frame work must finish within ~70 % of a frame, so layout and text are prepared before the tick, timeout tick, parked when off) that posts one message per frame to an HWND; the backdrop keeps its own clock until M2 touches it (no gate rerun now). `anim`: pure curves (ease-out, spring for magnification, bounce 2 × 0.8 s, press 92 %, slide 200 ms ease-out [U: tune]); the `Animator` contract; `AnimationsEnabled` off -> jump to the end. | Unit tests with a fake clock (curves; the clock runs exactly while the set is non-empty), clippy |
| **W7a** Dock content | 3 | L | `crates/dbb-shell/src/dock/{layout,magnify,items,input,render}.rs`, stubs `dock/{menus,follow}.rs` | Layout (pure): pinned, 1 × 48 px divider, running; metrics of 12a. Magnification (pure): cursor x -> per-icon scale with distance falloff up to `dock.magnification`; the glass width follows, the height stays, icons grow upward; lift, grow, none. Label: plain text + shadow above the hovered icon. Press, bounce while `starting`, bar indicators. Window sized for the widest magnified state; input region = glass at rest, glass + headroom while hovered. Clicks through W6a; right clicks call the menu stubs. Frames only through W10. Split point: W7a-1 layout, drawing, indicators, clicks; W7a-2 magnification, label, press, bounce. | Unit tests (layout widths, symmetric falloff, no overlap, clamped to the monitor), clippy; desktop (milestone) |
| **W7b** Top bar content | 3 | M | `crates/dbb-shell/src/{top_bar/**, clock.rs}`, stub `top_bar/menus.rs` | Islands (pure layout): left = monogram + app name + title of this monitor's front app, with an ellipsis so it never reaches the centre; centre = clock (no seconds) + notification icon; the right island is not drawn while empty. Hover brightens an item. Monogram: left click Start (6.4), right click the dbb menu stub; app name click: the app menu stub; clock click: notification centre (M1 version); notification icon: `ms-actioncenter:`. Minute timer. | Unit tests (island layout and truncation, clock text for a fixed locale and time), clippy |
| **W11** Glass menus | 3 | L | `crates/dbb-shell/src/{menu/**, popup/**}` | `popup::Host` on `GlassWindow`: an activatable popup that takes the foreground on open (allowed: the user just clicked us) and gives it back to the previous foreground window on close; dismissed by Esc, a click outside (deactivation; clicks on our own non-activating bars arrive through the bar), focus loss, display change; placed inside the monitor work area, flipped at edges. `menu`: the model contract; layout (14 px radius, 9 px row radius, hover plate, row glyphs, right-aligned dimmed shortcut hints, check marks, headers, separators, disabled rows); keyboard state machine (Up/Down wrap, Right/Left into and out of submenus, Enter/Space, Esc one level, Home/End, access keys); hover with a submenu delay [U: about 200 ms]; high-contrast colours. Split point: W11-1 host + flat menus; W11-2 submenus + access keys. | Unit tests (layout, keyboard state machine, placement and flip), clippy; desktop (owner: needs foreground and input) |
| **W14** Menu wiring | 4 | M | `crates/dbb-shell/src/{dock/menus.rs, top_bar/menus.rs}` | The four menus of `visual-design.md` §3 as models with their actions (W6b, settings writes): dock icon menu; empty-dock menu (Magnification, Appearance submenu with presets 0 / 0.25 / 0.5 / 0.75 / 1, Light/dark Auto / Light / Dark, Dock settings… -> `settings.json` in M1); dbb menu (About submenu with version and licence rows, Windows Settings (`ms-settings:`) and Task Manager (`taskmgr.exe`) through `apps::launch` (the `ShellExecuteExW` thread, foreground allowed first, one `warn` on failure), Appearance submenu, Settings…, Restart dbb -> exit code 3, Quit dbb -> `DBB_QUIT_ALL`); app menu (header, New window Ctrl+N, Minimise Win+↓, Hide others, Close window Alt+F4, Quit app). Rows of later milestones (Hide automatically, Show Windows taskbar) are left out, not greyed. | Unit tests (model per app state: pinned or not, one or several windows), clippy |
| **W8** M1 milestone | 5 | M | `docs/shell-design.md` (status), `docs/qa/m1-results.md` | Full suite (workspace test and clippy). Desktop (owner): phase 1 QA (Q1 to Q32, Q3 with `--no-shell`); bars on 2 monitors, each top bar with its own front app and title; hot-plug, DPI change, explorer restart, fullscreen game; Start; launch with bounce, activate, minimise all, close; magnification smooth at the monitor rate and 0 presents 1 s after the cursor leaves; press; every menu by mouse and by keyboard, focus back after close; app menu actions; pin import on a fresh `settings.json`; idle 10 min (Process Explorer: CPU time, context switches, private bytes) once; startup time once. Record numbers; set the memory and startup targets from them. | All rows pass or have a filed issue |

Waves: 0 = M0 QA ∥ S1a ∥ S1b ∥ S1c ∥ W2 ∥ W9; 1 = W1 ∥ W3 ∥ W4a; 2 = W4b ∥ W5 ∥ W6a ∥ W6b ∥ W10; 3 = W7a ∥ W7b ∥
W11; 4 = W14 (∥ W13 if pulled in); 5 = W8. Files are disjoint within a wave. `dbb-win/src/lib.rs` changes in waves
0, 1 and 2 with one owner each (W9, W3, W10). `crates/dbb-config/**` belongs to W4a only; later packages read and
write keys through its API.

### M1.5: visual completion

| WP | Size | Owns | Content | Done when |
|---|---|---|---|---|
| **W13** Dock follows the cursor | M | `crates/dbb-shell/src/{dock/follow.rs, cursor_monitor.rs}` | The 4.3 source (S1c's choice); dwell 350 ms (a one-shot timer armed on a monitor change, cancelled when the cursor returns); no move while a mouse button is down or a window move/size runs (`EVENT_SYSTEM_MOVESIZESTART/END`); slide out 200 ms -> `placement::move_to(new)` (one `ABM_SETPOS`) -> slide in 200 ms, by moving the window while a window region clips it to its monitor (a fade instead if S1a found the region does not clip); no move onto a monitor that runs a fullscreen app; the source is installed only with 2+ monitors and `dock.monitor = "follow"`, and paused while a fullscreen app is in front; the default of `dock.monitor` becomes `"follow"`. | Unit tests (dwell state machine with a fake clock, hold rules), clippy; desktop (owner: mouse) |
| **W12** Calendar and About popovers | M | `crates/dbb-shell/src/popover/{calendar,about}.rs`, the clock click in `top_bar/mod.rs`, the About row in `top_bar/menus.rs` | Calendar: month grid, first weekday from the locale (`LOCALE_IFIRSTDAYOFWEEK`), today highlighted, previous/next month, Esc. About: name, version, licence, a link to `CREDITS.md`. Both on `popup::Host`. Every popover can be pinned open (`popover/pin.rs`, `popup/pin.rs`, 4.1). | Unit tests (grid for fixed months and locales), clippy; desktop (owner) |
| **W15a** Settings window | L | `crates/dbb-settings/**` (new), root `Cargo.toml` (member) | Separate `dbb-settings.exe` (winit + egui + egui-wgpu, as glass-preview); glass base = a `dbb_win::comp` host-backdrop sprite under the egui surface (R1 recipe), fallback the DWM system backdrop; sidebar + content, cards of rows; pages General, Top bar, Dock, Pinned apps (remove, reorder, add from a file picker), Advanced, About; changes apply at once through `dbb-config`; single instance (`--page <name>` activates the running one); opened by "Settings…" and "Dock settings…". Split point: W15a-1 window, glass, General, Top bar, Dock; W15a-2 Pinned apps, Advanced, About. | `cargo test -p dbb-settings` (page rows -> keys), clippy; desktop (owner) |
| **W15b** Appearance page + preview strip | M | `crates/dbb-settings/src/appearance/**` | Glass mode (from M2), clarity, light/dark, opacity, darkened edge; preview strip: a mini dock drawn by `dbb_glass::Scene` (composite over the wallpaper image) shown as an egui texture on the same device. | Unit tests (control -> key), clippy; one look at the strip (owner) |
| **T4** Show the Windows taskbar | S | `crates/dbb-taskbar/**`, `crates/dbb/**` (guard side of 3.6), the row in `top_bar/menus.rs` | `DBB_REVEAL_TASKBAR`: reveal until the foreground leaves the taskbar, then hide again; the dbb menu row. | `cargo test -p dbb-taskbar -p dbb`, clippy; desktop (owner) |
| **W16** M1.5 milestone | S | `docs/qa/m15-results.md` | Follow across 2 monitors (dwell, slide, the strip moves, no move while a window is dragged); popovers; settings window applies each key live; reveal taskbar; idle 10 min again. | All rows pass or have a filed issue |

Order: W13 ∥ W12 ∥ W15a; then T4 ∥ W15b (T4 after W12: both edit `top_bar/menus.rs`); then W16.

### M2: refraction mode

WP-L already lifted capture, mirror, tracker and animator into `dbb_win::backdrop` (the former L1 and L2).

| WP | Owns | Content | Done when |
|---|---|---|---|
| L Gates on the library | none (runs `spikes/live-backdrop`) | The spike's gates re-run against the library (list in the spike README, "Re-running the gates after WP-L3") | Report (owner) |
| R0 Moving glass without reallocation | `crates/dbb-glass/src/{blur.rs, scene/**}` | `BlurChain::set_region` (`glass-layers.md` risks): a move with the same size rewrites uniforms only; a resize within a reserved maximum reuses the textures. Needed for magnification and the slide in refraction mode | `cargo test -p dbb-glass`, clippy; glass-lab PNG hashes unchanged |
| R1 Refraction in the shell | `crates/dbb-shell/src/glass_window/{refraction,mode}.rs` | 5.3 and 5.4: mode switch, first-frame hand-over, `Mailbox`, 60 fps cap, luma scheme auto, failure and fullscreen fallback, menu toggle; animated glass uses R0; menus and popovers refract too (owner, 2026-12-05, "R1b" below; they stayed option B in the first cut) | Unit tests for the mode state machine; clippy |
| R1b Menus and popovers refract (2026-12-05) | `popup/{mod,backdrop}.rs`, `glass_window/{popup,refraction}.rs`, `app.rs` | 5.3 "Menus and popovers": the popup windows are `GlassWindow`s and run the same `mode::Machine` and source as the bars; the host feeds them. One source per shown window; B at once, refraction at the first frame; the popup never in its own capture. **As built**: `popup::backdrop::Facts` (setting, environment, monitors, fullscreen devices, the bars' windows; `popup::set_backdrop_facts` from `App::sync_refraction`), `GlassWindow::{set_refraction_hidden, set_exclude, raise_source}`, the host's `feed` (monitor and fullscreen per window, exclusion list), `Raw::{Backdrop, BackdropDeadline, Facts, Retry}`, `Host::{after_backdrop, repaint}` (the content draws again when the scheme that follows the backdrop moves), the app's wake-up, timer and retry reach the popups (`popup::{on_backdrop_wake, on_backdrop_deadline, backdrop_deadline, retry_refraction}`). Tests: `mode::tests` (popup lifecycle), `refraction::tests` (pause, pinning), `popup::backdrop::tests`. **Audit fixes (2026-12-05)**: parked-window pool with 128 px size buckets and a one-minute release (`popup/pool.rs`; 136 to 28 capture sessions over 50 menus), own-process skip in the tracker (`skip_own_process`, replaces the frozen exclusion list and `Facts::bars`), the pick reported before the windows go, a source that really stops ends on a thread of its own (`ThumbnailMirror::stop_in_background`), a hidden window does not present (`show_dwm`/`leave_overlay`), one present per fade step, `raise_source` on activation. **Not measured** (desktop in use): the open-to-liquid time of a menu; a pinned popover adds no hook thread since the shared hub (5.3, Pinned popovers; the capture device's 72 wake-ups/s remain) |
| R1 as built (2026-12-05) | | `glass_window/{mode,refraction}.rs`, `gpu.rs` (refraction render), `backdrop_timer.rs`, `refraction_triggers.rs`, `app.rs` wiring | **State machine** `mode::Machine` (Dwm, Starting, Live, Paused; actions `StartSource`, `ResumeSource`, `HandOver`, `ShowDwm`, `SuspendSource`, `StopSource`). Fullscreen suspends (and resumes), every other reason to leave refraction stops the source; the source exists only in Starting, Live and Paused. Failure (no first frame in 2 s, capture closed, a source call that errors, device lost) latches option B until a retry trigger: unlock or console connect (`WM_WTSSESSION_CHANGE`), display change, any system change (`WM_APP_SYSTEM`: theme, transparency, energy saver, device lost) or the setting going off and on. `SourceCounters::closed` (the `GraphicsCaptureItem.Closed` event) reports a closed capture. **Pacing**: `Throttle` over `dbb_win::backdrop::FrameCap` (60 fps; the luma gate is 4 per second); one deadline per window at most, collected by `App::after_backdrop` into one high-resolution waitable timer (`backdrop_timer::OneShot`) in the message loop's wait set, armed only while a deadline exists. **Blur pinning**: per piece, sigma and decimation resolved at the size of its `bounds` (else its own) and given to every size through `GlassParams::with_blur`; `Scene::reserve_glass` holds the textures for the bounds: magnification and the label pill allocate nothing after their first frame (test `the_magnifying_dock_in_refraction_allocates_nothing_after_its_first_frame`). **Scheme auto** in refraction: at most 4 times a second, the backdrop under each piece is read back (small rectangles), `dbb_glass::scheme::mean_luma`, `SchemeState` (hysteresis, 250 ms cross-fade); the window's `look().scheme` follows and the app redraws the content colours. **Not done**: the top bar has glass only while `top_bar.background` is on with an opacity above 0 % (one strip piece through `place_flat`); without it, it never starts a source. Its source takes the monitor cut to the bar's strip (`refraction::clamp_to_strip`), and the pixel gate looks only at that valid part (`ChangeGate::probe(.., valid, ..)`), so windows below the bar do not wake it; menus and popovers did not ask for refraction in this first cut (R1b: they do now); energy saver sends refraction back to B but does not change option B's paint (option B stays as it was). **First desktop look** (one dock, 2560x1440, a maximized Electron window overlapping the region's top): live after 0.55 s, 60 fps cap holds (1388 draws in 24 s), but the mirror's capture reports every frame as dirty (2490 source frames in 24 s, 0 "clean") while the pixels inside the region did not change: a window behind the region that animates elsewhere makes DWM update its thumbnail, and the dirty report covers the whole thumbnail. "Idle = 0 frames" therefore needed a desktop where nothing behind the region redraws. **Pixel gate (m2-hash)**: the capture thread now reduces each frame on the GPU (`dbb_win::backdrop::gate::ChangeGate`, mip 3, tolerance 3 levels against the last published frame) and drops a frame that looks the same: a window redrawing outside the region published 0 frames in 10 s (582 before), a still desktop 0 (583 before); a redraw under the glass and the drag gate (p95 0 frames) are unchanged. Spike: `live-backdrop --test idle` has the two overlapping-window phases, `--pixel-gate off` is the before. |
| R2 M2 milestone | `docs/qa/m2-results.md` | A1 affinity, A3 latency, A4 idle, A5 GPU, A6 purity on the product; A2 NVIDIA by the owner; switch 20× between modes with no leak; magnification in refraction mode allocates nothing per frame | Report |

### M3: tray, status items, polish (one package each, order by owner priority)

Status items in the right island (volume with the mouse wheel, network, battery with percentage; `visual-design.md`
§4), one glass popover each on `popup::Host`; S3 tray-host spike (T1) and, if it passes, the tray behind a chevron
popover (else the chevron runs T4); dock `overlay` and `autohide` modes (built: "Hide automatically" is in the dock
menu); minimise target spike (answer `HSHELL_GETMINRECT` with the dock icon rect and check whether DWM's real
animation follows it [U: which shell hook window's answer wins when explorer also answers]); drag-reorder; UI
Automation for bars and menus, keyboard mode; a notification badge if a source exists [U].

### Owner answers (2026-12-04)

1. **Magnification: no fallback.** M1 is not done until magnification works; `grow` stays only a setting.
2. Dock follow: M1.5 as recommended (pulled into M1 wave 4 if S1b and S1c pass cleanly).
3. Settings window: separate `dbb-settings.exe` as recommended.
4. **Settings window: in M1**, not M1.5. W15a (and W15b, the appearance page with the preview strip) move into M1;
   the "open settings.json" stopgap is dropped. Wave placement: W15a in wave 3 or 4 (it only needs `dbb-config` from
   W4a and the glass look), W15b after it.
5. to 8.: as recommended (menus take focus while open; own glyph code; Win+N fallback on click; pins in folder
   order).

### Former open questions (answered above)

1. **Magnification fallback.** If S1a finds the glass body and the overlay cannot resize in the same frame, may M1
   ship `grow` as the default hover effect until the fix lands? Recommended: yes; magnification stays a setting.
2. **Dock follow in M1 or M1.5.** Recommended: M1.5, pulled into M1 wave 4 if S1b and S1c pass without surprises.
3. **Settings window as a separate process** (`dbb-settings.exe`, winit + egui) instead of egui inside the shell's
   message loop. Recommended: separate; the bars stay small and a settings crash never touches them.
4. **Settings window timing.** Recommended: M1.5; M1 has the menu toggles and opens `settings.json` for the rest.
5. **Menus take the foreground while open** (needed for keyboard navigation; given back on close). This is the only
   place our UI activates. Recommended: accept.
6. **Glyphs drawn by our own code** (vector primitives, no dependency) rather than adding a crate such as tiny-skia.
   Recommended: own code; the set is small.
7. **Notification icon fallback.** If `ms-actioncenter:` does not open the notification centre, may the click send
   Win+N (same rule as decision 5)? Recommended: yes, only on the user's click.
8. **Pin import order.** The `.lnk` folder has no order [U]. Recommended: import in folder order once; the user
   reorders later (drag-reorder M3, settings window M1.5).

---

## 10. Performance targets

| Metric | Target | Measured in |
|---|---|---|
| UI idle CPU, option B | 0 wake-ups except 1 per minute (clock); CPU time under 10 ms in 10 min | W8 |
| Guard idle | phase 1 targets (8.1) unchanged | M0 step 8 |
| Frames while idle | 0 presents in both modes | W8, R2 |
| Animations | frames only while an animation runs; the frame clock parks within one frame of the last one ending; magnification and bounce at the monitor rate without dropped frames | W10 (unit), W8 |
| Cursor source (`follow`) | 0 wake-ups while the mouse is still; UI CPU while the mouse moves continuously: under 1 % of one core [U: target from S1c] | S1c, W16 |
| UI private memory | set from the W8 measurement (the DX12 device dominates) [U] | W8 |
| Start to first bar (warm) | set from W8 [U] | W8 |
| Refraction | LB4 numbers hold in the product (`drag` p95 ≤ 2 frames **of the 60 Hz cap** (≤ 33 ms; owner decision 2026-12-05, the glass presents at ≤ 60 fps); app ≤ 3 % GPU with content behind at 200 %) | R2 |

---

## 11. Risks

| # | Risk | Status | Mitigation |
|---|---|---|---|
| K1 | WinComp and DComp targets cannot share one HWND | [U] | S1a decides first; R2 (one WinComp tree, own swap chain) is the documented fallback |
| K2 | Option B's host backdrop is σ ≈ 30 px pre-blurred on screen too | [M] via capture, [U] on screen | S1a measures; option B is the "frosted" look, the slider moves veil and tint (owner question 2) |
| K3 | A crashed UI leaves its app-bar reservation | [U] | Guard sends `ABM_REMOVE` for the stored handles (S1b checks it works); respawn re-registers within 1 s anyway |
| K4 | `RegisterShellHookWindow` changes or disappears in a future build | [V] "not intended for general use" | WinEvent hook carries the same facts (create via show, destroy, foreground, name); the model takes events from either |
| K5 | Tray hosting is undocumented and can disturb explorer | [U] | T4 first; T1 only after a passing spike, behind a setting, off by default at first |
| K6 | Implementing `IGraphicsEffect` COM objects in Rust is more work than expected | [U] | S1a builds the smallest graph; the tint brush is the floor |
| K7 | Explorer's mouse-at-edge reveal flickers under the dock (phase 1 K4) | [U] | Phase 1 Q14; if it happens, the dock in `reserve` mode already sits on that edge as an app bar |
| K8 | Start button route (`SC_TASKLIST` post) does nothing on some builds | [U] | Owner question 5 |
| K9 | Phase 1 QA has not run; W1 waits on it | fact | M0 QA in wave 0, in parallel with the spikes |
| K10 | The glass body (WinComp sprite) and the overlay (DComp swap chain) change size in different compositor frames during magnification: edges shimmer | [U] | S1a counts mismatched frames for both orders; fallbacks: `grow` as the default hover effect until fixed, or draw film and hairlines in the WinComp tree too |
| K11 | The cursor WinEvent arrives at the mouse's report rate and costs CPU while the mouse moves | [U] | S1c measures; installed only with 2+ monitors and `follow`; paused during fullscreen; raw input as fallback |
| K12 | Activatable menus: focus does not return to the user's window, or a click on another app's non-activating window does not dismiss the menu | [U] | W11 restores the previous foreground window; dismissal also on `EVENT_SYSTEM_FOREGROUND` and on our bars' clicks; owner desktop check |
| K13 | The slide shows the dock on a neighbouring monitor below its edge | [U] | Window region clips to the monitor (S1a checks); else a fade on such monitors |

---

## 12a. Visual direction (owner, 2026-12-04, from the mockup)

- **Top bar: macOS style, no backgrounds** (changed by the owner, 2026-12-05; was three floating islands; the glass
  background is an option, `top_bar.background`, 6.4). A full-width
  strip with no glass: monochrome glyphs and text directly over the wallpaper, a translucent rounded plate behind the
  hovered item (plate padding 7 px at scale 1.0, 8 px from the screen edge). The strip is `top_bar.height_px` times
  `top_bar.scale`; the window is exactly the strip and only the item plates take the mouse.
  - Left: Windows glyph + foreground app name (semibold) + window title (regular, `visual-design.md` §2).
  - Middle: the clock, centred on the bar, "Sat 5 Dec 12:05" style (`GetDateFormatEx` short day + day + short month,
    then the system time format), regular weight (owner, 2026-12-05).
  - Right: status items (volume, network, battery; M3), then the notification bell at the far edge; later the "show the
    Windows taskbar" button joins this group.
  - Text colour follows the wallpaper under the strip (`dbb_win::wallpaper`, `visual-design.md` §2).
- **Start glyph: the Windows logo as our own drawing** (four flat squares, `dbb_win::glyph::Glyph::Windows`; not a
  Microsoft asset), no "dbb" text.
- **Dock: floating**, centred, 6 px above the bottom edge, as wide as its content, radius from the look defaults
  (about 0.34 × height); hover label as plain text with a shadow above the icon, or on a real glass pill (`dock.label_style`; `visual-design.md` §1).
- **Running indicator: bar** under the icon (18 × 3 px, radius 2, 8 px below the icon); the foreground app's bar is
  wider (30 px) and fully opaque; attention (`HSHELL_FLASH`) tints it orange; text and bar colours follow the scheme
  (near-black on light, near-white on dark).
- Mockups: the two pages in the coordinator session of 2026-12-04 (CSS approximation, not the renderer).

## 12. Owner decisions (2026-12-04)

The owner accepted all seven recommendations below as written; they are decisions now.

1. **Scheme `auto` in option B.** DWM's backdrop cannot be read, so the backdrop-luma rule has no input there.
   Recommended: in option B, `auto` follows the Windows app theme (light/dark); refraction mode keeps the luma rule.
2. **Appearance slider in option B.** The host backdrop is already blurred (σ ≈ 30 px measured through a capture), so
   the clear end of the slider exists only in refraction mode. Recommended: accept; in B the slider changes veil and
   tint only; S1a measures the on-screen blur first.
3. **Dock and screen space.** Recommended: M1 reserves the bottom strip like the Windows taskbar (maximised windows
   never go under the dock); `overlay` and `autohide` in M3.
4. **Tray.** Recommended: M3 ships the "show the Windows taskbar" button first; a real tray host only if its spike
   passes, and off by default until it has run for a while.
5. **Start button fallback.** If posting `SC_TASKLIST` does not open Start, may the button send a synthetic Win key
   tap on the user's own click? (D8 bans synthetic input for the focus move only.) Recommended: yes, only on a click.
6. **Transparency effects off or energy saver on.** Recommended: follow Windows in both modes: tint instead of glass,
   and refraction pauses.
7. **Minimise target** (`live-backdrop.md` open question 1). Recommended: spike in M3; if DWM honours our
   `HSHELL_GETMINRECT` answer, minimised windows fly into the dock.
