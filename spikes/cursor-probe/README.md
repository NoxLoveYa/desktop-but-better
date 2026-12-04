# cursor-probe (spike S1c)

Question (`docs/shell-design.md` 4.3, 9): does an out-of-context WinEvent hook on `EVENT_OBJECT_LOCATIONCHANGE`, filtered
to `OBJID_CURSOR`, tell us cheaply and quickly which monitor the cursor is on? Else raw input with `RIDEV_INPUTSINK`.

Both sources run side by side, each on its own message-loop thread (`hook`, `raw`). A callback counts, buckets the interval
to the previous event, and runs the work the dock-follow callback would run (`GetCursorPos` + `MonitorFromPoint`, note a
monitor change). Cost = `QueryThreadCycleTime` of the source thread (cycles; converted to % of one core with a 100 ms
calibration spin). Debug build; the cost is mostly the wake-up and `user32`, not our code.

```
cargo build -p cursor-probe
.\target\debug\cursor-probe.exe --watch N [--source hook|raw|both] [--quiet]   # owner run, summary after N s
.\target\debug\cursor-probe.exe --scripted                                      # announced, about 2 s of pointer moves
```

`--scripted` needs two monitors sharing a vertical edge. It waits 2 s after the announcement, moves the pointer by
`SendInput` (4 px absolute steps, 8 ms apart, 4 passes) and `SetCursorPos` (4 jumps over the edge, 3 inside one monitor),
then restores the cursor. Idle cost: `--watch 10 --quiet`, hands off the mouse.

## Results (2026-12-04, this PC: DISPLAY2 x -2560..0, primary 0..2560, 2560x1440 each)

### Idle, mouse still, 10 s (`--watch 10 --quiet`)

| run | hook cursor events | raw events | hook other location changes | hook thread CPU | raw thread CPU |
|---|---|---|---|---|---|
| 1 | 0 | 0 | 1235 (123/s), all `window` | 0.27 % of a core | 0.0001 % |
| 2 | 0 | 0 | 3899 (390/s): 1477 from one unnamed window, 185 `InputNonClientPointerSource`, Chrome/console windows | 0.62 % | 0.0001 % |

(A first run where the owner nudged the mouse: 21 cursor events, 6 raw events.)

**The hook is not idle.** `SetWinEventHook` can filter by event range, process and thread, not by `idObject`, so the
system delivers every window move or resize of every process to our thread, and the callback drops all but
`OBJID_CURSOR` (about 98 to 100 % of the events here are `window`). 100 to 400 wake-ups/s with the mouse still, 70 to
100 k cycles each. Raw input: 0 wake-ups, ~0 CPU.

### Scripted (`--scripted`, 1.9 s of pointer movement, cursor restored to its start position)

| | hook | raw |
|---|---|---|
| events for 36 `SendInput` moves | 36 (1 per move) | 36 |
| events for 4 + 3 `SetCursorPos` moves | 6 for the 4 crossing calls, 2 for the 3 calls inside one monitor (not 1:1; every crossing was seen) | **0** |
| crossing delay, `SendInput`, send to the first event whose callback sees the new monitor | p50 0.55 ms, max 0.56 ms (4 crossings) | p50 8.7 ms, i.e. **one event later** (the next 8 ms step) |
| crossing delay, `SetCursorPos` | 3.2 to 4.0 ms (4 of 4 seen) | never |
| `GetCursorPos` right after `SetCursorPos` | equals the request (4 of 4) | |

- Raw input: `WM_INPUT` arrives before the cursor position is updated, so `GetCursorPos` in the handler is one report
  stale. At 1000 Hz that is ~1 ms; it also means the monitor read in the handler is the previous one. It does not see
  `SetCursorPos` at all (the cursor moves, no device moved).
- A first scripted run with `SetCursorPos` jumps 70 ms apart, during a noisy period (243 other location changes in the
  0.7 s phase): the first hook event after a `SetCursorPos` came 0.8 to 323 ms late (p50 142 ms), and 2 of 10 crossings
  were never seen as a change because the next jump had already moved the cursor. Quiet system, jumps 300 ms apart: 3 to 4 ms.
  The callback reads the cursor when it runs, not where it was at the event: a backlog of window events delays the monitor
  decision. Not reproduced under control; treat as a risk, and the owner run below shows the real rate under load.
- Cost while moving (scripted run, 1.9 s): hook 0.07 %, raw 0.06 % of a core; 145 to 160 k cycles per wake-up in this
  short, startup-heavy sample, which is not a 1000 Hz figure. See the owner run.

### Not measured here

| item | status |
|---|---|
| 1000 Hz real mouse: events/s, jitter, CPU per 10 s | **owner run** (command below) |
| crossing delay with a real mouse (hook minus raw per crossing) | **owner run** (summary line `monitor changes`) |
| game with a captured mouse (raw mouse input, cursor hidden or clipped) | **owner run**: start the game, `--watch 30 --quiet`, play. Expect: raw counts device motion although the cursor does not move; hook counts cursor events only |
| lock screen, UAC secure desktop | **owner run**: `--watch 40`, lock with Win+L, unlock; open a UAC prompt. Expect no events from either source while the secure desktop is up; the summary shows the gap per second |
| pen / touch | **owner run** if a device exists (not tested: none attached to the agent's session) |
| remote desktop, cursor hidden by an app | not available |

## Owner run (about 1 minute of use, nothing else needed)

```
cd E:\project\desktop-but-better
cargo build -p cursor-probe
.\target\debug\cursor-probe.exe --watch 30
```

During the 30 s: move the mouse around **continuously** (big circles, fast flicks), and cross between both monitors
about 20 times, slowly and fast, with some pauses of 2 s with the mouse still. One line per second is printed; paste the
summary. Then, for the per-source cost on its own (hands on the mouse the same way): `--watch 30 --quiet --source hook`
and `--watch 30 --quiet --source raw`.

How to read the summary: `counting events` and `/s max` (should be about the mouse report rate while moving), `intervals`
(buckets in ms), `other location changes` (hook noise), `cycles ... % of one core` (target: under 1 % while moving, see
`docs/shell-design.md` 10), `monitor changes` and `hook minus raw` (ms; a positive number means the hook is later).

## Verdict so far

- Hook: right answer and fast for `SendInput` (0.35 to 0.56 ms) and `SetCursorPos` (3 to 4 ms on a quiet system); one
  event per move; 0 cursor events when the mouse is still. But it cannot be filtered at the source: 100 to 400
  wake-ups/s from other windows while idle on this PC, 0.27 to 0.62 % of a core, which breaks the "0 wake-ups while the
  mouse is still" budget of `docs/shell-design.md` 10 (that row says wake-ups; the CPU row says under 1 % while moving).
- Raw input: 0 wake-ups idle, but blind to `SetCursorPos`, pen and touch, one report stale, and (design doc) wakes up
  while a game captures the mouse.
- Neither is clean. Pending the owner run (does the hook stay under 1 % while moving, with the window noise on top?):
  keep the hook for W13 only while `follow` is on with 2+ monitors (as designed), and decide between accepting the idle
  noise (about 0.3 to 0.6 % of a core here) and raw input after the numbers.
