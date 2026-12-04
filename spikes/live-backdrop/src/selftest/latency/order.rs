//! LB2 gate, z-order: two overlapping stage windows behind the glass, raised alternately; the
//! mirror must show the one that is on top, within 2 frames of the real screen.
//!
//! Both stages are topmost and sit directly below the mirror (stage 2 above stage 1). They span
//! probe A (outside the glass window, the real screen) and probe B (inside the glass, read from
//! the source's own frames: the probe log of the mirror session). A raise is
//! `SetWindowPos(top, insertAfter = bottom)`, which swaps the two without crossing the glass or
//! the mirror. The time between the swap showing at A and showing at B is the lag, in compositor
//! frames, judged like A3 (p95 <= 2, max <= 3, every swap reaches B).

use std::{fmt::Write as _, fs};

use dbb_win::backdrop::Region;

use crate::{
    harness::layout::stage_rect,
    selftest::{
        support::{
            analysis::{changes, frames_of, lag_passes, match_samples, series_changes, summarise},
            watch::Watcher,
        },
        Report, TestEnv,
    },
    stage::{Content, Stage},
};

/// Palette entry of the second stage (the first is entry 0).
const SECOND: u8 = 8;

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2 gate: z-order (two overlapping windows raised alternately)");
    let Some(stage1) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let rect1 = stage_rect(&env.probes, &env.monitor);
    let rect2 = Region {
        x: rect1.x + 24,
        ..rect1
    };
    let stage2 = match Stage::start(&env.registry, rect2, Content::Stripe(SECOND)) {
        Ok(s) => s,
        Err(e) => return rep.abort(format!("second stage: {e}")),
    };
    // Both below the mirror, stage 2 on top: [mirror, stage2, stage1].
    stage2.place_below(stage1.hwnd());
    stage1.place_below(stage2.hwnd());
    env.sleep(600);

    let region = env.layout.region;
    let b = env.probes.b;
    let local = (
        (b.0 - region.x).clamp(0, region.w as i32 - 1) as u32,
        (b.1 - region.y).clamp(0, region.h as i32 - 1) as u32,
    );
    let watcher = match Watcher::start(env.monitor, vec![env.probe_local(env.probes.a)]) {
        Ok(w) => w,
        Err(e) => return rep.abort(format!("frame watcher: {e}")),
    };
    env.taps.probe.start(vec![local]);
    env.sleep(500);
    env.registry.check("running");

    let runs = env.args.runs;
    rep.line(format!(
        "{runs} swaps, 150 ms apart; refresh {} Hz; stage 1 colour {}, stage 2 colour {SECOND}; probe B region-local {local:?}",
        env.monitor.refresh_hz,
        0
    ));
    let (mut top, mut bottom) = (&stage2, stage1);
    for _ in 0..runs {
        // The window below goes on top: the one on top is placed below it.
        top.place_below(bottom.hwnd());
        std::mem::swap(&mut top, &mut bottom);
        env.sleep(150);
    }
    env.sleep(300);
    let samples = env.taps.probe.finish();
    let frames = watcher.finish();

    let period = env.period_100ns();
    let series: Vec<(i64, [u8; 3])> = samples.iter().map(|s| (s.time, s.rgb[0])).collect();
    let (a, b_changes) = (changes(&frames, 0), series_changes(&series));
    let matched = match_samples(&a, &b_changes, period);
    let stats = summarise(&matched, period);
    rep.line(format!(
        "changes at A (real screen) {}, in the mirror series {} ({} mirror frames); swaps that reached the mirror: {} of {}",
        a.len(),
        b_changes.len(),
        samples.len(),
        stats.matched,
        stats.total
    ));
    if stats.matched > 0 {
        rep.line(format!(
            "lag over {} swaps: p50 {:.1} ms ({} frames), p95 {:.1} ms ({} frames), max {:.1} ms ({} frames)",
            stats.matched, stats.p50_ms, stats.p50_frames, stats.p95_ms, stats.p95_frames, stats.max_ms, stats.max_frames
        ));
    }
    rep.check(
        "harness: A shows every swap",
        a.len() * 10 >= runs as usize * 9,
        format!("{} changes at A for {runs} swaps", a.len()),
    );
    rep.check(
        "the mirror shows the top window within p95 2 frames, max 3, every swap",
        lag_passes(&stats) && rep.pass,
        format!(
            "matched {}/{}, p95 {} frames, max {} frames",
            stats.matched, stats.total, stats.p95_frames, stats.max_frames
        ),
    );

    let t0 = frames.first().map_or(0, |f| f.time);
    let mut csv = String::from("t_a_ms,idx,lag_ms,lag_frames\n");
    for s in &matched {
        let _ = match s.lag {
            Some(l) => writeln!(
                csv,
                "{:.2},{},{:.2},{}",
                (s.t_a - t0) as f64 / 10_000.0,
                s.idx,
                l as f64 / 10_000.0,
                frames_of(l, period)
            ),
            None => writeln!(csv, "{:.2},{},,never", (s.t_a - t0) as f64 / 10_000.0, s.idx),
        };
    }
    let path = env.out_path(&format!("order-{}.csv", env.source_slug()));
    match fs::write(&path, csv) {
        Ok(()) => rep.line(format!("per-swap lags: {}", path.display())),
        Err(e) => rep.line(format!("could not write {}: {e}", path.display())),
    }
    rep
}
