use super::*;

#[test]
fn with_the_popover_open_every_outside_change_asks_for_a_read() {
    for last in [MUTE_UNSEEN, mute_code(false), mute_code(true)] {
        for muted in [false, true] {
            assert!(needs_read(false, true, last, muted), "{last} {muted}");
        }
    }
}

#[test]
fn our_own_echo_never_asks_for_a_read() {
    for want in [false, true] {
        for last in [MUTE_UNSEEN, mute_code(false), mute_code(true)] {
            for muted in [false, true] {
                assert!(
                    !needs_read(true, want, last, muted),
                    "{want} {last} {muted}"
                );
            }
        }
    }
}

#[test]
fn while_nobody_wants_the_level_an_unchanged_mute_is_skipped() {
    // An AGC step: the level moved, the mute flag is what it was.
    assert!(!needs_read(false, false, mute_code(false), false));
    assert!(!needs_read(false, false, mute_code(true), true));
}

#[test]
fn while_nobody_wants_the_level_a_changed_or_unseen_mute_asks_for_a_read() {
    assert!(needs_read(false, false, mute_code(false), true));
    assert!(needs_read(false, false, mute_code(true), false));
    assert!(
        needs_read(false, false, MUTE_UNSEEN, false),
        "the first one"
    );
    assert!(needs_read(false, false, MUTE_UNSEEN, true), "the first one");
}

#[test]
fn the_mute_codes_differ_from_unseen() {
    assert_ne!(mute_code(false), MUTE_UNSEEN);
    assert_ne!(mute_code(true), MUTE_UNSEEN);
    assert_ne!(mute_code(false), mute_code(true));
}

#[test]
fn a_disconnect_tells_the_worker_which_session_went() {
    use windows::Win32::Media::Audio::{DisconnectReasonDeviceRemoval, IAudioSessionEvents};

    let (jobs, rx) = std::sync::mpsc::channel();
    let events: IAudioSessionEvents = SessionEvents {
        jobs,
        key: "device#session-1".into(),
    }
    .into();
    // SAFETY: an in-process call on our own object; it only sends a job.
    unsafe { events.OnSessionDisconnected(DisconnectReasonDeviceRemoval) }.unwrap();
    assert!(matches!(rx.try_recv(), Ok(Job::Disconnected(k)) if k == "device#session-1"));
}
