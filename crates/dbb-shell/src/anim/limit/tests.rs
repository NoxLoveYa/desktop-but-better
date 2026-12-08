use super::*;

/// The tick period of a 279 Hz display, 100 ns.
const P279: i64 = 35_842;

/// The times of `n` ticks of a `hz` display, 100 ns, the first at 0.
fn ticks(hz: f64, n: usize) -> Vec<i64> {
    (0..n)
        .map(|k| (k as f64 * UNITS_PER_SECOND / hz).round() as i64)
        .collect()
}

/// Which of the ticks draw (every tick but the last is mid-run).
fn drawn(limit: &mut FrameLimit, ticks: &[i64], period: i64) -> Vec<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|&(_, &t)| limit.should_draw(t, period, true))
        .map(|(i, _)| i)
        .collect()
}

/// `ratio` of a display that reports `hz`.
fn limited(ratio: f32, hz: u32) -> FrameLimit {
    let mut l = FrameLimit::default();
    l.set(ratio, hz);
    l
}

/// The tick period of a `hz` display, 100 ns.
fn period_of(hz: f64) -> i64 {
    (UNITS_PER_SECOND / hz).round() as i64
}

#[test]
fn no_limit_draws_every_tick() {
    let mut l = FrameLimit::default();
    assert!(l.is_off());
    let t = ticks(279.0, 50);
    assert_eq!(drawn(&mut l, &t, P279).len(), 50);
    for (bad, hz) in [
        (0.0, 279),
        (-3.0, 279),
        (f32::NAN, 279),
        (f32::INFINITY, 279),
        (0.5, 0),
    ] {
        let mut l = limited(0.5, 60);
        assert!(!l.is_off());
        l.set(bad, hz);
        assert!(l.is_off(), "{bad} {hz}");
        assert_eq!(drawn(&mut l, &t, P279).len(), 50, "{bad} {hz}");
    }
}

#[test]
fn a_ratio_of_one_is_one_frame_per_refresh_not_no_limit() {
    // On the monitor's own clock that is every tick; a ratio above 1 is 1.
    for ratio in [1.0, 1.5] {
        let mut l = limited(ratio, 279);
        assert!(!l.is_off(), "{ratio}");
        assert_eq!(drawn(&mut l, &ticks(279.0, 50), P279).len(), 50, "{ratio}");
    }
    // On a clock faster than the monitor (a 60 Hz monitor, a 279 Hz compositor) it is the monitor's rate.
    let mut l = limited(1.0, 60);
    let n = drawn(&mut l, &ticks(279.0, 2790), P279).len();
    assert!((599..=601).contains(&n), "{n}");
}

#[test]
fn half_of_279_draws_every_second_tick() {
    let mut l = limited(0.5, 279);
    let got = drawn(&mut l, &ticks(279.0, 400), P279);
    assert_eq!(got, (0..400).step_by(2).collect::<Vec<_>>());
}

#[test]
fn a_quarter_of_279_draws_every_fourth_tick() {
    let mut l = limited(0.25, 279);
    let got = drawn(&mut l, &ticks(279.0, 400), P279);
    assert_eq!(got, (0..400).step_by(4).collect::<Vec<_>>());
}

#[test]
fn a_display_that_ticks_a_little_faster_than_it_reports_keeps_an_even_rhythm() {
    // 59.94 Hz reported as 59, 280 Hz as 279: the plan follows the measured period, so no frame waits a tick more.
    for (ratio, step, reported, real) in [
        (0.5, 2, 59, 59.94),
        (0.25, 4, 279, 280.0),
        (0.5, 2, 279, 280.0),
        (0.25, 4, 59, 59.94),
    ] {
        let mut l = limited(ratio, reported);
        let got = drawn(&mut l, &ticks(real, 6000), period_of(real));
        assert_eq!(
            got,
            (0..6000).step_by(step).collect::<Vec<_>>(),
            "{ratio} of {reported} Hz reported, {real} Hz real"
        );
    }
}

#[test]
fn a_clock_far_from_the_refresh_rate_keeps_ratio_times_refresh() {
    // 270 ticks a second on a 240 Hz monitor: half of 240 is 120 frames a second, not 135.
    let mut l = limited(0.5, 240);
    let n = drawn(&mut l, &ticks(270.0, 2700), period_of(270.0)).len();
    assert!((1199..=1201).contains(&n), "{n}");
}

#[test]
fn a_ratio_that_is_not_a_divisor_averages_out() {
    // Three quarters of 279 Hz: 3 frames in every 4 ticks, whichever ticks they are.
    let mut l = limited(0.75, 279);
    let n = drawn(&mut l, &ticks(279.0, 400), P279).len();
    assert!((299..=301).contains(&n), "{n}");
}

#[test]
fn jitter_of_a_quarter_tick_does_not_move_a_frame() {
    let jitter = [0.0, 0.25, -0.25, 0.1];
    let t: Vec<i64> = ticks(279.0, 400)
        .into_iter()
        .enumerate()
        .map(|(k, t)| t + (jitter[k % 4] * P279 as f64).round() as i64)
        .collect();
    let mut l = limited(0.5, 279);
    let got = drawn(&mut l, &t, P279);
    assert_eq!(got, (0..400).step_by(2).collect::<Vec<_>>());
}

#[test]
fn a_tick_half_way_to_the_next_frame_does_not_draw() {
    let mut l = limited(0.5, 279);
    assert!(l.should_draw(0, P279, true));
    assert!(
        !l.should_draw(P279, P279, true),
        "one tick after: too early"
    );
    assert!(l.should_draw(2 * P279, P279, true));
}

#[test]
fn without_a_known_period_a_tick_must_be_on_time() {
    let interval = (UNITS_PER_SECOND / 100.0) as i64;
    let mut l = limited(0.5, 200);
    assert!(l.should_draw(0, 0, true));
    assert!(!l.should_draw(interval - 1, 0, true));
    assert!(l.should_draw(interval, 0, true));
}

#[test]
fn the_last_frame_of_a_run_is_always_drawn() {
    let mut l = limited(0.25, 279);
    let t = ticks(279.0, 3);
    assert!(l.should_draw(t[0], P279, true));
    assert!(!l.should_draw(t[1], P279, true));
    // Tick 2 is not due (every fourth), but it ends the run.
    assert!(l.should_draw(t[2], P279, false));
    // Another run starts later, at once: the plan began again at the last frame, not at the old one.
    let later = t[2] + 10 * P279;
    assert!(l.should_draw(later, P279, true));
}

/// The ticks that draw during a run that ends at tick `end` (the tick that ends it is the last one, `running` false).
fn run_to(limit: &mut FrameLimit, end: usize) -> Vec<usize> {
    ticks(279.0, end + 1)
        .into_iter()
        .enumerate()
        .filter(|&(k, now)| limit.should_draw(now, P279, k < end))
        .map(|(k, _)| k)
        .collect()
}

#[test]
fn a_200_ms_run_at_half_the_rate_draws_every_second_tick_and_the_ending_one() {
    // 200 ms is 55.8 ticks of 279 Hz: the run ends at tick 56, which is on the plan.
    let got = run_to(&mut limited(0.5, 279), 56);
    assert_eq!(got, (0..=56).step_by(2).collect::<Vec<_>>());
    assert_eq!(got.len(), 29);
}

#[test]
fn an_ending_tick_that_is_not_on_the_plan_draws_as_well() {
    let got = run_to(&mut limited(0.5, 279), 57);
    assert_eq!(*got.last().unwrap(), 57, "the run ends on a drawn frame");
    assert_eq!(got.len(), 30);
    // The same at a quarter: tick 6 is not due (0, 4, 8), but it ends the run.
    assert_eq!(run_to(&mut limited(0.25, 279), 6), [0, 4, 6]);
}

#[test]
fn the_last_frame_draws_with_no_limit_and_after_a_rest() {
    let mut off = FrameLimit::default();
    assert!(off.should_draw(0, P279, false));
    let mut l = limited(0.5, 120);
    assert!(l.should_draw(1_000_000_000, P279, false), "after a rest");
}

#[test]
fn a_run_that_starts_after_a_rest_draws_its_first_tick() {
    let mut l = limited(0.5, 279);
    let t0 = 5_000_000_000;
    assert!(l.should_draw(t0, P279, true));
    assert!(!l.should_draw(t0 + P279, P279, true));
    assert!(l.should_draw(t0 + 2 * P279, P279, true));
}

#[test]
fn a_stall_gives_one_frame_not_a_burst() {
    let mut l = limited(0.5, 279);
    let t = ticks(279.0, 10);
    assert_eq!(drawn(&mut l, &t, P279), [0, 2, 4, 6, 8]);
    // The UI thread was blocked for 30 ticks: the next tick draws once, and the plan goes on from it.
    let after = t[9] + 30 * P279;
    assert!(l.should_draw(after, P279, true));
    assert!(!l.should_draw(after + P279, P279, true));
    assert!(l.should_draw(after + 2 * P279, P279, true));
}

#[test]
fn a_change_of_the_rate_keeps_the_plan() {
    let mut l = limited(0.5, 279);
    let t = ticks(279.0, 20);
    assert_eq!(drawn(&mut l, &t[..6], P279), [0, 2, 4]);
    l.set(0.25, 279);
    let rest: Vec<usize> = t[6..]
        .iter()
        .enumerate()
        .filter(|&(_, &x)| l.should_draw(x, P279, true))
        .map(|(i, _)| i + 6)
        .collect();
    // The credit kept (half a frame after tick 5) grows by a quarter a tick from tick 6: due at 7, then every fourth.
    assert_eq!(rest, [7, 11, 15, 19]);
}

#[test]
fn monitors_of_different_ratios_share_one_clock() {
    // One frame clock at 279 Hz; each monitor's windows have their own limit.
    let mut half_279 = limited(0.5, 279);
    let mut off_144 = FrameLimit::default();
    let mut half_144 = limited(0.5, 144);
    let t = ticks(279.0, 1000);
    let (mut a, mut b, mut c) = (0, 0, 0);
    for &now in &t {
        a += usize::from(half_279.should_draw(now, P279, true));
        b += usize::from(off_144.should_draw(now, P279, true));
        c += usize::from(half_144.should_draw(now, P279, true));
    }
    assert_eq!(a, 500, "every second tick");
    assert_eq!(b, 1000, "no limit: every tick");
    // 72 frames a second over 1000 / 279 seconds.
    assert!((256..=260).contains(&c), "{c}");
}
