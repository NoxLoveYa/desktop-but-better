use super::*;

fn file(pid: u32, created: u64, restore: bool) -> String {
    state::serialize(&StateFile {
        pid,
        pid_created: created,
        restore_autohide: restore,
    })
}

#[test]
fn shared_is_unarmed_until_the_first_state_file() {
    let s = Shared::new();
    assert_eq!(s.restore_autohide(), None);
    s.arm(false);
    assert_eq!(s.restore_autohide(), Some(false));
    s.arm(true); // an adoption
    assert_eq!(s.restore_autohide(), Some(true));
    assert!(!s.watchdog_alive());
    s.set_watchdog_alive(true);
    assert!(s.watchdog_alive());
    assert_eq!(s.hwnd(), 0);
    s.set_hwnd(0x1234);
    assert_eq!(s.hwnd(), 0x1234);
}

#[test]
fn only_one_restore_path_wins() {
    let s = Shared::new();
    assert!(s.claim_restore());
    assert!(!s.claim_restore());
    assert!(!s.claim_restore());
}

#[test]
fn an_incomplete_restore_gives_the_claim_back_for_a_retry() {
    let s = Shared::new();
    assert!(s.claim_restore());
    s.release_restore();
    assert!(
        s.claim_restore(),
        "a retry or --quit may run the restore again"
    );
    assert!(!s.claim_restore());
}

#[test]
fn exactly_one_of_many_threads_claims_the_restore() {
    let s = std::sync::Arc::new(Shared::new());
    let wins: usize = (0..8)
        .map(|_| {
            let s = s.clone();
            std::thread::spawn(move || usize::from(s.claim_restore()))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .sum();
    assert_eq!(wins, 1);
}

#[test]
fn watchdog_is_respawned_three_times_then_given_up() {
    let mut s = WatchdogSupervisor::new();
    assert_eq!(s.on_exit(), Respawn::Yes { attempt: 1 });
    assert_eq!(s.on_exit(), Respawn::Yes { attempt: 2 });
    assert_eq!(s.on_exit(), Respawn::Yes { attempt: 3 });
    assert_eq!(s.on_exit(), Respawn::GiveUp);
    assert_eq!(s.on_exit(), Respawn::GiveUp);
}

#[test]
fn watchdog_without_a_file_exits_clean() {
    assert_eq!(watchdog_action(None, Some((5, 7))), WatchdogAction::Exit);
    assert_eq!(watchdog_action(None, None), WatchdogAction::Exit);
}

#[test]
fn watchdog_restores_only_the_file_of_the_process_that_died() {
    let f = file(5, 7, false);
    assert_eq!(
        watchdog_action(Some(&f), Some((5, 7))),
        WatchdogAction::Restore
    );
    // A newer instance took over: other pid, or the same pid reused (other creation time).
    assert_eq!(
        watchdog_action(Some(&f), Some((6, 7))),
        WatchdogAction::NotOurs
    );
    assert_eq!(
        watchdog_action(Some(&f), Some((5, 8))),
        WatchdogAction::NotOurs
    );
    // The parent's identity could not be read: nothing proves the file is ours.
    assert_eq!(watchdog_action(Some(&f), None), WatchdogAction::NotOurs);
}

#[test]
fn watchdog_with_a_corrupt_file_only_shows() {
    assert_eq!(
        watchdog_action(Some("garbage"), Some((5, 7))),
        WatchdogAction::Corrupt
    );
    assert_eq!(watchdog_action(Some(""), None), WatchdogAction::Corrupt);
}

#[test]
fn console_events_that_close() {
    for c in [CTRL_C_EVENT, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT] {
        assert!(ctrl_closes(c), "{c}");
    }
    for c in [5u32 /* LOGOFF */, 6 /* SHUTDOWN */, 3, 99] {
        assert!(!ctrl_closes(c), "{c}");
    }
}

#[test]
fn floor_gate_refuses_below_26100_and_when_unknown() {
    assert!(floor_gate(Some(26100)).is_ok());
    assert!(floor_gate(Some(26300)).is_ok());
    assert!(floor_gate(Some(28000)).is_ok());
    assert!(matches!(
        floor_gate(Some(26099)),
        Err(Error::BelowFloor { build: 26099 })
    ));
    assert!(matches!(
        floor_gate(Some(22631)),
        Err(Error::BelowFloor { build: 22631 })
    ));
    assert!(matches!(floor_gate(None), Err(Error::Os { .. })));
}

#[test]
fn below_the_floor_exits_with_code_2() {
    assert_eq!(Error::BelowFloor { build: 1 }.exit_code(), 2);
    assert_eq!(Error::AlreadyRunning.exit_code(), 1);
    assert_eq!(Error::NotRunning.exit_code(), 1);
}
