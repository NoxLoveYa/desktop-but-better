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
    let a_in_run: Vec<&Change> = at_a
        .iter()
        .filter(|c| c.time >= span.start && c.time <= span.end)
        .collect();
    let mirror_changes = series_changes(&in_span.iter().map(|s| (s.time, decode(s.rgb[0]))).collect::<Vec<_>>());
    rep.line(format!(
        "palette changes at A (real screen): {}; at B in the mirror series: {}; mirror frames per change at A: {:.2} (the compositor also runs for other windows, so its frame count can exceed the stage's steps)",
        a_in_run.len(),
        mirror_changes,
        in_span.len() as f64 / a_in_run.len().max(1) as f64
    ));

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

/// Number of times the decoded colour index changes along a series (unreadable entries skipped).
fn series_changes(series: &[(i64, Option<u8>)]) -> usize {
    let mut current = None;
    let mut n = 0;
    for &(_, idx) in series {
        let Some(idx) = idx else {
            continue;
        };
        match current {
            None => current = Some(idx),
            Some(c) if c != idx => {
                current = Some(idx);
                n += 1;
            }
            _ => {}
        }
    }
    n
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
}
