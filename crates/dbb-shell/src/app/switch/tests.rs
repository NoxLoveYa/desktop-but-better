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
fn the_log_names_a_launcher_that_stands_down_over_a_fullscreen_app_and_comes_back() {
    let inactive = fullscreen_note(false, true, false).unwrap();
    assert!(inactive.contains("launcher inactive (fullscreen"));
    assert!(fullscreen_note(true, false, false)
        .unwrap()
        .contains("launcher active again"));
    assert_eq!(fullscreen_note(false, false, false), None);
    assert_eq!(
        fullscreen_note(true, true, false),
        None,
        "said once, not at every judgement"
    );
}

#[test]
fn the_log_says_the_launcher_stays_active_over_a_fullscreen_app_with_the_setting_on() {
    assert_eq!(
        fullscreen_note(false, true, true),
        Some("launcher stays active over the fullscreen app (launcher.in_fullscreen)")
    );
    // It never stood down, so there is nothing to say when the game leaves.
    assert_eq!(fullscreen_note(true, false, true), None);
    assert_eq!(fullscreen_note(true, true, true), None);
    assert_eq!(fullscreen_note(false, false, true), None);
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

// --- the launcher on the one hook (`docs/start-launcher.md` 2.4, 2.8) --------------------------------------------------

fn sticky_off() -> bool {
    false
}

fn sticky_on() -> bool {
    true
}

/// A state whose thread runs its loop and touches no hook, with Sticky Keys read by `sticky`.
fn state_with(sticky: fn() -> bool) -> SwitchState {
    SwitchState::with_hook(
        Switcher::with_options(Options {
            hook: false,
            notify: None,
        })
        .with_sticky(sticky),
    )
}

#[test]
fn the_launcher_is_wanted_with_the_setting_on_and_the_session_not_locked() {
    assert!(launcher_wanted(true, false));
    assert!(!launcher_wanted(true, true));
    assert!(!launcher_wanted(false, false));
    assert!(!launcher_wanted(false, true));
}

/// The gate truth table: switcher setting x launcher setting x locked x fullscreen front x `switcher.in_fullscreen` x
/// Sticky Keys x `launcher.in_fullscreen`.
#[test]
fn the_gate_truth_table() {
    let monitors = [monitor("A", 1, 0, 1920)];
    for bits in 0..128u32 {
        let (enabled, launcher, locked, fullscreen, in_fullscreen, sticky, launcher_fs) = (
            bits & 1 != 0,
            bits & 2 != 0,
            bits & 4 != 0,
            bits & 8 != 0,
            bits & 16 != 0,
            bits & 32 != 0,
            bits & 64 != 0,
        );
        let mut s = state_with(if sticky { sticky_on } else { sticky_off });
        s.set_settings(enabled, in_fullscreen);
        s.set_launcher_in_fullscreen(launcher_fs);
        s.set_launcher(launcher);
        s.set_locked(locked);
        s.on_judged(&monitors, &[fullscreen], Some(1));
        let why = format!(
            "switcher {enabled}, launcher {launcher}, locked {locked}, fullscreen {fullscreen}, in_fullscreen {in_fullscreen}, sticky {sticky}, launcher.in_fullscreen {launcher_fs}"
        );
        let switcher_hook = enabled && !locked && (in_fullscreen || !fullscreen);
        let on = launcher && !locked;
        // `launcher.in_fullscreen` counts only with the launcher and its Win key on (`launcher`).
        let active = on && (launcher_fs || !fullscreen) && !sticky;
        assert_eq!(s.hook.launcher_gate().on, on, "{why}");
        assert_eq!(s.hook.launcher_gate().active(), active, "{why}");
        assert_eq!(gate(&s).hook(), switcher_hook, "{why}");
        assert_eq!(s.hook.hook_is_wanted(), switcher_hook || active, "{why}");
        assert_eq!(
            s.hook.thread_is_wanted(),
            (enabled && !locked) || on,
            "{why}"
        );
        s.stop();
    }
}

#[test]
fn a_fullscreen_app_in_front_takes_the_hook_from_the_launcher_even_with_in_fullscreen_on() {
    let monitors = [monitor("A", 1, 0, 1920)];
    let mut s = state_with(sticky_off);
    s.set_settings(true, true);
    s.set_launcher(true);
    assert!(s.hook.launcher_gate().active());
    s.on_judged(&monitors, &[true], Some(1));
    assert!(gate(&s).hook(), "the switcher keeps the hook over the game");
    assert!(!s.hook.launcher_gate().active(), "the Win machine does not");
    s.on_judged(&monitors, &[false], Some(1));
    assert!(s.hook.launcher_gate().active());
    s.stop();
}

#[test]
fn launcher_in_fullscreen_keeps_the_win_machine_and_the_hook_over_a_fullscreen_app() {
    let monitors = [monitor("A", 1, 0, 1920)];
    let mut s = state_with(sticky_off);
    // Off (the default): a game in front takes the machine and the hook, with the switcher off too.
    s.set_settings(false, false);
    s.set_launcher(true);
    s.on_judged(&monitors, &[true], Some(1));
    assert!(!s.hook.launcher_gate().active() && !s.hook.hook_is_wanted());
    // Turned on while the game is in front: the machine and the hook come back there.
    s.set_launcher_in_fullscreen(true);
    assert!(s.hook.launcher_gate().active() && s.hook.hook_is_wanted());
    assert!(!gate(&s).hook(), "the switcher's own rule is not touched");
    // Leaving the game and coming back: it stays active throughout.
    s.on_judged(&monitors, &[false], Some(1));
    assert!(s.hook.launcher_gate().active());
    s.on_judged(&monitors, &[true], Some(1));
    assert!(s.hook.launcher_gate().active());
    // Turned off again with the game in front: it stands down.
    s.set_launcher_in_fullscreen(false);
    assert!(!s.hook.launcher_gate().active() && !s.hook.hook_is_wanted());
    s.stop();
}

#[test]
fn launcher_in_fullscreen_counts_only_with_the_launcher_and_its_win_key_on() {
    let monitors = [monitor("A", 1, 0, 1920)];
    let mut s = state_with(sticky_off);
    s.set_launcher_in_fullscreen(true);
    s.on_judged(&monitors, &[true], Some(1));
    assert!(!s.hook.launcher_gate().in_fullscreen, "the launcher is off");
    assert!(!s.hook.launcher_gate().active() && !s.hook.thread_is_wanted());
    s.set_launcher(true);
    assert!(s.hook.launcher_gate().in_fullscreen && s.hook.launcher_gate().active());
    s.set_launcher(false);
    assert!(!s.hook.launcher_gate().in_fullscreen && !s.hook.launcher_gate().active());
    // Sticky Keys and a lock still keep it out over a game.
    let mut s = state_with(sticky_on);
    s.set_launcher_in_fullscreen(true);
    s.set_launcher(true);
    s.on_judged(&monitors, &[true], Some(1));
    assert!(!s.hook.launcher_gate().active(), "Sticky Keys");
    s.stop();
}

#[test]
fn the_launcher_alone_runs_the_thread_and_the_hook_with_the_switcher_off() {
    let mut s = state_with(sticky_off);
    s.set_settings(false, false);
    assert!(!s.hook.running());
    s.set_launcher(true);
    assert!(s.hook.running());
    assert!(!gate(&s).hook() && s.hook.hook_is_wanted());
    s.set_launcher(false);
    assert!(!s.hook.hook_is_wanted());
    s.stop();
}

#[test]
fn sticky_keys_keep_the_launcher_out_and_are_read_where_the_gate_is_recomputed() {
    let mut s = state_with(sticky_on);
    s.set_launcher(true);
    assert!(s.hook.launcher_gate().on && s.hook.launcher_gate().sticky);
    assert!(!s.hook.launcher_gate().active());
    assert!(!s.hook.hook_is_wanted());
    s.stop();
    // With the launcher off Sticky Keys is not read at all (the fact is cleared).
    let mut s = state_with(sticky_on);
    s.set_settings(true, false);
    assert!(!s.hook.launcher_gate().sticky);
    s.stop();
}

static STICKY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn sticky_flag() -> bool {
    STICKY.load(std::sync::atomic::Ordering::SeqCst)
}

#[test]
fn a_sticky_keys_change_is_read_again_by_the_refresh_and_moves_the_gate_both_ways() {
    use std::sync::atomic::Ordering::SeqCst;
    STICKY.store(false, SeqCst);
    let mut s = state_with(sticky_flag);
    s.set_launcher(true);
    assert!(s.hook.launcher_gate().active() && s.hook.hook_is_wanted());
    // The owner turns Sticky Keys on: nothing changes until the app hears `WM_SETTINGCHANGE` and refreshes.
    STICKY.store(true, SeqCst);
    assert!(s.hook.launcher_gate().active(), "stale until refreshed");
    s.refresh_sticky();
    assert!(s.hook.launcher_gate().sticky && !s.hook.launcher_gate().active());
    assert!(!s.hook.hook_is_wanted());
    assert!(s.hook.thread_is_wanted(), "the thread stays parked");
    // And off again.
    STICKY.store(false, SeqCst);
    s.refresh_sticky();
    assert!(s.hook.launcher_gate().active() && s.hook.hook_is_wanted());
    // With the launcher off the fact is not read.
    s.set_launcher(false);
    STICKY.store(true, SeqCst);
    s.refresh_sticky();
    assert!(!s.hook.launcher_gate().sticky);
    s.stop();
}

#[test]
fn a_lock_takes_the_launcher_and_an_unlock_gives_it_back() {
    let mut s = state_with(sticky_off);
    s.set_launcher(true);
    s.on_session(WTS_SESSION_LOCK);
    assert!(!s.hook.launcher_gate().on && !s.hook.thread_is_wanted());
    s.on_session(WTS_SESSION_UNLOCK);
    assert!(s.hook.launcher_gate().active() && s.hook.running());
    // A setting changed while locked keeps it off.
    s.on_session(WTS_SESSION_LOCK);
    s.set_launcher(true);
    assert!(!s.hook.launcher_gate().on);
    s.stop();
}
