//! The rhythm of the limit: even gaps whatever the error of the measured period and the jitter of the tick times, a
//! missed tick, a monitor slower than the clock.

use super::*;

/// The real tick period of a 279 Hz display, 100 ns (a float: the measured one is a whole number of units).
const REAL_279: f64 = UNITS_PER_SECOND / 279.0;

/// The tick period of a 279 Hz display, 100 ns.
const P279: i64 = 35_842;

/// A small deterministic generator (xorshift64*): a number in -1..1 per call.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let x = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        x as f64 / (1u64 << 52) as f64 - 1.0
    }
}

/// The ticks of `n` ticks of a `real` period clock, each moved by up to `jitter` of a period (the first one is not).
fn jittered(real: f64, n: usize, jitter: f64, seed: u64) -> Vec<i64> {
    let mut noise = Noise(seed);
    (0..n)
        .map(|k| {
            let wobble = if k == 0 { 0.0 } else { noise.next() * jitter };
            ((k as f64 + wobble) * real).round() as i64
        })
        .collect()
}

/// The indices of the ticks that draw, a run that goes on to the last tick; `period` is what the limit is told.
fn drawn(l: &mut FrameLimit, ticks: &[i64], period: i64) -> Vec<usize> {
    (0..ticks.len())
        .filter(|&k| l.should_draw(ticks[k], period, true))
        .collect()
}

fn limited(ratio: f32, hz: u32) -> FrameLimit {
    let mut l = FrameLimit::default();
    l.set(ratio, hz);
    l
}

#[test]
fn half_of_279_hz_draws_every_second_tick_with_a_wrong_period_and_jittery_ticks() {
    // 10 s. The estimate is off by up to 0.3 % (a few µs), the ticks by up to 3 % of a period, then 10 %.
    for (jitter, seed) in [(0.03, 1), (0.03, 7), (0.03, 99), (0.10, 5), (0.10, 1234)] {
        for estimate in [35_800, 35_842, 35_843, 35_900] {
            let ticks = jittered(REAL_279, 2790, jitter, seed);
            let got = drawn(&mut limited(0.5, 279), &ticks, estimate);
            let gaps: Vec<usize> = got.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(
                gaps.iter().all(|&g| g == 2),
                "jitter {jitter} seed {seed} estimate {estimate}: gaps {:?}",
                gaps.iter().filter(|&&g| g != 2).collect::<Vec<_>>()
            );
            // Per second (279 ticks): 139 or 140 frames.
            for s in 0..10 {
                let n = got.iter().filter(|&&k| k / 279 == s).count();
                assert!((139..=140).contains(&n), "second {s}: {n} draws");
            }
        }
    }
}

#[test]
fn a_quarter_and_three_quarters_keep_their_rhythm_with_jitter() {
    let ticks = jittered(REAL_279, 2790, 0.03, 42);
    let q = drawn(&mut limited(0.25, 279), &ticks, 35_850);
    assert!(q.windows(2).all(|w| w[1] - w[0] == 4), "a quarter");
    // Three quarters: 3 frames in 4 ticks, gaps of 1 or 2 ticks and never more.
    let t = drawn(&mut limited(0.75, 279), &ticks, 35_850);
    assert!(t.windows(2).all(|w| matches!(w[1] - w[0], 1 | 2)), "{t:?}");
    assert!((2092..=2094).contains(&t.len()), "{}", t.len());
}

#[test]
fn a_missed_tick_is_counted_and_the_late_frame_restarts_the_rhythm() {
    let mut l = limited(0.5, 279);
    // The clock never delivered tick 2.
    let ticks: Vec<i64> = [0, 1, 3, 4, 5, 6, 7, 8]
        .into_iter()
        .map(|k| k * P279)
        .collect();
    let got: Vec<i64> = drawn(&mut l, &ticks, P279)
        .into_iter()
        .map(|k| ticks[k] / P279)
        .collect();
    // Tick 3 draws (the frame of tick 2, late), then the plan goes on from it: two ticks later.
    assert_eq!(got, [0, 3, 5, 7]);
}

#[test]
fn a_60_hz_monitor_on_a_279_hz_clock_draws_about_60_frames_a_second() {
    // Ratio 1 of 60 Hz (the default at 60 Hz): one frame per refresh of its monitor, not one per tick of the clock.
    let ticks = jittered(REAL_279, 2790, 0.03, 3);
    let got = drawn(&mut limited(1.0, 60), &ticks, P279);
    assert!((599..=601).contains(&got.len()), "{}", got.len());
    // Evenly: 279 / 60 = 4.65 ticks, so the gaps are 4 or 5.
    assert!(got.windows(2).all(|w| matches!(w[1] - w[0], 4 | 5)));
}

#[test]
fn a_60_hz_monitor_on_its_own_clock_draws_every_tick() {
    let period = (UNITS_PER_SECOND / 60.0).round() as i64;
    let ticks = jittered(period as f64, 600, 0.03, 8);
    let got = drawn(&mut limited(1.0, 60), &ticks, period);
    assert_eq!(got.len(), 600);
}
