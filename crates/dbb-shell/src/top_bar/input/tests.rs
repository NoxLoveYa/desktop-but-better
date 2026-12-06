use super::*;

/// Logo x 0..50, app name 60..120, y 0..20.
fn at(x: i32, y: i32) -> Option<Item> {
    match (x, y) {
        (0..=49, 0..=19) => Some(Item::Logo),
        (60..=119, 0..=19) => Some(Item::AppName),
        _ => None,
    }
}

#[test]
fn moving_over_an_item_hovers_it_and_leaving_clears_it() {
    let mut s = State::default();
    assert_eq!(
        s.apply(Pointer::Move(10, 5), at),
        Outcome {
            redraw: true,
            ..Outcome::default()
        }
    );
    assert_eq!(s.hover, Some(Item::Logo));
    assert!(
        !s.apply(Pointer::Move(20, 5), at).redraw,
        "still the same item: nothing to draw"
    );
    assert!(s.apply(Pointer::Move(70, 5), at).redraw);
    assert_eq!(s.hover, Some(Item::AppName));
    assert!(s.apply(Pointer::Move(200, 5), at).redraw);
    assert_eq!(s.hover, None);
    s.apply(Pointer::Move(10, 5), at);
    assert!(s.apply(Pointer::Leave, at).redraw);
    assert_eq!(s.hover, None);
    assert!(!s.apply(Pointer::Leave, at).redraw);
}

#[test]
fn a_click_is_down_and_up_on_the_same_item() {
    let mut s = State::default();
    s.apply(Pointer::Move(10, 5), at);
    let down = s.apply(Pointer::Down(Button::Left, 10, 5), at);
    assert!(down.redraw && down.click.is_none());
    assert_eq!(s.pressed_item(), Some(Item::Logo));
    let up = s.apply(Pointer::Up(Button::Left, 12, 6), at);
    assert_eq!(up.click, Some((Button::Left, Item::Logo)));
    assert_eq!(s.pressed, None);
}

#[test]
fn releasing_on_another_item_or_outside_is_no_click() {
    for (x, y) in [(70, 5), (200, 5)] {
        let mut s = State::default();
        s.apply(Pointer::Down(Button::Left, 10, 5), at);
        let up = s.apply(Pointer::Up(Button::Left, x, y), at);
        assert_eq!(up.click, None, "({x},{y})");
        assert_eq!(s.pressed, None);
    }
}

#[test]
fn an_item_is_not_drawn_pressed_while_the_pointer_is_off_it() {
    let mut s = State::default();
    s.apply(Pointer::Down(Button::Left, 10, 5), at);
    assert_eq!(s.pressed_item(), Some(Item::Logo));
    s.apply(Pointer::Move(200, 5), at);
    assert_eq!(s.pressed_item(), None);
    s.apply(Pointer::Move(10, 5), at);
    assert_eq!(
        s.pressed_item(),
        Some(Item::Logo),
        "back on it: pressed again"
    );
}

#[test]
fn leaving_the_window_cancels_the_press() {
    let mut s = State::default();
    s.apply(Pointer::Down(Button::Left, 10, 5), at);
    s.apply(Pointer::Leave, at);
    assert_eq!(s, State::default());
    // A release that does arrive later is no click.
    assert_eq!(s.apply(Pointer::Up(Button::Left, 10, 5), at).click, None);
}

#[test]
fn the_right_button_clicks_on_its_own() {
    let mut s = State::default();
    s.apply(Pointer::Down(Button::Right, 10, 5), at);
    assert_eq!(
        s.apply(Pointer::Up(Button::Left, 10, 5), at).click,
        None,
        "another button's release is not the click"
    );
    assert_eq!(
        s.apply(Pointer::Up(Button::Right, 10, 5), at).click,
        Some((Button::Right, Item::Logo))
    );
}

#[test]
fn a_press_in_a_gap_does_nothing() {
    let mut s = State::default();
    assert!(!s.apply(Pointer::Down(Button::Left, 55, 5), at).redraw);
    assert_eq!(s.apply(Pointer::Up(Button::Left, 55, 5), at).click, None);
}

#[test]
fn messages_decode_to_events_with_signed_positions() {
    let lp = |x: i16, y: i16| ((y as u16 as isize) << 16) | (x as u16 as isize);
    assert_eq!(
        decode(WM_MOUSEMOVE, lp(10, 20)),
        Some(Pointer::Move(10, 20))
    );
    assert_eq!(
        decode(WM_LBUTTONDOWN, lp(3, 4)),
        Some(Pointer::Down(Button::Left, 3, 4))
    );
    assert_eq!(
        decode(WM_LBUTTONUP, lp(3, 4)),
        Some(Pointer::Up(Button::Left, 3, 4))
    );
    assert_eq!(
        decode(WM_RBUTTONDOWN, lp(-7, -3)),
        Some(Pointer::Down(Button::Right, -7, -3))
    );
    assert_eq!(
        decode(WM_RBUTTONUP, lp(1, 2)),
        Some(Pointer::Up(Button::Right, 1, 2))
    );
    assert_eq!(decode(WM_MOUSELEAVE, 0), Some(Pointer::Leave));
    assert_eq!(decode(0x0100, 0), None);
}

#[test]
fn a_wheel_message_carries_its_delta_not_a_position() {
    assert_eq!(decode(WM_MOUSEWHEEL, 120), Some(Pointer::Wheel(120)));
    assert_eq!(decode(WM_MOUSEWHEEL, -120), Some(Pointer::Wheel(-120)));
    assert_eq!(decode(WM_MOUSEWHEEL, 30), Some(Pointer::Wheel(30)));
    // The forwarder sign-extends a 16-bit delta into the pointer-sized `lParam`.
    assert_eq!(
        decode(WM_MOUSEWHEEL, -240_isize),
        Some(Pointer::Wheel(-240))
    );
}

#[test]
fn the_wheel_acts_on_the_hovered_item_and_changes_no_state() {
    let mut s = State::default();
    assert_eq!(
        s.apply(Pointer::Wheel(120), at),
        Outcome::default(),
        "over nothing"
    );
    s.apply(Pointer::Move(10, 5), at);
    let before = s;
    let out = s.apply(Pointer::Wheel(-120), at);
    assert_eq!(
        out,
        Outcome {
            redraw: false,
            click: None,
            wheel: Some((Item::Logo, -120)),
            drag: None
        }
    );
    assert_eq!(s, before);
    // A wheel turned during a press does not click.
    s.apply(Pointer::Down(Button::Left, 10, 5), at);
    assert_eq!(s.apply(Pointer::Wheel(120), at).click, None);
    assert_eq!(s.pressed_item(), Some(Item::Logo));
}

/// The volume slider on x 200..280, y 0..20.
fn with_slider(x: i32, y: i32) -> Option<Item> {
    match (x, y) {
        (200..=279, 0..=19) => Some(Item::MediaVolume),
        _ => at(x, y),
    }
}

#[test]
fn a_press_on_the_slider_jumps_and_a_drag_follows_the_pointer_wherever_it_goes() {
    let mut s = State::default();
    s.apply(Pointer::Move(230, 5), with_slider);
    let down = s.apply(Pointer::Down(Button::Left, 230, 5), with_slider);
    assert_eq!(down.drag, Some(230), "the press itself sets the volume");
    assert!(s.dragging());
    // Along the track, then off it and off the bar's items altogether (the pointer is captured).
    assert_eq!(s.apply(Pointer::Move(260, 5), with_slider).drag, Some(260));
    assert_eq!(s.apply(Pointer::Move(500, 90), with_slider).drag, Some(500));
    assert_eq!(s.apply(Pointer::Move(-40, -3), with_slider).drag, Some(-40));
    assert!(s.dragging(), "still held");
    let up = s.apply(Pointer::Up(Button::Left, 500, 90), with_slider);
    assert_eq!((up.drag, up.click), (None, None), "a release is no click");
    assert!(!s.dragging());
    assert_eq!(s.apply(Pointer::Move(260, 5), with_slider).drag, None);
}

#[test]
fn only_the_left_button_on_the_slider_drags() {
    let mut s = State::default();
    let down = s.apply(Pointer::Down(Button::Right, 230, 5), with_slider);
    assert_eq!(down.drag, None);
    assert!(!s.dragging());
    assert_eq!(s.apply(Pointer::Move(240, 5), with_slider).drag, None);
    // A press elsewhere never drags, even when it moves over the slider.
    let mut s = State::default();
    s.apply(Pointer::Down(Button::Left, 10, 5), with_slider);
    assert_eq!(s.apply(Pointer::Move(230, 5), with_slider).drag, None);
}

#[test]
fn leaving_the_window_ends_a_drag() {
    let mut s = State::default();
    s.apply(Pointer::Down(Button::Left, 230, 5), with_slider);
    assert!(s.dragging());
    s.apply(Pointer::Leave, with_slider);
    assert!(!s.dragging());
    assert_eq!(s.pressed, None);
}

#[test]
fn a_lost_capture_ends_a_drag() {
    let mut s = State::default();
    s.apply(Pointer::Down(Button::Left, 230, 5), with_slider);
    assert!(s.dragging());
    let out = s.apply(Pointer::Cancel, with_slider);
    assert!(out.redraw && out.click.is_none() && out.drag.is_none());
    assert!(!s.dragging());
    assert_eq!(s.pressed, None);
    assert_eq!(s.apply(Pointer::Move(260, 5), with_slider).drag, None);
    // The cancel the system sends for our own release finds nothing pressed.
    assert!(!s.apply(Pointer::Cancel, with_slider).redraw);
    assert_eq!(decode(WM_CAPTURECHANGED, 0), Some(Pointer::Cancel));
}

#[test]
fn the_wheel_over_the_slider_is_reported_with_its_item() {
    let mut s = State::default();
    s.apply(Pointer::Move(230, 5), with_slider);
    assert_eq!(
        s.apply(Pointer::Wheel(120), with_slider).wheel,
        Some((Item::MediaVolume, 120))
    );
}
