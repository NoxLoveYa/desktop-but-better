//! LB2b-2: DWM's own window animations, measured at the compositor rate.
//!
//! A white stage covers the work area, so the screen behind the test window is flat. A test window
//! (`anim_actor`: its client area one flat colour) goes through the chain open, hide, re-show,
//! minimise, restore, maximise, restore down, close, each step a Win32 call made on the window's own
//! thread with the clock taken around it. A monitor capture at the compositor rate (280 Hz here)
//! keeps a few rows and columns of every frame from the call on (`watch::LineWatcher`); after the
//! run `anim_trace` turns them into the window's edges and opacity per frame. A second white window
//! holds one DWM thumbnail of the test window (client area only, 1:1), registered before the
//! window is first shown, so what DWM does with a thumbnail is on the same screen and in the same
//! frames: when it first draws, whether it fades or scales, how long it keeps drawing after a hide,
//! a minimise or a close.
//!
//! The glass is cloaked for the test (nothing here needs the source), the display settings are read
//! and never changed, the work is on the person's real desktop (a topmost window and a white stage
//! for a few seconds per chain), and nothing here touches a window of another program. Output:
//! `out/anim-<event>-<kind>.csv` (one row per frame of every run), `out/anim-curves.txt` (the fits and
//! their spread), `out/anim_curves.generated.rs` (the framed kind as Rust constants).

use std::{cell::Cell, collections::BTreeMap, ffi::c_void, fmt::Write as _, fs, sync::Arc};

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{
        DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWMWA_TRANSITIONS_FORCEDISABLED, DWM_THUMBNAIL_PROPERTIES,
        DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE, DWM_TNP_VISIBLE,
    },
    UI::WindowsAndMessaging::IsIconic,
};

use dbb_win::backdrop::{
    anim::{
        curves::{curves_for, Anchor, Event},
        eligibility::kind_is_animated,
        settings::AnimationSettings,
    },
    capture::LocalRect,
    windows_set::{frame_bounds, window_rect},
    Rect, Region,
};

use super::report::{
    anchor_of, curves_rust, summarise, summary_text, thumb_verdict, verdict, write_csv, Point,
    RunTrace, Summary,
};
use crate::{
    harness::os::{
        cursor_pos, force_foreground, foreground, hwnd_from_value, set_cloak, work_area_of,
        MonitorInfo,
    },
    measure::{
        anim_actor::{client_rect_on_screen, Action, Actor, WindowKind},
        anim_fit::Easing,
        anim_hook::{first_of, HookRecorder},
        anim_trace::{measure_group, ProbePlan, RawLines},
        lines::LineProbe,
    },
    selftest::{
        support::watch::{LineFrame, LineWatcher},
        Report, TestEnv,
    },
    sources::snapshot::grab_monitor,
    stage::{Content, Stage},
};

mod session;

use session::*;

/// Client area of the test windows.
const CLIENT_W: u32 = 480;
const CLIENT_H: u32 = 320;
/// Space around the thumbnail inside its host window (which holds the whole window rectangle of the
/// test window, frame and invisible border included, 1:1).
const HOST_PAD: i32 = 40;

/// How the rows and columns are laid out for an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlanKind {
    /// Around the rest rectangle: the window fades or scales about its own place.
    InPlace,
    /// The band left of the thumbnail host, the monitor's full height: a window flying to the taskbar.
    Travel,
    /// The whole monitor: a window growing to the work area.
    Morph,
}

struct Spec {
    event: Event,
    action: Action,
    plan: PlanKind,
    /// The thumbnail is shown and recorded for this event.
    thumbs: bool,
    /// How long the capture keeps the lines after the call.
    after_ms: u64,
    /// Rest after the recording, so the next event starts from a still screen.
    settle_ms: u64,
}

fn spec(event: Event) -> Spec {
    let (action, plan, thumbs, after_ms, settle_ms) = match event {
        Event::Open => (Action::Show, PlanKind::InPlace, true, 450, 500),
        Event::Hide => (Action::Hide, PlanKind::InPlace, true, 2500, 250),
        Event::Reshow => (Action::Show, PlanKind::InPlace, true, 450, 350),
        Event::Minimize => (Action::Minimize, PlanKind::Travel, true, 1500, 350),
        Event::Restore => (Action::Restore, PlanKind::Travel, true, 900, 450),
        Event::Maximize => (Action::Maximize, PlanKind::Morph, false, 800, 450),
        Event::RestoreDown => (Action::RestoreDown, PlanKind::Morph, false, 900, 500),
        Event::Close => (Action::Destroy, PlanKind::InPlace, true, 700, 300),
    };
    Spec {
        event,
        action,
        plan,
        thumbs,
        after_ms,
        settle_ms,
    }
}

/// The WinEvent codes that announce an event (the first one after the call is the hook latency).
fn announcing_codes(event: Event) -> &'static [u32] {
    match event {
        Event::Open | Event::Reshow => &[0x8002],
        Event::Hide => &[0x8003],
        Event::Close => &[0x8001],
        Event::Minimize => &[0x0016],
        Event::Restore => &[0x0017],
        Event::Maximize | Event::RestoreDown => &[0x800B],
    }
}

struct Geometry {
    monitor: MonitorInfo,
    /// The work area (the monitor without the taskbar): the white stage's extent, and the only part of
    /// the screen with a flat backdrop (the taskbar is translucent and tinted by the wallpaper).
    work: (i32, i32, i32, i32),
    /// The client area of the test window at rest.
    rest: Rect,
    /// The thumbnail host window (screen).
    host: Region,
}

fn grown(r: Rect, n: i32) -> (i32, i32, i32, i32) {
    (r.left - n, r.top - n, r.right + n, r.bottom + n)
}

/// The rows and columns to keep for an event, in monitor-local pixels and inside the monitor.
///
/// `target` is where a minimised window flies (the taskbar button), once a run has found it: a second,
/// fine grid there follows the window as it shrinks to a few pixels.
fn plan_for(kind: PlanKind, geo: &Geometry, thumbs: bool, target: Option<(i32, i32)>) -> ProbePlan {
    let mon = geo.monitor;
    let (mw, mh) = (mon.w as i32, mon.h as i32);
    let local = |(l, t, r, b): (i32, i32, i32, i32)| {
        (
            (l - mon.x).max(0),
            (t - mon.y).max(0),
            (r - mon.x).min(mw),
            (b - mon.y).min(mh),
        )
    };
    let mut plan = ProbePlan::default();
    match kind {
        PlanKind::InPlace => plan.grid(0, local(grown(geo.rest, 90)), 24),
        // Only the white stage: below it the taskbar's backdrop has chroma (a wallpaper tint), so a
        // window flying in there is followed up to the stage's edge.
        PlanKind::Travel => plan.grid(
            0,
            local((geo.work.0, geo.work.1, geo.host.x - 20, geo.work.3)),
            40,
        ),
        PlanKind::Morph => plan.grid(0, local(geo.work), 56),
    }
    if kind == PlanKind::Travel {
        let (tx, ty) = target.unwrap_or(((geo.work.0 + geo.work.2) / 2, geo.work.3));
        plan.grid(0, local((tx - 200, ty - 220, tx + 200, ty)), 12);
    }
    if thumbs {
        let h = geo.host;
        plan.grid(1, local((h.x, h.y, h.x + h.w as i32, h.y + h.h as i32)), 24);
    }
    plan
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2b-2: DWM window animations (measurement)");
    let mon = env.monitor;
    let args = &env.args.anim;
    let kinds: Vec<WindowKind> = args.kinds.as_ref().map_or_else(
        || WindowKind::ALL.to_vec(),
        |k| k.iter().filter_map(|n| WindowKind::parse(n)).collect(),
    );
    let events: Vec<Event> = args.events.as_ref().map_or_else(
        || Event::ALL.to_vec(),
        |e| e.iter().filter_map(|n| Event::parse(n)).collect(),
    );
    let settings = AnimationSettings::read();
    rep.line(format!(
        "settings (read, never changed): {}",
        settings.describe()
    ));
    rep.line(format!(
        "refresh {} Hz (frame {:.2} ms); kinds {}; events {}; runs {} for the framed kind, {} for each other kind",
        mon.refresh_hz,
        env.period_ms(),
        kinds.iter().map(|k| k.name()).collect::<Vec<_>>().join(","),
        events.iter().map(|e| e.name()).collect::<Vec<_>>().join(","),
        args.runs,
        args.other_runs
    ));
    rep.line("not measured: snap (Win+Left needs the keyboard and acts on the foreground window), the settings matrix (the person's settings are not changed), the minimise end point with the Windows taskbar hidden (hiding it would change the shell)");

    // The work area of the monitor under test (`--monitor`), not the primary's.
    let work = work_area_of(&mon).unwrap_or((mon.x, mon.y, mon.x + mon.w as i32, mon.y + mon.h as i32));
    let stage_area = Region {
        x: work.0,
        y: work.1,
        w: (work.2 - work.0) as u32,
        h: (work.3 - work.1) as u32,
    };
    let (cw, ch) = args.size.unwrap_or((CLIENT_W, CLIENT_H));
    let (ax, ay) = args.at.unwrap_or((640, 300));
    let rest = Rect {
        left: mon.x + ax,
        top: mon.y + ay,
        right: mon.x + ax + cw as i32,
        bottom: mon.y + ay + ch as i32,
    };
    // The thumbnail host holds the whole window rectangle (frame and invisible border) with padding; it
    // goes to the right of the screen unless the test window is there.
    let (host_w, host_h) = (cw + 180, ch + 200);
    let host_x = if rest.right + 200 < work.2 - host_w as i32 - 40 {
        work.2 - host_w as i32 - 40
    } else {
        work.0 + 40
    };
    let host_region = Region {
        x: host_x,
        y: (rest.top - HOST_PAD - 20).max(work.1),
        w: host_w,
        h: host_h,
    };
    let geo = Geometry {
        monitor: mon,
        work,
        rest,
        host: host_region,
    };
    let header = format!(
        "{}; {} Hz; client {cw}x{ch} at ({ax}, {ay})",
        settings.describe(),
        mon.refresh_hz
    );

    let glass = hwnd_from_value(env.glass_hwnd);
    if let Err(e) = set_cloak(glass, true) {
        return rep.abort(format!("cannot cloak the glass: {e}"));
    }
    let previous = foreground();
    let finish = |rep: Report| {
        let _ = set_cloak(glass, false);
        if previous != 0 {
            let _ = force_foreground(hwnd_from_value(previous));
        }
        rep
    };

    let backdrop = match Stage::start(&env.registry, stage_area, Content::White) {
        Ok(s) => s,
        Err(e) => return finish(rep.abort(format!("stage: {e}"))),
    };
    disable_transitions(backdrop.hwnd());
    let host = match Stage::start(&env.registry, host_region, Content::White) {
        Ok(s) => s,
        Err(e) => return finish(rep.abort(format!("thumbnail host: {e}"))),
    };
    disable_transitions(host.hwnd());
    // The stages' own open animation, and the glass's cloak, are over before anything is measured.
    env.sleep(900);
    match backdrop_is_flat(env, stage_area) {
        Ok(0) => rep.line(format!("backdrop: the {}x{} stage area is flat white", stage_area.w, stage_area.h)),
        Ok(n) => return finish(rep.abort(format!("backdrop: {n} pixels of the stage area are not white (another always-on-top window is over it); close it and run again"))),
        Err(e) => return finish(rep.abort(format!("backdrop check: {e}"))),
    }

    let watcher = match LineWatcher::start(mon) {
        Ok(w) => w,
        Err(e) => return finish(rep.abort(format!("line watcher: {e}"))),
    };
    let hook = match HookRecorder::start() {
        Ok(h) => h,
        Err(e) => return finish(rep.abort(format!("WinEvent recorder: {e}"))),
    };
    rep.line(format!(
        "frame watcher: border hidden {}, cursor hidden {}",
        watcher.info.border_hidden, watcher.info.cursor_hidden
    ));
    let session = Session {
        env,
        geo,
        host,
        _backdrop: backdrop,
        watcher,
        hook,
        target: Cell::new(None),
    };
    env.registry.check("running");

    let mut all: BTreeMap<(usize, Event), Vec<RunTrace>> = BTreeMap::new();
    let mut problems = Vec::new();
    for (ki, &kind) in kinds.iter().enumerate() {
        let runs = (if kind == WindowKind::Framed {
            args.runs
        } else {
            args.other_runs
        }) as usize;
        rep.line(format!("kind {}: {runs} runs of the chain", kind.name()));
        let mut out: BTreeMap<Event, Vec<RunTrace>> = BTreeMap::new();
        for run in 0..runs {
            if let Err(e) = session.run_chain(kind, run, &events, run == 0, &mut rep, &mut out) {
                problems.push(format!("{} run {run}: {e}", kind.name()));
            }
            env.sleep(300);
        }
        for (event, traces) in out {
            all.insert((ki, event), traces);
        }
    }
    for p in &problems {
        rep.line(format!("problem: {p}"));
    }

    // Results.
    let mut text = String::new();
    let _ = writeln!(text, "# LB2b-2 curves ({header})");
    let _ = writeln!(text, "# each (event, kind): runs, fits per signal (from -> to, delay, duration after the Win32 call, cubic-bezier, rms), spread of the 10/50/90 % times over the runs");
    let mut summaries: Vec<Summary> = Vec::new();
    for (&(ki, event), traces) in &all {
        let kind = kinds[ki];
        match write_csv(&env.args.out, event, kind, traces, &header) {
            Ok(path) => rep.line(format!("csv: {}", path.display())),
            Err(e) => rep.line(e),
        }
        let summary = summarise(event, kind, traces);
        let _ = write!(text, "{}", summary_text(&summary));
        summaries.push(summary);
    }
    for s in &summaries {
        rep.line(summary_text(s).trim_end());
    }
    // The matrix: what DWM did, per window kind and event, and what the thumbnail did.
    rep.line("matrix (screen: fade / scale / slide / morph / none = instant; thumbnail: drawn = still drawn at the end of the recording):");
    for &kind in &kinds {
        let cells: Vec<String> = Event::ALL
            .iter()
            .filter_map(|&e| summaries.iter().find(|s| s.kind == kind && s.event == e))
            .map(|s| format!("{} {} [{}]", s.event.name(), verdict(s), thumb_verdict(s)))
            .collect();
        rep.line(format!("  {:<15} {}", kind.name(), cells.join("; ")));
    }
    let _ = fs::create_dir_all(&env.args.out);
    // One text per selection of kinds (a run of other kinds must not overwrite the framed one).
    let suffix = args
        .kinds
        .as_ref()
        .map_or(String::new(), |k| format!("-{}", k.join("+")));
    let curves_path = env.out_path(&format!("anim-curves{suffix}.txt"));
    match fs::write(&curves_path, &text) {
        Ok(()) => rep.line(format!("fits: {}", curves_path.display())),
        Err(e) => rep.line(format!("could not write {}: {e}", curves_path.display())),
    }
    let rust: String = summaries
        .iter()
        .filter(|s| s.kind == WindowKind::Framed)
        .map(curves_rust)
        .collect();
    if !rust.is_empty() {
        let _ = fs::write(env.out_path("anim_curves.generated.rs"), rust);
    }

    // Checks: the framed kind is the one the animator is built from.
    for s in summaries.iter().filter(|s| s.kind == WindowKind::Framed) {
        let wanted = args.runs as usize;
        rep.check(
            &format!("framed {}: runs with a measured window", s.event.name()),
            s.runs * 10 >= wanted * 8 && s.frames.is_some_and(|f| f.mean >= 4.0),
            format!(
                "{} of {wanted} runs, {} frames per run",
                s.runs,
                s.frames.map_or(0.0, |f| f.mean)
            ),
        );
        for f in s.signals.iter().filter(|f| f.animated) {
            let Some(fit) = f.fit else {
                continue;
            };
            // The step of a window that appears or disappears in one frame is no fade, and the
            // position of a window flying to the taskbar follows from its scale and its anchor.
            let step = f.name == "opacity" && s.fade_frames.is_none_or(|n| n.mean < 3.0);
            let derived = matches!(s.event, Event::Minimize | Event::Restore)
                && matches!(f.name, "tx" | "ty");
            // The top edge of the client area follows another curve (the title bar changes picture
            // under it): left, right and bottom stand for the rectangle.
            let title_bar =
                matches!(s.event, Event::Maximize | Event::RestoreDown) && f.name == "top";
            if step || derived || title_bar {
                continue;
            }
            // Open, hide and close are single Beziers: the doc's bar (1 px, 0.02 opacity). The rest are
            // measured against 1.5 % of their travel (a window growing over 1440 px).
            let (value, travel, unit) = match f.name {
                "opacity" => (fit.rms, f.range, "opacity"),
                "scale" => (fit.rms * f64::from(cw), f.range * f64::from(cw), "px"),
                _ => (fit.rms, f.range, "px"),
            };
            let strict = matches!(s.event, Event::Open | Event::Hide | Event::Close);
            let (limit, what) = if strict {
                (if unit == "px" { 1.0 } else { 0.02 }, "absolute")
            } else {
                (0.015 * travel, "1.5 % of the travel")
            };
            rep.check(
                &format!(
                    "framed {} {}: fit rms within {what}",
                    s.event.name(),
                    f.name
                ),
                value <= limit,
                format!(
                    "rms {value:.4} {unit} (limit {limit:.4}, travel {travel:.2}; unaligned {:.4})",
                    f.rms_unaligned.unwrap_or(fit.rms)
                ),
            );
        }
    }
    for s in summaries.iter().filter(|s| s.kind == WindowKind::Framed) {
        compare_with_stored(&mut rep, s);
    }
    // The matrix against `anim_curves::kind_is_animated`: only windows with a system frame animate.
    for s in summaries.iter().filter(|s| s.event == Event::Open) {
        let animated = verdict(s) != "none";
        rep.check(
            &format!(
                "window kind {} {} as stored",
                s.kind.name(),
                if kind_is_animated(s.kind.name()) {
                    "animates"
                } else {
                    "does not animate"
                }
            ),
            animated == kind_is_animated(s.kind.name()),
            format!("open: {}", verdict(s)),
        );
    }
    env.registry.check("running");
    finish(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo() -> Geometry {
        let monitor = MonitorInfo {
            handle: 0,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 280,
        };
        let rest = Rect {
            left: 640,
            top: 300,
            right: 1120,
            bottom: 620,
        };
        let host = Region {
            x: 1900,
            y: 260,
            w: 560,
            h: 400,
        };
        Geometry {
            monitor,
            work: (0, 0, 2560, 1392),
            rest,
            host,
        }
    }

    #[test]
    fn plans_stay_on_the_monitor_and_name_their_groups() {
        let g = geo();
        for kind in [PlanKind::InPlace, PlanKind::Travel, PlanKind::Morph] {
            for thumbs in [false, true] {
                let p = plan_for(kind, &g, thumbs, None);
                assert!(!p.rows.is_empty() && !p.cols.is_empty());
                for s in p.rows.iter().chain(&p.cols) {
                    assert!(s.from >= 0 && s.to > s.from, "{s:?}");
                    let (limit_along, limit_at) = if p.rows.contains(s) {
                        (2560, 1440)
                    } else {
                        (1440, 2560)
                    };
                    assert!(
                        s.to <= limit_along && s.at >= 0 && s.at < limit_at,
                        "{kind:?} {s:?}"
                    );
                }
                assert_eq!(p.rows.iter().any(|s| s.group == 1), thumbs);
                assert_eq!(p.cols.iter().any(|s| s.group == 1), thumbs);
            }
        }
    }

    #[test]
    fn the_in_place_plan_covers_the_rest_rectangle_with_room_to_scale() {
        let p = plan_for(PlanKind::InPlace, &geo(), false, None);
        let (min_x, max_x) = p
            .rows
            .iter()
            .fold((i32::MAX, 0), |(a, b), s| (a.min(s.from), b.max(s.to)));
        assert_eq!((min_x, max_x), (550, 1210));
        assert!(
            p.rows.len() >= 12 && p.cols.len() >= 20,
            "{} rows, {} columns",
            p.rows.len(),
            p.cols.len()
        );
    }

    #[test]
    fn the_travel_band_stops_before_the_thumbnail_host() {
        let p = plan_for(PlanKind::Travel, &geo(), false, None);
        // The coarse grid ends at the host (minus 20) and the stage's bottom edge; the fine grid near
        // the taskbar button is inside it.
        assert_eq!(p.rows.iter().map(|s| s.to).max(), Some(1880));
        assert!(p.cols.iter().all(|s| s.at < 1880 && s.to == 1392));
        assert!(
            p.rows.iter().any(|s| s.to - s.from == 400) && p.cols.iter().any(|s| s.from == 1172)
        );
    }

    #[test]
    fn the_chain_runs_every_step_up_to_the_last_requested_event() {
        assert_eq!(chain_length(&[Event::Open]), 1);
        assert_eq!(chain_length(&[Event::Close]), 8);
        assert_eq!(chain_length(&[Event::Hide, Event::Minimize]), 4);
        assert_eq!(chain_length(&[]), 0);
    }

    #[test]
    fn every_event_has_a_spec_and_hook_codes() {
        for e in Event::ALL {
            let s = spec(e);
            assert_eq!(s.event, e);
            assert!(s.after_ms >= 450);
            assert!(!announcing_codes(e).is_empty());
        }
    }
}
