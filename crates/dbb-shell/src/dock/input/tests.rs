use super::*;
use crate::dock::layout::{frame_into, Kind as Slot, Params, Pose};
use dbb_config::Dock;

fn mouse(kind: Kind) -> Mouse {
    Mouse::new(kind, 0.0, 0.0)
}

fn run(s: &mut State, kind: Kind, under: Option<usize>) -> Vec<Effect> {
    let mut out = Vec::new();
    s.apply(mouse(kind), under, &mut out);
    out
}

#[test]
fn mouse_messages_are_decoded_with_signed_positions() {
    let lp = ((5i32 << 16) | 0xFFF6) as isize; // x = -10, y = 5
    assert_eq!(
        decode(WM_MOUSEMOVE, lp),
        Some(Mouse::new(Kind::Move, -10.0, 5.0))
    );
    assert_eq!(
        decode(WM_LBUTTONUP, (7 << 16) | 300).map(|m| (m.kind, m.x, m.y)),
        Some((Kind::LeftUp, 300.0, 7.0))
    );
    assert_eq!(decode(WM_MOUSELEAVE, 0).map(|m| m.kind), Some(Kind::Leave));
    assert_eq!(decode(0x0100, 0), None);
}

#[test]
fn hit_finds_the_icon_cell_and_nothing_on_the_divider_or_padding() {
    let p = Params::new(&Dock::default(), 96);
    let kinds = [Slot::Icon, Slot::Icon, Slot::Divider, Slot::Icon];
    let mut f = Frame::default();
    frame_into(&mut f, &p, &kinds, &[Pose::REST; 4], 200.0, 0.0);
    let centre = |i: usize| f.slots.left[i] + f.slots.width[i] / 2.0;
    assert_eq!(hit(&f, &kinds, centre(0)), Some(0));
    assert_eq!(hit(&f, &kinds, centre(1)), Some(1));
    assert_eq!(hit(&f, &kinds, centre(3)), Some(3));
    assert_eq!(
        hit(&f, &kinds, centre(2)),
        None,
        "the divider is not an icon"
    );
    assert_eq!(hit(&f, &kinds, f.glass.x + 2.0), None, "the side padding");
    assert_eq!(hit(&f, &kinds, f.glass.x - 50.0), None);
    // The gap between two icons belongs to one of them: no dead strip to click through.
    let gap = f.slots.left[1] - 1.0;
    assert!(hit(&f, &kinds, gap).is_some());
}

#[test]
fn entering_hovering_and_leaving() {
    let mut s = State::default();
    assert_eq!(
        run(&mut s, Kind::Move, Some(1)),
        vec![Effect::Enter, Effect::Hover(Some(1))]
    );
    assert_eq!(run(&mut s, Kind::Move, Some(1)), vec![]);
    assert_eq!(run(&mut s, Kind::Move, None), vec![Effect::Hover(None)]);
    assert_eq!(
        run(&mut s, Kind::Move, Some(2)),
        vec![Effect::Hover(Some(2))]
    );
    assert_eq!(
        run(&mut s, Kind::Leave, None),
        vec![Effect::Hover(None), Effect::Leave]
    );
    assert_eq!(
        run(&mut s, Kind::Leave, None),
        vec![],
        "leaving twice does nothing"
    );
}

#[test]
fn a_click_is_down_and_up_on_the_same_icon() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(3));
    assert_eq!(
        run(&mut s, Kind::LeftDown, Some(3)),
        vec![Effect::Press {
            item: 3,
            down: true
        }]
    );
    assert_eq!(
        run(&mut s, Kind::LeftUp, Some(3)),
        vec![
            Effect::Press {
                item: 3,
                down: false
            },
            left_click(3)
        ]
    );
    // The release alone, without a press of ours, is nothing.
    assert_eq!(run(&mut s, Kind::LeftUp, Some(3)), vec![]);
}

#[test]
fn dragging_off_the_icon_cancels_the_click() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(3));
    run(&mut s, Kind::LeftDown, Some(3));
    assert_eq!(
        run(&mut s, Kind::Move, Some(4)),
        vec![
            Effect::Hover(Some(4)),
            Effect::Press {
                item: 3,
                down: false
            }
        ]
    );
    assert_eq!(
        run(&mut s, Kind::LeftUp, Some(4)),
        vec![],
        "no click on the other icon"
    );
}

#[test]
fn leaving_with_the_button_down_releases_the_press() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(0));
    run(&mut s, Kind::LeftDown, Some(0));
    assert_eq!(
        run(&mut s, Kind::Leave, None),
        vec![
            Effect::Press {
                item: 0,
                down: false
            },
            Effect::Hover(None),
            Effect::Leave
        ]
    );
}

#[test]
fn a_right_click_asks_for_the_icon_or_the_empty_dock_menu() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(2));
    assert_eq!(run(&mut s, Kind::RightDown, Some(2)), vec![]);
    assert_eq!(
        run(&mut s, Kind::RightUp, Some(2)),
        vec![Effect::Context(Some(2))]
    );
    run(&mut s, Kind::Move, None);
    assert_eq!(
        run(&mut s, Kind::RightUp, None),
        vec![Effect::Context(None)]
    );
}

#[test]
fn a_button_as_the_first_message_counts_as_entering() {
    let mut s = State::default();
    assert_eq!(
        run(&mut s, Kind::LeftDown, Some(1)),
        vec![
            Effect::Enter,
            Effect::Hover(Some(1)),
            Effect::Press {
                item: 1,
                down: true
            }
        ]
    );
}

const RULE: DragRule = DragRule {
    threshold: 4,
    first: 0,
    pinned: 3,
};

fn at(s: &mut State, kind: Kind, x: f32, under: Option<usize>) -> Vec<Effect> {
    let mut out = Vec::new();
    s.apply_with(Mouse::new(kind, x, 0.0), under, RULE, &mut out);
    out
}

/// A state with the button down on icon `i` at x 100, hovering it.
fn pressed_on(i: usize) -> State {
    let mut s = State::default();
    at(&mut s, Kind::Move, 100.0, Some(i));
    at(&mut s, Kind::LeftDown, 100.0, Some(i));
    s
}

#[test]
fn a_press_that_moves_past_the_threshold_on_a_pinned_icon_starts_a_drag() {
    let mut s = pressed_on(1);
    assert_eq!(
        at(&mut s, Kind::Move, 103.0, Some(1)),
        vec![],
        "3 px: still a press"
    );
    assert_eq!(
        at(&mut s, Kind::Move, 104.0, Some(1)),
        vec![
            Effect::Hover(None),
            Effect::Press {
                item: 1,
                down: false
            },
            Effect::DragStart(1),
            Effect::DragMove
        ],
        "4 px: a drag; the press and the hover end"
    );
    assert_eq!(s.dragging(), Some(1));
    assert_eq!(s.press_x(), 100.0);
    assert_eq!(
        at(&mut s, Kind::Move, 150.0, Some(2)),
        vec![Effect::DragMove],
        "no hover changes while dragging"
    );
}

#[test]
fn a_drag_goes_either_way_and_ignores_vertical_travel() {
    let mut s = pressed_on(2);
    let mut out = Vec::new();
    s.apply_with(Mouse::new(Kind::Move, 100.0, 40.0), Some(2), RULE, &mut out);
    assert!(out.is_empty(), "only horizontal travel counts");
    assert!(
        at(&mut s, Kind::Move, 95.0, Some(2)).contains(&Effect::DragStart(2)),
        "left by 5 px"
    );
}

#[test]
fn releasing_a_drag_drops_and_never_clicks() {
    let mut s = pressed_on(0);
    at(&mut s, Kind::Move, 130.0, Some(1));
    assert_eq!(
        at(&mut s, Kind::LeftUp, 130.0, Some(1)),
        vec![Effect::DragEnd {
            item: 0,
            drop: true
        }]
    );
    assert_eq!(s.dragging(), None);
    // The hover is found again by the next move.
    assert_eq!(
        at(&mut s, Kind::Move, 131.0, Some(1)),
        vec![Effect::Hover(Some(1))]
    );
}

#[test]
fn leaving_the_dock_or_cancelling_ends_a_drag_without_a_drop() {
    let mut s = pressed_on(1);
    at(&mut s, Kind::Move, 140.0, Some(1));
    assert_eq!(
        at(&mut s, Kind::Leave, 0.0, None),
        vec![
            Effect::DragEnd {
                item: 1,
                drop: false
            },
            Effect::Leave
        ]
    );
    assert_eq!(s.dragging(), None);
    assert_eq!(
        at(&mut s, Kind::LeftUp, 0.0, None),
        vec![],
        "and nothing is clicked afterwards"
    );

    let mut s = pressed_on(1);
    at(&mut s, Kind::Move, 140.0, Some(1));
    assert_eq!(s.cancel_drag(), Some(1));
    assert_eq!(s.cancel_drag(), None);
    assert_eq!(
        at(&mut s, Kind::LeftUp, 140.0, Some(1)),
        vec![],
        "the release after Esc is not a click"
    );
}

#[test]
fn running_apps_after_the_divider_cannot_be_dragged() {
    let mut s = pressed_on(3);
    // Past the threshold, but icon 3 is not pinned: the old rule applies (leaving the icon cancels the click).
    assert_eq!(at(&mut s, Kind::Move, 130.0, Some(3)), vec![]);
    assert_eq!(s.dragging(), None);
    assert_eq!(
        at(&mut s, Kind::Move, 200.0, Some(4)),
        vec![
            Effect::Hover(Some(4)),
            Effect::Press {
                item: 3,
                down: false
            }
        ]
    );
}

#[test]
fn the_start_button_in_front_of_the_pinned_icons_cannot_be_dragged() {
    // Slot 0 is the Start button; the pinned icons are slots 1..=3.
    let rule = DragRule {
        threshold: 4,
        first: 1,
        pinned: 3,
    };
    let drag = |i: usize| {
        let mut s = State::default();
        s.apply_with(
            Mouse::new(Kind::Move, 100.0, 0.0),
            Some(i),
            rule,
            &mut Vec::new(),
        );
        s.apply_with(
            Mouse::new(Kind::LeftDown, 100.0, 0.0),
            Some(i),
            rule,
            &mut Vec::new(),
        );
        let mut out = Vec::new();
        s.apply_with(Mouse::new(Kind::Move, 120.0, 0.0), Some(i), rule, &mut out);
        out
    };
    assert_eq!(
        drag(0),
        vec![],
        "the press stays a press: it can still click"
    );
    assert!(drag(1).contains(&Effect::DragStart(1)) && drag(3).contains(&Effect::DragStart(3)));
    assert_eq!(drag(4), vec![], "running apps after the divider stay put");
    // The click on Start is a plain click.
    let mut s = State::default();
    let mut out = Vec::new();
    for kind in [Kind::Move, Kind::LeftDown, Kind::LeftUp] {
        s.apply_with(Mouse::new(kind, 100.0, 0.0), Some(0), rule, &mut out);
    }
    assert!(out.contains(&left_click(0)));
}

#[test]
fn buttons_are_ignored_during_a_drag_and_a_small_movement_still_clicks() {
    let mut s = pressed_on(1);
    at(&mut s, Kind::Move, 120.0, Some(1));
    assert_eq!(at(&mut s, Kind::RightDown, 120.0, Some(1)), vec![]);
    assert_eq!(
        at(&mut s, Kind::RightUp, 120.0, Some(1)),
        vec![],
        "no context menu in the middle of a drag"
    );
    assert_eq!(s.dragging(), Some(1));

    let mut s = pressed_on(1);
    at(&mut s, Kind::Move, 102.0, Some(1));
    assert_eq!(
        at(&mut s, Kind::LeftUp, 102.0, Some(1)),
        vec![
            Effect::Press {
                item: 1,
                down: false
            },
            left_click(1)
        ]
    );
}

#[test]
fn without_a_rule_nothing_drags() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(0));
    s.apply(
        Mouse::new(Kind::LeftDown, 0.0, 0.0),
        Some(0),
        &mut Vec::new(),
    );
    let mut out = Vec::new();
    s.apply(Mouse::new(Kind::Move, 500.0, 0.0), Some(0), &mut out);
    assert!(out.is_empty() && s.dragging().is_none());
}

#[test]
fn changed_items_drop_the_stale_indices() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(1));
    run(&mut s, Kind::LeftDown, Some(1));
    s.items_changed();
    assert_eq!(
        run(&mut s, Kind::LeftUp, Some(1)),
        vec![],
        "no click on whatever moved into slot 1"
    );
    assert_eq!(
        run(&mut s, Kind::Move, Some(1)),
        vec![Effect::Hover(Some(1))]
    );
}

fn left_click(item: usize) -> Effect {
    Effect::Click {
        item,
        button: Button::Left,
        shift: false,
        ctrl: false,
    }
}

fn middle_click(item: usize, shift: bool, ctrl: bool) -> Effect {
    Effect::Click {
        item,
        button: Button::Middle,
        shift,
        ctrl,
    }
}

fn keyed(kind: Kind, shift: bool, ctrl: bool) -> Mouse {
    Mouse {
        shift,
        ctrl,
        ..Mouse::new(kind, 0.0, 0.0)
    }
}

#[test]
fn the_middle_button_and_the_modifier_keys_are_decoded() {
    // The input window's procedure puts the message's `wParam` above the position (`glass_window::with_keys`).
    let lp = |wparam: usize| (((wparam as u64) << 32) | (7 << 16) | 300) as isize;
    let m = decode(WM_MBUTTONUP, lp(0)).unwrap();
    assert_eq!(
        (m.kind, m.x, m.y, m.shift, m.ctrl),
        (Kind::MiddleUp, 300.0, 7.0, false, false)
    );
    let m = decode(WM_MBUTTONDOWN, lp(MK_SHIFT as usize)).unwrap();
    assert_eq!((m.kind, m.shift, m.ctrl), (Kind::MiddleDown, true, false));
    let m = decode(WM_LBUTTONUP, lp((MK_CONTROL | MK_SHIFT) as usize)).unwrap();
    assert_eq!((m.kind, m.shift, m.ctrl), (Kind::LeftUp, true, true));
    // The other `MK_*` bits (the buttons) are not modifiers.
    let m = decode(WM_LBUTTONUP, lp(0x1 | 0x10)).unwrap();
    assert_eq!((m.shift, m.ctrl), (false, false));
    // A message with no key flags (an old reader, a test) has none.
    let m = decode(WM_RBUTTONUP, (7 << 16) | 300).unwrap();
    assert_eq!((m.shift, m.ctrl), (false, false));
}

#[test]
fn a_move_never_reads_key_flags_out_of_a_sign_extended_position() {
    // The coalesced move's position comes back sign-extended: its high bits are not flags.
    let m = decode(WM_MOUSEMOVE, -5isize).unwrap();
    assert_eq!((m.shift, m.ctrl), (false, false));
}

#[test]
fn the_keys_of_the_release_are_the_keys_of_the_click() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(2));
    run(&mut s, Kind::LeftDown, Some(2));
    let mut out = Vec::new();
    s.apply(keyed(Kind::LeftUp, true, true), Some(2), &mut out);
    assert_eq!(
        out.last(),
        Some(&Effect::Click {
            item: 2,
            button: Button::Left,
            shift: true,
            ctrl: true
        })
    );
}

#[test]
fn a_middle_press_and_release_on_one_icon_is_one_middle_click() {
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(1));
    assert_eq!(run(&mut s, Kind::MiddleDown, Some(1)), vec![]);
    assert_eq!(
        run(&mut s, Kind::MiddleUp, Some(1)),
        vec![middle_click(1, false, false)]
    );
    assert_eq!(run(&mut s, Kind::MiddleUp, Some(1)), vec![], "once");
    // Shift held at the release.
    run(&mut s, Kind::MiddleDown, Some(1));
    let mut out = Vec::new();
    s.apply(keyed(Kind::MiddleUp, true, false), Some(1), &mut out);
    assert_eq!(out, vec![middle_click(1, true, false)]);
}

#[test]
fn a_middle_click_is_cancelled_by_leaving_the_icon_and_never_drags() {
    // Past the drag threshold on a pinned icon: no drag, still the same click.
    let mut s = State::default();
    at(&mut s, Kind::Move, 100.0, Some(1));
    at(&mut s, Kind::MiddleDown, 100.0, Some(1));
    assert_eq!(at(&mut s, Kind::Move, 130.0, Some(1)), vec![]);
    assert_eq!(s.dragging(), None);
    assert_eq!(
        at(&mut s, Kind::MiddleUp, 130.0, Some(1)),
        vec![middle_click(1, false, false)]
    );
    // Released over another icon.
    at(&mut s, Kind::MiddleDown, 130.0, Some(1));
    at(&mut s, Kind::Move, 170.0, Some(2));
    assert_eq!(at(&mut s, Kind::MiddleUp, 170.0, Some(2)), vec![]);
    // The pointer left the dock with the button down.
    at(&mut s, Kind::MiddleDown, 170.0, Some(2));
    at(&mut s, Kind::Leave, 0.0, None);
    assert_eq!(at(&mut s, Kind::MiddleUp, 170.0, Some(2)), vec![]);
}

#[test]
fn the_middle_button_does_nothing_during_a_drag_or_after_the_items_changed() {
    let mut s = pressed_on(1);
    at(&mut s, Kind::Move, 120.0, Some(1));
    assert_eq!(at(&mut s, Kind::MiddleDown, 120.0, Some(1)), vec![]);
    assert_eq!(at(&mut s, Kind::MiddleUp, 120.0, Some(1)), vec![]);
    assert_eq!(s.dragging(), Some(1));

    let mut s = State::default();
    run(&mut s, Kind::MiddleDown, Some(1));
    s.items_changed();
    assert_eq!(run(&mut s, Kind::MiddleUp, Some(1)), vec![]);
}

#[test]
fn a_release_without_our_press_is_no_click_so_the_press_that_closed_a_list_is_swallowed() {
    // The press on the icon of an open list went to the popup (it closed the list); the release reaches the dock alone.
    let mut s = State::default();
    run(&mut s, Kind::Move, Some(3));
    assert_eq!(run(&mut s, Kind::LeftUp, Some(3)), vec![]);
    assert_eq!(run(&mut s, Kind::MiddleUp, Some(3)), vec![]);
}
