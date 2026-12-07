# Window switching: dock clicks and the Alt+Tab switcher

Status 2026-12-06: spec, nothing built. Owner's words: "make sure that when we open / click to bring an app to the front
on the dock it actually behaves like the Windows dock" and "add the windows manager when holding alt tab". The owner was
asleep; every open choice below was decided by the design agent and is listed in §7.

Background: `shell-design.md` §6.1 (dock), §6.2 (window tracking), §4.4 (fullscreen); `visual-design.md` §1, §3, §4;
`code-structure.md` "Style pass 2026-12" (file and function limits). Markers: [V] verified in Microsoft's documentation,
[M] measured on the owner's PC, [U] unverified (an owner desktop check in §6 covers it).

## 0. Recommendation

1. **Dock click** follows the Windows 11 taskbar with combined buttons: one window toggles (front: minimise; else
   restore and activate), **two or more windows open a glass window list** (a card per window: icon, title, live DWM
   thumbnail) above the icon. Middle click and Shift+click start a new instance, Ctrl+Shift+click starts one as
   administrator, Ctrl+click cycles the app's windows. A setting (`dock.multi_window_click = "recent"`) keeps the old
   rule (most recent window; minimise all when in front).
2. **One activation routine** (`apps::focus`) for the dock, its menus, the window list and the switcher: grant the
   target's process, `SetForegroundWindow` on the window's last active popup, the existing attach fallback only while
   the user's input is still the last one, **then** `ShowWindowAsync(SW_RESTORE)` for a minimised window. The front
   check reads `GetForegroundWindow` at the click, not the model.
3. **Alt+Tab switcher**, off by default (`switcher.enabled`): a `WH_KEYBOARD_LL` hook on a thread of its own that only
   swallows Tab while Alt is held, and every key of an open session. The overlay is a popup that takes the foreground
   at the first Tab (so Alt's release never reaches the app behind it), shows its glass after 120 ms (a quick tap
   switches without showing anything), opens on the monitor under the cursor and lists every window of every monitor
   (per window, most recent first, this virtual desktop) with live thumbnails, and switches on Alt's release. Windows' own switcher takes over
   whenever ours cannot run: hook not installed, an elevated window in front, the secure desktop, a fullscreen app in
   front (unless `switcher.in_fullscreen`), a UI that does not answer within 300 ms.
   `RegisterHotKey(MOD_ALT, VK_TAB)` is refused by Windows (§3.2, [M]).

## 1. Requirements and constraints

From `AGENTS.md`, the brief and the code:

- R1. Event-driven; no polling; zero idle cost. The switcher costs nothing when off; when on, only a parked hook thread
  woken per keystroke. Thumbnails exist only while a list or the switcher is on screen.
- R2. Never steal focus except as the direct answer to the user's input (a click, Alt+Tab). Activation never
  synthesises input. The one injected input of the switcher is one unassigned key (`VK 0xE8`, never Alt), down and up
  (§3.3, "Mask key"): the menu mask key on an Alt+Tab. Over a fullscreen app (a game) it goes only with "Use in
  fullscreen apps" (`switcher.in_fullscreen`, off by default, and only while `switcher.enabled` is on), which then adds up
  to two more of these key presses so Windows lets the switch through: three pairs per Alt+Tab at most. A dock click or
  a dock window-list pick that activates an app over a fullscreen app (a game) sends one pair (the same key, once per
  click), and the game's anti-cheat sees them (owner decisions 2026-12-06). The menus never inject.
- R3. Alt+Tab must never become dead: a crash, a hang, a hook removed by Windows or a slow UI must leave Windows'
  switcher working, at worst after one lost keystroke.
- R4. Games (VALORANT, anti-cheat, fullscreen): by default no keyboard hook while a fullscreen app is in front.
- R5. Nothing waits on another process from the UI thread (`ShowWindowAsync`, `PostMessageW`, no `SendMessage`).
- R6. Clean room: behaviour of Windows described from use and Microsoft's docs; Seelen UI was not studied for this
  spec, so `CREDITS.md` does not change.
- R7. New code follows the style pass: files ≤ about 500 lines (aim 450), functions ≤ about 80, unit tests in a
  sibling `tests.rs`, no `#[allow(dead_code)]` in new modules. Modules are named below; line numbers are never used.
- R8. Safety: the Windows taskbar and explorer are untouched by this work.

## 2. Part 1: a dock click on a running app

### 2.1 What Windows 11 does (reference)

Taskbar setting "Combine taskbar buttons and hide labels: Always" (the default; our dock always groups per app).

| Input | One window | Two or more windows |
|---|---|---|
| Left click, app not in front | Restores it if minimised, brings it to the front, activates it | Opens the thumbnail flyout above the button (one live thumbnail with title and a close button per window); a click on a thumbnail activates that window |
| Left click, app in front | Minimises the window (DWM animates it to the button) | Opens the flyout too; a click on the thumbnail of the active window minimises it [U] |
| Middle click | New instance [U: not on Microsoft's shortcut page, long-standing behaviour] | same |
| Shift+click | New instance [V: "Keyboard shortcuts in Windows", taskbar] | same |
| Ctrl+Shift+click | New instance as administrator (UAC prompt) [V: same page] | same |
| Ctrl+click | As a plain click | Cycles through the group's windows, one per click [V: same page] |
| Middle click on a thumbnail | — | Closes that window [U] |

Windows on another virtual desktop: with "Show all open windows on the taskbar: only the desktop I'm using" (the
default) the app looks not running on this desktop, and a click starts it again; a single-instance app then
activates its existing window, which switches the desktop. Windows on another monitor come to the front where they
are; nothing moves. A window with a modal dialog brings the dialog forward.

### 2.2 What the code does today (commit 5a4026a and before)

`dock::ui` (`click`) probes each window with `IsIconic` only (`AppWindow::probe`), takes `foreground` from the model's
`AppInfo`, and `apps::launch::click_action` decides: no window: launch (or ignore while starting); the app owns the
foreground: `MinimizeAll` of its open windows; else `Activate` its most recent window. `launch::activate` posts
`ShowWindowAsync(SW_RESTORE)` when minimised, then `glass_window::raise_foreground`: a plain `SetForegroundWindow`,
checked with `GetForegroundWindow`, then (only while the click is the last input and neither window is hung) one
`AttachThreadInput` + `BringWindowToTop` + `SetForegroundWindow`.

Gaps, and why a click can fail to bring the app forward:

1. **Model lag.** `foreground` comes from the model, which follows `EVENT_SYSTEM_FOREGROUND` asynchronously. A click right
   after a focus change can minimise an app that is no longer in front, or activate one that is.
2. **Restore before the grant.** The restore is posted to the target's thread before our `SetForegroundWindow`. If the
   target handles it first, its own activation runs in a process that is not entitled to the foreground; the window
   restores behind the current one or ends as a flashing button, depending on thread timing.
3. **No grant to the target process.** No `AllowSetForegroundWindow(pid)`. Apps that move the focus themselves on
   activation (UWP frames hand it to their `CoreWindow` in another process, browsers to a child process) are refused.
4. **Owned dialogs.** The disabled owner of a modal dialog is activated instead of the dialog
   (`GetLastActivePopup` is not used), and the "in front" test compares the window itself, so a dialog in front does not
   count as its app being in front.
5. **Stale windows.** A window that was cloaked (moved to another virtual desktop), hidden or destroyed since the last
   event is still activated; `SetForegroundWindow` on a cloaked window does nothing or switches the desktop.
6. **Behaviour differs from Windows.** Several windows: minimise all / most recent, not a window list. No middle,
   Shift, Ctrl or Ctrl+Shift click (`dock::input` decodes neither `WM_MBUTTON*` nor `MK_SHIFT`/`MK_CONTROL`).
7. The launched app's first window (`apps::hook::bring_forward`) and the menus' window rows (`actions::exec`
   `Step::Activate`) use the same raise, so they share 2 to 5.

### 2.3 Our rules: the decision table

`apps::click::decide(&ClickInput) -> ClickAction`, pure. Inputs, read on the UI thread **while handling the click**:

- `button`: `Left` or `Middle`; `shift`, `ctrl` from the mouse message's `wParam` (`MK_SHIFT` 0x4, `MK_CONTROL` 0x8).
- `windows`: the app's windows, most recent first, each re-probed now (`focus::probe`: alive `IsWindow`, visible
  `IsWindowVisible`, not cloaked `DWMWA_CLOAKED`, minimised `IsIconic`); dead, hidden and cloaked ones are dropped
  before the table.
- `opened`: the same windows in the order they first appeared (new `Model` field, §2.7), for Ctrl+click.
- `front`: the app window that is in front: `GetAncestor(GetForegroundWindow(), GA_ROOTOWNER)` when it is one of
  `windows`, else `None`.
- `starting` (model), `has_path` (the item's `Target` has a path), `mode` (`dock.multi_window_click`).

| # | Button, modifiers | Live windows | Condition | Action |
|---|---|---|---|---|
| 1 | Left + Ctrl + Shift | any | `has_path` | `LaunchElevated` (`ShellExecuteExW` verb `runas` on the path) |
| 2 | Left + Ctrl + Shift | any | no path (AUMID only) | `Ignore`, logged |
| 3 | Middle, or Left + Shift | any | — | `Launch` (a new instance; also while starting) |
| 4 | Left (Ctrl or not) | 0 | `starting` | `Ignore` |
| 5 | Left (Ctrl or not) | 0 | not starting | `Launch` |
| 6 | Left + Ctrl | ≥ 2 | `front = Some(f)` | `Activate` the window after `f` in `opened` order (wrapping), restoring it if minimised |
| 7 | Left + Ctrl | ≥ 2 | `front = None` | `Activate` `windows[0]` |
| 8 | Left (Ctrl or not) | 1 | `front = Some(w)`, not minimised | `Minimize(w)` |
| 9 | Left (Ctrl or not) | 1 | otherwise | `Activate(w)` (restore if minimised) |
| 10 | Left | ≥ 2 | `mode = list` | `OpenList { windows, front }` |
| 11 | Left | ≥ 2 | `mode = recent`, `front` is some and some are not minimised | `MinimizeAll(open ones)` |
| 12 | Left | ≥ 2 | `mode = recent`, otherwise | `Activate(windows[0])` |

Rows are tried in order. The Start item keeps its own rules (`start_action`); middle click on it does nothing.
`launch::run` performs `Launch`, `LaunchElevated`, `Activate`, `Minimize`, `MinimizeAll`; `OpenList` is the dock's
(§2.4). A second click on the icon while its list is open closes the list and is consumed (the press dismisses the
popup; the dock remembers which icon's list it was and drops the click that follows).

### 2.4 The window list popover (mode `list`)

A popover (`popover::window_list`, a `popup::Content`) asked for through `popover::submit` like the others, with
the app's window snapshot kept by `window_list::submit`. Anchor: the middle of the icon's top edge, placed above
the dock like the icon menu. It takes the foreground as every popover does (the click entitles us), so the pick later
activates from the foreground process.

Layout (`window_cards::layout`, shared with the switcher; design px at 100 %, times the monitor's DPI / 96 as the
other popovers; `dock.scale` does not apply):

- **Row mode**: one row of cards. Card = 8 padding, header 24 (16 px icon, 8 gap, title 12 px, one line, ellipsis;
  close glyph 16 px at the right end, shown on the hovered and the focused card), 6 gap, thumbnail box 200 × 125.
  Cards 8 apart, panel padding 10, the popover radius. The thumbnail keeps the source's aspect ratio, is centred in
  the box and is never scaled above 100 %.
- If the row does not fit the work area width minus 16 px each side, the thumbnail box shrinks (steps of 8 px, aspect
  16:10) down to 140 × 88. If it still does not fit: **list mode**, no thumbnails: rows of 32 (16 px icon, title,
  close glyph), 320 wide, at most 12 rows visible, the wheel scrolls by whole rows. Windows does the same switch.
- The window that was in front at the click (`front`) is marked with the pressed-strength plate at rest; hover uses
  the normal hover plate (`visual-design.md` §4 "Hover").
- Minimised windows whose thumbnail is DWM's no-preview placeholder (`backdrop::fidelity::is_placeholder`) show the
  app icon at 48 px in the box instead [U: whether Windows 11 keeps a minimised window's last frame for thumbnails].

Input: click on a card picks it; middle click on a card or a click on its close glyph posts `WM_CLOSE` to that window
(the popover stays; the card goes when the tracker reports the window gone); Left/Right (row mode) or Up/Down (list
mode), Tab/Shift+Tab, Home/End move the focus; Enter or Space picks; Delete closes the focused window; Esc closes the
popover and gives the foreground back (host default).

Pick: the card of `front` that is not minimised: `focus::minimize`; any other card: `focus::bring_to_front` with
`Entitlement::Foreground`. **The activation runs inside the content's event handler, before it returns `close`**, while
our popup still holds the foreground; `gives_foreground()` is true so the host does not hand the foreground back. The
deactivation messages our popup gets during the call are queued and meet a closed popup (no second close).

Live updates: the app, on every apps delta with `dock` set, calls `window_list::update(model.app(id))` then
`popup::content_changed()`. Fewer windows: their cards go (focus stays on the same window, else the nearest index);
none left: the popover closes. Titles are those of the open time (titles do not raise a dock delta).

Thumbnails: `window_cards::thumbs` (§4.2) registers one per visible card when the popover opens, and drops all of them
when it closes. List mode has none. Cost: DWM composes each live source while the popover is open; nothing after.

### 2.4b The hover preview (`dock.hover_previews`)

The pointer resting on the icon of a running app shows its windows as the same cards as §2.4, above the icon, like the
Windows taskbar's hover previews. It is the window list's content (`WindowList::new_preview`, request
`Request::Preview`) in a **pinned popup that never activates**: it never takes the foreground or the keyboard, the user's
window keeps both.

Rules (`dock::hover_preview::Machine`, pure; `now` is passed in, one timer at `deadline()`, none at rest):

| Event | Effect |
|---|---|
| Pointer on an icon whose app has ≥ 1 live window (the click path's probe: alive, visible, not cloaked), setting on | Wait `OPEN_MS` = 400 ms, then open. Another such icon in the meantime restarts the wait; leaving the dock or going to an icon without a preview cancels it |
| An icon with a preview while one is open, or one closed < `SWITCH_MS` = 300 ms ago | Open that icon's preview **at once** (the old one is closed after the new content exists) |
| Pointer off both the icon and the preview | Close after `GRACE_MS` = 300 ms. Moving from the icon up into the preview, across the gap, cancels the grace (the preview posts `Entered` / `Left` to the dock, `dock::wm::PREVIEW`); back on the icon cancels it too |
| Click on an icon (the normal click action runs, `multi_window_click` included), right click (menu), a drag starts, another menu or popover opens, the dock hides or slides to another monitor, a display change, the setting turned off, the Alt+Tab overlay opens, a fullscreen app on the preview's monitor (`popup::sync_pinned` closes it: the dock is hidden there too, nothing else would end it) | Close at once |
| The preview closes by itself (a pick, its last window gone) | The machine goes to rest (`Closed`) |

An auto-hiding dock stays up while a preview is open (it is held like a menu). While a preview is open for an icon, that
icon's name label is not shown (the preview has the titles; `hover_preview::label_shown`). Non-running pinned apps show
only the label.

Content: the cards, layout, thumbnails and hover plate of §2.4, with these differences. The window in front is marked as in
the list (`front` is the selection at open). A click on a card activates its window and closes the preview; it never
minimises (the list's pick of the front window does). The close glyph, or a middle click on a card, posts `WM_CLOSE`; the
card goes when the tracker reports the window gone, and the preview closes when none is left. Thumbnails are registered
when the preview is shown and all released when it closes.

No activation: the popup is pinned (`Mode::Pinned`: its input window is `WS_EX_NOACTIVATE`, clicks reach it through
`MA_NOACTIVATE`) and `Content::engages()` is false, so a press does not make it take the foreground as it does for a
pinned popover. The pick calls `apps::focus::bring_to_front` with `Entitlement::Click` (§2.5): our process got the user's
click, and the grant and `SetForegroundWindow` run in that turn of input. There is no Esc: a window without the keyboard
cannot hear it, and a global hot key would swallow Esc from the user's program. The preview ends on the grace, a click, a
menu and the other rows above. Every close the dock does not ask for (a pick, a fullscreen app, the last window gone)
reaches it as `Closed`; the signals carry the preview's number (`lParam`), and the dock ignores those of a preview that is
not the current one.

Cost: nothing runs at rest. The timer is armed only while a delay or a grace waits; thumbnails exist only while the
preview is on screen.

### 2.5 Activation: `apps::focus`

One routine for every "bring this window forward" of the shell: dock click, dock list pick, dock and top-bar menu
window rows (`actions::exec` through `launch::activate`, kept as a thin wrapper), a launched app's first window
(`apps::hook::bring_forward`), the switcher.

```rust
pub enum Entitlement {
    /// A popup of ours holds the foreground (window list, switcher): Windows always lets the foreground process set it.
    Foreground,
    /// The user's click on one of our no-activate windows; `at` = `GetMessageTime()` of the click.
    Click { at: u32 },
}
pub struct Live { pub alive: bool, pub visible: bool, pub cloaked: bool, pub minimized: bool }
pub fn probe(hwnd: Hwnd) -> Live;
/// `GetAncestor(GetForegroundWindow(), GA_ROOTOWNER)`, 0 for none.
pub fn front_root() -> Hwnd;
/// Pure: what to do, from the facts read at the call.
pub fn plan(f: &Facts) -> Option<Plan>;
pub fn bring_to_front(hwnd: Hwnd, e: Entitlement) -> Way;   // glass_window::Way
pub fn minimize(hwnd: Hwnd);                                 // ShowWindowAsync(SW_MINIMIZE)
pub fn close(hwnd: Hwnd);                                    // PostMessageW(WM_CLOSE)
```

`Facts`: `live`, `front_is_target` (`front_root() == hwnd`), `popup` (`GetLastActivePopup(hwnd)` when it differs, is
visible and enabled), `click_is_last_input` (`Entitlement::Click` and `!pending::input_after_click(last, at)`;
always true for `Foreground`), `target_hung` (`IsHungAppWindow`). `Plan { foreground_to, restore, attach, grant }`.

The order, and why:

1. **Probe.** Dead, hidden or cloaked: nothing (returns `Way::Failed`, logged). Front and not minimised: nothing.
2. **Target** = the last active popup of the window when it is visible and enabled (a modal dialog), else the window.
3. **Grant** `AllowSetForegroundWindow(pid)` for the window's process and, for an `ApplicationFrameWindow`, for the
   process of its `Windows.UI.Core.CoreWindow` child (`FindWindowExW`). Allowed because we are entitled (we hold the
   foreground, or our process received the last input); it lets the app's own activation code (the restore below, a
   frame handing focus to its content process) succeed instead of flashing. `ASFW_ANY` stays for launches only
   (unknown pid, `launch::allow_foreground`).
3b. **Unlock: not done.** `LockSetForegroundWindow(LSFW_UNLOCK)` before the plain call was tried for a dock click (owner,
    2026-12-06) and measured refused with error 5 (access denied) the same day, over a fullscreen game (Fortnite): as
    Microsoft documents it, only the foreground process may unlock. It never helped, so the call, `Plan::unlock` and the
    `unlock:` log text are gone; the fullscreen refusal is answered by the mask key of step 4 instead. **Start in
    front:** an *open* Start holds the foreground and the click waits for it (`dock::menus::activate`,
    `dock::start_gate`: close it with the shell's `SC_TASKLIST` post, activate when `WM_APP_FOREGROUND` shows Start left
    the foreground, or after `start_gate::WAIT_MS` = 300 ms); a *closed* (cloaked) Start in front is not waited for: the
    plain call, the attach, the retry and the z-order raise run as usual, and the raise steps say `front is a closed
    shell window (cloaked)`.
4. **Foreground** `SetForegroundWindow(target)` from the UI thread, in the turn of the user's input, checked with
   `GetForegroundWindow` (equal to the target or its root). Refused and `attach` (the input is still the last one,
   neither window hung): first, over a fullscreen app of another process with `switcher.in_fullscreen` on, **one mask
   key** (`VK 0xE8`, one pair, then the plain call again; offered by the dock click, the dock window-list pick and the
   switcher, never by the menus or the retry; the dock click's raise steps say `mask key: sent, fg after mask:
   taken|refused`); then the `glass_window::raise_foreground_keyed` attach fallback: the thread of the foreground window
   first, then the **target's**. When the foreground window is a **fullscreen app**
   (`fullscreen::is_fullscreen_app`, the bars' rule), its thread is never joined: only the target's (§3.3, "Games and
   anti-cheat"). Nor is the **target's** thread joined when the target is itself a fullscreen app
   (`fullscreen::is_fullscreen_target`: the bars' rule on its frame; for a minimised window, on the frame it is restored
   to, `GetWindowPlacement`, on its monitor): then nothing is joined. `BringWindowToTop` before the attached call is
   skipped when the foreground is a fullscreen app on the target's monitor (`covers_fullscreen_front`). Every caller gets
   this (dock click, window list, menu rows, switcher).
4b. **Last resort, no foreground** (`apps::focus::zorder`, `Way::Raised`). The order is: the plain call, the attach
   to the target's thread, the one retry (callers that ask for it: dock click, switcher), then, when all of them were
   refused and the input that entitles us is still the last one, the window is brought to the top of the z-order
   **without activating it**: a minimised window first gets `ShowWindowAsync(SW_SHOWNOACTIVATE)`, then
   `SetWindowPos(HWND_TOP, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS)`
   (`HWND_TOPMOST` for a window that already is topmost, so a normal window never becomes topmost). It shows on its own
   monitor above the other normal windows there, the keyboard stays where it was, and nothing in it can minimise or
   deactivate the game. A caller without the retry gets it right after the refused attach; one with the retry gets it
   from the retry. The `SW_RESTORE` of step 5 is not sent then (it activates) when the raise happens in the first
   call. The log names it: `Raised` and `z-order raise without activation (...)`. **Never over a fullscreen app:**
   when the foreground is a fullscreen app and the target is on the same monitor (`MonitorFromWindow` of both), the
   z-order raise is not made (and the minimised target is not restored): the way stays `Failed`, the line says
   `z-order raise skipped: it would cover the fullscreen app in front on this monitor`, and Windows flashes the button.
   The check reads the real foreground, so it holds for the retry (the overlay is gone) and not while our own popup
   holds the foreground.
5. **Restore** a minimised window with `ShowWindowAsync(root, SW_RESTORE)` **after** step 4. Its activation then runs in
   a thread that owns the foreground (or was granted it), so it completes in one step; `SW_RESTORE` puts a window that
   was maximised before it was minimised back to maximised. Never `SW_RESTORE` on a window that is not minimised (it
   would un-maximise it), never `SW_SHOW` (it does not un-minimise). The window was refused the foreground in step 4:
   the restore still runs (the user sees the window; Windows flashes its button), as Windows does.
6. Log the `Way` and the steps at debug. A dock click or a menu row (`launch::activate`, `launch::minimize_all`) logs
   one **info** line per action, named by who asked (`dock click` or `menu`):
   `dock click: activate 0x..: <Way>; <n> ms after the click; call took <m> ms; <raise steps>` and
   `dock click: minimize 0x..: <n> queued, <m> refused; <n> ms after the click; call took <m> ms`. The first number
   is `GetTickCount` minus the click's `GetMessageTime` at the call (the dock acts on the button-up, there is no
   double-click wait, and the hover preview is closed after the app was told, not before; a window list closes it
   first). A dock activation asks for the one retry (§3.7), which for a click runs while the click is still the last
   input within `INPUT_GRACE_MS` (the mouse settling after the release is not other input).

Rejected:

- **`SwitchToThisWindow`**: does restore and popup handling in one call, but Microsoft documents it as "not intended
  for general use" and subject to change, and it decides alone whether to flash.
- **The Alt key trick** (`SendInput` of an Alt press so our process "received the last input"): it is synthetic input
  that reaches the foreground app (menu bars toggle, a game's anti-cheat sees an injected key), it races the user's own
  Alt and our Alt+Tab hook, and R2 forbids it. The click already entitles us. This does not touch the switcher's menu
  mask key (§3.3): that is a different key (`VK 0xE8`, no Alt), sent when the hook swallows an Alt+Tab, so Alt's release
  opens no menu; it is skipped while a fullscreen app is in front unless `switcher.in_fullscreen` is on (§3.3, "Games
  and anti-cheat"); the dock click sends it only over a fullscreen app of another process with that setting on, once.
- **`LockSetForegroundWindow(LSFW_LOCK)`, `SystemParametersInfo(SPI_SETFOREGROUNDLOCKTIMEOUT)`**: change a system-wide
  setting. `LSFW_UNLOCK` was tried for a click and is refused (error 5): step 3b.

Minimise and restore animation: `ShowWindowAsync(SW_MINIMIZE / SW_RESTORE)` lets DWM animate when the user's "Animate
windows when minimising and maximising" is on; we draw nothing. DWM aims the minimise at the rectangle explorer gives for
the window's (hidden) taskbar button; answering `HSHELL_GETMINRECT` ourselves works only for the registered taskman
window [U], so the animation goes to the bottom edge roughly under the dock. Accepted; not pursued.

### 2.6 Edge cases

| Case | Behaviour |
|---|---|
| Window on another virtual desktop | Cloaked, so not tracked (§6.2): the app looks not running and a click launches, like Windows' default. A window cloaked since the last event is dropped by the probe. |
| Window on another monitor | Activated where it is; the dock may be elsewhere. Nothing moves. |
| Owned windows | Never dock windows of their own (taskbar rule). Activation targets the owner's last active popup; "in front" compares root owners. |
| Tool windows | Not tracked. |
| UWP | The `ApplicationFrameWindow` is the tracked window; grant both processes (§2.5 step 3). A suspended app's frame that is cloaked is not tracked. |
| Hung window | No attach (as today); the plain call and the async restore never wait. DWM's ghost window stands in. |
| Elevated window | UIPI refuses every call of ours on it ([M] Task Manager, 2026-12-07, and §2.8). With `apps.admin_windows` on, the admin helper makes the calls (§2.8); otherwise the refusal stays, with one `info` line naming the window as elevated. `WM_CLOSE` (the window list's close glyph) is not one of the helper's three commands and is still refused. |
| Full screen game in front, click on another monitor's dock | Plain `SetForegroundWindow` first: the user asked for it (an exclusive-fullscreen game may minimise, as with the taskbar). The game's thread is never joined (§3.3). With "Use in fullscreen apps" (`switcher.in_fullscreen`) on, a refused click also sends one unassigned key press (`VK 0xE8`) and asks again (§2.5 step 4, §3.3); the game's anti-cheat sees it. When the foreground is still refused (the game holds it), the window comes to the top of its own monitor without activation (§2.5 step 4b): our code never minimises the game. A click on the game's own monitor's dock is a normal activation. |

### 2.7 Model change

`apps::Model` keeps, per window, `opened: u64` (a sequence number given at first sight, kept across `Seen` updates)
and exposes it in `WindowInfo.opened`. New `Model::switch_list() -> Vec<SwitchEntry>` (every tracked window, MRU order,
with its `AppId`, title, monitor, minimised flag) and `Tracker::switch_list()`. Tests in `apps/model/tests.rs`.

### 2.8 Elevated windows: the admin helper (owner decision 2026-12-07)

**Cause.** Owner's report: the dock cannot bring Task Manager to the front or minimise it; every other app works. The log
shows Windows refusing each call on the window (`plain refused (error 0 ...)`, `attach target thread ...: NotAttached`,
`z-order raise ...: refused`, `minimize ...: 0 queued, 1 refused`). Task Manager runs at **high** integrity, dbb-shell at
**medium**. User Interface Privilege Isolation (UIPI) blocks a lower-integrity process from window messages
(`PostMessage` and `SendMessage` "return success but silently drop the window message"), from validating window handles and
from attaching to a higher-integrity process ([V] Microsoft, "Windows Integrity Mechanism Design", section "User Interface
Privilege Isolation (UIPI) and integrity"). That covers `ShowWindowAsync` (a post) and the attach rungs of §2.5; the plain
`SetForegroundWindow` then has nothing left to stand on. Read-only check on this PC, 2026-12-07 [M]: dbb-shell, explorer and
the agent shell read `TokenIntegrityLevel` 0x2000 (medium); processes started with "Run as administrator" (`memreduct`,
`ctfmon`) read 0x3000 (high) with `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` and `OpenProcessToken(TOKEN_QUERY)` from
a medium process, so the shell can tell an elevated window from a normal one; `winlogon`, `csrss` and the other protected
services refuse even that (`ERROR_ACCESS_DENIED`). Task Manager itself was not running (it needs a UAC click) and was not
opened by the agent; the live check is step 6 of the owner's list below.

**The helper.** `dbb-admin-helper.exe` (crate `crates/dbb-admin-helper`, depends on `windows` only) runs elevated and makes the
calls from a high-integrity process, which UIPI lets through. It accepts **three commands, each on one window handle**:
Activate (with flags), Minimise, Restore, plus the handshake Hello (its version). It starts nothing, takes no path and
runs no action. It validates that the handle is a visible top-level window (`IsWindow`, `IsWindowVisible`,
`GetAncestor(GA_ROOT) == hwnd`) and answers `NotUsable` otherwise. Activate is the ladder of §2.5 without the mask key, **and without the plain
`SetForegroundWindow`** (owner's report 2026-12-07: the helper is not the foreground process and holds no right, so Windows
refused every plain call and flashed the target's taskbar button, which revealed the hidden Windows taskbar; in the normal
path the same refused plain call is followed at once by a successful attach, whose activation clears the flash). The first
call is the attached one: the attach to the foreground window's thread, then the target's thread, each checked with
`GetForegroundWindow`, never a hung thread. The target's thread is joined only when no window holds the foreground (NULL on
entry): attached to the target alone it gains no right while another thread holds the foreground, and the refused call would
flash the taskbar (log: `target join skipped: foreground held by another thread`).
`ops::decide` fixes what may be tried before any call, from the flags, the `front` of the request and the foreground read on
entry (`GetForegroundWindow()` before any call of ours, logged as `foreground on entry`): the foreground is still `front` →
the joins stand; NULL → the front thread is not joined, the target's is; another window → nothing is joined or raised. When
no join took the foreground, the window only goes to the top of the z-order without activation (`SetWindowPos`, as §2.5
step 4b), and only if, **right before that call**, `GetForegroundWindow()` still equals the window the request was judged
on and the joins did not stop on a changed foreground (`ops::raise_gate`; otherwise the detail says `z-order raise skipped:
...`). Over a fullscreen app (a front window named while no front join is allowed) the raise is made only when the target is
on another monitor than that window (`MonitorFromWindow` of both, as `covers_fullscreen_front` in the normal path; an unknown
monitor means no raise; with a modal popup as the target, the window and the popup must both be on another monitor). No raise
either when the window or its popup is hung (`z-order raise skipped: target hung`): the asynchronous call would run late on
the hung thread, possibly over a game that came up meanwhile. A minimised target is first shown with `ShowWindowAsync(SW_SHOWNOACTIVATE)` (the window and its
popup, whichever is minimised), as §2.5 step 4b; no `SW_RESTORE` there, it would activate the window and flash its button.
The reply is `Refused` with the steps in its detail. dbb-shell sends the Restore only after an activation that was `Ok`
(`route::restore_follows`); after a refusal the window was shown by the raise. `AllowSetForegroundWindow(helper pid)` is
still called by dbb-shell but nothing in the helper depends on it. **The fullscreen rules stay dbb-shell's** and travel as flags
(`join_front`, `join_target`): the thread of a fullscreen app, in front or as the target, is never joined, and no flag at
all when the input that entitles us is no longer the last one. The answers are read on one foreground window, and
that window's handle goes in the request too (`front`, protocol version 2): the helper attaches to the front thread or to
the target's only while `GetForegroundWindow()` still equals it, checked right before each attach, and otherwise does not
join and replies `Refused` with the reason ("the foreground window changed (0x.., now 0x..)"). Without it a game that came
up fullscreen between dbb-shell's check and the helper's attach would have been joined. Never an Alt key, never synthetic
input. Minimise and Restore
only queue (`ShowWindowAsync`), so a hung window cannot stall the helper; Restore leaves a window that is not minimised
alone (`SW_RESTORE` would un-maximise it). The order of an activation is raise, then restore (step 5 of §2.5), the restore
only when the raise step was an activation that took the foreground. A failed detach from a thread is logged in the detail
(`(detach failed)`).

**Routing** (`apps::admin`, called from `focus::bring_to_front_keyed` and `focus::try_minimize`):

1. *Detection.* Per target window, dbb-shell reads its process's integrity level (`apps::admin::elevation`, read-only) and
   compares it with its own: above ours, or a process that refuses even a limited open, is "elevated". The answer is cached
   per process id, keyed by the process's creation time so a reused id never inherits an answer. Every other window takes
   today's path unchanged.
2. *Fallback.* An elevated window goes to the helper only while the helper is connected and current
   (`route::route(elevated, state)`). Helper off, missing, out of date, refusing this program or not running: today's
   refusal, plus one `info` line `activate 0x..: window of an elevated process (pid N); admin helper <state>: Windows will
   refuse it (...)`. A click on an elevated window while the helper is "not running" starts it again, at most once per 10 s;
   the setting, a display change and a session change start it at once.
3. *No waiting.* The calls are queued to a worker thread (`apps::admin::worker`, asleep in `recv`); the UI thread only
   queues. The reply (`admin helper: activate 0x..: Ok: no plain call; foreground on entry 0x..; attach front thread N: taken`) is logged when it comes; the activation's `Way` is
   `Delegated`. Each call times out after 1.5 s, which drops the connection and marks the helper not running.

**Setup and removal** (`apps.admin_windows`, off by default and in the release defaults, local, never in a preset). The
settings window's toggle starts `dbb-admin-helper.exe --install --sid <SID>` (on) or `--uninstall` (off) with
`ShellExecuteExW` and the `runas` verb: one UAC prompt each, on a worker, and the key is written only when the elevated run
succeeded (a cancelled prompt leaves the switch as it was). The elevated run:

- copies the helper into `%ProgramFiles%\desktop-but-better\` (the folder keeps its inherited permissions: administrators
  write, users do not), because a task that ran a file the user can write would give every program of the user silent
  admin rights. What is copied is **the running file itself, not a path**: the elevated run starts from the folder of
  `dbb-settings.exe`, which the user can write, and Windows lets a running file be renamed, so a copy by path (`current_exe`
  keeps the starting path) after the prompt would carry whatever program was put at that path into Program Files. Instead
  the run reads the name the system has mapped as its image (`K32GetMappedFileNameW` on the image base follows a rename),
  opens that file for reading **without** `FILE_SHARE_WRITE` and `FILE_SHARE_DELETE` (from then on it cannot be written,
  renamed or deleted), reads the mapped name again, opens the file at it and requires the same volume serial and 128-bit
  file ID (`FileIdInfo`; the 64-bit index only where the file system has no `FileIdInfo`) as the open handle and the same
  name from `GetFinalPathNameByHandleW`, and copies by reading from the handle (to a new file, then a rename). A swap after
  the user approved the prompt therefore no longer works. A file on a network redirector (`\Device\Mup`,
  `\Device\LanmanRedirector`, `\Device\WebDavRedirector`, and the handle's own `FileRemoteProtocolInfo` answer) is refused
  with exit code 10: its server can change the bytes under any lock. Every open the elevated run makes of a path the user
  controls (the running file, the file ID and canonical-name opens, `dbb-shell.exe` next to it) carries
  `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`, so no server behind such a path can impersonate the elevated token.
  **What this does not cover: code of the same user that swapped the file before the user approved the prompt.** The prompt
  names `dbb-admin-helper.exe` and the file is not signed, so Windows shows "Unknown publisher" and the user cannot tell the
  copy from a replaced one; only code signing (a certificate this project does not have) would close that.
  **Static imports are KnownDLLs only.** The exe starts from a folder the user can write, and for a DLL that is not a
  KnownDLL the loader looks in the exe's own folder first: a `VCRUNTIME140.dll` or `psapi.dll` planted there would run
  elevated before any of our code. Whether `/DEPENDENTLOADFLAG` covers an exe's own static imports is not something to rely
  on, and `SetDefaultDllDirectories` runs too late for them. So the question is removed instead: the C runtime is linked
  statically for this binary only (`crates/dbb-admin-helper/build.rs`: `/NODEFAULTLIB` for `msvcrt`, `vcruntime`, `ucrt`;
  `/DEFAULTLIB` for `libcmt`, `libvcruntime`, `libucrt`; no change to other crates or `.cargo/config.toml`), and the code
  calls `K32GetMappedFileNameW` from `kernel32` instead of `GetMappedFileNameW` from `psapi.dll`. The exe imports only
  KnownDLLs (`user32`, `advapi32`, `shell32`, `combase`, `oleaut32`), `kernel32`, `ntdll` and the `api-ms-win-core-*` API
  sets (resolved by the loader's own schema to System32, never to a folder). `tests/imports.rs` parses the built exe's import
  table and fails when any other DLL appears, reading the machine's KnownDLLs list from
  `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs` at test time; `cargo test --release -p dbb-admin-helper
  --test imports` checks the release exe. As defence in depth the helper still calls
  `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` as the first statement of `main` and is linked with
  `/DEPENDENTLOADFLAG:0x800`, so a DLL loaded later by name is never taken from the file's folder either;
- checks the permissions before and after: the install folder (after it is created or found) and the installed file
  (after the rename) must be owned by SYSTEM, Administrators or TrustedInstaller, and none of write, append, delete,
  delete-child, `WRITE_DAC` or `WRITE_OWNER` may be granted to anyone else (`trust::ace_problem`; a deny entry only narrows;
  an entry type that cannot be read is refused; a `CREATOR OWNER` entry flagged inherit-only is accepted: it does not apply
  to the folder, and in a file created in it it turns into an entry for that file's owner, which the check of the installed
  file covers). A folder the run creates itself gets the Administrators group as owner explicitly before the check (the
  token's default owner may be the user); a folder that was there before is never re-owned, only judged. Otherwise the run
  ends with exit code 9, removes the task and the installed file (an older task would still
  run a file others can change), and the settings window says the folder's permissions are the problem;
- writes the task definition into that same folder (never `%TEMP%`: the file is read by an elevated process), creates the
  Task Scheduler task `desktop-but-better admin helper` from it (`schtasks /Create /XML`) and deletes the file: one user (the
  SID), interactive logon only, highest privileges, **no trigger**, one instance, runs `<install>\dbb-admin-helper.exe --serve`;
- writes `admin-helper.cfg` last (`client=<full path of the dbb-shell.exe next to the file it was started from>`,
  `sid=<SID>`), so its presence means the setup finished. Paths come from `SHGetKnownFolderPath` and `GetSystemDirectoryW`,
  never from an environment variable or an argument.

The settings window shows the state: the toggle is on or off; a line at start says "out of date" when the installed copy
differs byte for byte from the one next to `dbb-settings.exe`, "not installed" when the key is on without a helper, and
"still installed" when the key is off with one. The two files are compared on a worker thread (sizes first, bytes only when
the sizes match), never on the UI thread; the line appears when the worker is done, if nothing else is on the status line.
The installed copy is replaced by switching the setting off and on. The elevated run is waited for without a time limit, and
the toggle stays busy until it ends, so a second request cannot start while the first is still running; it starts in the
system folder.

**Accepted risk, said plainly.** With the helper on, **any program that runs as you can bring an elevated window (an admin
console, say) to the front while you type**: the pipe takes only the one registered `dbb-shell.exe`, but code of the same user
can run that file itself and send the commands, and the helper cannot tell the difference. What it can do is only what the
three commands do (raise, minimise, restore a visible top-level window), never run anything. The settings toggle says the
same in its hint.

**Lifetime.** While the setting is on, dbb-shell starts the task once at its start (`schtasks /Run`, from the worker) and
connects, waiting up to 6 s for the pipe (the one bounded wait, on the worker). The helper has no timer and no poll: one
kernel wait on two handles (the pipe read and the client's process). It exits when the accepted client's process
ends, when the pipe breaks, or when no client was accepted within 120 s of its start (one deadline taken before the loop, so
neither a refused client nor anything else moves it, and a helper whose dbb-shell died first does not linger). If the pipe
has not appeared a second after the task was run, the worker runs the task once more (the first run may have been lost).
Switching the setting off drops the connection, which ends the helper. The helper serves only while its token is elevated
(`--serve` exits with failure otherwise, so an unelevated copy never makes the pipe).

**Pipe and security model.**

- The pipe `\\.\pipe\dbb-admin-helper-<SID>` is made by the helper as the first instance of its name
  (`FILE_FLAG_FIRST_PIPE_INSTANCE`, one instance), message mode, `PIPE_REJECT_REMOTE_CLIENTS`, with a protected DACL
  `D:P(A;;0x120183;;;<SID>)` (read and write data, read and write attributes, read control, synchronize: **not**
  `FILE_CREATE_PIPE_INSTANCE`, so the user can talk to the pipe but never make another instance of it; dbb-shell opens it with
  exactly those rights) and an explicit medium mandatory label `S:(ML;;NW;;;ME)` (the helper is high, dbb-shell medium):
  only the current user. A program that made the name first makes the helper fail instead of being
  served. dbb-shell checks, before sending anything, that the pipe's server is the installed helper's file (compared by file
  identity: volume serial and file index) **and that the server process's token is elevated**
  (`TokenIsElevated`, and high integrity or above when it can be read; a medium process reads this on a high one with
  `PROCESS_QUERY_LIMITED_INFORMATION` and `TOKEN_QUERY`; an unreadable token counts as not elevated): an unelevated stand-in
  that is the installed file, started by the user and listening on the name before the helper, is refused (`NotElevated`).
  dbb-shell opens the pipe with `SECURITY_IDENTIFICATION`, so the server cannot impersonate it.
- The helper checks the connecting client (`GetNamedPipeClientProcessId`): same session as the helper, and its image is the
  `dbb-shell.exe` registered at setup, by file identity (both files are opened for attributes and their volume serial and
  file index compared; when one cannot be opened, a text comparison with `CompareStringOrdinal(..., TRUE)` after unifying
  separators and dropping a `\\?\` prefix decides). **This stops a program that connects by accident or a moved or renamed
  dbb-shell; it does not stop code of the same user**, which can run the registered file itself (the accepted risk above). A refused client gets one
  `Rejected` reply with the reason ("switch the setting off and on to register it again"), is disconnected, and the helper
  waits for the next. A dbb-shell that moved (a rebuild elsewhere) is therefore refused until the setting is switched off and
  on, and the log says so.
- The protocol is a fixed 28-byte request (magic, version, operation, flags, reserved zero bytes, handle, front window;
  version 2) with strict decoding (`protocol::decode_request`): wrong length, magic, version, operation, flags, reserved
  bytes or a handle that is not one (zero, or outside the 32 significant bits; the front window may also be zero) is
  refused, never guessed. The version is read before the length, so a version 1 client (20 bytes) still learns that it is out
  of date. Version mismatch: the helper replies `Version` with its own, dbb-shell falls back to its normal path and marks the
  helper out of date.
- What a stolen or rogue client could do is what the helper does: raise, minimise or restore a visible top-level window. The
  consent is the UAC prompt of the setup; the registration binds one `dbb-shell.exe` and one user. The remaining weakness is
  the prompt itself: a program of the user can start the same prompt (it names `dbb-admin-helper.exe`) and, if the user
  approves, register a `dbb-shell.exe` placed next to its own copy of the helper, **or put its own program in place of the
  helper before the user approves**; nothing short of code signing tells the copy from a replaced one (the copy taken after
  approval is the file that was started, see Setup). A swap *after* approval no longer works. Without such a swap the result
  is still only window control, never code execution, because the task runs the copy in Program Files and the pipe takes no
  path.
- The helper never touches explorer or the taskbar (AGENTS.md "Safety" is unchanged).

**Decisions that were not obvious.**

- Setup is the helper's own `--install` / `--uninstall`, so there is no second elevated program: the elevated run is the
  exact file that is copied. Its client is the `dbb-shell.exe` in the folder it was started from, which is where the
  settings window finds `dbb-admin-helper.exe` too (both ship in one folder).
- `schtasks.exe` instead of the Task Scheduler COM interfaces: one command line each for create, run, end, query and delete
  against a documented XML schema, no COM apartment in the shell, no extra `windows` features. The task is run without
  parameters (the task definition has none per run), so the helper learns its client from the pipe.
- An elevated setup under another account (a standard user giving administrator credentials) is refused (`--sid` must equal
  the elevated token's user), because the task is registered for the account that asked.
- Not done: closing an elevated window (`WM_CLOSE`, the window list's close glyph) and the z-order raise without activation
  are not in the helper (three commands); the activation of an elevated window over a fullscreen app has no mask key.

**Owner's live test, steps and log lines:** §6, check 11.

### 2.9 Reading order for the code

`apps/admin/` (`mod.rs` the entry points, `elevation.rs` detection and cache, `route.rs` the pure rules, `state.rs` the
atomic state, `worker.rs` the thread), `crates/dbb-admin-helper/src/` (`protocol.rs`, `policy.rs`, `registration.rs`,
`names.rs`, `cli.rs`, `state.rs` pure; `server.rs`, `client.rs`, `pipe.rs`, `winproc.rs`, `setup/` on the Windows API;
`main.rs`, `run.rs`, `ops.rs` the program), `dbb-settings/src/admin.rs` and `os.rs` (the toggle).

## 3. Part 2: the Alt+Tab switcher

### 3.1 Behaviour

| Input | Effect |
|---|---|
| Alt held, Tab | Opens the session: the list (§3.6), selection on the second entry (the first when the front window is not in the list or the list has one entry). Shift+Tab as the first press selects the last entry |
| Tab / Shift+Tab | Next / previous, wrapping |
| Arrows | Left/Right as Shift+Tab/Tab; Up/Down one row, to the nearest card in the column; Home/End first/last |
| Release Alt | Switches to the selected window (§3.7) |
| Enter | Switches at once |
| Esc | Cancels; the foreground goes back to the window that had it |
| Delete or W | Closes the selected window (`WM_CLOSE`); the card goes when the window is gone. Q does nothing (the list is per window, there is no "quit app" here) |
| Mouse hover | Moves the selection to the card under the pointer |
| Click on a card | Switches at once (Alt may still be held) |
| Click on a card's close glyph, middle click on a card | Closes that window |
| Click outside the glass | Cancels |
| Wheel | Scrolls by whole rows |
| Any other key during a session | Swallowed (an Alt+letter would otherwise reach the app as a menu access key) |
| Win+Tab, Ctrl+Alt+Tab, Alt+Esc | Untouched: Windows' Task View, sticky switcher, window cycling |

- **Quick tap.** The glass appears 120 ms after the first Tab [U: tune against Windows' feel]. Alt released before
  that: switch to the selected window without ever showing the glass or registering a thumbnail.
- **Per window, not per app**, as Windows: two windows of one app are two cards. Recommended because Alt+Tab is used to
  reach a particular window; per-app grouping is the dock's job.
- **Monitor**: the overlay opens on the monitor under the mouse cursor (`GetCursorPos` +
  `MonitorFromPoint(.., MONITOR_DEFAULTTONEAREST)`, once at `Open`) and lists the windows of every monitor (§3.6).
  Opens under the cursor, lists every window of every monitor (owner, 2026-12-06, revised): the first version listed
  only the windows of that monitor; the owner wants all of them. Not the foreground window's monitor: the cursor says
  where the user is looking. The first selection is the same on every monitor (§3.5).

### 3.2 Input capture: options

| Option | How | Verdict |
|---|---|---|
| (a) `WH_KEYBOARD_LL` | A hook on a thread of ours sees every key before any window; it swallows Tab while Alt is held | **Chosen** |
| (b) `RegisterHotKey(MOD_ALT, VK_TAB)` | A hot key for Alt+Tab | **Impossible**: refused with error 1409 `ERROR_HOTKEY_ALREADY_REGISTERED` for Alt+Tab, Alt+Shift+Tab and Ctrl+Alt+Tab ([M] 2026-12-06, build 26300, register and unregister at once, no window, no input). It could not see Alt's release either. |
| (c) Keep Windows' switcher | Nothing to build | The fallback whenever (a) cannot run |

### 3.3 The hook thread (`switcher::hook`, `switcher::keys`)

**Thread.** `dbb-switch-hook`, started only while `switcher.enabled` is on; never the UI thread. It installs
`SetWindowsHookExW(WH_KEYBOARD_LL, proc, GetModuleHandleW(None), 0)` and runs `GetMessageW`; Windows calls the hook by
sending a message to this thread [V: LowLevelKeyboardProc]. It sets `THREAD_PRIORITY_HIGHEST` and opts out of power
throttling (`SetThreadInformation(ThreadPowerThrottling)`, control `EXECUTION_SPEED`, state 0) so a busy or
efficiency-mode system does not delay it. Control by `PostThreadMessageW`: `INSTALL`, `UNINSTALL`, `REINSTALL`, `QUIT`.
Lifecycle like the tray host (`shell-design.md` §6.5 "Lifecycle"): start and stop are asynchronous, the thread posts
`EV_READY` / `EV_ENDED` (`WM_APP + 0x81`) to the app window, nothing on the UI waits; one thread at most.

**Timeout rule.** "The hook procedure should process a message in less time than … `LowLevelHooksTimeout` … on Windows 7
and later, the hook is silently removed without being called. There is no way for the application to know whether the
hook is removed"; since Windows 10 1709 the timeout is at most 1000 ms [V: LowLevelKeyboardProc]. So the callback does
only: read `KBDLLHOOKSTRUCT`, `GetAsyncKeyState` for Shift, Ctrl and the Win keys, one call of the pure machine, at
most one `PostMessageW` to the app window, at most one `SendInput` (the two events of the mask key, only for the first
Tab of a session and, over a fullscreen app, only with `switcher.in_fullscreen`, see "Mask key"), atomics. No allocation, no lock the UI holds, no logging (counters only,
`crate::trace::count`), no window or COM call. Target: under 50 µs.

**The machine** (`switcher::keys::Machine`, pure, in `keys/tests.rs`). Input per event: `vk`, `up`, `alt`
(`LLKHF_ALTDOWN`, so no Alt state of our own can drift), `shift`, `ctrl`, `win`, `now` (`GetTickCount`), and two
atomics the UI writes: `acked` (the last session number the UI took) and `ended` (the last session number the UI
closed). Output: `swallow: bool` and an optional `Post { cmd, session, vk }`. States: `Idle`, `Open { session, since }`.

| State | Event | Condition | Result |
|---|---|---|---|
| any | Shift, Ctrl, Alt, Win keys | — | pass, no post (an `Open` session also posts `Commit` on Alt up, below) |
| Idle | Tab down | `alt && !ctrl && !win && !stale` | `Open { session + 1 }`, swallow, post `Open { reverse: shift }`, **send the mask key** (once per open; the hook skips it while a fullscreen app is in front or when the post failed) |
| any | an event of our own mask key (injected, `dwExtraInfo` = our tag) | — | pass, no state change |
| Idle | anything else | — | pass |
| Open | Alt up | — | post `Commit`, pass (other programs keep a true key state), go `Idle` |
| Open | Tab down | UI took this session (`acked == session`) | swallow, post `Next` / `Prev` (shift) |
| Open | any key | UI has not taken it and `now - since > 300 ms` | **give up**: go `Idle`, set `stale`, pass this key (so the next Tab with Alt still held opens Windows' switcher) |
| Open | any key | `ended == session` (the UI closed it: a click, Esc, focus lost) | go `Idle`, then treat the key as in `Idle` |
| Open | Esc, arrows, Home, End, Enter, Delete, W (down) | — | swallow, post `Key(vk)` |
| Open | any other key down or up, Tab up | — | swallow |

**Mask key** (owner report 2026-12-06: about half of the switches did not reach the foreground). The hook swallows the
Tab, so the app that had the focus sees Alt go down and, later, up with nothing in between. Windows takes that for a lone
Alt, and on its release the app enters **menu mode** (`SC_KEYMENU`); while a menu is active `SetForegroundWindow` is
refused (one of its documented conditions). So when a session opens the hook sends one key Windows leaves unassigned
(`VK 0xE8`), down and up, with `SendInput` from its own procedure, as AutoHotkey's `MenuMaskKey` does. A key between
Alt's press and release means Alt's release opens no menu anywhere. The two events carry `LLKHF_INJECTED` and our tag in
`dwExtraInfo`; the procedure is called for them too (same thread) and the machine passes them without a state change.
Keys other programs inject are not ours and are handled like typed ones (a mouse button mapped to Alt+Tab still opens a
session). Alt's release itself is not swallowed, so the system and the other programs keep a true key state. The overlay's
input window also never enters menu mode (§3.4): no `DefWindowProc` for Alt, F10 or `SC_KEYMENU` while a session is on.

This is the only input the switcher injects, and it is sent **once per Alt+Tab that opens a session, after the Tab was
swallowed and the `Open` was posted, and over a fullscreen app only when `switcher.in_fullscreen` is on** (an `Open` the
UI cannot be told of is not swallowed and gets no mask key). The UI keeps two atomics current: "the front window is a
fullscreen app" (the `front_fullscreen` judgement of §3.3 "When the hook is installed", written in `on_judged`, i.e. on
every `on_foreground` and `on_fullscreen`) and "`switcher.in_fullscreen` is on" (`Switcher::set_in_fullscreen`); the hook
reads both and sends the key over a fullscreen app only when the second is set (`hook::decide::settle`, tested purely).
With the setting on, the key also keeps the app in front from opening its menu on Alt's release, as anywhere else.

**Keys that let the foreground through over a fullscreen app** (`switcher::fgkey`; owner decision 2026-12-06, opt-in,
off by default). A fullscreen game in front refuses `SetForegroundWindow` to the overlay and to the target, so Alt+Tab
would leave the game its focus and its mouse capture. With `switcher.in_fullscreen` on, the UI thread sends the same
unassigned key (`VK 0xE8`, down and up, our tag; **never Alt**, so the game sees no Alt or menu key) at most twice per
session, only while a fullscreen app of another process is the foreground window:

1. **At `Open`**, when `show_popup` did not take the foreground: one pair, then the popup host asks for the foreground
   once more (`popup::Content::retry_foreground`, then `GlassWindow::activate`). If the overlay then holds the
   foreground, the switch on release is the held one (§3.7), as for any other app.
2. **At the commit**, when the overlay does not hold the foreground (`Activation::Click`) or its call is refused, and the
   target's plain `SetForegroundWindow` is refused over that app: one pair, then the plain call once more
   (`glass_window::raise::rungs`: plain, mask key and plain again, attach to the target's thread, then the caller's
   retry and the z-order raise, §2.5 step 4b). The retry sends none.

Never `AttachThreadInput` to the game's thread (§2.5). **The dock** (owner decision 2026-12-06, the same setting and
the same anti-cheat warning): a dock left click that activates an app, and a pick in the dock window list, pass a
`MaskKey` with one pair (`apps::focus::dock_key`) when `switcher.in_fullscreen` is on, read from the atomic the
switcher publishes (`switcher::keys_in_fullscreen`); the raise sends it under the same rule (`rungs`: plain refused, a
fullscreen app of another process in front), at most one pair per click, and the retry sends none. A menu row passes
no key (`MaskKey` is `None`). The hook's own key at the first Tab is counted apart, so a session over a fullscreen app can send
three pairs in all (hook 1, open 1, commit 1). The session's line says how many went and what followed: `mask keys over
a fullscreen app: N (hook h, ui u), fg after mask: taken|refused|-`; the raise steps say `fg after mask` too. What
Microsoft documents: `SetForegroundWindow` may be called when "the calling process received the last input event" or
the foreground lock time-out has expired, among others; `LockSetForegroundWindow` says the system re-enables the call
"if the user presses the ALT key"; `SendInput` says nothing about the foreground lock. That a synthetic non-Alt key
resets the lock is therefore not documented: it is what the owner asked to try, and only a live test confirms it.

`stale` clears when the UI takes any later session number (it acknowledges stale `Open` posts too, §3.5). The `Open`
post carries the tick; the UI ignores (but acknowledges) an `Open` older than 300 ms, so a UI that wakes late never
shows a switcher the user has given up on.

**What can go wrong, and what the user sees.**

| Failure | Result |
|---|---|
| Hook thread slow or suspended past the timeout | Windows removes the hook: Alt+Tab is Windows' again. **Re-install** (below) |
| UI thread hung | The first Tab is swallowed; the next key in the same Alt hold passes and Windows' switcher opens. One lost keystroke |
| Process crash or kill | The hook dies with the process; Windows' switcher. The guard restarts the UI as today |
| Panic in the hook callback | `extern "system"` panics abort the process: same as a crash. The callback has no fallible code beyond the machine, which is tested |
| Hook removed mid-session | Keys reach our foreground overlay through its window (§3.5); Alt's release ends the session there |

**Re-install, event-driven.** The thread also runs one out-of-context `SetWinEventHook` for `EVENT_SYSTEM_SWITCHSTART`
(Windows' switcher started) [V: event constants; U: whether Windows 11's switcher still raises it] and
`EVENT_SYSTEM_FOREGROUND` filtered to Windows' switcher window class (`XamlExplorerHostIslandWindow` [U: class on build
26300; the builder logs the class of the foreground at a Windows Alt+Tab once]). Either one while the hook is wanted means
Windows saw an Alt+Tab we did not take: an elevated window had the focus, or the hook was removed. The thread then
re-installs (`UnhookWindowsHookEx`, harmless when already gone, then `SetWindowsHookExW`) and counts it. The first Alt+Tab
after a silent removal is Windows', the next is ours. The thread also re-installs on `REINSTALL`, which the app posts on
session unlock, resume from sleep (`PBT_APMRESUMEAUTOMATIC`) and display changes (moments when long stalls happen).
No timer, no periodic check.

**When the hook is installed.** `wanted = switcher.enabled && !locked && (switcher.in_fullscreen || !front_fullscreen)`.
The app recomputes it in `apply_settings`, `on_foreground` / `on_fullscreen` (`front_fullscreen`: the foreground
window passes `fullscreen::is_fullscreen_window`, judged with the §4.4 rule) and on WTS lock/unlock, and calls
`switcher::sync(wanted)`, which posts `INSTALL` or `UNINSTALL` only when it changes. Uninstalled, the thread stays
parked in `GetMessageW` (no CPU).

**Not our business, by construction.**

- Secure desktop, UAC prompt, Ctrl+Alt+Del, lock screen: another desktop; our hook is not called there [U: verified only
  by design]. Lock also uninstalls (above). A session open when the prompt appears loses the foreground and cancels.
- Elevated window in front: UIPI keeps the keystrokes for that window from a medium-integrity hook [U], so Windows'
  switcher runs. If our hook does see them, our switcher works the same; only `WM_CLOSE` to the elevated window may be
  refused (logged).
- Win+Tab and the others in §3.1: the machine passes them (Win or Ctrl held, or no Tab).

**Games and anti-cheat.** A low-level keyboard hook in our own process injects nothing into the game by itself: Windows
calls it in our thread. Push-to-talk and hot-key tools use the same mechanism, and we know of no anti-cheat that bans it,
but we cannot promise what a kernel anti-cheat flags. So by default (`switcher.in_fullscreen = false`) the hook is
**uninstalled whenever a fullscreen app is in front**: during a game our process has no keyboard hook at all, nothing is
injected, and Alt+Tab out of the game is Windows'. Turning `in_fullscreen` on (it counts only while `switcher.enabled`
is on) keeps the hook and, over a fullscreen app (a game), **sends up to two unassigned key presses (`VK 0xE8`, flagged
`LLKHF_INJECTED`, our `dwExtraInfo` tag) so Windows lets the switch through** (plus the hook's own mask key at the first
Tab, see "Mask key" and "Keys that let the foreground through": three pairs per Alt+Tab at most), and **one such key
press for a dock click or dock list pick that activates an app over the fullscreen app**, **and the game's anti-cheat
sees them**; the label says it is not recommended with anti-cheat games. A **windowed** game (borderless or not, not judged fullscreen) can receive the mask key, per Alt+Tab, with the
setting on or off. Never Alt, and the raise (§2.5) **never attaches to the thread of a fullscreen app**, whether it is in
front (`AttachThreadInput` with the foreground thread) or the target: a kernel anti-cheat may read that as tampering.
When the foreground is refused to the end, the window is only put on top without activation (§2.5 step 4b), and never
over a fullscreen app on the same monitor.

### 3.4 The overlay (`switcher::overlay`)

A `popup::Content` opened by the app on the `Open` post, on the host with four small additions (§4.3):

- **Foreground at once, glass later.** At `Open` the host shows only the input window (no content, so nothing is
  visible) and takes the foreground (`Content::glass_hidden()` true). Then Alt's release, Esc and every key go to us,
  not to the app behind: no menu bar pops in that app, and the switch on release is made by the foreground process,
  which Windows always allows. The content arms the popup timer for 120 ms; on `Event::Timer` it returns
  `glass_hidden() == false` with `redraw`, and the glass, the cards and the thumbnails appear. The input window is shaped
  like the glass rectangle from the start (a click there during the first 120 ms is a click on the switcher).
- If the foreground cannot be taken (`show_popup` returns false), the session goes on without it: keys still come
  from the hook; the switch on release uses `Entitlement::Click` semantics with the attach fallback. Logged; a desktop
  check counts how often (§6).
- **Option B always**, also with `glass.mode = refraction` (`Content::refracts()` false): a refraction source takes
  about half a second to start, longer than most switcher sessions, and the look would change mid-session. [Open for
  the owner: liquid glass here later, with a warm source.]
- **Keys** from the hook arrive as `WM_APP + 0x80` posts; the app turns them into `popup::send_key(vk)` /
  session commands. With `Content::wants_alt_keys()` the host also turns `WM_SYSKEYDOWN` into `Event::Key` and an Alt
  `WM_KEYUP` / `WM_SYSKEYUP` into `Event::AltUp` (and does not pass them to `DefWindowProc`, so Alt alone never opens a
  system menu): the path the session uses if the hook died mid-session. `WM_SYSKEYUP`, `WM_SYSCHAR` and `WM_SYSCOMMAND`
  with `SC_KEYMENU` (Alt, F10, Alt+Space) are answered without `DefWindowProc` too (`popup::input::syscommand_swallowed`):
  the overlay's thread never enters menu mode. Commands are idempotent: a `Commit` from the hook and an `AltUp` from the
  window end one session once.
- Dismissal is the host's: focus lost, outside click (capture), display change, `WM_CLOSE` all cancel.

**Layout** (`window_cards::layout`, grid mode; design px at 100 %, times the monitor's DPI / 96; no scale key):

- Panel: glass, padding 18, radius 24, centred in the monitor's work area, at most 92 % of its width and 80 % of its
  height.
- Card: padding 10, radius 14; header 28 (20 px app icon, 8 gap, title 13 px, one line, ellipsis; close glyph 20 px at
  the right end on the selected and the hovered card); 8 gap; thumbnail box 256 × 160 (16:10). Cards 12 apart.
- Fit: the box shrinks in steps of 8 px wide (16:10) down to 160 × 100 until all cards fit the panel's limits; columns
  = as many as fit the width, rows in reading order, left-aligned; the panel is as wide as the widest row. Still too many
  at 160 × 100: the rows that fit are shown and the view **scrolls by whole rows** (the selection scrolls into view;
  wheel), so no thumbnail is ever cut by the panel edge.
- Thumbnail: source aspect kept, centred in the box, never above 100 %. Placeholder (minimised window without a
  preview): the app icon at 64 px in the box.
- Selected card: the pressed-strength plate; hovered: the hover plate (`visual-design.md` §4). Text and glyph colours
  follow the glass scheme like the popovers. High contrast: opaque system colours as the menus.
- Icons from `apps::icons` at the needed pixel size (`Target` from the window's `AppId`, as the dock does for a
  running app); a disc until the icon worker answers, then a redraw.
- Upper bound: with the 92 % × 80 % limits a 2560 × 1440 monitor holds 8 × 5 = 40 cards at the minimum size; at most 40
  thumbnails are ever registered (visible rows only).

**Thumbnails** (`window_cards::thumbs`): registered when the glass appears (never in a quick tap), one per visible
card, re-laid on scroll, released for cards that leave the view and all at close (`Drop`). Cost while open: DWM composes
each live source scaled into the overlay (a few hundred KB of composition per thumbnail, GPU time in DWM proportional to
the sources' frame rates) [U: measure once with 20 windows]; zero when closed: the thumbnail layer window is destroyed
with the overlay.

### 3.5 Session state (`switcher::session`, pure)

`Session { entries: Vec<Entry>, selected, first_visible_row, shown, origin_front }` with `apply(cmd) -> Outcome`:
`Open { reverse }`, `Next`, `Prev`, `Key(vk)`, `Hover(i)`, `Click(i)`, `CloseClick(i)`, `Wheel(rows)`, `Timer`,
`Commit`, `AltUp`, `ListChanged(entries)`. Outcomes: `Redraw`, `Show`, `Activate(hwnd)`, `Close(hwnd)`, `Cancel`,
`Nothing`. `ListChanged` keeps the selection on the same window, else the nearest index; an empty list cancels.
The app writes `acked` (and `ended` when the session finishes for any reason) to the hook's atomics.

### 3.6 The window list

`Tracker::switch_list()` (§2.7): the tracked windows (the taskbar rule of §6.2: visible, unowned or
`WS_EX_APPWINDOW`, not a tool window, not cloaked so this virtual desktop only, not ours, not a shell window), most
recently activated first (the model's MRU; at start-up the scan's z-order), **of every monitor, not filtered** (owner,
2026-12-06, revised: the first version kept only the windows of the monitor the overlay opens on). A list pushed during
the session (a window came or went) is the same unfiltered list. Minimised windows are listed at their MRU place.
Windows 11's options "all desktops" and browser tabs are not offered. **An empty list (no window at all) does nothing**:
no overlay, the session ends at once (`ended`), Alt's release does nothing.

**MRU catch-up.** The model's MRU changes when the foreground event is taken, which can come after the next Alt+Tab. At
`Open` the app first takes the window in front as the most recent one when the model lacks it
(`Tracker::sync_foreground`, `Model::lags_behind`); the event, when it comes, changes nothing.

**Session log line.** One `info` line per session in `dbb-shell.log`, when the overlay closes (`switcher::trace`): the
session number, how it ended (switched to which window and entry, `Activation`, the `Way` of the activation, cancelled,
or closed by the host), the window in front, the list size, whether the glass showed, the ms from the first Tab to Alt's
release (the hook's tick) and how long the app took to take `Open`. A session that never opened (too old, empty, error)
and an Alt release for a session with no overlay are `info` lines too.

### 3.7 Switching on release

`Commit` (or `AltUp`, `Enter`, a click): `focus::bring_to_front(selected, Entitlement::Foreground)` inside the
content's event handler, **then** the popup closes with `gives_foreground()` true (the host must not hand the
foreground back) and the thumbnails go. Selected window = the window in front already and not minimised: nothing to
do, the popup closes and the host's restore is skipped. Cancel: the host's normal close, which gives the foreground back
to the window that had it.

**The raise** (`glass_window::raise`, pure plan `attach_plan`). 1. The plain `SetForegroundWindow` (our overlay is the
foreground process, which Windows allows), checked with `GetForegroundWindow`. 2. Refused: join another thread's input
state for one call (`AttachThreadInput`, `BringWindowToTop`, `SetForegroundWindow`, detach): the foreground window's
thread when another program is in front, then the **target's** thread; when our own overlay is in front, the target's
thread is the only one left to join. Never a hung thread, never the thread of a fullscreen app (in front, or the target:
a minimised one is judged on its restored frame), and no `BringWindowToTop` over a fullscreen app on the target's
monitor. 2b. Over a fullscreen app of another process, with `switcher.in_fullscreen` on and a pair left: one mask key and the plain
call again, before the attach (§3.3, "Keys that let the foreground through"). 3. Refused again: `focus` schedules one retry on a one-shot timer (`msgs::TIMER_ACTIVATE_RETRY`, `RETRY_MS` =
25 ms, so the overlay is gone), made only while the user's input is still the gesture that chose the window: the last
input (`GetLastInputInfo`) is at most `INPUT_GRACE_MS` (300 ms) after the tick of Alt's release (the hook's `Commit`,
`Entitlement::Switch { commit }`; the refusal's tick when the window was chosen with the mouse or Enter), as for a dock
click, so the keys that come up after Alt (Tab, Shift) do not cancel it, and only once (the retry never schedules
another). A retry that is refused too brings the window to the top without activating it (§2.5 step 4b), unless that
would cover a fullscreen app in front on the same monitor. The retry logs its own line
(`activate 0x..: retry after the refusal: ...`). Never `SwitchToThisWindow`.
The session's log line carries the steps: the foreground before (window, pid, ours or not), `GetLastError` after the
refused call, whether the foreground thread was in menu mode (`GetGUIThreadInfo`), each attach and its result, the
foreground after, and `retry in 25 ms` when one was scheduled.

### 3.8 Settings

| Key | Default | Meaning | Settings window |
|---|---|---|---|
| `switcher.enabled` | false | Our switcher on Alt+Tab (installs the keyboard hook) | General > Alt+Tab: "Use the dbb window switcher for Alt+Tab". Description: "Shows your open windows on glass while you hold Alt and press Tab. Windows' own switcher still opens over admin windows, the sign-in and lock screens, and full-screen games." |
| `switcher.in_fullscreen` | false | Keep the hook while a fullscreen app is in front | Same group: "Also over full-screen games". Description: "Off is the default and recommended (no keyboard hook while a full-screen app (a game) runs, which is safest with anti-cheat software); on, Alt+Tab over a full-screen app (a game) sends up to three unassigned key presses (0xE8), and a dock click or window-list pick over one sends one, so Windows lets the switch through, and the game's anti-cheat sees them, so it is not recommended with anti-cheat games." Usable only while the first is on |
| `dock.multi_window_click` | `"list"` | `list` \| `recent` (§2.3) | Dock > Clicks: "Clicking an app with several windows": "Shows its windows" / "Brings the last one forward" |
| `dock.hover_previews` | `true` (code and release defaults; in presets) | bool (§2.4b) | Dock > Icons: "Window previews on hover" |

Presets (`settings-presets.md` 2.2): `dock.multi_window_click` goes to `PRESET_KEYS`; `switcher.enabled` and
`switcher.in_fullscreen` go to `LOCAL_KEYS` (a pasted preset must never install a keyboard hook).

## 4. Shared parts

### 4.1 `window_cards` (dbb-shell)

`layout.rs` (pure): `layout(cards: &[CardIn { aspect, has_thumb }], mode: Row | Grid, limits: Limits, dpi) ->
CardsLayout { panel, cards: Vec<CardRects { card, header, icon, title, close, thumb_box }>, list_mode, rows,
cols, visible_rows }` and `fit_thumb(source: (i32, i32), box) -> Rect`. `paint.rs`: plates, icons, titles and close
glyphs into a `GlassWindow` (the popovers' z values `Z_PLATE` … `Z_TEXT`). `thumbs.rs`: the layer window and one
`dbb_win::thumbnail::Thumbnail` per visible card; `sync(&CardsLayout, sources, origin)` registers, moves and releases.

### 4.2 `dbb_win::thumbnail`

`Thumbnail` (RAII): `register(dest, src) -> Result<Self>` (`DwmRegisterThumbnail`), `source_size()`
(`DwmQueryThumbnailSourceSize`), `place(dest: Rect, opacity: u8, visible: bool)` (`DwmUpdateThumbnailProperties`, told
only when it changed, `fSourceClientAreaOnly` false), `Drop` unregisters. `ThumbLayer`: the destination window, made with
the mirror window's recipe (`backdrop::mirror_window`: `WS_POPUP`, `WS_EX_TOPMOST | TOOLWINDOW | NOACTIVATE | LAYERED |
TRANSPARENT | NOREDIRECTIONBITMAP`, alpha 255, `HTTRANSPARENT`, `MA_NOACTIVATE`), sized to the panel, shown without
activation and raised to the top of the topmost band after the popup's windows are shown or activated
(`Content::opened` and after every activation). Click-through, so its place above the input window does not matter. A
separate window because DWM draws a thumbnail over its destination's content and the glass window's content is a
composition tree whose stacking with thumbnails is not documented [U]; the mirror proves the layer recipe works [M:
`backdrop`]. The placeholder rule is `backdrop::fidelity::is_placeholder` (already `pub`).

### 4.3 Popup host additions (`popup`)

- `Content::refracts() -> bool` (default true): false keeps the popup in option B.
- `Content::glass_hidden() -> bool` (default false): asked at open and after every redraw; true shows only the input
  window (activation as usual).
- `Content::wants_alt_keys() -> bool` (default false): `WM_SYSKEYDOWN` → `Event::Key`, Alt up → `Event::AltUp`,
  neither passed to `DefWindowProc`. Off: as today (Alt+F4 still closes a menu).
- `Event::MiddleDown { x, y }`, `Event::MiddleUp { x, y }` for `WM_MBUTTON*` (today they arrive as non-primary
  `MouseDown` / `MouseUp`); every existing content treats them as it treated the non-primary button (the builder checks
  each `match`).
- `popup::send_key(vk)`: delivers `Event::Key(vk)` to the active popup (the switcher's hook path).
- `Content::engages() -> bool` (default true): a press on a pinned popup makes it take the foreground. False for the hover
  preview (§2.4b), which never activates.

## 5. Code map (new and changed modules)

| Module | New / changed | Holds |
|---|---|---|
| `dbb-shell` `apps::focus` | new (`apps/focus.rs`, `apps/focus/tests.rs`) | §2.5 |
| `dbb-shell` `apps::click` | new (`apps/click.rs`, `apps/click/tests.rs`) | §2.3 table; `ClickInput`, `ClickAction` (moves out of `launch`) |
| `dbb-shell` `apps::launch` | changed | `run` performs the new actions; `LaunchElevated` (`runas`); `activate` calls `focus`; `click_action`/`raise_plan` removed with their tests (replaced) |
| `dbb-shell` `apps::model`, `apps` (`WindowInfo`), `apps::hook` | changed | `opened`, `switch_list`, `SwitchEntry`; `bring_forward` uses `focus` |
| `dbb-win` `thumbnail` | new (`thumbnail/mod.rs`, `thumbnail/layer.rs`, `thumbnail/tests.rs`) | §4.2 |
| `dbb-shell` `window_cards` | new (`mod.rs`, `layout.rs`, `layout/tests.rs`, `paint.rs`, `thumbs.rs`) | §4.1 |
| `dbb-shell` `popup` | changed | §4.3 |
| `dbb-shell` `popover::window_list` | new (`popover/window_list.rs`, `popover/window_list/tests.rs`) | §2.4 content; `Request::Windows { anchor }` in `popover` |
| `dbb-shell` `dock::input`, `dock::ui` (after the style pass: `dock/ui/pointer.rs`) | changed | middle button and `MK_*` modifiers in `Mouse`; `Effect::Click { item, button, shift, ctrl }`; `click` builds `ClickInput`; list toggle |
| `dbb-shell` `switcher` | new (`mod.rs`, `hook.rs`, `keys.rs`, `keys/tests.rs`, `session.rs`, `session/tests.rs`, `overlay.rs`) | §3 |
| `dbb-shell` app (`app.rs`, after the style pass `app/proc.rs`, `app/shell.rs`, `app/popovers.rs`) | changed | `WM_APP + 0x80/0x81`, `switcher::sync`, list and switcher updates on apps deltas, `REINSTALL` triggers |
| `dbb-config` | changed | the three keys, defaults, ranges, preset lists |
| `dbb-settings` | changed | the rows of §3.8 |

Message ids `WM_APP + 0x80` (switch commands) and `+ 0x81` (hook thread lifecycle): clear of the ids listed in
`popover` (`WM_APP_POPOVER_OPEN` comment); the builder checks `msgs` and `media-player.md` for a clash and moves both
together if needed.

## 6. Build plan

Each package: its own worktree and branch, disjoint files, `cargo check -p` while editing, `cargo test -p` and
`cargo clippy -p` for its crates once at the end, commit with `git commit -- <paths>`. No desktop tests in the
packages; the owner checks at the end are listed separately. If the style pass has split a file named here, edit the
module the split map gives (`code-structure.md` "Split maps"); if both packages of a wave would edit one unsplit file
(`app.rs`), they run one after the other.

**Wave 1** (parallel)

| Pkg | Files | Work | Acceptance |
|---|---|---|---|
| WS-A config | `crates/dbb-config/**` (settings struct, parse, defaults; `preset::keys` lists if that module exists, else a note in the commit) | `switcher.enabled`, `switcher.in_fullscreen` (bools, false), `dock.multi_window_click` (`list` \| `recent`, unknown → `list` with a warn) | `cargo test -p dbb-config`: defaults, round trip, bad value falls back; preset lists cover the keys (the existing leaf test passes) |
| WS-B apps | `dbb-shell/src/apps/{focus.rs, focus/tests.rs, click.rs, click/tests.rs, launch.rs, model.rs (+ its tests file), mod.rs, hook.rs}` | §2.3, §2.5, §2.7; `actions::exec` keeps calling `launch::activate` | Pure tests: every row of the §2.3 table (one test per row, plus: dead/cloaked windows dropped before the table; Ctrl+click wraps; a dialog in front counts as its owner in front; `recent` reproduces the old tests); `focus::plan`: grant, attach only with last input and no hang, restore after foreground, nothing for a front non-minimised window, popup chosen when enabled and visible; model: `opened` stable across `Seen`, `switch_list` in MRU order with minimised ones in place. `cargo clippy -p dbb-shell` |
| WS-C thumbnail | `crates/dbb-win/src/thumbnail/**`, the `mod thumbnail;` line of `dbb-win/src/lib.rs` | §4.2 | Pure: change detection (a second identical `place` tells DWM nothing). One offscreen test: a `ThumbLayer` can be made and destroyed (the mirror's test pattern). `cargo test -p dbb-win thumbnail` |
| WS-D switcher input | `dbb-shell/src/switcher/{mod.rs, hook.rs, keys.rs, keys/tests.rs}`, the `mod switcher;` line of the crate root | §3.3: thread, lifecycle posts, machine, re-install on the two WinEvents and `REINSTALL`; `switcher::sync(wanted)`; no UI yet (the app wiring is WS-H) | `keys` tests: each row of the §3.3 table; Alt from `LLKHF_ALTDOWN` only; Win+Tab, Ctrl+Alt+Tab, AltGr+Tab pass; stale after 300 ms passes the next key and clears on a later ack; `ended` returns to idle; Alt up is never swallowed. A lifecycle test like the tray's (start, stop before ready, stop after ready: one `EV_ENDED`) without installing a hook (`hook: bool` in the thread's start options) |
| WS-E popup host | `dbb-shell/src/popup/**` (the module that holds the window procedure and `Content`) | §4.3 | `cargo test -p dbb-shell popup`; existing menus and popovers compile with the defaults; middle-button mapping covered by the raw-message decode tests |

**Wave 2**

| Pkg | Files | Work | Acceptance |
|---|---|---|---|
| WS-F window cards | `dbb-shell/src/window_cards/**`, its `mod` line | §4.1 (uses WS-C) | `layout` tests: row mode fits or shrinks to 140 × 88 then list mode; grid shrinks to 160 × 100 then scrolls by whole rows; DPI 144 scales every size by 1.5; `fit_thumb` keeps the aspect and never upscales; panel within 92 % × 80 %; at most 40 visible cards on 2560 × 1440 |

**Wave 3** (parallel; serial if `app.rs` is not split yet)

| Pkg | Files | Work | Acceptance |
|---|---|---|---|
| WS-G dock list | `dbb-shell/src/popover/{window_list.rs, window_list/tests.rs}`, `popover/mod.rs` (`Request::Windows`, mod line), `dock/input.rs`, `dock/ui.rs` (pointer part), the dock input window's procedure (forward `WM_MBUTTONDOWN/UP`), the app's apps-delta handler (one `window_list::update` call) | §2.3 wiring, §2.4 | Pure: `dock::input` decodes middle button and `MK_SHIFT`/`MK_CONTROL`, a middle press-release on one icon is one `Click { button: Middle }`, no drag from the middle button; `window_list` content: pick of the front card minimises, of another activates, Delete closes, list updates keep focus; toggle: a press on the icon of the open list closes it and swallows the click. Docs: update `shell-design.md` §6.1 click rows and `visual-design.md` §1 "Click on the app in front with several windows" to point here |
| WS-H switcher UI | `dbb-shell/src/switcher/{session.rs, session/tests.rs, overlay.rs}`, the app's message dispatch, settings, foreground/fullscreen and session (WTS, power) handlers, `msgs` if an id moves; `crates/dbb-settings/**` rows | §3.1, §3.4 to §3.8 | `session` tests: initial selection (front in list, not in list, one entry, reverse), wrap, Up/Down by column, hover selects, quick tap activates without `Show`, Esc cancels, Delete/W close, `ListChanged` keeps selection or nearest, empty list cancels, stale `Open` ignored but acked; `wanted` recomputed (pure helper) for enabled × locked × fullscreen × in_fullscreen |

**Owner desktop checks** (after wave 3, once, on the owner's PC with the owner present; secondary monitor where
possible; not by agents):

1. Dock, one window: click activates from minimised and from behind; click again minimises (with animation). A
   window with a modal dialog: the dialog comes forward. A UWP app (Calculator, Settings) restores and takes the keyboard.
2. Dock, two windows: the list opens above the icon, thumbnails live; pick, middle click, Delete, close glyph; picking
   the front card minimises it [U of §2.1].
3. Middle, Shift, Ctrl+Shift (UAC prompt), Ctrl+click cycling.
4. `dbb` debug log: every activation logs `Plain`, or `Attached`; count any `Failed` over a day of use.
5. Switcher on: quick tap swaps the last two windows without a flash; hold shows the glass; Tab, Shift+Tab, arrows,
   mouse, Esc, Delete/W; Alt release in Notepad and Firefox opens no menu bar.
6. An elevated window in front (an admin terminal): Alt+Tab shows Windows' switcher; then a normal window: ours.
7. VALORANT (or any fullscreen game) in front: Alt+Tab is Windows'; the log shows `switcher hook: uninstalled
   (fullscreen front)`; after leaving the game it is installed again.
8. Kill the UI process during a held Alt: the next Tab opens Windows' switcher. Lock and unlock: ours again.
9. Idle cost: with the switcher on and nothing typed, the hook thread uses no CPU (Process Explorer, 60 s); with the
   switcher open over 20 windows, DWM GPU time noted once.
10. Log the class of Windows' switcher window once (for §3.3's foreground filter) and whether
    `EVENT_SYSTEM_SWITCHSTART` arrives on build 26300.
11. Admin helper (§2.8; the owner clicks the UAC prompts, an agent never does): build `dbb-admin-helper`, `dbb-shell`
    and `dbb-settings` into one folder (`cargo build -p dbb-admin-helper -p dbb-shell -p dbb-settings`, then run from
    `target\debug`), start dbb-shell, open the settings window, General > Admin windows, switch the toggle on and approve
    the UAC prompt: the status line says the helper is installed. Check `%ProgramFiles%\desktop-but-better\` holds
    `dbb-admin-helper.exe` and `admin-helper.cfg`, and Task Scheduler holds the task `desktop-but-better admin helper`
    (no trigger). The log shows `admin helper: connected (pid N)` within seconds. Start Task Manager (approve its
    prompt), click its dock icon from behind, again to minimise, again to restore: the log shows
    `admin helper: activate 0x..: Ok: plain ok` (or `attach ...: taken`), `minimize ... Ok: minimise queued`, and `restore ...`.
    With the toggle off the same clicks log `window of an elevated process ... admin helper off`. Quit dbb-shell:
    the helper process ends at once (Task Manager > Details). Switch the toggle off and approve: the files and the task go.

## 7. Decisions made (design agent, 2026-12-06)

1. Several windows: a **glass window list** with live thumbnails (Windows' combined-button behaviour), not cycling:
   it is what "behaves like the Windows dock" means, it shows every window at once (cycling needs n clicks and gives no
   overview), and it shares its cards and thumbnails with the switcher. Cycling stays on Ctrl+click. The owner's
   earlier rule ("minimise all", `visual-design.md` §1, 2026-12-04) remains as `dock.multi_window_click = "recent"`.
2. Clicking the card of the window that was in front minimises it [U: as Windows].
3. Middle click and Shift+click: new instance; Ctrl+Shift+click: as administrator (path targets only); Ctrl+click:
   cycle in `opened` order from the front window, else the most recent.
4. "In front" is read from `GetForegroundWindow` (root owner) at the click, not from the model.
5. Activation order: grant → `SetForegroundWindow` on the last active popup → attach fallback (unchanged rule) →
   `SW_RESTORE` if minimised. `SwitchToThisWindow` and the Alt key trick are rejected.
6. No custom minimise target (`HSHELL_GETMINRECT`): DWM animates as it does today.
7. Alt+Tab capture by `WH_KEYBOARD_LL` on a dedicated high-priority thread; `RegisterHotKey` is refused ([M]).
8. The overlay takes the foreground at the first Tab (glass hidden for 120 ms); a quick tap switches without showing.
9. Per-window list, MRU order, this virtual desktop; opens under the cursor, lists every window of every monitor
   (owner, 2026-12-06, revised; the empty-monitor rule and `switcher::monitor` are gone).
10. Close keys: Delete and W; Q unused. Hover moves the selection.
11. Option B glass for the switcher even in refraction mode; the dock list follows `glass.mode` like other popovers.
12. Hook uninstalled while a fullscreen app is in front (default), on lock, and when the setting is off; re-installed
    on Windows' switcher appearing, unlock, resume and display change. A UI that has not taken a session within 300 ms
    hands Alt+Tab back to Windows.
13. Thumbnails in a separate click-through layer window (mirror recipe), at most one per visible card, released on
    close.
14. Keys: `switcher.enabled`, `switcher.in_fullscreen` (local, not in presets), `dock.multi_window_click` (in presets).

## 8. Risks and open questions

| Risk | Mitigation |
|---|---|
| Our process may not count as "received the last input" for a key the hook swallowed, so taking the foreground at `Open` could be refused [U] | The attach fallback (the user's key is the last input); the session works without the foreground (keys come from the hook); check 4/5 counts refusals. If refusals are common, the next step is measured, not guessed |
| Windows 11 no longer raises `EVENT_SYSTEM_SWITCHSTART` or the switcher class differs | Two independent signals; check 10. Without either, re-install still happens on unlock, resume and display change, and Windows' switcher works meanwhile (R3 holds) |
| A kernel anti-cheat flags a process with a keyboard hook | Hook absent while a fullscreen app is in front (default); off by default overall |
| DWM thumbnail of a minimised window is a placeholder | App icon in the box (designed in) |
| Popup host changes touch every content (`MiddleDown/Up`) | Defaults keep behaviour; WS-E checks each `match` |
| `ShowWindowAsync` / `WM_CLOSE` refused for elevated windows | Activate, minimise and restore go to the admin helper (§2.8, opt-in); `WM_CLOSE` stays refused and logged. The helper makes no plain `SetForegroundWindow` (it would be refused and flash the taskbar, §2.8); its attach to the foreground thread is the way, and check 11 confirms it |
| Large lists: 40 live thumbnails cost DWM GPU time while open | Visible rows only; nothing when closed; measured once (check 9) |

Open for the owner (none blocks the build): liquid glass for the switcher; thumbnails on dock hover (Windows shows them
on hover too; we keep the name label); "all desktops" in the switcher.
