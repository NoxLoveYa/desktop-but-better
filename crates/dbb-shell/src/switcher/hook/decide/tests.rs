use super::*;

fn part(swallow: bool, mask: bool) -> Part {
    Part { swallow, mask }
}

#[test]
fn an_own_tagged_key_passes_both_machines_untouched() {
    let called = std::cell::RefCell::new(Vec::new());
    let out = run_in_order(
        true,
        || {
            called.borrow_mut().push("win");
            part(true, true)
        },
        true,
        || {
            called.borrow_mut().push("switcher");
            part(true, true)
        },
    );
    assert_eq!(out, Part::default());
    assert!(called.borrow().is_empty());
}

#[test]
fn the_win_machine_runs_first_then_the_switcher() {
    let called = std::cell::RefCell::new(Vec::new());
    run_in_order(
        false,
        || {
            called.borrow_mut().push("win");
            Part::default()
        },
        true,
        || {
            called.borrow_mut().push("switcher");
            Part::default()
        },
    );
    assert_eq!(*called.borrow(), ["win", "switcher"]);
}

#[test]
fn either_machine_swallowing_swallows_and_either_mask_request_sends_one() {
    for (w, s) in [
        (part(false, false), part(false, false)),
        (part(true, false), part(false, false)),
        (part(false, false), part(true, true)),
        (part(false, true), part(true, true)),
        (part(true, false), part(true, true)),
    ] {
        let out = run_in_order(false, || w, true, || s);
        assert_eq!(out.swallow, w.swallow || s.swallow, "{w:?} {s:?}");
        assert_eq!(out.mask, w.mask || s.mask, "{w:?} {s:?}");
    }
}

#[test]
fn the_switcher_still_sees_an_event_the_win_machine_swallowed() {
    // The type-ahead holds a Tab; the switcher machine is consulted all the same (it tracks Alt on its own).
    let mut seen = false;
    let out = run_in_order(
        false,
        || part(true, false),
        true,
        || {
            seen = true;
            part(false, false)
        },
    );
    assert!(seen && out.swallow);
}

#[test]
fn a_hook_held_by_the_launcher_alone_skips_the_switcher_machine() {
    let mut switcher_ran = false;
    let out = run_in_order(
        false,
        || part(true, false),
        false,
        || {
            switcher_ran = true;
            part(true, true)
        },
    );
    assert!(!switcher_ran);
    assert_eq!(out, part(true, false));
}

#[test]
fn the_real_machines_of_one_event_combine_through_the_same_function() {
    use crate::switcher::keys::{Key, Machine, UiState, VK_TAB};
    // Alt+Tab with the launcher inactive: the switcher machine swallows, masks and posts; the order puts nothing in the way.
    let key = Key {
        vk: VK_TAB,
        alt: true,
        now: 1000,
        ..Key::default()
    };
    let mut m = Machine::new(0);
    let out = run_in_order(false, Part::default, true, || {
        let v = m.step(key, UiState::default());
        part(v.swallow, v.swallow && v.mask)
    });
    assert_eq!(out, part(true, true));
}
