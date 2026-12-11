# Start launcher: a search-first replacement for Start

Status: design, 2026-12-08 (design agent); the owner's eight decisions of the same day are folded in (§12). Nothing here
is built. Audience: the coordinator and the coding agents.
Inputs: `AGENTS.md`, `shell-design.md` (§3 process model, §4.4 fullscreen, §5 rendering, §5.3 refraction for popups,
§6.3 icons, §6.4 top bar, §7 settings), `visual-design.md` (§1 frame rate, §2 Windows glyph, §3 menus),
`window-switching.md` (§2.5 ladder, §2.8 admin helper, §3.3 the keyboard hook), `gpu-pass.md`, `code-structure.md`, and
the code at `4d34aa6`.

Legend: **[V]** verified on Microsoft Learn (link in §13), **[U]** unverified (field knowledge or inference; a check
named in the text settles it), **[M]** measured in this repo, **[E]** estimated by arithmetic from a measurement.

Clean room: Seelen UI was studied for this design (behaviour only, §13). Agents that write the code work from this
document and Microsoft's documentation, never from Seelen UI's source.

---

## 0. Recommendation

| # | Topic | Decision |
|---|---|---|
| 1 | What it is | A glass panel with a search field. Empty query: pinned apps, recent files, a footer with the user, a "Windows Start" button and power. Typing: ranked results (top hit, apps, settings and Control Panel items, actions, a calculator row, files). |
| 2 | Glass | **Follows `glass.mode`** like the bars, the dock and the menus (decision 6): option B in `dwm`, liquid glass in `refraction`. In refraction the panel opens in option B and turns liquid at its source's first frame; the backdrop region, the blur and the scheme are fixed for the panel's life, so nothing in the glass changes while the user types (§8.2). |
| 3 | Win key | Dbb-shell's **one** low-level keyboard hook (today the Alt+Tab switcher's) gets a second, pure machine. On the first press of a Win key it lets the press through. On the release, if nothing else was pressed, clicked or wheeled in between, it posts "open" to the UI, and the real up of that clean tap is replaced by an injected tagged unassigned key (`VK 0xE8`) and an injected Win up (§2.1), so Windows never sees "Win alone" and never opens its Start. The machine never swallows a Win event, so every Win shortcut works; a real up that cannot be replaced passes. One exception, by decision: **Win+Space** opens ours (its Space is swallowed, §2.2). |
| 4 | When Windows keeps its Start | Feature off, `launcher.win_key` off, hook not installed (dbb not running, crashed, removed by Windows after a timeout), Sticky Keys on, an **elevated window in front** (UIPI: our hook is not called; decision 3), the lock screen and the secure desktop, and a UI that did not answer the previous open within 300 ms. The panel's footer button "Windows Start" is the one way to open it on purpose (decision 8). Explorer is never touched. |
| 5 | Ctrl+Esc | The hook swallows Esc (down and up) while Ctrl is held without Alt, Shift or Win, and opens ours. Ctrl+Shift+Esc passes. |
| 6 | Type-ahead | Keys typed between the Win release and the panel taking the foreground are held by the hook (at most 32 events, at most 600 ms) and replayed into the panel, tagged. Nothing typed is lost to the app behind. |
| 7 | Apps | `FOLDERID_AppsFolder` enumerated on a worker (Win32 and packaged apps, the parsing name is the AUMID), launched as `shell:AppsFolder\<AUMID>` by the dock's existing launch code. Kept current by change handles on the two Start Menu program folders and the package catalog's events; no polling. |
| 8 | Search | Pure ranking in a new crate: tiers (exact, prefix, word prefix, initials, substring, fuzzy), a decayed launch-frequency bonus and a learned "this query picked this item" bonus. Files from the Windows Search index (OLE DB, `SystemIndex`, `TOP 6`) on a worker, debounced 100 ms, stale answers dropped. Settings pages from Windows' own localized settings index, with a small built-in fallback list. **Control Panel items** from the shell's Control Panel folder, enumerated like the apps folder, kept current by registry change events (decision 7). Calculator: a recursive-descent parser over a closed grammar, `f64`, no code execution; trivial local unit conversions; no currency. |
| 9 | Recent files | The newest `.lnk` files of `FOLDERID_Recent`, parsed with the existing pure `.lnk` reader; hidden when `launcher.recent_files` is off or Windows' own recent-items tracking is off. |
| 10 | Pins | A list of its own, `launcher.pinned`, **copied once from the dock's pins** at the first open, separate after (decision 2). Drag to reorder as in the dock; pin and unpin from the right-click menu. |
| 11 | Power | Lock `LockWorkStation`; sign out `ExitWindowsEx(EWX_LOGOFF)`; restart and shut down `InitiateShutdownW` (hybrid when Fast Startup is on); sleep `SetSuspendState`. **"Update and restart" and "Update and shut down"** (decision 7) appear only while the Windows Update Agent says a restart is pending (`ISystemInformation::RebootRequired`), and call `InitiateShutdownW` with `SHUTDOWN_INSTALL_UPDATES`. Never forced: apps with unsaved work get Windows' own end-session handling. Search rows that end the session need a second Enter; the footer button opens a small menu whose pick is the confirmation. |
| 12 | Placement | Centred horizontally on the monitor (the cursor's for the keyboard, the clicked bar's for a click), glass top at 18 % of the work area's height, 680 design px wide. |
| 13 | Dock | The open panel holds the auto-hiding dock of its monitor revealed (decision 5, changed by the owner 2026-12-10; §8.7). |
| 14 | Settings | `launcher.enabled`, `launcher.win_key`, `launcher.file_search`, `launcher.recent_files`, `launcher.history`, `launcher.pinned`; all local (never in presets). **On for new installs** (release defaults), off for existing settings files that lack the keys (code defaults) (decision 1). A "Launcher" page in the settings window. |
| 15 | Build | 19 packages in 5 waves (§11): a scaffold with the shared types, thirteen parallel library and host packages, then the hook, the launcher core and the pure session, then the panel, then the wiring. |

---

## 1. Requirements and constraints

| Source | Requirement |
|---|---|
| Owner (brief) | Search-first glass panel; Win alone, Ctrl+Esc and a click on the top bar's Windows logo open it; every Win combination works as in Windows; feature off, dbb exiting or crashing gives Windows' Start back at once; explorer never patched or injected. Contents: pinned apps, app search (always), files (Windows Search index), Settings pages, recent files, sleep / restart / shut down / sign out / lock, calculator and quick answers. |
| Owner (decisions 2026-12-08, §12) | On by default for new installs only; pins copied once from the dock; Windows' Start over admin windows (no elevated hook); Win + click / wheel is a shortcut; the auto-hiding dock stays hidden (changed 2026-12-10: the open panel holds its monitor's dock revealed); the glass follows `glass.mode` and stays stable while typing; Control Panel items and "Update and shut down / restart" in v1; the footer's "Windows Start" button is the only deliberate way to Windows' Start. |
| `AGENTS.md` | Event-driven, no polling, near-zero idle CPU, small memory; nothing activates unless the user opened it; taskbar always restorable; measure before and after; file ≤ 500 non-blank lines, function ≤ 80 (tests ≤ 120), tests in sibling files; clean room; credits. |
| `window-switching.md` §3.3 | The hook procedure does no allocation, no lock, no log, no window or COM call; target under 50 µs; `LowLevelHooksTimeout` is at most 1000 ms and a slow hook is removed silently [V]. Own injected keys carry a tag in `dwExtraInfo` and the machines skip exactly those (`switcher::rules::is_own_key`: `MASK_TAG` "DBMK", `dbb_activate::LADDER_TAG` "DBLD"). The hook is uninstalled while locked and, unless `switcher.in_fullscreen`, while a fullscreen app is in front; the launcher's Win machine keeps the hook there (§2.4). |
| `shell-design.md` §4.4 | "Fullscreen" is the per-monitor judgement of `fullscreen::judge`; the hook already reads it through `switcher::set_front_fullscreen`. Windows' Start over a fullscreen game restores that monitor's bars (owner, 2026-12-06): unchanged (Windows' Start still opens there for the footer button and over an elevated window). |
| `shell-design.md` §5.3, §5.4 | A popup is a `GlassWindow` in popup mode with the bars' mode machine: in refraction it opens in option B and swaps to liquid glass at its source's first frame; its source skips every window of our process; closed popups park their windows (and capture sessions) in a pool of at most six for one minute; window sizes come in 128 px buckets. Every capture session start leaks about 0.56 MB of system memory inside Windows [M: `qa/m2-results.md` finding 1]. |
| `gpu-pass.md`, `visual-design.md` §1 | A present costs about 60 to 65 µs of fixed engine time plus 6 to 10 µs for the present and 10 to 25 µs for the passes [M]; what scales is the number of frames. Animation frames are limited per monitor by `motion.fps_ratio` (default half the refresh rate, floor 60 fps, `anim::FrameLimit`); backdrop frames by the 60 fps cap and the gate. |
| `shell-design.md` §6.4 and the code | Top bar logo, **left click**: `top_bar::bars::platform::open_start` → `system::open_start_on` posts `WM_SYSCOMMAND SC_TASKLIST` to the monitor's `Shell_SecondaryTrayWnd` or the primary taskbar, then after 450 ms (`TIMER_START`) taps an **untagged** Win key if Start did not come. **Right click**: the dbb menu (About, Windows Settings, Task Manager, Appearance, Settings…, Show Windows taskbar, Restart, Quit). The dock's optional Start item calls the same `open_start` (left) and `open_power_menu` (right: an untagged Win+X through `SendInput`). |
| Popup host (`popup/mod.rs`) | Popups take the foreground with the ladder, are dismissed by an outside click, focus loss, display/DPI/work-area change; `Event::Char` exists but **the UI thread's loop (`app/run.rs::pump`) never calls `TranslateMessage`**, so no `WM_CHAR` and no IME input reach a popup today. Popups have no animation clock. `menu::open` closes any open popup, so a context menu inside the launcher must be a level of the launcher's own popup. `Content::refracts()` defaults to `true`; `Content::announces_close()` defaults to `true` (closing releases a menu hold of the auto-hiding dock). |
| `GlassWindow` (`glass_window/`) | `set_glass_bounds(i, Some(max))` pins a piece's blur (sigma, decimation, reserved textures) and its option-B sprite at the largest rectangle; only the clip follows `set_glass` (the magnifying dock uses it). In refraction with `glass.scheme = auto` the window reads the backdrop's luma under its pieces at most `LUMA_FPS` times a second and cross-fades the scheme when it flips. |
| Icons (`apps/icons`) | One shared STA worker and cache keyed `(identity, px)`; the identity is the first launch attempt's parsing name, turned into an item by `SHCreateItemFromParsingName`; `Target::from_aumid` already resolves to `shell:AppsFolder\<AUMID>`. No file-type icons yet. |
| Launch (`apps/launch.rs`) | `ShellExecuteExW` on a short-lived STA thread; `allow_foreground()` (`ASFW_ANY`) on the UI thread before; AUMID first, path second; `runas` only with a path. |
| Process model | The hook and the panel live in `dbb-shell.exe`; the guard (`dbb.exe`) is untouched and still restores the taskbar on every exit path. |
| Accessibility | No UI Automation in v1 (as for the other popups); high contrast uses the menus' opaque colours. Gap recorded in §12. |

---

## 2. The Win key takeover

### 2.1 What Windows does, and the lever we use

- Windows opens Start when a Win key goes **up** and no other key event came between its down and its up. AutoHotkey's
  documented "menu mask key" relies on exactly this: one unassigned key sent while Win is down cancels the Start menu on
  release [U: behaviour of the shell, documented by AutoHotkey, not by Microsoft; desktop check D1].
- `VK 0xE8` is listed as "Unassigned" in Microsoft's virtual-key table [V]. The switcher already injects it.
- A `WH_KEYBOARD_LL` procedure runs on the installing thread before the event reaches any window; returning nonzero
  swallows it [V: LowLevelKeyboardProc]. Events injected with `SendInput` carry `LLKHF_INJECTED` and our `dwExtraInfo`
  [V: KBDLLHOOKSTRUCT]. Events a procedure injects are queued **after** the event it is handling [U: the switcher's mask
  key depends on the same order and works, owner report 2026-12-06].

So the hook lets the Win down through with no mask. On the up of a hold in which **no other key went down**
(`Verdict::tap` is `Tap::Up`; a click, the wheel or a hold past `HOLD_MAX_MS` do not spoil it) the real up is
**swallowed** and one `SendInput` injects `0xE8` down, `0xE8` up, and the up of the same Win key (same `vk`, same scan
code, same extended flag, no `KEYEVENTF_SCANCODE`), all tagged `MASK_TAG`. Windows sees the mask right before the
release and does not open Start. A hold with another key down (Win+E, R, D, L, V, Shift+S, arrows, numbers) is a
shortcut: its real up passes untouched, so Win+E, Win+R, Win+X, Win+D, Win+L, Win+V, Win+Tab, Win+Shift+S, Win+arrows,
Win+numbers, Win+. and the Copilot key (Win+Shift+F23) see a held Win as before [U: D2 checks each].

The mask goes at the up, not after the down, because that is the only order that does not depend on how the system
queues events a procedure injects: owner report 2026-12-08, build 26300: with the mask sent after the down, Windows'
Start opened as well [U: the likely cause is the order: the injected mask is queued behind the Win down but may reach
the shell before it processes that down, so no key sits between the down and the up]. By the up, the down was processed
long ago, and the three injected events reach Windows in one batch. Ctrl+Win and Shift+Win are holds like any other (the
machine goes `WinHeld`, with no panel and no mouse hook, §2.2), so their clean up is replaced the same way.

What keeps a Win key from being lost or left down: the injected events carry `MASK_TAG`, so both machines skip
them (the injected up is never swallowed or handled again, no loop); the real up is swallowed only when `SendInput` took
all three events, and passes when it took fewer or none; at the up the hook checks that the launcher is still active (a fullscreen app in front
does not matter), and otherwise lets the real up pass; and when the
system takes only the first event of a batch, a key down, the hook sends that key's up in a second call. This is not
airtight. Races that remain: (1) UIPI: the Win down was
seen over a normal window, the foreground moved to an elevated window and `SendInput` is refused (silently) or the up is
never seen there; the refused batch lets the real up pass, an unseen up costs one dead press; (2) the secure desktop (UAC
prompt, Ctrl+Alt+Del) taking over between the down and the up: the hook is not called for the up, nothing is swallowed; (3)
a program that watches the keyboard below us (a remote-desktop client with "Windows key combinations on the remote
computer", Hyper-V's VMConnect, PowerToys' keyboard manager) sees a mask and a Win up that did not come from the user's
hand, and may show a Win key as stuck on its side (desktop check D17). The limit of the "clean tap": any non-repeat key
down during the hold (a letter, a modifier pressed after Win, the other Win key) makes it a shortcut, so its up is never
replaced and carries no mask: Windows runs a shortcut there, not Start.

### 2.2 The machine (`dbb_launcher::winkey`, pure)

Input per keyboard event (`KeyIn`, contract settled in the audit of L1):

- `vk`, `scan`, `flags`: from `KBDLLHOOKSTRUCT` (`scan`, `flags` feed the replay; scan `0x21D` on the left Ctrl vk is the
  fake Ctrl of AltGr).
- `repeat`: the key was **already down before this event**, read with `GetAsyncKeyState(vk) & 0x8000` before the event
  is processed (inside a low-level hook that is still the state before the event). It follows the physical key, so a
  lost up costs nothing: the next press has `repeat == false` and is a fresh press in every state. A swallowed down
  never reaches `GetAsyncKeyState`, so the hook overrides `repeat` for the key it swallowed last (Windows auto-repeats
  only the key pressed last): a down of that key within 1100 ms (the longest keyboard delay and a margin) of its
  previous down is a repeat, and each repeat refreshes the tick. The key's own up, a down of another key that is not
  swallowed and the end of the launcher's turn (`give_back`, except a Win+Space Space still down) clear the rule. Another
  key's up (the Win key's, a modifier's) does not: the held key goes on repeating, so a lost up costs the next press
  nothing once 1100 ms have passed. A key whose own up was lost (the secure desktop, an elevated foreground) can have its
  next press within 1100 ms read as a repeat; at worst that is one dead press.
- `own`: injected with one of our tags. `time`: the event tick.
- `wins_down: u8`: which Win keys were **physically down before this event**, read like `repeat`:
  `GetAsyncKeyState(VK_LWIN)` is bit 0 (value 1), `GetAsyncKeyState(VK_RWIN)` is bit 1 (value 2), each `& 0x8000`. The
  caller fills it for **every down**. The machine remembers no Win key itself, so a lost Win up never blocks anything:
  `Idle` takes a Win down or Ctrl+Esc only while `wins_down == 0`, and a hold whose key is physically up is over.
- `alt` (`LLKHF_ALTDOWN`), `ctrl`, `shift` (`GetAsyncKeyState` of `VK_CONTROL` / `VK_SHIFT`, before the event): the
  caller fills all three for **every down** (an up's are not read). Use by state: `Idle`: a Win down with `alt` goes to
  Windows, with `ctrl` or `shift` it is masked but opens nothing; Esc is Ctrl+Esc only with `ctrl`, without `alt` and
  `shift`. `WinHeld`, `EscHeld`: unused (any other key down spoils the hold). `Opening`: a down with `alt` or `ctrl` ends the
  wait (a shortcut) unless AltGr is held (§8.4); `shift` is unused.

The facts the UI keeps in atomics: `active` (§2.4), `panel_open`, `acked` (last open number the UI took). Mouse input per
event (only while the scoped mouse hook of §2.3 exists): `Button` or `Wheel`. Output (`Verdict`): `swallow`, `mask`
(inject `0xE8` down+up), `tap` (`Down`: this Win down starts a hold; `Up`: this is the up of the held Win key and no
other key went down during the hold, so a mask that waited is owed now and the caller may replace the up; a hold with
another key down ends with `No`, its real up passes; §2.1), `mouse` (`Arm` / `Disarm` / keep; the caller's `Arm` and `Disarm` must be idempotent), `post`
(`Open { seq, trigger }` or `Close { seq }`), `ahead` (`Hold` / `Flush` / `Drop`).

States: `Idle`, `WinHeld { vk, clean, chord, since, armed }` (`chord`: another key went down during the hold), `EscHeld { opened }`, `Opening { since, seq }`. A fresh (not
repeat) Win down is judged by `wins_down`, the physical state, so a lost Win up never costs a press. One more flag
outside the states, `space`: a Space down was swallowed for Win+Space (below) and its up has not come yet.

**Win+Space (owner decision D2, 2026-12-09): it opens our launcher and nothing else.** While the launcher is `active`,
a Space down (not repeat) in a `WinHeld` that is `clean` and has no `chord`, with no Ctrl, Shift or Alt down (the flags of
the event), and with the machine not `stale`, is **swallowed**: Windows never sees the Space, so there is no keyboard
layout switch and no layout flyout. The hold stays a clean tap: the Win up posts `Open` (or `Close` with the panel open,
as Win alone does) and its real up is replaced by the mask and a Win up (§2.1), so Windows saw a bare Win tap and its
Start stays shut. Opening happens at the Win up, not at the Space, so keys typed meanwhile are never a Win shortcut.
`space` is set by the swallowed down. While it is set, every Space event is swallowed in any state, the repeats and the
up included, also after the Win up (the Space may outlive the Win key; the repeats are not typed into the panel's
buffer); the Space up clears it, so a swallowed down never leaves its up passing alone. A Space down that is not a repeat
while `space` is set means the up was lost: it clears `space` and is handled as any key. The hook thread keeps running
the machine while `space` is set, even after `active` went false, and `give_back` keeps the flag and the last swallowed
key (`WinState::runs`, `WinState::give_back`), so a launcher that stands down mid-hold still swallows the rest. Only
plain Win+Space: Win+Ctrl+Space, Win+Shift+Space and Win+Alt+Space pass to Windows, as does a Space after another
non-modifier key in the hold (Win+E, then Space), and every Win+Space while the launcher is off, inactive (also
Sticky Keys) or `stale`. A give-back in the middle of a Win+Space hold (the gate drops, or the hook is reinstalled)
lets the Win up pass, so Windows' Start opens. A Space up can still reach the app when the hook is removed with the Space
held, or when the foreground moves to an elevated window (§2.5); it is an orphan up and harmless. The machine runs on for a swallowed Space
alone only while `active` is false: that run does not mark it engaged, so it does not keep running on every key.

| State | Event | Condition | Result |
|---|---|---|---|
| any | own injected event (`MASK_TAG`, `LADDER_TAG`, `REPLAY_TAG`, `SYNTH_TAG`) | — | pass, no change |
| Idle | Win down (L or R), not repeat | `active`, no Alt held, not `stale`, `wins_down == 0` (no Win key physically down), last post not failed, no Ctrl or Shift held | pass, **mask**, `Arm` mouse, go `WinHeld { clean: true }` |
| Idle | Win down (L or R), not repeat | as above, but Ctrl or Shift held (Ctrl+Win, Shift+Win alone) | pass, **mask**, `tap` is `Down`, go `WinHeld { clean: false, armed: false }`: the panel does not open and no mouse hook is armed; the up is handled like any hold's (replaced under `up`, §2.1), and a non-Win key down while the held Win key is physically up (its up was lost) starts over as in `Idle`. With the launcher on, the footer button is the only way to Windows' Start (§2.10) |
| Idle | Win down | otherwise (Alt, `stale`, inactive, a Win key physically down, the turn after a failed post) | pass (Windows decides; with `stale` Windows' Start opens: §2.6) |
| WinHeld | the same Win down, repeat | — | pass |
| WinHeld | the same Win down, not repeat | — | its up was lost: go `Idle`, handle as in `Idle`; `Disarm` unless that arms again |
| WinHeld | a fresh down of the other Win key while the held one is physically up (`wins_down` lacks its bit) | - | the up of the held key was lost: go `Idle`, handle as in `Idle`; `Disarm` unless that arms again |
| WinHeld | a fresh down of any other key (not repeat) while the held Win key is physically up (`wins_down` lacks its bit) | — | the up of the held key was lost, in an armed hold too: go `Idle`, handle as in `Idle`; `Disarm` unless that arms again (a plain Win tap whose up was lost, then Ctrl+Esc, opens ours) |
| WinHeld | any other key down, repeat or not (the other Win key with the held one down, a modifier, a letter) | — | pass, `clean = false`; a fresh down (not repeat) of a key that is none of Win, Ctrl, Alt, Shift also sets `chord`. The **up** of another key (one held from before Win, W in a game) passes and changes nothing: it does not count against `clean` or `chord`. A modifier alone is no shortcut: a bare Win+Shift, Win+Ctrl or Win+Alt tap keeps `tap: Up` (Windows has no action to run for it) |
| WinHeld | Space down, not repeat | `active`, not `stale`, `clean`, no `chord`, no Ctrl, Shift or Alt | **swallow**, set `space`; the hold stays clean (Win+Space, above) |
| any | Space down (repeat) or up | `space` set | **swallow**; an up clears `space` |
| WinHeld | mouse `Button` or `Wheel` | — | `clean = false` (decision 4) |
| WinHeld | the same Win up | `clean`, `active`, `panel_open` | pass, `Disarm`, post `Close`, go `Idle` |
| WinHeld | the same Win up | `clean`, `active`, panel closed | pass, `Disarm`, post `Open { seq + 1, WinKey }`; post ok: go `Opening`; failed: `Idle` (forget the open, next Win down goes to Windows) |
| WinHeld | the same Win up | not `clean`, or not `active` any more | pass, `Disarm`, go `Idle`, nothing posted (the press was already masked, or the mask is owed: `tap` is `Up` unless `chord`) |
| WinHeld | any event, held longer than `HOLD_MAX_MS` = 10 s | — | `clean = false` (a hold that long is not "Win alone"; its mouse hook goes, §2.3) |
| Idle | Esc down, not repeat | `active`, Ctrl held, no Alt or Shift held, `wins_down == 0` | **swallow**; post `Close` when `panel_open`, else `Open { seq + 1, CtrlEsc }`; go `EscHeld` |
| EscHeld | Esc up | — | swallow; go `Opening` (after an `Open`) or `Idle` |
| EscHeld | Esc repeat | — | swallow |
| EscHeld | a fresh down of a non-modifier key after an `Open` was posted for this Ctrl+Esc (Esc roll-over) | - | go `Opening` and hold the key: the first letter typed after Ctrl+Esc reaches the panel (a Ctrl still down makes it a shortcut: `Drop`) |
| EscHeld | a fresh Win down, a fresh down of a non-modifier key when no `Open` was posted (refused post), or a fresh Esc down | — | the Esc up was lost: go `Idle`, handle as in `Idle` |
| EscHeld | other events (modifier downs, repeats, ups) | — | pass |
| Opening | key down or up of a key with no Win, Alt or Ctrl involved (letters, digits, Shift, Backspace, arrows, Enter, Esc …), AltGr included (§8.4) | buffer below 32 | **swallow**, `Hold` (append to the buffer) |
| Opening | the up or a repeat of a key whose down was not held | — | pass (a key pressed before the open) |
| Opening | fresh Win, Alt or Ctrl down (a repeat never counts) | — | `Drop` the buffer (lost keys are counted and logged), go `Idle`, then handle the event as in `Idle`. A Win tap here opens nothing while the panel is not open yet (no second `Open`); with `panel_open` it is a plain tap and posts `Close` |
| Opening | buffer full, the UI's `FLUSH` carrying this open's number, or `TYPEAHEAD_MS` = 600 ms | — | `Flush`, go `Idle`. A `FLUSH` of an earlier open is ignored |

`stale`: the last `Open` was posted more than 300 ms ago and `acked` is still older. It clears when the UI acknowledges
any later number. (The switcher's rule, §3.3 there.) A failed post forgets its open: it never becomes `stale`.

The scoped mouse hook is only ever armed in `WinHeld`: the machine's `mouse()` answers `Disarm` in every other state, and
a new press that does not arm again disarms the hook of the lost hold. `MASK_TAG` and `LADDER_TAG` equal
`switcher::rules`'s mask tag and `dbb_activate::LADDER_TAG` (L10 asserts it). The hook thread builds its machine with
`Machine::with_seq(last_seq)` and keeps the last number across hook restarts, as the switcher's `Machine::new(LAST_SESSION)`
does.

**Flush and drop** run on the hook thread, in its message loop (the `FLUSH` thread message, which carries the number of
the open it belongs to and goes to `Machine::flush(seq)`; a one-shot thread timer
`SetTimer(NULL, …, 600)` that exists only in `Opening` and calls `Machine::timer()`) or inside the procedure (buffer
full): one `SendInput` of the
held events in order, tagged `REPLAY_TAG` ("DBRP", `0x4442_5250`), with their scan codes and extended flags. The thread
is the same for the procedure and the loop, so a key cannot overtake the flush. Replayed keys go to whoever has the
keyboard then: the panel when it took the foreground, else the window that had it (nothing lost, a little late).
Replayed keys pass both machines (they carry an own tag), so a buffered Tab never starts an Alt+Tab session.

### 2.3 Held Win plus the mouse

A low-level mouse hook costs a context switch per mouse event, so dbb has none at rest. A **scoped** `WH_MOUSE_LL` lives
only while a Win key is held: `Arm` posts a thread message and the hook thread installs it after the procedure returns
(sub-millisecond; a click inside that gap is not seen, accepted); `Disarm` (the Win up, leaving `WinHeld`, `HOLD_MAX_MS`)
removes it. Its procedure passes every event; a button down (left, right, middle, X) or a wheel turn (vertical or
horizontal) marks the hold not clean; moves are ignored. A hold whose Win up the hook never sees (the foreground moved to
an elevated window) is ended by the mouse procedure itself: on an event while `GetAsyncKeyState` says neither Win key is
down it disarms and resets the machine. Cost: none at rest; while Win is held, one hook call per mouse event.

Decided (owner, decision 4): Win + click and Win + wheel count as a shortcut, so the launcher does not open. Whether
Windows itself opens Start after Win + click is [U] (D3; it only tells us what users are used to).

### 2.4 When the machine is active

`active = launcher.enabled && launcher.win_key && !locked && !sticky_keys`, written by the UI as an
atomic on every settings apply, WTS lock/unlock and a Sticky Keys change. A fullscreen app in front does not count: the
Win machine and its hook work over a game always (owner decision, 2026-12-09; the former `in_fullscreen` setting of the
launcher is gone, §9). The hook is **installed**
while the switcher wants it (`Gate::hook()`, unchanged) **or** `active` is true; one hook serves both (§2.8), so the
keyboard hook stays installed over a game whenever the launcher's Win key is active, whatever `switcher.in_fullscreen`
says. `switcher.in_fullscreen` controls only the switcher's Alt+Tab (its hook, its mask key). The UI still writes the
`front_fullscreen` judgement (`switcher::hook::set_front_fullscreen`); the hook reads it for the replay rule below.

**Sticky Keys (owner decision): while it is on, the launcher is inactive** and Windows' Start stays. A Win tap that
Sticky Keys latches would open the panel and break the sticky Win shortcuts, so the launcher stays out. `sticky_keys` is `SPI_GETSTICKYKEYS` with `SKF_STICKYKEYSON`,
read where the gate is recomputed (a setting, a fullscreen change, a lock), never per key. Because it can change with
none of those, the app calls `Switcher::refresh_sticky()` from its `WM_SETTINGCHANGE` handler for `SPI_SETSTICKYKEYS`
(L12); the gate then moves at once and the hook thread gives back whatever it holds.

**Over a fullscreen app (owner decision, 2026-12-09; replaces the 2026-12-08 opt-in setting):** the launcher works over
a game always. The games the owner plays allow it, so there is no setting and no anti-cheat warning.

- `LauncherGate::active` ignores the fullscreen fact, so the machine runs over a game and the hook stays installed there.
- The Win machine's mask key (`0xE8` down/up after a Win press), the replacement of the real Win up (§2.1) and the
  Win+Space swallow are done over the game too.
- The panel opens and takes the foreground as it does over any window (§2.9), which takes the focus from the game; an
  exclusive-fullscreen game may minimise (DXGI's default).
- The log says `launcher stays active over the fullscreen app` when a fullscreen app comes in front, and nothing when it
  leaves.
- **Type-ahead replay over a game.** Only the `FLUSH` of a panel that took the foreground replays: the `FLUSH` message
  carries that fact (bit 32 of `wParam`, `flush_typeahead(seq, to_panel)`), and only `Content::foreground_result(true)`
  sets it. The keys are the user's own and belong to our panel. Every other replay over a game **drops** the keys
  (counted and logged at most once a minute), because they would land in the game: the 600 ms timer, a full buffer, the
  launcher giving the keyboard back (a setting switched off, Sticky Keys, the hook going), and a `FLUSH` that is not to a
  panel with the foreground (the foreground refused, a failed `popup::open`, a toggle that closed the panel or an open
  the UI turned down). Over a window that is not a fullscreen app nothing changes: every replay goes out
  (`hook::launch::replay_drops`).

### 2.5 Elevated windows in front (UIPI)

A low-level hook installed by a medium-integrity process is **not called** for keys going to a window of a higher
integrity level [U: not stated on LowLevelKeyboardProc; consistent field reports, and UIPI's purpose of blocking
keyloggers, "Windows Integrity Mechanism Design" [V]]. So with Task Manager or an admin terminal in front our machine
sees nothing, injects nothing, and Windows' Start opens: correct and safe. `SendInput` into a higher integrity level is
also refused, silently [V: SendInput remarks], which is one more reason the machine never swallows a Win event and the
hook replaces an up only when `SendInput` took the whole batch (otherwise the real up passes). The one race: Win pressed over a normal window (mask sent) and released after the foreground moved to an
elevated one: we never see the up, nothing opens (one dead press), the mouse hook ends itself (§2.3).

Decided (owner, decision 3): **Windows' Start opens over admin windows.** The admin helper (§2.8 of
`window-switching.md`) never hosts a keyboard hook: an elevated hook would see every key typed into admin windows.

### 2.6 Failure modes

| Failure | What the user gets |
|---|---|
| Feature or `win_key` switched off | `active` false at once (the settings apply); the next Win press is Windows'. The hook stays only if the switcher wants it |
| dbb-shell exits or crashes | The hook dies with the process [V: hooks are per thread]; Windows' Start from the next press. The guard restarts the UI as today |
| UI thread hung | Press 1: mask sent, `Open` posted, never acked; nothing opens; the type-ahead keys reach the app after 600 ms. Press 2 (`stale`): passed without mask, **Windows' Start opens**. Windows' Start re-shows explorer's taskbar, which wakes the guard's hang check (`shell-design.md` §3.4) |
| Hook procedure too slow | Windows removes the hook without telling us [V]; Windows' Start from then. The app re-installs when it sees Windows' Start host take the foreground while `active` and the front window is not elevated (`top_bar::start_is_front` is already read on `WM_APP_FOREGROUND`), and on unlock, resume and display change (existing `reinstall`). The first press after a removal is Windows', the next is ours |
| `SendInput` of the mask refused | Windows' Start opens on release, and ours too if the release is clean. The UI closes Windows' Start with the existing `close_start_on` post when it sees both [U: rare; logged] |
| Post of `Open` fails | No panel, no Windows Start (the mask was sent) for that press; the open is forgotten and the next Win press is Windows', once (not `stale`: a later ack is not needed) |

Budget in the procedure: as the switcher's (under 50 µs): the machine, at most one `PostMessageW`, at most one
`SendInput` of 2 events (mask), 3 events (the replaced Win up under `up`) or 32 events (flush when the buffer fills), plus one
call of 1 event that releases a key down the system took alone. No allocation: the buffer is a fixed array of
32 records plus a 256-bit "held down" set.

### 2.7 Anti-cheat, plainly

A global low-level keyboard hook is also what keyloggers use, and injected input is what macro tools use. The Win
machine is active over every game, a fullscreen one included (§2.4): the hook is there and each Win press injects one
`0xE8` down/up with `LLKHF_INJECTED` into the game's input stream (at the release of a clean tap, with an
injected Win up after it); a clean Win release also moves the foreground to our panel. Tools such as
Discord, OBS and AutoHotkey use the same mechanisms and we know of no anti-cheat that bans them, but we cannot promise
what a kernel anti-cheat flags. The owner accepted this on 2026-12-09 (the owner's games allow it), so the settings text
carries no anti-cheat warning; the user's way out is `launcher.win_key` off. When dbb quits
while the hook holds type-ahead keys (the Win key is up, the panel is not yet foreground), those keys are dropped, never
stuck: the hook's flags go off at once with `SwitchState::stop`, and an open that is still queued for the UI only gives
its keys back (`flush_typeahead`) without opening the panel.

### 2.8 One hook for the switcher and the launcher

Two hooks in one process would wake two threads per keystroke. The existing hook thread (`switcher::hook`, the
`dbb-switch-hook` thread) becomes the process's **keyboard hook thread** with two pure machines, in this order per event:
(1) an own tag → pass; (2) the Win machine (it may swallow for Ctrl+Esc or the type-ahead); (3) the switcher machine,
unchanged. Either swallowing swallows. The thread also owns the scoped mouse hook, the type-ahead timer and the new
thread messages `FLUSH`, `ARM_MOUSE`, `DISARM_MOUSE`. Its lifecycle (`Life`, `EV_READY`/`EV_ENDED`) is unchanged; the
gate becomes "switcher wants the hook **or** launcher `active`". The tags move into one list in `switcher::rules`
(`is_own_key` checks all four). `top_bar::system::send_keys` tags its synthetic Win tap, Win+X and Win+N with `SYNTH_TAG`
("DBSY", `0x4442_5359`) so the machines never take them for the user's keys (otherwise the dock's Start button Win+X
would get a mask key, and the Windows-Start fallback tap of the footer button would open our panel).

### 2.9 Where the panel opens, and the foreground

The hook posts `WM_APP_LAUNCHER = WM_APP + 0x82` (`wParam` = command | seq, `lParam` = tick). The UI acks (atomic), then
opens the panel on the monitor under the cursor (`GetCursorPos` + `MonitorFromPoint`, as the switcher). A logo or dock
Start click opens it on that bar's monitor. The popup host takes the foreground with the ladder of
`window-switching.md` §2.5 (`Entitlement::Switch { commit: Some(win_up_tick) }` for the key, `Click` for a click), so the
Alt+0xE8 tap of step 3 is the worst case, never a stolen focus: the user asked. When the host reports the foreground
(`Content::foreground_result`), the UI posts `FLUSH` with the number of that open to the hook thread (taken or not), and with whether the panel took the
foreground (§2.4: only then does it replay over a fullscreen app); a late `FLUSH` of an earlier open is ignored.

### 2.10 Windows' own Start while the launcher is on

Decided (owner, decision 8): the panel footer's **"Windows Start"** button is the only deliberate way to Windows' Start
while the launcher is on (the dbb menu gets no such row). A click (or Enter on it): the panel closes, then the app calls
the Windows path of today's `open_start` (`platform::open_windows_start(monitor)`, §11 L12: the `SC_TASKLIST` post and
the 450 ms fallback tap, now tagged `SYNTH_TAG` so our machine lets it through). Windows' Start also appears by itself in
the cases of §0 row 4 (fullscreen, elevated window, feature off, failures).

---

## 3. App enumeration (`dbb_win::apps_folder`)

| Part | Decision |
|---|---|
| Source | `SHGetKnownFolderItem(FOLDERID_AppsFolder)` → `BindToHandler(BHID_EnumItems)` → `IEnumShellItems` [V]. One item per entry of Windows' "All apps": Win32 shortcuts of both Start Menu folders and packaged apps. |
| Per item | Name: `GetDisplayName(SIGDN_NORMALDISPLAY)`. Id: `GetDisplayName(SIGDN_PARENTRELATIVEPARSING)`. Shapes seen live [V]: an AUMID (packaged apps and shortcuts with an explicit AUMID), `{GUID}\path\app.exe` (known-folder-relative), an absolute path, a URL (internet shortcut), a hash, `Microsoft.AutoGenerated.{GUID}`. The id is an opaque key, never a path. Optional target: `IShellItem2::GetString(PKEY_Link_TargetParsingPath)`, kept only when it is a local or UNC file path (a drive letter and `\`, or `\\`); a URL or anything else gives none. It serves "Run as administrator", "Open file location" and matching the exe name. |
| Launch | `apps::launch::Target { aumid: Some(id), path: target }`: `shell:AppsFolder\<id>` first, the path second, on the existing launch thread with `allow_foreground()` before. An id is opened only through `shell:AppsFolder\<id>` and never treated as a path. "Run as administrator" (`runas`) and "Open file location" are offered only for a row with a local `target`. |
| Icons | `apps::icons::shared().get(&Target::from_aumid(id), px)`: the AppsFolder item through `IShellItemImageFactory`, already supported; only the visible rows ask. |
| Thread | `dbb-launcher-apps`: COM STA, background mode (`THREAD_MODE_BACKGROUND_BEGIN`) while it enumerates. Started once the first layout reported `DBB_UI_READY` and `launcher.enabled` is on; it enumerates once, then waits. |
| Staying current, no polling | The thread waits (`MsgWaitForMultipleObjectsEx`, STA) on: two `FindFirstChangeNotificationW` handles, recursive, `FILE_NOTIFY_CHANGE_FILE_NAME \| DIR_NAME \| LAST_WRITE`, on `FOLDERID_Programs` and `FOLDERID_CommonPrograms` [V]; an event set by the `Windows.ApplicationModel.PackageCatalog.OpenForCurrentUser()` handlers of `PackageInstalling`, `PackageUpdating`, `PackageUninstalling` (each when `IsComplete`) and `PackageStatusChanged` [V]; its quit message. A change marks the list dirty; the list is read again 2 s after the **last** change (the wait's timeout exists only while dirty), at background priority. A failed read is retried through the same timeout after 2 s, 10 s and 60 s (bounded, not polling); a later change resets the count. A thread that cannot start, or an event that cannot be created, is reported as `Failed`. `notify` runs on the worker thread and must never block on the thread that drops the `Watcher` (the drop joins the worker); a `CreateEventW` failure runs it on the caller's thread. The new list replaces the old one in one post (`WM_APP_LAUNCHER_DATA = WM_APP + 0x83`, an `Arc<Vec<AppEntry>>` in a mailbox). |
| Folding | Each name is folded once at enumeration (§4.1) and kept beside it, so a keystroke does no OS call. |
| Cost | Expected 300 to 800 entries, ~150 B each with the folded copy: under 200 KB. Enumeration time [U]: the live test of L6 measures cold and warm (expected 100 to 500 ms, once per session plus after installs). Idle: one parked thread, zero CPU. |

Uninstallers ("Uninstall X") stay in the list with a rank penalty (§4.1). Duplicates by id are dropped.

---

## 4. Search

### 4.1 Matching and ranking (`dbb_launcher::{fold, matcher, rank}`, pure)

**Folding.** NFD decomposition by Windows (`NormalizeString(NormalizationD)`, `dbb_win::nls::decompose`, called by the
producer: the pure crate gets the decomposed text), then drop the combining marks (U+0300–036F, 1AB0–1AFF, 1DC0–1DFF,
20D0–20FF, FE20–FE2F) and lower-case (`char::to_lowercase`). "Café" and "cafe" match. Words split on any whitespace
(no-break and ideographic spaces too), `-`, `_`, `.`, and lower→upper case changes ("VSCode": `vs`, `code`); the word starts are kept with the folded text
(`catalog::Folded`), because the case is gone after folding.

**Tiers** of one candidate string against the folded query:

| Tier | Rule | Base |
|---|---|---|
| Exact | name equals query | 1000 |
| Prefix | name starts with query | 900 − min(50, 2 × extra chars) |
| Word prefix | a later word starts with query; or each query word prefixes a word in order | 800 |
| Initials | query equals the initials of the words ("vsc" → Visual Studio Code) | 700 |
| Substring | query inside a word | 500 |
| Fuzzy | query of 3+ chars is a subsequence, span ≤ 3 × query length | 300 − 15 × gaps, floor 150 |

Each item has a name and keywords (settings: the index's keywords; apps: the target's file stem; Control Panel items:
the words of the canonical name, §4.5; places: the English name and words, §4.6; actions: synonyms such as "reboot", "power off", "log off", "install updates"). A
keyword match scores its tier − 150. The best of name and keywords counts.

**Score** = tier + bonuses:

| Bonus | Rule |
|---|---|
| Frequency and recency | `min(250, 80 × ln(1 + u))`, `u` = Σ over the item's picks of 0.5^(age in days / 14), stored as one decayed value and its day (`usage.rs`) |
| Learned pick | +300 when this exact folded query (1 to 12 chars) last led to this item |
| Kind | app +30, setting 0, Control Panel item −20 (the Settings page wins a tie of equal names), place −20, action −50; power and update actions only at tier ≥ 800, never fuzzy, and only for a query of 2 or more folded characters that are neither separators nor whitespace ("a" and "a " must not find "Update and restart" through "and", " l" must not find Lock); update actions only while updates are pending (§7.1) |
| Uninstaller | −200 for names starting "Uninstall" (folded, in the user's language list of one word: English only, [U] others) |

Ties: higher `u`, shorter name, then alphabetical. **Top hit** = the best instant item when its score ≥ 500; it is the
selected row. Results per section: apps 6, places 3 (their own section, after Apps, §4.6), settings 4 (Settings pages
and Control Panel items together; a Control Panel row says "Control Panel" as its second text), actions 3, files 6; the calculator row comes first when the query parses
(§4.4).

**Usage file.** `%LOCALAPPDATA%\desktop-but-better\launcher-history.json`, not `settings.json` (a pick must not reload
every setting): `{"version":1,"items":{"app:<id>":[u,day]},"picks":{"<query>":"app:<id>"}}`, at most 500 items and
300 picks (least recent go). Written by the shell with `dbb_config::atomic_write`, 5 s after the last pick or when the
panel closes, never on a timer of its own (the app's one deadline timer). The shell refuses a file over 256 KB, and a
file `Usage::from_json` returns `None` for (damaged or not version 1) is left alone, never overwritten with an empty
history: the first pick after that writes a new file and keeps the old one as `launcher-history.json.bad`, and when it
cannot be kept (the rename fails) nothing is written and the file stays damaged. A file that cannot be opened at the
moment (not "not found", for example a sharing violation) is not damaged: the history starts empty and no `.bad` is made.
Only `app:`, `set:`, `cpl:` and `place:` picks are recorded: `act:` keys (power and update actions) and `file:` keys never are, and
file paths are never stored (files are not ranked by us). `launcher.history` off: nothing recorded, the file and its
`.bad` copy deleted at the next apply, memory cleared. Days are counted in UTC (`days since 1970-01-01`): a day ends at
midnight UTC, which moves a pick's age by hours at most.

**Latency targets.**

| Step | Target | How it is held |
|---|---|---|
| Keystroke → instant results drawn | ≤ 1 frame after a ≤ 5 ms compute (release) | pure ranking over ≤ 3,000 items on the UI thread; a unit test fails above 30 ms in debug |
| Keystroke → file results | ≤ 300 ms typical | 100 ms debounce, then the worker; older answers dropped |
| Win up → panel has the foreground | ≤ 50 ms p95 | popup host as today; the trace logs it |
| Win up → glass visible | ≤ 100 ms p95 | measured in L12; option B is always the first glass shown (§8.2), so refraction does not delay it |

### 4.2 Files: the Windows Search index (`dbb_win::search_index`, `dbb_launcher::index_sql`)

- **API.** OLE DB against the Windows Search provider, the documented way to query the index from native code [V:
  "Querying the Index Programmatically", "Windows Search SQL Syntax"]: `ISearchManager` → `GetCatalog("SystemIndex")` →
  `GetQueryHelper` → `get_ConnectionString`; `IDataInitialize::GetDataSource` with that string, `IDBCreateSession`,
  `IDBCreateCommand`, `ICommandText::SetCommandText`, `Execute` → `IRowset` read through one `IAccessor` binding. The
  session is opened at the first query after the panel opens and released when it closes.
- **Query** (built by the pure `index_sql::build(words, limit)`):
  `SELECT TOP 6 System.ItemPathDisplay, System.ItemNameDisplay, System.ItemTypeText, System.DateModified,
  System.Kind FROM SystemIndex WHERE SCOPE='file:' AND CONTAINS(System.FileName, '"w1*"') AND … AND System.ItemType <>
  '.lnk' ORDER BY System.Search.Rank DESC`. At most 5 words; a word keeps letters, digits, `.`, `-`, `_` and nothing
  else (quotes, `*`, `'`, parentheses and SQL words cannot reach the text: the sanitiser is a whitelist, unit-tested
  with hostile input). `SCOPE='file:'` keeps mail and other stores out.
- **Thread.** `dbb-launcher-files`, MTA, started at the first query, parked on a condvar. One query at a time; a new
  request replaces any waiting one (latest wins); each carries a generation and the UI drops an answer whose generation
  is not the latest. **Generations increase for the life of the process and never restart**, not per panel session
  (the shell keeps one counter): `release` keeps the floor, so a request or answer of an earlier panel session can never
  pass for a new one. If the thread cannot be spawned, that query's generation gets an `Err` answer and the next query
  tries again. That `Err` is delivered **synchronously, on the caller's thread, inside `query`** (two locks held): the
  `notify` callback must never call `query` (it would deadlock) and should only post to the UI. No cancel call is relied on [U: `ICommand::Cancel` support by this provider]; a running query is left to
  finish. Each command asks for `DBPROP_COMMANDTIMEOUT` = 2 s (`VT_I4`, `DBPROPSET_ROWSET`, optional, through
  `ICommandProperties::SetProperties`; a provider that refuses it keeps working) and a query over 2 s is logged at
  `debug`. Windows Search accepts the property (L7a live run: `SetProperties` Ok, status `DBPROPSTATUS_OK`); that it
  stops a query at 2 s is not verified [U: no slow query was available, and the `WSearch` service is not stopped to
  make one].
- **Failure.** The `WSearch` service stopped, the provider missing or an error: the Files section is not shown, one
  `info` line per session. `launcher.file_search` off: the thread never starts.
- **Ctrl+Enter** on a file: `SHOpenFolderAndSelectItems` through the existing "Show in Explorer" action.
- **Icons**: by extension, without touching the file (`SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES`) [V], so a
  network path can never stall the icon worker (L9).

### 4.3 Settings pages

- **Facts about Windows' index** [U: undocumented format]. The Settings app ships its search index as XML files,
  `%WINDIR%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml`. On Windows 11 build 26300 each file holds about
  1,700 to 1,950 pages and **no `ms-settings:` URI at all**. A page is named by a page id (`SettingsPagePowerAndBattery`),
  or by a deep link: a control panel canonical name (`Microsoft.ActionCenter`), an app deep link, or a `rundll32`
  command line. Title and keywords are indirect resource strings, which `SHLoadIndirectString` resolves in the user's
  display language [V for the call]; strings that do not resolve that way are tried against the Settings app's own
  resource file (`%WINDIR%\SystemResources\Windows.UI.SettingsAppThreshold\Windows.UI.SettingsAppThreshold.pri`) [U].
  Entries are deduplicated by (page, title). Unknown shapes are skipped, never an error.
- **v1 source: the built-in fallback table** (decision, 2026-12-08). A table of about 50 pages from Microsoft's
  documented `ms-settings:` URI list [V] (display, sound, notifications, power and battery, storage, bluetooth,
  printers, mouse, network, wifi, personalization, background, colors, themes, lockscreen, taskbar, apps, defaultapps,
  startupapps, yourinfo, signinoptions, dateandtime, regionlanguage (one entry for the one Windows 11 page), volume
  mixer, gaming, privacy, windowsupdate, troubleshoot, recovery,
  about, …), English names in one file (`settings_fallback.rs`) so a translation is one table. It is always the source
  of the Settings rows, whatever the XML files hold; there is no count rule that switches to it. Pages the hardware
  lacks (touchpad, Wi-Fi) stay in the table; L11 may hide them.
- **What the XML adds: keywords only.** `settings_index::parse` gives `RawPage { uri, title, keywords }`. A page is
  matched to a fallback page when L11 knows the match (by its page id or deep link); its resolved title and keywords
  then become extra search words of that row, in the user's language. A page with no known match adds nothing. The
  XML never creates a row and never decides what opens.
- **Launch rule.** Only a URI that starts with `ms-settings:` is passed to `ShellExecuteExW` or any other launcher,
  on the launch thread, as the dbb menu's "Windows Settings" row. A `RawPage.uri` that does not (every one on build
  26300) is never opened: it is a match key and nothing else, and a `rundll32` command line is never run.
- **Resolving strings.** `dbb_win::settings_pages::resolve` takes strings from this index only (the call loads the
  module a string names) and refuses `@<file>,-id` unless the file is a bare name or an absolute path under the Windows
  directory (read with `GetWindowsDirectoryW`, never from an environment variable; a leading `%windir%` or
  `%SystemRoot%` is replaced by it, any other `%` variable is refused). One string holds one reference: the caller
  splits a multi-reference string (`@@a,-1@b,-2`) and resolves each part.
- **Loading:** read, parsed and resolved on a worker of the launcher core (L11) once the app list is in, at background
  priority, kept for the session (about 1,900 pages per file, under 1 MB of keywords [U]).

### 4.4 Calculator and quick answers (`dbb_launcher::calc`, pure)

Grammar (recursive descent, `f64`):

```
expr    := term (('+' | '-') term)*
term    := unary (('*' | '×' | 'x' between numbers | '/' | '÷' | 'mod') unary)*
unary   := ('-' | '+') unary | power
power   := postfix ('^' unary)?                       (right-associative)
postfix := atom '%'?                                  (n% = n / 100)
atom    := number | const | func '(' expr ')' | '(' expr ')'
number  := digits [decimal digits] [('e'|'E') ['-'|'+'] digits] | '0x' hexdigits
const   := 'pi' | 'π' | 'e'
func    := sqrt | abs | round | floor | ceil | ln | log | sin | cos | tan
```

- Shown only when the query holds a digit and at least one operator, function or parenthesis, and is not a bare
  number ("2024" is a search). The decimal separator is the user's (`GetLocaleInfoEx(LOCALE_SDECIMAL)`, passed in by
  the shell); when it is `,` a comma is never a thousands separator. Limits: 128 characters, nesting depth 32, no
  identifiers other than the table above. A result that is not finite shows no row. Format: up to 12 significant
  digits, the user's separator.
- **Unit answers**, all local and fixed factors: length (mm, cm, m, km, in, ft, yd, mi), mass (g, kg, oz, lb),
  temperature (C, F, K), data (B, KB, MB, GB, TB and KiB … TiB), time (s, min, h, d). Form: `<number> <unit> (to|in)
  <unit>`. **No currency** (needs live rates).
- **Enter** on the row copies the value to the clipboard (`CF_UNICODETEXT`, `dbb_win::clipboard`) and closes the panel.
- No code execution: the parser builds nothing it can run, has no variables, no assignment and no loops.

### 4.5 Control Panel items (`dbb_win::control_panel`)

In v1 (decision 7). Control Panel items are shell items like the apps folder's, so the same enumeration serves.

| Part | Decision |
|---|---|
| Source | `SHGetKnownFolderItem(FOLDERID_ControlPanelFolder)` (the shell's Control Panel, `::{26EE0668-A00A-44D7-9371-BEB064C98683}`) [V: KNOWNFOLDERID] → `BindToHandler(BHID_EnumItems)` → `IEnumShellItems`, as §3. Whether the folder enumerates every item or the category view's categories is [U]: the live test of L6b prints the first ten names; if it yields categories, the source is its "All Control Panel Items" child (the item whose parsing name ends in `\0`, enumerated the same way). Items the user's policy hides are left out by the shell itself [U: same live test with `DisallowCPL` if the builder's PC has it; otherwise D14]. |
| Per item | Name: `GetDisplayName(SIGDN_NORMALDISPLAY)`, which the shell gives in the user's display language [V: SIGDN]: localisation needs nothing of ours. Id: `GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)` (`::{26EE0668-…}\0\::{CLSID}` shape [U: the live test logs ten]). Keywords: the item's canonical name ("Microsoft.DeviceManager"), read from the `System.ApplicationName` value of its CLSID's registration (`HKCR\CLSID\{CLSID}`) when the id ends in a CLSID [V: "Registering Control Panel Items", canonical names], split into words without the company ("device", "manager"); none for items registered as `.cpl` files. |
| Launch | `apps::launch::Target::from_path(id)`: `ShellExecuteExW` with the parsing name as the file, on the existing launch thread, `allow_foreground()` before [U: `ShellExecuteExW` resolves a `::{CLSID}` parsing name; L6b keeps only items whose id `SHCreateItemFromParsingName` accepts, without opening anything, D14 opens five]. No "Run as administrator" and no "Open file location" for this kind (the panel offers neither). |
| Icons | `apps::icons::shared().get(&Target::from_path(id), px)`: the icon worker already makes items with `SHCreateItemFromParsingName` [V], which takes the same parsing name. No new icon code. |
| Thread | `dbb-launcher-cpl`, COM STA, background mode while it enumerates. Started at the **first panel open** of the session (not at boot: the list is only needed once someone types), enumerates once, then waits. |
| Staying current, no polling | `RegNotifyChangeKeyValue(key, TRUE, REG_NOTIFY_CHANGE_NAME \| REG_NOTIFY_CHANGE_LAST_SET, event, TRUE)` [V] on the keys where items are registered [V: "Registering Control Panel Items"]: `SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ControlPanel\NameSpace` and `SOFTWARE\Microsoft\Windows\CurrentVersion\Control Panel\Cpls`, each under HKLM and HKCU (a key that does not exist is not watched: keys missing at start stay unwatched, so a per-user item registered later shows after the next change of a watched key or a restart). The thread waits on the four events and its quit message; a notification is one-shot, so each is armed again after it fires. A change marks the list dirty; it is read again 2 s after the last change (the §3 rule). The new list goes to the shell in the same mailbox as the apps (`WM_APP_LAUNCHER_DATA`). |
| Ranking | Kind `ControlPanel` (−20, §4.1), in the Settings section with the second text "Control Panel". Both a Settings page and a Control Panel item of the same name may show; no de-duplication across kinds (many items open a Settings page, and the user may want the old one). |
| Cost | Expected 40 to 70 items [U], under 20 KB. Enumeration [U]: the live test measures cold and warm (expected 20 to 300 ms, once per session plus after a registration change). Idle: one parked thread, zero CPU. **Risk:** enumerating may load `.cpl` modules of other vendors into dbb-shell [U]; the live test lists the modules loaded during enumeration (`EnumProcessModules` before and after) and the report names any outside `%WINDIR%` (§12). |

### 4.6 System places (`dbb_win::places`)

Words like "recycle bin", "this pc" or "downloads" find a place: Recycle Bin, This PC and the user's folders. Nine places:

| Place | Source | Opens |
|---|---|---|
| Recycle Bin | shell name `::{645FF040-5081-101B-9F08-00AA002F954E}` | `shell:RecycleBinFolder` |
| This PC | shell name `::{20D04FE0-3AEA-1069-A2D8-08002B30309D}` | the same name |
| Home, Desktop, Documents, Downloads, Pictures, Music, Videos | `SHGetKnownFolderItem` of `FOLDERID_Profile`, `_Desktop`, `_Documents`, `_Downloads`, `_Pictures`, `_Music`, `_Videos` | the folder's path (`SIGDN_FILESYSPATH`) |

Control Panel and Network are **not** places: the apps folder already lists Control Panel, and the word "network" opens
the Settings page "Network & internet" (a place would take its top hit).

| Part | Decision |
|---|---|
| Name | `GetDisplayName(SIGDN_NORMALDISPLAY)`: the user's display language, and the real name of a renamed or moved folder (the home folder is titled with the account name, second text "Home folder"; other folders say "Folder", system places "System"). A place the shell cannot name or find (a folder redirected to a missing drive) is left out. |
| Keywords | The English name and fixed English words ("trash", "my computer", "photos"), so an English query works in any display language. |
| Reading | At **each panel open**, on the worker `dbb-launcher-places` (COM MTA, a few shell calls, no window, no launch), **one read at a time**: an open while a read is in flight starts none, and that read's answer (of its epoch) is taken. A newer epoch (launcher turned off and on) drops the older answer. The catalog is rebuilt only when the list changed; an **empty** answer (the shell failed) never replaces a list that is held. |
| Ranking | Kind `Place` (−20, §4.1), own section "Places" after Apps, at most 3 rows, key `place:<id>`; picks are recorded. |
| Actions | **Open only**: not pinnable, no "Run as administrator", no "Open file location". |
| Icon | The icon worker reads it from the open target, as for any path or parsing name. |

---

## 5. Recent files (`dbb_win::recent`)

- **Source:** `FOLDERID_Recent` (`%APPDATA%\Microsoft\Windows\Recent`) [V], Windows' own list of recently opened items.
  `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)` over `*.lnk`, newest 12 by last write time, read as
  bytes by `dbb_win::recent` (reparse points and directories are not listed; each file is read through a 64 KB + 1 byte
  limit and dropped when longer, so a file that grew since the listing costs 64 KB at most) and parsed in the shell by the existing pure reader `actions::lnk::parse` (it reads target
  path and arguments with no COM and no access to the target; it stays where it is). The name is the link's file name without `.lnk`. Five are shown with the
  folder only in v1 (no "2 h ago": `Doc` carries the modified time, the row does not show it). Whether a target is a folder is the link header's `FileAttributes` (u32 at offset 0x18,
  `FILE_ATTRIBUTE_DIRECTORY` = 0x10 [V: MS-SHLLINK 2.1]); a link too short to hold it is a file. Targets are **not**
  checked for existence (a network path could hang). A click on a gone target starts nothing and shows nothing:
  `apps::launch` calls `ShellExecuteExW` with `SEE_MASK_FLAG_NO_UI`, which also hides Windows' own "cannot find" message.
  The failure is one `warn` line that never names the path (a user's file path stays out of the log; only an app's own
  path may be named); whether the launcher shows a message of its own for it is L12's decision.
- **When:** read on a worker every time the panel opens; the panel shows the last list at once and swaps in the new one
  (cost: one directory listing and 12 small file reads).
- **Not the jump lists:** the `AutomaticDestinations` files are an undocumented compound format; the custom ones that
  `actions::jumplist` reads hold tasks, not documents.
- **Privacy:** `launcher.recent_files` off: never read, section absent. Also absent when Windows does not track recent
  items: policy `NoRecentDocsHistory` set [V: the policy exists], or `Start_TrackDocs` = 0 under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced` [U: the Settings toggle's value]. Nothing about
  recent files is written by dbb or logged (counts only).

---

## 6. Pinned apps

Decided (owner, decision 2): **a list of its own, `launcher.pinned`, copied once from the dock's pins; after that the
two lists are separate.** Reasons: the dock holds the handful of apps used every day and stays small (each pin costs
dock width); a launcher grid holds 18 comfortably; Windows keeps Start pins and taskbar pins apart for the same reason.

| Part | Behaviour |
|---|---|
| Storage | `launcher.pinned: [Pin]` (`dbb_config::Pin`: `aumid`, `path`, `args`, `name`). Absent from the file: the first panel open writes a copy of `dock.pinned` (one write); present, even empty, it is the user's. Later changes to either list never touch the other, except through the explicit "Pin to dock" / "Unpin from dock" rows. |
| Grid | 6 columns × up to 3 rows (18); icon 40 px, name 12 px one line with ellipsis, tile 100 × 88 design px. |
| Pin / unpin | Right-click a result or a tile: "Pin to launcher" / "Unpin from launcher", and "Pin to dock" / "Unpin from dock" (writes `dock.pinned` as the dock's menu does). Apps only (Settings pages, Control Panel items, actions and files cannot be pinned in v1). |
| Reorder | The dock's rule: press on a tile and move 4 px (at scale) lifts it (110 %); the others slide (150 ms, ease-out, under `motion.fps_ratio`); drop writes the order; Esc or leaving the grid cancels; a drag never launches. |
| Writes | `dbb_config::update` (atomic), the same path as the dock's pins; `settings_watch` reloads; the panel redraws. |

---

## 7. Power and account (`dbb_win::session`)

| Action | API | Confirmation | Unsaved work |
|---|---|---|---|
| Lock | `LockWorkStation()` [V] | none | untouched |
| Sleep | `SetSuspendState(FALSE, FALSE, FALSE)` with `SE_SHUTDOWN_NAME` enabled [V]. On a Modern Standby PC (`GetPwrCapabilities`: `AoAc`) the row is shown and the call made, [U] whether it enters standby (desktop check D9) | none | untouched |
| Sign out | `ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_OTHER \| SHTDN_REASON_MINOR_OTHER \| SHTDN_REASON_FLAG_PLANNED)` [V]; no force flag | second Enter, or the power menu | apps get `WM_QUERYENDSESSION`; Windows' own "these apps are preventing sign out" screen lets the user save or cancel |
| Restart | `InitiateShutdownW(NULL, NULL, 0, SHUTDOWN_RESTART, reason)` [V] | as above | as above (no `SHUTDOWN_FORCE_SELF`) |
| Shut down | `InitiateShutdownW(…, SHUTDOWN_POWEROFF \| (SHUTDOWN_HYBRID if Fast Startup is on), reason)` [V: without `SHUTDOWN_HYBRID` Windows 8+ always does a full shutdown]. Fast Startup: `HiberbootEnabled` under `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power` [U] | as above | as above |
| Update and restart | Only while updates are pending (§7.1). `InitiateShutdownW(NULL, NULL, 0, SHUTDOWN_RESTART \| SHUTDOWN_INSTALL_UPDATES, reason_updates)` [V: "the computer installs any updates before starting the shutdown"] | as above | as above |
| Update and shut down | Only while updates are pending. `InitiateShutdownW(…, SHUTDOWN_POWEROFF \| SHUTDOWN_INSTALL_UPDATES, reason_updates)`, **never** with `SHUTDOWN_HYBRID`: a full shutdown, whatever Fast Startup says [V: no hybrid flag means a full shutdown; U: that Windows' own row does the same] | as above | as above |

- `reason` is `SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED`; `reason_updates` is
  `SHTDN_REASON_MAJOR_OPERATINGSYSTEM | SHTDN_REASON_MINOR_HOTFIX | SHTDN_REASON_FLAG_PLANNED` ("Operating System: Hot
  fix (Planned)") [V: system shutdown reason codes; a zero reason is logged as unplanned and can slow the shutdown].
- The privilege is enabled on our own token right before the call (`OpenProcessToken` with `TOKEN_QUERY`,
  `LookupPrivilegeValueW`, `AdjustTokenPrivileges`) and put back after it through the call's `PreviousState` (nothing
  is put back when the privilege was already enabled) [V: "Changing Privileges in a Token"]. Ordinary users may enable `SE_SHUTDOWN_NAME` on the
  PC they are signed in to [V: InitiateShutdownW remarks]: no elevation, no admin helper, also for the update rows.
- `InitiateShutdownW` returns `ERROR_SUCCESS` when Windows accepted the request; the shutdown is asynchronous and apps or
  the system may still stop it [V]. `perform` returns `Result<(), PowerError>`
  (`enum PowerError { OthersSignedIn, Scheduled, Other(String) }`, with `Display`): `ERROR_SHUTDOWN_IN_PROGRESS` is one
  `warn` line and `Ok` (the shutdown is already on its way); `ERROR_SHUTDOWN_IS_SCHEDULED` is `Err(Scheduled)` (the
  request was not made; one `warn` line, nothing shown, the panel is already closed); `ERROR_SHUTDOWN_USERS_LOGGED_ON`
  (1191) is `Err(OthersSignedIn)`, see the next point. No grace period, no message, no `SHUTDOWN_GRACE_OVERRIDE`.
- **Other users signed in.** The first attempt never forces. Restart and shut down (and the two update rows) without
  `SHUTDOWN_FORCE_OTHERS` fail with `OthersSignedIn` when another user is signed in to the PC (fast user switching).
  The launcher then reopens with the "... anyway" row for that action selected, with the text "Someone else is still
  signed in to this PC." (`PowerError`'s `Display`), but **not armed**: forcing signs the other users out and their
  unsaved work is lost, so it takes two fresh actions of the user. One Enter or click arms the row, a second one after
  the confirm delay (§8.3) forces; an Enter that was already on its way as the panel opened can never do both. The
  "anyway" rows are
  `PowerAction::{RestartAnyway, ShutDownAnyway, UpdateRestartAnyway, UpdateShutDownAnyway}`: own actions, not a flag on
  `perform`, so each is its own row and a plain action can never force. Their flags are the plain action's plus
  `SHUTDOWN_FORCE_OTHERS` [V: without it the call fails with `ERROR_SHUTDOWN_USERS_LOGGED_ON`; with it every session is
  logged off]; `PowerAction::anyway()` gives the twin. They are never offered in a menu or search before the plain
  action was refused.
- The calls run on a short-lived worker after the panel closed; a failure is one `warn` line. **Sleep's call returns only
  after the PC has resumed**, so its worker can be parked for hours. The guard's end-session path restores the taskbar
  as on any logoff (`shell-design.md` §3.4).
- **Confirmation rule:** search rows of sign out, restart, shut down, update and restart, update and shut down need
  Enter twice: the first arms the row (its text becomes "Press Enter again to shut down", "… to update and shut down",
  3 s), the second acts; any other key disarms. Lock and sleep act at once (harmless, reversible). The footer's power
  button opens a small menu level (Sleep; Update and restart, Update and shut down when pending; Restart, Shut down;
  then Sign out, Lock) where one pick acts: the menu is the confirmation.
- **Account:** the footer shows a disc with the initials and the display name (`GetUserNameExW(NameDisplay)`, else
  the local account's full name, `NetUserGetInfo` level 10 `usri10_full_name` for the `GetUserNameW` name, else
  `GetUserNameW`) [V]. A local account has no `NameDisplay` (it returned nothing on the build PC), and its full name
  may be empty too; then the user name shows. A click opens a menu level: Account settings (`ms-settings:yourinfo`), Lock, Sign out. No account
  picture in v1.
- **Never in tests:** `session::perform` is not called by any test; only the pure flag and reason choice
  (`session::shutdown_flags(action, fast_startup)`, `session::reason(action)`) is, with the `PowerError` mapping.

### 7.1 Pending updates

| Part | Decision |
|---|---|
| What "pending" means | The Windows Update Agent's `ISystemInformation::get_RebootRequired` [V]: "a system restart is required to complete the installation or uninstallation of one or more updates". Object: `CoCreateInstance(CLSID_SystemInformation)` (`Microsoft.Update.SystemInfo`, in-process `wuapi.dll`, which asks the Windows Update service). No undocumented registry key and no Update Orchestrator call. |
| What it may miss | Windows' own Start may show "Update and shut down" for updates that are downloaded and staged for install at shutdown but not yet installed, which `RebootRequired` may not count [U]. D15 compares ours with Windows' Start on the owner's PC over the next update cycle. If they differ, the rows stay as specified (a documented signal, never a guess) and a follow-up looks for another documented source. |
| Rights and threads | A standard user can create the object and read the property [U: L7c live test as a standard user's process (dbb-shell is never elevated)]. The call is COM, blocking, made on a short-lived MTA worker (`dbb-launcher-wu`), never on the UI thread. `reboot_required` has no timeout: the caller keeps at most one call in flight (none while the last has not returned). Whether it starts the `wuauserv` service when it is stopped, and how long it takes, is [U]: the live test prints the service state before and after (`QueryServiceStatusEx`, read only) and the call's time. |
| When it is asked | At a panel open, when the last answer is older than 10 minutes or there is none; the answer is cached with its time. Never on a timer, never while the panel is closed. A resume from sleep (`WM_POWERBROADCAST` `PBT_APMRESUMEAUTOMATIC`, already received by the app) drops the cache, so the next open asks again. An answer that arrives after the panel closed is kept for the next open. A failure (service disabled, `E_ACCESSDENIED`, any `HRESULT`) counts as "not pending" and is one `info` line per session. |
| Showing | `updates_pending` is a fact of the session model (§10): true adds "Update and restart" and "Update and shut down" to the power menu (above Restart and Shut down, which stay) and to the searchable actions (synonyms "update", "install updates", "update and reboot"); a small accent dot sits on the footer's power glyph. False: neither exists. The rows appear in an open panel as soon as the answer arrives (no layout jump in the result list: the power menu is a separate level; a search for "update" gets its rows on the next keystroke). |
| If nothing is pending at the call | The flag asks Windows to install "any updates" first [V]; with none, the result is a plain restart or full shutdown [U, harmless]. |

---

## 8. The panel

### 8.1 Size and placement

Design px at 100 % DPI, times the monitor's DPI / 96 (no scale key, as the switcher). Measured on the work area.

| Part | Size |
|---|---|
| Glass | 680 wide (at most 92 % of the work area), radius 22, padding 12; height follows the content up to `min(600, 75 % of the work area)`; the list scrolls by whole rows beyond it |
| Window | the **maximum** glass plus the film, made once per open (bucketed to 128 px by the popup host), so the glass changes height inside it: no window or swap-chain resize per keystroke, and in refraction one backdrop region for the panel's life (§8.2) |
| Search field | 52 tall: magnifier glyph 20, query text 20 px regular, caret, placeholder "Search apps, files and settings" at 50 % |
| Section header | 24 tall, 12 px semibold at 60 % ("Apps", "Settings", "Actions", "Files", "Pinned", "Recent") |
| Top hit row | 52 tall, icon 32, name 15 px semibold, kind at 60 % on the right, "↵" hint |
| Other rows | 40 tall, icon 24, title 14 px, second text 12 px at 60 % (folder of a file, "Settings", "Control Panel", the result of a unit answer) |
| Footer | 48 tall: initials disc 28 and name left; "Windows Start" glyph button and power button right (32 px plates); the power glyph carries an accent dot while updates are pending |
| Placement | centred horizontally on the work area; glass top at `work.top + round(0.18 × work.height)`, moved up so the glass bottom stays 12 px inside the work area |

Centred, not under the logo: the panel is search-first and opened mostly from the keyboard, which has no anchor; a
centred field is where the eye already is on any monitor width (a 680 px panel hanging from the logo of a 3440 px
monitor sits in a corner); one placement for both triggers. The logo is at the top left, so the centred panel never
covers it.

**Following the cursor (owner, 2026-12-09).** While the panel is open it follows the cursor's monitor. When the cursor crosses
to another monitor the panel plays its close run (90 ms) there and its open run (140 ms) on the monitor it reached, centred as
above for that monitor's work area and scale; with animations off it jumps. It is the same session moved (`panel/follow.rs`):
the query, the caret, the selection, an open menu and the scroll stay, the keys typed on the way are heard (the mouse is
not: its controls are not where they were), the panel keeps the foreground, and the session is given the
new work area and DPI (`Session::set_viewport`) as an open gives them. The window is the popup host's, re-planned for the new
monitor: the host puts it there and starts the backdrop source for that monitor. The DPI change that moving a window to a
monitor with another scale brings is the move's own and does not close the popup: the panel expects exactly one
`WM_DPICHANGED`, to the scale of the monitor it moved to, and the answer to `Content::expects_system_change(dpi)` uses it up
(a move between monitors of one scale expects none; any other display, DPI or work-area change, and a second change to that
scale, still close it). The app tells the panel where the cursor is when the cursor's monitor changes while the panel is open
(`Launcher::follow_cursor`, from `App::sync_summon`); the panel compares monitor handles, not work areas (a bar's strip changes
the work area under an open panel), and ignores a cursor on its own monitor. When the panel's window lands on its new monitor
it tells the app (`launcher::summon::moved`), so the footer's "Windows Start" and a refused restart's reopen use the monitor
the panel is on, not the one it opened on. A close that is asked while the panel is still leaving goes on from where the
close run is (it does not spring back to full). The mouse hook that wakes the app for it is the one of `shell-design.md` 4.4.

**The bars answer the cursor while the panel is open (owner, 2026-12-10).** The panel holds no mouse capture at rest
(`Content::holds_mouse` is `false` for it; every menu and popover keeps its capture), so the top bar's and the dock's input
windows get their own mouse messages as usual: hover plates, the dock's magnification and labels, tooltips, the hover
previews, the wheel (volume on the speaker item), with nothing to close or unfocus first. The bars' windows never activate
(`MA_NOACTIVATE`), so the panel keeps the foreground and the keyboard, and typing still goes to the search field. The panel's
own window is only its glass (the input region, which is the panel's *maximum* glass, so the empty band under a short list
belongs to the panel too), so the system sends the cursor over the panel to the panel and over a bar to the bar. Inside the
panel a press holds the capture until the last button goes up (`Host::hold_for_press`, as for a pinned popover; the release
of a second button ends nothing), so the drag of a pin goes on outside the glass; the panel leaves the hover as it was when the cursor leaves its
glass, as before. With "scroll inactive windows" off the system sends the wheel to the foreground window, the panel: the host
drops a wheel at a point outside its glass (`Mode::hears_wheel`), so the panel does not scroll under the cursor on a bar.

**A click on the bars closes the panel and is their click (owner, 2026-12-09).** A press of any button on a bar's input window
(the app's forwarded mouse message, `App::on_input`; the auto-hiding dock's trigger band does the same, and a press on a hot
corner pixel that no bar takes closes the panel too) first closes the panel (`popup::dismiss_unheld`: only an active popup that
does not hold the mouse; it answers whether it did) and then the bar handles the same press, so one click both closes the
panel and launches the app or opens the menu. A click on Start that closed the panel only closes it (`top_bar::set_press_through`
around the click, set from that answer: `open_start` does nothing), so Start is not toggled back open. Clicks anywhere else
(the game, another window, the desktop) take the foreground away from the panel, and the loss of the activation closes it
(`Mode::on_lost`), as for every popup. The summon keeps the bars, as the press landed on one of our windows
(`Ports::press_on_ours`, read while the button is still down). A click on a window of another program that never takes the
foreground (a topmost overlay) is seen by the mouse hook, which runs while the panel is open (`press_away`): the judging
closes the panel then (`app::summon::press_away_closes_panel`; a panel that is closed already ignores it).

**The foreground after a close (owner, 2026-12-11).** dbb never gives the foreground to a window the user just left. A
close the user's choice causes ends with `CloseReason::Away` and no restore at all: the loss of the activation
(`Mode::on_lost`) and the press away from our windows (`Launcher::close_away` → `popup::dismiss_away`). The press is seen by
the mouse hook *before* the window under it takes the foreground, so the panel is still in front when the judging runs; a
restore then put the game back in front of the Discord window the user was clicking (Valorant took the focus back). Only
a close with nothing else going on gives the foreground back to the window the panel took it from: Esc, the toggle, and
a pick that hands it to nobody (`pin::should_restore`: previous known, no hand-over, no pick that gives the foreground to an
app, not away, and the panel's window still in front or nobody in front: a window that became the foreground first
cancels the restore). A click on a bar (`dismiss_unheld`) keeps its restore; the bar's own action (an activation) follows it.

### 8.2 Glass and motion

Decided (owner, decision 6): **the panel's glass follows the user's glass style**, the same `glass.mode` the bars, the
dock, the menus and the popovers use: option B (DWM glass + overlay) in `dwm`, liquid glass in `refraction`. The panel is
a popup, so it is a `GlassWindow` in popup mode with the whole machinery of `shell-design.md` §5.3 and §5.4;
`Content::refracts()` keeps its default `true`. The fallbacks are the bars': a fullscreen app on the monitor,
transparency effects off, high contrast and energy saver give option B or the opaque tint.

#### 8.2.1 Backdrop source and warm-up

| Part | Decision |
|---|---|
| Source | The popup window's own refraction source (thumbnail mirror + capture session), started by `show_popup` as for every popup. It lists the windows below the panel and **skips every window of our process** (`MirrorOptions::skip_own_process`), so the panel refracts the wallpaper and the programs, never a bar, the dock or another popup of ours. Region: the panel window grown by the blur reach of the **maximum** glass (§8.2.2), fixed for the panel's life. |
| First frame shown | Always option B: the glass is visible within the ≤ 100 ms target whatever the source does. The input window takes the foreground at once, so typing never waits for the glass. |
| Warm-up | The swap from option B to liquid glass happens at the source's first frame, once, with the existing hand-over (worst case both visible for one frame, never neither). **Cold** (no parked window of the panel's size): a new session, about 0.55 s [M: the dock's start; U: for a popup of this size]. **Warm** (the panel's window parked in the popup pool, i.e. any popup of a fitting size closed less than one minute ago): the session resumes, expected a few frames [U]. L12's trace logs "open → liquid" in ms for both; D13 reads them. |
| Pool | The panel's windows go back to the popup pool when it closes, like any popup (`popup/pool.rs`: at most six windows, kept one minute, then released by the app's one deadline timer). At one DPI the panel always asks for the same bucket, so the next open within the minute takes the same window and session. No launcher-specific pool rule in v1 (§12, Q-new-1). |
| Failure | No first frame within 2 s, device lost, capture closed: the panel stays option B for the rest of its life (the machine's existing rule); the next open tries again. |
| Scheme | `glass.scheme = auto`: before the first frame the panel uses the popovers' scheme (`popup_look`), which is where the existing cross-fade starts; at the hand-over the window measures the backdrop under the glass once and may cross-fade once. Then the scheme is **held** (§8.2.2). Fixed `light` or `dark`: nothing changes. |

#### 8.2.2 Stable while the user types

What may change on screen while typing is the content (rows, field, selection) and the glass's height. The glass itself
must not change look. Rules:

1. **One region for the panel's life.** The window is made at the maximum glass size (§8.1), so the source's region and
   its capture session never change during an open: typing never starts a session and never leaks one (§1: 0.56 MB per
   session start).
2. **Blur pinned at the maximum.** The panel calls `GlassWindow::set_glass_bounds(0, Some(max_glass))` once per open:
   the blur's sigma and decimation are resolved at the maximum size and its textures reserved once
   (`refraction::geometry::pin_size`, as the magnifying dock), and in option B the DWM sprite stays at the maximum and
   only its clip follows the height. A height change moves the glass's bottom edge and nothing else.
3. **Scheme held.** New in `GlassWindow` (L13): `hold_scheme(true)` stops every luma read after the first one that
   follows the window going live, so a result list moving over a bright window can never flip the inks mid-query. The
   first read of the hand-over still runs (the hand-over waits on it). The hold ends when the popup window is hidden
   (`hide_popup`), so a parked window never carries it to another popup. Bars, dock and other popups never call it:
   nothing changes for them.
4. **Height snaps.** A height change is drawn in the next frame, without animation, in both modes (one present).
5. **At most one look change per open**: the option B → liquid hand-over (and its scheme cross-fade). The backdrop
   behind may still move (a video under the panel shows through, as for any glass): that is the glass working, not the
   look changing.

#### 8.2.3 GPU cost (against `gpu-pass.md` and `motion.fps_ratio`)

Per present of the panel in refraction, by analogy with the measured popover (604 × 249, canvas 0.92 Mpx: passes 15 µs,
copy 39 µs [M]) and the fixed cost of a wake of the 3D engine (60 to 65 µs, plus 6 to 10 µs for the present [M]): the
panel's canvas at 100 % (window about 768 × 768 plus the reach) is about 0.8 to 1.0 Mpx, so **about 120 to 140 µs of
engine time per present** [E]; at 150 % about 1.5 to 2 Mpx, about 150 to 180 µs [E] (the blur runs at 1/8, so the copy
grows, not the passes). In option B a present is the overlay only, about 75 to 90 µs [E].

| What draws | Frames | Paced by |
|---|---|---|
| Open motion (140 ms) | at most `max(fps_ratio × refresh, 60) × 0.14`: about 20 on the owner's 279 Hz display at 50 %, 9 at 60 Hz. Cold opens draw them in option B | `anim::FrameLimit` of the panel's monitor (`motion.fps_ratio`); the last tick always draws |
| Close motion (90 ms) | about 13 / 6 | the same |
| Pin reorder slide (150 ms) | about 21 / 9 per drop | the same |
| A keystroke, a file answer, a hover or selection move | 1 each | input-driven, one draw per handled message batch |
| Caret blink | 2 per blink period (about 2 a second at 530 ms), only with the focus, none after 10 s without input | the host's popup timer |
| Backdrop change behind the panel | at most the gate's rate (about 30 a second under constant change, `gpu-pass.md` §7.2), never above the 60 fps cap | the source's pixel gate and `FrameCap` (unchanged) |
| Luma reads | 1 per open (the hand-over), then none (held) | — |

Budget: typing 8 keys a second over a still desktop is about 10 presents a second, about 1.3 ms of engine time a second
(0.13 %) [E]; with a video behind the panel add about 30 presents a second, about 0.4 % [E]; compare the magnifying
dock at 140 presents a second, about 1.4 % [E from §8 there]. Closed: no frames; a parked window costs no frames, but its
capture device's driver thread wakes about 72 times a second until the pool releases it one minute later (the cost of
every popup in refraction today, `shell-design.md` §5.3). The launcher adds no frame source of its own.

#### 8.2.4 Look and motion

- Scheme, inks and plates: the popovers' (`bar::render::popup_look`, `menu::style`): light and dark glass, the hover
  plate (0.17 white / 0.11 black) and pressed plate; the selected row has the pressed plate. In refraction with
  `glass.scheme = auto` the content paints with the scheme the window chose (`Content::paint` gets the window's look,
  `Host::after_backdrop` repaints after the hand-over). High contrast: the menus' opaque system colours. Accent: the
  menus' (`accent.highlights`).
- **Open:** 140 ms ease-out: the glass grows from 96 % to 100 % about its top centre and the content fades in. **Close:**
  90 ms fade. Frames from a `dbb_win::frame_clock` held only during the run, paced as in the table above. With
  `motion.animations` off or Windows' animation effects off: no frames, the panel is there at once. The input window
  takes the foreground at the start of the run, so typing never waits for the motion.
- Caret: 2 px wide, the ink colour; blinks at `GetCaretBlinkTime()` (none when it says `INFINITE`), only while the panel
  has the focus, and stops after 10 s without input (then solid), so an open, idle panel costs nothing.
- Text rasters: each row title is a text image; the panel keeps the rendered texts of its open (at most 256, least
  recent dropped), so a keystroke that keeps a row costs no new raster or upload.

### 8.3 Keyboard and mouse

The keyboard focus is always in the field: typing always edits the query. The **selection** is a separate highlight.

| Input | Empty query | Query |
|---|---|---|
| Characters, paste | start a query | edit it (selection goes to the top hit) |
| Down / Up | into the pinned grid, then recent rows / back; Up from the first grid row returns to the field | next / previous row across sections |
| Left / Right | in the grid: previous / next tile | move the caret |
| Home / End, Ctrl+Left / Right | — | caret to start / end, word left / right |
| Backspace, Delete, Ctrl+Backspace | — | edit (word with Ctrl) |
| Ctrl+A | — | select the whole query (typing replaces it) |
| Ctrl+C / Ctrl+X / Ctrl+V | copy / cut the selected query text; paste (first 256 chars, line breaks become spaces; read on a worker, never on the UI thread: a clipboard owner can hang) | same |
| Tab / Shift+Tab | next / previous section (Pinned → Recent → footer: account, Windows Start, power) | first row of the next / previous section |
| Page Up / Page Down | — | one page of rows |
| Enter | open the selected tile or row; on a footer item: its action or menu | open the selection (top hit when none moved); power and update rows arm first (§7); calculator row copies |
| Ctrl+Enter | open file location | file: select it in Explorer; app with a target: its file; else nothing |
| Ctrl+Shift+Enter | run as administrator (pins with a path) | same, apps with a path (never Control Panel items) |
| Shift+F10, Menu key, right click | the selection's menu (a level of the panel) | same |
| Esc | close | first Esc clears the query, second closes |
| Win alone, Ctrl+Esc, logo click | close (toggle) | close |
| Alt+F4, click outside, focus lost, display change | close (the host's rules) | same |
| Mouse | hover moves the selection; click opens; wheel scrolls the rows; drag reorders pins | same |

Decisions on the selection (L4, `dbb_launcher::nav`):

- **Footer:** with a footer item selected (Tab reaches it), Left and Right walk the three footer items and Up leaves
  the footer for the last row; they do not edit the caret. `Nav::arrows_move_selection()` is true for tiles and footer
  items, and the caller sends Left and Right to the field's caret only when it is false. Typing a character still edits
  the query whatever is selected.
- **Home / End** move the caret in a query: a selected row stays put. With an empty query they go to the first / last
  tile, row or footer item of the area the selection is in.
- **Any key ends an arming** (Enter excepted), whether or not the selection moved; only a mouse hover on the same row
  keeps it. Modifiers alone (Shift, Ctrl, Alt), a repeated Enter and a repeated Esc (auto-repeat) do not disarm, and a
  typed control character (the `WM_CHAR` after Enter or Tab) is not text and does not either. The armed row is held by
  its key, not its index: rows arriving above it (§8.5) leave the arming and the selection on the same row
  (`Nav::rows_changed`), and a second Enter acts only on the row with the armed key.
- **Confirm delay:** a second Enter or click on an armed row acts only `min(max(600 ms, double-click time + 100 ms),
  2 s)` after the arming (the cap keeps it inside the 3 s arming window, whatever the user's double-click time), so a
  double-click only arms. The shell passes the user's double-click time (`GetDoubleClickTime()`). The "... anyway" row
  after a refusal is not armed at reopen (§7): its first Enter or click arms it, its second one forces.
- **A mouse move onto another item** (the selection moves) ends the "ignore the next Enter" of a vanished armed row,
  like any key.
- **The armed row disappears** (a late change such as `updates_pending` turning false): the selection moves to the top
  hit (row 0 with an empty query) and the next Enter is ignored, so it cannot act on whatever took the row's place.
- **A repeated Esc** is ignored: a held Esc clears the query but does not close the panel.
- At most 18 pinned tiles count for the grid and the selection.

Opening an item: `allow_foreground()` on the UI thread, the panel closes with `gives_foreground() == true`, then the
launch thread starts it (apps, Control Panel items, files, settings pages) or `session::perform` runs on its worker.
Usage is recorded (§4.1).

### 8.4 Text input and IME

There is no webview and no edit control: the field is ours, drawn with `dbb_win::text`, and its editing model is pure
(`dbb_launcher::field`: a `String`, a caret and an anchor in UTF-16 units, edits by whole `char` steps: a surrogate pair
is never split). Decided (L4):

- **Code points, not graphemes.** Combining sequences, ZWJ emoji and flags are edited one code point at a time in v1 (a
  Backspace may take the last part of an emoji sequence): a segmenter would be a new dependency, not asked for.
- **256 characters in total.** Typing and pasting stop at 256 characters in the field (a paste is also cut to 256 first).
- **Long queries.** The pure `Geometry::caret_rect` never goes right of the field. Scrolling the text sideways is L15's
  job: it keeps a horizontal text offset so the caret stays visible inside the field.

1. `app/run.rs::pump` calls `TranslateMessage` **only** for a message whose window is the input window of an open
   popup that asks for text (`popup::wants_text(hwnd)`). Nothing else changes for the bars and menus.
2. `WM_CHAR` pairs surrogates before it becomes `Event::Char` (today a lone surrogate is dropped by `char::from_u32`).
   `WM_IME_*` messages go to `DefWindowProc` (the IME's own composition and candidate windows, "near caret").
3. The host asks the content for its caret (`Content::caret() -> Option<Rect>`, screen px) after every redraw and keeps a
   hidden system caret there (`CreateCaret`/`SetCaretPos`, never `ShowCaret`) and the IME's windows next to it
   (`ImmSetCompositionWindow(CFS_POINT)`, `ImmSetCandidateWindow(CFS_CANDIDATEPOS)`) [V], so the IME, the emoji panel
   (Win+.) and Magnifier find it [U: TSF IMEs use the caret; D6 checks Japanese and Chinese IMEs].
4. The composition string is shown by the IME's window in v1, not inline in our field (inline is later work).
5. Characters reach the content as `Event::Char`; editing keys as `Event::Key` with `popup::shift_down` and the Ctrl
   state read with `GetKeyState`.
6. Fonts: the UI font is monospaced (JetBrainsMono Nerd Font Mono); GDI font linking draws CJK and other scripts with a
   system font [U: widths; the caret position comes from `text::measure` of the text before it, so it follows].
7. Type-ahead and AltGr (§2.2): AltGr is character input, not a shortcut. While the panel opens, the fake left Ctrl that
   Windows sends first (scan `0x21D`) and the right Alt that follows are held like typing keys, with their ups, and the
   `alt`/`ctrl` flags of the keys typed under AltGr are ignored: they do not drop the buffer. A right Alt without that
   fake Ctrl (a layout without AltGr) is a plain Alt and drops it. Any other Ctrl, Alt or Win down still drops.

### 8.5 Empty state and other states

| State | Shows |
|---|---|
| Empty query, pins and recent files | "Pinned" grid, "Recent" rows, footer |
| No pins | the hint "Right-click an app to pin it" in the grid's place |
| No recent files (none, or hidden) | the section is left out |
| Apps list not read yet | the field works; app rows appear when the list arrives; one dim "Loading apps…" row meanwhile |
| Control Panel list not read yet (first open of the session) | Settings rows without Control Panel items; they join when the list arrives |
| Query with no result | one dim line: No results for "<query>" (no web search: not asked for) |
| Files pending | the Files section appears when its answer comes, below the instant sections, so the selection does not move |
| Updates pending | accent dot on the power glyph; the two update rows in the power menu and in action search |

### 8.6 DPI, monitors, dark and light

All sizes are design px × the monitor's DPI / 96, read at open. A DPI, display or work-area change closes the panel (the
host's rule); the next open lays out again. Dark and light follow the glass scheme of the popovers; `glass.scheme`
`auto` follows the Windows app theme in option B (as the bars) and the backdrop in refraction (held, §8.2.2).

### 8.7 The auto-hiding dock

Decided (owner, 2026-12-10, replacing decision 5): **an open panel holds the auto-hiding dock of its monitor revealed**, with
or without a fullscreen app there (reason "the launcher is open", `DockUi::start_on`; `shell-design.md` 4.4). The hold follows
the panel to another monitor and ends when the panel closes; the dock then follows its own rule. A dock that does not
auto-hide, or a monitor with no dock, is unchanged. **Over a fullscreen app (owner, 2026-12-09)** the bars come back too. On the monitor with the cursor that runs
one, the panel brings the bars back and the auto-hiding dock is revealed (`fullscreen::summon`, `shell-design.md` 4.4: the
call is `DockUi::start_on`, as for Start), and it stays up while the cursor is on that monitor after a click on a bar closed
the panel (that click is also the bar's: it launches the app or opens the menu, 8.1); the panel itself follows the cursor to
the other monitors (8.1). `Content::announces_close()` keeps its default `true`, so a menu hold the dock took for a click
on its Start item ends when the panel closes, as for any menu. When the dock's Start item opened the panel, the dock was
already revealed by the pointer and hides by its own rule when the pointer leaves. **Also without the panel (owner,
2026-12-09: "if the mouse is not in the fullscreen game monitor the top bar and dock should hide on this screen and come back
if the mouse comes back as long as we're not focused in the game"):** while the fullscreen app of a monitor is not the
foreground window, the bars and the revealed dock of that monitor follow the cursor in and out of it (`Summon::Hover`,
`shell-design.md` 4.4), and the panel's own summon rules above are unchanged.

---

## 9. Settings

| Key | Code default | Release default | Meaning | Settings window (page "Launcher") |
|---|---|---|---|---|
| `launcher.enabled` | false | **true** (decision 1) | The logo, the dock's Start item and (with the next key) the keyboard open the dbb launcher | "Use the dbb launcher instead of Start". Description: "A glass search panel for apps, files, settings and power. Windows' Start stays one click away in its footer." |
| `launcher.win_key` | true | true | Win alone and Ctrl+Esc open it (uses the keyboard hook). Counts only with `enabled` | "Open it with the Windows key". Description: "Windows key shortcuts such as Win+E keep working. Win+Space opens the launcher too, so it no longer switches the keyboard layout. It also works over full-screen games. Windows' own Start still opens over administrator windows and the lock screen. This uses a keyboard hook and, on each Windows key press, sends one unassigned key (0xE8)." No anti-cheat text: the owner's games allow it (§2.7). |
| `launcher.file_search` | true | true | Files from the Windows Search index | "Search files". Description: "Uses the Windows Search index on this PC; nothing leaves it." |
| `launcher.recent_files` | true | true | The Recent section | "Show recent files". Description: "Also hidden when Windows does not keep recent items." |
| `launcher.history` | true | true | Learn from picks (§4.1) | "Learn from what I open". Description: "Kept on this PC. Switching it off deletes what was learned." |
| `launcher.pinned` | absent | absent | The pins (§6) | managed in the panel |

- Decision 1, as the two sets of `shell-design.md` §7.3 express it: a **new install** gets the release defaults
  (`seed_first_run` writes the bundled file), so the launcher and its Win key are on; an **existing** `settings.json`
  without `launcher.*` keys reads the code defaults, so `launcher.enabled` is false and Windows' Start stays. "Reset
  settings" in the settings window goes to the release defaults, so it turns the launcher on (as it does the switcher).
- The glass has no key of its own: `glass.mode` decides (decision 6). Control Panel items and update rows have no key
  (decision 7: always in v1).
- Parsing, writing, diff and clamping in `dbb-config` as for the other sections (`Launcher` struct; `pinned:
  Option<Vec<Pin>>` so "absent" is kept apart from "empty").
- `preset::keys`: every `launcher.*` key in `LOCAL_KEYS` (a pasted preset must never install a keyboard hook or carry
  someone's pins).
- The settings window gets `Page::Launcher` (sidebar after Dock, `--page launcher`); the second row is shut while the
  first is off (`when("launcher.enabled", "true", …)`), as the switcher's.
- The launcher's former `in_fullscreen` setting is gone (owner, 2026-12-09: the launcher always works over full-screen
  games, §2.4): no field, default, row or preset-list entry. A `settings.json` that still has the key loads with no error
  and no warning, and the next write takes the key out of the file (`RETIRED_KEYS` in `dbb-config` `json/diff.rs`).
- The shell applies a change at once (`settings_watch`): `active` (§2.4), the apps and Control Panel threads started or
  stopped, the files thread stopped, the history deleted.

---

## 10. Code map and shared types

| Where | New / changed | Holds |
|---|---|---|
| `crates/dbb-launcher` (new, pure, no `windows`, `#![forbid(unsafe_code)]`) | new | `catalog`, `intent`, `view` (shared types, L0); `winkey` (§2.2), `typeahead`; `fold`, `matcher`, `rank`, `usage`, `results`, `actions` (the action entries and their texts); `field` (editing model), `nav` (selection, arming, Esc, Tab), `layout` (§8.1 geometry and hit test); `calc/` (§4.4); `index_sql` (§4.2), `settings_index` (parser), `settings_fallback`; `session/` (the panel's whole pure model: query → results → `View`, input → `Intent`) |
| `dbb-win` | new modules | `apps_folder/` (§3), `control_panel/` (§4.5), `search_index/` (§4.2), `places` (§4.6), `recent` (§5), `settings_pages` (find the XML files, resolve indirect strings), `session/` (§7 and §7.1 `updates`), `clipboard`, `nls` (`decompose`) |
| `dbb-win::glyph` | changed | new glyphs: Search, Power, Lock, SignOut, Restart, Sleep, UpdateRestart, UpdateShutDown, Calculator, File, Folder, ControlPanel, Gear (if absent), WindowsStart |
| `dbb-shell::switcher` | changed | the shared hook thread (§2.8), tags, the scoped mouse hook, `FLUSH`, launcher atomics |
| `dbb-shell::top_bar::system` | changed | synthetic keys tagged `SYNTH_TAG` |
| `dbb-shell::popup` | changed | `Content::wants_text`, `Content::caret`, `popup::wants_text(hwnd)`, surrogate pairing, IME placement, a frame hook for the open/close motion (`Content::animating`, `Event::Frame`) |
| `dbb-shell::glass_window` | changed | `GlassWindow::hold_scheme` (§8.2.2 rule 3) |
| `dbb-shell::apps::icons` | changed | file-type icons by extension (`IconCache::get_type(ext, px)`) |
| `dbb-shell::launcher` (new) | new | `Launcher` (what the app holds: sources, catalog, pins, history, updates cache, actions), `sources/` (glue from the dbb-win workers, `WM_APP_LAUNCHER_DATA` mailbox), `pins`, `history`, `act`; `panel/` (the `popup::Content`, paint, menu levels, motion, drag) |
| `dbb-shell::app`, `msgs`, `top_bar::bars::platform`, `app/run.rs` | changed | wiring (§11, L12) |

**Shared types (L0 writes them; everything else builds on them).** Builders may refine names, not shapes; a change of
shape is a question to the coordinator, not a local decision.

```rust
// dbb-launcher::catalog
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folded { pub text: String, pub word_starts: Vec<u32> }        // fold::fold output (§4.1)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind { App, Setting, ControlPanel, Place, Action, Recent, File, Calc }
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {                      // one instant search item
    pub key: String,                    // "app:<id>", "set:<ms-settings uri>", "cpl:<parsing name>", "act:<action id>"
    pub kind: Kind,
    pub name: String,
    pub folded: Folded,
    pub keywords: Vec<Folded>,
    pub detail: String,                 // second text: "Settings", "Control Panel", "" for apps
    pub launch: Target,                 // what Enter opens
    pub admin_path: Option<String>,     // a file path for "Run as administrator" / "Open file location" (apps only)
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog { pub entries: Vec<Entry> }           // apps + settings + Control Panel + actions; immutable, in an Arc
#[derive(Clone, Debug, PartialEq)]
pub struct Tile { pub key: String, pub name: String, pub launch: Target, pub admin_path: Option<String> }  // a pin
#[derive(Clone, Debug, PartialEq)]
pub struct Doc { pub path: String, pub name: String, pub folder: String, pub type_text: String,
                 pub modified: i64 /* FILETIME */, pub is_folder: bool }               // a recent file or a file hit
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Facts { pub updates_pending: bool, pub file_search: bool, pub recent: bool, pub history: bool,
                   pub decimal: char, pub now_day: u32, pub apps_loaded: bool }

// dbb-launcher::intent
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target { AppsFolder(String) /* AUMID or apps-folder id */, Path(String) /* file, parsing name */, Uri(String) /* ms-settings: */ }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power { Lock, Sleep, SignOut, Restart, ShutDown, UpdateRestart, UpdateShutDown }
impl Power { pub const fn arms_first(self) -> bool { !matches!(self, Power::Lock | Power::Sleep) } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinList { Launcher, Dock }
#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    Open { key: String, launch: Target },
    Locate { path: String },                         // select in Explorer
    RunAsAdmin { path: String },
    Copy { text: String },
    Power(Power),
    WindowsStart,
    AccountSettings,
    SetPin { list: PinList, tile: Tile, on: bool },
    MovePin { from: usize, to: usize },
    Picked { query: String, key: String },           // usage record (§4.1); never for files
    FileQuery { generation: u64, sql: String },      // for the files worker (§4.2); generations only grow, never reset per panel session
}

// dbb-launcher::view
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section { TopHit, Calc, Apps, Settings, Actions, Files, Pinned, Recent }
#[derive(Clone, Debug, PartialEq)]
pub struct Row { pub section: Section, pub key: String, pub kind: Kind, pub title: String, pub detail: String,
                 pub icon: Option<Target>, pub armed: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FooterItem { Account, WindowsStart, Power }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus { Field, Row(usize), Tile(usize), Footer(FooterItem) }
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem { pub label: String, pub intent: Intent, pub enabled: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct Menu { pub anchor: Focus, pub items: Vec<MenuItem>, pub selected: Option<usize> }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint { NoPins, LoadingApps, NoResults }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub query: String, pub caret: usize, pub anchor: usize,     // UTF-16 units (field model)
    pub rows: Vec<Row>, pub tiles: Vec<Tile>, pub first_row: usize,
    pub focus: Option<Focus>, pub hint: Option<Hint>, pub files_pending: bool,
    pub updates_pending: bool, pub user: String, pub menu: Option<Menu>,
}
```

---

## 11. Work packages

### 11.0 Rules for every package

- **Branches.** L0 makes the integration branch `launcher` from `main`. Every package works in its own worktree and
  branch made from `launcher` at the start of its wave (`code-structure.md` "Where the agents work") and merges back
  into `launcher`. `main` receives `launcher` once, after L12 and the milestone suite, so `main` never holds code that
  nothing calls.
- **Files.** Only the files listed under "Owns". No two packages of one wave own the same file. A file a later wave
  changes again is named in that package.
- **Checks.** `cargo check -p` while editing; once at the end `cargo test -p <crate>` and `cargo clippy -p <crate>` for
  the touched crates, `cargo fmt -p <crate>`, `powershell -File tools\style\check.ps1 <touched paths>` with its result
  line in the report; commit with `git commit -- <paths>`. Builds at idle priority with 2 jobs when the owner uses the
  PC (`AGENTS.md`). Until L12, `cargo clippy -p dbb-shell` on `launcher` may warn `dead_code` **only** for items this
  section names as called by a later package; any other warning fails the check; no `#[allow(dead_code)]`.
- **No agent runs a desktop test** (the panel takes the foreground and the hook reads the keyboard): the owner's checks
  are §11.6. An `#[ignore]` test that only reads system data (apps folder, Control Panel folder, index, recent folder,
  Windows Update state) may be run once with `--ignored` and its printed numbers reported; it opens no window, sends no
  input and launches nothing.
- **Size.** Each package is sized for one dev session under about 150k tokens; the line figures are estimates of new
  code without tests.

### 11.1 Summary

| Wave | Pkg | Owns (short) | Depends on | Check (short) |
|---|---|---|---|---|
| 0 | L0 scaffold and shared types | root `Cargo.toml`; `dbb-launcher` crate skeleton with `catalog`, `intent`, `view`; empty module files in `dbb-launcher` and `dbb-win`; `dbb-win/src/lib.rs`; `dbb-shell/Cargo.toml`; `docs/code-structure.md` | — | `cargo check --workspace`; types compile; style check |
| 1 | L1 Win machine | `dbb-launcher/src/{winkey,typeahead}{.rs,/tests.rs}` | L0 | §2.2 table, one test per row; never swallows Win (property test) |
| 1 | L2 search core | `dbb-launcher/src/{fold,matcher,rank,usage,results,actions}{.rs,/tests.rs}` | L0 | tiers, bonuses, kinds incl. Control Panel and update actions; 3,000 items < 30 ms debug |
| 1 | L3 calculator | `dbb-launcher/src/calc/**` | L0 | grammar, locale, limits, units, fuzz loop |
| 1 | L4 field, nav, layout | `dbb-launcher/src/{field,nav,layout}{.rs,/tests.rs}` | L0 | §8.3 table, arming incl. update rows, geometry × DPI, hit test |
| 1 | L5 parsers | `dbb-launcher/src/{index_sql,settings_index}{.rs,/tests.rs}`, `settings_fallback.rs` | L0 | hostile SQL input, sample parse, fallback ≥ 40 |
| 1 | L6 apps folder | `dbb-win/src/apps_folder/**`, `dbb-win/src/nls.rs` (+ `nls/tests.rs`) | L0 | pure debounce and dedupe; `#[ignore]` live counts and ms |
| 1 | L6b Control Panel | `dbb-win/src/control_panel/**` | L0 | pure canonical words and id parsing; `#[ignore]` live list, ms, modules loaded, `SHCreateItemFromParsingName` round trip |
| 1 | L7a search index | `dbb-win/src/search_index/**` | L0 | generation handling; `#[ignore]` live query |
| 1 | L7b system | `dbb-win/src/{recent.rs, recent/tests.rs, settings_pages.rs, settings_pages/tests.rs, clipboard.rs}` | L0 | sort, cap, privacy decision; `#[ignore]` live counts |
| 1 | L7c session and updates | `dbb-win/src/session/**` | L0 | flags × Fast Startup × updates, reasons; `perform` never called; `#[ignore]` live `RebootRequired` with ms and service state |
| 1 | L8 config and settings window | `crates/dbb-config/**`, `crates/dbb-settings/**` | L0 | keys, defaults (code vs release), `LOCAL_KEYS`, page |
| 1 | L9 popup host, icons, glyphs | `dbb-shell/src/popup/**`, `dbb-shell/src/apps/icons/**`, `dbb-win/src/glyph/**` | L0 | text input, caret, frame hook, type icons, glyph rasters; existing tests unchanged |
| 1 | L13 glass scheme hold | `dbb-shell/src/glass_window/{mod.rs, popup.rs, refraction/mod.rs, refraction/scheme.rs, refraction/frames.rs, refraction/tests/mod.rs, refraction/tests/scheme_hold.rs}` (new) | L0 | hold rule tests; existing `glass_window` tests unchanged |
| 2 | L10 shared hook | `dbb-shell/src/switcher/**` (listed), `top_bar/system.rs` (+ tests), `app/switch.rs` (+ tests) | L1 | existing switcher tests; gate truth table; tags; lifecycle |
| 2 | L11 launcher core | `dbb-shell/src/launcher/{mod.rs, sources/**, catalog.rs, pins.rs, history.rs, act.rs, updates.rs}` + tests, `mod launcher;` in `main.rs`, `mod lnk` visibility in `actions/mod.rs` | L2, L5, L6, L6b, L7a, L7b, L7c, L8 | catalog build, pins seed once, history on/off, act per intent, updates cache rule |
| 2 | L14 session model | `dbb-launcher/src/session/**` | L2, L3, L4, L5 | end-to-end pure scenarios: typing, ranking, sections, arming, menus, files generations |
| 3 | L15 panel | `dbb-shell/src/launcher/panel/**`; in `launcher/mod.rs` the `mod panel;` line and `Launcher::{open, close, toggle, is_open, sync_panel}` | L9, L10, L11, L13, L14 | content decisions as pure tests; paint compiles against `GlassWindow`; glass rules of §8.2.2 asserted |
| 4 | L12 wiring, docs, credits | `dbb-shell/src/app/*` (listed), `msgs.rs` (+ tests), `top_bar/bars/platform.rs`, `CREDITS.md`, three docs | all | `cargo test`/`clippy -p dbb-shell` clean (no dead code left); trace lines; perf before/after; hand-over to §11.6 |

### 11.2 Wave 0

#### L0 scaffold and shared types (S, about 350 lines)

- **Owns:** root `Cargo.toml` (member `crates/dbb-launcher`; `dbb-launcher` in `[workspace.dependencies]`; `windows`
  features as `cargo check` asks for them among `Win32_System_Search`, `Win32_System_Search_Common`,
  `Win32_System_Shutdown`, `Win32_System_UpdateAgent`, `Win32_System_Services`, `Win32_UI_Input_Ime`,
  `Win32_Security_Authentication_Identity`, `ApplicationModel`; nothing else); `Cargo.lock` (only the new path crate);
  `crates/dbb-launcher/{Cargo.toml, src/lib.rs, src/catalog.rs, src/intent.rs, src/view.rs}`; the empty module files
  `crates/dbb-launcher/src/{winkey.rs, typeahead.rs, fold.rs, matcher.rs, rank.rs, usage.rs, results.rs, actions.rs,
  field.rs, nav.rs, layout.rs, index_sql.rs, settings_index.rs, settings_fallback.rs, calc/mod.rs, session/mod.rs}`;
  `crates/dbb-win/src/lib.rs` (the `pub mod` lines `apps_folder`, `clipboard`, `control_panel`, `nls`, `recent`,
  `search_index`, `session`, `settings_pages`, each with a one-line doc) and the empty files `apps_folder/mod.rs`,
  `control_panel/mod.rs`, `search_index/mod.rs`, `session/mod.rs`, `recent.rs`, `settings_pages.rs`, `clipboard.rs`,
  `nls.rs`; `crates/dbb-shell/Cargo.toml` (dependency on `dbb-launcher`); `docs/code-structure.md` (a short
  "`dbb-launcher`" section: purpose, no `windows`, `forbid(unsafe_code)`).
- **Inputs:** none.
- **Work:** the types of §10 exactly (derives as written, doc comments, `Power::arms_first`); no other logic. Make the
  branch `launcher` from `main` and commit there.
- **Check:** `cargo check --workspace` (timeout 900000 ms: new `windows` features rebuild it); `cargo test -p
  dbb-launcher` (one test: `Power::arms_first` for each variant); style check on `crates/dbb-launcher`; `Cargo.lock`
  diff holds only the new crate.

### 11.3 Wave 1 (thirteen packages in parallel, disjoint files)

#### L1 Win machine (M, about 450 lines)

- **Owns:** `crates/dbb-launcher/src/{winkey.rs, winkey/tests/, typeahead.rs, typeahead/tests.rs}`.
- **Inputs:** none beyond `std`. The tag values are constants of this module (`MASK_TAG`, `LADDER_TAG`, `REPLAY_TAG`,
  `SYNTH_TAG`, values in §2.2 and §2.8); L10 reads them from here.
- **Work:** §2.2 and §2.3 as pure code, with this API:
  ```rust
  pub struct KeyIn { pub vk: u32, pub scan: u32, pub flags: u32, pub up: bool, pub repeat: bool, pub own: bool,
                     pub alt: bool, pub ctrl: bool, pub shift: bool, pub wins_down: u8, pub time: u32 }
  pub struct Facts { pub active: bool, pub panel_open: bool, pub acked: u32 }
  pub enum Mouse { Button, Wheel }
  pub enum MouseHook { Keep, Arm, Disarm }
  pub enum Trigger { WinKey, CtrlEsc }
  pub enum Cmd { Open { seq: u32, trigger: Trigger }, Close { seq: u32 } }
  pub enum Ahead { Keep, Hold, Flush, Drop }
  pub struct Verdict { pub swallow: bool, pub mask: bool, pub mouse: MouseHook, pub post: Option<Cmd>, pub ahead: Ahead }
  impl Machine { pub const fn new() -> Self; pub const fn with_seq(last_seq: u32) -> Self; // new() = with_seq(0)
                 pub const fn is_opening(&self) -> bool; pub fn key(&mut self, k: KeyIn, f: Facts) -> Verdict;
                 pub fn mouse(&mut self, m: Mouse, now: u32, win_down: bool) -> MouseHook;
                 pub fn timer(&mut self) -> Ahead;            // the 600 ms thread timer
                 pub fn flush(&mut self, seq: u32) -> Ahead;  // the UI's FLUSH, with the number of its open
                 pub fn posted(&mut self, ok: bool); }       // Machine and Buffer are Copy
  // typeahead: Buffer (fixed array of 32 KeyIn + 256-bit held set; no allocation)
  impl Buffer { pub const fn new() -> Self; pub fn push(&mut self, k: KeyIn) -> bool; pub fn take(&mut self) -> &[KeyIn];
                pub fn held(&self, vk: u32) -> bool; pub fn clear(&mut self) -> usize /* dropped count */; }
  ```
- **Contract for L10 (the caller; L1's audit settled it):**
  - `KeyIn.repeat` = the key was already down before the event: `GetAsyncKeyState(vk) & 0x8000` read before the event is
    processed. `ctrl`, `shift` (`GetAsyncKeyState`) and `alt` (`LLKHF_ALTDOWN`) are filled for **every down**; the use
    per state is in §2.2. `scan` and `flags` are passed through for the replay; the fake AltGr Ctrl is scan `0x21D`.
  - `KeyIn.wins_down` = the physical state of both Win keys before the event, read for every down: bit 0 (value 1) is
    `GetAsyncKeyState(VK_LWIN) & 0x8000`, bit 1 (value 2) is `GetAsyncKeyState(VK_RWIN) & 0x8000`. The machine keeps no
    Win state of its own.
  - Every `Verdict` field is performed, in order; `Arm` and `Disarm` must be idempotent (the machine repeats them).
    A mouse event of the scoped hook goes to `Machine::mouse`; its `Disarm` is honoured in every state.
  - After a verdict with `post: Some(Cmd::Open { .. })`, call `posted(ok)` with the result of the post, then check
    `is_opening()` for the 600 ms timer.
  - The UI's `FLUSH` carries the open number: `flush(seq)`; the 600 ms timer calls `timer()`. Both return `Ahead::Flush`
    or `Ahead::Keep`; on `Flush` the caller replays `Buffer::take()`.
  - Build the machine with `Machine::with_seq(last_seq)` and keep the last sequence number across hook restarts.
  - `MASK_TAG` and `LADDER_TAG` must equal `switcher::rules`'s mask tag and `dbb_activate::LADDER_TAG`; L10 adds a test
    that asserts it.
- **Check:** one test per row of the §2.2 table; Win+E, Win+L, Win+Shift+S, Win+arrow, both Win keys, Win+click,
  Win+wheel, repeat downs: no `Open`; Win alone: mask on down, `Open` on up; a second clean Win with the panel open:
  `Close`; Ctrl+Esc swallows exactly its down and up, Ctrl+Shift+Esc passes; `stale` after 300 ms passes without mask
  and clears on a later ack; own tags pass untouched; **a Win event is never swallowed** (property test over random
  sequences from a fixed seed); a mouse event with `win_down == false` resets the machine; type-ahead: the 32-event cap
  flushes, unmatched ups pass, Win/Alt/Ctrl drop, the timer flushes; `Machine` and `Buffer` allocate nothing (no `Vec`,
  `String` or `Box` in their fields). Audit additions (`winkey/tests/{recovery,contract,property}.rs`): a failed post
  forgets its open and sends one Win press to Windows; a lost Esc up, a lost Win up and a Ctrl repeat cost nothing; the
  mouse hook is disarmed in every state but an armed hold; `with_seq`; the numbered flush; AltGr held as typing; Ctrl+Win
  and Shift+Win masked without a panel; no second `Open` from a Win tap while `Opening` (and `Close` when the panel is
  open); a lost up of one Win key blocks neither the other Win key nor Ctrl+Esc (`wins_down` is physical); the first key
  typed in the Esc roll-over reaches the panel. The property test models the keys physically down (lost ups, both Win keys, own events, AltGr, Ctrl repeats, failed posts, a slow UI) and asserts: a
  swallowed up follows a swallowed down of the same key (Esc too), the hook is armed exactly in an armed `WinHeld`, a
  fresh Win press the machine may take (the other Win key physically up) is masked, a repeat never drops the buffer, and
  after a few clean Win taps with an answering UI (both keys, LWin alone, RWin alone) every press is masked again and
  nothing is stuck.

#### L2 search core (M, about 600 lines)

- **Owns:** `crates/dbb-launcher/src/{fold.rs, fold/tests.rs, matcher.rs, matcher/tests.rs, rank.rs, rank/tests.rs,
  usage.rs, usage/tests.rs, results.rs, results/tests.rs, actions.rs, actions/tests.rs}`.
- **Inputs (L0):** `catalog::{Folded, Kind, Entry, Catalog, Doc}`, `intent::{Power, Target}`, `view::{Row, Section}`.
- **Work:** §4.1. API:
  ```rust
  pub fn fold::fold(decomposed: &str) -> Folded;            // marks dropped, lower-cased, word starts kept
  pub fn matcher::score(name: &Folded, query: &Folded) -> Option<(Tier, i32)>;
  pub struct Usage { .. } impl Usage { pub fn from_json(s: &str) -> Option<Usage>; /* None: damaged file, leave it alone
                                                                                       (L11 also refuses > 256 KB) */
      pub fn to_json(&self) -> String;
      pub fn record(&mut self, query: &str, key: &str, day: u32); pub fn bonus(&self, key: &str, day: u32) -> i32;
      pub fn learned(&self, query: &str) -> Option<&str>; pub fn clear(&mut self); }
  pub fn rank::rank(entries: &[Entry], query: &Folded, usage: &Usage, day: u32, updates_pending: bool,
                    out: &mut Vec<(usize, i32)>);
  pub fn results::sections(ranked: &[(usize, i32)], entries: &[Entry], calc: Option<Row>, files: &[Doc]) -> Vec<Row>;
  pub fn actions::entries() -> Vec<Entry>;          // Lock, Sleep, Sign out, Restart, Shut down, Update and restart,
                                                    // Update and shut down; English names and synonyms
  pub fn actions::armed_text(p: Power) -> &'static str;   // "Press Enter again to …"
  pub fn actions::power_of(key: &str) -> Option<Power>;
  ```
- **Check:** each tier with examples (exact > prefix > word prefix > initials > substring > fuzzy); diacritics fold
  (input given pre-decomposed, as `nls::decompose` returns it); camelCase words; keyword −150; kind bonuses (app +30,
  setting 0, Control Panel −20, action −50); power and update actions only at tier ≥ 800, never fuzzy; **update actions
  absent when `updates_pending` is false**; usage decay (14-day half-life) and cap; learned pick +300; uninstaller
  penalty; ties; section caps (Settings 4 counts Control Panel rows too); top hit ≥ 500; usage JSON round trip, caps
  (500/300), bad file → `None`, 20,000 items and picks load in under 1 s; separator-only queries (`.`, `-`, `_`) match
  nothing; one-character queries match no action, spaces and separators not counted (`"a "`, `" l"`, `"s "`); a no-break
  or ideographic space splits words like an ASCII space (`"visual\u{a0}studio"`, `"code\u{a0}"`); `rank` of 3,000 synthetic entries under 30 ms in a debug test.

#### L3 calculator (M, about 450 lines)

- **Owns:** `crates/dbb-launcher/src/calc/**` (`mod.rs`, `lex.rs`, `parse.rs`, `units.rs`, `format.rs`, `tests/…`; the
  builder splits as the size rules need).
- **Inputs:** none.
- **Work:** §4.4. API: `pub struct Answer { pub value: f64, pub text: String, pub detail: String /* "= 4.5" or
  "12 in → 30.48 cm" */ }`; `pub fn evaluate(query: &str, decimal: char) -> Option<Answer>`.
- **Check:** precedence, right-associative `^`, unary minus, `%`, functions, constants, hex, exponents; `,` as the
  decimal separator; the trigger rule (a bare number and plain words: `None`); depth 32 and 128 characters refused;
  division by zero and NaN: `None`; 12 significant digits; every unit pair and temperature; garbage and very long input
  never panic (a fuzz-style loop over a fixed seed).

#### L4 field, nav, layout (M, about 650 lines)

- **Owns:** `crates/dbb-launcher/src/{field.rs, field/tests.rs, nav.rs, nav/tests.rs, layout.rs, layout/tests.rs}`.
- **Inputs (L0):** `view::{View, Row, Section, Focus, FooterItem, Menu, Hint}`, `intent::Power::arms_first`,
  `catalog::Tile`.
- **Work:** §8.1, §8.3, §8.4 model. API:
  ```rust
  pub struct Field { .. }  impl Field { pub fn text(&self) -> &str; pub fn caret(&self) -> usize; pub fn anchor(&self) -> usize;
      pub fn insert(&mut self, s: &str); pub fn paste(&mut self, s: &str) /* 256 chars, breaks to spaces */;
      pub fn key(&mut self, k: EditKey) -> bool /* changed */; pub fn select_all(&mut self);
      pub fn selected(&self) -> &str; pub fn is_empty(&self) -> bool; pub fn clear(&mut self); }
  pub enum Move { Up, Down, Left, Right, PageUp, PageDown, Tab { back: bool }, Home, End }
  pub struct Nav { .. }  impl Nav { pub fn new(power_of: fn(&str) -> Option<Power>) -> Self;
      pub fn reset(&mut self, rows: &[Row], tiles: usize, query_empty: bool) /* query or empty-query change: top hit */;
      pub fn rows_changed(&mut self, rows: &[Row], tiles: usize) /* late rows: selection and arming stay on their key */;
      pub fn step(&mut self, m: Move, rows: &[Row], tiles: usize, page: usize) -> Focus;
      pub fn select(&mut self, f: Focus) /* hover, click */;
      pub fn enter(&mut self, rows: &[Row], now_ms: u64 /* monotonic ms */) -> EnterResult /* Act | Armed | Nothing */;
      pub fn disarm(&mut self) -> bool; pub fn tick(&mut self, now_ms: u64) -> bool /* 3 s arming ended */;
      pub fn esc(&mut self, query_empty: bool) -> EscResult /* ClearQuery | Close */; pub fn focus(&self) -> Option<Focus>;
      pub fn armed_row(&self, rows: &[Row]) -> Option<usize> /* for Row::armed */;
      pub fn arrows_move_selection(&self) -> bool /* tile or footer: Left/Right go to the selection, else to the caret */; }
  pub struct Geometry { .. }  pub fn layout(view: &View, work: RectI, dpi: u32) -> Geometry;
  pub fn scroll_to(view: &View, work: RectI, dpi: u32, row: usize) -> usize /* first_row that shows row */;
  pub fn max_first_row(view: &View, work: RectI, dpi: u32) -> usize /* layout clamps first_row to it */;
  impl Geometry { pub fn window(&self) -> RectI /* maximum glass + film, cut to the work area */; pub fn glass(&self) -> RectI;
      pub fn max_glass(&self) -> RectI; pub fn hit(&self, x: i32, y: i32) -> Option<Focus>; pub fn rows_visible(&self) -> usize;
      pub fn row_rect(&self, row: usize) -> Option<RectI>; pub fn tile_rect(&self, tile: usize) -> Option<RectI>;
      pub fn footer_rect(&self, item: FooterItem) -> RectI; pub fn menu_hit(&self, x: i32, y: i32) -> Option<usize>;
      pub fn text_left(&self) -> i32; pub fn caret_rect(&self, caret_x: i32) -> RectI /* never right of the field */; }
  ```
  (`RectI` is a local `{ left, top, right, bottom }` of `i32`; text widths come in from the caller, the pure crate does
  not measure text.)
- **Check:** field: insert, delete, word moves, select all, surrogate pairs never split, 256-char paste cut; nav: every
  row of the §8.3 table, arming and disarming of sign out, restart, shut down **and both update rows**, lock and sleep
  never arm, Esc twice, Tab through the footer's three items, grid moves; layout: sizes × DPI 96/144/192, 92 % width
  clamp, 75 % height clamp and row scrolling, 18 % top rule kept inside the work area, **`window()` and `max_glass()`
  identical for every view of one work area and DPI** (the §8.2.2 rule 1 precondition), hit test of rows, tiles and
  footer items.

#### L5 parsers (S to M, about 400 lines)

- **Owns:** `crates/dbb-launcher/src/{index_sql.rs, index_sql/tests.rs, settings_index.rs, settings_index/tests.rs,
  settings_fallback.rs}` (+ a trimmed sample file under `settings_index/` if the builder needs one).
- **Inputs:** none.
- **Work:** §4.2 query, §4.3 parser and fallback. API: `pub fn index_sql::build(words: &[&str], limit: u32) ->
  Option<String>`; `pub struct RawPage { pub uri: String /* a page id or deep link, not an ms-settings: URI */, pub
  title: String /* may be an indirect "@…" string */, pub keywords: Vec<String> }`; `pub fn
  settings_index::parse(xml: &str) -> Vec<RawPage>` (a small scanner over the shapes the file uses; no new crate); `pub
  fn settings_fallback::pages() -> &'static [(&'static str, &'static str, &'static [&'static str])]`, the v1 source of
  the Settings rows (§4.3).
- **Check:** SQL: whitelist sanitiser against quotes (including look-alike modifier letters), `*`, `'`, `--`, `;`,
  parentheses, keywords, words with no letter or digit, the 5-word cap, `TOP n`; settings parser over a trimmed sample
  written by the builder from the file on this PC (no copy of the whole file in the repo), dedupe, whole attribute
  names, unknown shapes skipped, linear time on 80,000 bare `&`; fallback ≥ 40 entries, all `ms-settings:`, no two
  entries for one Windows 11 page.

#### L6 apps folder (M, about 450 lines)

- **Owns:** `crates/dbb-win/src/apps_folder/**`, `crates/dbb-win/src/nls.rs`, `crates/dbb-win/src/nls/tests.rs`.
- **Inputs:** none beyond `windows`.
- **Work:** §3 (enumerate, watch, package events, debounce, background mode) and `nls::decompose`. API:
  ```rust
  pub struct AppEntry { pub id: String, pub name: String, pub target: Option<String> }
  pub enum AppsEvent { List(std::sync::Arc<Vec<AppEntry>>), Failed(String) }
  pub fn start(notify: impl Fn(AppsEvent) + Send + Sync + 'static) -> Watcher; // Drop ends the thread (joined)
  pub fn nls::decompose(s: &str) -> String;                                // NormalizeString(NormalizationD)
  ```
- **Check:** pure: dedupe by id, the 2 s debounce decision, event coalescing; `decompose("Café")` ends in U+0301;
  `#[ignore]` live test prints the count, ten sample ids and the cold and warm enumeration ms (run once, numbers in the
  report).

#### L6b Control Panel items (M, about 350 lines)

- **Owns:** `crates/dbb-win/src/control_panel/**` (`mod.rs`, `enumerate.rs`, `watch.rs`, `modules.rs`, `tests.rs`).
- **Inputs:** none beyond `windows` (the 2 s debounce is written here too; it is ten lines and L6 is parallel).
- **Work:** §4.5. API:
  ```rust
  pub struct CplItem { pub id: String /* SIGDN_DESKTOPABSOLUTEPARSING */, pub name: String, pub canonical: Option<String> }
  pub enum CplEvent { List(std::sync::Arc<Vec<CplItem>>), Failed(String) }
  pub fn start(notify: impl Fn(CplEvent) + Send + 'static) -> Watcher;    // Drop waits ≤ 2 s, then leaks a hung worker
  // A worker that comes back from a hung vendor module may call `notify` once after the drop: L11's callback must only
  // post (to a window or channel that tolerates a closed receiver), never touch freed state.
  pub fn canonical_words(canonical: &str) -> Vec<String>;                  // "Microsoft.DeviceManager" -> ["device", "manager"]
  pub fn clsid_of(id: &str) -> Option<&str>;                               // the last "::{…}" of a parsing name
  ```
  Enumerate the Control Panel folder; if the live test shows categories, enumerate the all-items child instead (§4.5)
  and say which in the report. Watch the four registry keys with `RegNotifyChangeKeyValue` (re-armed after each signal;
  a missing key is skipped).
- **Check:** pure: `canonical_words` (company dropped, camelCase split, digits kept), `clsid_of` on the shapes the live
  test printed, debounce; `#[ignore]` live test (run once) prints: the count, ten ids and names, cold and warm ms,
  `SHParseDisplayName` success for **every** id (nothing opened), the canonical names found, and the modules loaded into
  the test process during enumeration that are outside `%WINDIR%` (expected none; any is reported as the §12 risk).

#### L7a search index (M to L, about 500 lines)

- **Owns:** `crates/dbb-win/src/search_index/**`.
- **Inputs:** none beyond `windows`.
- **Work:** §4.2 OLE DB worker. API:
  ```rust
  pub struct FileHit { pub path: String, pub name: String, pub type_text: String, pub modified: i64, pub folder: bool }
  impl Index { pub fn start(notify: impl Fn(u64, Result<Vec<FileHit>, String>) + Send + 'static) -> Self;
               pub fn query(&self, generation: u64, sql: String); pub fn release(&self); }   // Drop ends the thread
  ```
- **Check:** pure: generation handling (an older answer is dropped, also after a release, since generations never
  restart; the latest request wins; a spawn failure answers `Err` and the next query retries); `#[ignore]` live test runs
  one query for a word the builder picks, prints hit count and ms (cold, warm).

#### L7b system (M, about 400 lines)

- **Owns:** `crates/dbb-win/src/{recent.rs, recent/tests.rs, settings_pages.rs, settings_pages/tests.rs, clipboard.rs}`.
- **Inputs:** none beyond `windows`. The `.lnk` bytes are parsed in the shell (L11, `actions::lnk::parse`), not here.
- **Work:** §5, §4.3 file finding and indirect-string resolution, clipboard. API:
  ```rust
  pub struct RecentLink { pub file_name: String /* without ".lnk" */, pub bytes: Vec<u8>, pub modified: i64 }
  pub fn recent::tracking_on() -> bool;                     // policy and Start_TrackDocs
  pub fn recent::read(max: usize) -> Vec<RecentLink>;       // newest first; files over 64 KB skipped; blocking, call on a worker
  pub fn settings_pages::files() -> Vec<std::path::PathBuf>;
  pub fn settings_pages::resolve(indirect: &str) -> Option<String>;   // SHLoadIndirectString, then the .pri fallback
  pub fn clipboard::set_text(s: &str) -> Result<(), String>;
  pub fn clipboard::get_text(max_chars: usize) -> Option<String>;   // call on a worker
  ```
- **Check:** `recent`: sort and cap on synthetic entries, the policy/registry decision as a pure function; `#[ignore]`
  live test lists the recent count, the settings index file count and the resolved-string ratio.

#### L7c session and updates (S to M, about 300 lines)

- **Owns:** `crates/dbb-win/src/session/**` (`mod.rs`, `tests.rs`, `updates.rs`, `updates/tests.rs` if needed).
- **Inputs:** none beyond `windows`.
- **Work:** §7 and §7.1. API:
  ```rust
  pub enum PowerAction { Lock, Sleep, SignOut, Restart, ShutDown, UpdateRestart, UpdateShutDown,
                         RestartAnyway, ShutDownAnyway, UpdateRestartAnyway, UpdateShutDownAnyway /* + SHUTDOWN_FORCE_OTHERS */ }
  impl PowerAction { pub fn anyway(self) -> Option<PowerAction>; pub fn forces_others(self) -> bool; }
  pub enum PowerError { OthersSignedIn, Scheduled, Other(String) }           // Display: the panel's text
  pub fn shutdown_flags(a: PowerAction, fast_startup: bool) -> Option<u32>;   // pure; None for Lock, Sleep, SignOut
  pub fn reason(a: PowerAction) -> u32;                                       // pure (§7 codes)
  pub fn fast_startup() -> bool;
  pub fn modern_standby() -> bool;
  pub fn perform(a: PowerAction) -> Result<(), PowerError>;                  // never in tests; Sleep returns after the resume
  pub fn user_display_name() -> Option<String>;
  pub fn updates::reboot_required() -> Result<bool, String>;                 // WUA; blocking; COM initialised by the caller's thread or here (MTA)
  ```
- **Check:** `shutdown_flags` for each action × Fast Startup: `UpdateShutDown` is `SHUTDOWN_POWEROFF |
  SHUTDOWN_INSTALL_UPDATES` with **no** `SHUTDOWN_HYBRID` even with Fast Startup on, `UpdateRestart` is `SHUTDOWN_RESTART
  | SHUTDOWN_INSTALL_UPDATES`, no action ever carries `SHUTDOWN_FORCE_SELF`, `SHUTDOWN_FORCE_OTHERS` or
  `SHUTDOWN_GRACE_OVERRIDE`; `reason` is planned and nonzero for every action; **no test calls `perform`** (grep in the
  report); `#[ignore]` live test (read only) prints `reboot_required()`, its ms (cold, warm), and the `wuauserv` state
  before and after.

#### L8 config and settings window (M, about 400 lines)

- **Owns:** `crates/dbb-config/**`, `crates/dbb-settings/**`.
- **Inputs (existing):** the settings section pattern of `switcher.*`; `preset::keys`; the release defaults file.
- **Work:** §9. `dbb_config::Launcher { enabled, win_key, file_search, recent_files, history, pinned: Option<Vec<Pin>> }`
  in `Settings::launcher`; code defaults as the table; `crates/dbb-config/defaults/settings.json` gets
  `"launcher": {"enabled": true, "win_key": true, …}` (no `pinned`); every `launcher.*` key in `LOCAL_KEYS`; settings
  window `Page::Launcher` with the rows and descriptions of §9 and the `when` gate.
- **Check:** defaults, round trip, bad values fall back with a warning, `pinned` absent vs empty kept apart, diff names
  each key; **a file without `launcher` reads `enabled == false`; `release_defaults()` reads `enabled == true`**; every
  `launcher.*` key in `LOCAL_KEYS` (the existing leaf test passes); settings rows: page, labels, the `when` gate,
  `--page launcher`.

#### L9 popup host, icons, glyphs (L, about 600 lines)

- **Owns:** `crates/dbb-shell/src/popup/**`, `crates/dbb-shell/src/apps/icons/**`, `crates/dbb-win/src/glyph/**`.
- **Inputs:** existing `popup` host, `dbb_win::frame_clock`, `anim::FrameLimit`, `dbb_config::target_fps`.
- **Work:** §8.4 items 2 and 3, and:
  ```rust
  trait Content { fn wants_text(&self) -> bool { false } fn caret(&self) -> Option<Rect> { None }
                  fn animating(&self) -> bool { false } }      // Event::Frame { now } while true
  pub fn popup::wants_text(hwnd: isize) -> bool;               // called by app/run.rs (L12)
  impl IconCache { pub fn get_type(&mut self, ext: &str, px: u32) -> Option<Arc<IconImage>>; }   // key "type:.docx"
  ```
  The frame hook: while `animating()` the host holds a frame clock for the popup's monitor and sends `Event::Frame`,
  drawing only when that monitor's `FrameLimit` says a frame is due; the last tick always draws; nothing at rest. The
  new glyphs of §10.
- **Check:** popup: surrogate pairing of `WM_CHAR`, `wants_text` lookup, caret and IME placement called only when the
  rectangle changed (pure decision), the frame hook ends with the last tick and follows `fps_ratio` (pure pacing test
  with a fake clock); existing popup, menu and popover tests unchanged and passing; icons: the type key never touches
  the file system (pure key test); glyph raster tests for the new glyphs. Dead code allowed until L15/L12:
  `popup::wants_text`, `IconCache::get_type`, the new glyphs.

#### L13 glass scheme hold (S, about 120 lines)

- **Owns:** `crates/dbb-shell/src/glass_window/{mod.rs, popup.rs, refraction/mod.rs, refraction/scheme.rs,
  refraction/tests/mod.rs, refraction/tests/scheme_hold.rs}` (the last one new; the existing `tests/hold.rs` is the
  bars' session hold and is not touched).
- **Inputs:** the existing scheme read (`refraction/scheme.rs`: `start_measure`, `poll_luma`) and popup mode
  (`glass_window/popup.rs`: `hide_popup`).
- **Work:** §8.2.2 rule 3. API and rule:
  ```rust
  impl GlassWindow { pub fn hold_scheme(&mut self, hold: bool); }      // no redraw by itself
  // refraction/scheme.rs, pure:
  pub(super) fn may_measure(scheme_auto: bool, live: bool, held: bool, measured_since_live: bool) -> bool
  //   = scheme_auto && live && !(held && measured_since_live)
  ```
  `measured_since_live` is set by a completed luma read and cleared whenever the window leaves live (pause, suspend,
  failure, back to option B). `start_measure` asks `may_measure`. `hide_popup` clears the hold. Nothing else changes.
- **Check:** pure tests of `may_measure` (all 16 combinations); the hand-over's first read still happens with the hold
  on (state test with the existing test rig of `refraction/tests`); a hidden popup window has no hold; every existing
  `glass_window` test passes unchanged (`cargo test -p dbb-shell glass_window`); clippy. Dead code allowed until L15:
  `hold_scheme`.

### 11.4 Wave 2 (three packages in parallel)

#### L10 shared hook (L, about 550 lines)

- **Owns:** `crates/dbb-shell/src/switcher/{mod.rs, hook.rs, hook/**, life.rs, life/**, rules.rs, rules/**, keys.rs,
  keys/**, tests.rs}`, `crates/dbb-shell/src/top_bar/{system.rs, system/tests.rs}`, `crates/dbb-shell/src/app/{switch.rs,
  switch/tests.rs}`.
- **Inputs (L1):** `dbb_launcher::winkey::{Machine, KeyIn, Facts, Verdict, Cmd, Mouse, MouseHook, Ahead}`,
  `dbb_launcher::typeahead::Buffer`, the four tag constants.
- **Work:** §2.4 to §2.9: both machines in the procedure (Win machine first, either swallows), the gate "switcher or
  launcher", the tag list in `switcher::rules` (`is_own_key` checks all four), the scoped mouse hook, `FLUSH` and the
  thread timer, `SYNTH_TAG` on the top bar's synthetic keys, re-install when Windows' Start appears while `active`.
  API for the app and the panel:
  ```rust
  pub const WM_APP_LAUNCHER: u32 = WM_APP + 0x82;
  pub fn switcher::hook::set_launcher_active(on: bool);
  pub fn switcher::hook::set_launcher_panel_open(open: bool);
  pub fn switcher::hook::ack_launcher(seq: u32);
  pub fn switcher::hook::flush_typeahead(seq: u32, to_panel: bool); // posts FLUSH(seq) to the hook thread (L1 `flush(seq)`)
  pub fn switcher::hook::decode_launcher(wparam: usize, lparam: isize) -> (dbb_launcher::winkey::Cmd, u32 /* tick */);
  pub fn Switcher::refresh_sticky(&mut self);                     // Sticky Keys changed: read it again (§2.4); SwitchState::refresh_sticky wraps it
  ```
  `switcher::hook` is `pub(crate)`. A key whose down the hook swallowed never reaches `GetAsyncKeyState`, so the thread
  keeps the last swallowed down and its tick (`WinState`) and treats its auto-repeats as repeats (§2.2): a held Ctrl+Esc
  opens the panel once. The procedure reads the switcher's flag on every event, so a machine that did not run while the
  flag was off is reset when it turns on. A replay (`send_held`) over a fullscreen app is dropped and counted as lost.
- **Check:** every existing switcher test passes unchanged; new: the gate truth table (switcher × launcher × fullscreen
  × `switcher.in_fullscreen` × locked × Sticky Keys; the launcher ignores the fullscreen fact); `is_own_key` covers the four tags; a lifecycle test with `hook: false` (start, flush
  message, stop: one `EV_ENDED`); the procedure's order through the pure `decide` layer; `top_bar::system` builds tagged
  inputs (pure test of the `INPUT` list); the flags the procedure reads (`life::active_flags`) against the gate truth
  table; a repeat of a swallowed key; `refresh_sticky`. Dead code allowed until L15/L12: the four functions above that
  the app calls (`set_launcher_panel_open`, `ack_launcher`, `flush_typeahead`, `decode_launcher`), `cmd::decode`,
  `SwitchState::set_launcher` and `refresh_sticky`.

#### L11 launcher core (L, about 950 lines)

- **Owns:** `crates/dbb-shell/src/launcher/{mod.rs, catalog.rs, catalog/tests.rs, pins.rs, pins/tests.rs, history.rs,
  history/tests.rs, act.rs, act/**, updates.rs, updates/tests.rs, path.rs, path/tests.rs, power.rs, power/tests.rs,
  receive.rs, testutil.rs, tests/**, sources/**}` (new), the `mod launcher;` line of `crates/dbb-shell/src/main.rs`,
  and in `crates/dbb-shell/src/actions/mod.rs` only the visibility of `mod lnk` (`pub(crate)`), so `sources/recent.rs`
  can call `actions::lnk::parse`. One line outside: `actions/exec.rs` `reveal` no longer logs the user's path.
- **Inputs:** L0 types; L2 `fold::fold`, `Usage`, `actions::entries`; L5 `settings_index::parse`,
  `settings_fallback::pages`; L6 `apps_folder::start`, `nls::decompose`; L6b `control_panel::{start, canonical_words}`;
  L7a `search_index::Index`; L7b `recent::{tracking_on, read, RecentLink}`, `settings_pages::{files, resolve}`,
  `clipboard::{set_text, get_text}`; L7c `session::{perform, fast_startup, user_display_name, PowerAction}`,
  `session::updates::reboot_required`; L8 `dbb_config::Launcher`; existing `apps::launch::{launch, launch_elevated,
  allow_foreground, Target}`, `actions` "Show in Explorer", `dbb_config::{update, atomic_write}`.
- **Work:**
  - `sources/`: start and stop the apps, Control Panel and files workers by the settings (§3, §4.5: the Control Panel
    thread at the first panel open), read the settings index on a worker after the app list (§4.3), the recent list on
    each open (§5: `recent::read(12)` on a worker, each link's bytes through `actions::lnk::parse`, the target's folder
    and name for the row; links that do not parse are skipped), all results through one mailbox and one post of `WM_APP_LAUNCHER_DATA = WM_APP + 0x83`.
  - `catalog.rs`: build the `Arc<Catalog>` from apps (+ uninstaller flag), settings pages, Control Panel items (kind
    `ControlPanel`, detail "Control Panel", keywords from `canonical_words`, launch `Target::Path(id)`), and the action
    entries; folded once with `nls::decompose` + `fold::fold` (the Settings index's words on the Settings worker, so a
    rebuild on the UI thread does not fold them again); rebuilt only when a source changed.
  - `pins.rs`: the seed rule of §6 (copy `dock.pinned` once when `launcher.pinned` is absent), pin/unpin for both lists
    (`app:` tiles only; two pins are the same app by AUMID when both have one, else by path, so two PWAs sharing a
    browser's proxy executable stay two pins), reorder by tile place; all writes through `dbb_config::update`. A pin with
    arguments starts by its path with them, never by its AUMID.
  - `history.rs`: load and save the usage file (§4.1), save 5 s after the last pick or at close through the app's
    deadline, delete when `launcher.history` goes off.
  - `updates.rs`: the §7.1 cache (answer and time; ask at open when older than 10 minutes or absent; drop on resume),
    the worker thread `dbb-launcher-wu`, the result through the mailbox. A worker that cannot start clears the "in
    flight" mark (`Os::ask_updates` returns whether it started); one that panics or leaves early still posts an `Err`.
    A `reboot_required` slower than 1 s logs one `info` line.
  - `act.rs`: run every `Intent` except `WindowsStart` (returned to the app as `AppRequest::WindowsStart`): open through
    `apps::launch` (`AppsFolder` → `Target::from_aumid`, `Path` → `Target::from_path`, `Uri` → `Target::from_path` of
    the URI), locate through "Show in Explorer", run as admin through `launch_elevated` (paths only), copy through
    `clipboard` on a worker, power through `session::perform` on a worker after the panel closed (`Power` →
    `PowerAction`), account settings through `ms-settings:yourinfo`. An `app:` item launches as the dock's click does
    (its first window is brought forward, by AUMID and by path); a failure of anything else is logged without its path.
  - API for L15 and L12:
    ```rust
    pub(crate) struct Launcher { .. }
    pub(crate) enum AppRequest {
        WindowsStart,
        PowerRefused(power::Refusal),   // open the launcher on the cursor's monitor; the panel reads `refusal()`
    }
    impl Launcher {
        pub(crate) fn new(settings: &dbb_config::Settings, notify_hwnd: isize) -> Self;
        pub(crate) fn apply_settings(&mut self, settings: &dbb_config::Settings);
        pub(crate) fn ui_ready(&mut self);                         // start the apps thread
        pub(crate) fn on_data(&mut self) -> bool;                  // drain the mailbox; true: something changed
        pub(crate) fn take_requests(&mut self) -> Vec<AppRequest>; // after on_data and execute, oldest first
        pub(crate) fn catalog(&self) -> std::sync::Arc<dbb_launcher::catalog::Catalog>;
        pub(crate) fn pins(&self) -> Vec<dbb_launcher::catalog::Tile>;
        pub(crate) fn recent(&self) -> Vec<dbb_launcher::catalog::Doc>;
        pub(crate) fn files(&self) -> Option<(u64, Vec<dbb_launcher::catalog::Doc>)>;
        pub(crate) fn usage(&self) -> &dbb_launcher::usage::Usage;
        pub(crate) fn facts(&self) -> dbb_launcher::catalog::Facts;
        pub(crate) fn user(&self) -> String;
        pub(crate) fn panel_opened(&mut self);                     // recent, updates, Control Panel start, seed pins
        pub(crate) fn panel_closed(&mut self);                     // release the index session, schedule the history write
        pub(crate) fn execute(&mut self, intent: dbb_launcher::intent::Intent) -> Option<AppRequest>;
        pub(crate) fn refusal(&self) -> Option<power::Refusal>;    // the held refusal of a power action, for this open
        pub(crate) fn execute_anyway(&mut self, action: dbb_launcher::intent::Power) -> bool; // the armed "... anyway" row
        pub(crate) fn on_resume(&mut self);                        // drop the updates cache
        pub(crate) fn deadline(&self) -> Option<std::time::Instant>;
        pub(crate) fn on_deadline(&mut self, now: std::time::Instant);
    }
    ```
- **Check:** pure tests: catalog built from fake source lists (kinds, details, keywords, launch targets; Control Panel
  entries never carry an `admin_path`); pins seed only when absent, never when empty, never twice; history off deletes
  and records nothing; the updates cache asks at the first open, not again within 10 minutes, again after `on_resume`;
  `act` maps each `Intent` to the right call through an injected runner (no real launch, no `perform`); `WindowsStart`
  comes back as `AppRequest`. `cargo test -p dbb-shell launcher`, clippy with dead code allowed for the API above until
  L15/L12.

#### L14 session model (M to L, about 650 lines)

- **Owns:** `crates/dbb-launcher/src/session/**`.
- **Inputs:** L0 types; L2 `fold`, `rank::rank`, `results::sections`, `actions`, `Usage`; L3 `calc::evaluate`; L4
  `Field`, `Nav`; L5 `index_sql::build`.
- **Work:** the panel's whole behaviour without a window: the query (field), instant results on every change
  (rank + sections + calculator row), the files debounce (a 100 ms timer request, then `Intent::FileQuery` with a new
  generation; stale answers dropped), selection and arming (nav), the menu levels (context menu per kind, power menu
  with the update rows only when `updates_pending`, account menu), and `View` for painting. API:
  ```rust
  pub const CALC_KEY: &str = "calc";                 // the calculator row's key
  pub const FILES_DEBOUNCE_MS: u64 = 100;            // typing pause before the files request
  pub const FILES_ANSWER_TIMEOUT_MS: u64 = 5_000;    // safety net: no answer, stop waiting
  pub const CLICK_CONFIRM_MS: u64 = 600;             // a second click or Enter on an armed row acts after this
                                                     // (longer when the double-click time + 100 ms is more, 2 s at most)

  pub struct Session { .. }
  pub enum Refusal { OthersSignedIn }                // why the system refused a power action (L7c's error)
  pub enum Timer { Keep, Start(u32), Stop }          // one-shot: the shell kills its timer on WM_TIMER, calls
                                                     // `timer`, then applies the new value
  pub struct Outcome { pub redraw: bool, pub close: bool, pub intents: Vec<Intent>, pub timer_ms: Timer,
                       pub forced_power: Option<Power> /* second Enter on an "... anyway" row; never in intents */ }
  impl Session {
      pub fn new(catalog: Arc<Catalog>, pins: Vec<Tile>, recent: Vec<Doc>, user: String, facts: Facts) -> Self;
      // The panel reopens after a refused power action: the "... anyway" row selected, NOT armed (empty query
      // only); no timer. One Enter or click arms it, a second one after the confirm delay forces. Actions that
      // cannot be refused: unchanged session, empty outcome.
      pub fn with_refusal(self, power: Power, refusal: Refusal, now_ms: u64) -> (Self, Outcome);
      pub fn set_catalog(&mut self, c: Arc<Catalog>) -> Outcome;      // keeps query and, when possible, the selection; closes a menu
      pub fn set_pins(&mut self, p: Vec<Tile>) -> Outcome;            // closes a menu
      pub fn set_recent(&mut self, r: Vec<Doc>) -> Outcome;
      pub fn set_files(&mut self, generation: u64, hits: Vec<Doc>) -> Outcome;   // other generation: ignored; the
                                                      // worker always answers, even with an empty list
      pub fn set_facts(&mut self, f: Facts) -> Outcome;               // closes a menu; file_search turned on during a query asks for files
                                                      // (the one call without a clock that may return Timer::Start)
      pub fn set_usage(&mut self, u: &Usage);
      pub fn set_dock_keys(&mut self, keys: Vec<String>);             // catalog keys on the dock, for the menu's dock row
      pub fn set_viewport(&mut self, work: RectI, dpi: u32);          // page keys and scroll-into-view
      pub fn set_double_click_ms(&mut self, ms: u32);                 // GetDoubleClickTime(); default 500
      // Typed (one character) or pasted text. `decompose` is nls::decompose of one character; the session calls
      // it once per distinct character of the query and folds from the results.
      pub fn text(&mut self, raw: &str, decompose: &dyn Fn(char) -> String, now_ms: u64) -> Outcome;
      // `repeat` is bit 30 of WM_KEYDOWN's lParam; a repeated Enter or Esc is ignored (no arming, no acting, no
      // close). A typed control character in `text` is ignored.
      pub fn key(&mut self, vk: u32, ctrl: bool, shift: bool, repeat: bool, now_ms: u64) -> Outcome;
      pub fn hover(&mut self, f: Option<Focus>) -> Outcome;
      pub fn click(&mut self, f: Focus, right: bool, now_ms: u64) -> Outcome;   // a power row arms; a second click acts after CLICK_CONFIRM_MS
      pub fn scroll(&mut self, rows: i32) -> Outcome;                 // the wheel; positive: down
      pub fn menu_hover(&mut self, item: Option<usize>) -> Outcome;
      pub fn menu_click(&mut self, item: usize) -> Outcome;
      pub fn move_pin(&mut self, from: usize, to: usize) -> Outcome;
      pub fn timer(&mut self, now_ms: u64) -> Outcome;                // files debounce, files safety net, arming timeout
      pub fn view(&self) -> &View;
  }
  ```
  The query's folded form needs `nls::decompose`, which is not pure: the caller passes its per-character form in
  `text` (a paste needs no alignment of two strings). Every call that takes a clock restates the timer (`Start` or
  `Stop`); the others leave it (`Keep`). A files request that gets no answer within `FILES_ANSWER_TIMEOUT_MS` stops
  the Files section's wait (the timer drives it); a late answer to that request still counts. `set_files` (an accepted
  answer) restates the timer too, so no wake comes 5 s later. The caller must pass `repeat` from bit 30 of
  `WM_KEYDOWN`'s `lParam`: the popup host's key event must carry it (L15 owns that change in `popup/`), and the shell
  calls `set_double_click_ms(GetDoubleClickTime())` when it opens a session.
- **Check:** scenario tests over a fixed catalog: typing "note" puts Notepad as top hit; "device m" finds the Control
  Panel item Device Manager by name, and "manager" finds it by its canonical-name keyword; "2+3*4" shows the calculator row first and Enter gives
  `Copy`; "restart" Enter arms, a second Enter gives `Power(Restart)` and `close`; "update" shows no update row with
  `updates_pending` false and both with true; a held (repeated) Enter never arms, acts or forces; a double-click on a power row only arms; the "anyway" row shows only with an empty query; Esc clears, Esc closes; Tab reaches the three footer items; the power
  menu lists the update rows only when pending; a files answer of an old generation changes nothing (the session's
  generation counter lives for the process and is never reset when the panel closes and opens again, so an answer
  that arrives in a later panel session is old too); `Picked` is emitted
  for apps, settings and Control Panel items, never for files; `set_catalog` during a query keeps the query. `cargo test
  -p dbb-launcher`, clippy.

### 11.5 Wave 3 and 4

#### L15 panel (L, about 1,000 lines)

- **Owns:** `crates/dbb-shell/src/launcher/panel/**` (`mod.rs`, `content.rs`, `events.rs`, `outcome.rs`, `link.rs`,
  `ports.rs`, `paint/…`, `menus.rs`, `motion.rs`, `drag.rs`, `texts.rs`, tests in sibling files); in
  `crates/dbb-shell/src/launcher/mod.rs` only the `mod panel;` line and the forwarding methods `Launcher::{open, close,
  toggle, is_open, sync_panel}` (L11 is merged by then); the minimal key changes in `popup/` (below).
- **Inputs:** L14 `Session`, `Outcome`, `View`; L4 `layout::{layout, Geometry}`; L9 `Content::{wants_text, caret,
  animating}`, `Event::Frame`, `IconCache::get_type`, glyphs; L13 `GlassWindow::hold_scheme`; L10
  `set_launcher_panel_open`, `flush_typeahead`; L11 `Launcher` API; existing `popup::open`, `menu::style`,
  `bar::render::popup_look`, `dbb_win::text`, `apps::icons::shared`, `GlassWindow::{set_glass, set_glass_bounds}`.
- **Work:**
  - `content.rs`: the `popup::Content` of the panel: `max_levels` is **1**: the menu levels are drawn inside the panel's
    glass (the layout replaces the list area with the menu), so there is one window; `plan` (the window from
    `Geometry::window()`, constant for the open), `event` → `Session` calls, `wants_text` true, `caret` from the layout,
    `animating` during open/close and pin slides, `gives_foreground` true after a pick, `foreground_result` →
    `flush_typeahead`, `refracts` and `announces_close` left at their defaults (`true`), `closed` →
    `set_launcher_panel_open(false)` and `Work::Closed` (see the link below). The panel never calls the launcher from
    its window procedure.
  - **Input (`events.rs`).** A held key reaches the panel as `Event::KeyRepeat(vk)` (the host sends it to a content that
    `wants_text`; any other content still hears `Event::Key`), so a held Enter never arms. Ctrl counts only without Alt
    (AltGr is not Ctrl), for the session's flags and for Ctrl+V. Ctrl+V reads the clipboard on one worker at a time and
    leaves the text in a paste slot of this open (a new slot at every open: a paste that arrives after the close is never
    typed at the next open). A press below a glass shorter than the window closes with the 90 ms motion, as Esc does. A
    tile dropped on its own place was dragged, so it is never a click; new pins cancel a drag and a press. The session's
    clock (`last_clock`) moves only on a call that takes it.
  - **`popup/` changes (minimal).** `Event::KeyRepeat` (bit 30 of `WM_KEYDOWN`'s `lParam`) for text contents only;
    for a text content `WM_SYSKEYDOWN` + `VK_F10` is an `Event::Key` (Shift+F10 opens the menu of the selection) and
    both F10 messages are swallowed (no `SC_KEYMENU`: the menu mode would refuse later `SetForegroundWindow` calls).
    Alt+F4 and every other system key still go to `DefWindowProc`; other popups are unchanged. `make_ready` of a parked
    window resets the glass bounds (`set_glass_bounds(0, None)`) the panel pinned, so the next popup draws its own glass.
  - **The line to the launcher (`link.rs`).** The panel leaves its work (`Work::Intents`, `Work::Forced`, `Work::Closed`)
    in a thread-local list and posts `WM_APP_LAUNCHER_DATA`. The app's handler of that message runs, in this order,
    `Launcher::on_data`, `Launcher::sync_panel` (runs the work in order, `Work::Closed` among it as `panel_closed`; hands
    the launcher's newest data and a waiting paste to the open panel through `popup::content_changed`), then
    `Launcher::take_requests`. `open` runs `sync_panel` first, so what the closed panel left runs before `panel_opened`
    and never closes the panel being opened.
  - `paint/`: field, sections, rows, top hit, grid, footer (account disc, Windows Start, power with the update dot),
    hints (not drawn under a menu), the selected and hover plates, with the window's `look` (scheme of the hand-over in
    refraction). Each (glyph, size) has its own image slot. **Glass rules of §8.2.2:** every paint
    `set_glass(0, glass, radius)` with the current height, no animation of the height; at the first paint of an open,
    **after** that first `set_glass` (the window has no piece 0 to pin before it), `set_glass_bounds(0, Some(max_glass))`
    and `hold_scheme(true)`.
  - `menus.rs`: the context, power and account menu levels from `View::menu`.
  - `motion.rs`: open 140 ms grow and fade, close 90 ms fade, through `Event::Frame` (L9 paces it).
  - `drag.rs`: pin reorder (4 px lift, 110 %, 150 ms slides, Esc cancels) → `Session::move_pin`.
  - `texts.rs`: the per-open text raster cache (256 entries).
  - `Launcher::{open, toggle}(ctx, settings, at, seq)`: `at` is the monitor's rectangle (the cursor's when `None`), `seq`
    the open number of the keyboard hook (`None` for an open it did not make), `settings` gives the dock's pins and
    `motion.animations`. `open`: `sync_panel`, build the `Session` from the `Launcher`'s data (`start.rs`), `panel_opened`,
    `set_launcher_panel_open(true)`, `popup::open`; on an error the open is undone and the type-ahead of `seq` is
    flushed. `toggle` closes an open panel, else opens. `close` and `is_open` as named. `sync_panel` hands new catalog,
    files, recent, pins and facts to an open session (`apply_data`). A power refusal of `Scheduled` offers no row: it is
    only logged at the open (the session has no place for a notice).
- **Check:** pure tests of what the content decides: a pick closes with `gives_foreground`; the window rectangle of
  `plan` is the same for every query of one open; `set_glass_bounds` and `hold_scheme(true)` are called once per open
  (a fake `GlassWindow`-like recorder or a test seam in `paint`); the footer's Windows Start gives
  `AppRequest::WindowsStart` after the close; `announces_close()` and `refracts()` are `true`; motion ends with a last
  frame; drag cancel restores the order; the first paint of a recorder that ignores `bounds` until a glass was set still
  ends pinned; a paste arrives through `sync_panel` and is typed, one that arrives after the close is not typed at the
  next open; AltGr is not Ctrl; Shift+F10 reaches a text popup and no other popup changes. `cargo test -p dbb-shell
  launcher popup`, clippy (dead code allowed only for what L12 reaches: `Launcher::{open, toggle, close, sync_panel}`
  and what only they call).

#### L12 wiring, docs, credits (M, about 400 lines)

- **Owns:** `crates/dbb-shell/src/app/{mod.rs, proc.rs, boot.rs, run.rs, popovers.rs, look.rs, shell.rs, layout.rs}` (as
  needed; `layout.rs` for `crate::popup::set_fps_ratio(settings.motion.fps_ratio.clone())` next to the dock's
  `set_fps_ratio`, L9),
  `crates/dbb-shell/src/msgs.rs` (+ tests), `crates/dbb-shell/src/top_bar/bars/platform.rs`, `CREDITS.md`,
  `docs/shell-design.md` (§6.4 Windows glyph row: one sentence + link), `docs/visual-design.md` (§2 Windows glyph row),
  `docs/window-switching.md` (§3.3: the hook is shared, one paragraph).
- **Inputs:** everything above; the APIs of L10, L11, L15.
- **Work:** `TranslateMessage` scoped to `popup::wants_text` (§8.4); `popup::set_fps_ratio` on every settings apply;
  the popup input windows' `WM_FRAME = WM_APP + 0x50` (L9) noted in the `msgs` block comment; the L9 dead-code items
  (`IconKey::for_type`, `IconCache::get_type`, `popup::wants_text`, `popup::set_fps_ratio`) all reach a caller;
  `WM_APP_LAUNCHER` (ack, then `Launcher::toggle` on
  the cursor's monitor) and `WM_APP_LAUNCHER_DATA` (`on_data`) dispatch, both listed in `msgs::APP_MESSAGES`; settings
  apply → `Launcher::apply_settings` and `set_launcher_active`; foreground and fullscreen handlers and lock/unlock feed
  `active`; the `WM_SETTINGCHANGE` handler calls `SwitchState::refresh_sticky` for `SPI_SETSTICKYKEYS` (§2.4); resume → `Launcher::on_resume`; the app's deadline includes `Launcher::deadline`; start of the apps thread
  after `DBB_UI_READY`; `platform.rs`: today's body of `open_start` becomes `pub fn open_windows_start(monitor)`, and
  `open_start` opens the launcher when `launcher.enabled`, else calls `open_windows_start` (the dock's Start item follows
  through it); `AppRequest::WindowsStart` → `open_windows_start(monitor of the panel)`; trace lines: Win-up tick →
  foreground → first present; **open → liquid ms (cold or warm)** from the window's hand-over; keystroke → draw;
  enumeration and query ms; `reboot_required` ms; capture sessions started during a panel's life (expected 0 or 1, at
  open). `CREDITS.md` gets the §13 lines.
- **As built (`app/launch.rs`).** `top_bar::open_start` cannot reach the app (it runs inside an app handler), so it posts
  `WM_APP_LAUNCHER_START` (`msgs`, the clicked monitor's centre in `lParam`) while `launcher.enabled` (a flag the app sets
  with every settings apply, `top_bar::set_launcher_start`); the app toggles the panel on that monitor. `WM_APP_STICKY_KEYS`
  carries `SPI_SETSTICKYKEYS` out of the sent `WM_SETTINGCHANGE`. The launcher's one deadline is `TIMER_LAUNCHER` (a one-shot,
  re-armed after every call that may move it). `App::quit` and `shutdown` close the panel and call `SwitchState::stop` (the
  hook's flags go off at once) before the guard is told to restore the taskbar. `quit` also sets `App::quitting`: a launcher
  message still in the queue then opens nothing (`on_launcher` acks an `Open` and flushes its type-ahead, `on_launcher_start`
  and the launcher's requests return at once). Type-ahead keys held at quit are dropped, never stuck (§2.7). The decisions
  are pure (`plan_command`, `plan_click`, `plan_request`) and tested. After a settings apply or a resume an open panel is
  handed the new data (`sync_panel` and the requests, as for `WM_APP_LAUNCHER_DATA`); with the launcher turned off the panel
  closes before the hook's gate goes off, so the keys it held go back. A refused power action reopens the panel only while
  `launcher.enabled`. `WM_ENDSESSION` (logoff or shutdown) writes the pending history pick after the taskbar restore was
  requested (one atomic file write). The trace ends an open whose panel did not open, and counts capture sessions and the
  liquid hand-over only for the panel's window (named by its first paint). The loop's `TranslateMessage` is
  `run::translates` = `popup::wants_text`. **Trace lines** (all `DBB_TRACE`, `trace::launcher`, one atomic load without it):
  `launcher open +N ms (M ms after Win up): <the UI took the open | the popup was opened | foreground taken | first paint
  (option B glass) | capture session K started | liquid glass presented (window: S sessions made, R source reuses)>` (a
  capture session started before the liquid line means a cold open; none, a warm one), `launcher keystroke to draw N ms`,
  `launcher panel closed after N ms; capture sessions started in its life: K`, `launcher file query G answered N ms after it
  was asked`, `launcher reboot_required <answer> took N ms`, and `trace +N ms: launcher: <apps thread starts | apps listed |
  Control Panel thread starts | Control Panel items listed | Settings words read>`. The first paint is the call that queues the
  first frame; the present itself is the `refraction ...: live` log line and the liquid line.
- **Check:** `cargo test -p dbb-shell`, `cargo clippy -p dbb-shell` **with no `dead_code` warning left**, style check on
  the touched files; the coordinator then runs the milestone suite and hands over to the owner for §11.6. **Performance
  before/after** (one run each, same commands, in the report): dbb-shell idle CPU and context switches over 60 s with the
  launcher on vs off (Process Explorer; expected equal); private bytes after start, after the first open, after ten opens
  (`DBB_TRACE` memory report).

### 11.6 Owner desktop checks (after L12, once, owner present; agents never run them)

| # | Check |
|---|---|
| D1 | Win alone opens ours on the cursor's monitor; again closes it; Windows' Start never flashes |
| D2 | Win+E, R, X, D, L, V, Tab, Shift+S, arrows, 1..9, Win+., Copilot key: exactly Windows' behaviour, and our panel never opens after them. Run it again with the mask at the up (D2 was first run with the mask at the down); Win+L (lock) first, since a shortcut keeps its real up untouched there. Also Win then Shift / Ctrl / Alt, release: no Start (ours does not open, Windows' does not either). **Win+Space opens ours, with no layout switch and no Start** (no flyout, the input language does not change; held, it opens once and the repeats are not typed); Win+Ctrl+Space, Win+Shift+Space and Win+Alt+Space are Windows' (layout switch as before); Win+E then Space is Windows'; with the launcher off, Win+Space switches the layout as before |
| D3 | Win + click, Win + wheel, Win + drag: no panel; note what Windows itself does with the feature off |
| D4 | Ctrl+Esc opens and closes ours; Ctrl+Shift+Esc opens Task Manager |
| D5 | Type-ahead: Win then "notepad" + Enter at full speed, ten times: every letter lands in the field |
| D6 | IME: Japanese and Chinese (Microsoft IMEs): composition and candidate windows next to the caret; Win+. emoji lands in the field |
| D7 | Fullscreen game in front: Win (and Win+Space) opens ours over the game (log: launcher stays active over the fullscreen app), type-ahead lands in the panel, whatever `switcher.in_fullscreen` says; after the game, ours as before. Admin terminal in front: Windows' Start |
| D8 | Kill dbb-shell during a held Win: release opens Windows' Start; feature off in settings: next Win is Windows' |
| D9 | Power rows and menu: lock, sleep (and on a Modern Standby laptop if one is at hand), sign out with Notepad unsaved (Windows' blocker screen appears), restart cancel path |
| D10 | Search: apps (packaged and Win32), settings in the display language, files from the index, calculator, units; install and uninstall a Store app: the list follows within seconds |
| D11 | Timings from the trace: Win up → foreground ≤ 50 ms, → glass ≤ 100 ms; keystroke → draw ≤ 1 frame + 5 ms |
| D12 | A game with anti-cheat, windowed and full screen: note whether anything was flagged |
| D13 | `glass.mode = refraction`: a cold open (no popup for two minutes) and a warm open (within a minute): open → liquid ms from the trace; type 20 characters over a bright and a dark window: no scheme flip, no blur jump, no capture session started after the open (trace); dbb-shell 3D engine % while typing (`Get-Counter`, 30 s) against §8.2.3. With `glass.mode = dwm`: option B only, no source |
| D14 | Control Panel: "device manager", "mouse", "power options", "programs and features" in the display language; open each; a policy-hidden item (if the PC has one) does not show |
| D15 | Updates: when Windows' Start shows "Update and shut down", ours shows both update rows (and the dot); when it does not, ours shows none. Note the trace's `reboot_required` answers. The owner alone decides whether to run one |
| D16 | Auto-hiding dock on: open the launcher by Win, by the logo and by the dock's Start item: the dock is revealed while the panel is open on its monitor and follows its own rule after the close; the footer's "Windows Start" opens Windows' Start, and our panel does not reopen |
| D17 | Win taps with other software watching the keyboard: a windowed `mstsc` session with "Windows key combinations on the remote computer" set to "On the remote computer", a Hyper-V VMConnect window in front, and PowerToys (Keyboard Manager) running. Tap Win ten times in each, also Win+E and Ctrl+Win: no Win key stays stuck down (on the remote side, in the VM, or locally: press Esc and a letter and look for Start or odd shortcuts), and the log shows no failed mask |

---

## 12. Risks and decisions

### Risks

| Risk | Mitigation |
|---|---|
| The mask at Win down does not stop Start on some build [U] | D1; the mask is the switcher's proven key; fallback design (swallow the Win up of a clean tap and replace it with mask and up) is the mask at the up, guarded: the real up passes whenever `SendInput` took less than the whole batch (§2.1), D17 checks the races that remain |
| A Win shortcut breaks because a key now comes between Win and its letter [U] | D2 over the full list. The mask is sent before any letter, so the machine cannot skip it per shortcut; a broken shortcut would mean `launcher.win_key` off until a fix is designed |
| Hook removed silently by Windows | Re-install on Windows' Start appearing while active, on unlock, resume, display change (§2.6) |
| Type-ahead reorders or loses keys | Same thread for buffer and flush; drops only on Win/Alt/Ctrl within 600 ms, counted in the log |
| Refraction: the option B → liquid swap is visible on cold opens, and each cold open starts a capture session (0.56 MB of system memory leaked inside Windows per session [M]) | Warm opens reuse the pooled session; the swap is the existing hand-over (never a blank frame); L12 traces open → liquid and sessions; D13 measures. A longer keep for the panel's window is Q-new-1 |
| Refraction: the look changes while typing | §8.2.2: one region, blur pinned at the maximum, scheme held after the hand-over, height snaps; L4 and L15 tests pin the window size per open |
| `RebootRequired` disagrees with Windows' own "Update and…" rows [U] | D15 over one update cycle; v1 keeps the documented signal and never guesses from undocumented keys |
| The WUA call starts the update service or is slow [U] | At most once per 10 minutes and only at an open, on a worker; the L7c live test measures it and the service state; a late answer only updates the next open |
| Enumerating the Control Panel loads third-party `.cpl` modules into dbb-shell [U] | The L6b live test lists them. If any appear, the follow-up runs the enumeration in a short child process (`dbb-shell --list-control-panel`, JSON on stdout), so a faulty module cannot crash the shell. Reading the folder runs vendor code in the shell's process, and only a child process (`dbb-shell --list-control-panel`, a later package) isolates it; until then the worker logs a warning `control panel: a module outside Windows was loaded: <path>` for each new module outside `%WINDIR%`, so users' logs decide whether the child process is needed, and `drop` waits at most 2 s for a hung worker, then leaks it so exit and taskbar restore never stall |
| `ShellExecuteExW` refuses a Control Panel parsing name [U] | L6b keeps only items whose id `SHCreateItemFromParsingName` accepts; D14 opens five; the fallback is `SEE_MASK_INVOKEIDLIST` with that PIDL in `apps::launch` (a follow-up package) |
| Settings index format changes (undocumented) | Unknown shapes skipped; the fallback table is the v1 source of Settings rows anyway (§4.3), the XML only adds keywords |
| OLE DB code size and unsafe | Kept in `search_index` behind a 3-function API; the live test measures it once; failure hides the Files section |
| A slow shell call stalls icons | File icons by extension only; apps and Control Panel icons as the dock's (shared worker) |
| Open latency above 100 ms | Option B is always first, so refraction cannot delay it; measure in L12; if above, a follow-up keeps one hidden panel window parked for a minute after close |
| No UI Automation | Screen readers do not see the panel; Windows' Start is one click away (footer) and the feature can be off; UIA comes with the shell's UIA work |
| `TranslateMessage` scoped wrongly | Scoped by window handle to the one text popup; other windows unchanged (L12 test of the predicate) |

### Decisions (owner, 2026-12-08)

| # | Decision | Where it lands |
|---|---|---|
| 1 | The launcher and its Win key are **on by default for new installs**; existing settings files keep Windows' Start | §9 (release defaults true, code defaults false), L8 |
| 2 | The launcher's pins are **copied once from the dock's pins**; after that the two lists are separate | §6, L11 `pins.rs` |
| 3 | Over admin windows **Windows' Start opens**; the admin helper hosts no keyboard hook | §2.5 |
| 4 | Win + click and Win + wheel count as a shortcut: no launcher | §2.2, §2.3, L1 |
| 5 | The open panel holds its monitor's auto-hiding dock revealed (was: stays hidden; changed 2026-12-10) | §8.7, D16 |
| 6 | The panel's glass **follows `glass.mode`** (refraction when the bar and dock use it, plain glass otherwise), stable while typing | §8.2, L13, L15, D13 |
| 7 | **Control Panel items** and **"Update and shut down" / "Update and restart"** are in v1 | §4.5, §7, §7.1, L6b, L7c, L2, L14, D14, D15 |
| 8 | The footer's **"Windows Start"** button is the only deliberate way to Windows' Start while the launcher is on | §2.10, §8.1, L15, L12, D16 |

### New open question

| # | Question | Recommendation |
|---|---|---|
| Q-new-1 | In refraction, should the launcher's panel window stay parked longer than the popup pool's one minute (for example ten minutes after each close), so most opens are warm (no option B → liquid swap, no new capture session, no 0.56 MB per cold open) at the price of the capture device's driver thread waking about 72 times a second while it waits? | **Not in v1**: same pool rule as the menus. Decide after D13 with the trace's cold/warm share and sessions per day |

---

## 13. Sources and credits

**Microsoft Learn** (the [V] claims):
[LowLevelKeyboardProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc) (timeout, silent
removal on Windows 7+, at most 1000 ms since Windows 10 1709);
[LowLevelMouseProc](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelmouseproc);
[KBDLLHOOKSTRUCT](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-kbdllhookstruct) (`LLKHF_INJECTED`,
`dwExtraInfo`); [SetWindowsHookExW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexw);
[SendInput](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput) (UIPI: injection only into
equal or lower integrity, failure not reported as such);
[Virtual-Key codes](https://learn.microsoft.com/en-us/windows/win32/inputdev/virtual-key-codes) (`0xE8` unassigned);
[Windows Integrity Mechanism Design](https://learn.microsoft.com/en-us/previous-versions/dotnet/articles/bb625963(v=msdn.10));
[Keyboard shortcuts in Windows](https://support.microsoft.com/en-us/windows/keyboard-shortcuts-in-windows-dcc61a57-8ff0-cffe-9796-cb9706c75eec) (Ctrl+Esc opens Start);
[KNOWNFOLDERID](https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid) (`FOLDERID_AppsFolder`,
`FOLDERID_ControlPanelFolder`, `Programs`, `CommonPrograms`, `Recent`);
[FindFirstChangeNotificationW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-findfirstchangenotificationw);
[PackageCatalog](https://learn.microsoft.com/en-us/uwp/api/windows.applicationmodel.packagecatalog);
[Executing Control Panel Items](https://learn.microsoft.com/en-us/windows/win32/shell/executing-control-panel-items),
[Canonical Names of Control Panel Items](https://learn.microsoft.com/en-us/windows/win32/shell/controlpanel-canonical-names),
[Registering Control Panel Items](https://learn.microsoft.com/en-us/windows/win32/shell/registering-control-panel-items);
[RegNotifyChangeKeyValue](https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regnotifychangekeyvalue);
[SHCreateItemFromParsingName](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-shcreateitemfromparsingname);
[Querying the Index Programmatically](https://learn.microsoft.com/en-us/windows/win32/search/-search-3x-wds-qryidx-overview),
[Windows Search SQL Syntax](https://learn.microsoft.com/en-us/windows/win32/search/-search-sql-windowssearch-entry),
[CONTAINS predicate](https://learn.microsoft.com/en-us/windows/win32/search/-search-sql-contains),
[ISearchQueryHelper](https://learn.microsoft.com/en-us/windows/win32/api/searchapi/nn-searchapi-isearchqueryhelper);
[Launch the Windows Settings app](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-settings-app) (`ms-settings:` URIs);
[SHLoadIndirectString](https://learn.microsoft.com/en-us/windows/win32/api/shlwapi/nf-shlwapi-shloadindirectstring);
[SHGetFileInfoW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shgetfileinfow);
[LockWorkStation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-lockworkstation),
[ExitWindowsEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-exitwindowsex),
[InitiateShutdownW](https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-initiateshutdownw)
(`SHUTDOWN_INSTALL_UPDATES`, `SHUTDOWN_HYBRID`, `SE_SHUTDOWN_NAME` for ordinary users, asynchronous result),
[System shutdown reason codes](https://learn.microsoft.com/en-us/windows/win32/shutdown/system-shutdown-reason-codes),
[ISystemInformation::get_RebootRequired](https://learn.microsoft.com/en-us/windows/win32/api/wuapi/nf-wuapi-isysteminformation-get_rebootrequired),
[SetSuspendState](https://learn.microsoft.com/en-us/windows/win32/api/powrprof/nf-powrprof-setsuspendstate),
[GetPwrCapabilities](https://learn.microsoft.com/en-us/windows/win32/api/powerbase/nf-powerbase-getpwrcapabilities),
[Changing Privileges in a Token](https://learn.microsoft.com/en-us/windows/win32/secbp/changing-privileges-in-a-token);
[ImmSetCompositionWindow](https://learn.microsoft.com/en-us/windows/win32/api/imm/nf-imm-immsetcompositionwindow),
[ImmSetCandidateWindow](https://learn.microsoft.com/en-us/windows/win32/api/imm/nf-imm-immsetcandidatewindow),
[CreateCaret](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-createcaret);
[GetUserNameExW](https://learn.microsoft.com/en-us/windows/win32/api/secext/nf-secext-getusernameexw).

**Seelen UI** (AGPL-3.0; studied by the design agent on GitHub, behaviour only, no code copied). Lines for `CREDITS.md`
(L12 adds them under "Seelen UI"):

- Keep the list of apps current without polling: watch the user's and the common Start Menu program folders for file
  changes, and listen to the package catalog's install, update and uninstall events.
  [`src/background/system_modules/start/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/background/system_modules/start/application/windows.rs)
- List the Windows Settings pages from Windows' own localized search index
  (`%WINDIR%\ImmersiveControlPanel\Settings\AllSystemSettings_*.xml`), resolving its indirect strings, with the Settings
  app's resource file as the fallback.
  [`src/background/system_modules/system_settings/application/windows/index.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/background/system_modules/system_settings/application/windows/index.rs)
- A shortcut made of one key (Win alone) fires on that key's release, and only when no other key came between its press
  and its release. [`src/service/modules/hotkeys/application/windows.rs`](https://github.com/eythaann/Seelen-UI/blob/master/src/service/modules/hotkeys/application/windows.rs)

The Control Panel source, the pending-update signal and the panel's refraction rules come from Microsoft's
documentation and this repo's own popup refraction; nothing new was taken from Seelen UI for them.

**AutoHotkey** (GPL-2.0, documentation only): the existing "menu mask key" entry gets one sentence: "The Start launcher
(`dbb-shell` `switcher::hook`, `dbb_launcher::winkey`) sends the same key right after a Windows key goes down, so the
key's release opens no Windows Start menu."
