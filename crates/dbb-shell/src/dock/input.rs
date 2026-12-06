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
    Some(Mouse {
        kind,
        x: f32::from(x),
        y: f32::from(y),
    })
}

/// The icon slot under window x `x`: the slot's cell (slot plus half a gap each side) when it holds an icon.
/// `None`: the padding, the divider or nothing (the empty dock).
pub fn hit(frame: &Frame, kinds: &[super::layout::Kind], x: f32) -> Option<usize> {
    let i = frame.cell.iter().position(|(l, r)| x >= *l && x < *r)?;
    (kinds.get(i) == Some(&super::layout::Kind::Icon)).then_some(i)
}

/// When a press on an icon turns into a drag (reordering pinned icons).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DragRule {
    /// Horizontal travel in px from where the button went down that starts the drag.
    pub threshold: i32,
    /// The first draggable icon: the pinned icons come after the Start button when there is one (0 without).
    pub first: usize,
    /// Icons `first..first + pinned` can be dragged; the others (the Start button, running apps after the divider)
    /// cannot.
    pub pinned: usize,
}

impl DragRule {
    /// Nothing can be dragged.
    #[cfg(test)]
    pub const OFF: DragRule = DragRule {
        threshold: i32::MAX,
        first: 0,
        pinned: 0,
    };

    /// Whether the press on icon `i` can become a drag.
    fn drags(&self, i: usize) -> bool {
        i >= self.first && i - self.first < self.pinned
    }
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
    /// The press on this icon moved past the threshold: a drag begins (and the press is over; no click follows).
    DragStart(usize),
    /// The cursor moved during a drag.
    DragMove,
    /// The drag ended: the button was released (`drop`), or the cursor left the dock, or it was cancelled.
    DragEnd { item: usize, drop: bool },
}

/// Hover, press, click and drag state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub inside: bool,
    pub hover: Option<usize>,
    pressed: Option<usize>,
    /// Window x where the left button went down.
    press_x: i32,
    dragging: Option<usize>,
}

impl State {
    /// [`State::apply_with`] where nothing can be dragged.
    #[cfg(test)]
    pub fn apply(&mut self, mouse: Mouse, under: Option<usize>, out: &mut Vec<Effect>) {
        self.apply_with(mouse, under, DragRule::OFF, out);
    }

    /// The icon being dragged.
    #[cfg(test)]
    pub fn dragging(&self) -> Option<usize> {
        self.dragging
    }

    /// Window x where the button went down (the start of the drag).
    pub fn press_x(&self) -> f32 {
        self.press_x as f32
    }

    /// Ends a drag without a drop (Esc, the items changed under it). `Some(icon)` when one was running.
    pub fn cancel_drag(&mut self) -> Option<usize> {
        self.dragging.take()
    }

    /// Applies `mouse` where `under` is the icon under it; pushes the effects onto `out`. `rule` says which presses
    /// become drags.
    pub fn apply_with(
        &mut self,
        mouse: Mouse,
        under: Option<usize>,
        rule: DragRule,
        out: &mut Vec<Effect>,
    ) {
        // During a drag only the move, the release and the leave count; the rest waits for the drag to end.
        if let Some(item) = self.dragging {
            if self.during_drag(item, mouse, out) {
                return;
            }
        }
        match mouse.kind {
            Kind::Move => self.moved(mouse, under, rule, out),
            Kind::LeftDown => {
                self.enter(under, out);
                if let Some(i) = under {
                    self.pressed = Some(i);
                    self.press_x = mouse.x.round() as i32;
                    out.push(Effect::Press {
                        item: i,
                        down: true,
                    });
                }
            }
            Kind::LeftUp => {
                if let Some(p) = self.pressed.take() {
                    out.push(Effect::Press {
                        item: p,
                        down: false,
                    });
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
                    out.push(Effect::Press {
                        item: p,
                        down: false,
                    });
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

    /// A message while `item` is dragged: `true` when it is dealt with, `false` when it goes on to the normal rules
    /// (the leave).
    fn during_drag(&mut self, item: usize, mouse: Mouse, out: &mut Vec<Effect>) -> bool {
        match mouse.kind {
            Kind::Move => {
                self.inside = true;
                out.push(Effect::DragMove);
                true
            }
            Kind::LeftUp => {
                self.dragging = None;
                // The hover is found again by the next move, now that the icons have other places.
                self.hover = None;
                out.push(Effect::DragEnd { item, drop: true });
                true
            }
            Kind::Leave => {
                self.dragging = None;
                out.push(Effect::DragEnd { item, drop: false });
                false
            }
            Kind::LeftDown | Kind::RightDown | Kind::RightUp => true,
        }
    }

    /// A move with no drag running: enter, hover, the press that turns into a drag, the click cancelled by leaving the
    /// pressed icon.
    fn moved(&mut self, mouse: Mouse, under: Option<usize>, rule: DragRule, out: &mut Vec<Effect>) {
        if !self.inside {
            self.inside = true;
            out.push(Effect::Enter);
        }
        if let Some(p) = self.pressed {
            if rule.drags(p) && (mouse.x.round() as i32 - self.press_x).abs() >= rule.threshold {
                self.pressed = None;
                self.dragging = Some(p);
                if self.hover.take().is_some() {
                    out.push(Effect::Hover(None));
                }
                out.push(Effect::Press {
                    item: p,
                    down: false,
                });
                out.push(Effect::DragStart(p));
                out.push(Effect::DragMove);
                return;
            }
        }
        if self.hover != under {
            self.hover = under;
            out.push(Effect::Hover(under));
        }
        // Dragging off the pressed icon cancels the click.
        if let Some(p) = self.pressed {
            if under != Some(p) {
                self.pressed = None;
                out.push(Effect::Press {
                    item: p,
                    down: false,
                });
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

    /// The list of icons changed: an index may point at another icon now.
    pub fn items_changed(&mut self) {
        self.hover = None;
        self.pressed = None;
    }
}

#[cfg(test)]
mod tests;
