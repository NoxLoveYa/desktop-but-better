use super::*;

const D1: &str = r"\\.\DISPLAY1";
const D2: &str = r"\\.\DISPLAY2";

#[test]
fn clicks_that_come_while_a_write_runs_are_coalesced_to_the_last_value_of_each_monitor() {
    let mut s = Slot::default();
    assert!(s.put(D1, true, 1), "the first click starts the worker");
    assert_eq!(
        s.take(),
        Some((vec![(D1.to_string(), true)], 1)),
        "the worker takes it and writes"
    );
    // Clicks during the write: one worker already runs, nobody starts another.
    assert!(!s.put(D1, false, 2));
    assert!(!s.put(D1, true, 3));
    assert!(!s.put(D2, true, 4));
    assert!(!s.put(D1, false, 5));
    assert_eq!(
        s.take(),
        Some((vec![(D1.to_string(), false), (D2.to_string(), true)], 5)),
        "the last value of each monitor is written, in one go"
    );
    assert_eq!(s.take(), None, "then the worker ends");
    assert!(s.put(D1, true, 6), "a click after that starts a new worker");
}

#[test]
fn a_click_is_pending_until_its_write_is_over() {
    assert!(pending(u64::MAX), "a click that was never written");
    assert!(!pending(0), "no click yet: nothing pending");
}
