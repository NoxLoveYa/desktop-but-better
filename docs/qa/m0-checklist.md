# M0 owner checklist (phase 1: hide and restore the taskbar)

Status 2026-12-04: steps 1 to 7 are built (commits 697635a to 5190683) and unit-tested. Nothing has run on the desktop
yet. This list is the first real run. Spec: `taskbar-hide-restore.md` section 12. Record results in
`docs/qa/phase1-results.md` (or just send them to the coordinator).

## Setup

```powershell
cd E:\project\desktop-but-better
cargo build -p dbb                 # debug: target\debug\dbb.exe (needed for Q19-Q21, Q30)
cargo build -p dbb --release       # release: target\release\dbb.exe
```

- Use two consoles: **A** runs `dbb`, **B** runs `dbb --diag`, `dbb --quit` and `taskkill`.
- Never stop `dbb` with Ctrl+C or by closing console A, except in Q19.
- Log: `%LOCALAPPDATA%\desktop-but-better\logs\dbb.log`. State file: `...\taskbar-state.txt`.
- Pids: `Get-CimInstance Win32_Process -Filter "Name='dbb.exe'" | select ProcessId,CommandLine` (the watchdog has
  `--watchdog` in its command line).
- Between cases: `dbb --diag` should show `instance running: no` and `state file: absent`.

**Recovery at any time:** `dbb --restore` (safe to repeat). If that fails: Task Manager > restart `explorer.exe`, then
`dbb --restore` again. Last resort: Settings > Personalization > Taskbar > Taskbar behaviors > "Automatically hide the
taskbar" back to your value.

## 0. Smoke test (2 min, do this first)

| # | Do | Expect |
|---|---|---|
| S1 | B: `target\release\dbb.exe --diag` | auto-hide off, both taskbars `visible true`, work area 1392 tall, `state file: absent` |
| S2 | A: `target\release\dbb.exe` | both taskbars vanish within a frame or two, no flicker loop |
| S3 | B: `dbb --diag` | `ABM_GETSTATE: 0x1`, both `visible false`, `rcWork == rcMonitor` (1440 tall) on both monitors, `instance running: yes` |
| S4 | B: `dbb --quit` | taskbars back within about 1 s; `--diag` matches S1; no `dbb.exe` left after a moment |

Stop here and report if S2 to S4 differ.

## 1. Keeping it hidden (step 6, about 15 min, release build, one `dbb` run)

| # | Do | Expect |
|---|---|---|
| Q1, Q3 | Start `dbb` in A; `dbb --diag` in B | as S2 and S3 |
| Q2 | Maximize a window on each monitor | covers the whole monitor |
| Q4 | Win then Esc, 20 times quickly | Start works; taskbar never stays; no "back-off" in the log |
| Q5 | Win+T, Win+B | stays hidden; focus ends elsewhere |
| Q6, Q7 | Make a background app flash its button; trigger a toast | stays hidden (or flashes once) |
| Q14 | Hold the cursor on the bottom edge of each monitor 5 s | no flicker, no back-off; note any "re-show without event" lines |
| Q10, Q11 | Change DPI scale and back; resolution and back | stays hidden, work area full |
| Q9 | Unplug and replug the second monitor | new taskbar hidden at once, no error |
| Q13 | Sleep and wake; lock and unlock | stays hidden |
| Q8 | `taskkill /f /im explorer.exe`, then `explorer.exe` | log: ShellAbsent then ShellPresent; new taskbars hidden within about 1 s |
| Q15 | Suspend `explorer.exe` 10 s (Process Explorer), press Win, resume | `dbb --diag` in B still answers; hidden after resume |
| Q12 | (optional, last) Enter and leave a fullscreen game or video | hidden afterwards |
| end | `dbb --quit` | restored within about 1 s, original auto-hide, state file gone |

Settings adoption (separate runs):

| # | Do | Expect |
|---|---|---|
| Q27 | Auto-hide ON in Settings, run `dbb`, then turn it OFF in Settings | log "adopted auto-hide change: off"; state file `restore_autohide=0` within 1 s; about 3 s later hidden again; after `--quit`: auto-hide off, taskbar visible. Note whether the Settings switch flips back by itself |
| Q29 | Auto-hide OFF, run `dbb`; in Settings turn it off then on within 3 s | two adoptions (off, on); state file `restore_autohide=1`; after quit auto-hide on |
| Q30 | Debug build, `$env:DBB_LOG="debug"`; toggle auto-hide 5 times; then 10 min of normal use | each toggle logs a `WM_SETTINGCHANGE` line and one auto-hide check; a handful of checks in 10 min |

Idle CPU (8.1): Process Explorer on `dbb.exe` for 10 min without input: no periodic wake-ups.

## 2. Restore guarantees (step 7, about 15 min)

| # | Do | Expect |
|---|---|---|
| Q32 | `dbb --diag` vs `winver` | build matches, "meets the floor" |
| Q26 | `dbb` running; run `dbb` again in B | "dbb is already running", exit 1; first instance unaffected |
| Q16 | Auto-hide ON, `dbb`, `dbb --quit` | auto-hide still on afterwards |
| Q17, Q18 | Auto-hide OFF, `dbb`, `dbb --quit` | visible within 1 s; state file gone; no `dbb` process left; `reg query HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce` has no dbb value |
| Q23 | `dbb`; `taskkill /F /PID <watchdog pid>` | log "respawning (1 of 3)"; new watchdog; still hidden. Continue with Q22 on the same run |
| Q22 | `taskkill /F /PID <main pid>` | taskbar back within 1 s, original auto-hide, state file gone |
| Q31 | Auto-hide ON, `dbb`, turn it OFF in Settings, wait 5 s, kill main | auto-hide off after the watchdog restores. Repeat with `taskkill /F /T` (both) then `dbb --restore`: off again |
| Q19 | Debug `dbb` in a console: Ctrl+C. Again: close the console window | restored both times |
| Q20 | `target\debug\dbb.exe --debug-panic` | panics after about 5 s; "panic:" in the log; taskbar back; state file gone |
| Q21 | `target\debug\dbb.exe --debug-crash` | taskbar back within 1 s; note if a "stopped working" dialog delays it |
| Q24 | Auto-hide OFF; `taskkill /F /T /PID <main pid>`; wait 1 min, press Win | state file still present. Then separately: (a) `dbb --restore`: off, visible; (b) `dbb` then `--quit`: log "recovered from unclean exit", off at the end; (c) log off and on without `dbb`: note what you see, then (a) |
| Q25 | (last: logs you off) Log off while `dbb` runs; repeat with a restart, and once with auto-hide ON first | taskbar visible at logon with your original setting; log "end session: restored"; state file gone; no "app is preventing shutdown" screen. If the log says "state file kept", run `dbb --restore` |

## Report

Per row: pass, or what you saw. Paste the matching log lines for any failure.
