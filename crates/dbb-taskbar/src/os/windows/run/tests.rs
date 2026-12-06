use super::*;
use crate::events;
use ::windows::Win32::UI::WindowsAndMessaging as w32;

#[test]
fn message_numbers_of_the_pure_layer_are_the_os_values() {
    assert_eq!(events::WM_CLOSE, w32::WM_CLOSE);
    assert_eq!(events::WM_QUERYENDSESSION, w32::WM_QUERYENDSESSION);
    assert_eq!(events::WM_ENDSESSION, w32::WM_ENDSESSION);
    assert_eq!(
        events::ENDSESSION_CLOSEAPP,
        w32::ENDSESSION_CLOSEAPP as usize
    );
    assert_eq!(events::WM_SETTINGCHANGE, w32::WM_SETTINGCHANGE);
    assert_eq!(events::WM_DISPLAYCHANGE, w32::WM_DISPLAYCHANGE);
    assert_eq!(events::WM_TIMER, w32::WM_TIMER);
    assert_eq!(events::WM_POWERBROADCAST, w32::WM_POWERBROADCAST);
    assert_eq!(events::WM_HOTKEY, w32::WM_HOTKEY);
    assert_eq!(events::WM_APP, w32::WM_APP);
    assert_eq!(
        events::PBT_APMRESUMEAUTOMATIC,
        w32::PBT_APMRESUMEAUTOMATIC as usize
    );
}

#[test]
fn an_unanswered_start_retries_on_settings_and_resume_but_a_plain_wait_does_not() {
    for ev in [
        Event::TaskbarCreated,
        Event::Show,
        Event::Rediscover,
        Event::DisplayChange,
    ] {
        assert!(
            retries_start(ev, false) && retries_start(ev, true),
            "{ev:?}"
        );
    }
    assert!(!retries_start(Event::SettingChange, false) && !retries_start(Event::Resume, false));
    assert!(retries_start(Event::SettingChange, true) && retries_start(Event::Resume, true));
    // Never the timer.
    assert!(!retries_start(Event::Timer, true));
}

#[test]
fn a_retired_guard_retries_an_incomplete_restore_on_explorer_events_only() {
    for ev in [Event::TaskbarCreated, Event::SettingChange, Event::Resume] {
        assert!(retries_restore(ev), "{ev:?}");
    }
    assert!(
        !retries_restore(Event::Timer)
            && !retries_restore(Event::Show)
            && !retries_restore(Event::Sweep)
    );
}

#[test]
fn stop_asks_a_ui_that_is_not_leaving_and_waits_only_when_it_could_ask() {
    // Already leaving (DBB_QUIT_ALL): its grace, no second request.
    assert_eq!(stop_grace_ms(500, || panic!("no request")), 500);
    // `dbb --quit`, Ctrl+C, logoff: asked, then the quit grace.
    assert_eq!(stop_grace_ms(0, || true), QUIT_GRACE_MS);
    // No window to ask (still starting): terminated at once.
    assert_eq!(stop_grace_ms(0, || false), 0);
    // The grace, the 1 s kill wait and the 0.5 s bar removal, plus ONE bounded app-bar send of the restore, fit the
    // console handler's wait. The restore sends two (`ABM_GETSTATE`, `ABM_SETSTATE`): with both slow the total is
    // 2 s + 2 x SEND_TIMEOUT_MS, over the wait. No deadline can fix that (the two sends alone are the whole wait), so
    // the handler returns at its limit, the main thread's restore goes on and the watchdog is the net.
    const {
        assert!(
            QUIT_GRACE_MS + 1000 + 500 + super::super::appbar_wire::SEND_TIMEOUT_MS
                <= crate::guarantees::CONSOLE_RESTORE_WAIT_MS
        )
    };
}

#[test]
fn an_error_from_the_start_keeps_the_unanswered_flag() {
    let err = || -> Result<StartResult> { Err(Error::StateFile("x".into())) };
    assert!(
        unanswered_after(true, &err()),
        "the settings/resume retry is not lost"
    );
    assert!(!unanswered_after(false, &err()));
    assert!(unanswered_after(false, &Ok(StartResult::NoAnswer)));
    for was in [false, true] {
        assert!(!unanswered_after(was, &Ok(StartResult::NoTaskbar)));
        assert!(!unanswered_after(
            was,
            &Ok(StartResult::Started(Effects::default()))
        ));
        assert!(!unanswered_after(was, &Ok(StartResult::AnotherInstance)));
    }
}

#[test]
fn the_start_retry_backs_off_once_per_step_then_stops() {
    let mut b = StartBackoff::default();
    let mut now = 10_000u64;
    for ms in [1000u64, 2000, 4000, 8000, 16_000, 30_000] {
        b.arm(now);
        assert_eq!(b.due, Some(now + ms));
        assert!(!b.take_due(now + ms - 1), "not before it is due");
        assert!(b.take_due(now + ms), "due once");
        assert!(!b.take_due(now + ms + 1), "and not again: a one-shot");
        now += ms;
    }
    b.arm(now);
    assert_eq!(b.due, None, "the steps are used up: no more timed retries");
    // A start that went through (or no taskbar) starts the steps over.
    b.clear();
    b.arm(now);
    assert_eq!(b.due, Some(now + 1000));
}

#[test]
fn a_null_window_is_not_a_taskbar_candidate() {
    assert!(!wnd::is_taskbar_candidate(0, false));
    assert!(!wnd::is_taskbar_candidate(0, true));
}
