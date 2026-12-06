//! Mouse input of the top bars (docs/shell-design.md 4.1). Pure.
//!
//! The input window of every bar (shaped like the glass, never activated) forwards its mouse messages to the app window
//! (`glass_window::set_input_message`, `unpack_input`, `take_move`); the app routes the ones of a top bar's window to
//! `TopBars::on_mouse`, which [`decode`]s them into [`Pointer`] events. [`State`] holds hover and press and says when a
//! click happened: button up on the item the same button went down on.

use super::compose::Item;

pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
/// `WM_MOUSEWHEEL`: the input window forwards it with the wheel delta (a signed 16-bit value) in `lParam`, not the
/// position the system sends: the item is the one the pointer is hovering.
pub const WM_MOUSEWHEEL: u32 = 0x020A;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

/// One pointer event in the input window's own pixels (= the bar window's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Move(i32, i32),
    Leave,
    Down(Button, i32, i32),
    Up(Button, i32, i32),
    /// The wheel turned by this delta (120 per notch; positive: away from the user).
    Wheel(i32),
}

/// The pointer event of mouse message `msg` whose client position is packed in `lparam` (two signed 16-bit words, as
/// Windows sends it; negative while the pointer is outside the window). `None` for a message the bar does not use.
pub fn decode(msg: u32, lparam: isize) -> Option<Pointer> {
    let (x, y) = (i32::from(lparam as i16), i32::from((lparam >> 16) as i16));
    Some(match msg {
        WM_MOUSEWHEEL => Pointer::Wheel(x),
        WM_MOUSEMOVE => Pointer::Move(x, y),
        WM_MOUSELEAVE => Pointer::Leave,
        WM_LBUTTONDOWN => Pointer::Down(Button::Left, x, y),
        WM_LBUTTONUP => Pointer::Up(Button::Left, x, y),
        WM_RBUTTONDOWN => Pointer::Down(Button::Right, x, y),
        WM_RBUTTONUP => Pointer::Up(Button::Right, x, y),
        _ => return None,
    })
}

/// What an event did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Hover or press changed: the plates must be drawn again.
    pub redraw: bool,
    /// A click: the button went down and up on this item.
    pub click: Option<(Button, Item)>,
    /// The wheel turned over this item (the one under the pointer): the item and the delta.
    pub wheel: Option<(Item, i32)>,
}

/// Hover and press state of one bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub hover: Option<Item>,
    pub pressed: Option<(Button, Item)>,
}

impl State {
    /// Takes one event. `item_at` says which item a point is on.
    pub fn apply(&mut self, event: Pointer, item_at: impl Fn(i32, i32) -> Option<Item>) -> Outcome {
        let before = *self;
        let mut out = Outcome::default();
        match event {
            Pointer::Move(x, y) => self.hover = item_at(x, y),
            // Leaving the window cancels a press: its button-up would not reach us (no capture).
            Pointer::Leave => *self = State::default(),
            // The wheel changes neither hover nor press; the hover is where the pointer was last seen on an item.
            Pointer::Wheel(delta) => out.wheel = self.hover.map(|item| (item, delta)),
            Pointer::Down(button, x, y) => {
                self.hover = item_at(x, y);
                self.pressed = self.hover.map(|item| (button, item));
            }
            Pointer::Up(button, x, y) => {
                self.hover = item_at(x, y);
                if let Some((down, item)) = self.pressed {
                    if down == button {
                        self.pressed = None;
                        if self.hover == Some(item) {
                            out.click = Some((button, item));
                        }
                    }
                }
            }
        }
        out.redraw = *self != before;
        out
    }

    /// The item drawn pressed: the one the held button went down on while the pointer is still on it.
    pub fn pressed_item(&self) -> Option<Item> {
        self.pressed
            .filter(|(_, item)| self.hover == Some(*item))
            .map(|(_, item)| item)
    }
}

#[cfg(test)]
mod tests {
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
                wheel: Some((Item::Logo, -120))
            }
        );
        assert_eq!(s, before);
        // A wheel turned during a press does not click.
        s.apply(Pointer::Down(Button::Left, 10, 5), at);
        assert_eq!(s.apply(Pointer::Wheel(120), at).click, None);
        assert_eq!(s.pressed_item(), Some(Item::Logo));
    }
}
