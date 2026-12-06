use super::*;

#[test]
fn start_requests_one_sweep_and_a_resync() {
    let w = world(true, 2);
    let mut r = reactor(&w);
    assert_eq!(
        r.start(),
        Effects {
            post_sweep: true,
            post_check: false,
            resync: true,
            hid: false,
            kill_ui: false
        }
    );
    assert_eq!(r.next_deadline(), None);
}

#[test]
fn a_burst_of_triggers_is_one_post_each() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    let first = r.handle(Event::SettingChange, 0);
    assert!(first.post_sweep && first.post_check);
    for ev in [
        Event::SettingChange,
        Event::Show,
        Event::Resume,
        Event::SettingChange,
    ] {
        let fx = r.handle(ev, 1);
        assert!(!fx.post_sweep && !fx.post_check, "{ev:?}");
    }
    // The posted sweep runs; the next trigger posts again.
    r.handle(Event::Sweep, 2);
    assert!(r.handle(Event::Show, 3).post_sweep);
}

#[test]
fn the_posted_check_runs_once_and_reads_the_state_once() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    let reads = w.borrow().get_states;
    r.handle(Event::SettingChange, 0);
    r.handle(Event::Check, 1);
    r.handle(Event::Check, 2); // nothing owed any more
    assert_eq!(w.borrow().get_states, reads + 1);
    assert!(r.handle(Event::SettingChange, 3).post_check);
}

#[test]
fn sweep_hides_and_the_settle_schedule_is_300_then_2000_then_idle() {
    let w = world(true, 2);
    let mut r = reactor(&w);
    r.start();
    let fx = r.handle(Event::Sweep, 1000);
    assert!(all_hidden(&w) && fx.resync);
    assert_eq!(r.next_deadline(), Some(1300));
    // First settle: nothing visible, nothing to hide; the next one is armed.
    r.handle(Event::Timer, 1300);
    assert_eq!(r.next_deadline(), Some(3300));
    r.handle(Event::Timer, 3300);
    assert_eq!(r.next_deadline(), None); // idle: no OS timer
    assert!(all_hidden(&w));
}

#[test]
fn settle_check_catches_a_reshow_without_event() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    w.borrow_mut().visible[0] = true; // explorer re-showed it and no event reached us
    r.handle(Event::Timer, 1300);
    assert!(all_hidden(&w));
    assert_eq!(r.next_deadline(), Some(1300 + 300)); // the hide restarted the schedule
}

#[test]
fn first_settle_runs_the_confirm_check_after_our_write() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    assert_eq!(w.borrow().sets, 1);
    assert!(r.guard_mut().confirm_pending());
    let reads = w.borrow().get_states;
    r.handle(Event::Timer, 1300);
    assert_eq!(w.borrow().get_states, reads + 1); // the confirm check
    assert!(!r.guard_mut().confirm_pending());
    r.handle(Event::Timer, 3300);
    assert_eq!(w.borrow().get_states, reads + 1); // only the first settle checks
}

#[test]
fn rate_limited_write_arms_the_retry_timer() {
    let w = world(false, 1);
    w.borrow_mut().ignore_set = true; // a policy blocks our write
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000); // write 1
    r.handle(Event::Timer, 1300); // confirm reads off; the sweep is rate limited
    assert!(r.timers.is_armed(TimerKind::WriteRetry));
    let sets = w.borrow().sets;
    r.handle(Event::Timer, 1300 + 1700 + 20); // retry deadline passed: write 2 goes out
    assert_eq!(w.borrow().sets, sets + 1);
}

#[test]
fn fight_breaker_arms_one_backoff_timer_and_the_expiry_sweeps() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    let mut t = 1000;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t); // explorer shows it again, every time
        r.handle(Event::Sweep, t);
        t += 10;
    }
    // In back-off: a show event posts a sweep; the sweep does not hide and arms the back-off timer.
    w.borrow_mut().visible[0] = true;
    r.handle(Event::Show, t);
    r.handle(Event::Sweep, t);
    assert!(w.borrow().visible[0], "not hidden during back-off");
    assert!(r.timers.is_armed(TimerKind::Backoff));
    // Expiry: the sweep runs and hides.
    r.handle(Event::Timer, t + 300);
    assert!(all_hidden(&w));
}

/// Start-up on the owner's PC: the first sweep waits in `ABM_SETSTATE` while explorer applies it, so its hides stay
/// queued; the setting broadcast of our own write sweeps again and finds the windows still visible. Then explorer
/// shows the taskbar 7 times while it settles. That is 9 hiding sweeps in one second, but only 7 are evidence of
/// explorer showing again; the other two repeat a hide that is still queued.
#[test]
fn queued_hides_are_not_fight_evidence() {
    let w = world(false, 2);
    w.borrow_mut().lag = true;
    let mut r = reactor(&w);
    r.start();
    let fx = r.handle(Event::Sweep, 1000);
    assert!(fx.hid && w.borrow().sets == 1);
    // Our own write broadcasts a setting change; explorer has not processed the hide yet.
    r.handle(Event::SettingChange, 1010);
    r.handle(Event::Sweep, 1010);
    assert_eq!(w.borrow().queued.len(), 4, "the queued hide is asked again");
    flush(&w);
    let mut t = 1100;
    for i in 0..7 {
        w.borrow_mut().visible[0] = true; // explorer's own re-show
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        flush(&w);
        assert!(!r.guard_mut().policy_mut().in_backoff(t), "show {i}");
        t += 40;
    }
    assert!(all_hidden(&w));
    assert!(!r.timers.is_armed(TimerKind::Backoff));
}

/// Explorer re-shows the taskbar 5 to 7 times right after our ABM_SETSTATE (5.6): inside the grace window these
/// hide again but never count, even when there are more than the breaker allows.
#[test]
fn reshow_burst_after_our_write_never_backs_off() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000); // the write; the grace window is 1000..1300 (the fake write takes no time)
    assert_eq!(w.borrow().sets, 1);
    for i in 0..12u64 {
        let t = 1005 + i * 20;
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        assert!(
            all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t),
            "show {i}"
        );
    }
    assert!(!r.timers.is_armed(TimerKind::Backoff));
    // The first sweep after the window reports the absorbed count (once).
    assert_eq!(r.guard_mut().policy_mut().take_absorbed(1245), None);
    assert_eq!(r.guard_mut().policy_mut().take_absorbed(1300), Some(12));
}

/// A loop that goes on after the window is a real fight: the breaker trips as before.
#[test]
fn a_loop_continuing_after_the_grace_window_still_trips_the_breaker() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    let mut t = 1005;
    for _ in 0..12 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        t += 20;
    }
    t = 1400; // the window ended at 1300
    let mut tripped = false;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        tripped |= r.guard_mut().policy_mut().in_backoff(t);
        t += 10;
    }
    assert!(tripped, "9 counted hides in a second enter back-off");
}

/// The UI's app-bar calls (ABM_NEW / QUERYPOS / SETPOS on each monitor) make explorer re-show its taskbar many times
/// with no write of ours before: inside the layout grace window these never back off, and each work-area change
/// pushes the window on.
#[test]
fn app_bar_layout_burst_never_backs_off() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    let mut t = 2000;
    for i in 0..40u64 {
        if i % 8 == 0 {
            r.layout_changed(t); // an ABM_* call or SPI_SETWORKAREA
        }
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        assert!(
            all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t),
            "show {i}"
        );
        t += 100; // 10 hides a second: more than the breaker allows, over 4 s
    }
    assert!(!r.timers.is_armed(TimerKind::Backoff));
}

/// A loop that goes on after the layout window is a real fight: the breaker trips as before.
#[test]
fn a_loop_after_the_layout_window_still_trips_the_breaker() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.layout_changed(1000); // window until 2500
    let mut t = 2500;
    let mut tripped = false;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        tripped |= r.guard_mut().policy_mut().in_backoff(t);
        t += 10;
    }
    assert!(tripped);
}

/// A respawned UI does not inherit the back-off of the process before it.
#[test]
fn ui_start_resets_the_back_off() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    let mut t = 1000;
    for _ in 0..9 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Show, t);
        r.handle(Event::Sweep, t);
        t += 10;
    }
    assert!(r.guard_mut().policy_mut().in_backoff(t));
    assert_eq!(r.guard_mut().policy_mut().backoff_level(), 1);
    r.ui_started(t);
    assert!(!r.guard_mut().policy_mut().in_backoff(t));
    assert_eq!(r.guard_mut().policy_mut().backoff_level(), 0);
    r.ui_ready();
    w.borrow_mut().visible[0] = true;
    r.handle(Event::Show, t);
    r.handle(Event::Sweep, t);
    assert!(all_hidden(&w), "sweeps run again at once");
}

#[test]
fn hides_without_a_show_event_never_enter_back_off() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    for t in 0..20u64 {
        w.borrow_mut().visible[0] = true;
        r.handle(Event::Resume, t);
        r.handle(Event::Sweep, t);
        assert!(all_hidden(&w) && !r.guard_mut().policy_mut().in_backoff(t));
    }
    assert!(r.timers.is_armed(TimerKind::Settle)); // the settle check still follows each hide
}

#[test]
fn adopted_change_to_off_arms_reassert_then_the_check_and_write_follow() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    w.borrow_mut().autohide = false; // the user turns it off in Settings
    let fx = r.handle(Event::SettingChange, 5000);
    assert!(fx.post_check);
    r.handle(Event::Check, 5001);
    assert!(!r.guard_mut().restore_autohide());
    assert!(
        !state::parse(w.borrow().file.as_deref().unwrap())
            .unwrap()
            .restore_autohide
    );
    assert!(r.timers.is_armed(TimerKind::Reassert));
    let sets = w.borrow().sets;
    r.handle(Event::Sweep, 5002); // inside the delay: no write
    assert_eq!(w.borrow().sets, sets);
    // 3 s later: check, sweep, write.
    w.borrow_mut().visible[0] = true;
    r.handle(Event::Timer, 8100);
    assert_eq!(w.borrow().sets, sets + 1);
    assert!(w.borrow().autohide);
}

#[test]
fn adopted_change_to_on_cancels_reassert() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    w.borrow_mut().autohide = false;
    r.handle(Event::SettingChange, 5000);
    r.handle(Event::Check, 5000);
    assert!(r.timers.is_armed(TimerKind::Reassert));
    w.borrow_mut().autohide = true; // within 3 s: on again
    r.handle(Event::SettingChange, 6000);
    r.handle(Event::Check, 6000);
    assert!(!r.timers.is_armed(TimerKind::Reassert));
    assert!(r.guard_mut().restore_autohide());
}

#[test]
fn taskbar_created_resets_the_cache_cancels_reassert_and_sweeps() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    w.borrow_mut().autohide = false;
    r.handle(Event::SettingChange, 5000);
    r.handle(Event::Check, 5000);
    assert!(r.timers.is_armed(TimerKind::Reassert));
    r.handle(Event::Sweep, 5001); // the sweep the setting change posted
    let inv = w.borrow().invalidations;
    let fx = r.handle(Event::TaskbarCreated, 6000);
    assert!(fx.resync && fx.post_sweep);
    assert!(w.borrow().invalidations > inv);
    assert!(!r.timers.is_armed(TimerKind::Reassert));
    assert_eq!(r.guard_mut().tracker().cached(), None);
    // The next sweep runs the check inline first (cache unknown), then hides.
    let reads = w.borrow().get_states;
    r.handle(Event::Sweep, 6001);
    assert_eq!(w.borrow().get_states, reads + 1, "inline check");
    assert!(all_hidden(&w));
}

#[test]
fn display_change_and_new_window_rebuild_the_taskbar_list() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    for ev in [Event::DisplayChange, Event::Rediscover] {
        let inv = w.borrow().invalidations;
        let fx = r.handle(ev, 0);
        assert!(fx.resync, "{ev:?}");
        assert_eq!(w.borrow().invalidations, inv + 1, "{ev:?}");
        r.handle(Event::Sweep, 1); // consume the pending sweep
    }
    // A plain show event does not rebuild.
    let inv = w.borrow().invalidations;
    assert!(!r.handle(Event::Show, 2).resync);
    assert_eq!(w.borrow().invalidations, inv);
}

#[test]
fn shell_exit_forgets_the_auto_hide_cache_and_asks_for_a_resync() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    let fx = r.handle(Event::ShellExited, 0);
    assert!(fx.resync && !fx.post_sweep);
    assert_eq!(r.guard_mut().tracker().cached(), None);
}

#[test]
fn shutdown_clears_the_timers_and_restores() {
    let w = world(false, 2);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    assert!(r.next_deadline().is_some() && w.borrow().autohide && all_hidden(&w));
    let report = r.shutdown().unwrap();
    assert!(report.complete());
    assert_eq!(r.next_deadline(), None);
    assert!(!w.borrow().autohide);
    assert!(w.borrow().visible.iter().all(|v| *v));
    assert!(w.borrow().file.is_none());
}

#[test]
fn incomplete_restore_is_an_error_and_keeps_the_file() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    w.borrow_mut().visible.clear(); // explorer is gone
    assert!(matches!(r.shutdown(), Err(Error::Incomplete(_))));
    assert!(w.borrow().file.is_some());
}
