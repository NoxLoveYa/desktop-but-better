//! LB2 gate 0, frame cadence: with the stage animating behind the region and NO poke, does a
//! `CreateForWindow` capture of the mirror deliver frames at the DWM rate?
//!
//! The stage changes colour once per compositor frame for `--secs` seconds (default 5). The
//! frame watcher (a monitor capture) counts the compositor's frames in the same interval.
//! The source's probe log records, for every frame the OS delivers to the mirror session (not
//! only the ones the glass takes), the colour at probe B of the region. Reported:
//!
//! * mirror frames delivered per second against compositor frames per second;
//! * the mirror frame intervals (median, p95, largest gap);
//! * how many palette changes the mirror series shows against the changes at probe A (the
//!   real screen): a source that follows every compositor frame shows all of them.
//!
//! Pass: at least 90 % of the compositor's frames arrive as mirror frames and at least 90 %
//! of the changes at A show up in the mirror series.

use std::time::Duration;

use crate::{
    selftest::{
        support::{
            analysis::{changes, decode, percentile, Change},
            watch::Watcher,
        },
        Report, TestEnv,
    },
    stage::Script,
};

pub fn run(env: &TestEnv) -> Report {
    let mut rep = Report::new("LB2 gate 0: frame cadence of the mirror (no poke)");
    let Some(stage) = env.stage.as_ref() else {
        return rep.abort("no stage window");
    };
    let secs = env.args.secs.unwrap_or(5);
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
    env.sleep(600);
    env.registry.check("running");
    env.taps.probe.start(vec![local]);
    let before = env.counters.os_frames();
    let skipped_before = env.counters.skipped.load(std::sync::atomic::Ordering::Relaxed);
    let spans = stage.run(Script::AnimFor(Duration::from_secs(secs)));
    env.sleep(300);
    let samples = env.taps.probe.finish();
    let os_frames = env.counters.os_frames() - before;
    let frames = watcher.finish();
    let Some(span) = spans.first() else {
        return rep.abort("the stage script did not run");
    };
    let dur_s = (span.end - span.start) as f64 / 1e7;
    let dwm_frames = frames
        .iter()
        .filter(|f| f.time >= span.start && f.time <= span.end)
        .count();
    let in_span: Vec<_> = samples
        .iter()
        .filter(|s| s.time >= span.start && s.time <= span.end)
        .collect();
    rep.line(format!(
        "{secs} s of one colour per compositor frame; refresh {} Hz; probe B region-local {local:?}",
        env.monitor.refresh_hz
    ));
    rep.line(format!(
        "compositor frames (monitor watcher) in the run: {dwm_frames} ({:.1}/s over {dur_s:.2} s)",
        dwm_frames as f64 / dur_s
    ));
    let skipped = env.counters.skipped.load(std::sync::atomic::Ordering::Relaxed) - skipped_before;
    rep.line(format!(
        "mirror OS frames handled in the run: {} ({:.1}/s); all frames since the test began: {os_frames} handled + {skipped} closed unread because the handler was busy = {} delivered by the OS",
        in_span.len(),
        in_span.len() as f64 / dur_s,
        os_frames + skipped
    ));

    let mut gaps: Vec<i64> = in_span.windows(2).map(|w| w[1].time - w[0].time).collect();
    gaps.sort_unstable();
    if !gaps.is_empty() {
        let ms = |v: i64| v as f64 / 10_000.0;
        rep.line(format!(
            "mirror frame interval: median {:.2} ms, p95 {:.2} ms, largest gap {:.2} ms",
            ms(percentile(&gaps, 0.5)),
            ms(percentile(&gaps, 0.95)),
            ms(gaps[gaps.len() - 1]),
        ));
    }
    let holes = in_span.iter().filter(|s| s.alpha_min < 250).count();
    let unreadable = in_span.iter().filter(|s| decode(s.rgb[0]).is_none()).count();
    rep.line(format!(
        "frames with a transparent probe pixel (alpha < 250 at probe B): {holes}; frames where probe B is no palette colour: {unreadable}"
    ));

    let at_a = changes(&frames, 0);
    let a_in_run: Vec<Change> = at_a
        .iter()
        .filter(|c| c.time >= span.start && c.time <= span.end)
        .copied()
        .collect();
    let mirror_changes = series_changes(&in_span.iter().map(|s| (s.time, decode(s.rgb[0]))).collect::<Vec<_>>());
    rep.line(format!(
        "palette changes at A (real screen): {}; at B in the mirror series: {}; mirror frames per change at A: {:.2} (the compositor also runs for other windows, so its frame count can exceed the stage's steps)",
        a_in_run.len(),
        mirror_changes,
        in_span.len() as f64 / a_in_run.len().max(1) as f64
    ));

    // d5 of the latency design: the mirror capture's clock against the monitor capture's, for one stage colour.
    let b_changes = series_to_changes(&in_span.iter().map(|s| (s.time, decode(s.rgb[0]))).collect::<Vec<_>>());
    rep.line(offset_line(&cross_offsets(&a_in_run, &b_changes, env.period_100ns()), a_in_run.len(), env.period_100ns()));

    rep.check(
        "mirror frames >= 90 % of compositor frames",
        dwm_frames > 0 && in_span.len() * 10 >= dwm_frames * 9,
        format!("{} of {dwm_frames}", in_span.len()),
    );
    rep.check(
        "mirror shows >= 90 % of the changes at A",
        !a_in_run.is_empty() && mirror_changes * 10 >= a_in_run.len() * 9,
        format!("{mirror_changes} of {}", a_in_run.len()),
    );
    rep
}

/// The moments the decoded colour index changes along a series (unreadable entries skipped; the first
/// readable value is the starting state, not a change).
fn series_to_changes(series: &[(i64, Option<u8>)]) -> Vec<Change> {
    let mut current = None;
    let mut out = Vec::new();
    for &(time, idx) in series {
        let Some(idx) = idx else {
            continue;
        };
        match current {
            None => current = Some(idx),
            Some(c) if c != idx => {
                current = Some(idx);
                out.push(Change { time, idx });
            }
            _ => {}
        }
    }
    out
}

/// Number of times the decoded colour index changes along a series (unreadable entries skipped).
fn series_changes(series: &[(i64, Option<u8>)]) -> usize {
    series_to_changes(series).len()
}

/// How many frames before and after a change at A the same colour may show in the mirror series and still
/// be the same step (the palette repeats after 16 steps).
const EARLY_FRAMES: i64 = 2;
const LATE_FRAMES: i64 = 8;

/// For each change at A (the monitor capture), the time of the first change to the same colour in the
/// mirror series minus A's, in 100 ns: negative when the mirror's frame is stamped earlier. A change the
/// mirror never shows in the window is left out.
fn cross_offsets(a: &[Change], b: &[Change], period_100ns: i64) -> Vec<i64> {
    a.iter()
        .filter_map(|ca| {
            b.iter()
                .find(|cb| {
                    cb.idx == ca.idx
                        && cb.time >= ca.time - EARLY_FRAMES * period_100ns
                        && cb.time <= ca.time + LATE_FRAMES * period_100ns
                })
                .map(|cb| cb.time - ca.time)
        })
        .collect()
}

/// The line of the cross-capture offset: median, p10..p90 and range of `offsets` (100 ns), of `total` changes at A.
fn offset_line(offsets: &[i64], total: usize, period_100ns: i64) -> String {
    let head = format!(
        "cross-capture offset (mirror frame time minus monitor frame time of the same stage colour; d5 of the latency design): {} of {total} changes matched",
        offsets.len()
    );
    if offsets.is_empty() {
        return format!("{head}: none");
    }
    let mut sorted = offsets.to_vec();
    sorted.sort_unstable();
    let ms = |v: i64| v as f64 / 10_000.0;
    let frame = period_100ns as f64 / 10_000.0;
    let (lo, mid, hi) = (percentile(&sorted, 0.1), percentile(&sorted, 0.5), percentile(&sorted, 0.9));
    format!(
        "{head}: median {:+.2} ms ({:+.2} frames of {frame:.2} ms), p10..p90 {:+.2}..{:+.2} ms, min {:+.2} ms, max {:+.2} ms",
        ms(mid),
        ms(mid) / frame,
        ms(lo),
        ms(hi),
        ms(sorted[0]),
        ms(sorted[sorted.len() - 1]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_index_changes_and_skips_unreadable() {
        let s = [
            (0, Some(1)),
            (1, Some(1)),
            (2, None),
            (3, Some(2)),
            (4, Some(3)),
            (5, Some(3)),
        ];
        assert_eq!(series_changes(&s), 2);
        assert_eq!(series_changes(&[]), 0);
    }

    fn change(time: i64, idx: u8) -> Change {
        Change { time, idx }
    }

    #[test]
    fn the_cross_capture_offset_is_signed_and_matches_the_same_colour() {
        let period = 40_000;
        let a = [change(1_000_000, 1), change(1_040_000, 2), change(1_080_000, 3), change(1_120_000, 4)];
        let b = [
            // The mirror's frame is stamped 0.5 ms before the monitor's.
            change(995_000, 1),
            change(1_043_000, 2),
            // A wrong colour first: it is not this step.
            change(1_081_000, 9),
            change(1_083_000, 3),
            // Colour 4 never shows.
        ];
        let offsets = cross_offsets(&a, &b, period);
        assert_eq!(offsets, vec![-5_000, 3_000, 3_000]);
        // Too early or too late to be the same step: left out.
        assert!(cross_offsets(&[change(1_000_000, 1)], &[change(1_000_000 - 3 * period, 1)], period).is_empty());
        assert!(cross_offsets(&[change(1_000_000, 1)], &[change(1_000_000 + 9 * period, 1)], period).is_empty());
    }

    #[test]
    fn the_offset_line_reports_the_median_and_the_spread() {
        let line = offset_line(&[-5_000, 3_000, 3_000, 10_000], 5, 40_000);
        assert!(line.contains("4 of 5 changes matched"), "{line}");
        assert!(line.contains("median +0.30 ms"), "{line}");
        assert!(line.contains("min -0.50 ms, max +1.00 ms"), "{line}");
        assert!(offset_line(&[], 3, 40_000).ends_with("none"));
    }
}
