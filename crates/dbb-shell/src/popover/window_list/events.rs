//! What the window list does with input (docs/window-switching.md 2.4): hover selects, a click picks, the middle button
//! and the close glyph close a window, the keys walk, pick and close. Positions are screen pixels.

use super::model::Pick;
use super::{Hooks, Press, WindowList};
use crate::apps::AppInfo;
use crate::popover::{VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB};
use crate::popup::{Event, Reply, TimerRequest};
use crate::window_cards::{Hit, Move};

const VK_DELETE: u32 = 0x2E;
/// One wheel notch.
const NOTCH: i32 = 120;

/// The reply for a pick or Escape: the popup is over.
const CLOSE: Reply = Reply {
    redraw: false,
    close: true,
    timer: TimerRequest::Cancel,
};
const REDRAW: Reply = Reply {
    redraw: true,
    close: false,
    timer: TimerRequest::Keep,
};

impl WindowList {
    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        match event {
            Event::MouseMove { x, y } => self.moved(x, y),
            Event::MouseDown { x, y, primary } => {
                self.pressed = primary.then(|| self.hit(x, y)).flatten().map(|h| Press {
                    index: h.index,
                    close: h.close,
                });
                Reply::IDLE
            }
            Event::MouseUp { x, y, primary } => self.released(x, y, primary),
            Event::MiddleDown { x, y } => {
                self.pressed_middle = self.hit(x, y).map(|h| h.index);
                Reply::IDLE
            }
            Event::MiddleUp { x, y } => {
                let down = self.pressed_middle.take();
                match (down, self.hit(x, y)) {
                    (Some(d), Some(up)) if d == up.index => self.close_window(d),
                    _ => Reply::IDLE,
                }
            }
            Event::Wheel { delta, .. } => self.wheel(delta),
            Event::Key(vk) => self.key(vk),
            Event::CaptureLost => {
                self.pressed = None;
                self.pressed_middle = None;
                Reply::IDLE
            }
            Event::Char(_) | Event::Timer | Event::AltUp => Reply::IDLE,
        }
    }

    /// The card under a screen point, and whether the point is on its close glyph.
    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.layout.hit(x - self.glass.left, y - self.glass.top)
    }

    /// The pointer moved: the card under it is hovered and selected.
    fn moved(&mut self, x: i32, y: i32) -> Reply {
        self.pointer = Some((x, y));
        let before = (self.hover, self.hover_close, self.list.selected());
        self.rehover();
        if let Some(i) = self.hover {
            self.list.select(i);
        }
        if before == (self.hover, self.hover_close, self.list.selected()) {
            Reply::IDLE
        } else {
            REDRAW
        }
    }

    /// The hover from the last pointer position (the cards may have moved under it).
    pub(super) fn rehover(&mut self) {
        let hit = self.pointer.and_then(|(x, y)| self.hit(x, y));
        self.hover = hit.map(|h| h.index);
        self.hover_close = hit.is_some_and(|h| h.close);
    }

    /// A release: on the card the press went down on, that is a click: the glyph closes the window, the rest picks it.
    fn released(&mut self, x: i32, y: i32, primary: bool) -> Reply {
        let down = self.pressed.take();
        match (down, self.hit(x, y)) {
            (Some(d), Some(up)) if primary && d.index == up.index && d.close == up.close => {
                if d.close {
                    self.close_window(d.index)
                } else {
                    self.pick(d.index)
                }
            }
            _ => Reply::IDLE,
        }
    }

    /// The wheel scrolls the rows of the list mode (a row of cards has nothing to scroll).
    fn wheel(&mut self, delta: i32) -> Reply {
        // Away from the user (positive) scrolls up; every event moves at least one row.
        let rows = -delta.signum() * (delta.abs() / NOTCH).max(1);
        if delta != 0 && self.layout.scroll(rows) {
            self.rehover();
            return REDRAW;
        }
        Reply::IDLE
    }

    fn key(&mut self, vk: u32) -> Reply {
        match vk {
            VK_ESCAPE => CLOSE,
            _ if self.list.is_empty() => Reply::IDLE,
            VK_RETURN | VK_SPACE => self.pick(self.list.selected()),
            VK_DELETE => self.close_window(self.list.selected()),
            _ => match self.walk_of(vk) {
                Some(mv) => {
                    let to = self.layout.move_selection(self.list.selected(), mv);
                    self.list.select(to);
                    // A key takes the lit card from the pointer.
                    self.hover = None;
                    self.hover_close = false;
                    REDRAW
                }
                None => Reply::IDLE,
            },
        }
    }

    /// The move a key asks for: the arrows, Home, End; Tab, or Shift+Tab backwards.
    fn walk_of(&self, vk: u32) -> Option<Move> {
        if vk == VK_TAB && (self.hooks.shift)() {
            return Some(Move::Prev);
        }
        Move::from_vk(vk)
    }

    /// Picks card `index`: the window that was in front goes down, any other comes up, and the popup closes.
    fn pick(&mut self, index: usize) -> Reply {
        let Hooks {
            activate,
            minimize,
            minimized,
            ..
        } = self.hooks;
        let Some(pick) = self.list.pick(index, minimized) else {
            return Reply::IDLE;
        };
        match pick {
            Pick::Activate(h) => activate(h),
            Pick::Minimize(h) => minimize(h),
        }
        self.picked = Some(pick);
        CLOSE
    }

    /// Asks the window of card `index` to close. The card stays until the tracker reports the window gone.
    fn close_window(&mut self, index: usize) -> Reply {
        if let Some(h) = self.list.hwnd(index) {
            (self.hooks.close)(h);
        }
        Reply::IDLE
    }

    /// The app's windows are `app` now: the list follows them.
    pub(super) fn follow(&mut self, app: Option<AppInfo>) -> Reply {
        let now: Vec<(crate::apps::Hwnd, bool)> = app
            .map(|a| a.windows.iter().map(|w| (w.hwnd, w.minimized)).collect())
            .unwrap_or_default();
        if now.is_empty() {
            return CLOSE;
        }
        if !self.list.update(&now, self.hooks.title) {
            return Reply::IDLE;
        }
        self.relayout();
        self.pressed = None;
        self.pressed_middle = None;
        self.rehover();
        REDRAW
    }
}
