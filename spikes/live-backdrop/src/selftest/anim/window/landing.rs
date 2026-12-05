//! LC2 of the latency calibration (docs/live-backdrop.md, "Run-time latency calibration"): what the
//! landing probe saw during the animation test, and what DWM's own timing said at each animation start.
//!
//! The tracker's probe records, for every tick of an animation, the compositor tick (`tick_at`), when its
//! update calls returned (`posted_at`) and the landing: the time of the first mirror frame at or after
//! `posted_at` minus `tick_at`, if the capture delivered one. The test turns the trace on for its recorded
//! events and pools it per (kind, event); `lines` prints it. Nothing here changes what the mirror does.

use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO},
    System::Performance::QueryPerformanceFrequency,
};

use dbb_win::backdrop::anim::{latency::LatencyConfig, probe::LandingRecord};

const MS: f64 = 10_000.0;

/// `DwmGetCompositionTimingInfo(NULL, ...)` read right before an animation's Win32 call (`hwnd` must be
/// NULL since Windows 8.1): DWM's own view of its frame cycle, for diagnosis only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DwmSnapshot {
    /// `qpcRefreshPeriod` in ms.
    pub refresh_period_ms: f64,
    /// `qpcVBlank - qpcCompose` in ms: how far the last compose was from the last vertical blank.
    pub vblank_minus_compose_ms: f64,
    /// `cFramesPending`.
    pub frames_pending: u64,
}

/// The snapshot now, `None` when the call fails.
pub fn dwm_snapshot() -> Option<DwmSnapshot> {
    let mut freq = 0i64;
    // SAFETY: `freq` is a live local the call writes into.
    unsafe { QueryPerformanceFrequency(&mut freq) }.ok()?;
    if freq <= 0 {
        return None;
    }
    let mut info = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    // SAFETY: `info` is a live local with `cbSize` set; the window handle must be NULL.
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }.ok()?;
    let ms = |qpc: i64| qpc as f64 * 1000.0 / freq as f64;
    Some(DwmSnapshot {
        refresh_period_ms: ms(info.qpcRefreshPeriod as i64),
        vblank_minus_compose_ms: ms(info.qpcVBlank as i64 - info.qpcCompose as i64),
        frames_pending: info.cFramesPending,
    })
}

/// What one recorded event gave.
pub struct EventLanding {
    /// The probe's records of the event's ticks.
    pub records: Vec<LandingRecord>,
    /// The tracker's estimate after the event (100 ns).
    pub estimate: Option<i64>,
    /// DWM's timing just before the call.
    pub dwm: Option<DwmSnapshot>,
    /// Clock ticks from the compositor clock and from the timeout fallback during the event.
    pub clock_ticks: u64,
    pub fallback_ticks: u64,
}

/// The events of one (kind, event) pooled over its runs.
#[derive(Default)]
pub struct LandingPool {
    runs: usize,
    records: Vec<LandingRecord>,
    estimates: Vec<i64>,
    dwm: Vec<DwmSnapshot>,
    clock_ticks: u64,
    fallback_ticks: u64,
    /// Gaps between the ticks of a burst, 100 ns.
    tick_gaps: Vec<i64>,
}

impl LandingPool {
    pub fn add(&mut self, e: &EventLanding) {
        self.runs += 1;
        self.tick_gaps.extend(e.records.windows(2).map(|w| w[1].tick_at - w[0].tick_at));
        self.records.extend(e.records.iter().copied());
        self.estimates.extend(e.estimate);
        self.dwm.extend(e.dwm);
        self.clock_ticks += e.clock_ticks;
        self.fallback_ticks += e.fallback_ticks;
    }
}

/// The value at quantile `q` (0..=1) of a sorted slice, linearly interpolated.
pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    match sorted.len() {
        0 => f64::NAN,
        1 => sorted[0],
        n => {
            let at = q.clamp(0.0, 1.0) * (n - 1) as f64;
            let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
            sorted[lo] + (sorted[hi] - sorted[lo]) * (at - lo as f64)
        }
    }
}

/// `(p10, median, p90)` of `values`, `None` when there are none.
pub fn spread(values: &[f64]) -> Option<(f64, f64, f64)> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    Some((percentile(&v, 0.1), percentile(&v, 0.5), percentile(&v, 0.9)))
}

/// `12.3 ms (2.95 frames)`.
fn ms_frames(ms: f64, frame_ms: f64) -> String {
    format!("{ms:.2} ms ({:.2} frames)", ms / frame_ms)
}

/// `median a ms (b frames), p10..p90 c..d ms (e..f frames)`.
fn spread_text(values_ms: &[f64], frame_ms: f64) -> String {
    match spread(values_ms) {
        Some((lo, mid, hi)) => format!(
            "median {}, p10..p90 {lo:.2}..{hi:.2} ms ({:.2}..{:.2} frames)",
            ms_frames(mid, frame_ms),
            lo / frame_ms,
            hi / frame_ms
        ),
        None => "no samples".to_string(),
    }
}

/// The lines of a (kind, event): landing samples (all, and the ones the estimator would take), d3, the ticks
/// without a sample, the clock's tick interval, the estimate after each run and DWM's timing at the starts.
pub fn lines(pool: &LandingPool, frame_ms: f64) -> Vec<String> {
    if pool.records.is_empty() {
        return vec!["    landing probe: no tick recorded (the tracker played nothing)".to_string()];
    }
    let total = pool.records.len();
    let landings: Vec<f64> = pool.records.iter().filter_map(|r| r.landing).map(|l| l as f64 / MS).collect();
    let none = total - landings.len();
    let (lo, hi) = LatencyConfig::default().range_frames;
    let in_range: Vec<f64> = landings.iter().copied().filter(|&l| l >= lo * frame_ms && l <= hi * frame_ms).collect();
    let d3: Vec<f64> = pool.records.iter().map(|r| (r.posted_at - r.tick_at) as f64 / MS).collect();
    let gaps: Vec<f64> =
        pool.tick_gaps.iter().filter(|&&g| g > 0 && (g as f64 / MS) < 6.0 * frame_ms.max(10.0)).map(|&g| g as f64 / MS).collect();
    let mut out = vec![
        format!(
            "    landing probe (compositor tick to the mirror frame the update landed in): {total} ticks over {} runs, {none} without a sample ({:.0} %)",
            pool.runs,
            100.0 * none as f64 / total as f64
        ),
        format!("    landing, every sample ({}): {}", landings.len(), spread_text(&landings, frame_ms)),
        format!(
            "    landing, in range {lo}..{hi} frames (what the estimator takes) ({} of {}): {}",
            in_range.len(),
            landings.len(),
            spread_text(&in_range, frame_ms)
        ),
        format!("    d3 (update calls returned, after the tick): {}", spread_text(&d3, frame_ms)),
        format!(
            "    clock tick interval: {}; {} ticks from the compositor clock, {} from the timeout fallback",
            spread_text(&gaps, frame_ms),
            pool.clock_ticks,
            pool.fallback_ticks
        ),
    ];
    if !pool.estimates.is_empty() {
        let est: Vec<f64> = pool.estimates.iter().map(|&e| e as f64 / MS).collect();
        out.push(format!("    estimate after each run (the next burst's lead would use it): {}", spread_text(&est, frame_ms)));
    }
    if pool.dwm.is_empty() {
        out.push("    DwmGetCompositionTimingInfo: no snapshot".to_string());
    } else {
        let col = |f: fn(&DwmSnapshot) -> f64| pool.dwm.iter().map(f).collect::<Vec<f64>>();
        let period = spread(&col(|d| d.refresh_period_ms)).map(|s| s.1).unwrap_or(f64::NAN);
        let pending = col(|d| d.frames_pending as f64);
        let pending = spread(&pending).map(|s| s.1).unwrap_or(f64::NAN);
        let (pmin, pmax) = pool
            .dwm
            .iter()
            .fold((u64::MAX, 0), |(lo, hi), d| (lo.min(d.frames_pending), hi.max(d.frames_pending)));
        out.push(format!(
            "    DwmGetCompositionTimingInfo at {} animation starts: qpcRefreshPeriod median {period:.3} ms ({:.1} Hz); qpcVBlank - qpcCompose {}; cFramesPending min/median/max {pmin}/{pending:.0}/{pmax}",
            pool.dwm.len(),
            1000.0 / period,
            spread_text(&col(|d| d.vblank_minus_compose_ms), frame_ms),
        ));
    }
    out
}

/// The clock's tick counters: ticks from the compositor clock, ticks from the timeout fallback.
pub fn counters(clock: &dbb_win::backdrop::anim::clock::ClockShared) -> (u64, u64) {
    (clock.clock_ticks.load(Relaxed), clock.fallback_ticks.load(Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tick_ms: f64, post_ms: f64, landing_ms: Option<f64>) -> LandingRecord {
        LandingRecord {
            tick_at: (tick_ms * MS) as i64,
            posted_at: (post_ms * MS) as i64,
            landing: landing_ms.map(|l| (l * MS) as i64),
        }
    }

    #[test]
    fn percentiles_interpolate_and_empty_is_none() {
        assert_eq!(spread(&[]), None);
        assert_eq!(spread(&[5.0]), Some((5.0, 5.0, 5.0)));
        let (lo, mid, hi) = spread(&[10.0, 0.0, 20.0, 30.0, 40.0]).unwrap();
        assert!((lo - 4.0).abs() < 1e-9 && (mid - 20.0).abs() < 1e-9 && (hi - 36.0).abs() < 1e-9, "{lo} {mid} {hi}");
        assert!(percentile(&[], 0.5).is_nan());
    }

    #[test]
    fn the_lines_count_ticks_without_a_sample_and_split_the_range() {
        let frame = 4.0;
        let mut pool = LandingPool::default();
        pool.add(&EventLanding {
            records: vec![
                record(100.0, 102.0, Some(9.0)),
                record(116.7, 118.7, Some(10.0)),
                record(133.4, 135.4, None),
                // 30 ms is 7.5 frames: out of the estimator's range.
                record(150.1, 152.1, Some(30.0)),
            ],
            estimate: Some(95_000),
            dwm: Some(DwmSnapshot { refresh_period_ms: 4.1667, vblank_minus_compose_ms: 1.5, frames_pending: 1 }),
            clock_ticks: 4,
            fallback_ticks: 0,
        });
        let text = lines(&pool, frame).join("\n");
        assert!(text.contains("4 ticks over 1 runs, 1 without a sample (25 %)"), "{text}");
        assert!(text.contains("every sample (3)"), "{text}");
        assert!(text.contains("(2 of 3)"), "{text}");
        assert!(text.contains("d3 (update calls returned, after the tick): median 2.00 ms"), "{text}");
        assert!(text.contains("clock tick interval: median 16.70 ms"), "{text}");
        assert!(text.contains("estimate after each run"), "{text}");
        assert!(text.contains("cFramesPending min/median/max 1/1/1"), "{text}");
        assert!(text.contains("4.167 ms (240.0 Hz)"), "{text}");
    }

    #[test]
    fn an_event_with_no_record_says_so() {
        let text = lines(&LandingPool::default(), 4.0);
        assert_eq!(text.len(), 1);
        assert!(text[0].contains("no tick recorded"));
    }

    #[test]
    fn the_gap_between_two_runs_is_not_a_tick_interval() {
        let mut pool = LandingPool::default();
        for run in 0..2 {
            // Two runs of the same event, a second apart: gaps are taken inside a run only.
            let base = run as f64 * 1000.0;
            pool.add(&EventLanding {
                records: (0..3).map(|i| record(base + 16.7 * f64::from(i), base + 16.7 * f64::from(i) + 2.0, Some(8.0))).collect(),
                estimate: None,
                dwm: None,
                clock_ticks: 3,
                fallback_ticks: 0,
            });
        }
        let text = lines(&pool, 4.0).join("\n");
        assert!(text.contains("clock tick interval: median 16.70 ms"), "{text}");
        assert!(text.contains("p10..p90 16.70..16.70 ms"), "{text}");
        assert!(text.contains("no snapshot"), "{text}");
    }

    #[test]
    fn dwm_reports_a_refresh_period_on_this_desktop() {
        // Reads a counter and DWM's timing; opens nothing.
        let s = dwm_snapshot().expect("DwmGetCompositionTimingInfo");
        assert!(s.refresh_period_ms > 1.0 && s.refresh_period_ms < 100.0, "{s:?}");
    }
}
