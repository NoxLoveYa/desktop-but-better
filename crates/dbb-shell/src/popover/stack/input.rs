//! Input of the stack popover (`docs/dock-extras.md` 4.3, 4.5): hover, click, the drag threshold, the keyboard.

use super::layout::{columns, Hit, COLS_MAX};
use super::{Action, Stack};
use crate::popover::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
};
use crate::popup::{Event, Reply, TimerRequest};

/// The delete key.
const VK_DELETE: u32 = 0x2E;
/// The menu key (`VK_APPS`) and F10 (Shift + F10 is the same request).
const VK_APPS: u32 = 0x5D;
const VK_F10: u32 = 0x79;

/// What the keyboard has selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Item(usize),
    /// The "Open in Explorer" link.
    Footer,
}

impl From<Hit> for Focus {
    fn from(h: Hit) -> Self {
        match h {
            Hit::Item(i) => Focus::Item(i),
            Hit::Footer => Focus::Footer,
        }
    }
}

/// A move of the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walk {
    /// Right and Left: along the items, wrapping at the ends.
    Next,
    Prev,
    /// Up and Down: along the column; past the last row (or before the first) the footer link, then the other end.
    Up,
    Down,
    First,
    Last,
    /// Tab and Shift+Tab: the items, then the footer link, then the items again.
    Tab,
    BackTab,
}

/// Where `step` takes the selection from `from`, with `n` items in rows of `cols`, and the footer link when `footer`.
/// `None` when there is nothing to select.
pub fn walk(from: Option<Focus>, step: Walk, n: usize, footer: bool) -> Option<Focus> {
    let cols = columns(n).max(1);
    let (first, last) = (Focus::Item(0), Focus::Item(n.saturating_sub(1)));
    if n == 0 {
        return footer.then_some(Focus::Footer);
    }
    let Some(from) = from else {
        return Some(match step {
            Walk::Prev | Walk::Up | Walk::Last | Walk::BackTab => last,
            _ => first,
        });
    };
    match (from, step) {
        (Focus::Footer, Walk::Down | Walk::Next | Walk::Tab | Walk::First) => Some(first),
        (Focus::Footer, _) => Some(last),
        (Focus::Item(_), Walk::First) => Some(first),
        (Focus::Item(_), Walk::Last) => Some(last),
        (Focus::Item(i), Walk::Next) => Some(Focus::Item((i + 1) % n)),
        (Focus::Item(i), Walk::Prev) => Some(Focus::Item((i + n - 1) % n)),
        (Focus::Item(i), Walk::Tab) if i + 1 < n => Some(Focus::Item(i + 1)),
        (Focus::Item(_), Walk::Tab) => Some(if footer { Focus::Footer } else { first }),
        (Focus::Item(0), Walk::BackTab) => Some(if footer { Focus::Footer } else { last }),
        (Focus::Item(i), Walk::BackTab) => Some(Focus::Item(i - 1)),
        (Focus::Item(i), Walk::Down) if i + cols < n => Some(Focus::Item(i + cols)),
        (Focus::Item(i), Walk::Down) => Some(if footer {
            Focus::Footer
        } else {
            Focus::Item(i % cols)
        }),
        (Focus::Item(i), Walk::Up) if i >= cols => Some(Focus::Item(i - cols)),
        (Focus::Item(i), Walk::Up) => Some(if footer {
            Focus::Footer
        } else {
            Focus::Item(bottom_of(i % cols, n))
        }),
    }
}

/// The last item of column `col` in a grid of `n` items.
fn bottom_of(col: usize, n: usize) -> usize {
    let i = (n - 1) / COLS_MAX * COLS_MAX + col;
    if i < n {
        i
    } else {
        i - COLS_MAX
    }
}

/// A button that went down on an item or the footer link, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub target: Hit,
    pub primary: bool,
    /// Screen pixels.
    pub x: i32,
    pub y: i32,
}

impl Press {
    /// The pointer left the box of half-size `drag` (`SM_CXDRAG`, `SM_CYDRAG`) around the press: a drag starts.
    pub fn dragged(&self, x: i32, y: i32, drag: (i32, i32)) -> bool {
        (x - self.x).abs() > drag.0 || (y - self.y).abs() > drag.1
    }
}

fn redraw() -> Reply {
    Reply {
        redraw: true,
        ..Reply::IDLE
    }
}

impl Stack {
    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        match event {
            Event::MouseMove { x, y } => self.moved(x, y),
            Event::MouseDown { x, y, primary } => {
                let target = self.hit_at(x, y);
                self.press = target.map(|target| Press {
                    target,
                    primary,
                    x,
                    y,
                });
                if self.press.is_some() {
                    redraw()
                } else {
                    Reply::IDLE
                }
            }
            Event::MouseUp { x, y, primary } => self.released(x, y, primary),
            Event::CaptureLost => {
                let was = self.press.take().is_some();
                Reply {
                    redraw: was,
                    ..Reply::IDLE
                }
            }
            Event::Key(vk) => self.key(vk),
            // The middle button is asked for (`wants_middle`) only to be ignored: left to the default it would arrive as a
            // non-primary `MouseDown` and open the item menu like a right click. The stack does not scroll, and no text,
            // Alt or frame comes.
            Event::MiddleDown { .. }
            | Event::MiddleUp { .. }
            | Event::Wheel { .. }
            | Event::AltUp
            | Event::KeyRepeat(_)
            | Event::Char(_)
            | Event::Frame { .. }
            | Event::Timer => Reply::IDLE,
        }
    }

    /// The pointer moved: the hover follows it, and a press that went past the drag threshold becomes a drag.
    fn moved(&mut self, x: i32, y: i32) -> Reply {
        if let Some(p) = self.press.filter(|p| p.primary) {
            if let (Hit::Item(i), true) = (p.target, p.dragged(x, y, (self.hooks.drag)())) {
                self.press = None;
                return self.pick(Action::DragOut(i));
            }
        }
        let to = self.hit_at(x, y);
        if to == self.hover {
            return Reply::IDLE;
        }
        self.hover = to;
        if to.is_some() {
            // The pointer takes the lit item from the keyboard.
            self.focus = None;
        }
        redraw()
    }

    /// A release: a click when it is on what the press went down on, with the same button.
    fn released(&mut self, x: i32, y: i32, primary: bool) -> Reply {
        let Some(p) = self.press.take() else {
            return Reply::IDLE;
        };
        if p.primary != primary || self.hit_at(x, y) != Some(p.target) {
            // The pressed plate goes back to the hover one.
            return redraw();
        }
        match (p.target, primary) {
            (Hit::Item(i), true) => self.pick(Action::Open(i)),
            (Hit::Footer, true) => self.pick(Action::OpenFolder),
            (Hit::Item(item), false) => self.pick(Action::Menu {
                item,
                at: (x, y),
                shell: (self.hooks.shift)(),
            }),
            (Hit::Footer, false) => redraw(),
        }
    }

    fn key(&mut self, vk: u32) -> Reply {
        let walked = |s: &mut Self, step: Walk| {
            let from = s.lit();
            let to = walk(from, step, s.entries().len(), s.layout.has_footer);
            s.hover = None;
            if to == s.focus {
                return Reply::IDLE;
            }
            s.focus = to;
            redraw()
        };
        match vk {
            VK_ESCAPE => Reply {
                close: true,
                timer: TimerRequest::Cancel,
                ..Reply::IDLE
            },
            VK_RIGHT => walked(self, Walk::Next),
            VK_LEFT => walked(self, Walk::Prev),
            VK_UP => walked(self, Walk::Up),
            VK_DOWN => walked(self, Walk::Down),
            VK_HOME => walked(self, Walk::First),
            VK_END => walked(self, Walk::Last),
            VK_TAB if (self.hooks.shift)() => walked(self, Walk::BackTab),
            VK_TAB => walked(self, Walk::Tab),
            VK_RETURN => match self.lit() {
                Some(Focus::Item(i)) => self.pick(Action::Open(i)),
                Some(Focus::Footer) => self.pick(Action::OpenFolder),
                None => Reply::IDLE,
            },
            VK_DELETE => match self.lit() {
                Some(Focus::Item(i)) => self.pick(Action::Trash(i)),
                _ => Reply::IDLE,
            },
            VK_APPS => self.menu_key(),
            VK_F10 if (self.hooks.shift)() => self.menu_key(),
            _ => Reply::IDLE,
        }
    }

    /// The menu key or Shift+F10 on the lit item: its menu opens at the middle of its cell. A key is never the real shell
    /// menu (that one is Shift + right click).
    fn menu_key(&mut self) -> Reply {
        let Some(Focus::Item(item)) = self.lit() else {
            return Reply::IDLE;
        };
        let [x, y] = self.layout.cells[item].centre();
        let at = (self.glass.left + x as i32, self.glass.top + y as i32);
        self.pick(Action::Menu {
            item,
            at,
            shell: false,
        })
    }

    /// The popover closes and the app is told `action` from [`Content::closed`](crate::popup::Content::closed).
    pub(super) fn pick(&mut self, action: Action) -> Reply {
        self.picked = Some(action);
        Reply {
            close: true,
            timer: TimerRequest::Cancel,
            ..Reply::IDLE
        }
    }

    /// The item or footer link under a screen point.
    pub(super) fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        self.layout.hit(x - self.glass.left, y - self.glass.top)
    }

    /// What is lit: the item under the pointer, else the one the keyboard selected.
    pub(super) fn lit(&self) -> Option<Focus> {
        self.hover.map(Focus::from).or(self.focus)
    }
}
