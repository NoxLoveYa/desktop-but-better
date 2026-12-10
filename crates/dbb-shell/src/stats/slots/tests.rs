use dbb_win::stats::Costs;

use super::*;

const SEC: Duration = Duration::from_secs(1);

/// A sample `ago` before `now`.
fn at(now: Instant, ago: Duration, cpu: f32) -> Sample {
    Sample {
        at: now - ago,
        cpu: Some(cpu),
        ram_used: None,
        ram_total: None,
        gpu: None,
        gpu_temp_c: None,
        net_down: None,
        net_up: None,
        costs: Costs::default(),
    }
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The cpu each 1 s slot shows (oldest slot first), `None` for a gap.
fn cpus(history: &[Sample], now: Instant, count: usize, interval: Duration) -> Vec<Option<f32>> {
    slots(history, now, count, SEC, interval)
        .into_iter()
        .map(|s| s.and_then(|i| history[i].cpu))
        .collect()
}

#[test]
fn every_slot_takes_the_newest_sample_inside_it() {
    let now = Instant::now();
    // Newest first: two samples share the newest slot, the newer wins.
    let h = [
        at(now, ms(100), 3.0),
        at(now, ms(600), 2.0),
        at(now, ms(1500), 1.0),
    ];
    assert_eq!(cpus(&h, now, 3, SEC), [None, Some(1.0), Some(3.0)]);
}

#[test]
fn a_slot_without_a_sample_repeats_the_older_one_while_it_is_fresh() {
    let now = Instant::now();
    // The bar samples every 2 s: the 1 s slots between two samples repeat the older one.
    let h = [
        at(now, ms(500), 30.0),
        at(now, ms(2500), 20.0),
        at(now, ms(4500), 10.0),
    ];
    assert_eq!(
        cpus(&h, now, 6, 2 * SEC),
        [
            None,
            Some(10.0),
            Some(10.0),
            Some(20.0),
            Some(20.0),
            Some(30.0)
        ]
    );
}

#[test]
fn a_hold_ends_after_two_and_a_half_intervals() {
    let now = Instant::now();
    // One sample 10.5 s ago and a 2 s interval: its slot, then four slots that hold it, then gaps (sampling was off).
    let h = [at(now, ms(10_500), 40.0)];
    let got = cpus(&h, now, 12, 2 * SEC);
    assert_eq!(got[0], None, "nothing before the first sample");
    assert_eq!(got[1..6], [Some(40.0); 5]);
    assert_eq!(got[6..], [None; 6]);
}

#[test]
fn a_shorter_interval_gives_a_shorter_hold() {
    let now = Instant::now();
    let h = [at(now, ms(6400), 40.0)];
    // 1 s interval: its own slot and the two after it (2.5 s).
    let held = cpus(&h, now, 8, SEC).into_iter().flatten().count();
    assert_eq!(held, 3);
}

#[test]
fn old_and_future_samples_are_placed_safely() {
    let now = Instant::now();
    // Older than the window: ignored. A sample after `now` counts as the newest.
    let h = [
        Sample {
            at: now + SEC,
            ..at(now, Duration::ZERO, 9.0)
        },
        at(now, 100 * SEC, 1.0),
    ];
    assert_eq!(cpus(&h, now, 3, SEC), [None, None, Some(9.0)]);
}

#[test]
fn no_slots_no_history_and_a_zero_slot_are_empty() {
    let now = Instant::now();
    assert_eq!(slots(&[], now, 4, SEC, 2 * SEC), [None; 4]);
    assert!(slots(&[], now, 0, SEC, SEC).is_empty());
    let h = [at(now, Duration::ZERO, 1.0)];
    assert_eq!(slots(&h, now, 3, Duration::ZERO, SEC), [None; 3]);
}

#[test]
fn the_current_value_is_the_newest_fresh_one() {
    let now = Instant::now();
    let mut newest = at(now, ms(300), 0.0);
    newest.cpu = None;
    let h = [newest, at(now, ms(1300), 7.0), at(now, 30 * SEC, 5.0)];
    // The newest has no cpu (the first read after a pause): the one before it stands in.
    assert_eq!(current(&h, now, SEC, |s| s.cpu), Some(7.0));
    // Nothing older than 2.5 intervals is a current reading.
    assert_eq!(current(&h[2..], now, SEC, |s| s.cpu), None);
    assert_eq!(current(&[], now, SEC, |s: &Sample| s.cpu), None);
}
