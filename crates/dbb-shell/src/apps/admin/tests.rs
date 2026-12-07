use super::*;

#[test]
fn a_handle_that_belongs_to_no_process_takes_the_normal_path() {
    // No window has this handle: no process, so nothing is elevated and nothing is queued for the helper.
    assert_eq!(elevated_pid(0x7fff_fff0), None);
    assert!(!minimize(0x7fff_fff0));
}

#[test]
fn the_helper_goes_beyond_the_restore_only_while_the_click_is_the_last_input() {
    use worker::escalation;
    let grace = crate::apps::pending::INPUT_GRACE_MS;
    // Allowed at the click, and the click (or older input) is still the last one.
    assert!(escalation(true, 5_000, Some(5_000)));
    assert!(escalation(true, 5_000, Some(4_000)));
    // The job waited for the worker and the pipe, and the user typed meanwhile: the helper only restores.
    assert!(!escalation(true, 5_000, Some(5_000 + grace + 1)));
    // The system does not say when the last input was: not entitled.
    assert!(!escalation(true, 5_000, None));
    // Never granted by a later check.
    assert!(!escalation(false, 5_000, Some(5_000)));
}

#[test]
fn a_window_of_our_own_process_takes_the_normal_path() {
    // Our own process is never above our own integrity level: the same path as before the helper existed.
    assert!(elevated_pid(0).is_none());
}
