use super::*;

#[test]
fn only_a_click_on_our_windows_or_a_pick_that_gives_the_foreground_keeps_the_bars() {
    use CloseReason::{Away, Content, Dismissed};
    // The outside click that dismissed the panel: on a bar, or elsewhere (the game).
    assert!(keeps_bars(Dismissed, false, true));
    assert!(!keeps_bars(Dismissed, false, false));
    // The activation that went to another program closes the same way.
    assert!(keeps_bars(Away, false, true));
    assert!(!keeps_bars(Away, false, false));
    // A pick that opens an app, and Esc or a pick that does not.
    assert!(keeps_bars(Content, true, false));
    assert!(!keeps_bars(Content, false, false));
    // A button that happens to be down at an Esc close does not count.
    assert!(!keeps_bars(Content, false, true));
    // A pick that gave the foreground to an app keeps them even when the close came as a dismissal (the app took the
    // focus during the close run).
    assert!(keeps_bars(Dismissed, true, false));
    assert!(keeps_bars(Dismissed, true, true));
}

#[test]
fn the_panels_move_is_read_once_and_a_new_open_forgets_one_nobody_read() {
    assert_eq!(take_moved(), None);
    moved((3000, 700));
    moved((4000, 600));
    assert_eq!(take_moved(), Some((4000, 600)), "the last monitor");
    assert_eq!(take_moved(), None, "once");
    moved((3000, 700));
    opened();
    assert_eq!(take_moved(), None);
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
