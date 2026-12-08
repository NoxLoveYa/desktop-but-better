//! What the window list does with input (docs/window-switching.md 2.4): hover selects, a click picks, the middle button
//! and the close glyph close a window, the keys walk, pick and close. Positions are screen pixels.

use super::model::Pick;
use super::{Hooks, WindowList};
use crate::apps::AppInfo;
use crate::popover::{VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB};
use crate::popup::{Event, Reply, TimerRequest};
use crate::window_cards::{hover_of, Button, Click, Hit, Move};

const VK_DELETE: u32 = 0x2E;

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
                self.press(x, y, primary.then_some(Button::Primary))
            }
            Event::MouseUp { x, y, primary } => {
                self.released(x, y, primary.then_some(Button::Primary))
            }
            Event::MiddleDown { x, y } => self.press(x, y, Some(Button::Middle)),
            Event::MiddleUp { x, y } => self.released(x, y, Some(Button::Middle)),
            Event::Wheel { delta, .. } => self.wheel(delta),
            Event::Key(vk) => self.key(vk),
            Event::CaptureLost => {
                self.mouse.cancel();
                Reply::IDLE
            }
            Event::Char(_)
            | Event::Timer
            | Event::AltUp
            | Event::Frame { .. }
            | Event::KeyRepeat(_) => Reply::IDLE,
        }
    }

    /// The card under a screen point, and whether the point is on its close glyph.
    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.layout.hit(x - self.glass.left, y - self.glass.top)
    }

    /// The pointer moved: the card under it is hovered and selected.
    fn moved(&mut self, x: i32, y: i32) -> Reply {
        self.pointer = Some((x, y));
        if self.preview {
            let on_glass = x >= self.glass.left
                && x < self.glass.right
                && y >= self.glass.top
                && y < self.glass.bottom;
            if let Some(signal) = self.inside.moved(on_glass) {
                super::preview::post(signal, self.open);
            }
        }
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
        (self.hover, self.hover_close) = hover_of(self.pointer.and_then(|(x, y)| self.hit(x, y)));
    }

    /// A button went down (`None`: a button that picks nothing: the press that waited is forgotten).
    fn press(&mut self, x: i32, y: i32, button: Option<Button>) -> Reply {
        match button {
            Some(b) => self.mouse.press(self.hit(x, y), b),
            None => self.mouse.cancel(),
        }
        Reply::IDLE
    }

    /// A release: on the card the press went down on, that is a click: the glyph and the middle button close the window,
    /// the rest picks it.
    fn released(&mut self, x: i32, y: i32, button: Option<Button>) -> Reply {
        let hit = self.hit(x, y);
        let Some(button) = button else {
            self.mouse.cancel();
            return Reply::IDLE;
        };
        match self.mouse.release(hit, button) {
            Some(Click::Pick(i)) => self.pick(i),
            Some(Click::Close(i)) => self.close_window(i),
            None => Reply::IDLE,
        }
    }

    /// The wheel scrolls the rows of the list mode (a row of cards has nothing to scroll).
    fn wheel(&mut self, delta: i32) -> Reply {
        let rows = self.mouse.scroll_rows(delta);
        if rows != 0 && self.layout.scroll(rows) {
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
        // The hover preview only brings windows forward: a click on the card of the window in front keeps it there.
        let pick = if self.preview {
            self.list.hwnd(index).map(Pick::Activate)
        } else {
            self.list.pick(index, minimized)
        };
        let Some(pick) = pick else {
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
        self.mouse.cancel();
        self.rehover();
        REDRAW
    }
}
