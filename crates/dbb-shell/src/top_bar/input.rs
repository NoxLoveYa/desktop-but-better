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
/// `WM_CAPTURECHANGED`: the input window lost the mouse capture (to another window, or by its own `ReleaseCapture`). The
/// input window forwards it with a zero `lParam` (the system's is a window handle).
pub const WM_CAPTURECHANGED: u32 = 0x0215;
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
    /// The capture was taken away: the held button's release will not reach us, the press ends (hover stays).
    Cancel,
}

/// The pointer event of mouse message `msg` whose client position is packed in `lparam` (two signed 16-bit words, as
/// Windows sends it; negative while the pointer is outside the window). `None` for a message the bar does not use.
pub fn decode(msg: u32, lparam: isize) -> Option<Pointer> {
    let (x, y) = (i32::from(lparam as i16), i32::from((lparam >> 16) as i16));
    Some(match msg {
        WM_MOUSEWHEEL => Pointer::Wheel(x),
        WM_MOUSEMOVE => Pointer::Move(x, y),
        WM_MOUSELEAVE => Pointer::Leave,
        WM_CAPTURECHANGED => Pointer::Cancel,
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
    /// The slider's knob goes to this window x: the left button went down on the slider, or moved while held there (the
    /// pointer may be anywhere then: the bar holds the capture).
    pub drag: Option<i32>,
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
            Pointer::Move(x, y) => {
                self.hover = item_at(x, y);
                out.drag = self.dragging().then_some(x);
            }
            // Leaving the window cancels a press: its button-up would not reach us (no capture).
            Pointer::Leave => *self = State::default(),
            // The capture of a drag went to another window (or ended by our own release, when nothing is pressed any more).
            Pointer::Cancel => self.pressed = None,
            // The wheel changes neither hover nor press; the hover is where the pointer was last seen on an item.
            Pointer::Wheel(delta) => out.wheel = self.hover.map(|item| (item, delta)),
            Pointer::Down(button, x, y) => {
                self.hover = item_at(x, y);
                self.pressed = self.hover.map(|item| (button, item));
                out.drag = self.dragging().then_some(x);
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

    /// The left button is held on the volume slider: moves set the volume, wherever the pointer is.
    pub fn dragging(&self) -> bool {
        self.pressed == Some((Button::Left, Item::MediaVolume))
    }

    /// The item drawn pressed: the one the held button went down on while the pointer is still on it.
    pub fn pressed_item(&self) -> Option<Item> {
        self.pressed
            .filter(|(_, item)| self.hover == Some(*item))
            .map(|(_, item)| item)
    }
}

#[cfg(test)]
mod tests;
