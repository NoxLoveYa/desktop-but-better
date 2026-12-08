use super::*;

fn gate(wanted: bool, fullscreen: bool, in_fullscreen: bool) -> Gate {
    Gate {
        wanted,
        fullscreen,
        in_fullscreen,
    }
}

// --- the gate --------------------------------------------------------------------------------------------------------

#[test]
fn the_hook_is_never_installed_while_the_switcher_is_not_wanted() {
    for fullscreen in [false, true] {
        for in_fullscreen in [false, true] {
            assert!(!gate(false, fullscreen, in_fullscreen).hook());
        }
    }
}

#[test]
fn the_hook_is_installed_when_wanted_and_nothing_is_fullscreen() {
    assert!(gate(true, false, false).hook());
    assert!(gate(true, false, true).hook());
}

#[test]
fn a_fullscreen_app_in_front_removes_the_hook_unless_asked_otherwise() {
    assert!(!gate(true, true, false).hook());
    assert!(gate(true, true, true).hook());
}

// --- the thread's life -----------------------------------------------------------------------------------------------

#[test]
fn nothing_runs_until_the_switcher_is_wanted() {
    let mut l = Life::new();
    assert_eq!(l.sync(false), None);
    assert!(!l.alive());
}

#[test]
fn wanting_it_starts_generation_one_once() {
    let mut l = Life::new();
    assert_eq!(l.sync(true), Some(Act::Spawn { gen: 1 }));
    assert_eq!(l.sync(true), None);
    assert!(l.alive());
    assert!(!l.ready());
    assert!(l.on_ready(1));
    assert!(l.ready());
}

#[test]
fn not_wanting_it_asks_the_thread_to_quit_once() {
    let mut l = Life::new();
    l.sync(true);
    l.on_ready(1);
    assert_eq!(l.sync(false), Some(Act::Quit));
    assert_eq!(l.sync(false), None);
    // Still alive until its EV_ENDED.
    assert!(l.alive());
    let e = l.on_ended(1, false);
    assert_eq!(
        e,
        Ended {
            act: None,
            unexpected: false,
            old: false
        }
    );
    assert!(!l.alive());
}

#[test]
fn a_stop_before_the_thread_is_ready_ends_with_one_ended() {
    let mut l = Life::new();
    l.sync(true);
    assert_eq!(l.sync(false), Some(Act::Quit));
    assert!(!l.ready());
    let first = l.on_ended(1, false);
    assert!(!first.old && !first.unexpected);
    // A second EV_ENDED of the same thread changes nothing.
    assert!(l.on_ended(1, false).old);
    assert!(!l.alive());
}

#[test]
fn wanted_again_while_ending_starts_the_next_thread_only_after_the_old_one_ended() {
    let mut l = Life::new();
    l.sync(true);
    l.on_ready(1);
    l.sync(false);
    // The wish returns before EV_ENDED: no second thread yet.
    assert_eq!(l.sync(true), None);
    let e = l.on_ended(1, true);
    assert_eq!(e.act, Some(Act::Spawn { gen: 2 }));
    assert!(l.alive());
    assert_eq!(l.gen(), 2);
}

#[test]
fn a_stop_after_the_respawn_asks_the_new_thread_to_quit() {
    let mut l = Life::new();
    l.sync(true);
    l.sync(false);
    assert_eq!(l.on_ended(1, true).act, Some(Act::Spawn { gen: 2 }));
    assert_eq!(l.sync(false), Some(Act::Quit));
}

#[test]
fn an_old_generation_is_ignored() {
    let mut l = Life::new();
    l.sync(true);
    l.sync(false);
    let e = l.on_ended(1, true);
    assert_eq!(e.act, Some(Act::Spawn { gen: 2 }));
    // Generation 1's ready and ended posts arrive late, after generation 2 started.
    assert!(!l.on_ready(1));
    assert!(l.on_ended(1, true).old);
    assert!(l.alive());
    assert_eq!(l.gen(), 2);
}

#[test]
fn a_thread_that_ends_by_itself_is_reported_and_not_started_again() {
    let mut l = Life::new();
    l.sync(true);
    l.on_ready(1);
    let e = l.on_ended(1, true);
    assert!(e.unexpected);
    assert_eq!(e.act, None);
    assert!(!l.alive());
    // The next change of the wish starts a new one.
    assert_eq!(l.sync(true), Some(Act::Spawn { gen: 2 }));
}

#[test]
fn a_thread_that_could_not_be_started_leaves_the_state_stopped() {
    let mut l = Life::new();
    assert_eq!(l.sync(true), Some(Act::Spawn { gen: 1 }));
    l.spawn_failed();
    assert!(!l.alive());
    assert_eq!(l.sync(true), Some(Act::Spawn { gen: 2 }));
}

// --- the launcher's gate (`docs/start-launcher.md` 2.4) --------------------------------------------------------------

fn launcher(on: bool, fullscreen: bool, sticky: bool) -> LauncherGate {
    launcher_in(on, fullscreen, sticky, false)
}

/// As [`launcher`] with `launcher.in_fullscreen` as given.
fn launcher_in(on: bool, fullscreen: bool, sticky: bool, in_fullscreen: bool) -> LauncherGate {
    LauncherGate {
        on,
        fullscreen,
        in_fullscreen,
        sticky,
    }
}

#[test]
fn the_launcher_is_active_only_when_on_without_a_fullscreen_front_and_without_sticky_keys() {
    for bits in 0..8u32 {
        let (on, fullscreen, sticky) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        assert_eq!(
            launcher(on, fullscreen, sticky).active(),
            on && !fullscreen && !sticky,
            "on {on}, fullscreen {fullscreen}, sticky {sticky}"
        );
    }
}

#[test]
fn launcher_in_fullscreen_lets_the_launcher_stay_active_over_a_fullscreen_app_and_nothing_else() {
    for bits in 0..16u32 {
        let (on, fullscreen, sticky, in_fullscreen) =
            (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        let l = launcher_in(on, fullscreen, sticky, in_fullscreen);
        assert_eq!(
            l.active(),
            on && (in_fullscreen || !fullscreen) && !sticky,
            "on {on}, fullscreen {fullscreen}, sticky {sticky}, in_fullscreen {in_fullscreen}"
        );
        // The flags the procedure reads, and the hook, follow it; the switcher (off here) is not moved.
        let none = gate(false, fullscreen, false);
        assert_eq!(active_flags(&none, &l).launcher, l.active());
        assert_eq!(hook_wanted(&none, &l), l.active());
        assert_eq!(thread_wanted(&none, &l), on);
    }
    // Over a game with the setting on, the Win machine and the hook stay, whether the switcher is on or off.
    let l = launcher_in(true, true, false, true);
    assert!(l.active() && hook_wanted(&gate(false, true, false), &l));
    assert_eq!(
        active_flags(&gate(false, true, false), &l),
        Active {
            switcher: false,
            launcher: true
        }
    );
}

#[test]
fn the_thread_and_the_hook_follow_the_switcher_or_the_launcher() {
    // switcher.wanted x fullscreen x in_fullscreen x launcher.on x sticky: the whole table.
    for bits in 0..32u32 {
        let (wanted, fullscreen, in_fullscreen, on, sticky) = (
            bits & 1 != 0,
            bits & 2 != 0,
            bits & 4 != 0,
            bits & 8 != 0,
            bits & 16 != 0,
        );
        let s = gate(wanted, fullscreen, in_fullscreen);
        let l = launcher(on, fullscreen, sticky);
        assert_eq!(thread_wanted(&s, &l), wanted || on, "{bits:#b}");
        let switcher_hook = wanted && (in_fullscreen || !fullscreen);
        let launcher_active = on && !fullscreen && !sticky;
        assert_eq!(
            hook_wanted(&s, &l),
            switcher_hook || launcher_active,
            "{bits:#b}"
        );
    }
}

#[test]
fn the_flags_the_procedure_reads_follow_the_gates_and_make_the_hook_wanted_exactly_when_either_is_set(
) {
    // `SWITCHER_ACTIVE` and `LAUNCHER_ACTIVE` as `Switcher::update` writes them: the whole table.
    for bits in 0..32u32 {
        let (wanted, fullscreen, in_fullscreen, on, sticky) = (
            bits & 1 != 0,
            bits & 2 != 0,
            bits & 4 != 0,
            bits & 8 != 0,
            bits & 16 != 0,
        );
        let s = gate(wanted, fullscreen, in_fullscreen);
        let l = launcher(on, fullscreen, sticky);
        let flags = active_flags(&s, &l);
        let why = format!("{bits:#b}");
        assert_eq!(
            flags.switcher,
            wanted && (in_fullscreen || !fullscreen),
            "{why}"
        );
        assert_eq!(flags.launcher, on && !fullscreen && !sticky, "{why}");
        assert_eq!(
            flags.switcher || flags.launcher,
            hook_wanted(&s, &l),
            "{why}"
        );
    }
    // Over a game with `in_fullscreen`: the switcher's machine runs, the launcher's does not.
    let flags = active_flags(&gate(true, true, true), &launcher(true, true, false));
    assert_eq!(
        flags,
        Active {
            switcher: true,
            launcher: false
        }
    );
}

#[test]
fn in_fullscreen_keeps_the_hook_for_the_switcher_never_the_launcher() {
    // A game in front, `switcher.in_fullscreen` on, both features on: the hook stays, the Win machine is inactive.
    let s = gate(true, true, true);
    let l = launcher(true, true, false);
    assert!(hook_wanted(&s, &l));
    assert!(s.hook() && !l.active());
    // The same with the switcher off: nothing holds the hook.
    let s = gate(false, true, true);
    assert!(!hook_wanted(&s, &l));
    assert!(
        thread_wanted(&s, &l),
        "the thread stays parked, ready for the game to end"
    );
}

#[test]
fn the_launcher_alone_holds_the_hook_and_gives_it_up_over_a_game() {
    let none = gate(false, false, false);
    assert!(hook_wanted(&none, &launcher(true, false, false)));
    assert!(!hook_wanted(&none, &launcher(true, true, false)));
    assert!(
        !hook_wanted(&none, &launcher(true, false, true)),
        "sticky keys: Windows' Start"
    );
    assert!(!hook_wanted(&none, &launcher(false, false, false)));
}
