use super::*;

// --- 3.7: the Windows taskbar stays until the UI shows a bar ---------------------------------------------------

/// A guard whose UI just started (a slow GPU start: no bar yet), the sweep of `start` posted but not yet run.
fn waiting_guard(w: &W) -> Reactor<FakeShell, FakeStore> {
    let mut r = reactor(w);
    r.start();
    r.ui_started(100);
    r
}

#[test]
fn nothing_is_hidden_while_the_ui_shows_no_bar() {
    let w = world(false, 2);
    let mut r = waiting_guard(&w);
    assert!(r.ui_waiting());
    // The first sweep (posted by `start`), the triggers and every timer leave the taskbar and the setting alone.
    for ev in [
        Event::Sweep,
        Event::SettingChange,
        Event::Check,
        Event::Show,
        Event::DisplayChange,
        Event::Sweep,
        Event::Resume,
    ] {
        r.handle(ev, 200);
    }
    r.handle(Event::Sweep, 250);
    r.handle(Event::Timer, 30_000);
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "the Windows taskbar is the user's taskbar"
    );
    assert_eq!(
        w.borrow().sets,
        0,
        "no ABM_SETSTATE: auto-hide is not turned on either"
    );
    // The paused sweeps gave the "post again" permission back.
    assert!(r.handle(Event::SettingChange, 31_000).post_sweep);
}

#[test]
fn the_ui_saying_ready_hides_the_taskbar_with_one_sweep() {
    let w = world(false, 2);
    let mut r = waiting_guard(&w);
    r.handle(Event::Sweep, 200);
    assert!(w.borrow().visible.iter().all(|v| *v));
    let fx = r.ui_ready();
    assert!(fx.post_sweep, "the hide the wait held back is asked for");
    assert!(!r.ui_waiting());
    r.handle(Event::Sweep, 17_000);
    assert!(
        all_hidden(&w),
        "hidden once the UI shows a bar, 17 s after it started"
    );
    assert!(
        w.borrow().autohide,
        "the auto-hide write the wait held back goes out now"
    );
    // Not evidence of a fight with explorer: the shows during the wait were ours.
    assert!(!r.guard_mut().policy_mut().in_backoff(17_000));
}

#[test]
fn ready_without_a_waiting_ui_changes_nothing() {
    let w = world(true, 1);
    let mut r = reactor(&w); // guard only: no UI was started
    r.start();
    assert!(!r.ui_waiting());
    assert_eq!(r.ui_ready(), Effects::default());
    r.handle(Event::Sweep, 0);
    assert!(
        all_hidden(&w),
        "the guard without a UI hides as it always did"
    );
}

#[test]
fn a_ui_that_exits_gives_the_taskbar_back_until_the_next_one_shows_a_bar() {
    let w = world(true, 2);
    let mut r = hidden_guard(&w);
    r.ui_started(5_000);
    r.ui_ready();
    r.handle(Event::Sweep, 5_100); // already hidden: nothing to do
    r.ui_down(); // the UI crashed
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "no dbb bar on the screen: the Windows taskbar is shown"
    );
    assert!(r.ui_waiting());
    assert_eq!(r.ui_wait.deadline(), None, "no running UI to wait for");
    r.handle(Event::Show, 5_200);
    r.handle(Event::Sweep, 5_300);
    assert!(
        w.borrow().visible.iter().all(|v| *v),
        "it stays while the respawn is pending"
    );
    assert_eq!(
        r.ui_ready(),
        Effects::default(),
        "a message of the dead UI still in flight is ignored"
    );
    r.ui_started(10_000); // the respawn
    assert!(r.ui_ready().post_sweep);
    r.handle(Event::Sweep, 10_400);
    assert!(all_hidden(&w));
}

#[test]
fn a_ui_that_never_shows_a_bar_is_terminated_at_the_deadline() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    let deadline = 100 + crate::supervise::UI_READY_TIMEOUT_MS;
    assert_eq!(r.next_deadline(), Some(deadline));
    assert!(!r.handle(Event::Timer, deadline - 1).kill_ui);
    let fx = r.handle(Event::Timer, deadline);
    assert!(
        fx.kill_ui,
        "the guard asks for the UI's termination: its exit goes through the respawn policy"
    );
    assert!(
        w.borrow().visible[0],
        "the Windows taskbar was never hidden"
    );
    assert_eq!(r.next_deadline(), None);
    assert!(!r.handle(Event::Timer, deadline + 1).kill_ui, "once");
}

#[test]
fn a_resume_during_the_start_gives_the_ui_a_new_deadline() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    // The machine slept through the first deadline (100 + 90 s) and wakes at 500 s.
    let woke = 500_000;
    assert!(!r.handle(Event::Resume, woke).kill_ui);
    let deadline = woke + crate::supervise::UI_READY_TIMEOUT_MS;
    assert_eq!(r.next_deadline(), Some(deadline));
    assert!(
        !r.handle(Event::Timer, deadline - 1).kill_ui,
        "a healthy UI is not killed at the resume"
    );
    assert!(
        r.handle(Event::Timer, deadline).kill_ui,
        "a UI still without a bar after the full wait is"
    );
    assert!(
        w.borrow().visible[0],
        "the Windows taskbar stayed all along"
    );
}

#[test]
fn a_ready_ui_is_never_terminated_for_being_slow() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    r.ui_ready();
    assert_eq!(r.next_deadline(), None);
    assert!(!r.handle(Event::Timer, u64::MAX / 2).kill_ui);
}

#[test]
fn a_reveal_during_the_wait_ends_without_hiding() {
    let w = world(false, 1);
    let mut r = waiting_guard(&w);
    r.reveal_start(1_000, false, None);
    r.reveal_stop();
    r.handle(Event::Sweep, 1_100);
    assert!(
        w.borrow().visible[0],
        "the end of the reveal asks for a sweep, which the wait still holds back"
    );
}

#[test]
fn quit_while_the_ui_waits_restores_as_usual() {
    let w = world(false, 2);
    let mut r = waiting_guard(&w);
    let report = r.shutdown().unwrap();
    assert!(report.complete());
    assert!(w.borrow().visible.iter().all(|v| *v));
    assert!(w.borrow().file.is_none());
}

#[test]
fn idle_reactor_has_no_deadline_after_a_quiet_start() {
    let w = world(true, 1);
    let mut r = reactor(&w);
    r.start();
    r.handle(Event::Sweep, 0);
    r.handle(Event::Timer, 300);
    r.handle(Event::Timer, 2300);
    assert_eq!(r.next_deadline(), None);
}
