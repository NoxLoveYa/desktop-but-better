//! Mouse input of the dock (docs/shell-design.md 6.1): what the input window forwards, which icon a point is on, and
//! the hover / press / click rules as a small state machine. Pure; the window procedure only posts (`msgs`).

use super::layout::Frame;

pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Move,
    LeftDown,
    LeftUp,
    RightDown,
    RightUp,
    Leave,
}

/// One mouse message of the input window, position in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mouse {
    pub kind: Kind,
    pub x: f32,
    pub y: f32,
}

/// The mouse message `msg` with the client position packed in `lparam` (as Windows sends it: two signed 16-bit
/// values). `None` for a message the dock does not use.
pub fn decode(msg: u32, lparam: isize) -> Option<Mouse> {
    let kind = match msg {
        WM_MOUSEMOVE => Kind::Move,
        WM_LBUTTONDOWN => Kind::LeftDown,
        WM_LBUTTONUP => Kind::LeftUp,
        WM_RBUTTONDOWN => Kind::RightDown,
        WM_RBUTTONUP => Kind::RightUp,
        WM_MOUSELEAVE => Kind::Leave,
        _ => return None,
    };
    let x = (lparam & 0xFFFF) as u16 as i16;
    let y = ((lparam >> 16) & 0xFFFF) as u16 as i16;
    Some(Mouse { kind, x: f32::from(x), y: f32::from(y) })
}

/// The icon slot under window x `x`: the slot's cell (slot plus half a gap each side) when it holds an icon.
/// `None`: the padding, the divider or nothing (the empty dock).
pub fn hit(frame: &Frame, kinds: &[super::layout::Kind], x: f32) -> Option<usize> {
    let i = frame.cell.iter().position(|(l, r)| x >= *l && x < *r)?;
    (kinds.get(i) == Some(&super::layout::Kind::Icon)).then_some(i)
}

/// What a mouse message does, in the order to apply it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The cursor came onto the dock.
    Enter,
    /// The cursor left it.
    Leave,
    /// The icon under the cursor changed (`None`: not on an icon).
    Hover(Option<usize>),
    /// The left button went down on the icon (`true`) or the press ended without a click (`false`).
    Press { item: usize, down: bool },
    /// Left button down and up on the same icon.
    Click(usize),
    /// Right button released: on an icon, or on the empty dock (`None`).
    Context(Option<usize>),
}

/// Hover, press and click state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub inside: bool,
    pub hover: Option<usize>,
    pressed: Option<usize>,
}

impl State {
    /// Applies `mouse` where `under` is the icon under it; pushes the effects onto `out`.
    pub fn apply(&mut self, mouse: Mouse, under: Option<usize>, out: &mut Vec<Effect>) {
        match mouse.kind {
            Kind::Move => {
                if !self.inside {
                    self.inside = true;
                    out.push(Effect::Enter);
                }
                if self.hover != under {
                    self.hover = under;
                    out.push(Effect::Hover(under));
                }
                // Dragging off the pressed icon cancels the click.
                if let Some(p) = self.pressed {
                    if under != Some(p) {
                        self.pressed = None;
                        out.push(Effect::Press { item: p, down: false });
                    }
                }
            }
            Kind::LeftDown => {
                self.enter(under, out);
                if let Some(i) = under {
                    self.pressed = Some(i);
                    out.push(Effect::Press { item: i, down: true });
                }
            }
            Kind::LeftUp => {
                if let Some(p) = self.pressed.take() {
                    out.push(Effect::Press { item: p, down: false });
                    if under == Some(p) {
                        out.push(Effect::Click(p));
                    }
                }
            }
            Kind::RightDown => self.enter(under, out),
            Kind::RightUp => {
                self.enter(under, out);
                out.push(Effect::Context(under));
            }
            Kind::Leave => {
                if let Some(p) = self.pressed.take() {
                    out.push(Effect::Press { item: p, down: false });
                }
                if self.hover.take().is_some() {
                    out.push(Effect::Hover(None));
                }
                if std::mem::take(&mut self.inside) {
                    out.push(Effect::Leave);
                }
            }
        }
    }

    /// A button message can be the first the dock hears (the cursor was already there): treat it as a move first.
    fn enter(&mut self, under: Option<usize>, out: &mut Vec<Effect>) {
        if !self.inside {
            self.inside = true;
            out.push(Effect::Enter);
        }
        if self.hover != under {
            self.hover = under;
            out.push(Effect::Hover(under));
        }
    }

    /// Forgets everything (the dock was rebuilt under the cursor).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The list of icons changed: an index may point at another icon now.
    pub fn items_changed(&mut self) {
        self.hover = None;
        self.pressed = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::layout::{frame_into, Kind as Slot, Params, Pose};
    use dbb_config::Dock;

    fn mouse(kind: Kind) -> Mouse {
        Mouse { kind, x: 0.0, y: 0.0 }
    }

    fn run(s: &mut State, kind: Kind, under: Option<usize>) -> Vec<Effect> {
        let mut out = Vec::new();
        s.apply(mouse(kind), under, &mut out);
        out
    }

    #[test]
    fn mouse_messages_are_decoded_with_signed_positions() {
        let lp = ((5i32 << 16) | 0xFFF6) as isize; // x = -10, y = 5
        assert_eq!(decode(WM_MOUSEMOVE, lp), Some(Mouse { kind: Kind::Move, x: -10.0, y: 5.0 }));
        assert_eq!(decode(WM_LBUTTONUP, (7 << 16) | 300).map(|m| (m.kind, m.x, m.y)), Some((Kind::LeftUp, 300.0, 7.0)));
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
        assert_eq!(hit(&f, &kinds, centre(2)), None, "the divider is not an icon");
        assert_eq!(hit(&f, &kinds, f.glass.x + 2.0), None, "the side padding");
        assert_eq!(hit(&f, &kinds, f.glass.x - 50.0), None);
        // The gap between two icons belongs to one of them: no dead strip to click through.
        let gap = f.slots.left[1] - 1.0;
        assert!(hit(&f, &kinds, gap).is_some());
    }

    #[test]
    fn entering_hovering_and_leaving() {
        let mut s = State::default();
        assert_eq!(run(&mut s, Kind::Move, Some(1)), vec![Effect::Enter, Effect::Hover(Some(1))]);
        assert_eq!(run(&mut s, Kind::Move, Some(1)), vec![]);
        assert_eq!(run(&mut s, Kind::Move, None), vec![Effect::Hover(None)]);
        assert_eq!(run(&mut s, Kind::Move, Some(2)), vec![Effect::Hover(Some(2))]);
        assert_eq!(run(&mut s, Kind::Leave, None), vec![Effect::Hover(None), Effect::Leave]);
        assert_eq!(run(&mut s, Kind::Leave, None), vec![], "leaving twice does nothing");
    }

    #[test]
    fn a_click_is_down_and_up_on_the_same_icon() {
        let mut s = State::default();
        run(&mut s, Kind::Move, Some(3));
        assert_eq!(run(&mut s, Kind::LeftDown, Some(3)), vec![Effect::Press { item: 3, down: true }]);
        assert_eq!(
            run(&mut s, Kind::LeftUp, Some(3)),
            vec![Effect::Press { item: 3, down: false }, Effect::Click(3)]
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
            vec![Effect::Hover(Some(4)), Effect::Press { item: 3, down: false }]
        );
        assert_eq!(run(&mut s, Kind::LeftUp, Some(4)), vec![], "no click on the other icon");
    }

    #[test]
    fn leaving_with_the_button_down_releases_the_press() {
        let mut s = State::default();
        run(&mut s, Kind::Move, Some(0));
        run(&mut s, Kind::LeftDown, Some(0));
        assert_eq!(
            run(&mut s, Kind::Leave, None),
            vec![Effect::Press { item: 0, down: false }, Effect::Hover(None), Effect::Leave]
        );
    }

    #[test]
    fn a_right_click_asks_for_the_icon_or_the_empty_dock_menu() {
        let mut s = State::default();
        run(&mut s, Kind::Move, Some(2));
        assert_eq!(run(&mut s, Kind::RightDown, Some(2)), vec![]);
        assert_eq!(run(&mut s, Kind::RightUp, Some(2)), vec![Effect::Context(Some(2))]);
        run(&mut s, Kind::Move, None);
        assert_eq!(run(&mut s, Kind::RightUp, None), vec![Effect::Context(None)]);
    }

    #[test]
    fn a_button_as_the_first_message_counts_as_entering() {
        let mut s = State::default();
        assert_eq!(
            run(&mut s, Kind::LeftDown, Some(1)),
            vec![Effect::Enter, Effect::Hover(Some(1)), Effect::Press { item: 1, down: true }]
        );
    }

    #[test]
    fn changed_items_drop_the_stale_indices() {
        let mut s = State::default();
        run(&mut s, Kind::Move, Some(1));
        run(&mut s, Kind::LeftDown, Some(1));
        s.items_changed();
        assert_eq!(run(&mut s, Kind::LeftUp, Some(1)), vec![], "no click on whatever moved into slot 1");
        assert_eq!(run(&mut s, Kind::Move, Some(1)), vec![Effect::Hover(Some(1))]);
    }
}
