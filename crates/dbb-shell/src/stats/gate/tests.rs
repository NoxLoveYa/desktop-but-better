use super::*;

const TWO: Duration = Duration::from_secs(2);

/// The state of a PC with the item on, shown in a bar nobody covers: every row of the table starts from it.
fn busy() -> Gate {
    Gate {
        setting: true,
        any_value_on: true,
        shown_on_a_visible_bar: true,
        popover_shown: false,
        display_on: true,
        unlocked: true,
        awake: true,
        interval: TWO,
    }
}

fn s(devices: &[&str]) -> Vec<String> {
    devices.iter().map(|d| d.to_string()).collect()
}

#[test]
fn a_visible_bar_with_a_value_reads_at_the_bar_interval() {
    assert_eq!(rate(&busy()), Rate::Every(TWO));
    for secs in 1..=5 {
        let g = Gate {
            interval: Duration::from_secs(secs),
            ..busy()
        };
        assert_eq!(rate(&g), Rate::Every(Duration::from_secs(secs)));
    }
}

#[test]
fn an_interval_outside_one_to_five_seconds_is_kept_inside_it() {
    let at = |d| Gate {
        interval: d,
        ..busy()
    };
    assert_eq!(
        rate(&at(Duration::ZERO)),
        Rate::Every(Duration::from_secs(1))
    );
    assert_eq!(
        rate(&at(Duration::from_secs(60))),
        Rate::Every(Duration::from_secs(5))
    );
}

#[test]
fn the_setting_off_stops_it_even_with_the_popover_shown() {
    let g = Gate {
        setting: false,
        popover_shown: true,
        ..busy()
    };
    assert_eq!(rate(&g), Rate::Off);
}

#[test]
fn a_sleeping_pc_a_locked_session_or_dark_screens_stop_it() {
    for g in [
        Gate {
            awake: false,
            ..busy()
        },
        Gate {
            unlocked: false,
            ..busy()
        },
        Gate {
            display_on: false,
            ..busy()
        },
    ] {
        assert_eq!(rate(&g), Rate::Off, "{g:?}");
        // The popover does not keep it going either: nobody can look at it.
        let open = Gate {
            popover_shown: true,
            ..g
        };
        assert_eq!(rate(&open), Rate::Off, "{open:?}");
    }
}

#[test]
fn nobody_looking_stops_it() {
    // No bar placed the item, or each one is behind a fullscreen app.
    let hidden = Gate {
        shown_on_a_visible_bar: false,
        ..busy()
    };
    assert_eq!(rate(&hidden), Rate::Off);
    // The item is on in the bar but every value is off: nothing to read.
    let empty = Gate {
        any_value_on: false,
        ..busy()
    };
    assert_eq!(rate(&empty), Rate::Off);
}

#[test]
fn the_open_popover_reads_every_second_whatever_the_bar_shows() {
    for (any, visible) in [(true, true), (true, false), (false, true), (false, false)] {
        let g = Gate {
            popover_shown: true,
            any_value_on: any,
            shown_on_a_visible_bar: visible,
            ..busy()
        };
        assert_eq!(rate(&g), Rate::Every(POPOVER_INTERVAL), "{g:?}");
    }
    // Even with a slow bar interval.
    let slow = Gate {
        popover_shown: true,
        interval: Duration::from_secs(5),
        ..busy()
    };
    assert_eq!(rate(&slow), Rate::Every(Duration::from_secs(1)));
}

#[test]
fn the_popover_reads_every_value_and_the_bar_its_own() {
    let bar = Wanted {
        cpu: true,
        gpu: true,
        ..Wanted::NONE
    };
    assert_eq!(wanted(false, bar), bar);
    assert_eq!(wanted(true, bar), Wanted::ALL);
    assert_eq!(wanted(false, Wanted::NONE), Wanted::NONE);
}

#[test]
fn a_game_on_one_monitor_keeps_the_other_monitors_bar_reading() {
    // D9: the secondary bar shows the item while the game runs on the primary.
    assert!(visible_bar(&s(&["a", "b"]), &s(&["a"])));
    assert!(visible_bar(&s(&["b"]), &s(&["a"])));
    // Every bar that shows it is behind a fullscreen app, or none shows it.
    assert!(!visible_bar(&s(&["a"]), &s(&["a"])));
    assert!(!visible_bar(&s(&["a", "b"]), &s(&["a", "b"])));
    assert!(!visible_bar(&[], &s(&["a"])));
    assert!(!visible_bar(&[], &[]));
    assert!(visible_bar(&s(&["a"]), &[]));
}

#[test]
fn the_session_follows_lock_unlock_and_connects() {
    for lock in [2, 4, 7] {
        assert!(!session_unlocked(lock, true), "{lock}");
    }
    for open in [1, 3, 5, 8] {
        assert!(session_unlocked(open, false), "{open}");
    }
    // Logoff (6), remote control (9) and anything else leave it as it was.
    for other in [0, 6, 9, 10] {
        assert!(session_unlocked(other, true) && !session_unlocked(other, false));
    }
}
