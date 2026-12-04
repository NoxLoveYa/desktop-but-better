//! LB2b-3 acceptance: the thumbnail mirror reproduces DWM's open, hide and close animations of the
//! windows behind the glass (`--test anim --anim-events open,hide,close`, or `--test anim-window`).
//!
//! The glass is cloaked, so the monitor capture sees the clean screen in the glass's region. A backdrop
//! stage (flat white, or the 8 px bars with `--anim-backdrop bars`) covers the region, and test windows (`anim_actor`) stand directly below the mirror
//! on top of it: a framed window and an owned dialog, which DWM animates, and a `WS_POPUP` and a tool
//! window, which it does not. Each goes through open, hide, re-show and close. For every event:
//!
//! * the monitor capture (`watch::RegionWatcher`) keeps the region of every compositor frame, and the
//!   mirror's frame ring keeps every frame the mirror delivers (`FrameRing`), from before the Win32 call
//!   to 450 ms after it;
//! * each mirror frame from 50 ms before to 400 ms after the call is held against the screen's state at
//!   its time (`anim_compare`: paired within one frame period, strict at its own time), unblurred and after
//!   the glass's default blur (σ = 6 px x scale).
//!
//! **Pass** (animated kinds): every frame blurred max difference <= 12 levels and >= 36 dB, median >= 42 dB,
//! and the window is never more than 0.15 more opaque in the mirror than on the screen (no pop-in).
//! (Windows that DWM does not animate): every frame exact (<= 2 levels) and no animation started. Then
//! the idle and cost checks. `LB_ANIM=0` switches the synthesis off: the test must fail (`--expect fail`).

use std::{
    cell::Cell,
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    sync::{atomic::Ordering::Relaxed, Arc},
};

use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SendMessageW, WM_SETTINGCHANGE,
};

use super::{
    anim_compare::{
        call_phase_ms, choose_probe, compare, correlation, db_text, half_change_ms,
        min_median_max, FrameStat, Timed,
    },
    dump::write_bmp,
    Report, TestEnv,
};
use super::anim_compare::minimise_anchor;
use crate::{
    anim_actor::{Action, Actor, CallTimes, WindowKind},
    anim_curves::{kind_is_animated, Event},
    anim_settings,
    cli::Backdrop,
    layout::Region,
    snapshot::grab_monitor,
    stage::{Content, Stage},
    sys::{
        capture::lock,
        cpu::Calibration,
        win::{hwnd_from_value, set_cloak, AnimationSettings, MonitorInfo},
    },
    thumb_tracker::TrackerShared,
    watch::RegionWatcher,
    windows_set::Rect,
};

/// The client colour of the test windows: a steel blue, distinct enough from white and from every
/// colour of the stage's bars (>= 122 levels away from most) to read the window's opacity, and not the
/// saturated red of the measurement (`anim_trace::WINDOW_COLOUR`), whose edge against the title bar is
/// a 240-level edge in two channels.
const CLIENT_COLOUR: [u8; 3] = [80, 100, 160];

/// Pass bars of the design note ("Acceptance tests").
const MIN_DB: f64 = 36.0;
const MAX_LEVELS: f32 = 12.0;
const MEDIAN_DB: f64 = 42.0;
const MAX_POP: f32 = 0.15;
/// A window that DWM does not animate must be in the mirror exactly as on the screen.
const EXACT_LEVELS: u8 = 2;
/// The part of an event that is compared (ms after the call) and how long it is recorded.
const FROM_MS: f64 = -50.0;
const TO_MS: f64 = 400.0;
const RECORD_MS: u64 = 450;
/// Mirror frames the ring keeps: 450 ms at 280 Hz is 126.
const RING_FRAMES: usize = 400;
/// A measured taskbar button: the point, the number of frames it was read from and the spread (px) of
/// the readings in x and y.
type Calibrated = ((f32, f32), usize, (f64, f64));

/// The start of the error of a test that stopped because a window of ours became the foreground window.
const FOREGROUND_ABORT: &str = "ABORT";
/// The start of the error of a chain that was discarded because the person using the desktop switched windows.
const FOREIGN_FOREGROUND: &str = "FOREIGN";
/// Chains discarded for that before the test gives up (a desktop that never keeps still).
const MAX_DISCARDED: usize = 40;
/// The cost check's target per animation, ms of CPU, debug build.
const COST_TARGET_MS: f64 = 1.0;

/// One event of one window: what the monitor showed and what the mirror delivered.
struct Recorded {
    call: i64,
    /// Animations the tracker started during the recording (a close shows as a hide that is turned into a
    /// close, so one per event whatever the kind).
    started: u64,
    /// The region before the call.
    baseline: Vec<u8>,
    /// The region after the recording (the window is gone for hide and close).
    after: Vec<u8>,
    screen: Vec<Timed>,
    mirror: Vec<Timed>,
}

/// The worst frame of a (kind, event), for the pictures.
struct Worst {
    max: f32,
    run: usize,
    t_ms: f64,
    mirror: Vec<u8>,
    screen: Vec<u8>,
}

/// Everything measured for one (kind, event) over the runs.
#[derive(Default)]
struct Pooled {
    runs: usize,
    /// `(run, frame)`.
    frames: Vec<(usize, FrameStat)>,
    /// Mirror frames per run in the compared span.
    per_run: Vec<usize>,
    /// First mirror frame minus first screen frame, in compositor frames, per run.
    start_frames: Vec<f64>,
    probes: usize,
    worst: Option<Worst>,
    /// Animations the tracker started over the recordings.
    started: u64,
    /// Per run: where the call fell in the compositor's frame cycle (ms) and when the screen's change
    /// was half done (ms after the call, `half_change_ms`): is the start of DWM's animation tied to the
    /// frame phase?
    phase_half: Vec<(f64, f64)>,
}

struct Rig<'a> {
    env: &'a TestEnv,
    mon: MonitorInfo,
    region: Region,
    mirror: isize,
    tracker: Arc<TrackerShared>,
    watcher: RegionWatcher,
    /// Kept for its `Drop`.
    _backdrop: Stage,
    sigma: f32,
    /// The test windows are `WS_EX_NOACTIVATE` (the events that maximise or restore would activate them).
    passive: bool,
    /// The foreground window now, as far as the test has seen it. Nothing here may take the foreground: a
    /// step after which it is a window of ours stops the test (`FOREGROUND_ABORT`); one after which it is
    /// another program's (the person using the desktop switched windows) discards the chain of windows in
    /// progress (`FOREIGN_FOREGROUND`) and the test goes on with a new one.
    foreground: Cell<isize>,
}

impl Rig<'_> {
    fn pixels(&self) -> (usize, usize) {
        (self.region.w as usize, self.region.h as usize)
    }

    /// The region as the screen shows it now.
    fn grab(&self) -> Result<Vec<u8>, String> {
        // A new capture session per grab: Windows refuses one now and then (the monitor was busy), and
        // the next attempt works.
        let mut grab = None;
        let mut last = String::new();
        let mut mon = self.mon;
        for _ in 0..5 {
            match grab_monitor(mon, i64::MIN) {
                Ok(g) => {
                    grab = Some(g);
                    break;
                }
                Err(e) => {
                    last = e;
                    self.env.sleep(150);
                    // The handle may have gone stale (a display mode change makes a new one): look the
                    // monitor up again, at the same place, before the next attempt.
                    mon = crate::sys::win::monitor_at(self.mon.x, self.mon.y).unwrap_or(mon);
                }
            }
        }
        let mut grab = grab.ok_or(last)?;
        let mut bgra = grab
            .read(self.region.to_local(&self.mon), Vec::new())
            .ok_or("no pixels for the region")?;
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok(bgra)
    }

    /// Where the client area of the test windows goes: wide, centred on the region, with its top
    /// half in a top bar's region (title bar and a few rows of client) or its bottom edge in a dock's.
    fn client(&self) -> (i32, i32, u32, u32) {
        let (cw, ch) = self.env.args.anim.size.unwrap_or((480, 320));
        if let Some((x, y)) = self.env.args.anim.at {
            return (self.mon.x + x, self.mon.y + y, cw, ch);
        }
        let x = self.region.x + (self.region.w / 2) as i32 - (cw / 2) as i32;
        let on_top = self.region.y + (self.region.h / 2) as i32 <= self.mon.y + (self.mon.h / 2) as i32;
        let y = if on_top {
            // The window's top edge 9 px below the monitor's: its title bar fills the region's lower rows.
            self.mon.y + 40
        } else {
            // The window's bottom edge 40 px into the region.
            self.region.y + 40 - 8 - ch as i32
        };
        (x, y, cw, ch)
    }

    /// Animations started so far, by kind: opens, hides, closes, minimises, restores, maximises,
    /// restore-downs.
    fn counts(&self) -> [u64; 7] {
        let s = &self.tracker.stats;
        [
            s.opens.load(Relaxed),
            s.hides.load(Relaxed),
            s.closes.load(Relaxed),
            s.minimizes.load(Relaxed),
            s.restores.load(Relaxed),
            s.maximizes.load(Relaxed),
            s.restore_downs.load(Relaxed),
        ]
    }

    /// `Err` when the foreground window is not the one the test last saw.
    fn check_foreground(&self, when: &str) -> Result<(), String> {
        let now = unsafe { GetForegroundWindow() }.0 as isize;
        let before = self.foreground.replace(now);
        if now == before {
            return Ok(());
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd_from_value(now), Some(&mut pid)) };
        let ours = pid == std::process::id();
        Err(format!(
            "{}: the foreground window changed from 0x{before:X} to 0x{now:X} ({}) {when}",
            if ours { FOREGROUND_ABORT } else { FOREIGN_FOREGROUND },
            if ours { "a window of ours" } else { "another program's" },
        ))
    }

    /// Records what `call` does: baseline, arm both recorders, call, wait, collect.
    fn record(
        &self,
        call: impl FnOnce() -> Result<CallTimes, String>,
    ) -> Result<Recorded, String> {
        self.check_foreground("before the step")?;
        let baseline = self.grab()?;
        let ring = &self.env.counters.ring;
        ring.start_with_capacity(RING_FRAMES);
        let counts = self.counts();
        self.watcher.arm();
        let times = call()?;
        if std::env::var_os("LB_LOG_EVENTS").is_some() {
            println!("call at {:.2} ms", times.call as f64 / 10_000.0);
        }
        self.env.sleep(RECORD_MS);
        let started = self.counts().iter().sum::<u64>() - counts.iter().sum::<u64>();
        let screen = self
            .watcher
            .disarm()
            .into_iter()
            .map(|f| Timed { time: f.time, bgra: f.bgra })
            .collect();
        ring.stop();
        self.check_foreground("after the step")?;
        let mirror = ring.drain().into_iter().map(|(time, bgra)| Timed { time, bgra }).collect();
        Ok(Recorded { call: times.call, started, baseline, after: self.grab()?, screen, mirror })
    }

    /// One recorded event, compared and pooled.
    fn pool(&self, rec: &Recorded, animated: bool, event: Event, run: usize, into: &mut Pooled) {
        let (w, h) = self.pixels();
        let period = self.env.period_100ns();
        // The window's opacity is read at the pixel it covers most of the time: against the picture
        // without it (before the call for an open, after it for a hide or a close).
        let backdrop = if matches!(event, Event::Open | Event::Restore) { &rec.baseline } else { &rec.after };
        let probe = (animated && fades(event))
            .then(|| choose_probe(&rec.screen, backdrop.clone(), w, h, CLIENT_COLOUR))
            .flatten();
        let analysis = std::time::Instant::now();
        let stats = compare(
            &rec.mirror, &rec.screen, &rec.baseline, w, h, period, self.sigma, rec.call, FROM_MS, TO_MS,
            probe.as_ref(),
        );
        if analysis.elapsed().as_secs_f64() > 5.0 {
            println!(
                "slow analysis: {} {} run {run}: {:.1} s for {} mirror frames and {} screen frames",
                event.name(),
                if animated { "animated" } else { "unanimated" },
                analysis.elapsed().as_secs_f64(),
                rec.mirror.len(),
                rec.screen.len()
            );
        }
        into.runs += 1;
        into.started += rec.started;
        into.per_run.push(stats.len());
        into.probes += usize::from(probe.is_some());
        if animated && fades(event) {
            let half = half_change_ms(&rec.screen, &rec.baseline, rec.call);
            if let (Some(phase), Some(half)) = (call_phase_ms(&rec.screen, rec.call, period), half) {
                into.phase_half.push((phase, half));
            }
        }
        if let (Some(m), Some(s)) = (rec.mirror.iter().find(|f| (f.time - rec.call) as f64 / 1e4 >= FROM_MS), rec.screen.first()) {
            into.start_frames.push((m.time - s.time) as f64 / period as f64);
        }
        for s in &stats {
            if into.worst.as_ref().is_none_or(|w| s.blur_max > w.max) {
                let state = super::anim_compare::state_at(
                    &rec.screen,
                    &rec.baseline,
                    rec.mirror[s.index].time + i64::from(s.offset) * period + period / 8,
                );
                into.worst = Some(Worst {
                    max: s.blur_max,
                    run,
                    t_ms: s.t_ms,
                    mirror: rec.mirror[s.index].bgra.clone(),
                    screen: state.to_vec(),
                });
            }
        }
        into.frames.extend(stats.into_iter().map(|s| (run, s)));
    }

    /// A test window of `kind` put right under the mirror, above the backdrop, never shown yet.
    fn window(&self, kind: WindowKind) -> Result<Actor, String> {
        let actor = Actor::start_options(kind, self.client(), CLIENT_COLOUR, self.passive)?;
        self.env.registry.register("anim", actor.hwnd());
        if let Some(o) = actor.owner() {
            self.env.registry.register("anim-owner", o);
        }
        actor.place_below(self.mirror);
        Ok(actor)
    }

    fn release(&self, actor: &Actor) {
        self.env.registry.unregister(actor.hwnd());
        if let Some(o) = actor.owner() {
            self.env.registry.unregister(o);
        }
    }

    /// The window reached the mirror's list (z-order and region right), else a measurement proves nothing.
    fn in_mirror(&self, hwnd: isize) -> bool {
        lock(&self.tracker.last_list).iter().any(|e| e.hwnd == hwnd)
    }

    /// The taskbar button a window minimises to, measured from a minimise of a test window: the scale
    /// anchor of the shrinking client box (`anim_compare::minimise_anchor`) over the frames that show the
    /// whole box. Stands in for the shell's answer (nothing in the product reads it yet): the tracker
    /// scales minimises and restores about it. `Err` when no frame shows a whole box. Also returns how
    /// many frames it was read from and their spread (px).
    fn calibrate_button(&self) -> Result<Calibrated, String> {
        let actor = self.window(WindowKind::Framed)?;
        let client = self.client();
        let result = (|| {
            self.env.sleep(300);
            actor.exec(Action::Show)?;
            self.env.sleep(600);
            let rec = self.record(|| actor.exec(Action::Minimize))?;
            let (w, h) = self.pixels();
            let mut points: Vec<(f64, f64)> = rec
                .screen
                .iter()
                .filter_map(|f| {
                    minimise_anchor(&f.bgra, w, h, (self.region.x, self.region.y), client, CLIENT_COLOUR)
                })
                .map(|(_, x, y)| (x, y))
                .collect();
            if points.len() < 3 {
                return Err(format!("only {} frame(s) show the whole shrinking client box in the region", points.len()));
            }
            let median = |mut v: Vec<f64>| {
                v.sort_by(f64::total_cmp);
                (v[v.len() / 2], v[v.len() - 1] - v[0])
            };
            let n = points.len();
            let (x, sx) = median(points.iter().map(|p| p.0).collect());
            let (y, sy) = median(points.drain(..).map(|p| p.1).collect());
            Ok(((x as f32, y as f32), n, (sx, sy)))
        })();
        // Back to a restored window and away again: nothing of this run is left behind.
        self.env.sleep(600);
        actor.place_below(self.mirror);
        let _ = actor.exec(Action::Restore);
        self.env.sleep(600);
        self.release(&actor);
        drop(actor);
        self.env.sleep(400);
        self.check_foreground("after the calibration")?;
        result
    }

    /// One window through open, (hide, re-show,) close.
    fn chain(
        &self,
        kind: WindowKind,
        run: usize,
        events: &[Event],
        pooled: &mut BTreeMap<Event, Pooled>,
    ) -> Result<(), String> {
        let animated = kind_is_animated(kind.name());
        let actor = self.window(kind)?;
        let result = (|| {
            let want = |e: Event| events.contains(&e);
            // One step of the chain: recorded and pooled when the test is about its event, else only done
            // (the windows go through minimise, restore, maximise and restore-down in this order, each
            // one the state the next needs).
            let step = |action: Action, event: Event, pooled: &mut BTreeMap<Event, Pooled>| -> Result<(), String> {
                if want(event) {
                    let rec = self.record(|| actor.exec(action))?;
                    self.pool(&rec, animated, event, run, pooled.entry(event).or_default());
                } else {
                    self.check_foreground("before an unrecorded step")?;
                    actor.exec(action)?;
                    // The tracker and DWM settle before the next step or the list check.
                    self.env.sleep(300);
                }
                self.check_foreground("after the step")?;
                Ok(())
            };
            self.env.sleep(300);
            self.check_foreground("before the chain")?;
            step(Action::Show, Event::Open, pooled)?;
            if !self.in_mirror(actor.hwnd()) {
                return Err(format!("{}: the window never reached the mirror's list (z-order or region)", kind.name()));
            }
            self.env.sleep(600);
            if want(Event::Hide) {
                step(Action::Hide, Event::Hide, pooled)?;
                self.env.sleep(500);
                // Shown again: DWM does not animate that, and neither must the mirror.
                actor.exec(Action::Show)?;
                self.env.sleep(600);
            }
            // An owned dialog has no taskbar button: DWM's minimise anchor for it was not measured.
            if (want(Event::Minimize) || want(Event::Restore)) && kind != WindowKind::Dialog {
                step(Action::Minimize, Event::Minimize, pooled)?;
                self.env.sleep(600);
                // A minimised window sits at the bottom of the z-order, under the stage: back under the mirror
                // while it is minimised (the restore keeps the window where it is).
                actor.place_below(self.mirror);
                step(Action::Restore, Event::Restore, pooled)?;
                self.env.sleep(600);
            }
            if want(Event::Maximize) || want(Event::RestoreDown) {
                step(Action::Maximize, Event::Maximize, pooled)?;
                self.env.sleep(600);
                step(Action::RestoreDown, Event::RestoreDown, pooled)?;
                self.env.sleep(600);
            }
            if want(Event::Close) {
                step(Action::Destroy, Event::Close, pooled)?;
                self.env.sleep(300);
            }
            Ok(())
        })();
        self.release(&actor);
        result
    }
}

/// Whether DWM's animation of the event changes the window's opacity (the "no pop-in" rule is about
/// those): minimise, restore, maximise and restore-down move or scale an opaque window.
fn fades(event: Event) -> bool {
    matches!(event, Event::Open | Event::Hide | Event::Close)
}

/// The part of a framed window's chain the test is about, in the order the tables list them.
fn events_of(wanted: Option<&Vec<String>>) -> Vec<Event> {
    let all = [
        Event::Open,
        Event::Hide,
        Event::Minimize,
        Event::Restore,
        Event::Maximize,
        Event::RestoreDown,
        Event::Close,
    ];
    match wanted {
        None => all.to_vec(),
        Some(names) => all.into_iter().filter(|e| names.iter().any(|n| n == e.name())).collect(),
    }
}

fn write_csv(rig: &Rig, event: Event, kind: WindowKind, pooled: &Pooled) {
    let mut text = String::from("run,t_ms,offset,raw_psnr,raw_max,blur_psnr,blur_max,strict_blur_psnr,strict_blur_max,pop\n");
    for (run, s) in &pooled.frames {
        let _ = writeln!(
            text,
            "{run},{:.2},{},{:.2},{},{:.2},{:.2},{:.2},{:.2},{}",
            s.t_ms,
            s.offset,
            s.raw_psnr.min(999.0),
            s.raw_max,
            s.blur_psnr.min(999.0),
            s.blur_max,
            s.strict_blur_psnr.min(999.0),
            s.strict_blur_max,
            s.pop.map_or(String::new(), |p| format!("{p:.3}")),
        );
    }
    let path = rig.env.out_path(&format!("anim-synth-{}-{}.csv", event.name(), kind.name()));
    if let Err(e) = fs::write(&path, text) {
        println!("could not write {}: {e}", path.display());
    }
}

fn series(frames: &[(usize, FrameStat)], f: impl Fn(&FrameStat) -> f64) -> Vec<f64> {
    frames.iter().map(|(_, s)| f(s)).collect()
}

fn range_text(v: &[f64], db: bool) -> String {
    match min_median_max(v) {
        Some((lo, mid, hi)) if db => format!("{} / {} / {} dB", db_text(lo), db_text(mid), db_text(hi)),
        Some((lo, mid, hi)) => format!("{lo:.1} / {mid:.1} / {hi:.1}"),
        None => "no frames".to_string(),
    }
}

/// The checks and the lines of one (kind, event).
fn judge(rep: &mut Report, rig: &Rig, kind: WindowKind, event: Event, pooled: &Pooled) {
    let started = pooled.started;
    let label = format!("{} {}", kind.name(), event.name());
    let animated = kind_is_animated(kind.name());
    let frames = &pooled.frames;
    let per_run = pooled.per_run.iter().sum::<usize>() as f64 / pooled.runs.max(1) as f64;
    let offsets = |o: i32| frames.iter().filter(|(_, s)| s.offset == o).count();
    let start = min_median_max(&pooled.start_frames);
    rep.line(format!(
        "{label}: {} runs, {per_run:.1} mirror frames per run; paired offset -1/0/+1 frames: {}/{}/{}; first mirror frame {} the first screen frame (median {} frames)",
        pooled.runs,
        offsets(-1),
        offsets(0),
        offsets(1),
        if start.is_some_and(|s| s.1 > 0.0) { "after" } else { "before or with" },
        start.map_or("?".to_string(), |s| format!("{:+.1}", s.1)),
    ));
    rep.line(format!(
        "    raw PSNR min/median/max {}; raw max difference {} (worst {})",
        range_text(&series(frames, |s| s.raw_psnr), true),
        range_text(&series(frames, |s| f64::from(s.raw_max)), false),
        frames.iter().map(|(_, s)| s.raw_max).max().unwrap_or(0),
    ));
    rep.line(format!(
        "    blurred (sigma {}) PSNR min/median/max {}; max difference min/median/max {} levels",
        rig.sigma,
        range_text(&series(frames, |s| s.blur_psnr), true),
        range_text(&series(frames, |s| f64::from(s.blur_max)), false),
    ));
    rep.line(format!(
        "    strict pairing (the frame's own time, no tolerance): blurred PSNR {}; max difference {} levels",
        range_text(&series(frames, |s| s.strict_blur_psnr), true),
        range_text(&series(frames, |s| f64::from(s.strict_blur_max)), false),
    ));
    let pops: Vec<f32> = frames.iter().filter_map(|(_, s)| s.pop).collect();
    let worst_pop = pops.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if animated && fades(event) {
        rep.line(format!(
            "    pop probe found in {} of {} runs; the window is at most {} more opaque in the mirror than on the screen",
            pooled.probes,
            pooled.runs,
            if pops.is_empty() { "?".to_string() } else { format!("{worst_pop:.2}") },
        ));
    }
    if let Some(w) = &pooled.worst {
        let (width, height) = (rig.region.w, rig.region.h);
        for (name, img) in [("mirror", &w.mirror), ("screen", &w.screen)] {
            let path = rig.env.out_path(&format!("anim-synth-{}-{}-worst-{name}.bmp", event.name(), kind.name()));
            if let Err(e) = write_bmp(&path, width, height, img) {
                rep.line(format!("could not write {}: {e}", path.display()));
            }
        }
        rep.line(format!(
            "    worst frame: blurred max {:.1} levels at {:.1} ms in run {} (out/anim-synth-{}-{}-worst-*.bmp)",
            w.max, w.t_ms, w.run, event.name(), kind.name()
        ));
    }
    if let Some((r, slope)) = correlation(&pooled.phase_half) {
        rep.line(format!(
            "    DWM's start against the frame cycle: half-way time of the screen's change vs the call's phase in the compositor frame over {} runs: correlation {r:+.2}, slope {slope:+.2} ms per ms of phase; half-way time min/median/max {}",
            pooled.phase_half.len(),
            range_text(&pooled.phase_half.iter().map(|p| p.1).collect::<Vec<_>>(), false),
        ));
    }
    write_csv(rig, event, kind, pooled);

    rep.check(
        &format!("{label}: frames to judge"),
        per_run >= 3.0 || !animated && pooled.runs > 0,
        format!("{per_run:.1} mirror frames per run in -50..400 ms"),
    );
    if animated {
        let psnr: Vec<f64> = series(frames, |s| s.blur_psnr);
        let (lo, mid, _) = min_median_max(&psnr).unwrap_or((0.0, 0.0, 0.0));
        let worst = frames.iter().map(|(_, s)| s.blur_max).fold(0.0f32, f32::max);
        rep.check(
            &format!("{label}: every frame blurred max difference <= {MAX_LEVELS} levels"),
            !frames.is_empty() && worst <= MAX_LEVELS,
            format!("worst {worst:.1} levels over {} frames", frames.len()),
        );
        rep.check(
            &format!("{label}: every frame blurred >= {MIN_DB} dB, median >= {MEDIAN_DB} dB"),
            !frames.is_empty() && lo >= MIN_DB && mid >= MEDIAN_DB,
            format!("min {} dB, median {} dB", db_text(lo), db_text(mid)),
        );
        if fades(event) {
            rep.check(
                &format!("{label}: no pop-in (never more than {MAX_POP} more opaque than the screen)"),
                pooled.probes > 0 && worst_pop <= MAX_POP,
                if pooled.probes == 0 { "no pixel the window covers solidly: nothing to measure".to_string() } else { format!("worst {worst_pop:.2}") },
            );
        }
        let want = if anim_settings::enabled() { pooled.runs as u64 } else { 0 };
        rep.check(
            &format!("{label}: the tracker played {} animations", if anim_settings::enabled() { "one per run" } else { "none (LB_ANIM=0)" }),
            started == want,
            format!("{started} started for {} runs", pooled.runs),
        );
    } else {
        let worst = frames.iter().map(|(_, s)| s.raw_max).max().unwrap_or(0);
        rep.check(
            &format!("{label}: unanimated and exact (every frame within {EXACT_LEVELS} levels of the screen)"),
            !frames.is_empty() && worst <= EXACT_LEVELS,
            format!("worst raw difference {worst} over {} frames", frames.len()),
        );
        rep.check(
            &format!("{label}: no animation started for a window DWM does not animate"),
            started == 0,
            format!("{started} started"),
        );
    }
}

/// The idle and cost checks: the clock parks, the settings are read on `WM_SETTINGCHANGE` only, N open and
/// close cycles cost little CPU and leak no thumbnail.
fn cost_checks(rep: &mut Report, rig: &Rig) {
    let env = rig.env;
    let stats = &rig.tracker.stats;
    let Some(clock) = lock(&rig.tracker.clock).clone() else {
        rep.check("the animation clock exists", false, "the tracker has no clock");
        return;
    };
    let calibration = Calibration::cached();
    let ms = |cycles: u64| calibration.map_or(f64::NAN, |c| c.ms(cycles));

    // Idle: nothing opens, hides or closes.
    env.sleep(500);
    let (wakeups, ticks, frames, handled) = (
        clock.wakeups.load(Relaxed),
        clock.ticks.load(Relaxed),
        env.counters.os_frames(),
        stats.ticks.load(Relaxed),
    );
    env.sleep(3000);
    let idle = (
        clock.wakeups.load(Relaxed) - wakeups,
        clock.ticks.load(Relaxed) - ticks,
        env.counters.os_frames() - frames,
        stats.ticks.load(Relaxed) - handled,
    );
    rep.check(
        "idle: the clock does not wake (no animation, 3 s)",
        idle.0 == 0 && idle.1 == 0 && idle.3 == 0,
        format!("{} wake-ups, {} ticks posted, {} handled", idle.0, idle.1, idle.3),
    );
    rep.check(
        "idle: no mirror frame (nothing under the region changes, 3 s)",
        idle.2 == 0,
        format!("{} frames (a window under the region that keeps updating shows here: run with LB_THUMB_ONLY=ours)", idle.2),
    );

    // The settings are read when a window of ours gets WM_SETTINGCHANGE for one of them, nothing else.
    let before = anim_settings::reads();
    unsafe {
        SendMessageW(hwnd_from_value(rig.mirror), WM_SETTINGCHANGE, Some(windows::Win32::Foundation::WPARAM(0)), None)
    };
    let after_unrelated = anim_settings::reads();
    unsafe {
        SendMessageW(
            hwnd_from_value(rig.mirror),
            WM_SETTINGCHANGE,
            Some(windows::Win32::Foundation::WPARAM(anim_settings::SPI_SETANIMATION)),
            None,
        )
    };
    let after_animation = anim_settings::reads();
    rep.check(
        "settings: read again on WM_SETTINGCHANGE for SPI_SETANIMATION only",
        after_unrelated == before && after_animation == before + 1,
        format!(
            "reads {before} -> {after_unrelated} (another setting) -> {after_animation} (SPI_SETANIMATION); now {}",
            AnimationSettings::read().describe()
        ),
    );

    // N cycles of a framed window opening and closing.
    let cycles = env.args.anim.cycles;
    if cycles == 0 {
        return;
    }
    let (thumbs_before, counts_before) = (stats.thumbs.load(Relaxed), rig.counts());
    let (busy, wall, tick_ns, clock_cycles, handled_before) = (
        stats.busy_cycles.load(Relaxed),
        stats.busy_ns.load(Relaxed),
        stats.tick_ns.load(Relaxed),
        clock.cycles.load(Relaxed),
        stats.ticks.load(Relaxed),
    );
    let (clock_ticks, fallback) = (clock.clock_ticks.load(Relaxed), clock.fallback_ticks.load(Relaxed));
    let mut failed = None;
    for _ in 0..cycles {
        match rig.window(WindowKind::Framed) {
            Ok(actor) => {
                env.sleep(120);
                let ok = actor.exec(Action::Show).is_ok();
                env.sleep(450);
                let ok = ok && actor.exec(Action::Destroy).is_ok();
                env.sleep(350);
                rig.release(&actor);
                if !ok {
                    failed = Some("a window call failed".to_string());
                    break;
                }
            }
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    env.sleep(400);
    if let Some(e) = failed {
        rep.check("cost: open and close cycles", false, e);
        return;
    }
    let counts = rig.counts();
    // A close shows as a hide that the destroy turns into a close: count both kinds.
    let played = counts.iter().sum::<u64>() - counts_before.iter().sum::<u64>();
    let per = |v: f64| v / played.max(1) as f64;
    let tracker_ms = ms(stats.busy_cycles.load(Relaxed) - busy);
    let clock_ms = ms(clock.cycles.load(Relaxed) - clock_cycles);
    rep.line(format!(
        "{cycles} open/close cycles: {} opens, {} hides or closes played; tracker thread {tracker_ms:.1} ms CPU ({:.1} ms wall in the handler, {} ticks handled in {:.1} ms), clock thread {clock_ms:.1} ms CPU; clock ticks {} from the compositor clock, {} from the timeout fallback",
        counts[0] - counts_before[0],
        (counts[1] - counts_before[1]) + (counts[2] - counts_before[2]),
        (stats.busy_ns.load(Relaxed) - wall) as f64 / 1e6,
        stats.ticks.load(Relaxed) - handled_before,
        (stats.tick_ns.load(Relaxed) - tick_ns) as f64 / 1e6,
        clock.clock_ticks.load(Relaxed) - clock_ticks,
        clock.fallback_ticks.load(Relaxed) - fallback,
    ));
    let enabled = anim_settings::enabled();
    rep.check(
        "cost: the tracker plays an animation per open and per close",
        played == if enabled { u64::from(cycles) * 2 } else { 0 },
        format!("{played} played for {cycles} cycles (2 each)"),
    );
    if enabled {
        // Reported, not judged: the design note's target (1 ms per animation) is for a release build; a
        // debug build runs the same code ten times slower.
        for (who, v) in [("tracker", per(tracker_ms)), ("clock", per(clock_ms))] {
            rep.line(format!(
                "cost: {who} CPU per animation {v:.2} ms (debug build; target {COST_TARGET_MS} ms: {})",
                if v <= COST_TARGET_MS { "met" } else { "not met" }
            ));
        }
    }
    let thumbs_after = stats.thumbs.load(Relaxed);
    rep.check(
        "cost: no thumbnail leaks (the registered count is back where it was)",
        thumbs_after == thumbs_before,
        format!("{thumbs_before} before, {thumbs_after} after {cycles} cycles"),
    );
    let wakeups = clock.wakeups.load(Relaxed);
    env.sleep(500);
    rep.check(
        "cost: the clock is parked again after the last animation",
        clock.wakeups.load(Relaxed) == wakeups,
        format!("{} wake-ups in 0.5 s", clock.wakeups.load(Relaxed) - wakeups),
    );
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2b-3/4: window animations behind the glass (open, hide, close, minimise, restore, maximise, restore-down)");
    if env.source_name != "mirror-thumbs" {
        return rep.abort("this test needs --source mirror-thumbs");
    }
    let Some(tracker) = lock(&env.counters.tracker).clone() else {
        return rep.abort("the thumbnail tracker did not start");
    };
    let Some(mirror) = env.registry.find("mirror") else {
        return rep.abort("no mirror window registered");
    };
    let (mon, region) = (env.monitor, env.layout.region);
    let settings = AnimationSettings::read();
    rep.line(format!(
        "settings (read, never changed): {}; the animator is {} ({})",
        settings.describe(),
        if anim_settings::enabled() { "ON" } else { "OFF" },
        if std::env::var("LB_ANIM").is_ok_and(|v| v == "0") {
            "LB_ANIM=0: the negative control, the test must fail"
        } else if anim_settings::enabled() {
            "both settings on"
        } else {
            "a setting is off"
        },
    ));
    rep.line(format!(
        "refresh {} Hz (frame {:.2} ms); glass fps cap {} (ticks at most that often; 0 = every compositor frame); lead {} frame(s); region {}x{} at ({}, {}); blur sigma {} px; bar x{}",
        mon.refresh_hz,
        env.period_ms(),
        env.args.effective_fps_cap(),
        crate::thumb_tracker::DEFAULT_LEAD_FRAMES,
        region.w,
        region.h,
        region.x,
        region.y,
        6 * env.args.scale,
        env.args.scale
    ));
    let kinds: Vec<WindowKind> = env.args.anim.kinds.as_ref().map_or_else(
        || vec![WindowKind::Framed, WindowKind::Dialog, WindowKind::Popup, WindowKind::Tool],
        |k| k.iter().filter_map(|n| WindowKind::parse(n)).collect(),
    );
    let events = events_of(env.args.anim.events.as_ref());
    if events.is_empty() {
        return rep.abort("--anim-events names none of open, hide, minimize, restore, maximize, restore-down, close");
    }
    // The windows that are maximised, restored and minimised must not be activated by those calls.
    let passive = events.iter().any(|e| matches!(e, Event::Minimize | Event::Restore | Event::Maximize | Event::RestoreDown));

    let glass = hwnd_from_value(env.glass_hwnd);
    if let Err(e) = set_cloak(glass, true) {
        return rep.abort(format!("cannot cloak the glass: {e}"));
    }
    let finish = |rep: Report| {
        let _ = set_cloak(glass, false);
        rep
    };

    // The backdrop: the 8 px bars over the part of the region on the monitor, directly below the mirror.
    let visible = Rect::of_region(region)
        .intersect(&Rect {
            left: mon.x,
            top: mon.y,
            right: mon.x + mon.w as i32,
            bottom: mon.y + mon.h as i32,
        })
        .map(|r| Region { x: r.left, y: r.top, w: r.width() as u32, h: r.height() as u32 });
    let Some(visible) = visible else {
        return finish(rep.abort("the region is not on the monitor"));
    };
    let content = match env.args.anim.backdrop {
        Backdrop::White => Content::White,
        Backdrop::Bars => Content::Bars,
    };
    rep.line(format!("backdrop: {:?}; client colour of the test windows {CLIENT_COLOUR:?}", env.args.anim.backdrop));
    let backdrop = match Stage::start(&env.registry, visible, content) {
        Ok(s) => s,
        Err(e) => return finish(rep.abort(format!("backdrop stage: {e}"))),
    };
    backdrop.place_below(mirror);
    let watcher = match RegionWatcher::start(mon, env.region_local()) {
        Ok(w) => w,
        Err(e) => return finish(rep.abort(format!("region watcher: {e}"))),
    };
    rep.line(format!(
        "region watcher: border hidden {}, cursor hidden {}",
        watcher.info.border_hidden, watcher.info.cursor_hidden
    ));
    let rig = Rig {
        env,
        mon,
        region,
        mirror,
        tracker,
        watcher,
        _backdrop: backdrop,
        sigma: 6.0 * env.args.scale as f32,
        passive,
        foreground: Cell::new(unsafe { GetForegroundWindow() }.0 as isize),
    };
    rep.line(format!(
        "foreground window at the start: 0x{:X}; test windows {}; it is checked before and after every step and the run stops when it changes",
        rig.foreground.get(),
        if passive { "WS_EX_NOACTIVATE | WS_EX_APPWINDOW" } else { "as before (no maximise, restore-down or minimise)" },
    ));
    // Whatever the stage's own open animation and the glass's cloak did is over before anything is measured.
    env.sleep(1000);
    env.registry.check("running");

    let mut problems = Vec::new();
    let mut aborted = false;
    let mut discarded = 0usize;
    // Minimises and restores scale about the window's taskbar button, which nothing in the product reads
    // yet: the test measures it (or takes `LB_MIN_ANCHOR=x,y`) and gives it to the tracker.
    if events.iter().any(|e| matches!(e, Event::Minimize | Event::Restore)) && anim_settings::enabled() {
        let given = std::env::var("LB_MIN_ANCHOR").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
        });
        let button = match given {
            Some(p) => {
                rep.line(format!("taskbar button: ({:.1}, {:.1}) from LB_MIN_ANCHOR", p.0, p.1));
                Some(p)
            }
            None => match (0..5)
                .map(|_| rig.calibrate_button())
                .find(|r| !r.as_ref().is_err_and(|e| e.starts_with(FOREIGN_FOREGROUND)))
                .unwrap_or_else(|| Err(format!("{FOREGROUND_ABORT}: the desktop's foreground window changed in every try")))
            {
                Ok((p, n, spread)) => {
                    rep.line(format!(
                        "taskbar button (scale anchor of a minimise, read from {n} screen frames): ({:.1}, {:.1}), spread {:.1} x {:.1} px; without it the tracker uses the middle of the taskbar's top edge of the monitor: ({:.1}, {:.1})",
                        p.0,
                        p.1,
                        spread.0,
                        spread.1,
                        mon.x as f32 + mon.w as f32 / 2.0,
                        (mon.y + mon.h as i32) as f32 - 48.0
                    ));
                    Some(p)
                }
                Err(e) if e.starts_with(FOREGROUND_ABORT) || e.starts_with(FOREIGN_FOREGROUND) => {
                    drop(rig);
                    return finish(rep.abort(e));
                }
                Err(e) => {
                    rep.line(format!("taskbar button: not measured ({e}); the tracker uses its fallback"));
                    None
                }
            },
        };
        *lock(&rig.tracker.button) = button;
    }
    for &kind in &kinds {
        let runs = if kind == WindowKind::Framed { env.args.anim.runs } else { env.args.anim.other_runs } as usize;
        rep.line(format!(
            "kind {} ({}): {runs} runs of {}",
            kind.name(),
            if kind_is_animated(kind.name()) { "DWM animates it" } else { "DWM does not animate it" },
            events.iter().map(|e| e.name()).collect::<Vec<_>>().join(", ")
        ));
        if kind == WindowKind::Dialog && events.iter().any(|e| matches!(e, Event::Minimize | Event::Restore)) {
            rep.line("dialog minimize and restore: not run (an owned dialog has no taskbar button; DWM's anchor for it was not measured)");
        }
        let mut pooled: BTreeMap<Event, Pooled> = BTreeMap::new();
        let (mut run, mut attempts) = (0, 0);
        while run < runs {
            attempts += 1;
            match rig.chain(kind, run, &events, &mut pooled) {
                Ok(()) => run += 1,
                Err(e) if e.starts_with(FOREIGN_FOREGROUND) && discarded < MAX_DISCARDED => {
                    // The person using the desktop switched windows: nothing of ours moved the foreground;
                    // the chain is discarded (what it pooled before stays: those steps were measured) and
                    // another runs.
                    discarded += 1;
                    rep.line(format!("{} chain {attempts} discarded: {e}", kind.name()));
                }
                Err(e) => {
                    let abort = e.starts_with(FOREGROUND_ABORT);
                    problems.push(format!("{} run {run}: {e}", kind.name()));
                    run += 1;
                    if abort || e.starts_with(FOREIGN_FOREGROUND) {
                        aborted = true;
                        break;
                    }
                }
            }
            env.sleep(200);
        }
        for (&event, p) in &pooled {
            judge(&mut rep, &rig, kind, event, p);
        }
        if aborted {
            break;
        }
    }
    for p in &problems {
        rep.check("run", false, p);
    }
    env.registry.check("running");
    if aborted {
        drop(rig);
        return finish(rep);
    }
    cost_checks(&mut rep, &rig);
    env.registry.check("running");
    drop(rig);
    finish(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_events_of_the_test_are_in_the_order_of_the_chain() {
        assert_eq!(
            events_of(None),
            vec![
                Event::Open,
                Event::Hide,
                Event::Minimize,
                Event::Restore,
                Event::Maximize,
                Event::RestoreDown,
                Event::Close
            ]
        );
        let names = vec!["close".to_string(), "open".to_string(), "minimize".to_string()];
        assert_eq!(events_of(Some(&names)), vec![Event::Open, Event::Minimize, Event::Close]);
        // Reshow is a measurement event only, snap has no test (it needs the keyboard).
        assert!(events_of(Some(&vec!["reshow".to_string()])).is_empty());
        assert!(fades(Event::Open) && !fades(Event::Minimize) && !fades(Event::Maximize));
    }

    #[test]
    fn the_range_text_marks_exact_frames_and_missing_series() {
        assert_eq!(range_text(&[], true), "no frames");
        assert_eq!(range_text(&[f64::INFINITY, 40.0], true), "40.0 / inf / inf dB");
        assert_eq!(range_text(&[1.0, 3.0, 5.0], false), "1.0 / 3.0 / 5.0");
    }
}
