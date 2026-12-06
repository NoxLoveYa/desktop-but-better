//! What the overlay does with the popup host's events: keys, the pointer, the wheel, the timer.

use super::{redraw, Overlay, Pressed, KEY_COMMIT, KEY_NEXT, KEY_PREV};
use crate::popup::{Event, Reply};
use crate::switcher::keys::VK_TAB;
use crate::switcher::session::Input;
use crate::window_cards::Hit;

/// Wheel units of one notch.
const NOTCH: i32 = 120;

impl Overlay {
    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        match event {
            Event::Key(vk) => self.key(vk),
            Event::AltUp => self.apply(Input::Commit),
            Event::Timer => self.apply(Input::Timer),
            Event::MouseMove { x, y } => self.point(x, y),
            Event::MouseDown { x, y, primary } => self.press(x, y, primary),
            Event::MouseUp { x, y, primary } => self.release(x, y, primary),
            Event::MiddleDown { x, y } => self.press(x, y, false),
            Event::MiddleUp { x, y } => self.release_middle(x, y),
            Event::Wheel { delta, .. } => self.wheel(delta),
            Event::CaptureLost => {
                self.pressed = None;
                Reply::IDLE
            }
            Event::Char(_) => Reply::IDLE,
        }
    }

    fn apply(&mut self, input: Input) -> Reply {
        let outcome = self.session.apply(input);
        self.reply(outcome)
    }

    fn key(&mut self, vk: u32) -> Reply {
        let input = match vk {
            KEY_NEXT => Input::Next,
            KEY_PREV => Input::Prev,
            KEY_COMMIT => Input::Commit,
            // Tab from the window itself (the hook is gone): Shift decides the way.
            VK_TAB if (self.hooks.shift_down)() => Input::Prev,
            vk => Input::Key(vk),
        };
        self.apply(input)
    }

    /// The card at a screen point and whether the point is on its close glyph.
    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.layout.hit(x - self.glass.left, y - self.glass.top)
    }

    /// The pointer moved: the card under it is selected and shows its close glyph.
    fn point(&mut self, x: i32, y: i32) -> Reply {
        match self.rest {
            // The move the window's own appearance caused: not the user's.
            Some(at) if at == (x, y) => return Reply::IDLE,
            _ => self.rest = None,
        }
        let hit = self.hit(x, y);
        let (hover, close) = (hit.map(|h| h.index), hit.is_some_and(|h| h.close));
        let marks_changed = (hover, close) != (self.hover, self.hover_close);
        self.hover = hover;
        self.hover_close = close;
        let moved = match hover {
            Some(i) => {
                let outcome = self.session.apply(Input::Hover(i));
                self.reply(outcome)
            }
            None => Reply::IDLE,
        };
        if marks_changed && !moved.redraw {
            return redraw();
        }
        moved
    }

    fn press(&mut self, x: i32, y: i32, primary: bool) -> Reply {
        self.pressed = self.hit(x, y).map(|h| Pressed {
            index: h.index,
            close: h.close,
            primary,
        });
        Reply::IDLE
    }

    /// A click: the release is on the card the press went down on.
    fn release(&mut self, x: i32, y: i32, primary: bool) -> Reply {
        let pressed = self.pressed.take();
        let (Some(p), Some(hit)) = (pressed, self.hit(x, y)) else {
            return Reply::IDLE;
        };
        if !(primary && p.primary) || p.index != hit.index {
            return Reply::IDLE;
        }
        self.apply(if p.close && hit.close {
            Input::CloseClick(hit.index)
        } else {
            Input::Click(hit.index)
        })
    }

    /// A middle click closes the card's window.
    fn release_middle(&mut self, x: i32, y: i32) -> Reply {
        let pressed = self.pressed.take();
        match (pressed, self.hit(x, y)) {
            (Some(p), Some(hit)) if !p.primary && p.index == hit.index => {
                self.apply(Input::CloseClick(hit.index))
            }
            _ => Reply::IDLE,
        }
    }

    /// The wheel scrolls by whole rows (a notch is a row), toward the user is down.
    fn wheel(&mut self, delta: i32) -> Reply {
        self.wheel += delta;
        let rows = -(self.wheel / NOTCH);
        self.wheel %= NOTCH;
        if rows != 0 && self.layout.scroll(rows) {
            redraw()
        } else {
            Reply::IDLE
        }
    }
}
