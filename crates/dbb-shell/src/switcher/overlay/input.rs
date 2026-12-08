//! What the overlay does with the popup host's events: keys, the pointer, the wheel, the timer.

use super::{redraw, Overlay, KEY_COMMIT, KEY_NEXT, KEY_PREV};
use crate::popup::{Event, Reply};
use crate::switcher::keys::VK_TAB;
use crate::switcher::session::Input;
use crate::window_cards::{hover_of, Button, Click, Hit};

impl Overlay {
    pub(super) fn on_event(&mut self, event: Event) -> Reply {
        match event {
            Event::Key(vk) => self.key(vk),
            Event::AltUp => self.apply(Input::Commit),
            Event::Timer => self.apply(Input::Timer),
            Event::MouseMove { x, y } => self.point(x, y),
            Event::MouseDown { x, y, primary } => {
                self.press(x, y, primary.then_some(Button::Primary))
            }
            Event::MouseUp { x, y, primary } => {
                self.release(x, y, primary.then_some(Button::Primary))
            }
            Event::MiddleDown { x, y } => self.press(x, y, Some(Button::Middle)),
            Event::MiddleUp { x, y } => self.release(x, y, Some(Button::Middle)),
            Event::Wheel { delta, .. } => self.wheel(delta),
            Event::CaptureLost => {
                self.mouse.cancel();
                Reply::IDLE
            }
            Event::Char(_) | Event::Frame { .. } | Event::KeyRepeat(_) => Reply::IDLE,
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
        let (hover, close) = hover_of(self.hit(x, y));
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

    /// A button went down (`None`: a button that picks nothing: the press that waited is forgotten).
    fn press(&mut self, x: i32, y: i32, button: Option<Button>) -> Reply {
        match button {
            Some(b) => self.mouse.press(self.hit(x, y), b),
            None => self.mouse.cancel(),
        }
        Reply::IDLE
    }

    /// A release: a click on the card the press went down on switches to it, its glyph or a middle click closes its window.
    fn release(&mut self, x: i32, y: i32, button: Option<Button>) -> Reply {
        let hit = self.hit(x, y);
        let Some(button) = button else {
            self.mouse.cancel();
            return Reply::IDLE;
        };
        match self.mouse.release(hit, button) {
            Some(Click::Pick(i)) => self.apply(Input::Click(i)),
            Some(Click::Close(i)) => self.apply(Input::CloseClick(i)),
            None => Reply::IDLE,
        }
    }

    /// The wheel scrolls by whole rows (a notch is a row), toward the user is down.
    fn wheel(&mut self, delta: i32) -> Reply {
        let rows = self.mouse.scroll_rows(delta);
        if rows != 0 && self.layout.scroll(rows) {
            redraw()
        } else {
            Reply::IDLE
        }
    }
}
