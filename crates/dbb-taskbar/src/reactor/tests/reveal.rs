use super::*;

#[test]
fn reveal_shows_the_taskbars_and_the_sweeps_leave_them_alone() {
    let w = world(true, 2);
    let mut r = hidden_guard(&w);
    let fx = r.reveal_start(5_000, false, None);
    assert_eq!(fx, Effects::default());
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "SW_SHOWNA on every taskbar"
    );
    assert!(r.reveal_active());
    // Explorer's show events, a setting broadcast and a display change all ask for sweeps: none hides.
    for ev in [
        Event::Show,
        Event::SettingChange,
        Event::DisplayChange,
        Event::Sweep,
        Event::Sweep,
    ] {
        r.handle(ev, 5_100);
    }
    r.handle(Event::Sweep, 5_200);
    assert!(w.borrow().visible.iter().all(|v| *v), "hiding is paused");
    // The paused sweep gave the "post again" permission back.
    assert!(r.handle(Event::SettingChange, 5_300).post_sweep);
}

#[test]
fn reveal_changes_neither_the_auto_hide_setting_nor_the_state_file() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000); // writes auto-hide on once
    r.handle(Event::Timer, 1300);
    r.handle(Event::Timer, 3300);
    let (sets, file) = (w.borrow().sets, w.borrow().file.clone());
    r.reveal_start(5_000, false, None);
    r.handle(Event::SettingChange, 5_100);
    r.handle(Event::Check, 5_100);
    r.handle(Event::Sweep, 5_100);
    r.foreground_changed(5_150, Surface::Taskbar);
    r.foreground_changed(5_200, Surface::Other);
    assert_eq!(w.borrow().sets, sets, "no ABM_SETSTATE");
    assert_eq!(
        w.borrow().file,
        file,
        "the state file keeps the original value"
    );
}

#[test]
fn the_focus_goes_to_the_taskbar_on_its_first_show_event_once() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    assert_eq!(
        w.borrow().focused,
        0,
        "the windows were hidden: wait until explorer has shown them"
    );
    r.handle(Event::Show, 5_010);
    r.handle(Event::Show, 5_020);
    assert_eq!(w.borrow().focused, 1);
}

#[test]
fn the_focus_goes_at_once_when_the_taskbars_are_visible_already() {
    let w = world(false, 1); // a guard that has not hidden anything yet
    let mut r = reactor(&w);
    r.reveal_start(0, false, None);
    assert_eq!(w.borrow().focused, 1);
    r.handle(Event::Show, 10);
    assert_eq!(w.borrow().focused, 1);
}

#[test]
fn the_focus_request_goes_to_the_monitor_of_the_request() {
    let w = world(false, 2);
    let mut r = reactor(&w);
    r.reveal_start(0, false, Some((2_500, 300)));
    assert_eq!(w.borrow().focus_points, [Some((2_500, 300))]);
    r.reveal_start(2_000, false, None);
    assert_eq!(w.borrow().focus_points, [Some((2_500, 300)), None]);
}

#[test]
fn repeated_reveal_starts_cannot_take_the_focus_in_a_loop() {
    let w = world(false, 1);
    let mut r = reactor(&w);
    r.reveal_start(0, false, None);
    r.reveal_start(300, false, None);
    r.reveal_start(999, false, None);
    assert_eq!(w.borrow().focused, 1, "one request per focus interval");
    r.reveal_start(1_000, false, None);
    assert_eq!(w.borrow().focused, 2);
    // The skipped request is gone, not postponed: a show event later does not take the focus either.
    r.reveal_start(1_200, false, None);
    r.handle(Event::Show, 1_300);
    assert_eq!(w.borrow().focused, 2);
}

#[test]
fn a_rediscovery_or_display_change_sends_the_focus_request_that_is_still_owed() {
    for ev in [Event::Rediscover, Event::DisplayChange] {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        assert_eq!(
            w.borrow().focused,
            0,
            "{ev:?}: the taskbar is not shown yet"
        );
        r.handle(ev, 5_020);
        assert_eq!(w.borrow().focused, 1, "{ev:?}");
        r.handle(ev, 5_030);
        r.handle(Event::Show, 5_040);
        assert_eq!(w.borrow().focused, 1, "{ev:?}: once");
    }
    // Without a reveal nothing is focused.
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.handle(Event::Rediscover, 5_000);
    assert_eq!(w.borrow().focused, 0);
}

#[test]
fn a_late_rediscovery_drops_the_owed_focus_request_instead_of_sending_it() {
    use crate::reveal::RESYNC_FOCUS_MS;
    for ev in [Event::Rediscover, Event::DisplayChange] {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        // A display change a few seconds later is not part of our show: no focus, and the request is gone.
        r.handle(ev, 5_000 + RESYNC_FOCUS_MS + 1);
        assert_eq!(w.borrow().focused, 0, "{ev:?}");
        r.handle(Event::Show, 5_000 + RESYNC_FOCUS_MS + 2);
        assert_eq!(w.borrow().focused, 0, "{ev:?}: dropped, not postponed");
        assert!(r.reveal_active(), "{ev:?}: the reveal itself goes on");
    }
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.handle(Event::Rediscover, 5_000 + crate::reveal::RESYNC_FOCUS_MS);
    assert_eq!(
        w.borrow().focused,
        1,
        "exactly at the bound the request still goes out"
    );
}

#[test]
fn an_ignored_foreground_is_read_again_and_a_real_one_ends_the_reveal() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.foreground_changed(5_010, Surface::Taskbar);
    assert_eq!(r.next_deadline(), None);
    // A launcher gives a hidden window the foreground, then shows it without a new foreground event.
    r.foreground_changed(6_000, Surface::Ignored);
    assert_eq!(r.next_deadline(), Some(6_000 + crate::reveal::RECHECK_MS));
    // Not due yet: nothing is read.
    assert!(!r.handle(Event::Timer, 6_500).post_sweep && r.reveal_active());
    // Due, the window is still hidden: re-armed.
    r.handle(Event::Timer, 7_000);
    assert!(r.reveal_active());
    assert_eq!(r.next_deadline(), Some(8_000));
    // Now it is visible: an app window. The reveal ends with a sweep.
    w.borrow_mut().fg = Surface::Other;
    let fx = r.handle(Event::Timer, 8_000);
    assert!(fx.post_sweep && !r.reveal_active());
    assert_eq!(r.next_deadline(), None);
}

#[test]
fn an_ignored_foreground_that_goes_back_to_the_taskbar_keeps_the_reveal_and_stops_the_timer() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, true, None);
    r.foreground_changed(5_100, Surface::Ignored);
    assert!(r.next_deadline().is_some());
    w.borrow_mut().fg = Surface::Taskbar;
    let fx = r.handle(Event::Timer, 6_100);
    assert!(!fx.post_sweep && r.reveal_active());
    assert_eq!(
        r.next_deadline(),
        None,
        "no timer while the taskbar has the focus"
    );
}

#[test]
fn an_ignored_foreground_that_never_shows_ends_the_reveal_at_the_bound() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, true, None);
    r.foreground_changed(5_000, Surface::Ignored); // the window stays hidden: fg stays Ignored
    let mut t;
    loop {
        t = r
            .next_deadline()
            .expect("a re-check is armed while the reveal runs");
        let fx = r.handle(Event::Timer, t);
        if !r.reveal_active() {
            assert!(fx.post_sweep);
            break;
        }
        assert!(t < 5_000 + crate::reveal::REVEAL_TIMEOUT_MS, "bounded");
    }
    assert_eq!(t, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS);
    assert_eq!(r.next_deadline(), None);
}

#[test]
fn a_late_foreground_of_another_window_drops_the_focus_request() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    // An app took the focus 300 ms after the click: the taskbar's show event must not steal it back.
    r.foreground_changed(5_300, Surface::Other);
    r.handle(Event::Show, 5_310);
    assert_eq!(w.borrow().focused, 0);
    assert!(r.reveal_active(), "the timeout still ends the reveal");
    // The closing menu giving the focus back right away does not.
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.foreground_changed(5_050, Surface::Other);
    r.handle(Event::Show, 5_060);
    assert_eq!(w.borrow().focused, 1);
}

#[test]
fn the_foreground_leaving_the_taskbar_hides_again_with_a_sweep() {
    let w = world(true, 2);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    // The closing menu gives the focus back to the app first: still revealed.
    assert_eq!(
        r.foreground_changed(5_010, Surface::Other),
        Effects::default()
    );
    assert!(r.reveal_active());
    // The taskbar, then its flyout, keep it; so does a hidden window (an app before its tray menu).
    assert_eq!(
        r.foreground_changed(5_020, Surface::Taskbar),
        Effects::default()
    );
    assert_eq!(
        r.foreground_changed(5_030, Surface::Taskbar),
        Effects::default()
    );
    assert_eq!(
        r.foreground_changed(5_040, Surface::Ignored),
        Effects::default()
    );
    assert!(r.reveal_active());
    // An app takes the focus: the reveal ends and one sweep is posted.
    let fx = r.foreground_changed(5_050, Surface::Other);
    assert!(fx.post_sweep && !r.reveal_active());
    r.handle(Event::Sweep, 9_000);
    assert!(all_hidden(&w));
}

#[test]
fn the_hide_after_a_reveal_is_no_fight_evidence() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    // Many shows during the reveal (ours, and explorer's slide-in) must not push the breaker towards back-off.
    for round in 0..6u64 {
        r.reveal_start(5_000 + round * 1_000, false, None);
        for _ in 0..4 {
            r.handle(Event::Show, 5_000 + round * 1_000 + 1);
        }
        r.foreground_changed(5_000 + round * 1_000 + 2, Surface::Taskbar);
        r.foreground_changed(5_000 + round * 1_000 + 3, Surface::Other);
        r.handle(Event::Sweep, 5_500 + round * 1_000);
        assert!(all_hidden(&w), "round {round}");
    }
    assert!(!r.timers.is_armed(TimerKind::Backoff));
}

#[test]
fn the_timeout_ends_a_reveal_the_taskbar_never_got_the_focus_in() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    assert_eq!(
        r.next_deadline(),
        Some(5_000 + crate::reveal::REVEAL_TIMEOUT_MS)
    );
    let fx = r.handle(Event::Timer, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS);
    assert!(fx.post_sweep && !r.reveal_active());
    r.handle(Event::Sweep, 15_100);
    assert!(all_hidden(&w));
    assert_eq!(r.reveal.deadline(), None);
}

#[test]
fn no_timeout_while_the_taskbar_has_the_focus() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.foreground_changed(5_001, Surface::Taskbar);
    assert_eq!(r.next_deadline(), None, "no OS timer needed");
    r.handle(Event::Timer, 600_000);
    assert!(r.reveal_active());
}

#[test]
fn reveal_false_hides_again_and_without_a_reveal_it_does_nothing() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    assert_eq!(r.reveal_stop(), Effects::default());
    r.reveal_start(5_000, false, None);
    let fx = r.reveal_stop();
    assert!(fx.post_sweep && !r.reveal_active());
    r.handle(Event::Sweep, 5_100);
    assert!(all_hidden(&w));
    assert_eq!(r.reveal.deadline(), None);
}

#[test]
fn a_second_reveal_start_renews_the_timeout() {
    let w = world(true, 1);
    let mut r = hidden_guard(&w);
    r.reveal_start(5_000, false, None);
    r.reveal_start(9_000, false, None);
    assert_eq!(
        r.next_deadline(),
        Some(9_000 + crate::reveal::REVEAL_TIMEOUT_MS)
    );
    assert!(
        !r.handle(Event::Timer, 5_000 + crate::reveal::REVEAL_TIMEOUT_MS)
            .post_sweep
    );
    assert!(r.reveal_active());
}

#[test]
fn quit_during_a_reveal_restores_as_usual() {
    let w = world(false, 2);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 1000);
    r.reveal_start(5_000, false, None);
    let report = r.shutdown().unwrap();
    assert!(report.complete());
    assert!(!r.reveal_active());
    assert_eq!(r.next_deadline(), None);
    assert!(!w.borrow().autohide, "the original auto-hide value is back");
    assert!(w.borrow().visible.iter().all(|v| *v));
    assert!(w.borrow().file.is_none());
}

#[test]
fn explorer_restarting_ends_a_reveal() {
    for ev in [Event::TaskbarCreated, Event::ShellExited] {
        let w = world(true, 1);
        let mut r = hidden_guard(&w);
        r.reveal_start(5_000, false, None);
        r.handle(ev, 5_100);
        assert!(!r.reveal_active(), "{ev:?}");
        assert_eq!(r.reveal.deadline(), None, "{ev:?}");
    }
}
