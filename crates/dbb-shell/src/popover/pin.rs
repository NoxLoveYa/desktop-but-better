//! The pin button of a popover (docs/visual-design.md 4): a small button in the top-right corner that keeps the popover
//! open (`popup` pinned popups). [`Pin`] wraps a popover's content: it draws the button, answers the pointer over it and
//! the `P` key, and asks the popup host to pin or unpin; every other event goes to the popover untouched.
//!
//! Where the button is belongs to the popover's layout ([`Pinnable::pin_rect`]): each layout leaves room for it at the
//! right end of its first row, so it never covers a control.
//!
//! While pinned, a pick that would close the popover (a link, the settings row) leaves it open: only Esc, the pin and the
//! bar item close it. A close the popover asks for on its own account (its device went away) still closes it.

use dbb_glass::{Alpha, Fill, RectF};
use dbb_win::{backdrop::Rect, glyph};

use super::{IRect, VK_RETURN, VK_SPACE, Z_ICON, Z_PLATE};
use crate::glass_window::{GlassWindow, Look, QuadSpec};
use crate::menu::style::{self, Hc};
use crate::popup::{CloseReason, Content, Event, Plan, Reply, TimerRequest};

// Slots of the window's content model, clear of the popovers' own (they number from 0).
const QUAD_PLATE: usize = 900;
const QUAD_ICON: usize = 901;
const IMAGE_PIN: usize = 900;

/// A popover that can be pinned.
pub trait Pinnable: Content {
    /// The widget, one popover of it at a time in the pinned list.
    fn id(&self) -> &'static str;
    /// The pin button in glass pixels.
    fn pin_rect(&self) -> IRect;
    /// A pick that would have closed the popover left it open because it is pinned: whatever the pick waited to do until
    /// the close happens now. Nothing by default.
    fn kept_open(&mut self) {}
}

/// A popover with a pin button.
pub struct Pin<C> {
    inner: C,
    pinned: bool,
    hover: bool,
    /// A press went down on the button (a click needs the release on it).
    pressed: bool,
    /// The change the host has not taken yet.
    request: Option<bool>,
    hc: Hc,
    /// The glyph and size the button's image holds.
    uploaded: Option<(glyph::Glyph, u32)>,
}

impl<C: Pinnable> Pin<C> {
    /// `pinned`: the popover opens pinned (`--pin-popover`).
    pub fn new(inner: C, pinned: bool) -> Self {
        Self::with_colours(inner, pinned, style::system_hc())
    }

    fn with_colours(inner: C, pinned: bool, hc: Hc) -> Self {
        Self {
            inner,
            pinned,
            hover: false,
            pressed: false,
            request: None,
            hc,
            uploaded: None,
        }
    }

    fn glass(&mut self) -> Rect {
        self.inner.plan().first().map_or(
            Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            |p| p.glass,
        )
    }

    /// The pointer (screen pixels) is on the pin button.
    fn over_pin(&mut self, x: i32, y: i32) -> bool {
        let glass = self.glass();
        self.inner
            .pin_rect()
            .contains(x - glass.left, y - glass.top)
    }

    fn toggle(&mut self) {
        self.pinned = !self.pinned;
        self.request = Some(self.pinned);
    }

    fn paint_pin(&mut self, win: &mut GlassWindow, glass: RectF, look: &Look) {
        let r = self.inner.pin_rect();
        let pal = style::palette(look, &self.hc);
        let origin = [glass.x, glass.y];
        let lit = self.hover || self.pressed;
        if lit {
            let radius = r.w as f32 * 0.375; // the row plates' radius at the button's size
            let fill = Fill::Solid(pal.plate_of(self.pressed));
            win.set_quad(
                QUAD_PLATE,
                QuadSpec {
                    z: Z_PLATE,
                    rect: r.shifted(origin),
                    radius,
                    fill,
                    image: None,
                    opacity: 1.0,
                },
            );
        } else {
            win.clear_quad(QUAD_PLATE);
        }
        // An open pin offers to pin; a pinned one offers to let go.
        let want = (
            if self.pinned {
                glyph::Glyph::Unpin
            } else {
                glyph::Glyph::Pin
            },
            (r.w * 2 / 3).max(1) as u32,
        );
        if self.uploaded != Some(want) {
            if let Some(img) = glyph::rasterize(want.0, want.1) {
                match win.set_image(IMAGE_PIN, &img.rgba, want.1, want.1, Alpha::Straight) {
                    Ok(()) => self.uploaded = Some(want),
                    Err(e) => log::warn!("pin button: glyph {:?}: {e}", want.0),
                }
            }
        }
        let side = want.1 as f32;
        let c = r.centre();
        let icon = RectF {
            x: origin[0] + c[0] - side / 2.0,
            y: origin[1] + c[1] - side / 2.0,
            w: side,
            h: side,
        };
        let ink = if lit {
            pal.plate_text
        } else if self.pinned {
            pal.text
        } else {
            pal.dim
        };
        win.set_quad(
            QUAD_ICON,
            QuadSpec {
                z: Z_ICON,
                rect: icon,
                radius: 0.0,
                fill: Fill::Solid(ink),
                image: Some(IMAGE_PIN),
                opacity: 1.0,
            },
        );
    }
}

/// The event closes the popover by a pick (a click on a row, Enter or Space on the focused one), not by Escape.
fn is_pick(event: Event) -> bool {
    match event {
        Event::MouseUp { .. } => true,
        Event::Key(vk) => vk == VK_RETURN || vk == VK_SPACE,
        _ => false,
    }
}

impl<C: Pinnable> Content for Pin<C> {
    fn max_levels(&self) -> usize {
        self.inner.max_levels()
    }

    fn plan(&mut self) -> Vec<Plan> {
        self.inner.plan()
    }

    fn paint(&mut self, level: usize, win: &mut GlassWindow, glass: RectF, look: &Look) {
        self.inner.paint(level, win, glass, look);
        if level == 0 {
            self.paint_pin(win, glass, look);
        }
    }

    fn event(&mut self, event: Event) -> Reply {
        let redraw = |r: Reply| Reply { redraw: true, ..r };
        match event {
            // The press and the release of a click on the pin are the button's: the popover never sees them.
            Event::MouseDown { x, y, primary } if self.over_pin(x, y) => {
                self.pressed = primary;
                return redraw(Reply::IDLE);
            }
            Event::MouseUp { x, y, primary } if self.pressed => {
                self.pressed = false;
                if primary && self.over_pin(x, y) {
                    self.toggle();
                }
                return redraw(Reply::IDLE);
            }
            Event::Char('p' | 'P') => {
                self.toggle();
                return redraw(Reply::IDLE);
            }
            _ => {}
        }
        let mut reply = self.inner.event(event);
        match event {
            Event::MouseMove { x, y } => {
                let hover = self.over_pin(x, y);
                if hover != self.hover {
                    self.hover = hover;
                    reply.redraw = true;
                }
            }
            Event::CaptureLost => reply.redraw |= std::mem::take(&mut self.pressed),
            _ => {}
        }
        // A pick keeps a pinned popover open.
        if self.pinned && reply.close && is_pick(event) {
            reply = Reply {
                redraw: true,
                close: false,
                timer: reply.timer,
            };
            self.inner.kept_open();
        }
        reply
    }

    fn time_changed(&mut self) -> Reply {
        self.inner.time_changed()
    }

    fn external_changed(&mut self) -> Reply {
        self.inner.external_changed()
    }

    fn hands_over(&self) -> bool {
        self.inner.hands_over()
    }

    fn gives_foreground(&self) -> bool {
        self.inner.gives_foreground()
    }

    fn expects_system_change(&mut self, dpi: Option<u32>) -> bool {
        self.inner.expects_system_change(dpi)
    }

    fn opened(&mut self) -> TimerRequest {
        self.inner.opened()
    }

    fn visibility(&mut self, shown: bool) -> TimerRequest {
        self.inner.visibility(shown)
    }

    fn closed(&mut self, reason: CloseReason) {
        self.inner.closed(reason);
    }

    fn pin_id(&self) -> Option<&'static str> {
        Some(self.inner.id())
    }

    fn take_pin_request(&mut self) -> Option<bool> {
        self.request.take()
    }
}

#[cfg(test)]
mod tests;
