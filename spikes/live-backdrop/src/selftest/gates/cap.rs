//! LB4: the presents-per-second cap, measured with a fast source behind the glass.
//!
//! The stage changes colour once per compositor frame (280 times a second on the development
//! monitor) behind the glass, so the mirror delivers a frame per step. The app records the time of
//! every present. Reported and judged:
//!
//! * presents per second against the source's frames per second (the cap holds: at most `cap`
//!   per second, and the glass is not starved: close to `cap` while the source is faster);
//! * the intervals between presents (none shorter than one cap interval, within a millisecond);
//! * newest frame wins: once the stage stops, the last frame the glass took is the last one the
//!   source published (nothing stale is left on the glass);
//! * idle stays idle: with the stage stopped, no present and no event-loop wake-up for two seconds
//!   (the deadline timer does not run on its own).

use std::{sync::atomic::Ordering, time::Duration};

use crate::{
    selftest::{support::analysis::percentile, Report, TestEnv},
    stage::Script,
};

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB4 cap: presents per second behind a fast source");
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let cap = env.args.effective_fps_cap();
    let secs = env.args.secs.unwrap_or(6);
    rep.line(format!(
        "{secs} s of one colour per compositor frame; monitor {} Hz; cap {cap} presents per second; gpu path {}",
        env.monitor.refresh_hz,
        if env.args.gpu_path { "on" } else { "off" }
    ));
    env.sleep(800);
    env.registry.check("running");

    let sh = &env.shared;
    let (glass0, os0, published0, taken0) = (
        sh.glass_frames.load(Ordering::SeqCst),
        env.counters.os_frames(),
        env.counters.published(),
        sh.source_frames.load(Ordering::SeqCst),
    );
    lock_clear(env);
    sh.log_presents.store(true, Ordering::SeqCst);
    let spans = stage.run(Script::AnimFor(Duration::from_secs(secs)));
    sh.log_presents.store(false, Ordering::SeqCst);
    env.sleep(400);
    let Some(span) = spans.first() else {
        return rep.abort("the stage script did not run");
    };
    let dur = (span.end - span.start) as f64 / 1e7;
    let presents: Vec<i64> = crate::harness::shared::lock(&sh.presents)
        .iter()
        .copied()
        .filter(|t| *t >= span.start && *t <= span.end)
        .collect();
    let os = env.counters.os_frames() - os0;
    let published = env.counters.published() - published0;
    let taken = sh.source_frames.load(Ordering::SeqCst) - taken0;
    let glass = sh.glass_frames.load(Ordering::SeqCst) - glass0;
    let per_s = presents.len() as f64 / dur;
    rep.line(format!(
        "over {dur:.2} s: mirror OS frames {os} ({:.0}/s), published {published} ({:.0}/s), taken by the glass {taken}, glass presents {glass}; presents inside the run {} ({per_s:.1}/s)",
        os as f64 / dur,
        published as f64 / dur,
        presents.len()
    ));
    let mut gaps: Vec<i64> = presents.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable();
    let ms = |v: i64| v as f64 / 10_000.0;
    if !gaps.is_empty() {
        rep.line(format!(
            "interval between presents: min {:.2} ms, p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
            ms(gaps[0]),
            ms(percentile(&gaps, 0.5)),
            ms(percentile(&gaps, 0.95)),
            ms(gaps[gaps.len() - 1])
        ));
    }
    if cap > 0 {
        let interval_ms = 1000.0 / f64::from(cap);
        rep.check(
            "presents per second <= cap (+2 %)",
            per_s <= f64::from(cap) * 1.02,
            format!("{per_s:.1}/s for a cap of {cap}"),
        );
        let fast_source = published as f64 / dur >= f64::from(cap) * 2.0;
        rep.check(
            "the glass is not starved (>= 85 % of the cap while the source is at least twice as fast)",
            !fast_source || per_s >= f64::from(cap) * 0.85,
            format!(
                "{per_s:.1}/s; source {:.0}/s ({})",
                published as f64 / dur,
                if fast_source { "fast enough to judge" } else { "NOT fast enough: the check proves nothing" }
            ),
        );
        rep.check(
            "no interval shorter than one cap interval (1 ms of slack)",
            gaps.first().is_none_or(|g| ms(*g) >= interval_ms - 1.0),
            format!("shortest {:.2} ms, cap interval {interval_ms:.2} ms", gaps.first().map_or(0.0, |g| ms(*g))),
        );
    }

    // Newest frame wins: after the stage stopped, everything the source published has been seen
    // up to the last frame.
    env.sleep(300);
    let (published_now, last_taken) = (env.counters.published(), sh.last_taken_seq.load(Ordering::SeqCst));
    rep.check(
        "newest frame wins: the last published frame is the last one the glass took",
        published_now == last_taken,
        format!("published {published_now}, last taken #{last_taken}"),
    );

    // Idle: nothing moves, nothing wakes.
    let (glass1, wake1) = (
        sh.glass_frames.load(Ordering::SeqCst),
        sh.wakeups.load(Ordering::Relaxed),
    );
    env.sleep(2000);
    let (glass2, wake2) = (
        sh.glass_frames.load(Ordering::SeqCst),
        sh.wakeups.load(Ordering::Relaxed),
    );
    rep.check(
        "idle stays idle: no present and at most 2 event-loop wake-ups in 2 s",
        glass2 == glass1 && wake2 - wake1 <= 2,
        format!("{} presents, {} wake-ups", glass2 - glass1, wake2 - wake1),
    );
    rep.line(draw_cost_line(env));
    rep
}

fn lock_clear(env: &TestEnv) {
    crate::harness::shared::lock(&env.shared.presents).clear();
}

/// UI-thread CPU per glass draw so far (take, upload or GPU copy, render, present).
pub fn draw_cost_line(env: &TestEnv) -> String {
    let sh = &env.shared;
    let (draws, cycles) = (sh.draws.load(Ordering::Relaxed), sh.draw_cycles.load(Ordering::Relaxed));
    let (takes, take_cycles) = (sh.takes.load(Ordering::Relaxed), sh.take_cycles.load(Ordering::Relaxed));
    match crate::harness::cpu::Calibration::cached() {
        Some(cal) if draws > 0 && takes > 0 => format!(
            "UI thread: {draws} draws, {:.3} ms CPU per draw (take + render + present), of which {:.3} ms per frame taken ({takes} frames: {} copy)",
            cal.ms(cycles) / draws as f64,
            cal.ms(take_cycles) / takes as f64,
            if env.args.gpu_path { "GPU" } else { "CPU upload" },
        ),
        _ => "UI thread CPU per draw: not measured".into(),
    }
}
