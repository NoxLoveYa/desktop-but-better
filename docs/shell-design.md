# Phase 2 design: the shell (top bar and dock)

Status: design, 2026-12-04. Nothing in it is built. Audience: the coordinator and the coding agents of phase 2.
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
| 2 | Windows | Per monitor: one **top bar** (app bar, reserves the top strip) and one **dock** (app bar, reserves the bottom strip in M1; overlay and autohide later). Each bar is a visible click-through `WS_EX_NOREDIRECTIONBITMAP` tool window plus an invisible shaped input window (`dbb_win::hit_test`, as built). Topmost, never activated. |
| 3 | Rendering | Per bar window, **two composition layers on one HWND**: a Windows.UI.Composition tree (non-topmost target) holds the DWM glass of option B; a DirectComposition visual (topmost target) holds one wgpu swap chain drawn by `dbb_glass::Scene`. Option B: the swap chain draws the static overlay (film, dark edge, hairlines) and the content. Refraction: the same swap chain draws the full glass over the mirror backdrop, and the DWM glass sprite is hidden. Switching is a scene change plus one sprite visibility flag. Spike S1a proves the two-target setup; fallback: our own composition swap chain inside the Windows.UI.Composition tree. |
| 4 | Content | Dock: pinned apps + running apps grouped by AppUserModelID, icons from the shell per DPI, running and attention dots, click to launch / activate / minimise, native context menu. Top bar: Start button, foreground app name, clock. Text through `dbb_win::text`. No tray in M1/M2; M3 adds a "show the Windows taskbar" button first, and a tray host only if its spike passes. |
| 5 | Settings | One JSON file, `%LOCALAPPDATA%\desktop-but-better\settings.json`, hand-mapped with `serde_json` (same pattern as glass-preview), watched with a change-notification handle. M1 exposes the common toggles in the dock's native context menu; a settings window comes later. |
| 6 | Milestones | **M0** = phase 1 as specified (not built yet). **M1** = daily driver: guard supervises UI, top bar with clock, dock with pinned/running apps, option B glass. **M2** = refraction mode (opt-in). **M3** = tray, glass menus, autohide, minimise target, accessibility. |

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
| `DBB_REVEAL_TASKBAR` (M3) | UI | 1 / 0 | Pause / resume hiding (3.6) |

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

### 3.6 "Show the Windows taskbar" (M3)

The guard can pause hiding on request: restore the windows with `ShowWindowAsync(SW_SHOWNA)` but keep auto-hide on and
the state file as is, then resume on the next foreground change away from the taskbar. This gives tray access without
any undocumented API (section 6.4, option T4).

---

## 4. Windows and placement

### 4.1 Windows per monitor

| Window | Class | Styles | Content | Input |
|---|---|---|---|---|
| Top bar | `DesktopButBetter.TopBar` | `WS_POPUP`; ex `WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST \| WS_EX_NOREDIRECTIONBITMAP \| WS_EX_LAYERED \| WS_EX_TRANSPARENT` | Composition only (5.2) | Click-through everywhere |
| Top bar input | `DesktopButBetter.Input` | `WS_POPUP`; ex `WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST \| WS_EX_NOREDIRECTIONBITMAP` | none | Window region = glass shape (`HitTest::shape_to`) |
| Dock, dock input | `DesktopButBetter.Dock`, `...Input` | same | same | same |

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
| Dock, M1 mode `reserve` | `ABE_BOTTOM` | full width × (79 + bottom gap 6) px (scaled) [U: gap is a starting value] | centred, as wide as its content, + margin |
| Dock, mode `overlay` (M3) | none (not an app bar) | — | floats over maximised windows |
| Dock, mode `autohide` (M3) | `ABM_SETAUTOHIDEBAREX` on the bottom edge [U: free while explorer's taskbar is autohide on the same edge; S1b checks] | — | hidden; revealed by a 1 px topmost trigger window's `WM_MOUSEMOVE` (event-driven), hidden on `WM_MOUSELEAVE` + 400 ms |

- All `SHAppBarMessage` calls are synchronous calls into explorer. Rule (as phase 1 5.7.6): skip them while
  explorer's `Shell_TrayWnd` is hung (`IsHungAppWindow`), retry on the next `ABN_POSCHANGED` or `TaskbarCreated`.
- `APPBARDATA.rc` is in physical pixels for a per-monitor-aware process [U: S1b at 100 % and 150 %].
- App bars on secondary monitors: `rc` on that monitor's edge [U: S1b with two monitors].
- `TaskbarCreated` (explorer restart): explorer forgets app bars [U]; re-register every bar (`ABM_NEW` again).
- Phase 1 R3 ("work area = monitor") becomes "work area = monitor minus our strips" while the UI runs. QA Q3 of phase 1
  is then checked with `--no-shell`. (Follow-up edit to `taskbar-hide-restore.md`, not done here.)

### 4.3 Monitors

- The UI keeps `Vec<MonitorBars>` keyed by the monitor's device name (`MONITORINFOEXW.szDevice`). On
  `WM_DISPLAYCHANGE`, `WM_DPICHANGED` of any bar, `WM_SETTINGCHANGE(SPI_SETWORKAREA)` and `TaskbarCreated`, post one
  coalesced `WM_APP_MONITORS`; the handler enumerates (`EnumDisplayMonitors`), diffs (pure function, unit-tested:
  added, removed, moved, rescaled), creates or destroys bars, re-runs the app-bar placement.
- Default: top bar and dock on every monitor; every dock shows the same pinned and running apps. A per-monitor
  filter ("windows on this monitor only", via `HSHELL_MONITORCHANGED`) is a later setting.

### 4.4 Fullscreen apps

Per monitor, the rule of the spike's `fullscreen.rs` [M: LB4]: the foreground window is visible, not minimised or
cloaked, not ours, not a shell window, not click-through, has no `WS_CAPTION`, and its extended frame bounds cover the
monitor. Triggers: `EVENT_SYSTEM_FOREGROUND`, show/hide/destroy, minimise, cloak, move/size end, location change of the
foreground window (the dock's WinEvent hook, 6.2) and `ABN_FULLSCREENAPP` (no monitor in it, so it only triggers the
rule). While true on a monitor: its bars drop out of topmost (`SetWindowPos(HWND_BOTTOM, SWP_NOACTIVATE…)`) and switch
to option B (refraction source paused, owner decision). Leaving waits 150 ms before restoring topmost (LB4's hysteresis
note).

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
- Scheme auto uses the backdrop luma on the CPU, as decided (`dbb_glass::scheme`).
- The DWM glass sprite stays in the tree, hidden.

### 5.4 Switching modes at runtime

| From -> to | Steps |
|---|---|
| B -> refraction (setting on, or fullscreen ended) | Start the source. Keep B showing. On the first source frame: replace the overlay-only glass items with full glass items, draw, present, then hide the glass sprite and commit. At most one compositor frame shows both or neither [U: the two trees commit separately]; accepted. |
| refraction -> B (setting off, fullscreen, source failure, transparency off, energy saver) | Show the glass sprite, swap the scene to overlay-only items, draw, present (`AutoVsync`), pause or stop the source (`CMD_PAUSE`, which also cancels animations and parks the clock). |
| Source failure detection | No frame within 2 s of a start, device lost, capture closed (secure desktop, UAC): B, then retry on the next trigger (unlock, display change, setting toggle). |

### 5.5 GPU device sharing and idle cost

- One wgpu device for every bar on every monitor (DComp composes across adapters [U]); one `LayerPipelines`; images
  are per `Scene`. Multi-adapter laptops: the capture device must sit on the wgpu adapter; a monitor on the other
  adapter costs DWM a cross-adapter copy [U]. Device lost: rebuild device, pipelines, scenes and swap chains from the
  model (the model holds no GPU objects).
- Idle, option B: 0 frames, 0 wake-ups except the clock (one-shot coalescable timer to the next minute,
  `SetCoalescableTimer` [U: tolerance value], re-armed on `WM_TIMECHANGE` and resume). DWM's cost for the host backdrop
  is [U]: measured in S1a and in the M1 milestone.
- Idle, refraction: 0 frames when nothing behind changes [M: LB4 A4]; `dwm.exe` +2.8 points and the app 2.9 % with
  content animating behind a 200 % top bar [M: LB4 A5]; accepted by the owner.

---

## 6. Content

### 6.1 Dock layout and behaviour

Starting values at 100 % (all in `settings.json`): glass height 79 px, icon 56 px, spacing 8 px, side padding 12 px,
bottom gap 6 px, corner radius from the look defaults. Layout is a pure function `(items, dpi, monitor) -> rects`,
unit-tested. Pinned apps first, a separator, then running apps that are not pinned.

| Input | Action |
|---|---|
| Hover (`WM_MOUSEMOVE` on the input window, `TrackMouseEvent(TME_LEAVE)` [U]) | Highlight quad; name label as a text quad above the icon (M1) |
| Left click, not running | Launch: `ShellExecuteExW` on the pinned target (a `.lnk`, an exe, or `shell:AppsFolder\<AUMID>` [U]) |
| Left click, running, not foreground | Restore if minimised (`ShowWindowAsync(SW_RESTORE)`), then `SetForegroundWindow` on its most recent window |
| Left click, running, foreground | Minimise it (`ShowWindowAsync(SW_MINIMIZE)`); with several windows, cycle to the next |
| Right click | Native menu (`TrackPopupMenuEx`): window list, Pin/Unpin, Close (`PostMessageW(WM_CLOSE)` per window), then the settings toggles of 7.2 and Quit |
| Drag to reorder pinned | M3 |

All calls into other processes are asynchronous (`ShowWindowAsync`, `PostMessageW`); nothing waits on another app.

Indicators: a dot under each running app; brighter for the foreground app; tinted for attention (`HSHELL_FLASH`),
cleared on activation. No dock animations in M1 (magnification, bounce later; then `BlurChain::set_region` from the
`glass-layers.md` risk list is needed).

### 6.2 Window tracking (which windows count as running apps)

| Source | What it gives | Status |
|---|---|---|
| Shell hook window (`RegisterShellHookWindow`, message `SHELLHOOK`) | `HSHELL_WINDOWCREATED`, `WINDOWDESTROYED`, `WINDOWACTIVATED`, `RUDEAPPACTIVATED`, `FLASH`, `REDRAW`, `MONITORCHANGED`, `GETMINRECT`, `WINDOWREPLACING/REPLACED` [V: [RegisterShellHookWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registershellhookwindow)] | Documented but "not intended for general use; may be altered or unavailable" [V]. Primary source |
| Out-of-context WinEvent hook on the UI thread | `EVENT_OBJECT_NAMECHANGE` (titles), `EVENT_OBJECT_CLOAKED/UNCLOAKED` (virtual desktops), `EVENT_SYSTEM_MINIMIZESTART/END`, `EVENT_SYSTEM_FOREGROUND`, show/hide (fullscreen rule) | Same machinery as phase 1 and the spike; second source and fallback |
| Start-up scan | `EnumWindows` once, same filter | |

Filter = the taskbar-button rule [V: The Taskbar, "Managing Taskbar Buttons"]: visible, unowned (or
`WS_EX_APPWINDOW`), not `WS_EX_TOOLWINDOW`; plus not shell-cloaked on another desktop (`DWMWA_CLOAKED`), not ours.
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
| Start button | M1 | Own glyph (no Windows logo asset). Click: `PostMessageW(Shell_TrayWnd, WM_SYSCOMMAND, SC_TASKLIST, 0)` opens Start [U]. Explorer re-shows its taskbar with Start; the guard re-hides it (phase 1 Q4). Start opens where explorer puts it [U]. Fallback if the post does nothing: a synthetic Win key tap on the user's click (owner question 5). No separate search button: Start searches when typed into [U]. |
| Foreground app name | M1 | From the dock model (`HSHELL_WINDOWACTIVATED`): the app's display name (AUMID display name, else the exe's `FileDescription`) [U]. Global app menus: out of scope (no documented way to read another app's menus; UI Automation is slow and fragile [U]). |
| Clock | M1 | `GetTimeFormatEx` / `GetDateFormatEx` with the user locale [U]; one text image per minute; date on hover. Click: notification centre via `ms-actioncenter:` [U] (M3). |
| Tray | M3 | 6.5 |
| Volume, network, battery | M3 | Our own items (Core Audio endpoint volume, network list manager, power status) [U], because these are explorer-internal in Windows 11, not `Shell_NotifyIcon` icons [U]. |

### 6.5 Tray (notification area)

`Shell_NotifyIcon` is documented as "a message to the taskbar" [V: The Taskbar, "Adding, Modifying, and Deleting
Icons"]; how it reaches the taskbar is not documented. `TaskbarCreated` tells apps to re-add their icons [V: same page].

| Option | How | Cost / risk | Verdict |
|---|---|---|---|
| T1. Host the tray | Own a top-level window of class `Shell_TrayWnd` that apps find before explorer's; parse the `WM_COPYDATA` payload (undocumented layout); forward every message to explorer's window so explorer stays consistent; broadcast `TaskbarCreated` so apps re-add icons; call back with the documented `uCallbackMessage` semantics (incl. version 4). Other shells do this [U]. | Undocumented; parsing untrusted `WM_COPYDATA` from any process (strict size checks); interplay with explorer's own tray; phase 1 must ignore our `Shell_TrayWnd` (it already filters by explorer's PID). | Spike S3 (time-boxed) in M3; ship only if it passes |
| T2. Read explorer's tray with UI Automation | Names and Invoke through UIA on the hidden XAML tray | No icon images; hidden windows may expose no tree [U]; slow | Rejected |
| T3. No tray | — | Tray icons unreachable (phase 1 state) | M1/M2 only |
| **T4. "Show the Windows taskbar" button** | Top bar button asks the guard to reveal explorer's taskbar until focus leaves it (3.6) | No undocumented API; looks like Windows for a moment | **M3 first step** |

### 6.6 Accessibility basics

- M1: native menus and tooltips (keyboard-accessible by the system); high-contrast mode (`SPI_GETHIGHCONTRAST`, on
  `WM_SETTINGCHANGE`) switches the bars to opaque system colours; text size follows the scale.
- M3: UI Automation provider on the input windows (`WM_GETOBJECT`, one fragment per dock item and top bar item),
  keyboard focus mode (a hotkey activates the dock, arrows move, Enter launches); `UISettings.AnimationsEnabled` gates
  our own animations.

---

## 7. Settings

### 7.1 Storage

`%LOCALAPPDATA%\desktop-but-better\settings.json` (the phase 1 data folder, D7). UTF-8 JSON, hand-mapped with
`serde_json::Value` (the glass-preview `settings/json.rs` pattern): unknown keys ignored, missing keys default, a bad
value falls back to its default with a `warn` log. Written atomically (temp + rename), only by the UI. Watched with
`FindFirstChangeNotificationW` on the folder; the handle sits in the UI's wait set; a change re-reads the file and
applies the difference. No polling.

### 7.2 Keys

| Key | Default | Range | Exposed in the M1 menu |
|---|---|---|---|
| `glass.mode` | `"dwm"` | `"dwm"` (option B) \| `"refraction"` | yes (from M2) |
| `glass.appearance` | 0.5 | 0..1 | presets 0, 0.25, 0.5, 0.75, 1 |
| `glass.scheme` | `"auto"` | auto \| light \| dark | yes |
| `glass.opacity` | 1.0 | 0..1 | no |
| `top_bar.enabled`, `top_bar.height_px` | true, 37 | 24..64 | no |
| `dock.enabled`, `dock.height_px`, `dock.icon_px` | true, 79, 56 | 40..128, 24..112 | no |
| `dock.space` | `"reserve"` | reserve \| overlay \| autohide (M3) | no |
| `dock.pinned` | `[]` | `[{ "aumid"?, "path"?, "args"?, "name"? }]` | Pin/Unpin in the item menu |
| `clock.format` | `"system"` | system \| a `GetTimeFormatEx` picture | no |
| `monitors` | `"all"` | all \| primary | no |
| `start_at_signin` | false (stored by the guard in `Run`, mirrored here) | bool | yes |

A settings window (glass or egui on demand) comes after M3.

---

## 8. Code layout

| Crate | New or changed | Contents |
|---|---|---|
| `crates/dbb-taskbar` (phase 1) | + `supervise.rs` (pure respawn policy), guard-side handling of `DBB_*` messages, `ABM_REMOVE` of stale bars | |
| `crates/dbb` (phase 1 binary) | + spawn and supervise `dbb-shell.exe` (`--no-shell` to skip), `--autostart on\|off` | still no `dbb-glass`, no wgpu |
| `crates/dbb-glass` | + overlay-only glass variant (flag on `GlassItem` or `GlassParams`, decided by its package) | |
| `crates/dbb-win` | + `comp/` (dispatcher queue, compositor, desktop window target, effect descriptions, host-backdrop glass sprite, tint fallback, settings events), `surface` constructor from a DComp visual, later `backdrop/` (WP-L) | |
| `crates/dbb-shell` (new binary `dbb-shell.exe`) | `main.rs` (args, guard link, mutex), `app.rs` (message loop, wait set), `monitors.rs` (pure diff), `appbar.rs` (pure rect maths + calls), `bar/` (window pair, renderer: comp glass + scene), `top_bar/`, `dock/` (layout pure, input), `apps/` (model pure, shell hook, WinEvents, identity, icons worker, launch), `clock.rs`, `settings/` (pure parse, watch), `menu.rs`, `fullscreen.rs` (from the spike) | |

Root `Cargo.toml`: add member `crates/dbb-shell`; `windows` features to add (adjust to what the compiler asks):
`UI_Composition`, `UI_Composition_Desktop`, `Graphics_Effects`, `System`, `System_Power`, `UI_ViewManagement`,
`Win32_System_WinRT_Composition`, `Win32_System_WinRT_Graphics_Direct2D`, `Win32_Graphics_DirectComposition`,
`Win32_UI_Accessibility`, `Win32_UI_Shell_PropertiesSystem`, `Win32_System_Com`, `Win32_Storage_EnhancedStorage`.
Only one package per wave edits the root `Cargo.toml` (the first that needs it in that wave); the others ask the
coordinator.

Threads of `dbb-shell`: the UI thread (all windows, composition, shell hook, WinEvent hook, timers, settings watch);
the icon worker (on demand); in refraction mode the spike's tracker thread, WGC pool thread and animation clock (each
asleep while idle).

---

## 9. Milestones and work packages

Verification follows the ladder in `AGENTS.md`. "Desktop (owner)" means a run that opens windows or touches the
taskbar: only when the brief asks, once. While the owner uses the PC, such a run may only use the secondary monitor,
never activate a window, never send input, and capture only that monitor (`AGENTS.md`). Under that rule S1a, S1b
(secondary monitor parts) and the W4b screenshot can run; anything that hides the taskbar, presses Start, launches
or activates apps, or needs the primary monitor waits for the owner. Builds and GPU tests then run at idle priority
with 2 jobs.

### M0: phase 1 (prerequisite)

`taskbar-hide-restore.md` section 11, steps 1 to 7 as written (step 8 performance and step 9 QA at the M1 milestone).
Owns `crates/dbb-taskbar`, `crates/dbb`.

### M1: daily driver (option B)

| WP | Wave | Owns | Content | Done when |
|---|---|---|---|---|
| **S1a** Composition host spike | 0 | `spikes/shell-host/**` (new, workspace member) | One `WS_EX_NOREDIRECTIONBITMAP` tool window: WinComp target (non-topmost) with a host-backdrop sprite through one effect (blur + tint, rounded clip), plus a DComp topmost target whose visual hosts a wgpu surface (`CompositionVisual`) drawing one `Scene` quad. Measure on screen: blur floor (fit σ against a clean grab, as LB1), refresh behaviour while a window drags behind, `dwm.exe` GPU idle and during a drag; transparency effects off; window layered + transparent still shows both trees. | `cargo check -p shell-host`; one desktop run (owner) with a written report: R1 works or not (then R2), σ floor, GPU numbers |
| **S1b** App-bar spike | 0 | `spikes/appbar-probe/**` (new) | Top and bottom app bars on each monitor at 100 % and 150 %: `ABM_QUERYPOS/SETPOS` rects, work area after, `ABN_POSCHANGED` on explorer restart, `ABN_FULLSCREENAPP`; kill the process: does the reservation stay, and does `ABM_REMOVE` of the dead HWND from a second process clear it; `ABM_SETAUTOHIDEBAREX` on the bottom edge with explorer's taskbar in autohide. | Report with each [U] of 4.2 answered; desktop run (owner) |
| **W2** Overlay glass | 0 | `crates/dbb-glass/**`, `tools/glass-lab/**` (overlay mode only) | Overlay-only variant per the look doc; `Scene` skips backdrop reads and blur chains for it; glass-lab renders it and checks the look doc's overlay acceptance (0 levels on sides and outside, ≤ 2 on hairlines over flat `b0`). | `cargo test -p dbb-glass`, `cargo clippy -p dbb-glass`; one glass-lab run of the overlay mode; PNG hashes of the existing outputs unchanged |
| **W1** Guard supervises UI | 1 (after M0) | `crates/dbb/**`, `crates/dbb-taskbar/**` | 3.2 to 3.5: spawn, wait, respawn policy, `DBB_*` messages, stale `ABM_REMOVE`, hang check on intent events, hotkey, `--no-shell`, `--autostart`. A stub `dbb-shell` is not needed: tests use the pure policy. | `cargo test -p dbb-taskbar -p dbb`, clippy; desktop (milestone): kill UI -> respawn with taskbar hidden; 4 kills -> taskbar restored |
| **W3** `dbb_win::comp` | 1 (after S1a) | `crates/dbb-win/src/comp/**`, `surface.rs`, root `Cargo.toml` (features) | What S1a proved, as a library: compositor + dispatcher queue, glass sprite builder from `GlassParams` (effect parameters as a pure mapping, unit-tested), tint fallback, `AdvancedEffectsEnabledChanged` / `ColorValuesChanged` events; surface from a DComp visual (or R2 if S1a failed). | `cargo test -p dbb-win`, clippy |
| **W4a** Shell skeleton | 1 (after S1b) | `crates/dbb-shell/**` (new; `main.rs`, `app.rs`, `monitors.rs`, `appbar.rs`, `bar/window.rs`, `settings/**`, `fullscreen.rs`), root `Cargo.toml` (member) | Message loop with the wait set; bar window pairs per monitor with `HitTest`; app-bar placement; DPI and hot-plug; fullscreen rule; settings parse + watch (full key table of 7.2, so later packages add no keys); `--guard`, `--standalone`; guard link messages. Bars draw nothing yet (a solid debug sprite). | `cargo test -p dbb-shell` (monitor diff, app-bar rects, settings parse, fullscreen rule), clippy |
| **W4b** Bar rendering, option B | 2 | `crates/dbb-shell/src/bar/render.rs`, `bar/mod.rs` | Per bar: comp glass sprite + `Scene` with the overlay glass item; redraw only on change; scheme from the Windows theme in B; transparency-off tint; device-lost rebuild. | `cargo test -p dbb-shell`, clippy; desktop (milestone): bars visible in a screenshot, 0 presents while idle |
| **W5** App model and tracking | 2 | `crates/dbb-shell/src/apps/{model,hook,identity}.rs` | 6.2: shell hook window, WinEvents, filter, identity, grouping, foreground and flash state. | Model unit tests with event scripts; clippy |
| **W6** Icons and actions | 2 | `crates/dbb-shell/src/apps/{icons,launch}.rs` | 6.3 worker + cache; launch, activate, minimise, close; pin/unpin writes `dock.pinned`. | Unit tests for cache keys and action selection (pure); clippy |
| **W7** Dock and top bar content | 3 | `crates/dbb-shell/src/{dock,top_bar}/**`, `clock.rs`, `menu.rs` | 6.1 layout and input, indicators, hover label, native menu with the 7.2 toggles and Quit; top bar Start button, app name, clock with minute timer. | Layout unit tests; clippy |
| **W8** M1 milestone | 4 | `docs/shell-design.md` (status), `docs/qa/m1-results.md` | Full suite (workspace test and clippy). Desktop (owner): phase 1 QA (Q1 to Q32, Q3 with `--no-shell`); bars on 2 monitors, hot-plug, DPI change, explorer restart, fullscreen game, Start button, launch/activate/minimise/close, pin; idle 10 min (Process Explorer: CPU time, context switches, private bytes) once; startup time once. Record numbers; set the memory and startup targets from them. | All rows pass or have a filed issue |

Waves: 0 = M0 ∥ S1a ∥ S1b ∥ W2; 1 = W1 ∥ W3 ∥ W4a; 2 = W4b ∥ W5 ∥ W6; 3 = W7; 4 = W8. Files are disjoint within a
wave; `crates/dbb-shell/src/settings/**` belongs to W4a only.

### M2: refraction mode

| WP | Owns | Content | Done when |
|---|---|---|---|
| L1 Lift capture | `crates/dbb-win/src/backdrop/{capture,share,pacing}.rs` | WP-L part 1: WGC window session, LB4 shared ring and fences, pacing; ring rebuilt on region resize (LB4 gap) | `cargo test -p dbb-win`, clippy |
| L2 Lift mirror and tracker | `crates/dbb-win/src/backdrop/{mirror,thumbs,tracker,anim*,shadow_margin}.rs` | WP-L part 2, after LB2b-3 to LB2b-5 land: mirror window, thumbnail set with shadow margins, animator, pause/resume; the acrylic and placeholder-window rules | `cargo test -p dbb-win`, clippy; the spike's gates re-run once against the library (owner) |
| R1 Refraction in the shell | `crates/dbb-shell/src/bar/{refraction,mode}.rs` | 5.3 and 5.4: mode switch, first-frame hand-over, `Mailbox`, 60 fps cap, luma scheme auto, failure and fullscreen fallback, menu toggle | Unit tests for the mode state machine; clippy |
| R2 M2 milestone | `docs/qa/m2-results.md` | A1 affinity, A3 latency, A4 idle, A5 GPU, A6 purity on the product; A2 NVIDIA by the owner; switch 20× between modes with no leak | Report |

### M3: tray, menus, polish (one package each, order by owner priority)

T4 reveal-taskbar button (guard + top bar); S3 tray-host spike (T1) and, if it passes, the tray host; system items
(volume, network, battery); glass popup menus replacing native menus; dock `overlay` and `autohide` modes; minimise
target spike (answer `HSHELL_GETMINRECT` with the dock icon rect and check whether DWM's real animation follows it
[U: which shell hook window's answer wins when explorer also answers]); drag-reorder; UI Automation and keyboard mode;
notification-centre click on the clock.

---

## 10. Performance targets

| Metric | Target | Measured in |
|---|---|---|
| UI idle CPU, option B | 0 wake-ups except 1 per minute (clock); CPU time under 10 ms in 10 min | W8 |
| Guard idle | phase 1 targets (8.1) unchanged | M0 step 8 |
| Frames while idle | 0 presents in both modes | W8, R2 |
| UI private memory | set from the W8 measurement (the DX12 device dominates) [U] | W8 |
| Start to first bar (warm) | set from W8 [U] | W8 |
| Refraction | LB4 numbers hold in the product (`drag` p95 ≤ 2 frames; app ≤ 3 % GPU with content behind at 200 %) | R2 |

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
| K9 | Phase 1 is not built; M1 waits on it | fact | Run M0 in wave 0, in parallel with the spikes |

---

## 12a. Visual direction (owner, 2026-12-04, from the mockup)

- **Top bar: three floating islands.** Rounded glass pills inset from the screen edge (5 px top, 6 px sides at
  100 %), 32 px tall inside the 37 px strip, radius = height / 2, padding 14 px, item gap 10 px.
  - Left: Start glyph + foreground app name (semibold).
  - Centre: clock, "Fri 4 Dec 21:42" style (`GetDateFormatEx` short day + day + short month, then the system time
    format), regular weight; date on hover is not needed (it is shown).
  - Right: status items (volume, network, battery; M3) and later the "show the Windows taskbar" button. **The right
    island is not drawn while it has no items** (M1).
  - The reserved app-bar strip stays 37 px + the island inset.
- **Start glyph: "dbb" monogram**, our own lettering (no Windows logo), drawn as text in the island's text colour.
- **Dock: floating**, centred, 6 px above the bottom edge, as wide as its content, radius from the look defaults
  (about 0.34 × height); hover label as a small glass pill above the icon.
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
