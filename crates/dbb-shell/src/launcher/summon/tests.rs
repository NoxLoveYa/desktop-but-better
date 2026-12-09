use super::*;

#[test]
fn only_a_click_on_our_windows_or_a_pick_that_gives_the_foreground_keeps_the_bars() {
    use CloseReason::{Content, Dismissed};
    // The outside click that dismissed the panel: on a bar, or elsewhere (the game).
    assert!(keeps_bars(Dismissed, false, true));
    assert!(!keeps_bars(Dismissed, false, false));
    // A pick that opens an app, and Esc or a pick that does not.
    assert!(keeps_bars(Content, true, false));
    assert!(!keeps_bars(Content, false, false));
    // A button that happens to be down at an Esc close does not count, nor does a launch for a dismissal.
    assert!(!keeps_bars(Content, false, true));
    assert!(!keeps_bars(Dismissed, true, false));
}

#[test]
fn the_close_is_read_once_and_a_new_open_forgets_a_close_nobody_read() {
    assert_eq!(take_closed(), None);
    closed(true);
    assert_eq!(take_closed(), Some(true));
    assert_eq!(take_closed(), None, "once");
    closed(false);
    opened();
    assert_eq!(take_closed(), None);
}
