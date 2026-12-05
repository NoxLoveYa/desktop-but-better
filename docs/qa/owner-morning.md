# For the owner: checks and answers (night of 2026-12-05)

Everything below is pushed to `origin/main` (last commit `4ab7306`). **Running now:** `target\dist\dbb-4ab7306\`
(started through Task Scheduler; Windows taskbar hidden, dbb bars up).

## Decisions to answer

1. **Laptop GPU choice.** The shell uses the high-performance GPU. On a laptop with two GPUs that keeps the fast one
   powered while dbb runs. Keep it, or use the power-saving GPU? (No effect on your desktop.)
2. **Settings shadow on virtual desktops.** Moving the settings window to another virtual desktop leaves its shadow
   behind. The obvious fix conflicts with hiding the shadow when maximised. Fix it anyway, or leave it?
3. **Window animations behind refraction glass are ~10 ms early on this PC** (`docs/live-backdrop.md`, "Anim gate
   failure at 280 Hz"). Not a code regression and not the refresh rate (the pre-lift spike fails the same; 240 Hz fails
   as badly; a lead of −1 frame passes at both, the code has +1.5). Options: (a) re-fit the constants to this PC after
   you judge by eye — may then be off under game load; (b) measure the latency while dbb runs (a design task);
   (c) re-run the sweep on the other monitor, with and without a game. Recommended: (c) then (b).
4. **Refraction latency bar (A3).** With your 60 fps cap, a continuous drag behind the glass lags 2.8–4.5 frames of your
   280 Hz screen (p95, ≤ ~17 ms); the gate's "p95 ≤ 2 frames" was written for uncapped glass. A single change shows in
   the next frame. Proposal: state the bar as "p95 ≤ 2 frames at 60 Hz" (≤ 33 ms). OK?
5. **Refraction look.** Compare `target\m2-milestone\shots\refraction-over-*-bottom.png` with the `dwm-over-*` ones,
   and turn it on yourself (empty-dock right-click → Refraction). Ship it as an option as is, or tune first?
6. **Refraction idle CPU with a busy app behind the dock** (`docs/qa/m2-results.md` finding 3). Floor with nothing
   changing: 1.4× the normal glass (the capture device's driver thread wakes 72×/s). With an app redrawing invisibly
   under the dock (caret, spinner, OpenChamber streaming): ~4× (each capture frame costs a GPU round trip in the pixel
   check, ~8/s, all dropped). **A** accept; **B** check at most once per N ms after an "unchanged" result (adds up to
   N ms to the first real change after a quiet spell); **C** a cheaper check (bigger change). Recommended: B, N ≈ 100 ms.
7. **Tray icons (M3, spike S3).** Hosting the tray means owning an undocumented `Shell_TrayWnd` window that apps send
   their icons to. It can make icons disappear from explorer's tray while the spike runs, so I did not start it
   unattended. Go for the spike with you at the PC, or keep "Show Windows taskbar" as the tray access?
8. **UPS as a battery?** A USB UPS shows up as a system battery, so on a desktop with a UPS the battery item would show
   "Fully charged · Plugged in" (Windows' tray does the same). Hide it when the only battery is a UPS, or keep it?
9. **Push and release.** Everything is pushed. Want a tagged release (zip of `dbb-4ab7306`) for GitHub?

## Checks only you can do (mouse, keyboard, hardware)

Each row in `docs/qa/m15-results.md` and `docs/qa/m2-results.md` says what to do and what to expect.

- **Second monitor:** it was disconnected during the night (powered off?). When it comes back, a top bar and a dock
  should appear on it by themselves (hot-plug).
- **Launching apps:** cold start Discord Canary from the dock: it must come to the front. Click a pin, then keep typing
  in another app: the new app must not steal your keyboard.
- **Top bar items:**
  - Volume: wheel over the speaker (±2 %), click → slider, mute (M), the device list, "Sound settings…".
  - Network: the Wi-Fi icon, the popover, clicking a saved network connects ("Connecting…"), others open Settings.
  - Calendar (clock click: arrows, Home/T, Esc) and About (dbb menu → About, links).
- **Dock auto-hide:** empty-dock right-click → "Hide automatically"; the dock slides away; touch the bottom edge under
  where the dock was → it comes back; it hides 400 ms after you leave; it stays while a dock menu or a drag is open;
  "Show Windows taskbar" still works with it on. Overlay mode (settings → Dock → space): floats over maximised windows.
- **Refraction:** empty-dock right-click → Refraction; magnification, a window dragged behind the dock, a fullscreen
  game (falls back, comes back), switching back and forth.
- **Show Windows taskbar:** from each monitor's dbb menu; a tray icon's right-click menu keeps it; clicking an app
  hides it.
- **Earlier rows still open:** dock follow and every-monitor mode with the mouse; dock label pill glass on a bright
  wallpaper; settings shadow click-through and hidden when maximised or snapped; Start/Search not in the dock; hot-plug,
  DPI change, fullscreen game; the M0 checklist `docs/qa/m0-checklist.md`.
- **Live-backdrop gates that need you:** A2 (NVIDIA Replay / protected-app check by hand), the LB5 soak,
  `anim-measure`, a run on the 240 Hz monitor, a run at another DPI (`spikes/live-backdrop/README.md`).
- **Quiet idle measurement:** nothing running, PC untouched 10 min, `DBB_TRACE=1` (target under 10 ms CPU, 0 wake-ups).
  Tonight's measurement (+266 ms in 10 min) overlapped agent builds and a busy window in front.

## Done tonight (all audited; fixes merged)

- **Discord Canary "no window"**: its window opened behind the window in front because the dock never holds the
  foreground. Now the launched app may take the foreground at your click, and its first window is raised within 30 s
  unless you typed or clicked elsewhere since, never over our own menu, never against a hung app.
- **M2 refraction mode** (opt-in `glass.mode = refraction`; settings Appearance row, empty-dock menu toggle): live
  capture behind the dock, 60 fps cap, falls back to the normal glass for fullscreen apps, energy saver, transparency off,
  high contrast, capture failure. R0 moving glass without reallocation; L gates 22/25 on the library; milestone
  `docs/qa/m2-results.md`; frames whose pixels didn't change are skipped (still desktop 583 → 0 frames per 10 s);
  capture session kept across fullscreen pauses (60 cycles: +0.6 MB GPU, was +34.5 MB); mode-switch handle leak fixed.
- **Start safety**: the guard keeps the Windows taskbar shown until a dbb bar is on screen; the shell never builds the
  GPU device on its UI thread (a 17.8 s cold start used to leave you with no taskbar). Checked live: taskbar hid at
  0.6 s once the bars were up.
- **M3 top bar items**: volume, network, battery (hidden here), each with a glass popover and a settings toggle.
- **M3 dock overlay and auto-hide** (`dock.space`).
- **Fixes**: exit crash with a popup open; a GDI text race (tests); flaky calendar test; volume steps lost on slow
  devices; a network click could join another network after a re-sort; network/audio service restarts recovered.
