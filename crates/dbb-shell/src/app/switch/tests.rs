use super::*;
use crate::bar::Rect;
use crate::switcher::{Gate, Options};

fn monitor(device: &str, handle: isize, left: i32, right: i32) -> MonitorDesc {
    MonitorDesc {
        device: device.into(),
        handle,
        rect: Rect {
            left,
            top: 0,
            right,
            bottom: 1080,
        },
        dpi: 96,
        refresh_hz: 60,
        primary: left == 0,
    }
}

/// A state whose thread runs its loop and touches no hook.
fn state() -> SwitchState {
    SwitchState::with_hook(Switcher::with_options(Options {
        hook: false,
        notify: None,
    }))
}

fn gate(s: &SwitchState) -> Gate {
    s.hook.gate()
}

#[test]
fn the_thread_is_wanted_with_the_setting_on_and_the_session_not_locked() {
    assert!(wanted(true, false));
    assert!(!wanted(true, true));
    assert!(!wanted(false, false));
    assert!(!wanted(false, true));
}

#[test]
fn the_hook_follows_enabled_locked_fullscreen_and_in_fullscreen() {
    let monitors = [monitor("A", 1, 0, 1920)];
    for bits in 0..16u32 {
        let (enabled, locked, fullscreen, in_fullscreen) =
            (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        let mut s = state();
        s.set_settings(enabled, in_fullscreen);
        s.set_locked(locked);
        s.on_judged(&monitors, &[fullscreen], Some(1));
        assert_eq!(
            gate(&s).hook(),
            enabled && !locked && (in_fullscreen || !fullscreen),
            "enabled {enabled}, locked {locked}, fullscreen {fullscreen}, in_fullscreen {in_fullscreen}"
        );
        s.stop();
    }
}

#[test]
fn in_fullscreen_reaches_the_hook_only_with_the_switcher_on() {
    for (enabled, in_fullscreen) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = state();
        s.set_settings(enabled, in_fullscreen);
        assert_eq!(
            gate(&s).in_fullscreen,
            enabled && in_fullscreen,
            "enabled {enabled}, in_fullscreen {in_fullscreen}"
        );
        s.stop();
    }
}

#[test]
fn a_settings_change_starts_and_stops_the_thread_live() {
    let mut s = state();
    assert!(!s.hook.running());
    s.set_settings(true, false);
    assert!(s.hook.running());
    assert!(gate(&s).wanted);
    s.set_settings(false, false);
    assert!(!gate(&s).wanted);
    s.stop();
}

#[test]
fn lock_unwants_the_hook_and_unlock_wants_it_again() {
    let mut s = state();
    s.set_settings(true, false);
    s.on_session(WTS_SESSION_LOCK);
    assert!(!gate(&s).wanted);
    s.on_session(WTS_SESSION_UNLOCK);
    assert!(gate(&s).wanted);
    // Locked while the setting is off, unlocked: still not wanted.
    s.set_settings(false, false);
    s.on_session(WTS_SESSION_LOCK);
    s.on_session(WTS_SESSION_UNLOCK);
    assert!(!gate(&s).wanted);
    s.stop();
}

#[test]
fn the_settings_do_not_override_a_lock() {
    let mut s = state();
    s.set_settings(true, false);
    s.on_session(WTS_SESSION_LOCK);
    s.set_settings(true, true);
    assert!(
        !gate(&s).wanted,
        "a settings change while locked keeps it off"
    );
    s.stop();
}

#[test]
fn unlock_and_reconnects_install_the_hook_again_lock_does_not() {
    assert_eq!(
        session_effect(WTS_SESSION_LOCK),
        SessionEffect {
            locked: Some(true),
            reinstall: false
        }
    );
    assert_eq!(
        session_effect(WTS_SESSION_UNLOCK),
        SessionEffect {
            locked: Some(false),
            reinstall: true
        }
    );
    for reconnect in [1, 3, 5] {
        assert_eq!(
            session_effect(reconnect),
            SessionEffect {
                locked: None,
                reinstall: true
            },
            "{reconnect}"
        );
    }
    // Disconnect, logoff, remote control and the rest do nothing.
    for other in [2, 4, 6, 9, 10] {
        assert_eq!(session_effect(other), SessionEffect::default(), "{other}");
    }
}

#[test]
fn the_front_window_counts_by_its_own_monitor() {
    let monitors = [monitor("A", 11, 0, 1920), monitor("B", 22, 1920, 3840)];
    // A game on the second monitor, the focus on it: fullscreen in front.
    assert!(front_fullscreen(&monitors, &[false, true], Some(22)));
    // The same game, but the user works on the first monitor: the front window is not the game.
    assert!(!front_fullscreen(&monitors, &[false, true], Some(11)));
    assert!(front_fullscreen(&monitors, &[true, false], Some(11)));
    assert!(!front_fullscreen(&monitors, &[false, false], Some(11)));
}

#[test]
fn no_foreground_monitor_or_an_unknown_one_is_not_fullscreen() {
    let monitors = [monitor("A", 11, 0, 1920)];
    assert!(!front_fullscreen(&monitors, &[true], None));
    assert!(!front_fullscreen(&monitors, &[true], Some(99)));
    assert!(!front_fullscreen(&[], &[], Some(11)));
}

#[test]
fn a_fullscreen_front_window_drops_the_hook_and_leaving_it_brings_it_back() {
    let monitors = [monitor("A", 1, 0, 1920)];
    let mut s = state();
    s.set_settings(true, false);
    assert!(gate(&s).hook());
    s.on_judged(&monitors, &[true], Some(1));
    assert!(gate(&s).wanted && !gate(&s).hook());
    s.on_judged(&monitors, &[false], Some(1));
    assert!(gate(&s).hook());
    // With the setting for fullscreen apps on, the hook stays.
    s.set_settings(true, true);
    s.on_judged(&monitors, &[true], Some(1));
    assert!(gate(&s).hook());
    s.stop();
}

#[test]
fn resume_and_display_changes_reinstall_only_what_runs() {
    let mut s = state();
    // Nothing runs: nothing happens.
    s.reinstall();
    assert!(!s.hook.running());
    s.set_settings(true, false);
    s.reinstall();
    assert!(s.hook.running());
    s.stop();
}
