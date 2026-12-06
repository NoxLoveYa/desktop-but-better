use super::*;
use crate::dock::autohide::{HIDDEN, SHOWN};

fn at(t0: Instant, ms: u64) -> Instant {
    t0 + Duration::from_millis(ms)
}

#[test]
fn the_budget_is_spent_per_window_and_the_held_back_notes_are_counted_into_the_next_one() {
    let t0 = Instant::now();
    let mut l = Limit::default();
    for i in 0..MAX_LINES {
        assert_eq!(l.admit(at(t0, u64::from(i))), Some(0), "note {i}");
    }
    // The budget is used up: held back, not logged.
    assert_eq!(l.admit(at(t0, 100)), None);
    assert_eq!(l.admit(at(t0, 200)), None);
    // A new window: the next one is logged and says how many it follows.
    let later = at(t0, WINDOW.as_millis() as u64 + 1);
    assert_eq!(l.admit(later), Some(2));
    assert_eq!(l.admit(later), Some(0), "the count is taken once");
}

#[test]
fn the_reveal_reason_names_the_strongest_input() {
    let hidden = |over, held, cover| Machine::with(true, over, held, cover);
    assert_eq!(
        hidden(true, true, true).with_start(true).reveal_reason(),
        "Start is open on its monitor"
    );
    assert_eq!(
        hidden(true, true, true).reveal_reason(),
        "the cursor is on the trigger or the dock"
    );
    assert_eq!(
        hidden(false, true, true).reveal_reason(),
        "a hold (a drag, a menu or a hover preview)"
    );
    assert_eq!(
        hidden(false, false, false).reveal_reason(),
        "nothing covers it (the cover ended)"
    );
}

#[test]
fn the_reasons_are_those_of_the_machines_own_transitions() {
    // The trigger: the reason read right after the step is the cursor.
    let mut m = Machine::new(true);
    assert_eq!(m.over(true).slide, Some(SHOWN));
    assert_eq!(
        m.reveal_reason(),
        "the cursor is on the trigger or the dock"
    );
    // Start.
    let mut m = Machine::new(true);
    assert_eq!(m.start_open(true).slide, Some(SHOWN));
    assert_eq!(m.reveal_reason(), "Start is open on its monitor");
    // Hiding: covered, nothing holds it, the leave time ran out.
    let mut m = Machine::with(false, false, false, true);
    m.settle();
    assert_eq!(m.timer().slide, Some(HIDDEN));
    assert_eq!(
        m.hide_reason(),
        "the front window covers it and nothing holds it (the leave time ran out)"
    );
}

#[test]
fn a_hidden_dock_that_a_request_left_hidden_describes_every_input() {
    let m = Machine::with(true, false, false, true).with_start(true);
    let d = m.describe();
    for part in [
        "phase Hidden",
        "cursor false",
        "held false",
        "Start true",
        "cover true",
    ] {
        assert!(d.contains(part), "{part} in {d}");
    }
}

#[test]
fn a_trigger_is_covered_when_the_cursor_finds_another_window_at_its_place() {
    assert!(!trigger_covered(0x10, 0x10), "the trigger itself");
    assert!(
        !trigger_covered(0, 0x10),
        "no window there: nothing to raise over"
    );
    assert!(trigger_covered(0x22, 0x10), "another window lies over it");
}
