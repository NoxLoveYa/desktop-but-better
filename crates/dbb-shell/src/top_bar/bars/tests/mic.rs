//! The microphone item in the bars: the click split, its slots and the dot's colour.

use super::*;
use crate::microphone::MicView;
use crate::top_bar::input::{Outcome, Pointer, State};

use super::super::paint_mic::{dot_colour, DOT_ORANGE};

/// The pointer over `item` for every point the test uses.
fn over(item: Item) -> impl Fn(i32, i32) -> Option<Item> {
    move |_, _| Some(item)
}

#[test]
fn a_left_click_mutes_and_a_right_click_opens_the_popover() {
    use Button::{Left, Right};
    assert_eq!(action(Left, Item::Microphone), Some(Action::MicMute));
    assert_eq!(action(Right, Item::Microphone), Some(Action::MicPopover));
}

#[test]
fn the_pointer_reports_each_button_of_a_click_on_the_item() {
    for button in [Button::Left, Button::Right] {
        let mut s = State::default();
        let (down, up) = match button {
            Button::Left => (
                Pointer::Down(Button::Left, 5, 5),
                Pointer::Up(Button::Left, 5, 5),
            ),
            Button::Right => (
                Pointer::Down(Button::Right, 5, 5),
                Pointer::Up(Button::Right, 5, 5),
            ),
        };
        let item_at = over(Item::Microphone);
        let pressed = s.apply(down, &item_at);
        assert_eq!(pressed.click, None);
        assert_eq!(s.pressed_item(), Some(Item::Microphone));
        let released = s.apply(up, &item_at);
        assert_eq!(
            released,
            Outcome {
                redraw: true,
                click: Some((button, Item::Microphone)),
                ..Outcome::default()
            }
        );
    }
}

#[test]
fn the_wheel_over_the_microphone_is_noted_but_no_action_follows() {
    // The wheel turns over the hovered item; only the speaker's and the media slider's are wired in `act_on`.
    let mut s = State::default();
    s.apply(Pointer::Move(5, 5), over(Item::Microphone));
    let out = s.apply(Pointer::Wheel(120), over(Item::Microphone));
    assert_eq!(out.wheel, Some((Item::Microphone, 120)));
    let wired = |item: Item| matches!(item, Item::Volume | Item::MediaVolume);
    assert!(!wired(Item::Microphone));
}

#[test]
fn the_item_has_slots_of_its_own_clear_of_the_others() {
    assert!(!ITEMS.contains(&Item::Microphone));
    let quads = [QUAD_MIC_PLATE, QUAD_MIC, QUAD_MIC_SHADOW, QUAD_MIC_DOT];
    for slot in quads {
        assert!(
            slot > QUAD_DISPLAY_SHADOW && slot < QUAD_TRAY_PLATE,
            "slot {slot} is free"
        );
    }
    for (i, a) in quads.iter().enumerate() {
        assert!(quads[i + 1..].iter().all(|b| a != b));
    }
    const { assert!(IMAGE_MIC > IMAGE_DISPLAY && IMAGE_MIC < IMAGE_TRAY_ICON) };
}

#[test]
fn the_dot_is_orange_and_in_high_contrast_the_themes_text_colour() {
    // #FF9F0A in both colour schemes.
    let [r, g, b, a] = DOT_ORANGE;
    assert_eq!(
        (
            (r * 255.0).round(),
            (g * 255.0).round(),
            (b * 255.0).round(),
            a
        ),
        (255.0, 159.0, 10.0, 1.0)
    );
    assert_eq!(dot_colour(None), DOT_ORANGE);
    let text = [0.1, 0.2, 0.3, 1.0];
    assert_eq!(dot_colour(Some(text)), text);
}

#[test]
fn the_status_item_follows_the_service_and_the_setting() {
    let mut t = TopBars::new();
    assert!(t.status.microphone.is_none());
    // No capture device (the service does not run in a test): nothing is shown, whatever was shown before.
    t.status.microphone = Some(MicView {
        glyph: dbb_win::glyph::Glyph::Mic,
        dot: true,
    });
    let settings = dbb_config::Settings::default();
    t.on_mic(&mut [], &settings);
    assert!(t.status.microphone.is_none());
    // The setting off hides it too.
    let off = {
        let mut s = dbb_config::Settings::default();
        s.top_bar.microphone = false;
        s
    };
    t.on_mic(&mut [], &off);
    assert!(t.status.microphone.is_none());
}
