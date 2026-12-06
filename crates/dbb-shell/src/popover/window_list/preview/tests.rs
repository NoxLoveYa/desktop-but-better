use super::*;

#[test]
fn signals_round_trip_through_their_codes() {
    for s in [Signal::Entered, Signal::Left, Signal::Closed] {
        assert_eq!(Signal::from_code(s.code()), Some(s));
    }
    assert_eq!(Signal::from_code(0), None);
    assert_eq!(Signal::from_code(4), None);
}

#[test]
fn the_pointer_tracker_reports_only_changes() {
    let mut inside = Inside::default();
    assert_eq!(inside.moved(false), None, "a move outside before any enter");
    assert_eq!(inside.moved(true), Some(Signal::Entered));
    assert_eq!(inside.moved(true), None);
    assert_eq!(inside.moved(false), Some(Signal::Left));
    assert_eq!(inside.moved(false), None);
}

#[test]
fn the_dock_drops_the_signals_of_a_preview_that_was_replaced() {
    set_current(7);
    assert!(is_latest(7));
    // The preview that replaced it is made: the old one's entered, left and closed are not the state's.
    set_current(8);
    assert!(!is_latest(7), "replaced");
    assert!(is_latest(8));
    // Its own close is still its own while the message is on the way.
    assert!(take_current(8));
    assert!(
        is_latest(8),
        "the posted Closed of the latest preview counts"
    );
    assert!(!is_latest(0), "no number is no preview");
}

#[test]
fn only_the_current_preview_reports_its_close() {
    set_current(7);
    // A preview that was replaced (its number is not the current one) says nothing.
    assert!(!take_current(6));
    assert!(take_current(7));
    assert!(!take_current(7), "once");
    assert!(!take_current(0), "number 0 is no preview");
}
