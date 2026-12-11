# Window switching: dock clicks and the Alt+Tab switcher

Status 2026-12-06: spec, nothing built. **2026-12-07: the activation ladder (2.5, 2.8, 3.3) was rebuilt as option C of
`proposals/fullscreen-activation.md` (owner decision): one escalating ladder for every activation, over a fullscreen game too.
The rules "never `AttachThreadInput` to a fullscreen app's thread", "never a real Alt key" and "never raise a window over a
fullscreen app on its monitor" are gone; the rest of this document is brought up to date where they were written.** Owner's words: "make sure that when we open / click to bring an app to the front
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
2. **One activation routine** (`apps::focus`, the ladder of the crate `dbb-activate`) for the dock, its menus, the window list,
   the switcher and the popups' own foreground: grant the target's process, restore a minimised window first, then escalate: a
   plain `SetForegroundWindow` on the window's last active popup, an `AttachThreadInput` to the foreground thread (a fullscreen
   game's too), a tagged Alt tap (Alt, an unassigned key, Alt) and a plain call, last a z-order raise without activation; each step checked
   with a short bounded wait on a thread of its own. The steps beyond the plain call run only while the user's input is still
   the last one. The front check reads `GetForegroundWindow` at the click, not the model. An elevated window (or front) goes
   to the opt-in admin helper, which runs the same ladder elevated. Owner decision 2026-12-07 (option C of
   `proposals/fullscreen-activation.md`): it works over a fullscreen game, at the anti-cheat risk the owner accepted.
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
- R2. Never steal focus except as the direct answer to the user's input (a click, Alt+Tab). Activation **may synthesise
  input** (owner decision 2026-12-07, replacing "never synthesises input" of 2026-12-06): the last step of the activation
  ladder injects a tagged Alt tap (Alt, VK 0xE8, Alt; 2.5), over a fullscreen app too, and joins the input state of the
  foreground thread, a game's included; it runs only while the user's input is still the last one. The switcher's hook also
  injects one unassigned key (`VK 0xE8`, our tag), down and up (3.3, "Mask key"), the menu mask key on an Alt+Tab; over a
  fullscreen app it goes only with "Use in fullscreen apps" (`switcher.in_fullscreen`, off by default, and only while
  `switcher.enabled` is on). The menus use the same ladder as a dock click. The game's anti-cheat sees the attach and the keys.- R3. Alt+Tab must never become dead: a crash, a hang, a hook removed by Windows or a slow UI must leave Windows'
  switcher working, at worst after one lost keystroke.
- R4. Games (VALORANT, anti-cheat, fullscreen): by default no keyboard hook while a fullscreen app is in front. (Narrowed 2026-12-07:
  the activation of a window over a game is no longer limited, 2.5 and 3.3.)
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

### 2.2 What the code did (commit 5a4026a and before; history: 2.5 is the code now)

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

### 2.5 Activation: `apps::focus` and the ladder (`dbb-activate`)

One routine for every "bring this window forward" of the shell: dock click, dock list pick, dock and top-bar menu
window rows (`actions::exec` through `launch::activate`, kept as a thin wrapper), a launched app's first window
(`apps::hook::bring_forward`), the switcher, and the popups taking their own foreground (`glass_window::popup::take_foreground`:
the switcher overlay, the window list, the menus). All of them run **one escalating ladder** that brings the window to the front
whatever is in front, **a fullscreen game included** (owner decision 2026-12-07, option C of
`proposals/fullscreen-activation.md`; the owner knew it carries the highest anti-cheat exposure of the three options). The
ladder is the crate `dbb-activate` (`crates/dbb-activate`): pure over the trait `ladder::Os` (tested with a fake), the Windows
calls in `WinOs`; dbb-shell and the admin helper (§2.8) run the same code.

```rust
// dbb-shell, apps::focus
pub enum Entitlement {
    /// A popup of ours holds the foreground (window list): Windows always lets the foreground process set it.
    Foreground,
    /// The Alt+Tab overlay; `commit` = the hook's tick of Alt's release.
    Switch { commit: Option<u32> },
    /// The user's click on one of our no-activate windows; `at` = `GetMessageTime()` of the click.
    Click { at: u32 },
}
pub struct Live { pub alive: bool, pub visible: bool, pub cloaked: bool, pub minimized: bool }
pub fn probe(hwnd: Hwnd) -> Live;
pub fn front_root() -> Hwnd;                       // GetAncestor(GetForegroundWindow(), GA_ROOTOWNER), 0 for none
pub fn plan(f: &Facts) -> Option<Plan>;            // pure: what to do, from the facts read at the call
pub fn bring_to_front_as(hwnd: Hwnd, e: Entitlement, who: &'static str) -> Activated;
pub fn minimize(hwnd: Hwnd);                       // ShowWindowAsync(SW_MINIMIZE)
pub fn close(hwnd: Hwnd);                          // PostMessageW(WM_CLOSE)

// dbb-activate
pub fn first<O: Os>(os: &mut O, req: &Req) -> Report;               // restore + plain call: no pause
pub fn finish<O: Os>(os: &mut O, req: &Req, first: Report) -> Report; // attach, keys, z-order raise, with the waits
pub fn run<O: Os>(os: &mut O, req: &Req) -> Report;                  // both
```

`Facts`: `live`, `front_is_target` (`front_root() == hwnd`), `popup` (`GetLastActivePopup(hwnd)` when it differs, is visible and
enabled), `click_is_last_input` (`Entitlement::Click` and `!pending::input_after_click(last, at)`; always true for `Foreground` and
`Switch`). `Plan { foreground_to, grant }`.

**The ladder** (`dbb-activate::ladder`; after each of steps 2 and 3 the caller's thread checks `GetForegroundWindow` and pauses 1 ms
at a time, at most `WAIT_TICKS` = 10 times, until the target is in front: the return value of `SetForegroundWindow` is not
trusted, and it reports success for some refusals):

0. **Restore.** A minimised target is restored **first**, with `ShowWindowAsync` (queued; never a call that waits on
   another process, so a hung window cannot stall the caller: the one difference from a synchronous `ShowWindow`). **Entitled**
   (the input that entitles us is still the last one; in the helper, `escalate`): `SW_RESTORE`, which puts a window that was
   maximised before it was minimised back to maximised and activates it. **Not entitled**: `SW_SHOWNOACTIVATE` (the window shows
   in its last size and position, nothing is activated), because a refused `SW_RESTORE` flashes the taskbar button, which can bring
   up the hidden Windows taskbar. Neither is sent to a window that is not minimised (it would un-maximise it), nor when the caller
   already queued the restore (`Req::restore` off: the admin helper after the shell's first half, §2.8). The grant of step 1
   is made before it, so the app's own activation code succeeds.
1. **Plain** `SetForegroundWindow(target)`, checked at once. The target is the window's last active popup when it is visible and
   enabled (a modal dialog), else the window. Not made by the admin helper (§2.8).
2. **Attach.** `AttachThreadInput` to the thread of the foreground window **whatever it is** (another program's, a fullscreen
   game's: no fullscreen rule), `BringWindowToTop` and `SetForegroundWindow` while attached, then the detach, then the wait. With no
   other program in front (none, or any window of **our own process**, whatever its thread: the ladder's thread is not the UI
   thread) the target's thread is joined instead. A hung thread is never joined (the call would wait on it): the step is skipped
   with `no attach: front thread hung | target hung | no thread to join`. **The UI thread never attaches to the front thread**
   (`waits` = 0): a front window stuck in a call that `IsHungAppWindow` does not flag yet (a game loading) would stall the
   attach, and nothing bounds it, so the step is skipped with `no attach: the UI thread does not join the front thread` and the
   keys go straight on (without an attach the deactivation is posted to the game, not sent). **On an activation thread**
   (`waits` > 0) the front window is first probed with `SendMessageTimeoutW(front, WM_NULL, SMTO_ABORTIFHUNG, 50 ms)`; one that
   does not answer is skipped with `no attach: front window does not answer` and the keys go instead. The probe bounds only
   itself: the attach after it is not bounded. The target's own thread (no other program in front) is joined on either kind of
   thread, with no probe. **The detach happens on every path** out of the step (a
   guard that also runs on a panic; tested with a fake that counts attaches and detaches over every outcome); a refused detach
   is tried once more, and `(detach failed)` is logged only when both were refused.
3. **Keys.** One `SendInput` of **Alt down, VK 0xE8 down, VK 0xE8 up, Alt up**, every event tagged `dwExtraInfo` =
   `dbb_activate::LADDER_TAG` ("DBLD"). The Alt makes Windows count the process as the one that received the last input; the
   unassigned key 0xE8 between Alt's two events keeps the app in front from opening its menu (a lone Alt tap does; Alt down, Alt
   up and then another key would not stop that, and Ctrl, which games use for crouch, is not used). Then a plain
   `SetForegroundWindow` again; when that is refused and the thread may wait, **one more plain call after the first pause** (the
   system handles the keys a moment after `SendInput` returns; the pause counts as the first of the wait), then the rest of the
   wait. Never while an attach is held (the step runs after the detach). **Held
   modifiers**, read with `GetAsyncKeyState` right before: Alt already held, only the 0xE8 down and up are sent; Shift, Ctrl or
   Win held, no key is sent (`no keys: Shift held`, then the z-order raise), so the tap never makes a shortcut with the user's. A
   `SendInput` that took only part of the sequence is followed by the key-ups of every key that went down. `SendInput` reports
   nothing for a key dropped by User Interface Privilege Isolation, so `sent` is not proof. dbb-shell's own Alt+Tab keyboard hook
   skips **exactly the injected events that carry the tag** (`switcher::rules::is_own_key`: injected and `extra` = the mask key's
   tag or `LADDER_TAG`; the admin helper's keys carry the same tag): they must not read as the user's Alt, which would end an open
   session, while another program's injected Alt, or the user's own key typed during the call, still reaches the hook.
4. **Last resort** (`Way::Raised`). When every step failed and the input that entitles us is still the last one, the window is
   brought to the top of the z-order **without activating it** (`SetWindowPos(HWND_TOP | HWND_TOPMOST for a window that already is
   topmost, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS)`, for the window and its dialog; a target
    still minimised that no restore was queued for is shown with `SW_SHOWNOACTIVATE`, never a second `SW_RESTORE`):
   it shows on its monitor, and nothing in it can minimise or deactivate the game. No fullscreen rule: an explicit activation
   raises a window over a fullscreen app on its monitor too.

**Entitlement.** The ladder is the answer to the user's input (R2), so beyond the restore and the plain call it runs only while
that input is still the last one (`Plan::grant`: `Entitlement::is_last_input`, which allows `INPUT_GRACE_MS` for the mouse and
the keys to settle after the gesture). It is read at the call and again, from the ladder's thread, before step 2 and before the
keys of step 3 (`Os::entitled`: `GetLastInputInfo` against the click, Alt's release for the switcher, else the call). With other
input since, Windows is left to flash the button after the plain call (`other input since: nothing beyond the plain call`). The
check also fails for a thread of an **older activation** once a newer one has started (a global activation number): the old one
must not pull its window up behind the new one. The number is taken **once per activation, in `focus::start`, before the plan
and only when the activation is entitled** (`Facts::click_is_last_input`), so an activation that finds nothing to do (its window
is already in front) and one handed to the admin helper (an elevated target) are counted, and an activation that may do no more
than the plain call is not: it never cancels the thread of a newer entitled one. The guard of the ladder is built from that
number when entitled; otherwise it always says no. The number goes with the hand-over to the helper (`Job::Activate`), and the
worker drops the job at the call when a newer activation has started meanwhile. The popups that take their own foreground use
the same check (`focus::activation_guard`: a number of their own), anchored at their call.

**Threads (R5).** The first half (`ladder::first`: the restore and the plain call) runs on the UI thread, in the handler of the
input: the plain call is the one that works when the process was entitled (the held overlay, a Start that closed), and the
overlay closes right after it as before. When it is refused and the activation is entitled, the second half
(`ladder::finish`: steps 2 to 4 with their waits) runs on a thread of its own (`dbb-activate`, one per activation, so a stuck call
never holds the next one); the UI thread's call returns `Way::Queued`, and that thread logs the activation's line when it is
done. A window of an elevated program (or an elevated or protected foreground window) goes to the admin helper instead (`Way::Delegated`, §2.8).
The popups taking their own foreground (the overlay at open, the window list, menus) need the answer and the keyboard focus at
once, so they run the whole ladder on the UI thread with **no pause** (`Req::waits` = 0: each step is checked once, which is
enough because `SetForegroundWindow` and the attached call change the foreground before they return). The UI thread **never
attaches to the front thread** (step 2): `SendInput` is the one call that can take time there, and a hung front thread is never
joined. Measured on this PC
(2026-12-07, `cargo test` timing of the same calls, no activation): a `dbb-activate` thread starts in 16 to 450 µs (one
12.8 ms outlier on a cold, loaded run); one 1 ms pause lasts 1.0 ms at best, 3.2 ms on average and 20 ms at worst (timer
granularity and load); ten pauses 14 ms best, 31 ms on average, 63 ms worst. Worst case of the ladder's own waits: two
steps of ten pauses, 20 pauses, about 60 ms on average and 130 ms at worst, **on the activation's thread, never on the UI
thread**; with the plain call or an attach that works there is no pause at all.

**Grant.** `AllowSetForegroundWindow(pid)` for the window's process and, for an `ApplicationFrameWindow`, for the process of its
`Windows.UI.Core.CoreWindow` child (`FindWindowExW`), made before the ladder when entitled. It lets the app's own activation
code (the restore, a frame handing focus to its content process) succeed instead of flashing. `ASFW_ANY` stays for launches only
(unknown pid, `launch::allow_foreground`).

**Not done.** `LockSetForegroundWindow(LSFW_UNLOCK)` before the plain call was measured refused with error 5 (2026-12-06, over
Fortnite): only the foreground process may unlock. `SwitchToThisWindow` ("not intended for general use"),
`LockSetForegroundWindow(LSFW_LOCK)` and `SystemParametersInfo(SPI_SETFOREGROUNDLOCKTIMEOUT)` (system wide) are not used. **Start in
front:** an *open* Start holds the foreground and the click waits for it (`dock::menus::activate`, `dock::start_gate`: close it
with the shell's `SC_TASKLIST` post, activate when `WM_APP_FOREGROUND` shows Start left the foreground, or after
`start_gate::WAIT_MS` = 300 ms); a *closed* (cloaked) Start in front is not waited for: the ladder runs as usual.

**The log.** One `info` line per activation, named by who asked (`dock click`, `menu`, `media`, `window list`, `switcher`,
`launched app`), from the UI thread when it was done there and from the activation's thread when it was queued:
`<who>: activate 0x..: <Way>; <n> ms after the click; call took <m> ms[, ladder thread took <k> ms]; front before 0x.. pid N
(ours|other); <steps>; front after 0x.. pid N`. The steps are `restore [without activation] queued|refused`, `plain ok | plain refused (error E)`,
`other input since: nothing beyond the plain call`, `no attach: ...`, `attach front|target thread T: taken | refused (error E) | not
attached [(detach failed)]`, `no keys: Shift+.. held`, `inject Alt tap|key tap: sent|not sent, plain taken|refused`, `z-order raise without activation:
queued|refused`. `Way` is `Plain`, `Attached`, `AttachedTarget`, `Injected`, `Raised`, `Delegated` (the helper's reply is logged
when it comes), `Queued` (only in the switcher's session line: the activation's own line follows) or `Failed`. `<n>` is
`GetTickCount` minus the click's `GetMessageTime` at the call (the dock acts on the button-up, there is no double-click wait, and
the hover preview is closed after the app was told, not before; a window list closes it first). A minimise
(`launch::minimize_all`) logs `dock click: minimize 0x..: <n> queued, <m> refused; <n> ms after the click; call took <m> ms`.
There is no retry any more (it was a second attempt for an overlay that had held the foreground; the ladder's three attempts and
waits replace it).
### 2.6 Edge cases

| Case | Behaviour |
|---|---|
| Window on another virtual desktop | Cloaked, so not tracked (§6.2): the app looks not running and a click launches, like Windows' default. A window cloaked since the last event is dropped by the probe. |
| Window on another monitor | Activated where it is; the dock may be elsewhere. Nothing moves. |
| Owned windows | Never dock windows of their own (taskbar rule). Activation targets the owner's last active popup; "in front" compares root owners. |
| Tool windows | Not tracked. |
| UWP | The `ApplicationFrameWindow` is the tracked window; grant both processes (§2.5 step 3). A suspended app's frame that is cloaked is not tracked. |
| Hung window | No attach to a hung thread, front or target (the call would wait on it); the plain call, the keys and the async restore never wait. DWM's ghost window stands in. |
| Elevated window, or an elevated (or protected) window in front | UIPI refuses every call of ours on it ([M] Task Manager, 2026-12-07, and §2.8): the attach fails and the keys are dropped. With `apps.admin_windows` on, the admin helper runs the same ladder elevated (§2.8); otherwise the shell's own ladder runs as far as Windows allows, with one `info` line naming the window as elevated. `WM_CLOSE` (the window list's close glyph) is not one of the helper's two commands and is still refused. |
| Full screen game in front, click on another monitor's dock, a window-list pick or an Alt+Tab switch | The ladder (§2.5), the same as for any program: the plain call, the attach to the game's thread, the Alt key tap, whichever works first (owner decision 2026-12-07). The game's anti-cheat can see the attach and the keys; an exclusive-fullscreen game may minimise when it loses the foreground (DXGI's default, as with the taskbar). It works on the game's own monitor too (the target is raised there: the user asked). `switcher.in_fullscreen` does not limit it (§3.3). |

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

**The helper.** `dbb-admin-helper.exe` (crate `crates/dbb-admin-helper`, depends on `windows` and `dbb-activate` only) runs
elevated and makes the calls from a high-integrity process, which UIPI lets through. It accepts **two commands, each on one
window handle**: Activate (two flags, `escalate` and `restored`) and Minimise, plus the handshake Hello (its version). It starts nothing,
takes no path and runs no action. It validates that the handle is a visible top-level window (`IsWindow`, `IsWindowVisible`,
`GetAncestor(GA_ROOT) == hwnd`) and answers `NotUsable` otherwise.

Activate runs **the ladder of §2.5, the same code as dbb-shell's** (`dbb_activate::ladder::run` with `WinOs`; owner decision
2026-12-07), from the helper's own thread, with the waits of `WAIT_TICKS` (the helper has no UI): the restore of a minimised
window first (so there is no Restore command: it went away with the protocol bump), the attach to the foreground window's
thread (a game's too; the target's thread when none is in front), the injected Alt tap (tagged for dbb-shell's hook) and a plain call after it,
and, when all of that failed, the z-order raise without activation. **One deviation: no plain `SetForegroundWindow` first**
(owner's report 2026-12-07: the helper is not the foreground process and holds no right, so Windows refused every plain call
and flashed the target's taskbar button, which revealed the hidden Windows taskbar; in dbb-shell's path the same refused plain
call is followed at once by a successful attach, whose activation clears the flash). With `escalate` off (the user gave other
input since the click) only the restore is made, as `SW_SHOWNOACTIVATE` (no activation, so a refusal cannot flash the button).
With `restored` (dbb-shell's own first half already queued the restore before it handed an elevated front window over) the helper
makes **no** restore, also not in its last resort (`Req::restore` off): a second `SW_RESTORE` would un-maximise the window the
first one brought back. dbb-shell
checks the input again **right before the pipe call** (`apps::admin::worker::escalation`: the activation's anchor tick against
`GetLastInputInfo`, because the job waited for the worker and the pipe) and clears `escalate` when the user typed or clicked since,
so the helper never acts on an old click; the helper itself holds no click tick. The reply is `Ok` when the window is in front and `Refused` otherwise (also
after a z-order raise only), with the steps in its detail (the same text as dbb-shell's log: `front before ..; restore queued;
attach front thread N: taken; front after ..`, cut at 200 bytes). A failed detach is logged in the detail (`(detach failed)`).
`AllowSetForegroundWindow(helper pid)` is still called by dbb-shell but nothing in the helper depends on it. Minimise only
queues (`ShowWindowAsync`), so a hung window cannot stall the helper.

What went with the fullscreen rules: the `join_front` / `join_target` flags and the `front` window of protocol version 2
(`ops::decide`, `raise_gate`, `front_unchanged`: they kept the helper from joining a game that came up between dbb-shell's check
and its attach), the Restore command, and `route::join_flags`, `front_for_request` and `restore_follows`. The security model below
is unchanged: pipe ACL, client check, one registered `dbb-shell.exe`, no command that starts anything.

**Routing** (`apps::admin`, called from `focus::bring_to_front_as` and `focus::try_minimize`):

1. *Detection.* Per activation, dbb-shell reads the integrity level of the target's process **and of the foreground window's
   process** (`apps::admin::elevation`, read-only) and compares it with its own: above ours, or a process that refuses even a
   limited open (a protected game, for one), is "elevated" (`route::elevated_party`, the target first). An elevated foreground
   window matters as much as an elevated target: our attach cannot join its thread and our keys would be dropped before it. The
   answer is cached per process id, keyed by the process's creation time so a reused id never inherits an answer. An activation
   with neither elevated runs the shell's own ladder.
2. *Fallback.* An elevated party sends the activation to the helper only while the helper is connected and current
   (`route::route(elevated, state)`). Helper off, missing, out of date, refusing this program or not running (it is opt-in: the
   install needs a UAC prompt): the shell's own ladder runs as far as Windows allows (the plain call, then whatever UIPI lets
   through), plus one `info` line `activate 0x..: window | foreground window of an elevated process (pid N); admin helper
   <state>: Windows will refuse what it can (...)`. An activation with the helper "not running" starts it again, at most once per
   10 s; the setting, a display change and a session change start it at once.
3. *Elevated window only in front.* A normal target with an elevated window in front runs the shell's own first half (the
   restore and the plain call) **first**: the process got the user's input, so the plain call usually works, and then nothing goes to the
   helper and no line about the elevated window is written. Only a refused plain call is handed over, and only for an entitled
   activation (`Plan::grant`; without it nothing beyond the plain call is allowed, the helper's steps included). The hand-over says
   whether the shell queued the restore (`restored`), so the helper does not restore again. The attach and the keys of the shell cannot reach
   an elevated thread. An elevated target goes to the helper at once (nothing restored yet, `restored` off).
4. *No waiting.* The calls are queued to a worker thread (`apps::admin::worker`, asleep in `recv`); the UI thread only
   queues. The reply (`admin helper: activate 0x..: Ok: front before 0x..; restore queued; attach front thread N: taken; front
   after 0x..`) is logged when it comes; the activation's `Way` is `Delegated`. Each call times out after 1.5 s, which drops the
   connection and marks the helper not running. The helper's Alt tap
   carries the same `dbb_activate::LADDER_TAG` as the shell's own, so dbb-shell's keyboard hook skips it (§2.5 step 3). **The helper can
   therefore send a fixed, tagged key tap (Alt, VK 0xE8, Alt) from administrator level**; it takes no key code or text from the pipe: the tap is
   part of the ladder, with no parameter, and it is sent only when `escalate` was set and still current.
**Setup and removal** (`apps.admin_windows`, off by default and in the release defaults, local, never in a preset). The
settings window's toggle starts `dbb-admin-helper.exe --install --sid <SID>` (on) or `--uninstall` (off) with
`ShellExecuteExW` and the `runas` verb: one UAC prompt each, on a worker, and the key is written only when the elevated run
succeeded (a cancelled prompt, or a request that finds another one running (`Busy`), leaves the switch as it was). The
elevated run:

- first takes a machine-wide mutex, `Global\desktop-but-better.admin-helper-setup` (`setup::lock`), before it reads or
  touches anything, and waits for it at most 30 s; `--install` and `--uninstall` both take it and hold it until they end. When
  another run holds it all that time (or the mutex cannot be opened), the run ends with **exit code 11** (`exit::BUSY`),
  changes nothing, and the unelevated side reads it as `RequestError::SetupBusy` (not the plain `Busy` of the request
  mutex below). The unelevated request mutex below dies with
  the program that holds it: a dbb-shell that restarts during an open prompt could start a second prompt while the first
  elevated run goes on, and two approved runs would delete and rename the same files; the lock makes the second one wait.
  Any local account can create that name first, with no privilege: a `Global\` mutex made at medium integrity gets the DACL
  `D:(A;;0x1f0001;;;SY)(A;;0x120001;;;<logon SID>)(A;;0x1f0001;;;<user>)`, with no Administrators entry. The same user's
  elevated run opens it and waits 30 s; another account's run (any session) fails at `CreateMutexW` with access denied and
  ends with 11 at once. Denial only, accepted; no private namespace, the elevated code stays minimal;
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
The installed copy is replaced by switching the setting off and on, or by the automatic update below. The elevated run is
waited for without a time limit, and the toggle stays busy until it ends, so a second request cannot start while the first is
still running; it starts in the system folder. One named mutex (`Local\desktop-but-better.admin-helper-request`) is held for
the length of every request (`setup::request`, in `dbb-admin-helper`, which both programs call), so the settings window and
dbb-shell never run two elevated installs together; the one that comes second gets `RequestError::Busy` and starts nothing.
(The setup lock above is a different one: an elevated run that cannot take it is `RequestError::SetupBusy`.)
`setup::claim` takes the mutex and `Claim::request` runs the elevated install while holding it (`setup::request` is both),
so a caller can look at its own state between the two. Busy says why: "dbb is already showing an administrator prompt for the
admin helper." `SetupBusy` says: "The admin helper's setup is locked by another program or another run; try again later."
A process of the same session can hold the request mutex and so block both the automatic update and the toggle (denial only,
accepted).

**Automatic update** (owner decision 2026-12-08; `apps::admin::update` in dbb-shell). With `apps.admin_windows` on, dbb-shell
reinstalls an outdated helper by itself, at its own start, with no toggle needed. It needs a reinstall when any of these holds
(`update::decide::reason`, pure, checked in this order): nothing is installed (no registration or no copy); the installed copy
differs byte for byte from the `dbb-admin-helper.exe` next to `dbb-shell.exe` (the settings window's comparison, `setup::inspect`,
on a worker, sizes first); `client=` in `admin-helper.cfg` is not the running `dbb-shell.exe` (`fsid::same_image`); or the Hello
handshake said the protocol is not ours (`HelperState::OutOfDate`) **and the installed copy is not the shipped file**. Then
it starts the same elevated `--install --sid <SID>` as the toggle (`setup::claim`, then `Claim::request`: `ShellExecuteExW`,
`runas`, on a worker thread of its own, waited for without a time limit); the elevated run's own steps (the copy by handle, the
permission checks) are unchanged. On success it connects to the new helper the way a setting change does
(`worker::reconnect`: drop the old connection, start the task, connect; a `Start` that reaches the worker after the setting was
switched off does nothing).

- *Protocol cause.* When the installed copy equals the shipped file and the helper still speaks another protocol, the file
  next to dbb-shell is itself out of date (a partial rebuild): installing the same bytes cannot change that, and asking would
  repeat at every start. `decide::reason` returns nothing then, and the log says once that the shipped helper must be rebuilt
  (`warn`). The protocol cause is therefore a backstop to the byte comparison (it fires when the installed copy cannot be
  compared). It reads the handshake of the start, so the check first waits for the helper to leave `Starting` (the state
  setters wake it, `state::wait_while_starting`; no polling), at most 15 s.
- *Look again after the claim.* The worker claims the request first, then reads the setting and the facts once more and
  decides again, and only a "prompt" starts the install; this does not reinstall what the settings window just removed. A
  "wait" releases the claim and goes back to waiting (a game came in front meanwhile). The toggle path is unchanged.

- *Deferral while fullscreen.* The UAC prompt switches to the secure desktop and would pull a fullscreen app out, so the prompt
  waits until none is in front. The UI thread already judges every monitor at each foreground event (§ the fullscreen rule of
  `docs/shell-design.md` 4.4); it reports whether any monitor has a fullscreen app (`update::fullscreen_changed`, a mutex and a
  condition variable), and the worker sleeps on the condition variable until a verdict says false. Before the first verdict
  (the bars are still starting) the answer is unknown and counts as fullscreen, so a stalled start cannot let the prompt land
  over a game that was already fullscreen. No polling, no timer. The first check also waits 10 s after the start, so the
  prompt does not land in the middle of the sign-in. Switching the setting off ends the check at its next wake (the end of the
  start delay, of the handshake wait or of a fullscreen wait, and once more after the claim); a prompt already open is not
  withdrawn. No `SetForegroundWindow` or `AllowSetForegroundWindow` is called for the prompt: Windows shows it itself.
- *One prompt per version.* A cancelled prompt or a failed install, **including a failure after the approval** (the elevated
  run's exit code is not 0), is recorded as declined, so there is no automatic retry for that version. It is recorded in
  `%LOCALAPPDATA%\desktop-but-better\admin-helper-declined.txt` (not in `settings.json`): `helper=<64 hex digits, the SHA-256 of
  the helper file next to dbb-shell.exe>` and `reason=<one line, at most 200 characters>`. While that hash equals the shipped
  file's, the shell does not ask again; the next version has another hash and asks once. A missing, oversized or corrupt file
  counts as "nothing was turned down". A success deletes the file. A request that finds another one in its prompt
  (`RequestError::Busy`, the settings window's) is skipped and not recorded. An elevated run that exited with 11 (the setup
  lock, `RequestError::SetupBusy`: another run, or another account that holds the name) **is** recorded, or a squatted name
  would prompt at every start. So is the protocol cause when the helper is still `OutOfDate` after the reinstall and the
  reconnect (the update waits for the handshake of the new helper, at most 15 s). The settings window keeps saying "out of
  date" and its toggle (off, on) still works as the manual path. Two different dbb copies run in turn (other paths) prompt at
  each switch, through the client cause (`client=` names the other `dbb-shell.exe`); the record holds the helper file's hash,
  which is the same for both, so it does not stop that, and the cause is accepted.
- *Log.* One `info` line per decision, from `dbb-admin-update`: `needed (<reason>); showing the administrator prompt`,
  `... a fullscreen app is in front: waiting until it leaves`, `... turned down for this version already: not asking again`,
  `installed; connecting to the new helper`, `declined (<why>); not asking again for this version`, and the `warn` that the
  shipped helper itself is out of date.

**Accepted risk, said plainly.** With the helper on, **any program that runs as you can bring an elevated window (an admin
console, say) to the front while you type**: the pipe takes only the one registered `dbb-shell.exe`, but code of the same user
can run that file itself and send the commands, and the helper cannot tell the difference. What it can do is only what the
two commands do (bring a visible top-level window to the front, minimise it), never run anything. Bringing it to the front now
includes sending a short Alt key tap into the input stream and joining the input of the window in front (§2.5); the
settings toggle says so in its hint.

**The automatic update widens this, and the document says so.** Before it, the UAC prompt of the helper appeared only after the
user's own click on the toggle. Now code of the same user can make dbb itself raise that prompt at the next start of dbb-shell,
with no click on the toggle, by replacing the `dbb-admin-helper.exe` next to `dbb-shell.exe` (the file differs from the
installed copy, so the update asks). The prompt is the same one, naming the same file, and the user can approve a replaced
file as before; what changed is who starts it. A user may learn that such a prompt at sign-in is normal after an update, which
makes a planted one easier to approve. The copy by handle closes a swap after the approval but not one before it; only code
signing would. Long term: once releases are signed, prompt automatically only when the helper file passes an Authenticode
check, and stay silent (the toggle remains) otherwise.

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
- The protocol is a fixed 20-byte request (magic, version, operation, flags, reserved zero bytes, handle; **version 4**) with
  strict decoding (`protocol::decode_request`): wrong length, magic, version, operation, flags, reserved bytes or a handle that is
  not one (zero, or outside the 32 significant bits) is refused, never guessed. The version is read before the length, so a
  client of version 1, 2 or 3 (20 or 28 bytes) still learns that it is out of date. Version mismatch: the helper replies `Version`
  with its own, dbb-shell falls back to its own ladder and marks the helper out of date (the settings window says "out of date";
  switching the setting off and on installs the matching copy, and so does the automatic update at the next start of dbb-shell,
  once per version). **The handshake** is the first message on the pipe: `Hello`,
  answered with the helper's version; dbb-shell sends no command before it matched (`client::connect`).
- What a stolen or rogue client could do is what the helper does: bring a visible top-level window to the front (with the ladder of §2.5), or minimise it. The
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
- Not done: closing an elevated window (`WM_CLOSE`, the window list's close glyph) is not in the helper (two commands).
  Version 3 added to the activation, over version 2, the injected keys, the attach to a game's thread and the z-order raise over
  a fullscreen app, and took away the fullscreen flags and the Restore command (owner decision 2026-12-07). Version 4 added the
  `restored` flag: the shell's own first half already queued the restore when it hands an elevated front window over, and a
  second `SW_RESTORE` would un-maximise the window.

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

**Thread.** `dbb-switch-hook`, started only while `switcher.enabled` is on (or the launcher's Win key machine is wanted, see "Shared with the Start launcher" below); never the UI thread. It installs
`SetWindowsHookExW(WH_KEYBOARD_LL, proc, GetModuleHandleW(None), 0)` and runs `GetMessageW`; Windows calls the hook by
sending a message to this thread [V: LowLevelKeyboardProc]. It sets `THREAD_PRIORITY_HIGHEST` and opts out of power
throttling (`SetThreadInformation(ThreadPowerThrottling)`, control `EXECUTION_SPEED`, state 0) so a busy or
efficiency-mode system does not delay it. Control by `PostThreadMessageW`: `INSTALL`, `UNINSTALL`, `REINSTALL`, `QUIT`.
Lifecycle like the tray host (`shell-design.md` §6.5 "Lifecycle"): start and stop are asynchronous, the thread posts
`EV_READY` / `EV_ENDED` (`WM_APP + 0x81`) to the app window, nothing on the UI waits; one thread at most.

**Shared with the Start launcher** (`start-launcher.md` §2.8). The hook thread and its one `WH_KEYBOARD_LL` hook also
serve the launcher's Win key machine (`dbb_launcher::winkey`, the Win key alone and Ctrl+Esc). The thread therefore runs
while `switcher.enabled` **or** `launcher.enabled && launcher.win_key` is on (and the session is not locked), and the hook is
installed while the switcher wants it or the launcher is active (no fullscreen app in front, Sticky Keys off). Per event the
procedure checks our own tags first, then the Win machine, then this switcher machine; either may swallow. The Win machine
posts `WM_APP_LAUNCHER` (`WM_APP + 0x82`) to the app window, sends the same mask key right after a Windows key goes down, and
owns the type-ahead buffer and the scoped mouse hook; the switcher's behaviour and numbers below are unchanged.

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

**Taking the foreground over a fullscreen app (no separate keys any more).** Until 2026-12-07 the UI thread sent the mask key
once or twice per session (at `Open` and at the commit) and the dock sent one pair per click, with `switcher.in_fullscreen`
on, so that Windows let the foreground through (`switcher::fgkey`, `MaskKey`, `apps::focus::dock_key`, the `rungs` of
`glass_window::raise`). That path is gone, replaced by the activation ladder (2.5, owner decision 2026-12-07, option C): the
overlay at `Open`, the switch at the commit, a dock click and a window-list pick all run the same plain call, attach to the
foreground thread and Alt-and-Ctrl key tap, whatever is in front and whatever `switcher.in_fullscreen` says. The hook's own
mask key at the first Tab stays: it is a different job (Alt's release opens no menu), and it is the one key `in_fullscreen`
still lets through over a fullscreen app. The session's line says so (`the hook sent its mask key over a fullscreen app`); the
activation's steps are in its own line (2.5). What Microsoft documents: `SetForegroundWindow` may be called when "the calling
process received the last input event", the calling thread shares the foreground thread's input state (`AttachThreadInput`), or the
foreground lock time-out has expired, among others; `LockSetForegroundWindow` says the system re-enables the call "if the user
presses the ALT key". That an injected Alt tap counts as the last input is therefore documented only for a real Alt, and it is
the step that only a live test confirms.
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
**uninstalled whenever a fullscreen app is in front**: during a game our process has no keyboard hook at all, the hook sends
no mask key, and Alt+Tab out of the game is Windows'. **`switcher.in_fullscreen` (decided 2026-12-07) now means only that:**
whether dbb's switcher opens over a fullscreen app. On (it counts only while `switcher.enabled` is on) it keeps the hook there
and lets the hook send its one menu mask key (`VK 0xE8`, `LLKHF_INJECTED`, our `dwExtraInfo` tag) per Alt+Tab, **and the game's
anti-cheat sees both**; the label says it is not recommended with anti-cheat games. It no longer limits how a window is
brought to the front: the **activation ladder (2.5) runs over a fullscreen game with the setting on or off**, for a dock
click, a window-list pick and a switch of dbb's own Alt+Tab switcher (Windows' own switcher, when our hook is not installed,
activates windows itself). What the owner accepted, knowing the anti-cheat risk (2026-12-07): the ladder **attaches to the
game's thread** (`AttachThreadInput`, 2.5 step 2), **injects a tagged Alt tap** (step 3) that reaches the game
(binds, menus), and from the admin helper (2.8) does both from an elevated process; the game may also minimise when it loses
the foreground (exclusive fullscreen), as with any method. The window raise without activation (step 4) is made over a
fullscreen app on its monitor too. A **windowed** game (borderless or not, not judged fullscreen) is treated like any program.
The hook (Alt+Tab) is the only keyboard hook dbb installs, and with the defaults a game in front still sees no hook from dbb
(R4); the ladder's input is the user's own click or Alt+Tab answered.
### 3.4 The overlay (`switcher::overlay`)

A `popup::Content` opened by the app on the `Open` post, on the host with four small additions (§4.3):

- **Foreground at once, glass later.** At `Open` the host shows only the input window (no content, so nothing is
  visible) and takes the foreground (`Content::glass_hidden()` true). Then Alt's release, Esc and every key go to us,
  not to the app behind: no menu bar pops in that app, and the switch on release is made by the foreground process,
  which Windows always allows. The content arms the popup timer for 120 ms; on `Event::Timer` it returns
  `glass_hidden() == false` with `redraw`, and the glass, the cards and the thumbnails appear. The input window is shaped
  like the glass rectangle from the start (a click there during the first 120 ms is a click on the switcher).
- If the foreground cannot be taken (`show_popup` returns false), the session goes on without it: keys still come
  from the hook; the switch on release uses `Entitlement::Click` semantics (the ladder of 2.5 still serves it). Logged; a desktop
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
to the window that had it. A close because the user went elsewhere (`CloseReason::Away`: the activation left the overlay)
is never given back. The overlay's own switch activates inside the handler, before the host closes, and is `gives_foreground()`,
so the switcher never restores over the window it switched to (checked against the log of 2026-12-11, sessions 8 and 9).

**The raise** is the ladder of 2.5 (`dbb-activate`, `focus::bring_to_front_as(selected, Entitlement::Switch { commit }, "switcher")`):
1. the plain `SetForegroundWindow` (our overlay is the foreground process, which Windows allows), checked with
`GetForegroundWindow`, on the UI thread, so the overlay closes right after it as before. 2. Refused: the rest runs on the
activation's thread, which pauses up to ten times 1 ms after each step: the attach to the foreground window's thread (a game's too;
the target's thread when our own overlay is in front, then `BringWindowToTop`, `SetForegroundWindow`, detach), then the Alt and
Ctrl key tap and a plain call. 3. All refused: the window comes to the top of the z-order without activation (over a fullscreen
app too). Never a hung thread, never `SwitchToThisWindow`. The steps run only while the user's input is still the gesture that
chose the window (`Os::entitled`): the last input (`GetLastInputInfo`) is at most `INPUT_GRACE_MS` (300 ms) after the tick of Alt's
release (the hook's `Commit`, `Entitlement::Switch { commit }`; the call's tick when the window was chosen with the mouse or
Enter), as for a dock click, so the keys that come up after Alt (Tab, Shift) do not cancel it. There is no retry timer any more
(`msgs::TIMER_ACTIVATE_RETRY` is gone). The overlay itself takes the foreground at `Open` by the same ladder on the UI thread,
without pauses (2.5, "Threads"); the keys of step 3 pass our own hook unseen (their `LADDER_TAG`), so they cannot end
the session they serve. The session's log line carries `activation <Way>` and the steps known on the UI thread (`Queued`: the
ladder's own line follows, from its thread).
### 3.8 Settings

| Key | Default | Meaning | Settings window |
|---|---|---|---|
| `switcher.enabled` | false | Our switcher on Alt+Tab (installs the keyboard hook) | General > Alt+Tab: "Use the dbb window switcher for Alt+Tab". Description: "Shows your open windows on glass while you hold Alt and press Tab. Windows' own switcher still opens over admin windows, the sign-in and lock screens, and full-screen games." |
| `switcher.in_fullscreen` | false | Keep the hook (and its mask key) while a fullscreen app is in front; does not limit the activation ladder (3.3) | Same group: "Also over full-screen games". Description: "Off is the default and recommended (no keyboard hook while a full-screen app (a game) runs, so Windows' own switcher opens there, which is safest with anti-cheat software); on, the dbb switcher also opens over a full-screen app (a game) and keeps its keyboard hook there, with one unassigned key press (0xE8) per Alt+Tab, and the game's anti-cheat sees both, so it is not recommended with anti-cheat games. A dock click or window-list pick brings its window over a game whatever this says." Usable only while the first is on |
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
| `dbb-shell` `apps::focus` | new (`apps/focus.rs`, `apps/focus/{line.rs,tests.rs}`); 2026-12-07: the ladder moved to `dbb-activate`, `retry.rs`, `zorder.rs`, `glass_window/raise.rs` and `switcher/fgkey.rs` are gone | §2.5 |
| `dbb-activate` | new 2026-12-07 (`crates/dbb-activate`: `ladder.rs` pure, `os.rs` `WinOs`, `inject.rs`) | §2.5; shared by dbb-shell and `dbb-admin-helper` |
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
7. VALORANT (or any fullscreen game) in front: Alt+Tab is Windows'; the log shows `keyboard hook: uninstalled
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
    `admin helper: activate 0x..: Ok: front before ..; attach front thread N: taken; front after ..` (or `inject Alt tap: sent, plain taken`; a minimised window shows `restore queued` first) and `minimize ... Ok: minimise queued`.
    With the toggle off the same clicks log `window of an elevated process ... admin helper off`. Quit dbb-shell:
    the helper process ends at once (Task Manager > Details). Switch the toggle off and approve: the files and the task go.

12. **Over a fullscreen game** (owner's live check of the activation ladder, 2026-12-07; an agent never runs it: it moves
    focus and sends keys). Game in fullscreen on monitor 1 (exclusive or borderless, one run each), dock on monitor 2 or
    over the game, one app open on monitor 1 behind the game and one on monitor 2, `switcher.in_fullscreen` off, then once more
    on; `dbb-shell.log` open. For each of: (a) a click on the dock icon of the app on monitor 2, (b) a click on the icon of
    the app on monitor 1 (from the dock on monitor 2), (c) a window-list pick, (d) Alt+Tab to the app on monitor 2
    (`switcher.enabled` on, `in_fullscreen` on; with it off Windows' switcher runs and the log has no `switcher:` line), (e) Alt+Tab
    to the app on monitor 1, with the app minimised first, and (f) the same with Task Manager, with the admin helper on:
    - the target comes to the front and takes the keyboard (type into it); the game loses the foreground (exclusive: it may
      minimise: note `fullscreen app left`), no Windows taskbar appears, no menu opens in the app that was in front;
    - one `dock click: activate 0x..: <Way>` (or `window list`, `switcher`) line per activation. `Plain` when the plain call
      worked (no `ladder thread` part). Otherwise the line is logged by the activation's thread, and its way is `Attached`
      (`plain refused (error 0); attach front thread N: taken; front after 0x.. pid ..`), `Injected` (`attach front thread N: not
      attached` or `refused (error E)`, then `inject Alt tap: sent, plain taken`) or `Raised` (everything refused: the window is
      on top without the keyboard, `z-order raise without activation: queued`); these say `ladder thread took k ms`, and a
      minimised window shows `restore queued` first;
    - Task Manager: `admin helper: activate 0x..: Ok: ...` after `activate ...: handed to the admin helper`, and with the helper
      off `window | foreground window of an elevated process ... admin helper off`;
    - the `switcher: session N switched to ... activation Queued [...]` line is followed by the ladder's own line;
    - nothing else moves: the order of the log lines is the order of the clicks, no `activate` line without a click, no retry
      line, and an idle minute costs nothing (Task Manager: dbb-shell at 0 %).
    Note per game whether its anti-cheat said anything (kicked, flagged, a warning) after the attach or the keys.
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
   `SW_RESTORE` if minimised. `SwitchToThisWindow` and the Alt key trick are rejected. **Superseded 2026-12-07:** the order is
   now restore first, then the ladder of 2.5, and the injected Alt key tap is its third step (owner decision, option C).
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
| Our process may not count as "received the last input" for a key the hook swallowed, so taking the foreground at `Open` could be refused [U] | The activation ladder of 2.5 (the attach, then the key tap); the session works without the foreground (keys come from the hook); check 4/5 counts refusals. If refusals are common, the next step is measured, not guessed |
| Windows 11 no longer raises `EVENT_SYSTEM_SWITCHSTART` or the switcher class differs | Two independent signals; check 10. Without either, re-install still happens on unlock, resume and display change, and Windows' switcher works meanwhile (R3 holds) |
| A kernel anti-cheat flags a process with a keyboard hook | Hook absent while a fullscreen app is in front (default); off by default overall |
| A kernel anti-cheat flags the attach to the game's thread or the injected Alt tap of the ladder (owner accepted this on 2026-12-07, option C) | The steps run only for the user's own click or Alt+Tab and only after the plain call was refused; no polling; the attach is always detached; a hung thread is never joined. **Not mitigated:** a game in front of a click sees the attach and the keys, and an elevated helper does both from a high-integrity process. The owner can leave the helper off (it is opt-in) and Alt+Tab to Windows' own switcher (`switcher.in_fullscreen` off) |
| The injected keys end an open Alt+Tab session or open a menu | Our hook skips the keys that carry the ladder's tag (`LADDER_TAG`); the unassigned key between Alt's events keeps the app in front from opening its menu on the Alt; the keys run only after an attach was detached |
| DWM thumbnail of a minimised window is a placeholder | App icon in the box (designed in) |
| Popup host changes touch every content (`MiddleDown/Up`) | Defaults keep behaviour; WS-E checks each `match` |
| `ShowWindowAsync` / `WM_CLOSE` refused for elevated windows | Activate (which restores) and minimise go to the admin helper (§2.8, opt-in), which runs the ladder of §2.5 elevated; `WM_CLOSE` stays refused and logged. The helper makes no plain `SetForegroundWindow` (it would be refused and flash the taskbar, §2.8); its attach to the foreground thread and its key tap are the way, and check 11 confirms it |
| Large lists: 40 live thumbnails cost DWM GPU time while open | Visible rows only; nothing when closed; measured once (check 9) |

Open for the owner (none blocks the build): liquid glass for the switcher; thumbnails on dock hover (Windows shows them
on hover too; we keep the name label); "all desktops" in the switcher.
