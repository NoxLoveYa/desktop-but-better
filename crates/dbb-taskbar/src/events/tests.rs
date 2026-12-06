use super::*;

const TC: u32 = 0xC123;

#[test]
fn decode_maps_the_messages_of_5_4() {
    assert_eq!(decode(WM_DISPLAYCHANGE, 0, TC), Some(Event::DisplayChange));
    assert_eq!(
        decode(WM_SETTINGCHANGE, 0x2F, TC),
        Some(Event::SettingChange)
    ); // any wParam
    assert_eq!(decode(WM_SETTINGCHANGE, 0, TC), Some(Event::SettingChange));
    assert_eq!(decode(WM_APP_HIDE_SWEEP, 0, TC), Some(Event::Sweep));
    assert_eq!(decode(WM_APP_AUTOHIDE_CHECK, 0, TC), Some(Event::Check));
    assert_eq!(decode(WM_CLOSE, 0, TC), Some(Event::Close));
    assert_eq!(decode(TC, 0, TC), Some(Event::TaskbarCreated));
}

#[test]
fn only_resume_automatic_counts_among_power_broadcasts() {
    assert_eq!(
        decode(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC, TC),
        Some(Event::Resume)
    );
    for other in [0x4, 0x7, 0xA, 0x8013] {
        assert_eq!(decode(WM_POWERBROADCAST, other, TC), None, "{other:#x}");
    }
}

#[test]
fn only_our_timer_id_counts() {
    assert_eq!(decode(WM_TIMER, TIMER_ID, TC), Some(Event::Timer));
    assert_eq!(decode(WM_TIMER, TIMER_ID + 1, TC), None);
}

#[test]
fn unknown_messages_and_a_failed_registration_decode_to_nothing() {
    assert_eq!(decode(0x0001, 0, TC), None); // WM_CREATE
    assert_eq!(decode(WM_APP_SHOW, 0, TC), None); // the OS layer reads the hook bits
                                                  // RegisterWindowMessageW failed (0): message 0 (WM_NULL) is not TaskbarCreated.
    assert_eq!(decode(0, 0, 0), None);
}

#[test]
fn event_set_coalesces_and_pops_in_order() {
    let mut s = EventSet::default();
    assert!(s.is_empty());
    s.insert(Event::Close);
    s.insert(Event::SettingChange);
    s.insert(Event::SettingChange);
    s.insert(Event::TaskbarCreated);
    assert_eq!(s.pop(), Some(Event::TaskbarCreated));
    assert_eq!(s.pop(), Some(Event::SettingChange));
    assert_eq!(s.pop(), Some(Event::Close)); // Close is last
    assert_eq!(s.pop(), None);
    assert!(s.is_empty());
}

#[test]
fn every_event_has_its_own_bit() {
    let mut s = EventSet::default();
    for e in Event::ALL {
        s.insert(e);
    }
    let mut seen = Vec::new();
    while let Some(e) = s.pop() {
        seen.push(e);
    }
    assert_eq!(seen, Event::ALL);
    for (i, e) in Event::ALL.iter().enumerate() {
        assert_eq!(*e as usize, i);
    }
}

#[test]
fn idle_timers_want_no_os_timer() {
    let t = Timers::default();
    assert_eq!(t.next_deadline(), None);
    let mut s = TimerSync::default();
    assert_eq!(s.sync(t.next_deadline(), 100), TimerCmd::Keep);
}

#[test]
fn earliest_deadline_wins_and_rearming_replaces() {
    let mut t = Timers::default();
    t.arm(TimerKind::Reassert, 1000, 3000);
    t.arm(TimerKind::Settle, 1000, 300);
    assert_eq!(t.next_deadline(), Some(1300));
    t.arm(TimerKind::Settle, 1100, 300); // restarts the schedule
    assert_eq!(t.next_deadline(), Some(1400));
    t.cancel(TimerKind::Settle);
    assert_eq!(t.next_deadline(), Some(4000));
    t.cancel(TimerKind::Reassert);
    assert_eq!(t.next_deadline(), None);
}

#[test]
fn take_due_disarms_only_what_is_due() {
    let mut t = Timers::default();
    t.arm(TimerKind::Settle, 0, 300);
    t.arm(TimerKind::Backoff, 0, 250);
    t.arm(TimerKind::Reassert, 0, 3000);
    assert!(t.take_due(249).is_empty());
    let d = t.take_due(300);
    assert!(d.has(TimerKind::Settle) && d.has(TimerKind::Backoff));
    assert!(!d.has(TimerKind::Reassert) && !d.has(TimerKind::WriteRetry));
    assert!(!t.is_armed(TimerKind::Settle) && t.is_armed(TimerKind::Reassert));
    assert_eq!(t.next_deadline(), Some(3000));
    assert!(t.take_due(300).is_empty()); // one-shot
}

#[test]
fn clear_disarms_everything() {
    let mut t = Timers::default();
    t.arm(TimerKind::Settle, 0, 1);
    t.arm(TimerKind::WriteRetry, 0, 1);
    t.clear();
    assert_eq!(t.next_deadline(), None);
}

#[test]
fn os_timer_is_touched_only_on_a_change_and_has_slack() {
    let mut s = TimerSync::default();
    assert_eq!(
        s.sync(Some(1300), 1000),
        TimerCmd::Set(300 + TIMER_SLACK_MS as u32)
    );
    assert_eq!(s.sync(Some(1300), 1050), TimerCmd::Keep);
    assert_eq!(
        s.sync(Some(1200), 1050),
        TimerCmd::Set(150 + TIMER_SLACK_MS as u32)
    );
    assert_eq!(s.sync(None, 1100), TimerCmd::Kill);
    assert_eq!(s.sync(None, 1100), TimerCmd::Keep);
}

#[test]
fn a_deadline_in_the_past_still_sets_a_short_timer() {
    let mut s = TimerSync::default();
    assert_eq!(
        s.sync(Some(900), 1000),
        TimerCmd::Set(TIMER_SLACK_MS as u32)
    );
}

#[test]
fn fired_timer_is_rearmed_when_deadlines_remain() {
    let mut t = Timers::default();
    let mut s = TimerSync::default();
    t.arm(TimerKind::Settle, 0, 300);
    assert!(matches!(s.sync(t.next_deadline(), 0), TimerCmd::Set(_)));
    // The OS timer fires (and is killed); the settle is due, the next one is armed by the handler.
    s.fired();
    t.take_due(300);
    t.arm(TimerKind::Settle, 300, 2000);
    assert_eq!(
        s.sync(t.next_deadline(), 300),
        TimerCmd::Set(2000 + TIMER_SLACK_MS as u32)
    );
    // Fired but nothing due and the handler armed nothing new: the deadline is re-armed, not lost.
    s.fired();
    assert!(matches!(s.sync(t.next_deadline(), 2000), TimerCmd::Set(_)));
}

#[test]
fn hook_mode_follows_the_shell() {
    assert_eq!(hook_mode(true, Some(42)), HookMode::ShellPresent(42));
    assert_eq!(hook_mode(false, Some(42)), HookMode::ShellAbsent); // pid without a taskbar is not trusted
    assert_eq!(hook_mode(true, None), HookMode::ShellAbsent);
    assert_eq!(hook_mode(true, Some(0)), HookMode::ShellAbsent);
    assert_eq!(hook_mode(false, None), HookMode::ShellAbsent);
}

#[test]
fn a_show_at_or_before_our_hide_is_stale() {
    assert!(!show_is_stale(100, None)); // nothing hidden yet
    assert!(show_is_stale(99, Some(100)));
    assert!(show_is_stale(100, Some(100))); // same tick: the settle check covers a real one
    assert!(!show_is_stale(101, Some(100)));
    // The 32-bit tick count wraps (about every 49.7 days): the order still holds.
    assert!(show_is_stale(u32::MAX - 5, Some(3)));
    assert!(!show_is_stale(3, Some(u32::MAX - 5)));
}

#[test]
fn session_messages_of_6_5() {
    assert_eq!(
        session_message(WM_QUERYENDSESSION, 0, 0),
        Some(SessionMsg::Query)
    );
    assert_eq!(
        session_message(WM_QUERYENDSESSION, 1, 0),
        Some(SessionMsg::Query)
    );
    assert_eq!(
        session_message(WM_ENDSESSION, 1, 0),
        Some(SessionMsg::Ending { close_app: false })
    );
    assert_eq!(
        session_message(WM_ENDSESSION, 0, 0),
        Some(SessionMsg::Cancelled)
    );
    assert_eq!(session_message(WM_CLOSE, 1, 0), None);
    // Logoff and shutdown flags are not a Restart Manager close; the close-app bit is.
    const ENDSESSION_LOGOFF: usize = 0x8000_0000;
    assert_eq!(
        session_message(WM_ENDSESSION, 1, ENDSESSION_LOGOFF),
        Some(SessionMsg::Ending { close_app: false })
    );
    assert_eq!(
        session_message(WM_ENDSESSION, 1, ENDSESSION_CLOSEAPP),
        Some(SessionMsg::Ending { close_app: true })
    );
    assert_eq!(
        session_message(WM_ENDSESSION, 0, ENDSESSION_CLOSEAPP),
        Some(SessionMsg::Cancelled)
    );
    // They are not events of the reactor: decode leaves them alone.
    assert_eq!(decode(WM_ENDSESSION, 1, TC), None);
    assert_eq!(decode(WM_QUERYENDSESSION, 0, TC), None);
}

#[test]
fn wake_index_follows_the_wait_set_order() {
    // [shell, watchdog, ui, messages]
    assert_eq!(
        classify_wake([true, true, true], 0),
        Some(Wake::ShellExited)
    );
    assert_eq!(
        classify_wake([true, true, true], 1),
        Some(Wake::WatchdogExited)
    );
    assert_eq!(classify_wake([true, true, true], 2), Some(Wake::UiExited));
    assert_eq!(classify_wake([true, true, true], 3), Some(Wake::Messages));
    // [shell, watchdog, messages]
    assert_eq!(
        classify_wake([true, true, false], 0),
        Some(Wake::ShellExited)
    );
    assert_eq!(
        classify_wake([true, true, false], 1),
        Some(Wake::WatchdogExited)
    );
    assert_eq!(classify_wake([true, true, false], 2), Some(Wake::Messages));
    // [shell, messages]
    assert_eq!(
        classify_wake([true, false, false], 0),
        Some(Wake::ShellExited)
    );
    assert_eq!(classify_wake([true, false, false], 1), Some(Wake::Messages));
    // [watchdog, messages]
    assert_eq!(
        classify_wake([false, true, false], 0),
        Some(Wake::WatchdogExited)
    );
    assert_eq!(classify_wake([false, true, false], 1), Some(Wake::Messages));
    // [ui, messages] and [shell, ui, messages]
    assert_eq!(classify_wake([false, false, true], 0), Some(Wake::UiExited));
    assert_eq!(classify_wake([false, false, true], 1), Some(Wake::Messages));
    assert_eq!(classify_wake([true, false, true], 1), Some(Wake::UiExited));
    assert_eq!(classify_wake([true, false, true], 2), Some(Wake::Messages));
    // [messages]
    assert_eq!(
        classify_wake([false, false, false], 0),
        Some(Wake::Messages)
    );
    // out of range
    assert_eq!(classify_wake([false, false, false], 1), None);
    assert_eq!(classify_wake([true, true, false], 3), None);
    assert_eq!(classify_wake([true, false, false], 2), None);
    assert_eq!(classify_wake([true, true, true], 4), None);
}

#[test]
fn shell_watch_waits_on_the_process_only_when_present() {
    let w = ShellWatch::from(true, Some(7));
    assert_eq!((w.mode, w.wait_pid), (HookMode::ShellPresent(7), Some(7)));
    let w = ShellWatch::from(false, None);
    assert_eq!((w.mode, w.wait_pid), (HookMode::ShellAbsent, None));
}
