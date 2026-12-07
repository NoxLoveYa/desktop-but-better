use super::*;

const IDS: UiMessageIds = UiMessageIds {
    appbar_add: 0xC001,
    appbar_del: 0xC002,
    quit_all: 0xC003,
    reveal_taskbar: 0xC004,
    appbar_changed: 0xC005,
    ui_ready: 0xC006,
    tray_hosting: 0xC007,
};

fn respawn(delay_ms: u64) -> Action {
    Action::Respawn {
        delay_ms,
        counted: true,
    }
}

fn crashes_gave_up() -> Action {
    Action::GiveUp(GiveUpWhy::Crashes)
}

#[test]
fn a_ui_that_dies_while_it_hosts_the_tray_gets_one_broadcast() {
    let mut t = TrayHosting::default();
    assert!(!t.on_ui_exit(), "never hosted: nothing to undo");
    t.set(true);
    assert!(t.on_ui_exit(), "the UI died with the host window");
    assert!(!t.on_ui_exit(), "once: a respawned UI starts from off");
    // The UI turned it off (and broadcast itself) before it left: nothing for the guard to do.
    t.set(true);
    t.set(false);
    assert!(!t.on_ui_exit());
}

#[test]
fn abnormal_exits_respawn_after_0_1_and_5_seconds() {
    let mut s = Supervisor::new();
    assert_eq!(s.on_exit(10_000, 1, 60_000), respawn(0));
    assert_eq!(s.on_exit(20_000, 0xC000_0005, 5_000), respawn(1_000));
    assert_eq!(s.on_exit(30_000, 1, 5_000), respawn(5_000));
}

#[test]
fn the_fourth_abnormal_exit_in_five_minutes_gives_up() {
    let mut s = Supervisor::new();
    for t in [0, 10_000, 20_000] {
        assert!(matches!(
            s.on_exit(t, 1, 5_000),
            Action::Respawn { counted: true, .. }
        ));
    }
    assert_eq!(s.on_exit(30_000, 1, 5_000), crashes_gave_up());
    assert_eq!(s.on_exit(31_000, 1, 5_000), crashes_gave_up()); // stays given up while the window is full
}

#[test]
fn exits_older_than_five_minutes_fall_out_of_the_window() {
    let mut s = Supervisor::new();
    s.on_exit(0, 1, 5_000);
    s.on_exit(1_000, 1, 5_000);
    s.on_exit(2_000, 1, 5_000);
    // 5 minutes after the first exit it is out of the window (exactly at the edge too): 3 are in, so a respawn.
    assert_eq!(s.on_exit(CRASH_WINDOW_MS, 1, 5_000), respawn(5_000));
    assert_eq!(s.crashes_in_window(), 3);
    // Much later everything has expired: the sequence starts again at 0 s.
    assert_eq!(s.on_exit(CRASH_WINDOW_MS * 10, 1, 5_000), respawn(0));
    assert_eq!(s.crashes_in_window(), 1);
}

#[test]
fn a_clock_that_stands_still_counts_every_exit() {
    let mut s = Supervisor::new();
    assert_eq!(s.on_exit(500, 1, 0), respawn(0));
    assert_eq!(s.on_exit(500, 1, 0), respawn(1_000));
    assert_eq!(s.on_exit(500, 1, 0), respawn(5_000));
    assert_eq!(s.on_exit(500, 1, 0), crashes_gave_up());
}

#[test]
fn a_restart_request_respawns_at_once_and_is_not_counted() {
    let mut s = Supervisor::new();
    // One a minute: ten inside the window at most.
    for i in 0..20 {
        assert_eq!(
            s.on_exit(i * 60_000, EXIT_RESTART, 60_000),
            Action::Respawn {
                delay_ms: 0,
                counted: false
            }
        );
    }
    assert_eq!(s.crashes_in_window(), 0);
    // It does not reset the crashes already counted either.
    s.on_exit(1, 1, 5_000);
    s.on_exit(2, EXIT_RESTART, 60_000);
    assert_eq!(s.on_exit(3, 1, 5_000), respawn(1_000));
}

#[test]
fn a_ui_that_restarts_itself_in_a_loop_makes_the_guard_give_up_and_restore_the_taskbar() {
    let mut s = Supervisor::new();
    let restart = Action::Respawn {
        delay_ms: 0,
        counted: false,
    };
    // Ten restarts in ten minutes are allowed; the eleventh gives up (the caller restores the taskbar).
    for i in 0..MAX_RESTARTS as u64 {
        assert_eq!(s.on_exit(i * 1_000, EXIT_RESTART, 60_000), restart);
    }
    assert_eq!(
        s.on_exit(MAX_RESTARTS as u64 * 1_000, EXIT_RESTART, 60_000),
        Action::GiveUp(GiveUpWhy::Restarts),
        "the restart budget, not the crash budget"
    );
    // The crash budget is untouched: restarts are not crashes.
    assert_eq!(s.crashes_in_window(), 0);
    // Old restarts fall out of the window: a UI that ran fine for ten minutes may restart again.
    assert_eq!(
        s.on_exit(RESTART_WINDOW_MS + 10_000, EXIT_RESTART, 60_000),
        restart
    );
}

#[test]
fn a_restart_request_from_a_ui_that_just_started_counts_as_a_crash() {
    let mut s = Supervisor::new();
    assert_eq!(s.on_exit(0, EXIT_RESTART, 10), respawn(0));
    assert_eq!(s.on_exit(1, EXIT_RESTART, 10), respawn(1_000));
    assert_eq!(s.on_exit(2, EXIT_RESTART, 10), respawn(5_000));
    assert_eq!(s.on_exit(3, EXIT_RESTART, 10), crashes_gave_up());
    // Exactly at the minimum uptime it is a real restart request.
    let mut s = Supervisor::new();
    assert_eq!(
        s.on_exit(0, EXIT_RESTART, MIN_RESTART_UPTIME_MS),
        Action::Respawn {
            delay_ms: 0,
            counted: false
        }
    );
    assert_eq!(
        s.on_exit(0, EXIT_RESTART, MIN_RESTART_UPTIME_MS - 1),
        respawn(0)
    );
}

#[test]
fn a_clean_exit_without_a_quit_request_is_abnormal() {
    // `DBB_QUIT_ALL` ends the guard before the exit is looked at, so code 0 here means the UI left on its own.
    let mut s = Supervisor::new();
    assert_eq!(s.on_exit(0, 0, 60_000), respawn(0));
}

#[test]
fn the_four_registered_messages_decode_with_their_arguments() {
    assert_eq!(
        decode_ui_message(IDS, 0xC001, 0x1234, 0),
        Some(UiMsg::AppBarAdd(0x1234))
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC002, 0x1234, 0),
        Some(UiMsg::AppBarDel(0x1234))
    );
    assert_eq!(decode_ui_message(IDS, 0xC003, 0, 0), Some(UiMsg::QuitAll));
    assert_eq!(
        decode_ui_message(IDS, 0xC004, 1, 0),
        Some(UiMsg::RevealTaskbar {
            on: true,
            point: None
        })
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC004, 0, 0),
        Some(UiMsg::RevealTaskbar {
            on: false,
            point: None
        })
    );
    // wParam 1 ignores lParam (the old message); wParam 2 carries the monitor point.
    assert_eq!(
        decode_ui_message(IDS, 0xC004, 1, 77),
        Some(UiMsg::RevealTaskbar {
            on: true,
            point: None
        })
    );
    let l = pack_point((2_500, -40));
    assert_eq!(
        decode_ui_message(IDS, 0xC004, REVEAL_ON_POINT, l),
        Some(UiMsg::RevealTaskbar {
            on: true,
            point: Some((2_500, -40))
        })
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC004, REVEAL_ON_POINT, 0),
        Some(UiMsg::RevealTaskbar {
            on: true,
            point: Some((0, 0))
        })
    );
    // A wParam the message does not define still means "show", on the primary taskbar.
    assert_eq!(
        decode_ui_message(IDS, 0xC004, 9, l),
        Some(UiMsg::RevealTaskbar {
            on: true,
            point: None
        })
    );
    assert_eq!(
        decode_ui_message(IDS, WM_APP_FOREGROUND, 0x1234, 0),
        Some(UiMsg::Foreground(0x1234))
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC005, 0x1234, 0),
        Some(UiMsg::AppBarChanged(0x1234))
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC006, 0x1234, 0),
        Some(UiMsg::UiReady(0x1234))
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC007, 1, 0),
        Some(UiMsg::TrayHosting(true))
    );
    assert_eq!(
        decode_ui_message(IDS, 0xC007, 0, 0),
        Some(UiMsg::TrayHosting(false))
    );
    assert_eq!(decode_ui_message(IDS, 0xC008, 1, 0), None);
    assert_eq!(decode_ui_message(IDS, 0x0001, 1, 0), None);
}

#[test]
fn a_started_ui_is_awaited_until_it_says_ready() {
    let mut w = UiWait::default();
    assert!(
        !w.is_waiting(),
        "no UI (guard only): the guard hides at once"
    );
    assert!(!w.ready());
    w.started(1_000);
    assert!(w.is_waiting());
    assert_eq!(w.deadline(), Some(1_000 + UI_READY_TIMEOUT_MS));
    assert!(w.ready());
    assert!(!w.is_waiting());
    assert_eq!(w.deadline(), None);
    assert!(!w.ready(), "a second message changes nothing");
}

#[test]
fn a_ui_that_is_gone_is_awaited_without_a_deadline_and_its_late_message_is_ignored() {
    let mut w = UiWait::default();
    w.started(0);
    w.down();
    assert!(w.is_waiting());
    assert_eq!(w.deadline(), None);
    assert!(
        !w.ready(),
        "no UI runs: a message in flight from the dead one does not end the wait"
    );
    assert!(w.is_waiting());
    w.started(5_000);
    assert!(w.ready(), "the next UI ends it");
}

#[test]
fn a_sleep_during_the_start_does_not_count_against_the_ui() {
    let mut w = UiWait::default();
    w.resumed(5_000);
    assert!(!w.is_waiting(), "no UI: nothing to restart");
    w.started(1_000);
    // Slept from 2 s to 600 s: without the restart the deadline (91 s) would have passed.
    w.resumed(600_000);
    assert_eq!(w.deadline(), Some(600_000 + UI_READY_TIMEOUT_MS));
    assert!(!w.expire(600_000 + UI_READY_TIMEOUT_MS - 1));
    // A UI that is down or ready is not touched.
    let mut down = UiWait::default();
    down.started(0);
    down.down();
    down.resumed(10);
    assert_eq!(down.deadline(), None);
    let mut ready = UiWait::default();
    ready.started(0);
    ready.ready();
    ready.resumed(10);
    assert!(!ready.is_waiting());
}

#[test]
fn a_ui_that_never_shows_a_bar_expires_once() {
    let mut w = UiWait::default();
    w.started(100);
    assert!(!w.expire(100 + UI_READY_TIMEOUT_MS - 1));
    assert!(w.expire(100 + UI_READY_TIMEOUT_MS));
    assert!(
        w.is_waiting(),
        "the taskbar stays until a UI shows something"
    );
    assert!(!w.expire(u64::MAX), "once");
    assert_eq!(w.deadline(), None);
    // A UI that was ready is never terminated by this.
    let mut w = UiWait::default();
    w.started(0);
    w.ready();
    assert!(!w.expire(u64::MAX));
}

#[test]
fn a_screen_point_round_trips_through_an_lparam() {
    for p in [
        (0, 0),
        (1, 1),
        (-1, -1),
        (2_560, 1_440),
        (-1_920, 300),
        (-3, 4_000),
        (i32::MAX, i32::MIN),
        (i32::MIN, i32::MAX),
    ] {
        assert_eq!(unpack_point(pack_point(p)), p, "{p:?}");
    }
}

#[test]
fn a_failed_registration_never_matches() {
    let none = UiMessageIds::default();
    assert_eq!(decode_ui_message(none, 0, 5, 0), None); // WM_NULL
    let partial = UiMessageIds {
        quit_all: 0xC003,
        ..UiMessageIds::default()
    };
    assert_eq!(decode_ui_message(partial, 0, 5, 0), None);
    assert_eq!(
        decode_ui_message(partial, 0xC003, 0, 0),
        Some(UiMsg::QuitAll)
    );
}

#[test]
fn hang_result_and_hotkey_decode() {
    assert_eq!(
        decode_ui_message(IDS, WM_APP_UI_HANG_RESULT, 77, 1),
        Some(UiMsg::HangResult {
            pid: 77,
            hung: true
        })
    );
    assert_eq!(
        decode_ui_message(IDS, WM_APP_UI_HANG_RESULT, 77, 0),
        Some(UiMsg::HangResult {
            pid: 77,
            hung: false
        })
    );
    assert_eq!(
        decode_ui_message(IDS, WM_HOTKEY, HOTKEY_ID, 0),
        Some(UiMsg::Hotkey)
    );
    assert_eq!(decode_ui_message(IDS, WM_HOTKEY, HOTKEY_ID + 1, 0), None); // someone else's hotkey
}

#[test]
fn a_bar_is_accepted_only_from_the_ui_child() {
    assert!(accept_bar(0x10, 500, Some(500)));
    assert!(!accept_bar(0x10, 501, Some(500))); // another process
    assert!(!accept_bar(0x10, 500, None)); // no UI running
    assert!(!accept_bar(0x10, 0, Some(0))); // dead window: no pid
    assert!(!accept_bar(0, 500, Some(500)));
}

#[test]
fn bar_set_has_no_duplicates_and_empties_on_take() {
    let mut b = BarSet::default();
    assert!(b.is_empty() && b.first().is_none());
    assert!(b.add(5));
    assert!(b.add(5));
    assert!(b.add(6));
    assert!(b.add(0)); // ignored
    assert_eq!(b.first(), Some(5));
    b.remove(5);
    assert_eq!(b.first(), Some(6));
    b.remove(99); // unknown: nothing happens
    assert_eq!(b.take_all(), vec![6]);
    assert!(b.is_empty());
}

#[test]
fn bar_set_is_bounded() {
    let mut b = BarSet::default();
    for h in 1..=MAX_BARS as isize {
        assert!(b.add(h));
    }
    assert!(!b.add(1000));
    assert!(b.add(1)); // already known: fine
    assert_eq!(b.take_all().len(), MAX_BARS);
}

#[test]
fn hang_gate_allows_one_check_at_a_time_and_spaces_them() {
    let mut g = HangGate::default();
    assert!(g.try_begin(1_000));
    assert!(!g.try_begin(1_001)); // in flight
    g.finish();
    assert!(!g.try_begin(1_000 + HANG_CHECK_MIN_INTERVAL_MS - 1)); // too soon
    assert!(g.try_begin(1_000 + HANG_CHECK_MIN_INTERVAL_MS));
    g.finish();
    g.reset(); // a new UI process
    assert!(g.try_begin(1_000 + HANG_CHECK_MIN_INTERVAL_MS + 1));
}

#[test]
fn only_user_intent_events_start_a_hang_check() {
    for ev in [
        Event::Show,
        Event::TaskbarCreated,
        Event::Resume,
        Event::DisplayChange,
    ] {
        assert!(is_intent_event(ev), "{ev:?}");
    }
    for ev in [
        Event::Sweep,
        Event::Check,
        Event::Timer,
        Event::SettingChange,
        Event::ShellExited,
        Event::UiExited,
        Event::Close,
    ] {
        assert!(!is_intent_event(ev), "{ev:?}");
    }
}
