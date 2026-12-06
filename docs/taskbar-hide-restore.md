# Phase 1 spec: hide and restore the Windows taskbar

Status: ready for implementation. Every product question is decided (section 13). Audience: the developers and
agents who build phase 1. This document and the Microsoft documentation it links are the only inputs you need. Do not
look at other shells' source code.

Legend: every factual claim is marked **[V]** (verified, with a Microsoft Learn link or a direct observation) or
**[U]** (unverified: plausible, widely reported, or inferred; the QA plan in section 12 checks it).
"Observed on 26300" means the author probed Windows 11 Pro build 26300 (display version 26H2) on 2026-12-04 with
read-only Win32 calls (`FindWindowExW`, `GetWindowThreadProcessId`, `IsWindowVisible`, `GetClassNameW`,
`ABM_GETSTATE`, `GetMonitorInfoW`).

Names: the binary is `dbb` (`dbb.exe`). The workspace has two crates: `dbb`, the binary crate, and `dbb-taskbar`, the
library that holds the hide/restore logic and its OS layer. A separate library keeps the logic unit-testable without
the binary and lets the phase 2 GUI reuse it; the `dbb-` prefix groups the workspace's crates.

---

## 1. Summary

1. One small, non-elevated, per-user process (`dbb.exe`) runs a single-threaded Win32 message loop. No async runtime.
2. To hide: turn on the taskbar's **auto-hide** app-bar state (this frees the work area), then hide every taskbar
   window (`Shell_TrayWnd`, `Shell_SecondaryTrayWnd`) with **`ShowWindowAsync(SW_HIDE)`**.
3. Explorer brings the taskbar back in many cases. We react to **`EVENT_OBJECT_SHOW`** from an out-of-context WinEvent
   hook that is filtered to the explorer process, plus the **`TaskbarCreated`** broadcast. We never poll.
4. Show bursts are coalesced into one hide sweep per message-queue drain. A short one-shot "settle check" runs only
   after we act. A fight breaker backs off if explorer keeps re-showing.
5. Explorer safety: never act on window creation, only on show. Change the auto-hide state only when it differs, and
   rate-limit it. Only send asynchronous calls to explorer's windows. Move focus off a focused taskbar first.
6. The user's original auto-hide preference is read once and written to a state file **before** anything changes.
   Restore puts back exactly that preference. It never forces a value.
7. If the user changes the auto-hide setting in Windows Settings while `dbb` runs, `dbb` adopts the new value as the
   one to restore and writes it to the state file at once. Detection is event-driven (`WM_SETTINGCHANGE`) with a
   self-write guard (6.7).
8. Restore runs on normal exit, Ctrl+C or console close, panic, and logoff or shutdown.
9. A tiny **watchdog** child process (same exe, `--watchdog`) waits on the main process handle and restores after a
   crash or kill.
10. If both processes die, the state file remains: the next start adopts it instead of re-reading the forced state,
    and a manual `dbb --restore` always works. There is no logon backstop.
11. Windows 11 only, build 26100 or later (section 14).
12. Targets: about 0% idle CPU with zero wakeups when nothing happens, under 3 MB private memory, under 512 KB binary,
    and a re-hide in under 2 ms of our CPU time per explorer show event.

---

## 2. Requirements

| ID  | Requirement |
| --- | --- |
| R1  | Hide every Windows taskbar: the primary one and every secondary one, on every monitor. |
| R2  | Keep it hidden when explorer brings it back: Win key and Start menu, explorer restart, monitor hot-plug, DPI or resolution change, fullscreen app exit, notifications and flashing buttons, sleep and resume, lock and unlock. |
| R3  | Maximized windows get the full monitor: work area = monitor rectangle on every monitor while hidden. |
| R4  | Always restore: normal exit, Ctrl+C or console close, panic, hard crash, kill, logoff, shutdown. |
| R5  | Restore the user's original auto-hide preference, never a forced value. If the user changes the setting while `dbb` runs, restore the new value. |
| R6  | Never crash or hang explorer. Never hang ourselves because explorer is hung. |
| R7  | Never fight explorer in an endless hide/show loop. |
| R8  | Event-driven only: no polling loops. Idle CPU about 0%, minimal memory, small binary, fast start. |
| R9  | Testable: pure logic is unit-tested without a GUI. GUI-dependent behaviour is covered by the manual QA list. |
| R10 | Leave a clean seam for phase 2, a native GUI (top bar and dock). |

Platform: Windows 11 only, build 26100 (24H2) or later; the owner runs build 26300 (26H2). Section 14 gives the
reasons and the start-up check. Windows 10 is out of scope.

Non-goals for phase 1: any visible UI, hiding the Start menu, notification center or flyouts, replacing the
notification area, and running as the system shell (`Winlogon\Shell`). Autostart at logon is deferred to phase 2.

Phase 1 consequence: while the taskbar is hidden, the user has no taskbar UI. The Win key and Start menu still work
because Start is a separate window. Tray icons are unreachable. That is expected until phase 2.

---

## 3. Facts about the Windows taskbar

### 3.1 Windows and classes

- The primary taskbar is a top-level window of class `Shell_TrayWnd`. Each secondary monitor that shows a taskbar
  has a top-level window of class `Shell_SecondaryTrayWnd`. Both have an empty title. [V: observed on 26300]
- Both belong to the shell's explorer process: the same process as the desktop window returned by
  [`GetShellWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getshellwindow) (class
  `Progman`). [V: observed on 26300]
- On 26300 both taskbars run on the same UI thread of explorer. [V: observed on 26300] Do not depend on this: other
  builds may differ. [U]
- Other programs can register windows of class `Shell_TrayWnd` too (third-party shells do, to receive tray icons).
  So class alone is not proof. Check the empty title and the owning process. [U]
- The taskbar has many **child** windows. On 26300 they include `Windows.UI.Composition.DesktopWindowContentBridge`,
  `Windows.UI.Input.InputSite.WindowClass`, `Windows.UI.Core.CoreWindow`, `Start`, `TrayDummySearchControl`,
  `TrayNotifyWnd`, `ReBarWindow32`, `MSTaskSwWClass`, `MSTaskListWClass` and `WorkerW`. These show and hide as part
  of the taskbar's own layout. They must be ignored. [V: observed on 26300]
- Windows 11 hosts the taskbar content in a XAML island inside `Shell_TrayWnd`. [V: observed on 26300] Only the two
  top-level class names matter to us. Whether they stay the same on every supported build is [U] (risk K1).

### 3.2 App-bar state (auto-hide)

- The taskbar is an app bar. Its state is read with
  [`ABM_GETSTATE`](https://learn.microsoft.com/en-us/windows/win32/shell/abm-getstate) and set with
  [`ABM_SETSTATE`](https://learn.microsoft.com/en-us/windows/win32/shell/abm-setstate), both through
  [`SHAppBarMessage`](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shappbarmessage) and an
  [`APPBARDATA`](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/ns-shellapi-appbardata). [V]
- `ABM_SETSTATE` needs `cbSize` and `hWnd`. `lParam` takes `0`, `ABS_AUTOHIDE`, `ABS_ALWAYSONTOP` or both. It always
  returns `TRUE`, so its return value says nothing. [V: ABM_SETSTATE doc]
- `ABM_GETSTATE` needs only `cbSize`. Since Windows 7 it never returns `ABS_ALWAYSONTOP`, because the taskbar is
  always on top. So read only the `ABS_AUTOHIDE` bit. [V: ABM_GETSTATE doc]
- There is one auto-hide setting for all taskbars. The primary taskbar owns it. Send `ABM_SETSTATE` with
  `hWnd` = the primary `Shell_TrayWnd`. [U: consistent with the docs and with the single setting in Windows
  Settings]
- Explorer persists the setting per user. On 26300 the byte at offset 8 of the `Settings` value under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3` was `0x02` with auto-hide off. [V: observed]
  The format is undocumented: never read or write it. Assume `ABM_SETSTATE` persists across explorer restarts and
  reboots. [U] This is why a crash without restore leaves the user's preference changed, and why section 6 exists.
- Changing the state with `ABM_SETSTATE` makes explorer re-run its auto-hide logic. It re-lays out and **re-shows**
  the taskbar, which produces a new show event. [U: reported in the field by other shell replacements] Calling it
  repeatedly, for example on every show event, has been reported to **crash explorer** on an earlier Windows release.
  [U: field report from another shell replacement] Rule: call it only when the state really differs, and rate-limit
  it (section 5.6).
- The documented way to be told about auto-hide changes is
  [`ABN_STATECHANGE`](https://learn.microsoft.com/en-us/windows/win32/shell/abn-statechange), sent to **registered
  app bars** (`ABM_NEW`) when the auto-hide or always-on-top state changes. [V:
  [The Taskbar, display options](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar#taskbar-display-options);
  [Application desktop toolbars](https://learn.microsoft.com/en-us/windows/win32/shell/application-desktop-toolbars)]
  The docs describe the old taskbar property sheet; whether the Windows 11 Settings toggle sends it is [U]. Phase 1
  does not register an app bar (6.7 explains why).
- Calling it while explorer is still creating the taskbar (on `EVENT_OBJECT_CREATE`) has been reported to crash
  explorer. Act on show, never on create. [U: field report]

### 3.3 Work area

- The work area is the part of a monitor not reserved by app bars. Read it with
  [`GetMonitorInfoW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getmonitorinfow)
  (`rcWork` vs `rcMonitor`) or `SystemParametersInfoW(SPI_GETWORKAREA)` for the primary monitor. [V]
- On 26300 with a visible, non-auto-hide taskbar, each monitor's work area was 48 px shorter than the monitor.
  [V: observed]
- An auto-hide taskbar does not reserve work area. [U: the standard behaviour; QA check Q3]
- Hiding the window alone (`SW_HIDE`) is assumed **not** to free the work area, because the app-bar registration
  still exists. [U] That is why auto-hide is required.
- Explorer broadcasts
  [`WM_SETTINGCHANGE`](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-settingchange) with `SPI_SETWORKAREA`
  when the work area changes. [U for explorer specifically; the message itself is V] `WM_SETTINGCHANGE` is sent to
  all top-level windows; `lParam` names the changed area and "does not usually indicate which specific system
  parameter changed", so a receiver should "check and reload any system parameter settings" it uses. [V:
  WM_SETTINGCHANGE doc] Explorer is widely reported to broadcast it with `lParam = "TraySettings"` when a taskbar
  setting changes. [U: not on Microsoft Learn; QA Q30]
- Some browsers shrink a maximized window by 1 or 2 px on the edge where they detect an auto-hide taskbar, so the
  user can still reveal it. That edge may show a thin gap. [U] Phase 1 accepts this. See risk K9.

### 3.4 `TaskbarCreated`

- When the taskbar is created (explorer start or restart), explorer registers the message string `TaskbarCreated`
  with [`RegisterWindowMessageW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerwindowmessagew)
  and **broadcasts it to all top-level windows**. [V: [The Taskbar](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar#taskbar-creation-notification)]
  The same page documents an extra broadcast on a primary-display DPI change for the previous Windows release only;
  on Windows 11 that is [U] (risk K11), and nothing in this design depends on it.
- Message-only windows (`HWND_MESSAGE` parent) do **not** receive broadcasts. So the receiver must be a hidden
  top-level window. [V: [Message-only windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#message-only-windows)]
- If our process is elevated, User Interface Privilege Isolation (UIPI) blocks this registered message from the
  medium-integrity explorer unless the window allows it with
  [`ChangeWindowMessageFilterEx`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-changewindowmessagefilterex)
  (`MSGFLT_ALLOW`). [V] Call it always: it is harmless when not elevated.

### 3.5 What makes explorer show the taskbar again

When the taskbar is in auto-hide mode, explorer reveals it on: the Win key and Start menu, Win+T and Win+B (keyboard
focus to the taskbar or tray), a flashing taskbar button (`FlashWindowEx`), some notifications, leaving a fullscreen
app, display changes, DPI changes and explorer restart. [U: list compiled from field reports; each item is a QA case]

Whether explorer's mouse-at-edge reveal re-shows a window that we hid with `SW_HIDE` is unknown. [U] QA case Q14 checks
it, because the phase 2 dock will sit on that edge.

---

## 4. Options for hiding, and the choice

| Option | Frees work area | Holds against explorer | Explorer risk | Verdict |
| --- | --- | --- | --- | --- |
| A. Auto-hide only (`ABM_SETSTATE`) | Yes [U] | No: reveals on hover, Win key, flashes; leaves a thin reveal strip | Low if called rarely | Needed, not enough |
| B. `SW_HIDE` only (`ShowWindowAsync`) | No [U] | Partly: explorer re-shows it on triggers | Low | Not enough |
| **C. A then B, re-hide on show (chosen)** | Yes | Yes, with event-driven re-hide | Low under the rules of 5.7 | **Chosen** |
| D. `SetWindowPos` off-screen | No | No: explorer repositions it constantly | Medium (position fight) | Rejected |
| E. DWM cloak (`DwmSetWindowAttribute` + `DWMWA_CLOAK`) | No: window stays registered and `WS_VISIBLE` | Unknown | Expected to fail with access denied on another process's window [U] | Rejected |
| F. Layered/alpha on explorer's window | No | No | Changing styles on another process's window is fragile | Rejected |
| G. Write `StuckRects3` + restart explorer | Yes | No | Undocumented format, kills the user's explorer windows | Rejected |
| H. Kill or replace the explorer shell | Yes | Yes | Breaks Start, tray hosts, File Explorer | Out of scope |

Why C: auto-hide is the only documented switch that releases the reserved work area (R3). `SW_HIDE` removes the
reveal strip and the reveal animations. `ShowWindowAsync` posts the request and never blocks on explorer (R6):
"posts a show-window event to the message queue of the given window". [V: [ShowWindowAsync](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync)]
Plain [`ShowWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindow) on another
thread's window waits for that thread, which hangs us if explorer hangs. [V: implied by the ShowWindowAsync remarks]
Never use it on explorer's windows.

[DWMWINDOWATTRIBUTE](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute) for
reference on option E.

---

## 5. Mechanism

### 5.1 Finding the taskbars

Keep a small cache (a vector, typically 1 to 4 entries, scanned linearly) of known taskbar windows:
`{ hwnd, is_primary }`. Rebuild it when
it is empty, when a cached `hwnd` fails [`IsWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-iswindow),
on `TaskbarCreated`, on `WM_DISPLAYCHANGE`, and when the shell process changes.

Rebuild:

1. `shell_pid` = the process of `GetShellWindow()` via
   [`GetWindowThreadProcessId`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowthreadprocessid).
   If `GetShellWindow()` is null (explorer starting or gone), use the process of the first `Shell_TrayWnd` found and
   check its image name is `explorer.exe` with
   [`QueryFullProcessImageNameW`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-queryfullprocessimagenamew).
2. Enumerate top-level windows of class `Shell_TrayWnd`, then of class `Shell_SecondaryTrayWnd`, with
   [`FindWindowExW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-findwindowexw)`(NULL,
   prev, class, NULL)` in a loop. This is cheaper than `EnumWindows`.
3. Keep a window only if its title is empty and its process is `shell_pid`. Read the title with
   [`GetWindowTextW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowtextw): for a
   window of another process it reads the stored caption and does **not** send `WM_GETTEXT`, so it cannot block. [V:
   GetWindowTextW remarks]
4. `is_primary` = the class is `Shell_TrayWnd`.

### 5.2 Hide sweep (order of operations)

A hide sweep runs on the main thread, from the window procedure (never from inside the WinEvent callback):

1. If the fight breaker is in back-off (5.6), arm the back-off timer and stop.
2. Refresh the cache if needed (5.1). If there are no taskbars, stop. Explorer is not up yet.
3. `visible` = cached taskbars where
   [`IsWindowVisible`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-iswindowvisible) is
   true. If empty and step 5 has nothing to do (cached auto-hide on, or the policy forbids a write now), stop. This
   keeps a sweep cheap and idempotent. If empty but step 5 must write, run step 5 only.
4. If the primary taskbar's window is hung
   ([`IsHungAppWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-ishungappwindow)), skip
   steps 5 and 6, which talk to explorer synchronously.
5. **Auto-hide**: use the cached auto-hide value kept by the auto-hide check (6.7). `SHAppBarMessage` is a
   synchronous cross-process call into explorer, so the sweep never reads it itself; only the auto-hide check reads
   `ABM_GETSTATE`, at the moments listed in 6.7. If the cached value is unknown, run the auto-hide check inline first.
   If the cached value is off and the policy allows it (5.6: rate limit, attempt cap, and the re-assert delay after
   an adopted user change), send `ABM_SETSTATE` with `hWnd` = primary and `lParam` = `ABS_AUTOHIDE |
   ABS_ALWAYSONTOP`, set the self-write token and the cache to on (6.7), and request a confirm check with the next
   settle timer (5.5). Expect explorer to re-show the taskbar in response. That show is handled by the normal event
   path.
6. **Focus**: if [`GetForegroundWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getforegroundwindow)
   is one of the cached taskbars and the policy allows it (5.3), move the focus to the desktop.
7. **Hide**: `ShowWindowAsync(hwnd, SW_HIDE)` for each window in `visible`.
8. Tell the policy a hide happened (fight breaker bookkeeping), then arm the settle check (5.5).

Why this order: auto-hide first, because the state change itself re-shows the taskbar, and we want that show to
happen before our hide rather than after it. Focus before hide, because explorer keeps a focused taskbar shown. [U:
field report]

Before the first sweep of a run, the original preference must already be saved (6.1).

### 5.3 Focus handling

Explorer keeps the taskbar shown while it is the foreground window, for example after Win+T, or when focus returns to
it after the Start menu closes. [U: field report] If we hide it anyway, it comes back at once and a loop starts. So:

1. Target = `GetShellWindow()` (the desktop). If null, skip the focus move.
2. Call [`SetForegroundWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow)`(target)`.
   A background process usually lacks the right to do this, and the call can fail silently or return a misleading
   value. [V: SetForegroundWindow remarks list the conditions] Do not trust the return value: check
   `GetForegroundWindow() == target` once.
3. If that failed and the taskbar is not hung, attach our thread's input to the taskbar's thread with
   [`AttachThreadInput`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-attachthreadinput)`(our_tid,
   taskbar_tid, TRUE)`. Call `SetForegroundWindow(target)`, then detach right away (`FALSE`). Attaching shares the
   foreground state, which lets the call succeed. Keep the attached section to these two calls.
4. Never synthesize keyboard input (`SendInput` Alt-tap tricks): it can open menus in the user's window. If both
   steps fail, hide anyway and let the fight breaker handle the consequences. Log at `warn`.
5. Do not sleep or spin waiting for focus to change. The settle check (5.5) observes the result.
6. At most one focus move per `FOCUS_MOVE_MIN_INTERVAL` (default 1000 ms).

### 5.4 Triggers: where events come from

All triggers are events. There is no polling loop.

**A. WinEvent hook** ([`SetWinEventHook`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook))

- Range: `eventMin = eventMax = EVENT_OBJECT_SHOW` (0x8002). This is the narrowest possible range: one event.
  [V: [event constants](https://learn.microsoft.com/en-us/windows/win32/winauto/event-constants)] We do not need
  `EVENT_OBJECT_CREATE` (acting on create is unsafe, 3.2) nor `EVENT_OBJECT_DESTROY` (the cache is validated lazily
  with `IsWindow`).
- Flags: `WINEVENT_OUTOFCONTEXT`. The callback runs on the thread that installed the hook, which must run a message
  loop. No DLL is injected into explorer. [V: SetWinEventHook remarks;
  [out-of-context hooks](https://learn.microsoft.com/en-us/windows/win32/winauto/out-of-context-hook-functions)]
- Process filter, two modes:
  - **ShellPresent**: `idProcess = shell_pid`. Only explorer's show events wake us. The filter is assumed to apply
    before the event is queued, so other processes cause no wakeups. [U: measure in step 8 of the build plan]
  - **ShellAbsent** (explorer not running, or restarting): `idProcess = 0` with
    `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`, until a valid `Shell_TrayWnd` shows. Then switch back to
    ShellPresent: install the filtered hook first, then
    [`UnhookWinEvent`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-unhookwinevent) the
    global one.
- Callback ([`WinEventProc`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nc-winuser-wineventproc)),
  cheapest test first. It allocates nothing, makes no blocking call and never panics:
  1. `idObject != OBJID_WINDOW` or `idChild != CHILDID_SELF`: return. (Integer compares.)
  2. `hwnd` is in the cache: request a hide sweep and return, unless the event's `dwmsEventTime` is not newer than the
     tick stamped after our last hide (explorer showed it before our queued hide ran; that hide undoes it, and a real
     show in the same ~15 ms tick is caught by the settle check, 5.5).
  3. Otherwise read the class with
     [`GetClassNameW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclassnamew) into a
     stack buffer of 32 UTF-16 units and compare it with the two class names. Child windows of the taskbar fail
     here, because their classes differ (3.1). Tooltips and menus from explorer also fail here.
  4. On a class match, check that it is top-level
     ([`GetAncestor`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getancestor)`(hwnd,
     GA_PARENT) == GetDesktopWindow()`), that the title is empty, and, in ShellAbsent mode, that the owning process is
     `explorer.exe`. Then add it to the cache and request a hide sweep.
- "Request a hide sweep" = if no sweep is pending, set `pending = true` and
  [`PostMessageW`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-postmessagew)`(hidden_hwnd,
  WM_APP_HIDE_SWEEP)`. The sweep clears `pending` when it starts.
- Re-entrancy: a hook callback can be re-entered while work is in progress. [V:
  [guarding against reentrancy](https://learn.microsoft.com/en-us/windows/win32/winauto/guarding-against-reentrancy-in-hook-functions)]
  Because the callback only sets a flag and posts, and the sweep has an `in_sweep` guard (if re-entered, set `pending`
  and return), there is no re-entrancy hazard.

**B. Hidden top-level window** (never shown; `WS_POPUP`, `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, zero size, not
`HWND_MESSAGE`). It receives:

| Message | Action |
| --- | --- |
| `TaskbarCreated` (registered) | Shell restarted: rebuild the cache, re-resolve `shell_pid`, switch the hook to ShellPresent, mark the auto-hide cache unknown, request a hide sweep. Never act synchronously inside creation: the broadcast comes after the taskbar exists. [V: doc] |
| [`WM_DISPLAYCHANGE`](https://learn.microsoft.com/en-us/windows/win32/gdi/wm-displaychange) | Monitor or resolution change: rebuild the cache, request a hide sweep. |
| [`WM_SETTINGCHANGE`](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-settingchange), any `wParam` and `lParam` | Request an auto-hide check (6.7) and a hide sweep. Both are coalesced, so a burst of broadcasts (a theme change sends many) costs one check. In debug builds, log `wParam` and the `lParam` string at `debug` for QA Q30. |
| [`WM_POWERBROADCAST`](https://learn.microsoft.com/en-us/windows/win32/power/wm-powerbroadcast) with [`PBT_APMRESUMEAUTOMATIC`](https://learn.microsoft.com/en-us/windows/win32/power/pbt-apmresumeautomatic) | After resume: request a hide sweep. |
| `WM_APP_HIDE_SWEEP` (private) | Run the hide sweep. |
| `WM_APP_AUTOHIDE_CHECK` (private) | Run the auto-hide check (6.7). Same `pending` flag pattern as the sweep. |
| `WM_TIMER` | Settle check or back-off expiry: request a hide sweep (plus the confirm check after our own `ABM_SETSTATE`). Re-assert delay expiry (6.7): request an auto-hide check, then a hide sweep. |
| [`WM_QUERYENDSESSION`](https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-queryendsession) / [`WM_ENDSESSION`](https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-endsession) | See 6.5. |
| `WM_CLOSE` | Clean exit: restore, then `DestroyWindow`, then `PostQuitMessage`. Also sent by `dbb --quit`. |

**C. Process handles in the message wait.** The loop waits with
[`MsgWaitForMultipleObjectsEx`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-msgwaitformultipleobjectsex)`(handles,
INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)`, then drains messages with `PeekMessageW`. The handle list holds:

- the shell process (opened with
  [`OpenProcess`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-openprocess)`(SYNCHRONIZE)`
  right after reading `shell_pid` from a live window, so the PID cannot have been reused): when it is signaled, explorer died. Close it, clear the cache, switch
  the hook to ShellAbsent.
- the watchdog process: when it is signaled, the watchdog died. Respawn it (at most 3 times per run), log `warn`.

This is still fully event-driven: the thread sleeps in the kernel until a message or a handle arrives.

### 5.5 Coalescing, debounce and the settle check

- **Coalescing** is structural. A burst of show events is queued ahead of the single posted `WM_APP_HIDE_SWEEP`, so all
  of them collapse into one sweep. There is no fixed debounce delay, so latency stays below 1 ms after the burst is
  drained.
- **Async vs sync**: every call that changes explorer's windows is asynchronous (`ShowWindowAsync`). The only
  synchronous calls into explorer are `SHAppBarMessage` (rare: `ABM_SETSTATE` is rate-limited, `ABM_GETSTATE` runs
  only in the auto-hide check, both are skipped when explorer is hung) and the focus move (rare, rate-limited).
- **Settle check**: after a sweep that hid something, arm a one-shot
  [`SetTimer`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-settimer) at `SETTLE_DELAYS`
  = 300 ms and then 2000 ms. When it fires, run a sweep. The sweep does nothing if every taskbar is still hidden. This
  catches any re-show that produced no show event (for example a style change, or a show we missed while the hook was
  switching modes). It is armed only after we act, so an idle desktop has no timers and no wakeups.
  - Log at `info` every time a settle check finds a visible taskbar ("re-show without event"). If QA never sees this
    line on Windows 11, the settle check can be removed. Decide in build step 8.
  - The first settle timer after a sweep that sent `ABM_SETSTATE` also runs the confirm check (6.7). It is 300 ms
    after the write, so explorer has had time to apply it.

### 5.6 Fight breaker (no hide/show loops)

Pure logic in the `policy` module, driven by a monotonic clock in milliseconds (`GetTickCount64` in production, a fake
clock in tests):

| Rule | Default |
| --- | --- |
| Count sweeps that hid at least one window in a sliding window of `FIGHT_WINDOW`. Only sweeps with evidence of a re-show count: a show event since the last sweep, or a settle check that found a visible window. A sweep started by another trigger (setting broadcast, resume) can find a window visible only because explorer has not run our queued `ShowWindowAsync` yet (a slow `ABM_SETSTATE` blocks it for about 400 ms); it hides again but does not count. | 1000 ms |
| Hides inside `AUTOHIDE_GRACE` after our own `ABM_SETSTATE` returned do not count (explorer re-shows the taskbar 5 to 7 times in about 300 ms while it applies the change). The sweep still hides; the window is measured from a clock reading taken after the call, which blocks for about 400 ms. A loop that goes on after the window counts as before. One `info` line reports how many hides it absorbed. | 300 ms |
| Hides inside `LAYOUT_GRACE` after the UI's app-bar calls or a work-area change do not count either (explorer re-lays out and re-shows the taskbar, with no write of ours before). Triggers: `DBB_APPBAR_CHANGED` (the UI posts it just before `ABM_NEW`, `ABM_SETPOS`, `ABM_REMOVE`; accepted only for a window of the UI child) and `WM_SETTINGCHANGE` with `SPI_SETWORKAREA`. Each event pushes the end to `LAYOUT_GRACE` after it, at most `LAYOUT_GRACE_MAX` after the first event of the run. Starting the UI also resets the fight history and the back-off level. | 1500 ms, 6000 ms |
| If the count exceeds `FIGHT_MAX_HIDES`, enter back-off: ignore sweep requests and arm one timer. | 8 hides |
| Back-off delay starts at `BACKOFF_START` and doubles on each consecutive back-off, up to `BACKOFF_MAX`. | 250 ms to 8000 ms |
| Reset the back-off level after `CALM_PERIOD` without a hide. | 10 s |
| At most one `ABM_SETSTATE` per `AUTOHIDE_MIN_INTERVAL`. | 2000 ms |
| At most `AUTOHIDE_MAX_ATTEMPTS` consecutive unconfirmed writes per explorer instance. A write is unconfirmed when the auto-hide check after it reads off; a check that reads on after a write resets the count. At the cap, stop setting it (a policy or another tool blocks it), keep hiding the windows, log `error`. R3 is then not met; the diagnostics show why. | 3 |
| After adopting a user change to off (6.7), wait `ADOPT_REASSERT_DELAY` before setting auto-hide on again. | 3000 ms |
| At most one focus move per `FOCUS_MOVE_MIN_INTERVAL`. | 1000 ms |

Each entry into back-off is logged once at `warn` with the count and the delay. These limits mean a misbehaving
explorer costs us at most about 8 cheap sweeps per second, and costs explorer at most one app-bar state change every 2
seconds.

### 5.7 Explorer safety rules (do not break)

1. Never act on `EVENT_OBJECT_CREATE`. Act on show (or `TaskbarCreated`, which comes after creation).
2. Never call `ABM_SETSTATE` when the state already matches, and respect the rate limits in 5.6.
3. Only hide the two top-level taskbar classes. Never touch child windows of the taskbar or other explorer windows.
4. Never use synchronous `ShowWindow`, `SendMessage`, `SetParent`, `SetWindowLongPtr`, `DestroyWindow` or style
   changes on explorer's windows.
5. Never inject code into explorer (no in-context hooks, no DLLs).
6. Skip synchronous calls into explorer when its taskbar window is hung (`IsHungAppWindow`).
7. Never read or write explorer's private registry state (`StuckRects3`).
8. Never restart explorer.

### 5.8 Restore procedure

Shared by the main process, the watchdog and `dbb --restore`. It is idempotent: running it twice is safe.

1. (Main process only) Unhook the WinEvent hook and kill the timers first, so we never fight our own restore.
2. Find the taskbars fresh (5.1). Do not trust the cache.
3. Read `ABM_GETSTATE` (`current`). The value to put back is `target = restore_autohide && current` (the restore
   rule, 6.7): it also catches a user change to off that no event reported. If `current` differs from `target`,
   send `ABM_SETSTATE` to the primary taskbar with `lParam` = `ABS_ALWAYSONTOP | (target ? ABS_AUTOHIDE : 0)`.
   `ABS_ALWAYSONTOP` is always on since Windows 7, so setting it is harmless and matches the system's own state. [V:
   ABM_GETSTATE note]
4. For each taskbar that is not visible: `ShowWindowAsync(hwnd, SW_SHOWNA)`. This shows it without activating it.
   Explorer then applies its own auto-hide behaviour if the user had auto-hide on. [U: QA Q16]
5. Delete the state file (6.1). In the logoff path, do this only if step 3 was confirmed by a second
   `ABM_GETSTATE` (6.5).

---

## 6. Restore guarantees

### 6.1 The original preference and the state file

The single most important piece of data is `restore_autohide`, the auto-hide value to put back. It starts as the
user's setting before we touched it, and changes only when the user changes the setting while `dbb` runs (6.7). A
common bug in naive implementations is to restore a fixed value ("auto-hide off"), which silently changes the
preference of users who had auto-hide on. A subtler one: after a crash, the current state is the forced auto-hide, so
reading it again at the next start records the wrong "original".

State file: `%LOCALAPPDATA%\desktop-but-better\taskbar-state.txt`, UTF-8, one `key=value` per line:

```
format=1
pid=12345
pid_created=133779264000000000
restore_autohide=0
```

`pid_created` is the process creation time (`FILETIME` as u64) from
[`GetProcessTimes`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes).
It protects against PID reuse. Unknown keys are ignored (forward-compatible). Write atomically: write
`taskbar-state.txt.tmp`, then `std::fs::rename`, which uses `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING` on Windows.
[V: [std::fs::rename](https://doc.rust-lang.org/std/fs/fn.rename.html)]

Startup selection (pure function, fully unit-tested):

| State file | Meaning | `restore_autohide` to use |
| --- | --- | --- |
| Absent | Clean start | Current `ABM_GETSTATE` auto-hide bit |
| Present, its `pid` + `pid_created` is a live process | Another instance runs (the mutex should have caught it) | Exit without changes |
| Present, process gone or different creation time | Previous run ended uncleanly. Adopt it. | The restore rule: `file value && current` (6.7). If the current state is on, that is the forced state, so the file wins; if it is off, someone turned it off after the unclean exit, so off wins. Log `warn` "recovered from unclean exit". |
| Present but unparsable | Corruption (unlikely with atomic writes) | Current state. Log `error`. Documented limitation. |

Then rewrite the file with our own `pid`, `pid_created` and the chosen value. This happens **before** the first
`ABM_SETSTATE` or `SW_HIDE`.

The file is rewritten (same atomic write) every time `restore_autohide` changes while we run (6.7), before any
other action, so the watchdog, `dbb --restore` and the next start always see the current value.

### 6.2 Coverage matrix

| Scenario | Mechanism | Notes |
| --- | --- | --- |
| Normal exit (`dbb --quit`, `WM_CLOSE`) | In-process restore on the main thread (5.8) | Then the watchdog wakes, sees no state file, exits. |
| Ctrl+C, Ctrl+Break, console close (console builds) | Console control handler (6.5) | Release builds use the `windows` subsystem and have no console. |
| Panic | Panic hook logs, then abort. The watchdog restores. If the watchdog is not running, the hook restores in-process (best effort). | `panic = "abort"` in release. |
| Hard crash (access violation, stack overflow, abort) | Watchdog | No in-process code runs. |
| Kill of the main process (`taskkill /F /PID`, Task Manager "End task") | Watchdog | `TerminateProcess` runs no code in the victim. |
| Kill of the watchdog only | Main respawns it (5.4 C) | |
| Kill of both (`taskkill /F /T`, kill of the tree) | State file only: manual `dbb --restore`, or the next start adopts the file | No automatic restore. What the user sees is described in 6.6. |
| Logoff, shutdown, restart | `WM_QUERYENDSESSION` / `WM_ENDSESSION` (6.5) | Restores the auto-hide setting. Bounded to 1 s; on a timeout the state file stays and 6.6 applies. The taskbar is visible at the next logon until `dbb` runs again (accepted flash). |
| User changes auto-hide in Settings while we run | Auto-hide check adopts the new value and rewrites the state file (6.7) | Every path above then restores the new value. |
| Explorer crash or restart while we run | Nothing to restore; re-hide the new taskbar (5.4) | |
| Sleep and resume, lock and unlock | Nothing to restore; re-hide if explorer re-shows | |

### 6.3 Options weighed for crash and kill

| Option | Covers crash/kill? | Cost | Verdict |
| --- | --- | --- | --- |
| **Watchdog child process** waiting on the main process handle | Yes, except kill of the whole tree | One extra process, about 1 MB, 0 CPU (blocked in the kernel) | **Chosen** |
| Job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` ([job objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)) | No: it kills children when the job closes, and runs no cleanup | – | Not applicable. Only relevant because a parent job may kill our watchdog (see 6.4). |
| [`RegisterApplicationRestart`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-registerapplicationrestart) | No: restarts only after a crash or hang, only if the app ran at least 60 s [V], not after a kill; a restart would hide again instead of restoring | – | Rejected |
| Windows service supervisor | Survives a user kill, but session 0 cannot touch the user's desktop windows; needs admin install and elevation | High | Rejected |
| Scheduled task on process exit | No built-in trigger without security auditing | High | Rejected |
| Rely on explorer to self-heal | An explorer restart shows the taskbar again [U], but the persisted auto-hide stays forced, so R5 fails | 0 | Fallback only, not a guarantee |
| Next-start adoption of the state file | Yes, when the app runs again | 0 | **Chosen** (backstop) |
| `RunOnce` entry `dbb --restore` at the next logon | Yes, at the next logon | One registry value, visible in startup tools | Rejected by the owner (decision D5, section 13) |
| Manual `dbb --restore` | Yes | 0 | **Chosen** (documented escape hatch) |

### 6.4 Watchdog

Same executable, started as `dbb.exe --watchdog <handle>`. The argument check comes first in `main`, before any other
initialization, so the watchdog loads nothing it does not need.

Spawn (main process, after writing the state file, before the first hide):

1. [`DuplicateHandle`](https://learn.microsoft.com/en-us/windows/win32/api/handleapi/nf-handleapi-duplicatehandle) the
   current process handle with `SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION`, inheritable.
2. [`CreateProcessW`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw)
   with `bInheritHandles = TRUE` and a `STARTUPINFOEXW` whose
   [`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute)
   contains only that handle, so nothing else leaks into the child. Pass the handle value on the command line. Flags
   ([process creation flags](https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags)):
   `EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB`. If the call fails with access
   denied (the parent job forbids breakaway), retry without `CREATE_BREAKAWAY_FROM_JOB` and log `warn`: in that case
   a terminal or IDE that kills its job also kills the watchdog. Passing a handle avoids the PID-reuse race of
   `OpenProcess` by PID.
3. Keep the watchdog's process handle in the wait set (5.4 C).

Watchdog behaviour:

1. [`WaitForSingleObject`](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitforsingleobject)`(parent,
   INFINITE)`.
2. Take the single-instance mutex and hold it until the restore ends (as `--restore` does, 6.6 step 1). If another
   process holds it, a guard or `--restore` started after the parent died and owns the state file: exit without
   touching anything. If the mutex call itself fails, go on without it (a hidden taskbar is worse than the race).
   Read the state file. If it is absent, exit 0 (clean exit). If its `pid` and `pid_created` match the parent, run the
   restore procedure (5.8) with the file's `restore_autohide`, then exit. Read the file only now, after the wait,
   so a value adopted while the main process ran (6.7) is used.
3. It has no window, no hook and no timer. Optional: lower its priority (`IDLE_PRIORITY_CLASS`); it only waits.

### 6.5 Console, panic and end-session details

**Console control** ([`SetConsoleCtrlHandler`](https://learn.microsoft.com/en-us/windows/console/setconsolectrlhandler),
console builds only): the handler runs on a new system thread. [V:
[HandlerRoutine](https://learn.microsoft.com/en-us/windows/console/handlerroutine)] For `CTRL_C_EVENT`,
`CTRL_BREAK_EVENT` and `CTRL_CLOSE_EVENT` it posts `WM_CLOSE` to the hidden window, waits on a "restored" event for at
most 4000 ms, then returns `TRUE`. `CTRL_CLOSE_EVENT` gives at most about 5000 ms (`SPI_GETHUNGAPPTIMEOUT`) before
termination. Ctrl+C has no timeout. [V: HandlerRoutine timeouts] `CTRL_LOGOFF_EVENT` and `CTRL_SHUTDOWN_EVENT` reach
only services, so logoff is handled by window messages. [V: HandlerRoutine]

**Panic**: set `panic = "abort"` in the release profile. Install a panic hook with
[`std::panic::set_hook`](https://doc.rust-lang.org/std/panic/fn.set_hook.html): it runs before the abort runtime. [V:
"the hook will run with both the aborting and unwinding runtimes"] The hook writes the panic message to the log,
flushes it, and if the watchdog is not alive (an atomic flag the main thread maintains), runs the restore procedure
using only data held in atomics (`restore_autohide`, updated on every adoption) and fresh enumeration. It never takes locks. Since Rust 1.81 a
panic that unwinds out of an `extern "system"` function aborts. [V:
[Rust 1.81 release notes](https://blog.rust-lang.org/2024/09/05/Rust-1.81.0.html)] With `panic = "abort"` this is
moot, but keep the WinEvent callback panic-free anyway.

**Logoff and shutdown**:

Decision D2: at logoff we restore the user's auto-hide setting. The cost is accepted: at the next logon the taskbar
shows normally until `dbb` runs again (autostart is phase 2).

- `WM_QUERYENDSESSION`: return `TRUE` at once. Never veto. Do no work here.
- `WM_ENDSESSION` with `wParam = TRUE`: the session can end any time after we return, so finish the work before
  returning. [V: WM_ENDSESSION doc] Steps: unhook; run the app-bar part of the restore (5.8 step 3) on a short-lived
  worker thread and wait for it at most 1000 ms, because `SHAppBarMessage` is a synchronous call into an explorer that
  may itself be shutting down. Skip showing the windows (pointless at logoff), except when `lParam & ENDSESSION_CLOSEAPP`
  (a Restart Manager close; the session goes on): then show the known taskbar windows first (`ShowWindowAsync` only).
  The main loop's shutdown also shows them when it finds the restore taken by another path. If a second `ABM_GETSTATE` confirms the
  restored value, delete the state file; otherwise leave it (6.6 then applies at the next run). Then exit.
- `WM_ENDSESSION` with `wParam = FALSE` (the logoff was cancelled): do nothing.
- Background: apps get about 5 s at shutdown before Windows offers to close them. [V:
  [shutdown changes for Windows Vista](https://learn.microsoft.com/en-us/windows/win32/shutdown/shutdown-changes-for-windows-vista)]

### 6.6 Manual recovery, and what the user sees if both processes die

There is no logon backstop (decision D5: no `RunOnce`). If the main process and the watchdog both die without
restoring (kill of the process tree, a crash of both, or a logoff restore that timed out), only the state file
remains. What the user experiences:

- The taskbar stays hidden: nothing restores it, and `SW_HIDE` lasts until explorer shows it again.
- The Win key and the Start menu still work. Explorer re-shows the taskbar on its own triggers (Win key, Win+T, a
  flashing button, explorer restart, signing out and in) [U: 3.5]. Nothing hides it again, so from then on it behaves
  as an **auto-hide** taskbar, even if the user had auto-hide off: the forced setting is persisted [U: K7].
- Maximized windows keep the full screen, because auto-hide reserves no work area.
- This lasts until the user does one of these: runs `dbb --restore` (puts back the saved value and shows the
  taskbar); starts `dbb` again (it adopts the state file, 6.1, and restores the saved value when it quits); or
  changes the setting in Windows Settings by hand.

`dbb --restore`:

1. If the single-instance mutex exists (check with `OpenMutexW`; do not create it), an instance runs: exit 0. That
   instance owns the state. (Implementation: `--restore` holds the mutex for the whole run, so no guard starts
   meanwhile. It also holds a second mutex, `Local\desktop-but-better.dbb.restore`, so a refused second `--restore` or
   guard start says "a restore is in progress; try again in a moment". Exit codes of `--restore`: 3 a guard runs, 4
   another restore runs.)
2. Else, if the state file exists: if a valid `Shell_TrayWnd` exists, restore at once. Otherwise (explorer still
   starting or restarting) wait for one with the global show hook plus `TaskbarCreated`, with a 30 s timeout; this
   is a bounded event wait, not a poll. Run the restore procedure (5.8) with the file's value and the restore rule,
   then exit.
3. Else (no state file): show any hidden taskbar with `SW_SHOWNA` and leave the auto-hide setting alone. We do not
   know the original, so we do not guess.

### 6.7 Adopting a change the user makes in Settings (decision D3)

If the user changes the taskbar auto-hide setting while `dbb` runs, the new value becomes `restore_autohide`, is
written to the state file at once, and every restore path (5.8, watchdog, panic hook, logoff, `--restore`, next
start) uses it.

What the user sees: while `dbb` runs, Settings shows auto-hide on, because `dbb` holds it on (R3). Turning it off
records "restore off"; `ADOPT_REASSERT_DELAY` (3 s) later `dbb` turns auto-hide on again, so the work area is full
again [U: whether the Settings switch flips back on screen; QA Q27]. A change to on is only visible while the state
is off, so to record "restore on" the user turns it off and back on within those 3 s. This is the documented phase 1
behaviour; the phase 2 GUI can offer a direct setting.

**Signals considered**

| Signal | Facts | Verdict |
| --- | --- | --- |
| `WM_SETTINGCHANGE` on our hidden top-level window | Sent to all top-level windows; `lParam` is only a hint, receivers should re-read what they use [V: WM_SETTINGCHANGE]. Explorer is reported to send `lParam = "TraySettings"` on a taskbar setting change [U: Q30], and `SPI_SETWORKAREA` when the work area changes, which turning auto-hide off does [U: Q30]. No extra handle, thread or wakeup: we already receive it. | **Chosen**, as a trigger only. We never trust its parameters; we re-read the state. |
| `ABN_STATECHANGE` | The documented notification for this state change [V: ABN_STATECHANGE, The Taskbar]. It goes only to registered app bars, so our hidden window would have to call `ABM_NEW`, then `ABM_REMOVE` on every exit path [V: Application desktop toolbars] and honour `ABN_FULLSCREENAPP` z-order duties [V]. A crash would leave a stale registration [U]. Whether the Windows 11 Settings toggle sends it is [U]. | Contingency only (risk K13) |
| `RegNotifyChangeKeyValue` on `StuckRects3` | The API is one-shot with an event, re-armed after each signal [V: RegNotifyChangeKeyValue], and its event fits our wait set. But the key is explorer's undocumented private state (rule 5.7.7), explorer also writes it for position and size, and when it writes is [U]. | Rejected |
| Reading `ABM_GETSTATE` on a timer or on every show event | Polling is forbidden (R8); a read per show event adds a synchronous call to every Win key press. | Rejected |

**Design: trigger, then compare with an expected-state token**

1. Triggers. Each posts `WM_APP_AUTOHIDE_CHECK` (coalesced by a `pending` flag): any `WM_SETTINGCHANGE`; the first
   sweep after start or after `TaskbarCreated` (cache unknown); the confirm 300 ms after our own `ABM_SETSTATE`
   (5.5); the expiry of the `ADOPT_REASSERT_DELAY` timer.
2. The check, on the main thread: if there is no taskbar or the primary one is hung (`IsHungAppWindow`), keep the
   cache and wait for the next trigger. Otherwise read `ABM_GETSTATE` (`current`) and pass it to the pure
   `AutohideTracker::observe(current, now)` in `policy`.
3. Self-write guard. The tracker keeps `last_seen: Option<bool>`, the last value we read **or wrote**. Right after
   each `ABM_SETSTATE`, `last_seen` is set to the written value: that is the expected-state token.
   - `last_seen` is `None` (first read): store `current`, adopt nothing.
   - `current == last_seen`: no change, or our own write landed. Nothing to do.
   - `current != last_seen`: someone else changed it, the user through Settings in practice. Store `current`. If it
     differs from `restore_autohide`: set `restore_autohide = current`, rewrite the state file (6.1), update the
     atomic, log `info` "adopted auto-hide change: on|off". Then, if `current` is off, arm the one-shot
     `ADOPT_REASSERT_DELAY` timer; if it is on, cancel that timer.
   - Attempt accounting (5.6): a check that confirms a write (reads on) resets the count; one that reads off counts
     an unconfirmed attempt.
4. Why our own writes can never be adopted by mistake: `dbb` writes only "on", and only when `last_seen` is off. At
   that moment `restore_autohide` is off too, because every path that sets `last_seen` to off also sets
   `restore_autohide` to off (start-up selection, adoption). So a read that still sees off after our write (not yet
   applied [U: whether `ABM_GETSTATE` reflects `ABM_SETSTATE` as soon as it returns], or reverted by a policy) can only
   re-adopt off, which changes nothing. No timing window or event attribution is needed. Unit-tested.
5. Restore rule, for events we missed: every restore path puts back `restore_autohide && current`. While `dbb` holds
   auto-hide on, the only change a user can make is to off; if no trigger reported it, the state is still off at
   restore time and off wins. The same rule makes the next start safe after an unclean exit (6.1).
6. Cost: no thread, no handle and no timer while idle. One `ABM_GETSTATE` per burst of `WM_SETTINGCHANGE`
   broadcasts, which are rare (QA Q30 counts them). The re-assert timer exists only for 3 s after an adoption.
7. Another program or a Group Policy refresh that changes the setting is indistinguishable from the user, and is
   adopted the same way. That is acceptable: it is what the user's session now says. A policy that keeps reverting is
   stopped by the attempt cap (5.6).

---

## 7. Process model, elevation and UIPI

Recommendation: **one non-elevated user process plus its watchdog. No service, no elevation, no UAC prompt.**

- Explorer runs at medium integrity. A medium-integrity process may post to and query explorer's windows and call
  `SHAppBarMessage`. UIPI only blocks lower-to-higher integrity. [V:
  [Mandatory Integrity Control](https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control);
  [ChangeWindowMessageFilterEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-changewindowmessagefilterex)]
- An elevated process would lose the `TaskbarCreated` broadcast unless it adds a filter (3.4), would need a UAC
  prompt or a scheduled task with highest privileges, and gains nothing for hiding the taskbar.
- A separate supervising process earns its place in two cases: when the UI process is heavy and may crash (then the
  taskbar should not flash during the UI's restart), and when it needs privileges the UI lacks. Phase 1 has no UI, so
  the hider is the main process. Phase 2 can keep this binary as the long-lived "core" that supervises the GUI
  process; see 9.5.
- Single instance per session: a named mutex in the `Local\` namespace
  ([CreateMutexW](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-createmutexw),
  [kernel object namespaces](https://learn.microsoft.com/en-us/windows/win32/termserv/kernel-object-namespaces)),
  name `Local\desktop-but-better.dbb`. A second plain start exits with a message.
- The hidden window's class name is `DesktopButBetter.Dbb`. `dbb --quit` finds it with
  `FindWindowW(class, NULL)` and posts `WM_CLOSE`.
- If a user starts `dbb` elevated anyway: it still works, thanks to the message filter. Log `warn`.

---

## 8. Performance

### 8.1 Targets and how to measure them

| Metric | Target | Method | Pass threshold |
| --- | --- | --- | --- |
| Idle CPU (taskbar hidden, desktop idle) | about 0% | [Process Explorer](https://learn.microsoft.com/en-us/sysinternals/downloads/process-explorer): columns CPU Time, Context Switch Delta, Cycles Delta, over 10 min with no input. Cross-check with a 60 s [WPR](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/windows-performance-recorder) CPU trace in WPA, CPU Usage (Precise). | CPU time grows by under 10 ms in 10 min; context switch delta is 0 for most samples; WPA shows no periodic wakeups. |
| Idle threads | 1 main thread | Process Explorer, Threads tab | No threads of ours except main. Ignore loader and thread-pool threads that Windows creates at startup and retires. |
| Per-event cost | under 50 µs CPU per show event handled; under 2 ms from callback to `ShowWindowAsync` | Debug build: `QueryPerformanceCounter` at callback entry and after the last `ShowWindowAsync`, logged at `trace`. Release: WPA CPU per event during the stress test below. | p99 under 2 ms |
| Activity cost | under 0.1% CPU averaged | Stress: open and close Start with the Win key 100 times, toggle Win+T 50 times, restart explorer 5 times; Process Explorer CPU Time delta | Total CPU time delta under 200 ms |
| Private memory (main) | under 3 MB | Process Explorer Private Bytes, or `Get-Process dbb` `PrivateMemorySize64` | under 3 MB after start and after 1 h |
| Private memory (watchdog) | under 1.5 MB | same | under 1.5 MB |
| Leaks | none | Private bytes and handle count after the stress test and after 10 explorer restarts | Growth under 64 KB and under 5 handles |
| Startup | under 30 ms to the first hide sweep (warm) | Log the time since process creation (`GetProcessTimes`) when the first sweep ends | under 30 ms warm, under 150 ms cold |
| Binary size | under 512 KB (stretch: under 300 KB) | `(Get-Item target\release\dbb.exe).Length` | under 512 KB |
| Explorer health | no crash, no CPU loop | Event Viewer, Application log: no Event ID 1000 or 1002 for `explorer.exe` during QA; explorer CPU in Process Explorer not above its baseline during the stress test | 0 crashes |
| Event volume | measure ShellPresent vs ShellAbsent hook | Count callback invocations per minute in a debug build during normal use | Informational: decides whether the process filter is worth its complexity |

Tools to watch WinEvents during debugging:
[Accessible Event Watcher (AccEvent)](https://learn.microsoft.com/en-us/windows/win32/winauto/accessible-event-watcher)
from the Windows SDK, and Spy++ from Visual Studio.

### 8.2 Build and dependencies

- Dependencies: the [`windows`](https://crates.io/crates/windows) crate and [`log`](https://crates.io/crates/log).
  Nothing else in phase 1: no async runtime, no serde (the state file is hand-parsed), no CLI framework (four flags),
  no logging framework.
  - `windows` rather than `windows-sys`: phase 2 needs COM and WinRT (DirectComposition, Windows.UI.Composition), which
    only `windows` wraps. Using one crate in both phases avoids two bindings. Size impact after LTO is expected to be
    small. [U: measure in build step 1]
  - `windows` features, minimal set (adjust to what the compiler asks for): `Win32_Foundation`,
    `Win32_UI_WindowsAndMessaging`, `Win32_UI_Accessibility`, `Win32_UI_Shell`, `Win32_System_Threading`,
    `Win32_System_LibraryLoader`, `Win32_System_Console`, `Win32_Security`, `Win32_System_SystemInformation` and
    `Wdk_System_SystemServices` (for the build check, section 14), `Win32_Graphics_Gdi` (for `GetMonitorInfoW` in
    `--diag`). Phase 1 writes no registry value.
  - `log` with the `release_max_level_info` feature, so `debug` and `trace` calls compile to nothing in release. [V:
    [log compile-time filters](https://docs.rs/log/latest/log/#compile-time-filters)]
- Release profile ([Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)): `opt-level = 3`
  (compare with `"s"` in build step 8 and keep the smaller one if speed is equal), `lto = "fat"`,
  `codegen-units = 1`, `panic = "abort"`, `strip = "symbols"`, `debug = false`.
- Release builds use `#![windows_subsystem = "windows"]` (no console window). Debug builds keep the console, for logs
  and Ctrl+C.
- No application manifest is needed in phase 1: the default is `asInvoker`, and there is no UI to make DPI-aware.
  Phase 2 adds a manifest with per-monitor-v2 DPI awareness.

---

## 9. Architecture

### 9.1 Layout

```
desktop-but-better/
  Cargo.toml                   workspace
  crates/
    dbb-taskbar/               library: everything about hiding and restoring
      src/lib.rs               public API (9.5)
      src/policy.rs            PURE: sweep requests, settle schedule, fight breaker, rate limits,
                               AutohideTracker (6.7)
      src/state.rs             PURE: state-file model, parse/serialize, startup selection and
                               restore rule (6.1, 6.7), build floor check (14)
      src/sweep.rs             glue: runs a hide sweep, an auto-hide check or a restore through the
                               Shell trait
      src/events.rs            PURE: message decoding, deferred-event set, timer deadlines, hook mode
      src/reactor.rs           glue: maps events to Guard calls, owns the timer deadlines (event loop brain)
      src/os/mod.rs            the Shell trait (the thin OS boundary)
      src/os/windows/          #[cfg(windows)]: taskbar discovery, app-bar, show/hide, focus,
                               hook, hidden window, message loop, process handles, build number
    dbb/                       binary
      src/main.rs              argument dispatch, single instance, logger, panic hook, ctrl handler
      src/watchdog.rs          --watchdog
      src/diag.rs              --diag
      src/logger.rs            minimal file logger implementing log::Log
```

Rules: only `src/os/windows/` uses `unsafe` and the `windows` crate. `policy`, `state` and `sweep` compile and test on
any OS. No `unwrap()` or `expect()` outside tests and outside provably infallible cases, which carry a comment.

### 9.2 The OS boundary

The `Shell` trait is the only way logic reaches the OS. Sketch:

```rust
pub trait Shell {
    fn taskbars(&mut self) -> &[Taskbar];          // cached; refreshed when stale (5.1)
    fn invalidate(&mut self);                      // force a rebuild on next call
    fn is_visible(&self, t: &Taskbar) -> bool;
    fn is_hung(&self, t: &Taskbar) -> bool;
    fn autohide(&self) -> Option<bool>;            // None if no taskbar
    fn set_autohide(&self, on: bool) -> Result<()>;
    fn hide_async(&self, t: &Taskbar) -> Result<()>;
    fn show_async(&self, t: &Taskbar) -> Result<()>;
    fn taskbar_is_foreground(&self) -> bool;
    fn move_focus_to_desktop(&self) -> Result<()>;
}
```

`sweep.rs` implements the hide sweep (5.2), the auto-hide check (6.7) and the restore procedure (5.8) on top of
`Shell` and `Policy`. Tests use a `FakeShell` that records calls and lets a test change the auto-hide state "behind
our back" to simulate the user.

### 9.3 Threading model

- **Main thread**: creates the hidden window, installs the hook, runs the `MsgWaitForMultipleObjectsEx` loop, runs
  every sweep and auto-hide check, and writes the state file. All mutable state lives in a thread-local context owned
  by this thread, so there are no locks.
- **Shared with other threads**: only atomics. `restore_autohide` (`AtomicU8`, stored after each adoption is
  persisted), `watchdog_alive` (`AtomicBool`) and
  `restored` (`AtomicBool`, compare-and-swap so only one restore path runs per process). The console handler thread
  and the panic hook read these.
- **Transient threads**: the end-session app-bar worker (6.5). The system creates the console control thread.

### 9.4 Errors and logging

- One OS-agnostic `Error` enum: `Os { code: i32, op: &'static str }` (the Windows layer converts
  `windows::core::Error` into it, keeping the HRESULT and the failing call's name), `Io(std::io::Error)`,
  `StateFile(String)`. A window that vanished between two calls is expected: log it at `debug` and continue.
- Logger: append to `%LOCALAPPDATA%\desktop-but-better\logs\dbb.log`. At 1 MB, rename it to `dbb.log.old` and start
  a new file. Buffered writes, flushed on `warn` and above and at exit. In debug builds, also write to stderr. The
  level comes from the `DBB_LOG` environment variable (default `info`).
- No logging inside the WinEvent callback except at `trace`, which is compiled out of release builds.
- Log lines worth having at `info`: start (version, Windows build, original state, adopted or fresh), each mode switch
  (ShellPresent or ShellAbsent), each `ABM_SETSTATE`, each adopted auto-hide change (6.7), each focus move, each
  "re-show without event", each back-off, each restore and its result.

### 9.5 Testability and the phase 2 seam

Unit tests (no GUI; `cargo test` on any machine):

- `state`: parse and serialize round trip; unknown keys ignored; corrupt input; every row of the startup selection
  table in 6.1, including PID reuse (same pid, different creation time) and both current values for a stale file;
  the restore rule (all four input pairs); the build floor check (section 14).
- `policy`: one sweep per burst; settle schedule (300 ms, then 2000 ms, then nothing); fight breaker thresholds,
  back-off doubling, cap and calm reset; auto-hide rate limit and the consecutive-attempt cap per explorer instance;
  focus rate limit. `AutohideTracker`: first read adopts nothing; a read equal to the token adopts nothing; an
  external off adopts off and arms the 3 s re-assert delay; an external on within the delay adopts on and cancels it;
  a stale off read right after our own write never changes `restore_autohide` (the invariant of 6.7 step 4, checked
  over generated sequences of reads and writes).
- `sweep` with `FakeShell`: auto-hide is set before any hide; focus moves before hide; nothing happens when nothing is
  visible; `ABM_SETSTATE` is skipped when the state already matches and during the re-assert delay; `ABM_GETSTATE` is
  read only by the auto-hide check, at the triggers listed in 6.7; an adoption rewrites the state file before any
  `ABM_SETSTATE`; a hung taskbar skips synchronous calls; restore applies the restore rule (all input pairs), shows
  only hidden windows, and is idempotent.

Everything that needs a real desktop (events, explorer, focus, monitors, logoff) is manual QA (section 12). Do not
write automated tests that create windows or depend on the desktop.

Seam for phase 2: `dbb-taskbar` exposes

```rust
pub struct Config { /* timings from 5.5 and 5.6, paths */ }
pub fn run_on_current_thread(cfg: Config) -> Result<()>;     // phase 1 main uses this
pub fn spawn(cfg: Config) -> Result<GuardHandle>;            // own thread with its own loop
impl GuardHandle { pub fn stop(self) -> Result<()>; }        // posts WM_CLOSE, joins; restores
pub fn restore_from_state_file() -> Result<RestoreOutcome>;  // --restore and the watchdog
```

So phase 2 can either host the guard on a dedicated thread inside the GUI process, or keep `dbb.exe` as a separate
core process that supervises the GUI. That choice belongs to phase 2. The second option avoids a taskbar flash when
the GUI crashes.

---

## 10. Command line and files

| Command | Behaviour |
| --- | --- |
| `dbb` | Run: hide and keep hidden until asked to quit. Below the build floor (section 14): log `error`, change nothing, exit code 2. |
| `dbb --quit` | Ask the running instance to restore and exit. Exit code 0 if one was running. |
| `dbb --restore` | Recovery (6.6). Safe to run any time. |
| `dbb --diag` | Print: Windows build and whether it meets the floor (section 14); each taskbar (hwnd, class, title, pid, tid, visible); the shell pid; `ABM_GETSTATE`; per monitor, `rcMonitor` and `rcWork`; the foreground window; the state file content; whether an instance runs. Read-only. Works on any build. |
| `dbb --watchdog <h>` | Internal. |
| `dbb --debug-panic`, `dbb --debug-crash` | Debug builds only (`cfg(debug_assertions)`): panic or crash with an access violation 5 s after the first hide, for QA of the restore guarantees. |

Files: `%LOCALAPPDATA%\desktop-but-better\taskbar-state.txt`, `...\logs\dbb.log`, `...\logs\dbb.log.old`.
Registry: phase 1 writes nothing (no `RunOnce`, decision D5; no autostart, decision D6).

---

## 11. Build plan

Each step is one coding brief. Do them in order.

| # | Step | Done when |
| --- | --- | --- |
| 1 | Workspace, crates `dbb` and `dbb-taskbar`, release profile, `windows` and `log` deps, logger, argument dispatch with stubs. | `cargo check` and `cargo test` pass; release binary size recorded. |
| 2 | `state` module (6.1, 6.7 restore rule, section 14 build floor) with unit tests. | All startup-selection rows, the four restore-rule pairs and the floor check covered by tests. |
| 3 | `policy` module (5.5, 5.6) and `AutohideTracker` (6.7) with a fake clock and unit tests. | Tests for coalescing, settle, fight breaker, rate limits, attempt cap, adoption and the self-write invariant pass. |
| 4 | `os::windows` discovery, build number and `--diag` (5.1, section 10, section 14). | `--diag` output matches reality on 1 and 2 monitors (compare with Spy++); the build matches `winver`. |
| 5 | `sweep` + `Shell` impl: hide sweep, auto-hide check and restore; `FakeShell` tests; state-file write before the first change and `--restore` from the file (6.1, 6.6). A temporary dev flag writes the state file, runs one sweep and exits. | Unit tests pass; manual: one sweep hides both taskbars and `--diag` shows `rcWork == rcMonitor`; `--restore` puts back the original auto-hide value and shows the taskbars. |
| 6 | Event loop: hidden window, `TaskbarCreated` + message filter, `WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE` (auto-hide check), `WM_POWERBROADCAST`, hook modes, shell-process wait, settle and confirm timers, back-off timer, re-assert delay timer. | QA Q1 to Q15 and Q27, Q29, Q30 pass; idle CPU target met. |
| 7 | Guarantees: build floor refusal, single instance, `--quit`, state-file writes (start and every adoption), watchdog spawn and respawn, ctrl handler, panic hook, end-session handling, `--restore`, debug fault flags. | QA Q16 to Q26, Q31 and Q32 pass. |
| 8 | Performance pass: measure every row of 8.1; try `opt-level = "s"`; decide whether the settle check and the process filter stay (keep them unless data says otherwise). | Every target met or a written exception approved by the owner. |
| 9 | Full QA run on Windows 11 26300, plus Q1, Q4, Q8, Q16, Q25, Q27 and Q30 on a 26100 machine or VM (the floor); record results in `docs/qa/phase1-results.md`. If Q30 shows no trigger for a Settings toggle, apply the K13 contingency first. | All QA rows pass or have a filed issue. |

---

## 12. Acceptance checks (manual QA)

Setup: two monitors if possible, "show taskbar on all displays" on. Run the release build. Before each case, `dbb
--diag` should show every taskbar `visible=false`, auto-hide on, and `rcWork == rcMonitor` on every monitor. Watch the
log. After the whole run, check Event Viewer for explorer crashes.

| # | Scenario | Steps | Expected |
| --- | --- | --- | --- |
| Q1 | Start | Run `dbb` with auto-hide off. | Both taskbars vanish within one frame or two; no flicker loop; work area is full on every monitor. |
| Q2 | Maximized window | Maximize a window on each monitor. | It covers the whole monitor (a 1 or 2 px gap at the bottom in some browsers is a known limitation, K9). |
| Q3 | Work area | `dbb --diag`. | `rcWork == rcMonitor` for every monitor. |
| Q4 | Win key / Start | Press Win, wait, press Esc. Repeat 20 times quickly. | Start opens and closes normally; the taskbar never stays visible; at most a brief flash; no back-off in the log under normal speed. |
| Q5 | Win+T, Win+B | Press each. | Taskbar stays hidden; focus ends on the desktop or the previous window; no loop. |
| Q6 | Flashing button | Make an app flash its taskbar button (for example a chat message to a background chat app). | Taskbar stays hidden (or flashes once and hides). |
| Q7 | Notifications | Trigger a toast notification. | The toast shows; the taskbar stays hidden. |
| Q8 | Explorer restart | `taskkill /f /im explorer.exe`, then run `explorer.exe`. | Log shows ShellAbsent, then ShellPresent; the new taskbars are hidden within about 1 s; the work area is full. |
| Q9 | Monitor unplug / replug | Unplug the secondary monitor, wait, replug it. | No error; the new secondary taskbar is hidden at once. |
| Q10 | DPI change | Change the primary monitor's scale (100% to 125%) and back. | Taskbars stay hidden. |
| Q11 | Resolution change | Change resolution and back. | Taskbars stay hidden; work area full. |
| Q12 | Fullscreen game | Enter and leave a fullscreen game (exclusive and borderless), and a fullscreen browser video. | Taskbar stays hidden after exit. |
| Q13 | Sleep / resume | Sleep, wake. Also lock and unlock. | Taskbar stays hidden. |
| Q14 | Mouse at edge | Hold the cursor on the bottom edge of each monitor for 5 s. | No flicker; no back-off loop in the log. (Records whether explorer re-shows a hidden auto-hide taskbar on hover.) |
| Q15 | Explorer hang | Suspend `explorer.exe` with Process Explorer for 10 s, trigger a show (Win key), resume. | `dbb` never hangs (`--diag` from another console answers); after resume, the taskbar is hidden. |
| Q16 | Original auto-hide ON | Turn auto-hide on in Settings, run `dbb`, then `dbb --quit`. | Auto-hide is still on afterwards, and the taskbar behaves as auto-hide. |
| Q17 | Original auto-hide OFF | Same with auto-hide off. | Auto-hide off; taskbar visible; work area reserved again. |
| Q18 | Normal quit | `dbb --quit`. | Restored within 1 s; state file gone; watchdog exited; no registry value written (check with `reg query HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce`). |
| Q19 | Ctrl+C / console close | Debug build in a console: Ctrl+C. Again: close the console window. | Restored both times. |
| Q20 | Panic | Debug build with `--debug-panic`. | Panic logged; restored (by the watchdog); state file gone. |
| Q21 | Hard crash | Debug build with `--debug-crash`. | Restored by the watchdog within 1 s. |
| Q22 | Kill -9 | `taskkill /F /PID <dbb main pid>`. | Restored by the watchdog within 1 s. |
| Q23 | Kill watchdog only | `taskkill /F /PID <watchdog pid>`. | Main logs and respawns it; still hidden. Then Q22 still restores. |
| Q24 | Kill both | Start with auto-hide off. `taskkill /F /T /PID <main pid>` (kills both). Observe for 1 min, press Win once. Then (a) run `dbb --restore`; separately, repeat the kill and (b) run `dbb` again and `dbb --quit`; separately, repeat the kill and (c) log off and on without running `dbb`. | Before recovery: matches 6.6 (taskbar hidden until explorer re-shows it, then it behaves as auto-hide; state file present). (a) Auto-hide off again, taskbar visible, state file gone. (b) The new run logs "recovered from unclean exit" and its quit restores auto-hide off. (c) Taskbar visible at logon in auto-hide mode (documented, K7); then (a) still fixes it. |
| Q25 | Logoff / shutdown | Log off while hidden; log back on (`dbb` does not start: autostart is phase 2). Repeat with a restart, and once with auto-hide on before starting `dbb`. | The taskbar is visible at logon with the original auto-hide preference (the accepted flash, D2); the log shows the end-session restore; state file gone; no "app is preventing shutdown" screen. |
| Q26 | Second instance | Run `dbb` twice. | The second exits with a message; nothing breaks. |
| Q27 | Adopt a change to off | Turn auto-hide on in Settings, run `dbb`, keep Settings open. Turn auto-hide off in Settings. Read the state file at once. After 5 s, `dbb --diag`. Then `dbb --quit`. | Log: "adopted auto-hide change: off". State file shows `restore_autohide=0` within 1 s of the toggle. After about 3 s: auto-hide on again, taskbars hidden, `rcWork == rcMonitor`. After quit: auto-hide off, taskbar visible. Record whether the Settings switch flips back to on by itself. |
| Q28 | Idle soak | Leave it hidden 1 h, then measure per 8.1. | All 8.1 targets met. |
| Q29 | Adopt a change to on | Auto-hide off, run `dbb`. In Settings turn auto-hide off, then on again within 3 s. `dbb --quit`. | Log shows two adoptions (off, then on); state file shows `restore_autohide=1`; no `ABM_SETSTATE` after the second toggle; after quit, auto-hide on. |
| Q30 | Which signal a Settings toggle sends | Debug build with `DBB_LOG=debug`. Toggle auto-hide in Settings 5 times. Separately run `dbb` alone for 10 min of normal use. | Each toggle logs at least one `WM_SETTINGCHANGE` (record `wParam` and the `lParam` string: expected `TraySettings` and/or `SPI_SETWORKAREA`) followed by one auto-hide check. Record the count of checks in 10 min of normal use (expected: a handful). If a toggle logs no trigger, apply the K13 contingency. Our own `ABM_SETSTATE` never logs an adoption. |
| Q31 | Adopt, then crash or kill | Auto-hide on, run `dbb`, turn it off in Settings (Q27), wait 5 s. Then `taskkill /F /PID <main pid>`. Repeat with a kill of both followed by `dbb --restore`. | The watchdog restores auto-hide **off**. After kill-both, `dbb --restore` restores off. |
| Q32 | Build floor | Run `dbb --diag`, compare with `winver`. If a machine below build 26100 is available, run `dbb` there. | The build matches. Below the floor, `dbb` exits with code 2 and changes nothing; `--diag` and `--restore` still work. |

---

## 13. Decisions and risks

### Decisions

The owner decided every product question on 2026-12-04. They are final; do not reopen them in a coding brief.

| # | Decision | Date | Effect on this spec |
| --- | --- | --- | --- |
| D1 | Windows 11 only. Windows 10 is out of scope. | 2026-12-04 | Floor build 26100 with a start-up check (section 14). Windows 10 paths, fallbacks and QA removed. QA on 26300 plus a floor subset on 26100 (build step 9). |
| D2 | At logoff and shutdown, restore the user's auto-hide setting. Accept the brief taskbar flash at the next logon. | 2026-12-04 | 6.5 end-session handling; coverage matrix 6.2; QA Q25. |
| D3 | If the user changes auto-hide in Settings while `dbb` runs, adopt the new value as the one to restore. | 2026-12-04 | New 6.7 (event-driven detection, self-write guard, restore rule); `restore_autohide` replaces `original_autohide`; state file rewritten on each adoption; QA Q27, Q29, Q30, Q31. |
| D4 | Keep the watchdog: a tiny same-exe `--watchdog` process. | 2026-12-04 | 6.4 unchanged; it reads the state file after the main process dies, so it uses adopted values. |
| D5 | No `RunOnce` backstop. | 2026-12-04 | Removed from 5.8, 6.1, 6.2, 6.3, 6.5, 10 and QA. Kill-both recovery is the state file plus `dbb --restore` or the next start (6.6); the user experience is stated there. Phase 1 writes no registry value. |
| D6 | Autostart at logon is deferred to phase 2. | 2026-12-04 | Non-goal in section 2. |
| D7 | Names: binary `dbb`; crates `dbb` (binary) and `dbb-taskbar` (library); mutex `Local\desktop-but-better.dbb`; window class `DesktopButBetter.Dbb`; data folder `%LOCALAPPDATA%\desktop-but-better\`. | 2026-12-04 | Header, 7, 9.1, 9.5, 10. |
| D8 | No synthetic input (`SendInput`) for the focus move. This was the spec's recommendation and was not reopened. | 2026-12-04 | 5.3 step 4. |

Glass rendering for phase 2 is decided in `glass-rendering-options.md` (same date).

### Risks (technical, verified by QA)

| # | Risk | Status | Mitigation |
| --- | --- | --- | --- |
| K1 | Future Windows 11 builds may rename or restructure the taskbar windows, for example a new WinUI-based taskbar. | [U] | If no `Shell_TrayWnd` is found while explorer runs, do nothing and log `error`. Never thrash. `--diag` shows what exists. |
| K2 | Explorer may re-show a hidden taskbar without any show event (cloaking, a style change). | [U] | Settle check (5.5) and its `info` log; QA watches for it. If it shows up, consider adding `EVENT_OBJECT_UNCLOAKED` (0x8018) as a second one-event hook. |
| K3 | `ABM_SETSTATE` crash paths in some builds (reported on an earlier Windows release). | [U] | Act only on show; only when the state differs; rate limit and attempt cap. |
| K4 | Explorer's mouse-at-edge reveal re-shows a hidden taskbar, which would flicker under the phase 2 dock. | [U] | QA Q14. If it happens, the phase 2 dock may need to register its own app bar on that edge; study before phase 2. |
| K5 | The focus move fails on some builds (foreground lock). | [U] | Two documented methods; no synthetic input; the fight breaker caps any loop. QA Q4 and Q5. |
| K6 | Whether the WinEvent process filter really avoids wakeups. | [U] | Measured in build step 8; fall back to a global hook with a cheap filter if the gain is nil. |
| K7 | `ABM_SETSTATE` persistence: if it persists, a kill of both processes leaves the user's preference changed until 6.6 recovery; if not, an explorer restart puts it back by itself. | [U] | State file, next-start adoption and `dbb --restore`; QA Q24 (c) records which. The restore rule (6.7) is correct either way. |
| K8 | `DWMWA_CLOAK` on another process's window is expected to be refused. | [U] | Not used. |
| K9 | Browsers shrink maximized windows by 1 or 2 px on an auto-hide taskbar edge. | [U] | Accept in phase 1. Phase 2 can register its own app bar if needed. |
| K10 | A parent job without breakaway rights kills the watchdog together with the main process (some terminals and IDEs). | [U] | Breakaway attempt, then the 6.6 recovery (state file, next start, `dbb --restore`). Release users start from Explorer, which does not use such a job. [U] |
| K11 | `TaskbarCreated` on a primary-display DPI change is documented only for the previous Windows release; Windows 11 behaviour is unknown. | [U] | `WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE` and show events cover it too. |
| K12 | Group Policy or kiosk settings can lock the auto-hide setting. | [U] | Attempt cap, `error` log, keep hiding the windows. The adopted value matches the policy, so restore is correct. |
| K13 | The Windows 11 Settings toggle may send no `WM_SETTINGCHANGE` (neither `TraySettings` nor `SPI_SETWORKAREA`), so an adoption is missed. | [U] | QA Q30. A missed change to off is still caught at restore time by the restore rule, unless a later `ABM_SETSTATE` overwrote it. Contingency (spec amendment, not built by default): register the hidden window as an app bar with `ABM_NEW` and no `ABM_SETPOS`, treat `ABN_STATECHANGE` as a fourth trigger, send `ABM_REMOVE` on every exit path. |
| K14 | `ABM_GETSTATE` may not reflect an `ABM_SETSTATE` the moment it returns. | [U] | Harmless by the 6.7 step 4 invariant; the confirm check waits 300 ms anyway. |
| K15 | Windows 11's "hide the taskbar when using your device as a tablet" may change what `ABM_GETSTATE` reports on a posture change, which 6.7 would adopt as a user change. | [U] | On a convertible device, add a posture switch to Q27; if it happens, ignore checks while `SM_CONVERTIBLESLATEMODE` reports tablet posture. |

---

## 14. Windows 11 version support

Decision D1: Windows 11 only. **Minimum build: 26100 (version 24H2).**

Why 26100:

- It is the oldest Windows 11 build Microsoft still services: on 2026-12-04, 23H2 (22631) has reached end of updates
  for every edition, while 24H2 gets updates until 2027-10-12 (Enterprise, Education) and 2029-10-09 (Enterprise LTSC
  2024). [V: [Windows 11 release information](https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information)]
  Supporting older, unpatched builds would add QA work for no users we want.
- It costs no feature. Phase 1 uses only APIs available on every Windows 11 build. Phase 2's default glass needs
  `DWMWA_USE_HOSTBACKDROPBRUSH` (build 22000) and its fallback the system backdrop (build 22621). [V:
  [DWMWINDOWATTRIBUTE](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute)]
  So the floor will not have to rise in phase 2.
- Builds in service on that date: 26100 (24H2), 26200 (25H2), 26300 (26H2, the owner's) and 28000 (26H1, new devices
  only). [V: same page] A numeric check `build >= 26100` accepts all of them, including 28000.

Check at start-up: read the build with
[`RtlGetVersion`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-rtlgetversion)
(`dwBuildNumber`). It is documented as the kernel-mode equivalent of `GetVersionEx` [V]; it is exported by
`ntdll.dll` to user mode and, unlike `GetVersionExW`, it does not depend on an application manifest [U: QA Q32
compares with `winver`]. The comparison is a pure function in `state` (unit-tested). Below the floor, `dbb` refuses
to hide (section 10). `--diag` and `--restore` work on any build, because the escape hatch must always work.

Windows 11 facts this spec relies on:

| Topic | Windows 11 |
| --- | --- |
| Top-level classes | `Shell_TrayWnd`, `Shell_SecondaryTrayWnd` [V: observed on 26300] |
| Taskbar content | XAML island children (`DesktopWindowContentBridge`, `InputSite`) [V: observed on 26300] |
| `ABM_SETSTATE` crash reports | None known [U] |
| `TaskbarCreated` on primary DPI change | Unknown [U] (K11) |
| Auto-hide setting UI | Settings > Personalization > Taskbar > Taskbar behaviors [U] |
| Signal sent by the auto-hide toggle | `WM_SETTINGCHANGE` reported [U] (K13, Q30) |
| Start menu | Separate host process; reveals the auto-hide taskbar [U] |

---

## 15. Reference index (Microsoft Learn and Rust)

App bars and taskbar: [SHAppBarMessage](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shappbarmessage),
[APPBARDATA](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/ns-shellapi-appbardata),
[ABM_GETSTATE](https://learn.microsoft.com/en-us/windows/win32/shell/abm-getstate),
[ABM_SETSTATE](https://learn.microsoft.com/en-us/windows/win32/shell/abm-setstate),
[ABM_NEW](https://learn.microsoft.com/en-us/windows/win32/shell/abm-new),
[ABN_STATECHANGE](https://learn.microsoft.com/en-us/windows/win32/shell/abn-statechange),
[Application desktop toolbars](https://learn.microsoft.com/en-us/windows/win32/shell/application-desktop-toolbars),
[The Taskbar](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar).

Windows: [FindWindowExW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-findwindowexw),
[GetClassNameW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclassnamew),
[GetWindowTextW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowtextw),
[GetWindowThreadProcessId](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowthreadprocessid),
[GetShellWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getshellwindow),
[GetAncestor](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getancestor),
[IsWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-iswindow),
[IsWindowVisible](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-iswindowvisible),
[IsHungAppWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-ishungappwindow),
[ShowWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindow),
[ShowWindowAsync](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync),
[SetWindowPos](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos),
[DwmSetWindowAttribute](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute),
[GetMonitorInfoW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getmonitorinfow),
[SystemParametersInfoW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfow).

Focus: [GetForegroundWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getforegroundwindow),
[SetForegroundWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow),
[AttachThreadInput](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-attachthreadinput).

Events and messages: [SetWinEventHook](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook),
[UnhookWinEvent](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-unhookwinevent),
[WinEventProc](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nc-winuser-wineventproc),
[Event constants](https://learn.microsoft.com/en-us/windows/win32/winauto/event-constants),
[Out-of-context hook functions](https://learn.microsoft.com/en-us/windows/win32/winauto/out-of-context-hook-functions),
[Guarding against reentrancy](https://learn.microsoft.com/en-us/windows/win32/winauto/guarding-against-reentrancy-in-hook-functions),
[RegisterWindowMessageW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerwindowmessagew),
[ChangeWindowMessageFilterEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-changewindowmessagefilterex),
[Message-only windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#message-only-windows),
[MsgWaitForMultipleObjectsEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-msgwaitformultipleobjectsex),
[PostMessageW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-postmessagew),
[SetTimer](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-settimer),
[WM_DISPLAYCHANGE](https://learn.microsoft.com/en-us/windows/win32/gdi/wm-displaychange),
[WM_SETTINGCHANGE](https://learn.microsoft.com/en-us/windows/win32/winmsg/wm-settingchange),
[WM_POWERBROADCAST](https://learn.microsoft.com/en-us/windows/win32/power/wm-powerbroadcast),
[WM_QUERYENDSESSION](https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-queryendsession),
[WM_ENDSESSION](https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-endsession),
[Shutdown changes for Windows Vista](https://learn.microsoft.com/en-us/windows/win32/shutdown/shutdown-changes-for-windows-vista).

Processes and lifetime: [CreateProcessW](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw),
[Process creation flags](https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags),
[UpdateProcThreadAttribute](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-updateprocthreadattribute),
[DuplicateHandle](https://learn.microsoft.com/en-us/windows/win32/api/handleapi/nf-handleapi-duplicatehandle),
[WaitForSingleObject](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitforsingleobject),
[GetProcessTimes](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes),
[QueryFullProcessImageNameW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-queryfullprocessimagenamew),
[CreateMutexW](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-createmutexw),
[Kernel object namespaces](https://learn.microsoft.com/en-us/windows/win32/termserv/kernel-object-namespaces),
[Job objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects),
[RegisterApplicationRestart](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-registerapplicationrestart),
[RegNotifyChangeKeyValue](https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regnotifychangekeyvalue)
(considered, rejected),
[SetConsoleCtrlHandler](https://learn.microsoft.com/en-us/windows/console/setconsolectrlhandler),
[HandlerRoutine](https://learn.microsoft.com/en-us/windows/console/handlerroutine),
[Mandatory Integrity Control](https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control).

Versions: [RtlGetVersion](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-rtlgetversion),
[Windows 11 release information](https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information).

Rust: [std::panic::set_hook](https://doc.rust-lang.org/std/panic/fn.set_hook.html),
[Rust 1.81 release notes](https://blog.rust-lang.org/2024/09/05/Rust-1.81.0.html),
[std::fs::rename](https://doc.rust-lang.org/std/fs/fn.rename.html),
[Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html),
[log compile-time filters](https://docs.rs/log/latest/log/#compile-time-filters).

Tools: [Process Explorer](https://learn.microsoft.com/en-us/sysinternals/downloads/process-explorer),
[Windows Performance Recorder](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/windows-performance-recorder),
[Accessible Event Watcher](https://learn.microsoft.com/en-us/windows/win32/winauto/accessible-event-watcher).
