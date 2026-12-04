//! A3: latency between the real screen and the backdrop inside the glass.
//!
//! The glass runs in pass-through (backdrop drawn 1:1, opaque, inside the shape), so probe B
//! inside the glass reads the source's pixels unchanged. Probe A sits just outside the glass
//! window, on the real screen, at the same x. The stage spans both:
//!
//! * `drag`: vertical bars 8 px wide, the stage moves 8 px per compositor frame, so the
//!   colour at the probe column steps through the palette once per frame.
//! * `anim`: the stage is one colour that steps through the palette once per frame.
//!
//! The frame watcher records A and B in every frame the compositor makes. A step is the
//! moment A shows palette colour k; its lag is the time until B shows k, in compositor
//! frames. A source that is not live never shows k at B: the step is unmatched and B's
//! staleness grows with the length of the run.

use std::{fmt::Write as _, fs, time::Duration};

use crate::{
    selftest::{
        support::{
            analysis::{
                changes, frames_of, lag_passes, match_samples, stale_frames, summarise,
                Change, Sample,
            },
            watch::Watcher,
        },
        Report, TestEnv,
    },
    stage::{RunSpan, Script},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Drag,
    Anim,
}

/// Pause between runs.
const GAP: Duration = Duration::from_millis(150);
/// Pixels per drag step: one bar.
const DRAG_DX: i32 = 8;

pub fn run(env: &TestEnv, kind: Kind) -> Report {
    let name = match kind {
        Kind::Drag => "drag",
        Kind::Anim => "anim",
    };
    let mut rep = Report::new(&format!("A3 latency: {name}"));
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let probes = vec![env.probe_local(env.probes.a), env.probe_local(env.probes.b)];
    let watcher = match Watcher::start(env.monitor, probes) {
        Ok(w) => w,
        Err(e) => return rep.abort(format!("frame watcher: {e}")),
    };
    rep.line(format!(
        "refresh {} Hz (frame {:.2} ms); probes A {:?} B {:?}; {} runs of {} steps; watcher border hidden {}, cursor hidden {}",
        env.monitor.refresh_hz,
        env.period_ms(),
        env.probes.a,
        env.probes.b,
        env.args.runs,
        env.args.steps,
        watcher.info.border_hidden,
        watcher.info.cursor_hidden,
    ));

    if env.args.b_outside {
        rep.line("CONTROL RUN (--b-outside): probe B is on the real screen, not in the glass; every step must reach it with 0 frames of lag");
    }

    // Control: before anything moves, A and B read the same colour. Proves the glass shows
    // the backdrop where B is, the stage is under the glass and the probes are aligned.
    env.sleep(600);
    let Some(first) = watcher.frames().last().cloned() else {
        return rep.abort("the watcher got no frame in 600 ms");
    };
    let at_rest = (
        crate::selftest::support::analysis::decode(first.px[0]),
        crate::selftest::support::analysis::decode(first.px[1]),
    );
    rep.check(
        "control: A and B agree at rest",
        at_rest.0.is_some() && at_rest.0 == at_rest.1,
        format!(
            "A {:?} -> {:?}, B {:?} -> {:?}",
            first.px[0], at_rest.0, first.px[1], at_rest.1
        ),
    );
    if !rep.pass {
        return rep.abort("the probes do not read the stage; the numbers below would mean nothing");
    }

    env.registry.check("running");
    let script = match kind {
        Kind::Drag => Script::Drag {
            runs: env.args.runs,
            steps: env.args.steps,
            dx: DRAG_DX,
            gap: GAP,
        },
        Kind::Anim => Script::Anim {
            runs: env.args.runs,
            frames: env.args.steps,
            gap: GAP,
        },
    };
    // The source's own series at B's place (every OS frame, before the glass): splits the
    // lag into "source" and "glass path" (upload, present, DWM). Region-local pixel of B.
    let region = env.layout.region;
    let b = env.probes.b;
    let local = (
        (b.0 - region.x).clamp(0, region.w as i32 - 1) as u32,
        (b.1 - region.y).clamp(0, region.h as i32 - 1) as u32,
    );
    env.taps.probe.start(vec![local]);
    let spans = stage.run(script);
    env.sleep(500);
    let source_samples = env.taps.probe.finish();
    let frames = watcher.finish();
    if frames.len() < 4 {
        return rep.abort(format!("only {} watcher frames", frames.len()));
    }

    let period = env.period_100ns();
    let (a, b) = (changes(&frames, 0), changes(&frames, 1));
    let samples = match_samples(&a, &b, period);
    let stats = summarise(&samples, period);
    let expected_steps = (env.args.runs * env.args.steps) as usize;
    rep.line(format!(
        "watcher frames {}; median frame interval {:.2} ms during the first run",
        frames.len(),
        median_interval_ms(&frames, spans.first()),
    ));
    rep.check(
        "harness: A shows every step",
        a.len() * 10 >= expected_steps * 9,
        format!("{} changes at A for {} steps", a.len(), expected_steps),
    );
    rep.line(format!(
        "changes at A {}, at B {}; steps that reached B: {} of {}",
        a.len(),
        b.len(),
        stats.matched,
        stats.total
    ));
    let t0 = frames[0].time;
    per_run_lines(&rep, &spans, &samples, &b, t0, period);

    // Source side only: the mirror's own frames (a source that does not feed the probe log,
    // like the snapshot, has none). `glass_lost` counts the steps the mirror delivered that never
    // reached B: what the glass path (copy, present) loses, as opposed to what the capture
    // coalesces before it (two stage steps inside one compositor frame).
    let mut glass_lost: Option<usize> = None;
    if !source_samples.is_empty() {
        let series: Vec<(i64, [u8; 3])> = source_samples.iter().map(|s| (s.time, s.rgb[0])).collect();
        let at_source = crate::selftest::support::analysis::series_changes(&series);
        let source_samples_matched = match_samples(&a, &at_source, period);
        glass_lost = Some(
            source_samples_matched
                .iter()
                .zip(&samples)
                .filter(|(src, end)| src.lag.is_some() && end.lag.is_none())
                .count(),
        );
        let source_csv = csv(&source_samples_matched, t0, period);
        let source_path = env.out_path(&format!("latency-{name}-{}-source.csv", env.source_slug()));
        let _ = fs::write(&source_path, source_csv);
        let source_lags = summarise(&source_samples_matched, period);
        rep.line(format!(
            "source side only (mirror frames before the glass): {} of {} steps seen, lag p50 {:.1} ms ({} frames), p95 {:.1} ms ({} frames), max {:.1} ms ({} frames); {} mirror frames",
            source_lags.matched,
            source_lags.total,
            source_lags.p50_ms,
            source_lags.p50_frames,
            source_lags.p95_ms,
            source_lags.p95_frames,
            source_lags.max_ms,
            source_lags.max_frames,
            source_samples.len()
        ));
    }

    if stats.matched > 0 {
        rep.line(format!(
            "lag over {} matched steps: p50 {:.1} ms ({} frames), p95 {:.1} ms ({} frames), max {:.1} ms ({} frames)",
            stats.matched, stats.p50_ms, stats.p50_frames, stats.p95_ms, stats.p95_frames, stats.max_ms, stats.max_frames
        ));
    } else {
        rep.line("lag: no step ever reached B");
    }
    let unmatched = stats.total - stats.matched;
    if unmatched > 0 {
        let end = spans.last().map_or(frames.last().map_or(t0, |f| f.time), |s| s.end);
        rep.line(format!(
            "{unmatched} steps never reached B; B has been stale for {} frames at the end ({:.1} s)",
            stale_frames(&b, end, t0, period),
            (end - t0) as f64 / 10_000_000.0
        ));
    }
    if stats.matched > 0 {
        // The lag in whole compositor frames, as ms at other refresh rates (the present path costs
        // whole frames; the few fixed microseconds of the capture hand-over are not scaled).
        let at = |hz: f64, frames: u32| f64::from(frames) * 1000.0 / hz;
        rep.line(format!(
            "end to end in frames -> ms: p50 {} / p95 {} / max {} frames = {:.1} / {:.1} / {:.1} ms at {} Hz (measured); {:.1} / {:.1} / {:.1} ms at 144 Hz; {:.1} / {:.1} / {:.1} ms at 60 Hz",
            stats.p50_frames,
            stats.p95_frames,
            stats.max_frames,
            stats.p50_ms,
            stats.p95_ms,
            stats.max_ms,
            env.monitor.refresh_hz,
            at(144.0, stats.p50_frames),
            at(144.0, stats.p95_frames),
            at(144.0, stats.max_frames),
            at(60.0, stats.p50_frames),
            at(60.0, stats.p95_frames),
            at(60.0, stats.max_frames),
        ));
    }
    let lag_ok = stats.matched > 0 && stats.p95_frames <= 2 && stats.max_frames <= 3;
    rep.check(
        "A3 lag p95 <= 2 frames and max <= 3 (over the steps that reached B)",
        lag_ok && rep.pass,
        format!(
            "matched {}/{}, p95 {} frames, max {} frames",
            stats.matched, stats.total, stats.p95_frames, stats.max_frames
        ),
    );
    match glass_lost {
        Some(lost) => rep.check(
            "A3 the steps the mirror delivered reach B (at most 2 % lost to newest-frame-wins)",
            lost * 50 <= stats.total,
            format!(
                "{lost} of {} lost by the glass path (a frame replaced by a newer one before it was drawn is never shown); {} more were never in the mirror frames either (the capture coalesced them)",
                stats.total,
                stats.total - stats.matched - lost
            ),
        ),
        None => rep.check(
            "A3 every step reaches B",
            lag_passes(&stats),
            format!("matched {}/{}", stats.matched, stats.total),
        ),
    }

    rep.line(env.gpu_line());
    let csv = csv(&samples, t0, period);
    let control = if env.args.b_outside { "-control" } else { "" };
    let path = env.out_path(&format!("latency-{name}-{}{control}.csv", env.source_slug()));
    match fs::write(&path, csv) {
        Ok(()) => rep.line(format!("per-step lags: {}", path.display())),
        Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
    }
    rep
}

/// Runs 0, 1, 2 and the last one, one line each.
fn per_run_lines(
    rep: &Report,
    spans: &[RunSpan],
    samples: &[Sample],
    b: &[Change],
    t0: i64,
    period: i64,
) {
    let last = spans.len().saturating_sub(1);
    for (r, span) in spans.iter().enumerate() {
        if r > 2 && r != last {
            continue;
        }
        let in_run: Vec<&Sample> = samples
            .iter()
            .filter(|s| s.t_a >= span.start && s.t_a <= span.end + period)
            .collect();
        let matched = in_run.iter().filter(|s| s.lag.is_some()).count();
        let max_frames = in_run
            .iter()
            .filter_map(|s| s.lag)
            .map(|l| frames_of(l, period))
            .max();
        rep.line(format!(
            "  run {:>2}: A steps {:>2}, reached B {:>2}, max lag {}, B unchanged for {} frames at the end of the run",
            r + 1,
            in_run.len(),
            matched,
            max_frames.map_or("-".to_string(), |f| format!("{f} frames")),
            stale_frames(b, span.end, t0, period),
        ));
    }
}

fn median_interval_ms(frames: &[crate::selftest::support::watch::WatchFrame], span: Option<&RunSpan>) -> f64 {
    let Some(span) = span else {
        return 0.0;
    };
    let mut deltas: Vec<i64> = frames
        .windows(2)
        .filter(|w| w[0].time >= span.start && w[1].time <= span.end)
        .map(|w| w[1].time - w[0].time)
        .collect();
    deltas.sort_unstable();
    deltas.get(deltas.len() / 2).map_or(0.0, |&d| d as f64 / 10_000.0)
}

fn csv(samples: &[Sample], t0: i64, period: i64) -> String {
    let mut out = String::from("t_a_ms,idx,lag_ms,lag_frames\n");
    for s in samples {
        let _ = match s.lag {
            Some(l) => writeln!(
                out,
                "{:.2},{},{:.2},{}",
                (s.t_a - t0) as f64 / 10_000.0,
                s.idx,
                l as f64 / 10_000.0,
                frames_of(l, period)
            ),
            None => writeln!(out, "{:.2},{},,never", (s.t_a - t0) as f64 / 10_000.0, s.idx),
        };
    }
    out
}
