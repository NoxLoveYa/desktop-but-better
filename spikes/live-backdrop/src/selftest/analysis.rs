//! Pure analysis of what the frame watcher saw: decoding probe colours, pairing the changes
//! at probe A (outside the glass, the real screen) with those at probe B (inside the glass),
//! lag statistics, magenta counting and image difference. No Windows calls: unit-tested.

use crate::{
    stage::{palette, PALETTE_LEN},
    watch::WatchFrame,
};

/// Largest summed channel distance at which a probe pixel still counts as a palette colour.
const DECODE_TOLERANCE: i32 = 40;

/// Palette index of a probe pixel, if it is one.
pub fn decode(px: [u8; 3]) -> Option<u8> {
    (0..PALETTE_LEN)
        .map(|i| {
            let p = palette(i);
            let d: i32 = (0..3).map(|k| (i32::from(px[k]) - i32::from(p[k])).abs()).sum();
            (i, d)
        })
        .min_by_key(|&(_, d)| d)
        .filter(|&(_, d)| d <= DECODE_TOLERANCE)
        .map(|(i, _)| i as u8)
}

/// The probe colour of the purity test: solid magenta.
pub fn is_magenta(px: [u8; 3]) -> bool {
    px[0] > 240 && px[1] < 16 && px[2] > 240
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub time: i64,
    pub idx: u8,
}

/// The moments probe `probe` changed palette index. The first readable value is the starting
/// state, not a change; unreadable frames (a colour that is not in the palette) are skipped.
pub fn changes(frames: &[WatchFrame], probe: usize) -> Vec<Change> {
    let mut out = Vec::new();
    let mut current: Option<u8> = None;
    for f in frames {
        let Some(idx) = f.px.get(probe).copied().and_then(decode) else {
            continue;
        };
        match current {
            None => current = Some(idx),
            Some(c) if c != idx => {
                current = Some(idx);
                out.push(Change { time: f.time, idx });
            }
            _ => {}
        }
    }
    out
}

/// One change at A and what became of it at B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub idx: u8,
    pub t_a: i64,
    /// Time from A showing `idx` to B showing it, in 100 ns; `None` when B never did within
    /// the search window.
    pub lag: Option<i64>,
}

/// How many frame periods after A a change at B still counts as the same step (beyond that
/// the palette repeats and a match would be ambiguous; such a lag fails the test anyway).
const MATCH_WINDOW_FRAMES: i64 = 8;

/// For each change at A, the first change to the same index at B that is not earlier than
/// half a frame before it (timestamps jitter by less than that) and within the window.
pub fn match_samples(a: &[Change], b: &[Change], period_100ns: i64) -> Vec<Sample> {
    a.iter()
        .map(|ca| {
            let from = ca.time - period_100ns / 2;
            let to = ca.time + MATCH_WINDOW_FRAMES * period_100ns;
            let lag = b
                .iter()
                .find(|cb| cb.idx == ca.idx && cb.time >= from && cb.time <= to)
                .map(|cb| (cb.time - ca.time).max(0));
            Sample {
                idx: ca.idx,
                t_a: ca.time,
                lag,
            }
        })
        .collect()
}

/// Lag in whole compositor frames.
pub fn frames_of(lag_100ns: i64, period_100ns: i64) -> u32 {
    ((lag_100ns as f64) / (period_100ns as f64)).round().max(0.0) as u32
}

#[derive(Clone, Debug, PartialEq)]
pub struct LagStats {
    pub total: usize,
    pub matched: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub p50_frames: u32,
    pub p95_frames: u32,
    pub max_frames: u32,
}

/// Percentile `p` (0..=1) of a sorted slice, nearest-rank.
pub fn percentile<T: Copy + Default>(sorted: &[T], p: f64) -> T {
    if sorted.is_empty() {
        return T::default();
    }
    let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

pub fn summarise(samples: &[Sample], period_100ns: i64) -> LagStats {
    let mut lags: Vec<i64> = samples.iter().filter_map(|s| s.lag).collect();
    lags.sort_unstable();
    let mut frames: Vec<u32> = lags.iter().map(|&l| frames_of(l, period_100ns)).collect();
    frames.sort_unstable();
    let ms = |l: i64| l as f64 / 10_000.0;
    LagStats {
        total: samples.len(),
        matched: lags.len(),
        p50_ms: ms(percentile(&lags, 0.5)),
        p95_ms: ms(percentile(&lags, 0.95)),
        max_ms: ms(lags.last().copied().unwrap_or(0)),
        p50_frames: percentile(&frames, 0.5),
        p95_frames: percentile(&frames, 0.95),
        max_frames: frames.last().copied().unwrap_or(0),
    }
}

/// The acceptance rule of A3: every step must reach B, p95 at most 2 frames, max at most 3.
pub fn lag_passes(stats: &LagStats) -> bool {
    stats.total > 0 && stats.matched == stats.total && stats.p95_frames <= 2 && stats.max_frames <= 3
}

/// Compositor frames since B last changed, at time `at` (`since` is the start of the
/// observation: B is "stale" for that long if it never changed). Grows without bound for a
/// source that is not live.
pub fn stale_frames(b: &[Change], at: i64, since: i64, period_100ns: i64) -> u32 {
    let last = b
        .iter()
        .rev()
        .map(|c| c.time)
        .find(|&t| t <= at)
        .unwrap_or(since);
    frames_of((at - last).max(0), period_100ns)
}

/// How many frames showed magenta at probe `probe`, and how many frames there were.
pub fn magenta_frames(frames: &[WatchFrame], probe: usize) -> (usize, usize) {
    let seen = frames
        .iter()
        .filter(|f| f.px.get(probe).copied().is_some_and(is_magenta))
        .count();
    (seen, frames.len())
}

/// In how many frames probes `a` and `b` do not show the same palette colour, and how many
/// frames there were. A pixel that is no palette colour counts as different.
pub fn probe_mismatches(frames: &[WatchFrame], a: usize, b: usize) -> (usize, usize) {
    let bad = frames
        .iter()
        .filter(|f| {
            let get = |i: usize| f.px.get(i).copied().and_then(decode);
            let (pa, pb) = (get(a), get(b));
            pa.is_none() || pa != pb
        })
        .count();
    (bad, frames.len())
}

/// Pixels of a BGRA buffer that are solid magenta.
pub fn count_magenta(bgra: &[u8]) -> u64 {
    bgra.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| is_magenta([p[2], p[1], p[0]]))
        .count() as u64
}

/// What a BGRA frame holds, for the content gate: is it a picture or a fallback fill?
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStats {
    pub alpha_min: u8,
    pub alpha_mean: f64,
    pub luma_mean: f64,
    pub luma_std: f64,
    /// RGB of the first pixel; a uniform frame has this colour everywhere.
    pub first_rgb: [u8; 3],
}

/// Luma (BT.601, integer weights) mean and standard deviation, alpha minimum and mean.
pub fn frame_stats(bgra: &[u8]) -> FrameStats {
    let px = bgra.as_chunks::<4>().0;
    let n = px.len().max(1) as f64;
    let (mut a_min, mut a_sum, mut l_sum, mut l_sq) = (255u8, 0u64, 0u64, 0u64);
    for p in px {
        a_min = a_min.min(p[3]);
        a_sum += u64::from(p[3]);
        let l = (299 * u64::from(p[2]) + 587 * u64::from(p[1]) + 114 * u64::from(p[0])) / 1000;
        l_sum += l;
        l_sq += l * l;
    }
    let mean = l_sum as f64 / n;
    FrameStats {
        alpha_min: a_min,
        alpha_mean: a_sum as f64 / n,
        luma_mean: mean,
        luma_std: (l_sq as f64 / n - mean * mean).max(0.0).sqrt(),
        first_rgb: px.first().map_or([0; 3], |p| [p[2], p[1], p[0]]),
    }
}

/// The rectangle `(x0, y0, x1, y1)` (exclusive end) of a BGRA image of width `w`, copied out.
pub fn crop(bgra: &[u8], w: u32, rect: (u32, u32, u32, u32)) -> Vec<u8> {
    let (x0, y0, x1, y1) = rect;
    let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for y in y0..y1 {
        let start = (y * w + x0) as usize * 4;
        out.extend_from_slice(&bgra[start..start + (x1 - x0) as usize * 4]);
    }
    out
}

/// Fills everything outside `valid` (`x0, y0, x1, y1`, exclusive end, in buffer pixels) by
/// repeating the nearest valid pixel, the way the monitor readers treat the part of a region
/// that sticks out of the monitor.
pub fn fill_off_monitor(bgra: &mut [u8], w: u32, h: u32, valid: (u32, u32, u32, u32)) {
    let (x0, y0, x1, y1) = valid;
    if x1 <= x0 || y1 <= y0 || x1 > w || y1 > h {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    for y in 0..h {
        let sy = y.clamp(y0, y1 - 1);
        if sy != y {
            let (src, dst) = (sy * w * 4, y * w * 4);
            bgra.copy_within(src..src + w * 4, dst);
        }
        let row = &mut bgra[y * w * 4..][..w * 4];
        let left: [u8; 4] = row[x0 * 4..x0 * 4 + 4].try_into().unwrap_or_default();
        let right: [u8; 4] = row[(x1 - 1) * 4..x1 * 4].try_into().unwrap_or_default();
        for x in 0..x0 {
            row[x * 4..x * 4 + 4].copy_from_slice(&left);
        }
        for x in x1..w {
            row[x * 4..x * 4 + 4].copy_from_slice(&right);
        }
    }
}

/// PSNR in dB over the RGB channels and the largest single-channel difference of two BGRA
/// buffers of equal size. Identical buffers give `f64::INFINITY` and 0. Alpha is ignored
/// (captures may carry alpha 0).
pub fn psnr(a: &[u8], b: &[u8]) -> (f64, u8) {
    assert_eq!(a.len(), b.len(), "buffers differ in size");
    let (mut sum, mut n, mut max) = (0u64, 0u64, 0u8);
    for (pa, pb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            sum += u64::from(d) * u64::from(d);
            max = max.max(d);
            n += 1;
        }
    }
    if sum == 0 || n == 0 {
        return (f64::INFINITY, max);
    }
    let mse = sum as f64 / n as f64;
    (10.0 * (255.0f64 * 255.0 / mse).log10(), max)
}

/// Where two equal-size BGRA images of width `w` differ by more than `limit` in any RGB
/// channel: how many pixels, and the bounding box `(x0, y0, x1, y1)` (inclusive).
pub fn diff_area(a: &[u8], b: &[u8], w: u32, limit: u8) -> (u64, Option<(u32, u32, u32, u32)>) {
    let (mut count, mut bbox) = (0u64, None::<(u32, u32, u32, u32)>);
    for (i, (pa, pb)) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).enumerate() {
        if (0..3).any(|c| pa[c].abs_diff(pb[c]) > limit) {
            let (x, y) = (i as u32 % w, i as u32 / w);
            count += 1;
            bbox = Some(match bbox {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        }
    }
    (count, bbox)
}

/// True when two colours differ by more than `threshold` summed over the channels.
pub fn differs(a: [u8; 3], b: [u8; 3], threshold: i32) -> bool {
    (0..3)
        .map(|k| (i32::from(a[k]) - i32::from(b[k])).abs())
        .sum::<i32>()
        > threshold
}

/// First time at or after `after` at which the series differs from `baseline`.
pub fn first_differing(
    series: &[(i64, [u8; 3])],
    after: i64,
    baseline: [u8; 3],
    threshold: i32,
) -> Option<i64> {
    series
        .iter()
        .find(|(t, c)| *t >= after && differs(*c, baseline, threshold))
        .map(|(t, _)| *t)
}

/// First time at or after `after` at which the series is back at `baseline`.
pub fn first_back(
    series: &[(i64, [u8; 3])],
    after: i64,
    baseline: [u8; 3],
    threshold: i32,
) -> Option<i64> {
    series
        .iter()
        .find(|(t, c)| *t >= after && !differs(*c, baseline, threshold))
        .map(|(t, _)| *t)
}

/// The palette changes of a `(time, colour)` series, as `changes` does for watcher frames.
pub fn series_changes(series: &[(i64, [u8; 3])]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut current: Option<u8> = None;
    for &(time, rgb) in series {
        let Some(idx) = decode(rgb) else {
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

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: i64 = 166_667; // 60 Hz in 100 ns

    #[test]
    fn series_helpers_find_appearance_and_return() {
        let base = [10, 10, 10];
        let pop = [200, 200, 200];
        let s = [(0, base), (5, base), (10, pop), (15, pop), (20, base)];
        assert_eq!(first_differing(&s, 0, base, 30), Some(10));
        assert_eq!(first_differing(&s, 11, base, 30), Some(15));
        assert_eq!(first_back(&s, 10, base, 30), Some(20));
        assert_eq!(first_differing(&s, 21, base, 30), None);
        // A slight change below the threshold is not a difference.
        assert!(!differs([10, 10, 10], [12, 10, 10], 30));
        let p = [(0, palette(1)), (1, palette(1)), (2, palette(4)), (3, [0, 0, 0]), (4, palette(1))];
        let c = series_changes(&p);
        assert_eq!(c, vec![Change { time: 2, idx: 4 }, Change { time: 4, idx: 1 }]);
    }

    #[test]
    fn probe_mismatches_count_unreadable_and_different_frames() {
        let f = |a: [u8; 3], b: [u8; 3]| WatchFrame {
            time: 0,
            px: vec![a, b],
        };
        let (c0, c1) = (palette(0), palette(5));
        let frames = [f(c0, c0), f(c0, c1), f([0, 0, 0], [0, 0, 0]), f(c1, c1)];
        assert_eq!(probe_mismatches(&frames, 0, 1), (2, 4));
    }

    #[test]
    fn frame_stats_tell_a_picture_from_a_fill() {
        let flat: Vec<u8> = std::iter::repeat_n([10u8, 20, 30, 0], 64).flatten().collect();
        let s = frame_stats(&flat);
        assert_eq!((s.alpha_min, s.first_rgb), (0, [30, 20, 10]));
        assert!(s.luma_std < 0.01, "{s:?}");
        let busy: Vec<u8> = (0..64u32)
            .flat_map(|i| {
                let v = if i % 2 == 0 { 0u8 } else { 200 };
                [v, v, v, 255]
            })
            .collect();
        let s = frame_stats(&busy);
        assert!((s.luma_std - 100.0).abs() < 1.0, "{s:?}");
        assert_eq!(s.alpha_min, 255);
    }

    #[test]
    fn off_monitor_pixels_repeat_the_edge() {
        // 4x3, valid = columns 1..3, rows 1..2 (one row, two columns).
        let mut img: Vec<u8> = (0..12u8).flat_map(|i| [i, i, i, 255]).collect();
        fill_off_monitor(&mut img, 4, 3, (1, 1, 3, 2));
        let at = |x: usize, y: usize| img[(y * 4 + x) * 4];
        for y in 0..3 {
            assert_eq!([at(0, y), at(1, y), at(2, y), at(3, y)], [5, 5, 6, 6], "row {y}");
        }
        // A rectangle that is not inside the buffer changes nothing.
        let before = img.clone();
        fill_off_monitor(&mut img, 4, 3, (1, 1, 9, 2));
        assert_eq!(img, before);
    }

    #[test]
    fn diff_area_finds_the_box() {
        let a = vec![0u8; 5 * 4 * 4]; // 5x4
        let mut b = a.clone();
        assert_eq!(diff_area(&a, &b, 5, 8), (0, None));
        for (x, y) in [(1usize, 1usize), (3, 2)] {
            b[(y * 5 + x) * 4] = 50;
        }
        b[0] = 8; // within the limit
        assert_eq!(diff_area(&a, &b, 5, 8), (2, Some((1, 1, 3, 2))));
    }

    fn rgb(i: usize) -> [u8; 3] {
        palette(i)
    }

    /// Frames at A (probe 0) and B (probe 1): A steps through the palette every frame for
    /// `steps` frames; B shows what A showed `lag` frames earlier (`None`: B never moves).
    fn frames(steps: usize, lag: Option<usize>) -> Vec<WatchFrame> {
        (0..steps + 6)
            .map(|f| {
                let a = rgb(f.min(steps) % PALETTE_LEN);
                let b = match lag {
                    Some(l) => rgb(f.saturating_sub(l).min(steps) % PALETTE_LEN),
                    None => rgb(0),
                };
                WatchFrame {
                    time: f as i64 * PERIOD,
                    px: vec![a, b],
                }
            })
            .collect()
    }

    #[test]
    fn decode_roundtrips_and_rejects() {
        for i in 0..PALETTE_LEN {
            assert_eq!(decode(rgb(i)), Some(i as u8));
            let mut near = rgb(i);
            near[1] = near[1].saturating_add(6);
            assert_eq!(decode(near), Some(i as u8));
        }
        assert_eq!(decode([255, 0, 255]), None);
        assert_eq!(decode([0, 0, 0]), None);
        assert_eq!(decode([255, 255, 255]), None);
    }

    #[test]
    fn magenta_detection() {
        assert!(is_magenta([255, 0, 255]));
        assert!(!is_magenta([200, 0, 200]));
        assert!(!is_magenta([255, 255, 255]));
        for i in 0..PALETTE_LEN {
            assert!(!is_magenta(rgb(i)));
        }
        let bgra = [255, 0, 255, 255, 10, 20, 30, 255, 255, 0, 255, 0];
        assert_eq!(count_magenta(&bgra), 2);
    }

    #[test]
    fn first_reading_is_not_a_change() {
        let f = frames(5, Some(1));
        let a = changes(&f, 0);
        assert_eq!(a.len(), 5);
        assert_eq!(a[0].idx, 1);
        // Frames with an unreadable colour are skipped, not counted as a change.
        let mut g = f.clone();
        g[2].px[0] = [255, 0, 255];
        assert_eq!(changes(&g, 0).len(), 4);
    }

    #[test]
    fn live_source_lags_are_measured_in_frames() {
        for lag in 0..=3usize {
            let f = frames(12, Some(lag));
            let (a, b) = (changes(&f, 0), changes(&f, 1));
            let samples = match_samples(&a, &b, PERIOD);
            let stats = summarise(&samples, PERIOD);
            assert_eq!(stats.total, 12, "lag {lag}");
            assert_eq!(stats.matched, 12, "lag {lag}");
            assert_eq!(stats.max_frames, lag as u32);
            assert_eq!(stats.p95_frames, lag as u32);
            // 0 to 2 frames pass; 3 frames at every step is over the p95 limit.
            assert_eq!(lag_passes(&stats), lag <= 2, "lag {lag}");
        }
    }

    #[test]
    fn acceptance_rule_is_p95_2_and_max_3() {
        let ok = LagStats {
            total: 100,
            matched: 100,
            p50_ms: 16.0,
            p95_ms: 33.0,
            max_ms: 50.0,
            p50_frames: 1,
            p95_frames: 2,
            max_frames: 3,
        };
        assert!(lag_passes(&ok));
        assert!(!lag_passes(&LagStats {
            max_frames: 4,
            ..ok.clone()
        }));
        assert!(!lag_passes(&LagStats {
            p95_frames: 3,
            ..ok.clone()
        }));
        // A step that never reached B fails, whatever the others did.
        assert!(!lag_passes(&LagStats {
            matched: 99,
            ..ok.clone()
        }));
        assert!(!lag_passes(&LagStats {
            total: 0,
            matched: 0,
            ..ok
        }));
    }

    #[test]
    fn a_snapshot_never_reaches_b_and_goes_stale_without_bound() {
        let f = frames(12, None);
        let (a, b) = (changes(&f, 0), changes(&f, 1));
        assert!(b.is_empty());
        let samples = match_samples(&a, &b, PERIOD);
        assert!(samples.iter().all(|s| s.lag.is_none()));
        let stats = summarise(&samples, PERIOD);
        assert_eq!((stats.total, stats.matched), (12, 0));
        assert!(!lag_passes(&stats));
        // B never changed: it has been stale since the start of the observation, and the
        // count grows with the time.
        let early = stale_frames(&b, 10 * PERIOD, 0, PERIOD);
        let late = stale_frames(&b, 600 * PERIOD, 0, PERIOD);
        assert_eq!((early, late), (10, 600));
    }

    #[test]
    fn a_late_match_beyond_the_window_does_not_count() {
        let a = [Change { time: 0, idx: 4 }];
        let b = [Change {
            time: 9 * PERIOD,
            idx: 4,
        }];
        assert_eq!(match_samples(&a, &b, PERIOD)[0].lag, None);
        let b = [Change {
            time: 3 * PERIOD,
            idx: 4,
        }];
        assert_eq!(match_samples(&a, &b, PERIOD)[0].lag, Some(3 * PERIOD));
        // Timestamp jitter: B a hair before A still pairs (lag clamped to 0).
        let b = [Change {
            time: -PERIOD / 4,
            idx: 4,
        }];
        assert_eq!(match_samples(&a, &b, PERIOD)[0].lag, Some(0));
        // The wrong index never pairs.
        let b = [Change {
            time: PERIOD,
            idx: 5,
        }];
        assert_eq!(match_samples(&a, &b, PERIOD)[0].lag, None);
    }

    #[test]
    fn percentile_is_nearest_rank() {
        let v: Vec<u32> = (1..=20).collect();
        assert_eq!(percentile(&v, 0.95), 19);
        assert_eq!(percentile(&v, 0.5), 10);
        assert_eq!(percentile(&v, 1.0), 20);
        assert_eq!(percentile::<u32>(&[], 0.95), 0);
    }

    #[test]
    fn magenta_frames_counts_per_probe() {
        let mut f = frames(3, Some(0));
        f[1].px[1] = [255, 0, 255];
        f[2].px[1] = [255, 0, 255];
        assert_eq!(magenta_frames(&f, 1), (2, f.len()));
        assert_eq!(magenta_frames(&f, 0).0, 0);
    }

    #[test]
    fn psnr_of_equal_and_different_images() {
        let a = vec![10u8; 16 * 4];
        assert_eq!(psnr(&a, &a), (f64::INFINITY, 0));
        let mut b = a.clone();
        b[0] = 14; // one channel of one pixel, off by 4
        let (db, max) = psnr(&a, &b);
        assert_eq!(max, 4);
        // mse = 16 / 48; 10 log10(65025 / 0.3333) is about 52.9 dB.
        assert!((db - 52.9).abs() < 0.1, "{db}");
        // Alpha is ignored.
        let mut c = a.clone();
        c[3] = 200;
        assert_eq!(psnr(&a, &c), (f64::INFINITY, 0));
    }
}
