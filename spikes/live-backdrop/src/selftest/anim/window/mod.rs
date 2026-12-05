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

use dbb_win::backdrop::{
    anim::{
        curves::Event,
        eligibility::kind_is_animated,
        settings::{self as anim_settings, AnimationSettings},
    },
    tracker::TrackerShared,
    Rect, Region,
};

use super::compare::{
    call_phase_ms, choose_probe, compare, correlation, db_text, half_change_ms, min_median_max,
    minimise_anchor, FrameStat, Timed,
};
use crate::{
    cli::Backdrop,
    harness::{
        cpu::Calibration,
        layout::RegionExt,
        os::{hwnd_from_value, set_cloak, MonitorInfo},
        shared::lock,
    },
    measure::anim_actor::{Action, Actor, CallTimes, WindowKind},
    selftest::{
        support::{dump::write_bmp, watch::RegionWatcher},
        Report, TestEnv,
    },
    sources::{mirror::lead_text, snapshot::grab_monitor},
    stage::{Content, Stage},
};

mod checks;
mod landing;
mod rig;

use checks::*;

/// Whether the mirror plays animations in this run: the master switch and the user's settings.
fn plays(env: &TestEnv) -> bool {
    env.args.mirror.anim && anim_settings::os_allows()
}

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
    /// What the landing probe and DWM's timing said during the event (LC2).
    landing: landing::EventLanding,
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
    /// The landing probe's records of the events, and DWM's timing at their starts.
    landing: landing::LandingPool,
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

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2b-3/4: window animations behind the glass (open, hide, close, minimise, restore, maximise, restore-down)");
    if env.source_name != "mirror-thumbs" {
        return rep.abort("this test needs --source mirror-thumbs");
    }
    let Some(tracker) = env.mirror.tracker() else {
        return rep.abort("the thumbnail tracker did not start");
    };
    let Some(mirror) = env.mirror.window() else {
        return rep.abort("no mirror window registered");
    };
    let (mon, region) = (env.monitor, env.layout.region);
    let settings = AnimationSettings::read();
    rep.line(format!(
        "settings (read, never changed): {}; the animator is {} ({})",
        settings.describe(),
        if plays(env) { "ON" } else { "OFF" },
        if !env.args.mirror.anim {
            "--anim off: the negative control, the test must fail"
        } else if plays(env) {
            "both settings on"
        } else {
            "a setting is off"
        },
    ));
    rep.line(format!(
        "refresh {} Hz (frame {:.2} ms); glass fps cap {} (ticks at most that often; 0 = every compositor frame); lead {}; region {}x{} at ({}, {}); blur sigma {} px; bar x{}",
        mon.refresh_hz,
        env.period_ms(),
        env.args.effective_fps_cap(),
        lead_text(env.args.mirror.lead()),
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
    let visible = region
        .rect()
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
    // The tracker's landing probe records every tick of the recorded events (off again for the cost check).
    rig.tracker.probe.set_trace(true);

    let mut problems = Vec::new();
    let mut aborted = false;
    let mut discarded = 0usize;
    // Minimises and restores scale about the window's taskbar button, which nothing in the product reads
    // yet: the test measures it (or takes `LB_MIN_ANCHOR=x,y`) and gives it to the tracker.
    if events.iter().any(|e| matches!(e, Event::Minimize | Event::Restore)) && plays(env) {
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
    rig.tracker.probe.set_trace(false);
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
