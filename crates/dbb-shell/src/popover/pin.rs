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

    fn opened(&mut self) -> TimerRequest {
        self.inner.opened()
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
mod tests {
    use super::*;
    use crate::popover::VK_ESCAPE;

    /// A popover of 200 x 100 at (1000, 50) with one row control at the left and the pin button at the top right.
    #[derive(Default)]
    struct Probe {
        seen: Vec<Event>,
        /// What a pick (`MouseUp`, Enter) and Escape ask for.
        close_on_pick: bool,
        external_close: bool,
    }

    const GLASS: Rect = Rect {
        left: 1000,
        top: 50,
        right: 1200,
        bottom: 150,
    };
    const PIN: IRect = IRect {
        x: 170,
        y: 6,
        w: 24,
        h: 24,
    };

    impl Content for Probe {
        fn max_levels(&self) -> usize {
            1
        }
        fn plan(&mut self) -> Vec<Plan> {
            vec![Plan {
                glass: GLASS,
                radius: 14,
                margin: 12,
            }]
        }
        fn paint(&mut self, _: usize, _: &mut GlassWindow, _: RectF, _: &Look) {}
        fn event(&mut self, event: Event) -> Reply {
            self.seen.push(event);
            let close = match event {
                Event::Key(vk) => vk == VK_ESCAPE || (self.close_on_pick && is_pick(event)),
                Event::MouseUp { .. } => self.close_on_pick,
                _ => false,
            };
            Reply {
                redraw: false,
                close,
                timer: TimerRequest::Keep,
            }
        }
        fn external_changed(&mut self) -> Reply {
            Reply {
                redraw: false,
                close: self.external_close,
                timer: TimerRequest::Keep,
            }
        }
        fn closed(&mut self, _: CloseReason) {}
    }

    impl Pinnable for Probe {
        fn id(&self) -> &'static str {
            "probe"
        }
        fn pin_rect(&self) -> IRect {
            PIN
        }
    }

    fn hc() -> Hc {
        Hc {
            text: [1.0; 4],
            highlight: [0.0; 4],
            highlight_text: [0.0; 4],
            gray: [0.5; 4],
        }
    }

    fn popover(pinned: bool) -> Pin<Probe> {
        Pin::with_colours(Probe::default(), pinned, hc())
    }

    /// A screen point on the pin button, and one on the popover's row.
    const ON_PIN: (i32, i32) = (1000 + 180, 50 + 16);
    const ON_ROW: (i32, i32) = (1000 + 20, 50 + 60);

    fn down(p: &mut Pin<Probe>, at: (i32, i32)) -> Reply {
        p.event(Event::MouseDown {
            x: at.0,
            y: at.1,
            primary: true,
        })
    }

    fn up(p: &mut Pin<Probe>, at: (i32, i32)) -> Reply {
        p.event(Event::MouseUp {
            x: at.0,
            y: at.1,
            primary: true,
        })
    }

    #[test]
    fn a_click_on_the_pin_pins_and_the_host_is_asked_once() {
        let mut p = popover(false);
        assert_eq!(p.pin_id(), Some("probe"));
        assert!(down(&mut p, ON_PIN).redraw, "the pressed plate");
        assert_eq!(p.take_pin_request(), None, "a press alone does nothing");
        assert!(up(&mut p, ON_PIN).redraw);
        assert_eq!(p.take_pin_request(), Some(true));
        assert_eq!(p.take_pin_request(), None, "taken once");
        assert!(
            p.inner.seen.is_empty(),
            "the popover never sees a click on the pin: {:?}",
            p.inner.seen
        );
        // The second click unpins.
        down(&mut p, ON_PIN);
        up(&mut p, ON_PIN);
        assert_eq!(p.take_pin_request(), Some(false));
    }

    #[test]
    fn a_press_on_the_pin_released_elsewhere_or_with_another_button_does_not_pin() {
        let mut p = popover(false);
        down(&mut p, ON_PIN);
        let r = up(&mut p, ON_ROW);
        assert!(r.redraw && !r.close, "the pressed plate goes");
        assert_eq!(p.take_pin_request(), None);
        assert!(!p.pressed);
        assert!(p.inner.seen.is_empty(), "the release was the button's too");
        p.event(Event::MouseDown {
            x: ON_PIN.0,
            y: ON_PIN.1,
            primary: false,
        });
        assert!(!p.pressed, "only the primary button presses it");
        up(&mut p, ON_PIN);
        assert_eq!(p.take_pin_request(), None);
        // A press that never gets its release (the capture went) lets go.
        down(&mut p, ON_PIN);
        assert!(p.event(Event::CaptureLost).redraw);
        assert!(!p.pressed);
    }

    #[test]
    fn the_p_key_pins_and_unpins_and_the_popover_does_not_see_it() {
        let mut p = popover(false);
        assert!(p.event(Event::Char('p')).redraw);
        assert_eq!(p.take_pin_request(), Some(true));
        p.event(Event::Char('P'));
        assert_eq!(p.take_pin_request(), Some(false));
        p.event(Event::Char('t'));
        assert_eq!(p.take_pin_request(), None);
        assert_eq!(p.inner.seen, vec![Event::Char('t')]);
    }

    #[test]
    fn a_popover_opened_pinned_asks_for_nothing_until_the_user_acts() {
        let mut p = popover(true);
        assert_eq!(p.take_pin_request(), None);
        p.event(Event::Char('p'));
        assert_eq!(p.take_pin_request(), Some(false), "the first P lets go");
    }

    #[test]
    fn the_pointer_over_the_pin_lights_it_and_every_move_still_reaches_the_popover() {
        let mut p = popover(false);
        assert!(
            p.event(Event::MouseMove {
                x: ON_PIN.0,
                y: ON_PIN.1
            })
            .redraw
        );
        assert!(p.hover);
        assert!(
            !p.event(Event::MouseMove {
                x: ON_PIN.0 + 1,
                y: ON_PIN.1
            })
            .redraw,
            "still on it: nothing changed"
        );
        assert!(
            p.event(Event::MouseMove {
                x: ON_ROW.0,
                y: ON_ROW.1
            })
            .redraw
        );
        assert!(!p.hover);
        // The host sends a move far away when the pointer leaves a pinned popover.
        p.event(Event::MouseMove {
            x: ON_PIN.0,
            y: ON_PIN.1,
        });
        assert!(
            p.event(Event::MouseMove {
                x: -100_000,
                y: -100_000
            })
            .redraw
        );
        assert!(!p.hover);
        assert_eq!(p.inner.seen.len(), 5);
    }

    #[test]
    fn the_pin_sits_apart_from_the_row_so_a_click_on_the_row_is_the_popovers() {
        let mut p = popover(false);
        down(&mut p, ON_ROW);
        up(&mut p, ON_ROW);
        assert_eq!(p.take_pin_request(), None);
        assert_eq!(p.inner.seen.len(), 2);
    }

    #[test]
    fn a_pick_closes_an_open_popover_and_leaves_a_pinned_one_open() {
        let mut open = popover(false);
        open.inner.close_on_pick = true;
        assert!(up(&mut open, ON_ROW).close);
        let mut pinned = popover(true);
        pinned.inner.close_on_pick = true;
        let r = up(&mut pinned, ON_ROW);
        assert!(!r.close && r.redraw, "a pinned popover stays");
        assert!(!pinned.event(Event::Key(VK_RETURN)).close);
        assert!(!pinned.event(Event::Key(VK_SPACE)).close);
    }

    #[test]
    fn escape_still_closes_a_pinned_popover() {
        let mut pinned = popover(true);
        assert!(pinned.event(Event::Key(VK_ESCAPE)).close);
    }

    #[test]
    fn a_close_the_popover_asks_for_itself_closes_a_pinned_one_too() {
        let mut pinned = popover(true);
        pinned.inner.external_close = true;
        assert!(pinned.external_changed().close, "its device is gone");
    }
}
