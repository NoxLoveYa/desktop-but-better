use super::*;

#[test]
fn a_send_that_got_no_answer_is_no_state_and_an_error() {
    // The timeout of `SendMessageTimeoutW` reaches here as `None`; it must not read as "auto-hide off".
    assert_eq!(autohide_of(None), None);
    assert!(sent_ok(None).is_err());
}

#[test]
fn app_bar_messages_never_wait_on_a_host_without_a_limit() {
    // Explorer has a taskbar window: always a direct send with a timeout, whoever else hosts a tray.
    assert_eq!(app_bar_route(Some(1)), AppBarRoute::Direct(1));
    // Explorer has none: no answer, never `SHAppBarMessage` (it waits on a host without limit, or returns a 0 that
    // reads as "off" / "delivered").
    assert_eq!(app_bar_route(None), AppBarRoute::NoAnswer);
}

#[test]
fn a_route_without_explorer_gives_no_answer_that_reads_as_no_state_and_a_failed_send() {
    let route = app_bar_route(None);
    let answer = match route {
        AppBarRoute::NoAnswer => None,
        AppBarRoute::Direct(_) => Some(0),
    };
    assert_eq!(autohide_of(answer), None);
    assert!(sent_ok(answer).is_err());
}

#[test]
fn an_answer_gives_the_autohide_flag_and_a_successful_send() {
    assert_eq!(autohide_of(Some(0)), Some(false));
    assert_eq!(autohide_of(Some(ABS_AUTOHIDE as usize)), Some(true));
    assert_eq!(
        autohide_of(Some((ABS_AUTOHIDE | ABS_ALWAYSONTOP) as usize)),
        Some(true)
    );
    // `ABM_SETSTATE` answers TRUE or 0; neither is a failure of the send.
    assert!(sent_ok(Some(0)).is_ok() && sent_ok(Some(1)).is_ok());
}
