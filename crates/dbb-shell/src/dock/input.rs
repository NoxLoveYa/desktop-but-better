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
            match mouse.kind {
                Kind::Move => {
                    self.inside = true;
                    out.push(Effect::DragMove);
                    return;
                }
                Kind::LeftUp => {
                    self.dragging = None;
                    // The hover is found again by the next move, now that the icons have other places.
                    self.hover = None;
                    out.push(Effect::DragEnd { item, drop: true });
                    return;
                }
                Kind::Leave => {
                    self.dragging = None;
                    out.push(Effect::DragEnd { item, drop: false });
                }
                Kind::LeftDown | Kind::RightDown | Kind::RightUp => return,
            }
        }
        match mouse.kind {
            Kind::Move => {
                if !self.inside {
                    self.inside = true;
                    out.push(Effect::Enter);
                }
                if let Some(p) = self.pressed {
                    if rule.drags(p)
                        && (mouse.x.round() as i32 - self.press_x).abs() >= rule.threshold
                    {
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
mod tests {
    use super::*;
    use crate::dock::layout::{frame_into, Kind as Slot, Params, Pose};
    use dbb_config::Dock;

    fn mouse(kind: Kind) -> Mouse {
        Mouse {
            kind,
            x: 0.0,
            y: 0.0,
        }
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
            Some(Mouse {
                kind: Kind::Move,
                x: -10.0,
                y: 5.0
            })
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
                Effect::Click(3)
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
        s.apply_with(Mouse { kind, x, y: 0.0 }, under, RULE, &mut out);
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
        s.apply_with(
            Mouse {
                kind: Kind::Move,
                x: 100.0,
                y: 40.0,
            },
            Some(2),
            RULE,
            &mut out,
        );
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
                Mouse {
                    kind: Kind::Move,
                    x: 100.0,
                    y: 0.0,
                },
                Some(i),
                rule,
                &mut Vec::new(),
            );
            s.apply_with(
                Mouse {
                    kind: Kind::LeftDown,
                    x: 100.0,
                    y: 0.0,
                },
                Some(i),
                rule,
                &mut Vec::new(),
            );
            let mut out = Vec::new();
            s.apply_with(
                Mouse {
                    kind: Kind::Move,
                    x: 120.0,
                    y: 0.0,
                },
                Some(i),
                rule,
                &mut out,
            );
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
            s.apply_with(
                Mouse {
                    kind,
                    x: 100.0,
                    y: 0.0,
                },
                Some(0),
                rule,
                &mut out,
            );
        }
        assert!(out.contains(&Effect::Click(0)));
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
                Effect::Click(1)
            ]
        );
    }

    #[test]
    fn without_a_rule_nothing_drags() {
        let mut s = State::default();
        run(&mut s, Kind::Move, Some(0));
        s.apply(
            Mouse {
                kind: Kind::LeftDown,
                x: 0.0,
                y: 0.0,
            },
            Some(0),
            &mut Vec::new(),
        );
        let mut out = Vec::new();
        s.apply(
            Mouse {
                kind: Kind::Move,
                x: 500.0,
                y: 0.0,
            },
            Some(0),
            &mut out,
        );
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
}
