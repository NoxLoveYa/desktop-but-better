//! LB4: the fullscreen switch. A window of ours covers the whole monitor (borderless, in the
//! foreground, not topmost: what a game or a video player looks like to the rule), is closed
//! again, `--runs` times (at least 3). Behind the glass the stage keeps animating, so the mirror
//! has plenty to deliver whenever it is capturing.
//!
//! Measured per cycle, from the QPC time the window was shown or destroyed:
//!
//! * the WinEvent thread's decision (event-driven detection latency);
//! * entering: the capture stopped and the thumbnails dropped (option B on);
//! * leaving: the capture restarted, and the first live frame drawn on the glass;
//! * mirror OS frames and glass presents during the fullscreen period: both must be 0.
//!
//! The fullscreen window covers the user's desktop for about two seconds per cycle.

use std::{sync::atomic::Ordering, time::Duration};

use dbb_win::backdrop::Region;

use crate::{
    harness::{
        os::{force_foreground, hwnd_from_value, qpc_100ns},
        shared::{lock, FsTransition},
    },
    selftest::{support::analysis::percentile, Report, TestEnv},
    stage::{Content, Script, Stage, StageStyle},
};

/// How long the window stays fullscreen in each cycle.
const HOLD: Duration = Duration::from_millis(1500);
/// How long the test waits for the switch before it calls the cycle failed.
const PATIENCE: Duration = Duration::from_millis(4000);

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    done()
}

fn ms(t100ns: i64) -> f64 {
    t100ns as f64 / 10_000.0
}

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB4 fullscreen switch: option B on and off");
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    if env.shared.option_b.load(Ordering::SeqCst) {
        return rep.abort("a fullscreen app is already on the bar's monitor (option B is on at start)");
    }
    let cycles = env.args.runs.clamp(3, 10) as usize;
    let mon = env.monitor;
    let screen = Region {
        x: mon.x,
        y: mon.y,
        w: mon.w,
        h: mon.h,
    };
    rep.line(format!(
        "{cycles} cycles of a monitor-sized window held {} ms; gpu path {}; the stage animates behind the glass throughout",
        HOLD.as_millis(),
        if env.args.gpu_path { "on" } else { "off" }
    ));
    // The stage animates for the whole test (long enough for every cycle).
    let anim = stage.run_async(Script::AnimFor(Duration::from_secs(
        (cycles as u64 + 2) * (HOLD.as_secs() + 6),
    )));
    env.sleep(800);
    env.registry.check("running");

    let (mut enter_decide, mut enter_done, mut leave_decide, mut leave_live) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut enter_after_fg: Vec<i64> = Vec::new();
    let mut os_during = Vec::new();
    let mut presents_during = Vec::new();
    let mut failures = 0;
    for cycle in 1..=cycles {
        let transitions_before = lock(&env.shared.transitions).len();
        let t_show = qpc_100ns();
        let fs = match Stage::start_styled(&env.registry, screen, Content::Stripe(5), StageStyle::Fullscreen) {
            Ok(s) => s,
            Err(e) => return rep.abort(format!("cannot open the fullscreen window: {e}")),
        };
        let foreground = force_foreground(hwnd_from_value(fs.hwnd()));
        // The foreground change itself happens somewhere inside `force_foreground` (it retries for up
        // to ~30 ms): the decision is also reported relative to its return.
        let t_fg = qpc_100ns();
        let on = wait_until(PATIENCE, || env.shared.option_b.load(Ordering::SeqCst));
        let entered: Option<FsTransition> = lock(&env.shared.transitions).get(transitions_before).copied();
        let (os_at_enter, presents_at_enter) = (env.counters.os_frames(), env.shared.glass_frames.load(Ordering::SeqCst));
        env.sleep(HOLD.as_millis() as u64);
        let os_in = env.counters.os_frames() - os_at_enter;
        let presents_in = env.shared.glass_frames.load(Ordering::SeqCst) - presents_at_enter;
        let still_on = env.shared.option_b.load(Ordering::SeqCst);

        let t_hide = qpc_100ns();
        drop(fs);
        let off = wait_until(PATIENCE, || !env.shared.option_b.load(Ordering::SeqCst));
        let live = wait_until(PATIENCE, || {
            lock(&env.shared.transitions)
                .get(transitions_before + 1)
                .is_some_and(|t| t.done_at.is_some())
        });
        let left: Option<FsTransition> = lock(&env.shared.transitions).get(transitions_before + 1).copied();
        let ordered = entered.is_some_and(|e| e.entering) && left.is_some_and(|l| !l.entering);
        let ok = foreground && on && still_on && off && live && ordered;
        failures += usize::from(!ok);
        match (entered, left) {
            (Some(e), Some(l)) => {
                let (d_enter, done_enter) = (e.decided_at - t_show, e.done_at.unwrap_or(e.decided_at) - t_show);
                enter_after_fg.push(e.done_at.unwrap_or(e.decided_at) - t_fg);
                let (d_leave, live_at) = (l.decided_at - t_hide, l.done_at.map_or(i64::MAX, |d| d - t_hide));
                enter_decide.push(d_enter);
                enter_done.push(done_enter);
                leave_decide.push(d_leave);
                if live_at != i64::MAX {
                    leave_live.push(live_at);
                }
                // Frames between "capture stopped" and "capture restarted" are what the mirror
                // saw while fullscreen: the count at the start of the leave minus the count at the
                // end of the enter.
                os_during.push(l.os_frames.saturating_sub(e.os_frames));
                presents_during.push(presents_in);
                rep.line(format!(
                    "  cycle {cycle}: foreground {foreground}; enter: decided {:.1} ms, capture stopped {:.1} ms after the window was shown; hold: {os_in} mirror OS frames, {presents_in} glass presents; leave: decided {:.1} ms, first live frame {} after the window was destroyed",
                    ms(d_enter),
                    ms(done_enter),
                    ms(d_leave),
                    if live_at == i64::MAX { "never".to_string() } else { format!("{:.1} ms", ms(live_at)) }
                ));
            }
            _ => rep.line(format!(
                "  cycle {cycle}: foreground {foreground}, entered {on}, stayed {still_on}, left {off}, live again {live}: no complete transition pair recorded"
            )),
        }
        env.sleep(700);
    }
    drop(anim);

    let stat = |label: &str, mut v: Vec<i64>| {
        if v.is_empty() {
            return format!("{label}: no data");
        }
        v.sort_unstable();
        format!(
            "{label}: p50 {:.1} ms, max {:.1} ms",
            ms(percentile(&v, 0.5)),
            ms(v[v.len() - 1])
        )
    };
    rep.line(stat("enter, WinEvent decision", enter_decide));
    rep.line(stat("enter, capture stopped (option B on)", enter_done));
    rep.line(stat("enter, capture stopped, counted from the return of the foreground switch", enter_after_fg));
    rep.line(stat("leave, WinEvent decision", leave_decide));
    rep.line(stat("leave, first live frame drawn", leave_live));
    rep.check(
        "every cycle entered option B, held it and came back live",
        failures == 0,
        format!("{failures} of {cycles} cycles failed"),
    );
    rep.check(
        "0 mirror frames and 0 glass presents while fullscreen",
        os_during.iter().all(|n| *n == 0) && presents_during.iter().all(|n| *n == 0) && !os_during.is_empty(),
        format!("mirror frames per cycle {os_during:?}, glass presents per cycle {presents_during:?}"),
    );
    rep
}
