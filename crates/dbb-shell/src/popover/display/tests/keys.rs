use super::*;
use crate::popover::display::keys::{key_target, neighbour_mode, next_focus, wheel_target};
use crate::popover::{VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP};

#[test]
fn the_slider_keys_move_five_ten_or_to_an_end() {
    assert_eq!(key_target(VK_RIGHT, 40), Some(45));
    assert_eq!(key_target(VK_UP, 40), Some(45));
    assert_eq!(key_target(VK_LEFT, 40), Some(35));
    assert_eq!(key_target(VK_DOWN, 40), Some(35));
    assert_eq!(key_target(VK_PRIOR, 40), Some(50));
    assert_eq!(key_target(VK_NEXT, 40), Some(30));
    assert_eq!(key_target(VK_HOME, 40), Some(0));
    assert_eq!(key_target(VK_END, 40), Some(100));
    assert_eq!(key_target(VK_LEFT, 3), Some(0), "never below 0");
    assert_eq!(key_target(VK_PRIOR, 95), Some(100), "never above 100");
    assert_eq!(key_target(0x41, 40), None);
}

#[test]
fn the_wheel_moves_five_percent_a_notch_within_the_range() {
    assert_eq!(wheel_target(50, 1), 55);
    assert_eq!(wheel_target(50, -2), 40);
    assert_eq!(wheel_target(98, 1), 100);
    assert_eq!(wheel_target(2, -1), 0);
}

#[test]
fn tab_walks_the_sliders_then_the_pills_then_the_modes_then_the_settings_row_round() {
    let order = [
        Target::Slider(0),
        Target::Slider(1),
        Target::Pill(1),
        Target::Mode(0),
        Target::Settings,
    ];
    let mut at = None;
    let mut seen = Vec::new();
    for _ in 0..order.len() + 1 {
        at = next_focus(&order, at);
        seen.push(at.unwrap());
    }
    assert_eq!(seen[..5], order);
    assert_eq!(seen[5], Target::Slider(0), "round");
    // A focus that left the ring starts again.
    assert_eq!(
        next_focus(&order, Some(Target::Mode(3))),
        Some(Target::Slider(0))
    );
    assert_eq!(next_focus(&[], None), None);
}

#[test]
fn up_and_down_skip_the_dimmed_mode_rows_and_stop_at_the_ends() {
    let order = [
        Target::Slider(0),
        Target::Mode(0),
        Target::Mode(2),
        Target::Settings,
    ];
    assert_eq!(neighbour_mode(&order, 0, true), Some(Target::Mode(2)));
    assert_eq!(neighbour_mode(&order, 2, false), Some(Target::Mode(0)));
    assert_eq!(neighbour_mode(&order, 0, false), None);
    assert_eq!(neighbour_mode(&order, 2, true), None);
    assert_eq!(neighbour_mode(&order, 1, true), None, "not on the ring");
}

#[test]
fn the_focus_ring_leaves_out_what_takes_no_input() {
    let w = world(vec![
        display(1, "A", Hdr::Limited),
        display(2, "B", Hdr::On { active: true }),
        display(3, "C", Hdr::Off),
    ]);
    {
        let mut w = w.borrow_mut();
        w.brightness[0].1 = Brightness::Unsupported;
        w.brightness[1].1 = Brightness::Checking { cached: Some(30) };
        w.brightness[2].1 = Brightness::NotResponding;
        w.modes = Some(modes(&[Topology::Extend, Topology::External]));
        w.pending = false;
    }
    let p = popover_in(&w);
    // No slider moves, the limited pill is not clickable, the current mode and the dimmed ones are not on the ring.
    assert_eq!(
        focus_order(&p.model),
        [
            Target::Pill(1),
            Target::Pill(2),
            Target::Mode(3),
            Target::Settings
        ]
    );
    w.borrow_mut().pending = true;
    let mut p = p;
    p.external_changed();
    assert_eq!(
        focus_order(&p.model),
        [Target::Pill(1), Target::Pill(2), Target::Settings],
        "a pending revert dims every mode row"
    );
}

#[test]
fn the_keyboard_drives_the_popover() {
    let (mut p, w) = two_displays();
    // Nothing has the focus: an arrow takes the first slider that moves.
    assert!(p.event(Event::Key(VK_RIGHT)).redraw);
    assert_eq!(p.focus, Some(Target::Slider(0)));
    assert_eq!(log(&w), ["write Dell U2723QE 55"]);
    p.event(Event::Key(VK_PRIOR));
    p.event(Event::Key(VK_END));
    assert_eq!(log(&w), ["write Dell U2723QE 65", "write Dell U2723QE 100"]);
    assert!(!p.event(Event::Key(VK_END)).redraw, "already at 100");
    assert!(log(&w).is_empty());
    // Tab to the second slider, then the pill, then the modes; Enter flips HDR.
    p.event(Event::Key(VK_TAB));
    assert_eq!(p.focus, Some(Target::Slider(1)));
    p.event(Event::Key(VK_HOME));
    assert_eq!(log(&w), ["write LG 27GL850 0"]);
    p.event(Event::Key(VK_TAB));
    assert_eq!(p.focus, Some(Target::Pill(0)));
    p.event(Event::Key(VK_SPACE));
    assert_eq!(log(&w), ["hdr Dell U2723QE true"]);
    assert_eq!(p.model.displays[0].pill, Some(Pill::Switching { on: true }));
    // The pill waits for the worker: it left the ring, so Tab starts again.
    p.event(Event::Key(VK_TAB));
    assert_eq!(p.focus, Some(Target::Slider(0)));
}

#[test]
fn up_and_down_walk_the_mode_rows_and_enter_asks_for_the_focused_one() {
    let (mut p, w) = two_displays();
    for _ in 0..4 {
        p.event(Event::Key(VK_TAB));
    }
    assert_eq!(
        p.focus,
        Some(Target::Mode(0)),
        "after two sliders and the pill"
    );
    p.event(Event::Key(VK_DOWN));
    assert_eq!(p.focus, Some(Target::Mode(1)));
    p.event(Event::Key(VK_DOWN));
    assert_eq!(
        p.focus,
        Some(Target::Mode(3)),
        "Extend is current and skipped"
    );
    assert!(!p.event(Event::Key(VK_DOWN)).redraw, "the last row");
    p.event(Event::Key(VK_UP));
    assert_eq!(p.focus, Some(Target::Mode(1)));
    let r = p.event(Event::Key(VK_RETURN));
    assert!(r.close);
    assert_eq!(log(&w), ["mode Clone"]);
}

#[test]
fn escape_closes_and_enter_on_the_settings_row_opens_the_page() {
    let (mut p, w) = two_displays();
    assert!(p.event(Event::Key(VK_ESCAPE)).close);
    assert!(!p.event(Event::Key(VK_RETURN)).close, "no focus: nothing");
    p.focus = Some(Target::Settings);
    assert!(p.event(Event::Key(VK_RETURN)).close);
    assert_eq!(log(&w), ["settings"]);
    let r = p.event(Event::Key(0x41));
    assert!(!r.close && !r.redraw);
}
