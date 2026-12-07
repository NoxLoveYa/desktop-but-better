# Proposal: bringing an app to the front over a fullscreen app

Status: **C chosen (owner, 2026-12-07), built in COMMIT_HASH.** The owner picked Option C below, knowing it carries the highest
anti-cheat exposure and removes the rules listed in §6; the choice is final. Options A and B were not built. What was built, and
the rules that went: `docs/window-switching.md` §2.5, §2.8, §3.3; the live check: its §6 check 12. Design agent, 2026-12-07.
Scope: the dock click, the dock window list and the Alt+Tab switcher, when another app (often a fullscreen game) holds
the foreground. Current design: `docs/window-switching.md` §2.5 (activation ladder), §2.6 (edge cases), §2.8 (admin
helper), §3.3 (mask key, games and anti-cheat).

Marks as in the other docs: [V] Microsoft documents it (link in §9), [M] measured or read in the logs on this PC,
[U] not verified; the live test of §7 settles it.

## 0. Recommendation

**Option A: let the user's click activate the dock, then switch from the foreground process.** For a left press on
a dock icon that will bring another app forward, the dock's input window answers `WM_MOUSEACTIVATE` with
`MA_ACTIVATE` instead of `MA_NOACTIVATE`. Windows then makes the dock the foreground window itself, as it does for
any click on a background window. The lock cannot refuse that: Microsoft documents that the system re-enables
`SetForegroundWindow` when "the system itself" changes the foreground, "for example, clicking a background window"
[V]. On the button-up, dbb is the foreground process, and Microsoft documents that the foreground process may call
`SetForegroundWindow` [V]. The plain call is then enough: no injected key, no `AttachThreadInput`, over a game or
anything else.

- The dock click and the dock window list **stop sending the mask key**. The dock click path **stops using
  `AttachThreadInput`**, for every app, so a windowed game that is not judged fullscreen is no longer joined either.
- Alt+Tab keeps today's design (opt-in mask key, or Windows' switcher). There is no documented keyboard path without
  injected input: `RegisterHotKey` for Alt+Tab is refused [M], and a low-level hook gives no foreground right [M].
- Cost: the dock holds the foreground for one press, about 60 to 100 ms. Over an exclusive-fullscreen game, the game
  loses the foreground on the press instead of on the release. Its own reaction (minimise or not) is the same as today.

Two alternatives: **B** keeps today's ladder and fixes its gaps (smallest change; the mask key stays the only way over
a game). **C** forces activation the way Seelen UI does (attach to the game's thread, inject Alt+Ctrl, elevated
service). C breaks two hard rules and is **not recommended**.

## 1. Requirements and constraints

From `AGENTS.md`, `docs/window-switching.md` §1 and the brief:

- **R2:** focus changes only as a direct answer to the user's input. Activation synthesises no input except the
  opt-in `VK 0xE8` mask key (owner decisions 2026-12-06).
- **R4:** with the defaults, a game in front sees no keyboard hook and no injected input from dbb.
- **R5:** nothing on the UI thread waits for another process.
- **R1:** no polling; zero idle cost.
- **Hard rules (§2.5, §3.3):**
  - never `AttachThreadInput` to a fullscreen app's thread, in front or as the target;
  - never a real Alt key;
  - never put a window above a fullscreen app on that app's monitor;
  - the bars drop out of topmost while a fullscreen app is in front.
- **Owner's concern:** anti-cheat (VALORANT/Vanguard, League, Fortnite, Deadlock) may react to injected input or a
  thread attachment.
- **Clean room:** Seelen UI is described below as behaviour and API usage only. No code was copied.
- **Safety:** explorer and the Windows taskbar are untouched.

## 2. dbb today

### 2.1 Behaviour (code, commit b9d5061)

`apps::focus::bring_to_front_keyed` → `glass_window::raise::acquire_keyed`:

1. A grant (`AllowSetForegroundWindow` for the target's process), then a plain `SetForegroundWindow`, checked with
   `GetForegroundWindow`.
2. When it is refused, a fullscreen app of another process is in front, the caller passed a `MaskKey`, and
   `switcher.in_fullscreen` is on: one `VK 0xE8` pair (`SendInput`, our tag in `dwExtraInfo`), then the plain call
   again. The dock click and the window-list pick send 1 pair. Alt+Tab sends up to 3 (hook 1, open 1, commit 1).
3. `AttachThreadInput` to the foreground thread. This step is skipped when the front window is a fullscreen app.
4. `AttachThreadInput` to the target's thread. This step is skipped when the target is a fullscreen app.
5. One retry 25 ms later (dock click, switcher). It sends no key.
6. A z-order raise without activation (`SetWindowPos` with `SWP_NOACTIVATE`). It is skipped when it would cover the
   fullscreen app on that app's monitor.
7. `ShowWindowAsync(SW_RESTORE)` for a minimised window, after the activation.

The input windows of the dock and the bars are `WS_EX_NOACTIVATE` and answer `MA_NOACTIVATE`
(`glass_window/native.rs`), so dbb is never the foreground process after a dock click. Popovers (the window list) ask
for the foreground with `popup::take_foreground`, which is the same ladder without a key.

### 2.2 What the logs show [M]

Source: `%LOCALAPPDATA%\desktop-but-better\logs\dbb-shell.log` and `.log.old`, 2026-12-07.

- **Over a fullscreen game, setting on:** 8 of 8 dock clicks went `Plain` after the key. Each one read: `plain
  refused (error 0, ...); front is a fullscreen app: its thread is not joined; mask key: sent, fg after mask: taken`.
  The click was handled 0 to 63 ms after the press, and the call took 3 to 11 ms. 2 Alt+Tab sessions over a fullscreen
  app went `Plain` from the held overlay, with 1 hook key each.
- **Normal apps:** the plain call of a dock click is refused too. It works only through the attach to the foreground
  thread, for example `+120.843 dock click: activate 0x1af404de: Attached; ... plain refused (error 0 ...); attach
  front thread 53108: Taken`, and the same at `+88.698`, `+198.938` and `+379.650`. A no-activate window does not make
  dbb "the process that received the last input" in practice.
- No log line shows the setting off over a game: the owner had it on. The behaviour with the setting off is read from
  the code.

### 2.3 Gaps

| # | Gap | Effect the user sees |
|---|---|---|
| G1 | **Setting off (the default) over a game:** the plain call is refused, the front thread is not joined, and the attach to the target's thread cannot help while another thread holds the foreground (§2.8 measured this for the helper). The retry fails the same way. | The target is never activated. On another monitor it comes to the top without the keyboard (`Raised`). On the game's own monitor nothing happens, and Windows flashes the target's button. That flash can bring up the hidden Windows taskbar (§2.8, owner's report). |
| G2 | **Setting on:** every dock click over a game injects one key. The key goes to the game's input queue (the foreground thread), and its anti-cheat can see `LLKHF_INJECTED` or a raw-input event with no device. | It works (G-log: 8/8), at the anti-cheat cost the owner worries about. |
| G3 | **Alt+Tab, setting on:** up to 3 injected pairs per switch. | Same risk, three times. |
| G4 | **The window list over a game:** `take_foreground` has no key and joins nothing, so the popover cannot take the foreground [U: not in the logs]. Its pick then needs the key. | Keyboard navigation of the list may be dead over a game. The pick still works with the setting on. |
| G5 | **Elevated game in front** (a game started as administrator): UIPI drops `SendInput` from a medium process into a higher-integrity foreground, and `SendInput` reports nothing ([V] `SendInput` remarks) [U: not tried]. | The mask key silently does nothing, and the case falls back to G1. |
| G6 | **Elevated target over a game:** the admin helper has no key and joins no fullscreen thread (§2.8). | Same as G1. |
| G7 | **Windowed or borderless games not judged fullscreen** are attached like any app (`attach front thread`). | `AttachThreadInput` into a game's thread is the step the owner fears most, and today it happens to every game the fullscreen rule misses. |
| G8 | **Log:** after a successful mask key, the line still says `no thread to attach to` (`Raise::describe`: attempts empty). | Misleading text only. |
| G9 | In each logged game click, `fullscreen app on \\.\DISPLAY1: bars drop out of topmost` is logged 30 to 60 ms before the activation line. The judgement fires again around the press [U: cause unknown]. | Harmless today. It must be checked under Option A, where the press changes the foreground (§5.A, risk 3). |

**The game minimising.** dbb never minimises the game. A game in exclusive fullscreen minimises itself when it loses
the foreground (DXGI's default window handling [V]). Borderless and flip-model games stay put. This happens with
every method, Windows' taskbar included, once the target takes the foreground. The logs cannot tell which case
happened: no `fullscreen app left` line follows the logged clicks, which suggests the game stayed and was covered
[U].

## 3. Seelen UI (studied on GitHub, master, 2026-12-07; described in our words)

**One routine for every "focus this window".** The dock, the task switcher, the window manager and the widgets all
call the same routine. If the window is already in front, it returns at once. Otherwise it climbs three steps and
stops at the first one that makes `GetForegroundWindow` report the target:

1. A plain `SetForegroundWindow`.
2. `AttachThreadInput` to the **thread of whatever window is in front**, then `BringWindowToTop` and
   `SetForegroundWindow` while attached, then a detach. Nothing checks whether that thread is a game, fullscreen or
   hung.
3. An injected key sequence through `SendInput`: **Alt down, Alt up, Ctrl down, Ctrl up**. The events carry no tag.
   Its notes say the Alt satisfies "received the last input", and the Ctrl tap keeps the focused app from entering
   menu mode on a lone Alt. Then a plain `SetForegroundWindow` again.

After steps 2 and 3, the calling thread sleeps 1 ms at a time, up to about 10 times, until `GetForegroundWindow`
changes. It does not trust the calls' return values.

**Dock click.** When the app's window is in front, Seelen minimises it. Otherwise it restores the window first (a
**synchronous** `ShowWindow(SW_RESTORE)`), then runs the routine above. Its "focus" step skips minimised windows.

**Task switcher.** An elevated background service runs a low-level keyboard hook (a fork of a hotkey crate) and
triggers the switcher widget, a webview. The hook injects the unassigned key `0xE8` only when it swallows a key while
Win is held, so Start does not open. The widget asks to be focused through the same routine. Over a game, that means
an attach to the game's thread or the Alt+Ctrl injection. Because of that injected Alt, the widget then **polls the
real Alt state every 50 ms** (`GetKeyState` over IPC) to find Alt's release. On release it uses the dock's command:
restore, then focus.

**Elevation.** Seelen installs a Task Scheduler task that runs its service elevated (run level "highest",
interactive token, logon trigger) and always on. Before activating, the unelevated UI tries to open **the foreground
window's process** with `PROCESS_QUERY_INFORMATION`. If that fails, it sends a "set foreground" request to the service
over a named pipe, and the service runs the same three steps from high integrity. That failure covers an elevated
window in front, and probably a game whose anti-cheat strips handle rights [U]. Show-state and position commands for
an elevated target go to the service the same way.

**Fullscreen.** Activation has no fullscreen rule at all. Seelen judges fullscreen with a test of its own (no
resizable frame, and a rectangle that covers the monitor within 1 px). It uses that judgement for its performance
mode and for hiding its bars, never to limit an attach or an injection.

**Not used:** `SwitchToThisWindow`, `LockSetForegroundWindow`, `SPI_SETFOREGROUNDLOCKTIMEOUT`, the undocumented shell
APIs, and click activation of its own windows for this purpose. `AllowSetForegroundWindow(ASFW_ANY)` is called before
launching an app, and per process for tray-icon callbacks. To make z-order changes stick, Seelen also attaches to the
foreground thread around `SetWindowPos` calls on its own windows.

## 4. Comparison

| | dbb today, setting off | dbb today, setting on | Seelen UI | **Option A** |
|---|---|---|---|---|
| **Reliability over a game** | Never activates (G1) | 8/8 dock clicks [M]; Alt+Tab works | High: the attach works where the lock allows it, and the injected Alt covers the rest | Expected 100 % for clicks, since the system changes the foreground on a click [V]; Alt+Tab as today [U until §7] |
| **Reliability, normal apps** | Relies on the front-thread attach [M] | Same | Same, plus Alt | Plain call from the foreground process [V]; no attach |
| **Injected input** | None | 1 pair per click, ≤ 3 per Alt+Tab (`VK 0xE8`, tagged) | Alt+Ctrl, untagged, whenever the attach fails, over games too | **None for clicks**; Alt+Tab as today |
| **Thread attach into a game** | Never for a fullscreen app; yes for games the rule misses (G7) | Same | Yes, any foreground thread, and from an elevated service when the foreground is protected or elevated | **Never on the dock path** |
| **Documented APIs only** | Yes | Yes. That a non-Alt key opens the lock is undocumented behaviour [§3.3] | Yes. Relying on Alt opening the lock is documented for Alt only | Yes, and the mechanism itself is documented [V] |
| **Visual** | Flash, possibly showing the hidden Windows taskbar; target raised on monitor 2 without the keyboard | Clean switch. The game may minimise if exclusive | Same as dbb setting on. The Alt can trigger in-game binds or menus | The dock is active for one press (no visible change: glass, no caption). The game may minimise on the press if exclusive. No flash |
| **Multi-monitor** (game on 1, target on 2) | Target raised on 2, the game keeps the keyboard | Target activated on 2 | Target activated | Target activated on 2 |
| **Target on the game's monitor** | Nothing (rule) | Activated: the user asked | Activated | Activated: the user asked. The dock is hidden over a game on its own monitor, so this needs the window list or a second monitor's dock |
| **Elevated target** | Helper (opt-in), no key, no fullscreen join | Same | Always-on elevated service, full ladder | Being the foreground process may be enough [U, §7]; otherwise the helper as today |
| **Elevated game in front** | G1 | G5: the key is dropped | The elevated service attaches and injects | Click activation is the system's own act, which UIPI does not limit [U, §7] |
| **Cost** | 3 to 11 ms call, no waits [M] | Same | Up to about 20 ms of 1 ms sleeps on the caller, a synchronous IPC to the service, a 50 ms Alt poll while the switcher is open | One extra activation pair of messages; nothing waits |

## 5. Options

### Option A (recommended): click activation for the dock, no key and no attach on the dock path

**Behaviour.**

1. The UI thread publishes, per dock input window, one atomic flag: "a left press here activates". The flag is set
   while the pointer is over an icon whose click would end in `Activate` or `OpenList` (`apps::click::decide`, rows 6,
   7, 9, 10, 12) **and** the foreground root is not that app. The UI updates it on hover changes and on foreground
   events (`on_foreground`). Both are events already handled: no new polling.
2. While the flag is set, the dock input window's `WS_EX_NOACTIVATE` is cleared (`SetWindowLongPtrW`, as
   `GlassWindow::set_activatable` already does for popovers). It is set again when the flag clears. A window with
   that style never becomes the foreground on a click [V].
3. The input window's procedure answers `WM_MOUSEACTIVATE` with `MA_ACTIVATE` (1) only when the flag is set **and**
   the high word of `lParam` is `WM_LBUTTONDOWN`. Everything else stays `MA_NOACTIVATE` (3): right and middle
   buttons, the Start item, empty dock space, the trigger strip. The procedure reads one atomic and touches no app
   state, as `native.rs` requires.
4. Windows activates the dock input window as part of the press. The `fullscreen` watcher already keeps its state
   when a window of ours is in front (`fullscreen.rs`, "a window of ours ... says nothing about any monitor"), so the
   bars do not go back to topmost over the game.
5. **On the button-up** (the existing click path), `launch::activate` calls `bring_to_front_keyed` with
   `Entitlement::Foreground` when `GetForegroundWindow()` is a dock window of ours, and with **no `MaskKey`**. The plain
   `SetForegroundWindow(target)` runs from the foreground process. Restore follows as today (§2.5 step 5). The window
   list opens as a popover from the foreground process, so `take_foreground` succeeds with its plain call, and the
   pick activates from there too (closes G4).
6. **A press that does not become an activation** (a drag to reorder, a release outside the icon, Esc, a context
   menu): the dock gives the foreground back to the window that held it before the press (its root, if it is still
   alive, visible and not cloaked). It does this with a plain `SetForegroundWindow`, which the foreground process may
   call [V]. When that window is gone, the dock keeps the foreground until the next click elsewhere.
7. If `MA_ACTIVATE` did not make the dock the foreground (the release finds another window in front), the release
   falls back to today's ladder **without the mask key**: plain call, attach (never to a fullscreen thread), retry,
   z-order raise. Every such case is logged.
8. Log, one line per press that activated: `dock press: took the foreground (front was 0x.. pid N, fullscreen
   yes|no)`. The click's existing `dock click: activate` line then shows `front before 0x.. (ours); plain ok`.

**Rules kept:** no attach into a fullscreen thread anywhere, no real Alt, the z-order raise rule, the bars' topmost
rule, R5, R1, and the Alt+Tab design (mask key opt-in).

**Rules changed (owner approval needed):**

- **A-1.** The dock input window becomes activatable for a left press on an icon that activates another app. This
  ends "our input windows are `WS_EX_NOACTIVATE`, so this process is never the foreground process" (`apps/pending.rs`,
  `apps/launch.rs` comments, `docs/window-switching.md` §2.5). The focus still changes only in answer to the user's
  click (R2 holds), but one step earlier: on the press, not the release.
- **A-2.** The dock click and the dock window list no longer send the mask key (`apps::focus::dock_key` goes away).
  R2's sentence about the dock pair is deleted. This tightens the rule.
- **A-3.** The dock click path stops using `AttachThreadInput` while the dock holds the foreground. Step 7 keeps the
  ladder only as a fallback. This also tightens the rule, and it closes G7 for dock clicks.
- **Scope choice for the owner:** the flag can be set **always** (recommended: one path, no attach for any app, G7
  closed) or **only when a fullscreen app of another process is in front** (smaller change; normal clicks keep the
  attach ladder).

**Risks.**

1. **The click itself [U, §7 check 1].** That Windows activates a window clicked on another monitor while a game
   holds the foreground is everyday behaviour (clicking a chat app on the second screen) and documented in principle
   [V]. It is not yet measured with dbb's layered, topmost tool window.
2. **The game loses the foreground on the press.** If the user then drags instead of clicking, the game was
   deactivated for nothing: step 6 gives it back, but an exclusive-fullscreen game may already have minimised.
   Accepted cost, or limit the flag to a single press with no movement (it cannot be known at the press).
3. **Foreground events of our own window.** The model, `dock::dodge`, autohide and the `fullscreen` watcher must treat
   our dock in front as "keep" (they do today for menus and popovers [M in code]). G9 must be re-read in the live
   logs.
4. **Keys typed during the press** go to the dock input window, which ignores them: at most about 100 ms.
5. **A dock that stays active** after step 6 failed. It shows nothing different, and the next click anywhere moves
   the foreground on.
6. **Elevated targets:** whether the foreground process (medium integrity) may `SetForegroundWindow` an elevated
   window is not documented [U, §7 check 4]. If it may, the helper is still needed for minimise and restore
   (`ShowWindowAsync` is a post, and UIPI drops it), but no longer for activation.

**Measurable.** Count `mask key` on the dock lines (expect 0). Count `dock press: took the foreground` against `dock
click: activate ...: Plain` (expect equal). Measure the press-to-target time from `GetMessageTime` of the press to
the activation line. Note `fullscreen app left` lines after each click (the game minimised or not). Watch idle CPU
(unchanged: no new timers).

**Files to touch** (each split if it passes 500 lines, per `AGENTS.md`):

- `crates/dbb-shell/src/glass_window/native.rs`: the `WM_MOUSEACTIVATE` answer of `input_proc` reads a per-window
  atomic; a setter for it.
- `crates/dbb-shell/src/glass_window/mod.rs` or `popup.rs`: reuse `set_activatable` for a bar window (move it to a
  shared place).
- `crates/dbb-shell/src/dock/` (the hover and click handlers; `dock/input.rs`, `dock/menus.rs` for the activate call):
  publish the flag, hand the foreground back (step 6).
- `crates/dbb-shell/src/apps/focus.rs`, `apps/launch.rs`: `Entitlement::Foreground` when the dock holds the
  foreground; remove `dock_key`.
- `crates/dbb-shell/src/glass_window/raise.rs`: fix G8 (`no thread to attach to` after a key that worked).
- `docs/window-switching.md` §1 R2, §2.5, §2.6 (fullscreen row), §3.3 (the dock paragraph): updated in the same commit.
- Tests: the flag's pure decision (`click::decide` row → activates or not, foreground root, button) in a sibling
  `tests.rs`; the hand-back choice, pure.

### Option B: keep today's ladder, close its small gaps

**Behaviour.** As today, plus:

1. Fix G8 (the log text).
2. G5: when the front window is elevated above dbb (the `apps::admin::elevation` read already exists), the key is not
   sent, since UIPI would drop it, and the line says so.
3. G4: the window list, opened over a fullscreen app with the setting on, may send its one pair at open (the
   switcher's `send_at_open` rule), so its keyboard works. That is one more injected pair per list.
4. G7, optional: also treat a foreground window whose process is a known game (no list exists today; it would need
   one) as fullscreen for the attach rule. Not recommended: a name list is guesswork.

**Rules kept:** all. **Rules changed:** none, except item 3 adds one pair for the list (approval needed).
**Risks:** G1, G2, G3 and G7 stay; the mask key remains the only way over a game and stays undocumented behaviour.
**Measurable:** the same lines as today. **Files:** `glass_window/raise.rs`, `apps/focus.rs`, `switcher/fgkey.rs`,
`dock/` (list open), the doc.

### Option C (not recommended): force it, as Seelen UI does

**Behaviour.**

1. After a refused plain call, attach to the foreground thread **whatever it is**, a game included.
2. If that fails, inject Alt+Ctrl.
3. Route activations whose foreground process cannot be opened to an elevated helper that is always on and runs the
   same steps.

**Rules changed:** "never attach to a fullscreen app's thread" (removed), "never a real Alt" (removed), R4 (removed),
the admin helper's opt-in status and its fullscreen flags (§2.8).

**Risks:**

- The highest anti-cheat exposure of the three options. An attach into the game's input queue, an untagged Alt that
  reaches the game (binds, menus), and both from an elevated process.
- An attach to a hung game thread can stall the caller.
- The injected Alt forces polling of the Alt key, against R1.

It is listed for completeness. A changes no hard rule and needs none of this for clicks.

## 6. Rules that would change (summary for the owner)

| Option | Rule | Change |
|---|---|---|
| A | Dock input windows are never activatable (`WS_EX_NOACTIVATE`, `MA_NOACTIVATE`) | Activatable for a left press on an icon that activates another app |
| A | R2: "a dock click ... over a fullscreen app sends one pair" | Removed: the dock never injects |
| A | Dock click path may `AttachThreadInput` to a non-fullscreen foreground thread | Not used while the dock holds the foreground (fallback only) |
| A, scope | Always, or only over a fullscreen app | Owner picks; always recommended |
| B | (item 3) The window list may send one pair at open over a fullscreen app | Added, opt-in setting as today |
| C | Never attach to a fullscreen app's thread; never Alt; R4; helper opt-in | All removed: not recommended |

## 7. Live test (owner, after the build; nothing here was run by the design agent)

Setup: the game in fullscreen on monitor 1, the dock on monitor 2, `switcher.in_fullscreen` **off**, one run per
check, logs read afterwards.

1. Click a running app's icon 10 times, with the game in front before each click. Expected: 10 `dock press: took the
   foreground` and 10 `Plain` lines, no `mask key`, no flash, no Windows taskbar.
2. The same with an app that has 2 windows. Expected: the list opens with keyboard focus, and a pick is `Plain`.
3. Press on an icon and drag it to reorder. Expected: the game gets the foreground back (`front after` = the game).
4. Task Manager (elevated) as the target, with the admin helper off. Record whether the plain call from the
   foreground process works (settles risk 6).
5. Note, per game, whether it minimises (`fullscreen app left` after the click). Exclusive versus borderless is the
   game's own setting.
6. Idle CPU before and after the build: one measurement each.

## 8. Risks and open questions

- **Q1 (owner):** approve A-1, A-2 and A-3, and pick the scope (always, or only over a fullscreen app).
- **Q2 (owner):** for Alt+Tab over a game, keep today's choice: setting off means Windows' switcher; on means up to 3
  key pairs. No non-injecting keyboard path is known: `RegisterHotKey` for Alt+Tab returns error 1409 [M, §3.2],
  and a hook gives no right.
- **Q3:** with Option A's dock in front, launches of pinned apps over a game could also start from the foreground
  process (`AllowSetForegroundWindow` on a real right). That is out of this brief's scope and a possible follow-up.
- G9's cause stays unknown. It does not block any option.

## 9. Sources

- [V] `SetForegroundWindow`, the conditions and "the calling process is the foreground process":
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow
- [V] `LockSetForegroundWindow`, "clicking a background window" re-enables the call:
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-locksetforegroundwindow
- [V] `WM_MOUSEACTIVATE` (`MA_ACTIVATE`, `MA_NOACTIVATE`, the high word is the mouse message):
  https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-mouseactivate
- [V] Extended window styles (`WS_EX_NOACTIVATE`: "does not become the foreground window when the user clicks it"):
  https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles
- [V] `AllowSetForegroundWindow`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-allowsetforegroundwindow
- [V] `AttachThreadInput`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-attachthreadinput
- [V] `SendInput` (UIPI blocking is not reported): https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput
- [V] `BringWindowToTop`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-bringwindowtotop
- [V] `SetWindowPos`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos
- [V] `ShowWindow` / `ShowWindowAsync`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync
- [V] `SwitchToThisWindow` ("not intended for general use"):
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-switchtothiswindow
- [V] `RegisterHotKey`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey
- [V] `GetKeyState`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getkeystate
- [V] `OpenProcess` and process access rights:
  https://learn.microsoft.com/en-us/windows/win32/procthread/process-security-and-access-rights
- [V] Task Scheduler run level (`TASK_RUNLEVEL_HIGHEST`):
  https://learn.microsoft.com/en-us/windows/win32/api/taskschd/ne-taskschd-task_runlevel_type
- [V] DXGI fullscreen and focus loss (`IDXGIFactory::MakeWindowAssociation`):
  https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgifactory-makewindowassociation
- [V] UIPI: "Windows Integrity Mechanism Design":
  https://learn.microsoft.com/en-us/previous-versions/dotnet/articles/bb625963(v=msdn.10)
- Seelen UI (AGPL-3.0), studied for behaviour only: https://github.com/eythaann/Seelen-UI (master, 2026-12-07).

**`CREDITS.md`.** Option A adopts no Seelen technique: click activation comes from Microsoft's documentation. No line
is needed. If the owner picks C, add: "Activation fallback (attach to the foreground thread, then an injected
Alt+Ctrl tap, and an elevated service for protected foregrounds): technique studied in Seelen UI
(https://github.com/eythaann/Seelen-UI, AGPL-3.0); no code copied."
