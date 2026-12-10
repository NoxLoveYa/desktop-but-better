use super::*;

#[test]
fn console_and_multimedia_always_move() {
    for (console, comms) in [
        (Some("A"), Some("A")),
        (Some("A"), Some("B")),
        (None, None),
        (None, Some("B")),
    ] {
        let roles = roles_to_set(console, comms).list();
        assert_eq!(
            &roles[..2],
            &[eConsole, eMultimedia],
            "{console:?} {comms:?}"
        );
    }
}

#[test]
fn communications_follows_when_it_was_not_split() {
    let roles = roles_to_set(Some("headset"), Some("headset"));
    assert!(roles.communications);
    assert_eq!(roles.list(), [eConsole, eMultimedia, eCommunications]);
}

#[test]
fn communications_stays_when_the_user_split_it() {
    let roles = roles_to_set(Some("speakers"), Some("headset"));
    assert!(!roles.communications);
    assert_eq!(roles.list(), [eConsole, eMultimedia]);
    // Also when there is no console default but a communications one.
    assert!(!roles_to_set(None, Some("headset")).communications);
}

#[test]
fn a_missing_communications_default_is_filled() {
    assert!(roles_to_set(Some("speakers"), None).communications);
    assert!(roles_to_set(None, None).communications);
}
