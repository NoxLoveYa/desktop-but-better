//! The --help text.

pub const USAGE: &str = "\
live-backdrop: test harness for the live backdrop spike (docs/live-backdrop.md)

usage: live-backdrop [options]

  --source snapshot|monitor|mirror-thumbs|per-window
                       where the pixels behind the glass come from (default snapshot);
                       monitor is the leaky control, mirror-thumbs is the library's mirror
  --monitor primary|secondary
                       which monitor the glass, the stage and the test windows are on (default
                       primary). secondary refuses to start on a one-monitor desktop: the desktop
                       tests run there while the owner uses the primary one
  --list-monitors      print the primary and the secondary monitor (position, size, refresh rate)
                       and exit; no window is made
  --bar topbar|dock    which bar the glass is (default topbar)
  --scale 1|2          UI scale of the bar (default 1)
  --appearance F       glass appearance 0..1 (default 0.5; 1 gives the widest blur margin)
  --hide cloak|under|offscreen
                       how a mirror source hides its window (ignored by snapshot and monitor)
  --present mailbox|auto
                       the glass's present mode: Mailbox when offered (default), else vsynced
  --anim on|off        mirror-thumbs: play DWM's window animations (default on; off is the negative
                       control of --test anim-window)
  --anim-play K,K|all|none
                       mirror-thumbs: which animations play (open,hide,close,minimize,restore,
                       maximize,restore-down; default all, approved by the owner by eye). --test anim-window adds the kinds of its --anim-events
  --anim-lead F|measured
                       mirror-thumbs: how far ahead of the compositor tick the poses are evaluated, in
                       compositor frames (default: the library's, 1.5; F may be negative: the lead sweep
                       of the latency calibration). measured: the landing latency estimated on this
                       mirror plus --anim-offset-ms (seed -1 frame until a first animation has given one)
  --anim-offset-ms MS  with --anim-lead measured: the offset added to the landing estimate (default 0)
  --shadows on|off     mirror-thumbs: grow every thumbnail by its DWM shadow (default on; off is the
                       negative control of --test shadow)
  --occlude on|off     mirror-thumbs: drop the windows under an opaque window that covers the glass
  --pixel-gate on|off  mirror-thumbs, GPU path: drop frames whose pixels equal the last published ones
                       (default on; off is the before run of the gate measurement)
  --thumb-only C,C     mirror-thumbs: only windows of this process (ours) and of these classes
  --thumb-skip C,C     mirror-thumbs: leave these window classes out
  --passthrough        draw the backdrop 1:1 inside the glass instead of the glass shader
  --gpu-path on|off    LB4: keep captured frames on the GPU (shared texture + fences, no CPU
                       readback or upload); off is the LB2 CPU path for A/B (default on; only
                       mirror-thumbs has a GPU path)
  --fps-cap N          the glass presents at most N times per second, newest frame always (0 = no
                       cap; default 60, except 0 for the latency tests drag, anim, order, popups;
                       --test anim-window runs with the shipped 60)
  --fullscreen-switch on|off
                       a fullscreen app on the bar's monitor stops the capture and shows option B
                       (default on without --test and for --test fullscreen, off for the others)
  --test drag|anim|idle|purity|fidelity|content|clicks|visibility|cadence|order|popups|desktop|shadow|cap|fullscreen|anim-measure|mica|anim-window
                       run a self-test and exit (drag and anim force --passthrough, purity
                       draws the glass magenta; the others are described in the README;
                       anim-measure opens, hides, minimises, maximises and closes test windows
                       on the real desktop, mica needs --source mirror-thumbs; anim-window (also
                       `--test anim` with --anim-events) is the LB2b-3 acceptance: the mirror
                       holds DWM's open, hide and close animations of windows behind the glass,
                       needs --source mirror-thumbs)
  --anim-kinds K,K     anim-measure: window kinds (framed,popup,popup-shadow,tool,dialog,layered,
                       no-transitions; default all)
  --anim-events E,E    anim-measure: events (open,hide,reshow,minimize,restore,maximize,
                       restore-down,close; default all); anim-window: open,hide,close (default)
  --anim-runs N        anim-measure: runs of the chain for the framed kind (default 10)
  --anim-other-runs N  anim-measure: runs for each other kind (default 3)
  --anim-at X,Y        anim-measure: client area of the test window starts at X,Y (default 640,300)
  --anim-size W,H      anim-measure: client area size (default 480,320)
  --anim-cycles N      anim-window: open/close cycles of the cost check (default 20)
  --anim-backdrop white|bars
                       anim-window: what is behind the test windows: flat white (default) or the
                       stage's saturated 8 px bars (the stress case)
  --expect pass|fail   with --test: the result the run is expected to have; the exit code is 0
                       when the result matches (the snapshot source must fail drag)
  --b-outside          control for drag / anim: put probe B on the real screen next to A instead
                       of inside the glass; the lag must read 0 frames (proves the measurement
                       itself, with real capture timestamps, can report a pass)
  --runs N             runs of drag / anim (default 30)
  --steps N            steps per run of drag / anim (default 12)
  --secs N             idle: seconds per phase (default 10); purity: seconds (default 30)
  --no-cursor          idle: do not move the cursor (skips the mouse phases)
  --stage none|bars|anim|drag
                       a stage window behind the glass without a test (default none)
  --run-secs N         without --test: exit after N seconds (default: until Ctrl+C)
  --out DIR            where CSV and image dumps go (default: out/ next to the crate)
";
