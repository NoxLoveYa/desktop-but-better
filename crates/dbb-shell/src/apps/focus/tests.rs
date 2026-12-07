use super::*;

const W: Hwnd = 100;
const DIALOG: Hwnd = 101;

fn live() -> Live {
    Live {
        alive: true,
        visible: true,
        cloaked: false,
        minimized: false,
    }
}

/// A background window, the click still the last input, nothing else going on.
fn facts() -> Facts {
    Facts {
        hwnd: W,
        live: live(),
        front_is_target: false,
        popup: None,
        click_is_last_input: true,
    }
}

fn popup(visible: bool, enabled: bool) -> Option<Popup> {
    Some(Popup {
        hwnd: DIALOG,
        visible,
        enabled,
    })
}

#[test]
fn a_background_window_is_granted_then_the_ladder_runs() {
    assert_eq!(
        plan(&facts()),
        Some(Plan {
            foreground_to: W,
            grant: true,
        })
    );
}

#[test]
fn a_minimised_window_gets_a_plan_even_when_it_counts_as_front() {
    // The ladder restores it first (it reads IsIconic itself).
    let f = Facts {
        live: Live {
            minimized: true,
            ..live()
        },
        ..facts()
    };
    assert_eq!(plan(&f).unwrap().foreground_to, W);
    // A stale "front" answer for a minimised window still gets one.
    let f = Facts {
        front_is_target: true,
        ..f
    };
    assert!(plan(&f).is_some());
}

#[test]
fn nothing_is_done_for_a_front_window_that_is_not_minimised() {
    let f = Facts {
        front_is_target: true,
        ..facts()
    };
    assert_eq!(plan(&f), None);
}

#[test]
fn dead_hidden_and_cloaked_windows_get_no_plan() {
    for l in [
        Live::default(),
        Live {
            visible: false,
            ..live()
        },
        Live {
            cloaked: true,
            ..live()
        },
        Live {
            alive: false,
            ..live()
        },
    ] {
        let f = Facts { live: l, ..facts() };
        assert_eq!(plan(&f), None, "{l:?}");
    }
}

#[test]
fn a_cloaked_minimised_window_is_not_restored() {
    let f = Facts {
        live: Live {
            minimized: true,
            cloaked: true,
            ..live()
        },
        ..facts()
    };
    assert_eq!(plan(&f), None);
}

#[test]
fn the_ladder_beyond_the_plain_call_needs_the_last_input() {
    let other_input = Facts {
        click_is_last_input: false,
        ..facts()
    };
    let p = plan(&other_input).unwrap();
    assert!(!p.grant, "no entitlement, no grant, no attach, no keys");
    // The window is still restored and asked for with the plain call: Windows decides whether to flash.
    assert_eq!(p.foreground_to, W);
}

#[test]
fn the_popup_is_chosen_when_it_is_visible_and_enabled() {
    let f = Facts {
        popup: popup(true, true),
        ..facts()
    };
    assert_eq!(plan(&f).unwrap().foreground_to, DIALOG);
    for p in [popup(false, true), popup(true, false), popup(false, false)] {
        let f = Facts {
            popup: p,
            ..facts()
        };
        assert_eq!(plan(&f).unwrap().foreground_to, W, "{p:?}");
    }
}

#[test]
fn a_dialog_in_front_does_not_make_its_owner_a_no_op_until_the_owner_counts_as_front() {
    // The root owner of the dialog is the window: `front_is_target` is true, nothing to do.
    let owner = |h: Hwnd| if h == DIALOG { W } else { h };
    assert_eq!(front_of(DIALOG, owner), W);
    assert_eq!(front_of(W, owner), W);
    assert_eq!(front_of(0, owner), 0);
    let f = Facts {
        front_is_target: front_of(DIALOG, owner) == W,
        popup: popup(true, true),
        ..facts()
    };
    assert_eq!(plan(&f), None);
}

#[test]
fn the_foreground_holder_is_always_entitled() {
    assert!(Entitlement::Foreground.is_last_input(None));
    assert!(Entitlement::Foreground.is_last_input(Some(1)));
}

#[test]
fn a_click_entitles_until_other_input_arrives() {
    let click = Entitlement::Click { at: 5_000 };
    // The click itself, or older input.
    assert!(click.is_last_input(Some(5_000)));
    assert!(click.is_last_input(Some(4_000)));
    // Input well after the click.
    assert!(!click.is_last_input(Some(5_000 + super::super::pending::INPUT_GRACE_MS + 1)));
    // The system does not say when the last input was: not entitled.
    assert!(!click.is_last_input(None));
}

#[test]
fn every_way_of_the_ladder_has_its_name_in_the_log() {
    use dbb_activate::ladder::Way as Ladder;
    for (from, to) in [
        (Ladder::Plain, Way::Plain),
        (Ladder::Attached, Way::Attached),
        (Ladder::AttachedTarget, Way::AttachedTarget),
        (Ladder::Injected, Way::Injected),
        (Ladder::Raised, Way::Raised),
        (Ladder::Failed, Way::Failed),
    ] {
        assert_eq!(Way::from(from), to);
    }
}

#[test]
fn the_switcher_measures_other_input_from_alts_release_and_a_held_foreground_from_now() {
    assert_eq!(Entitlement::Switch { commit: Some(7) }.anchor(100), 7);
    assert_eq!(Entitlement::Switch { commit: None }.anchor(100), 100);
    assert_eq!(Entitlement::Foreground.anchor(100), 100);
    assert_eq!(Entitlement::Click { at: 5 }.anchor(100), 5);
}
