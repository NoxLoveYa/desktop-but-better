# tray-host (spike S3, `docs/shell-design.md` 6.5 option T1)

Question: can dbb own the notification area? An app calling `Shell_NotifyIcon` finds the top-level window of class
`Shell_TrayWnd` and sends it a `WM_COPYDATA`. If our window answers first, we see every icon (image, tooltip, callback
message) and still hand the call on to explorer, so explorer's own tray stays consistent. "Ship only if it passes":
the criteria are below. Written from Microsoft's documentation and our own reasoning; no other shell's source was read
(`AGENTS.md`, clean room).

**Do not run `--host` while the owner plays a game.** A window of class `Shell_TrayWnd` can make icons vanish from
explorer's tray while it runs (recovery below). Only `--dry`, `--selftest`, `--decode` and the unit tests are safe anytime.

## Commands

```
cargo run -p tray-host -- --dry                 # parser, mutation fuzz, model; reads (FindWindow only) where explorer's tray is
cargo run -p tray-host -- --selftest            # the window code on a private class + sender thread; no explorer, no broadcast
cargo run -p tray-host -- --decode FILE.bin     # parse a payload that --host saved
cargo run -p tray-host -- --host [--seconds N] [--out DIR] [--show] [--no-initial-broadcast] [--poke EXE]
cargo run -p tray-host -- --rebroadcast         # recovery: post TaskbarCreated once, no window
cargo test  -p tray-host
```

`--host`: `--seconds N` closes the window after N seconds (default **30**, `0` = until Ctrl+C; Ctrl+C and closing the console
also close it cleanly). `--out DIR` (default `%TEMP%\dbb-tray-host\<unix seconds>`) gets `log.txt`, `icon-*.png`,
`payload-dw<dwData>-len<n>.bin`. `--show` shows the (1x1, at 0,0, no activation) window. `--no-initial-broadcast`
skips the `TaskbarCreated` broadcast at start. `--poke EXE` (substring of an exe name) posts one `WM_MOUSEMOVE` to each icon
of that exe 3 s after start, using the documented callback encoding for the icon's version (tests our side of the callback).

## Design

| File | What |
|---|---|
| (moved) | **The three pure files below moved to `crates/dbb-win/src/tray/` (2026-12-05) when the product's tray host was built (`docs/shell-design.md` 6.5 "As built"); the spike uses them through `dbb_win::tray`, and their tests run with `cargo test -p dbb-win`. The window code stays here.** |
| `payload.rs` | Pure parser `parse(&[u8]) -> Result<Packet, ParseError>`; layouts and sizes; `synth` builders and a mutator for the tests and `--dry`. |
| `table.rs` | Pure icon table (what ADD/MODIFY/DELETE/SETFOCUS/SETVERSION mean; key `(hWnd, uID)` or GUID) and `callback_params` (`uCallbackMessage` encoding, version 4 included). |
| `policy.rs` | Which messages are forwarded to explorer. |
| `src/host.rs` | Win32: the window, `WM_COPYDATA` copy-out, forwarding with `SendMessageTimeoutW`, log, HICON to PNG, `TaskbarCreated`, restore on every exit path (`Drop`). |

Flow of one `WM_COPYDATA`: copy `cbData` bytes out of the `COPYDATASTRUCT` (size capped at 64 KiB first), parse, update the
table, extract the icon, **forward the original message to explorer's `Shell_TrayWnd` (found by the pid of
`GetShellWindow`, never ours) and return explorer's result to the sender**, then write one log line with the parse, the table
outcome, explorer's reply, the time it took, and whether `FindWindow("Shell_TrayWnd")` still returns us. A parse failure
never stops the forwarding, so an unknown layout cannot break an app's icon.

Forwarded: `WM_COPYDATA`, `WM_COMMAND`, `WM_SYSCOMMAND`, `WM_USER`..`WM_APP+` (`policy.rs`). Not forwarded (deviation from "every message", on purpose):
broadcast system messages (explorer already gets them as a top-level window, it would get each twice), our own window housekeeping
and registered string messages (often broadcast; `TaskbarCreated` must never loop). Every message code seen is counted and
named in the final summary; if one shows up that is addressed only to the taskbar, add it to `policy.rs`.

Window: `WS_POPUP`, `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`, 1x1 at 0,0, **hidden** (unless `--show`), empty title, placed
topmost so it is above explorer's topmost taskbar in z-order (what `FindWindow` walks).

## The payload layout we assume, and how to confirm it live

Nothing here is documented; the parser is written so a wrong guess shows up as a *log line*, not a malfunction.

| # | Assumption | Live check |
|---|---|---|
| A1 | `COPYDATASTRUCT.dwData == 1` is a tray message. Other values (app bars use another) are logged (`dwData=N len=...`), forwarded, and the first of each length is saved. | First `NIM_ADD` line appears with `TRAY` handled; `dwData=` lines for everything else. |
| A2 | Payload = `{ u32 magic 0x34753423, u32 message }` + nid; `message` 0..4 = `NIM_ADD/MODIFY/DELETE/SETFOCUS/SETVERSION`. | `TRAY payload not understood: bad magic ...` or `unknown message code ...`, with the first 48 bytes in hex. |
| A3 | The `NOTIFYICONDATAW` follows in the **sender's own layout**: x86 sender = 4-byte handles (cbSize 152/936/952/956 for V1..V4), x64 sender = 8-byte handles, 8-byte aligned (168/952/968/976). `cbSize` picks layout and tier. **952 is both x86 V3 and x64 V2** (found by the unit test); then the content decides (`pick`) and the log says `layout guessed`. The nid is searched at offsets 8, 12, 16, 24; the offset used is logged (`off=`). | `off=8` and `x64V4(976)` / `x86V4(956)` on the log lines. `off=` other than 8, or `unknown cbSize` lines, mean A2/A3 are wrong: the saved `payload-dw1-len*.bin` and `--decode` show what to fix. |
| A4 | Bytes after the nid are ignored (`tail=`). Icon bitmaps are not in the payload: `hIcon` is a 32-bit user handle valid in any process of the session (`GetIconInfo` reads it). | `tail=` values; `icon WxH -> file.png` or `icon 0x... unreadable (...)`. |

Also unknown and logged: the `wParam` of the `WM_COPYDATA` (`sender 0x...`) against the nid's `hWnd` (`hwnd=`), because the nid's
`hWnd` is untrusted (any process may claim any window): the log shows the pid of the window named in the nid, which is not proof of the sender.

## Run steps for the owner session (with us at the PC, no game running)

Pre-flight (agent shell, nothing started yet):

1. `cargo build -p tray-host`; `cargo run -p tray-host -- --dry` and `--selftest` pass.
2. Note the tray icons that are there now (screenshot of the tray and the overflow flyout; Win+B or the `^` button) and which apps own them.
3. Be ready: `tray-host.exe --rebroadcast` is the recovery command; keep a console on it.

Run 1: interposition only (dbb shell NOT running, so the phase 1 guard is not involved):

4. `target\debug\tray-host.exe --host --seconds 60`.
5. During the minute: start a few tray apps that were not running (for example an app that adds an icon on start, Task Manager's
   tray icon, a chat client), quit one of them (`NIM_DELETE`), hover/click a few existing icons in explorer's tray, change the
   volume (system icons are not `Shell_NotifyIcon`: they should NOT show up), sleep nothing, sign out nothing.
6. When it exits: the console prints the summary and `restore: window destroyed, TaskbarCreated broadcast posted`.
   Check explorer's tray again against step 2: every icon still there, hover tooltips work, clicks work.

Run 2: same with `--poke <exe>` for an app whose icon is in the table (callback delivery; the app should react like to a mouse-over, or at least
`posted` in the log and no complaint). Also with `--no-initial-broadcast` once, to compare "icons only seen when apps talk" with
"apps re-add everything after `TaskbarCreated`".

Run 3: with the dbb shell running (`dbb` UI, the guard hiding explorer's taskbar). `dbb-shell` (`top_bar/system.rs`, `appbar.rs`) and
`SHAppBarMessage` itself look up `Shell_TrayWnd` with `FindWindow`, so while we host they reach **us**: the Start click, the app bar
registration (`dwData` other than 1) and the guard's `ABM_SETSTATE` go through our forwarding. Watch for: Start still opens, the bars still
reserve space, the taskbar stays hidden, `dbb --diag` lists our window as `REJECTED: not owned by the shell process`.

## What to watch, and pass/fail ("ship only if it passes", `shell-design.md` 6.5)

| Question | Where | Pass |
|---|---|---|
| Do apps reach us first? | log `FindWindow first: ours` on each call; summary `calls where FindWindow did not return us first` | 0 such calls over the whole run. If explorer re-asserts topmost and wins, try `--show`; if still no, T1 as designed fails. |
| Is explorer still consistent? | explorer's tray after the run vs the step 2 list; summary `explorer TRUE/FALSE` | Every icon present and working; `NIM_ADD` of a new icon answered `TRUE`. `FALSE` on a re-added icon after the `TaskbarCreated` broadcast is expected (explorer already has it): note whether any app misbehaves on that failure (retry loop, error dialog). |
| Is the parse right? | `parse errors` in the summary, no `not understood` lines | 0 for every `dwData=1` call; layouts seen (`x64V4`, `x86V4`, others) listed in the report. |
| Are icons usable? | `icon-*.png` | Every `NIM_ADD`/`MODIFY` with an icon gives a readable, correct picture (alpha ok); list any `unreadable`. |
| Callbacks | `--poke` | Posted to each target; elevated apps may refuse (UIPI): list them. Version 4 icons: `wParam`/`lParam` logged. |
| Forwarding cost, hangs | `slower than 100 ms`, `timeouts` | 0 timeouts; no app hangs while we run. |
| Apps that cache the tray `hWnd` | icons of apps that appear in explorer's tray but never in our log | List them. Many, or a popular one, is a fail (they never reach us, so our tray would miss them). |
| Apps that read tray children | `FindWindowEx(Shell_TrayWnd, "TrayNotifyWnd")` and tray-rect callers (`Shell_NotifyIconGetRect`) | They get nothing from our window; note which app notices. |
| Clean restore | after exit: re-add and remove an icon, start an app | Icons are back in explorer's tray without a sign-out. |
| Guard | `dbb --diag` during Run 3 | Our window is `REJECTED`; the guard does not hide, re-show or loop on it. |

Any of: an icon lost until sign-out, an app hang, an unknown layout that appears for a real app, or popular apps never reaching us = fail
(fall back to T4 "Show the Windows taskbar" button; `shell-design.md` 6.5).

## If icons vanish from explorer's tray (recovery)

1. End the spike (the console prints `restore: ... TaskbarCreated broadcast posted`; Ctrl+C is clean; if it hangs, end `tray-host.exe` in Task Manager).
2. `target\debug\tray-host.exe --rebroadcast` (only posts `TaskbarCreated`; apps add their icons again to explorer). Wait a few seconds.
3. Still missing: sign out and in. **Never kill or restart `explorer.exe` from an agent shell** (`AGENTS.md`, Safety).

A debug build restores on a panic (`Drop` runs while unwinding); a release build aborts on panic (profile), so use `--rebroadcast`.

## What was verified without the desktop (2026-12-05)

`cargo test -p tray-host` (28 tests: every layout x tier round trip, every prefix of a valid payload rejected, wrong `cbSize`, oversized, bad magic,
sign extension, the 952 collision, a 40k-round mutation fuzz and 20k random buffers, table semantics, callback encoding v0-3/v4 with negative anchors, forward policy),
`--dry` (200k fuzz rounds), `--selftest` (hidden window of a private class, cross-thread `WM_COPYDATA` of 9 messages, a real `HICON` to PNG, poke; explorer and
other apps never contacted). The live behaviour of explorer and of real apps is exactly what the owner session answers.

## Guard check (`crates/dbb-taskbar/src/os/windows/wnd.rs`; both gaps below were fixed on 2026-12-05)

`discover()` keeps a taskbar-class window only if its title is empty **and** its pid is the shell window's pid; ours is rejected
("not owned by the shell process"). `surface()` requires the root owner of a taskbar-class owner to be in the shell process. One gap for T1:
when `GetShellWindow()` is 0 (explorer starting), `discover()` takes the **first** primary-class window in z-order and checks that its image is
`explorer.exe`; if ours is first it finds none instead of looking at the next. Fix before shipping T1 (iterate until an `explorer.exe` one).
`dbb-shell` (`top_bar/system.rs:76`, `appbar.rs:94`) uses plain `FindWindowW("Shell_TrayWnd")`: it must use the explorer-owned window once we host.

Fixed: `discover()` now takes the first primary-class window whose image is `explorer.exe` (`pick_explorer_pid`), and `dbb-shell` asks
`dbb_taskbar::os::windows::explorer_primary_taskbar()` (the empty-title `Shell_TrayWnd` owned by the shell window's process, `pick_owned`) in
`top_bar/system.rs` (`tray_for`, the Start post) and `appbar.rs` (`explorer_hung`). Tests: the two pure selection functions in `wnd.rs`.
`SHAppBarMessage` itself still finds the window with `FindWindow`, so while we host it reaches our forwarding (run 3: it worked).

## Results (2026-12-05)

Owner session with the owner at the PC, no game. Logs: `%TEMP%\dbb-tray-host\<unix>\log.txt` (runs 1 to 3: `1796506598`, `1796506706`,
`1796506768`) and `%TEMP%\tray-run3.txt` (run 3's console copy).

| Run | Setup | Calls | Result |
|---|---|---|---|
| 1 | dbb off, `--host --seconds 60` | 248 forwarded (explorer TRUE 190, FALSE 58) | **248 of 248 reached our window first**; 0 parse errors; 0 timeouts; 8 forwards slower than 100 ms; `NIM_ADD` 25, `NIM_MODIFY` 163, `NIM_DELETE` 12, `NIM_SETVERSION` 4; 14 icons in the table |
| 2 | dbb off, `--poke Discord`, 20 s | 77 forwarded (TRUE 31, FALSE 46) | poke posted (`WM_MOUSEMOVE` to Discord's icon, version 0, `cb_msg 0x8001`); 0 errors, 0 timeouts; 0 calls where we were not first |
| 3 | dbb running, 60 s | 123 forwarded (TRUE 110, FALSE 13) | **117 of 123 reached us first**; the other 6 fell in the first 0.14 s and went to explorer first; 0 parse errors; 0 timeouts; 0 slower than 100 ms |

- **Layouts.** Every `dwData=1` call parsed: all `x86V4(956)` at `off=8` (A2, A3 as assumed; no x64 layout seen). No `unknown cbSize`, no
  `not understood`, no `layout guessed`. Icon pictures were written (17 files in run 1); no `unreadable` line in any run.
- **Icons seen (run 1, 14):** explorer's own (volume, microphone, Bluetooth, Safely Remove Hardware), Steam, Discord, 1Password, Wallpaper Engine
  (version 4), Logitech G HUB, Epic Games, Memory Reduct (version 4; it modifies its tooltip every second), Better Cam, Better Mic, OpenChamber.
- **Explorer stayed consistent.** After each run explorer's tray was intact (owner checked: every icon, tooltips, clicks). `FALSE` answers are the
  re-adds after the `TaskbarCreated` broadcast (explorer already had the icon); no app complained.
- **`dwData=0`** (app bar messages from `dbb-shell`, TabTip, OpenChamber) were forwarded and answered by explorer (`TRUE`, 0 ms).
- **Run 3 guard check.** `dbb --diag` showed our window as `REJECTED: not owned by the shell process`; explorer's taskbar stayed hidden; Start
  opened from the top bar; bars normal; icons intact (owner checked).
- **Messages other than `WM_COPYDATA`:** `0x4ef` (forwarded; 1797 in run 1), `0x1a`, `0x46`, `0x82`, `0x90`, `TaskbarCreated` (not forwarded).
- Not tested: elevated apps (UIPI), apps that read the tray's child windows or `Shell_NotifyIconGetRect`, sign-out and sleep.

**Verdict.** T1 passes the spike criteria (all apps reach us, 0 parse errors, 0 timeouts, explorer consistent, guard rejects our window). **One open
item: the z-order race at start.** In run 3, 6 calls in the first 0.14 s (all logged at 141 to 142 ms: five `dwData=0` app bar messages
and one `NIM_MODIFY` of Memory Reduct) went to explorer first: explorer's taskbar was briefly ahead of our window in z-order around the
`TaskbarCreated` re-adds, which is what `FindWindow` walks. Runs 1 and 2 had no such call. Proposal: re-assert our window's topmost position
(`SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE)`) after the initial `TaskbarCreated` broadcast and whenever explorer's
taskbar shows or is raised (the guard already watches those events). A tray call that went to explorer first is a missed icon update in our table
until the app's next call, so the build step must check it again with dbb running. The spike does not implement the proposal.
