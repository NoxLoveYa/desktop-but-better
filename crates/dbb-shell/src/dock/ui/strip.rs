//! `impl View`: what counts as the dock's hover area. The glass, the raised icons and the strip under the glass, down to
//! the monitor's bottom edge (docs/shell-design.md 4): a cursor pushed to the bottom edge, below the dock, still magnifies
//! the icons from its x. Clicks are not widened: the strip takes no press ([`View::eats_strip_click`]).
//!
//! Who tells the dock about the cursor in the strip: the input window for the window's own rows under the glass (its
//! region reaches the window's bottom, [`View::strip_span`]; always, in every mode), and the trigger window for the rows
//! the band covers while the dock is up ([`View::trigger_feeds`]). Where the two meet, and where the cursor goes from the
//! glass to the strip, the hover state stays on: the input window's leave is not heard when the cursor went on to the
//! trigger ([`View::is_handover`]).

use super::View;
use crate::bar::Rect;
use crate::dock::autohide::Phase;
use crate::dock::input::{Kind, Mouse};
use crate::dock::layout;
use dbb_win::hit_test::Span;

impl View {
    /// What takes input of the dock in window pixels: the glass at rest, or the glass and the raised icons while the cursor
    /// is on the dock (a rising dock: as the frame on the screen has them, not as the hover aims). `None` before the
    /// geometry is known.
    fn hover_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let g = self.geom?;
        // The icons grow with the rise (`magnify::reveal_strength`): while it goes on, the rectangle is the eased one
        // of the frame on the screen, not the one the hover aims at.
        let rising = self.ah.is_some_and(|m| m.phase() == Phase::Revealing);
        Some(match self.hover_bounds {
            Some(_) if rising => layout::hover_bounds(&self.frame),
            Some(b) => b,
            None => {
                let p = crate::dock::piece(&g.metrics).rect;
                (p.left, p.top, p.right, p.bottom)
            }
        })
    }

    /// The screen point is on the dock's monitor. A dock that slides down passes the monitor's bottom edge over whatever
    /// lies below it (another monitor), and that is not the dock's.
    fn on_monitor(&self, sx: i32, sy: i32) -> bool {
        let m = self.monitor;
        (m.left..m.right).contains(&sx) && (m.top..m.bottom).contains(&sy)
    }

    /// The screen point (`sx`, `sy`) is in what takes input of the dock whose window is `window`: the glass, and the raised
    /// icons too while the cursor is on the dock. Presses are the dock's only here ([`View::route_click`]).
    pub(super) fn input_holds(&self, window: Rect, sx: i32, sy: i32) -> bool {
        let Some((l, t, r, b)) = self.hover_rect().filter(|_| self.on_monitor(sx, sy)) else {
            return false;
        };
        let (x, y) = (sx - window.left, sy - window.top);
        (l..r).contains(&x) && (t..b).contains(&y)
    }

    /// The screen point is in the dock's hover area: [`View::input_holds`] and the strip under it, from the bottom of the
    /// glass (and the raised icons) down to [`View::strip_bottom`], across the same columns. Only x counts for the
    /// magnification there, so it is the same as on the glass.
    pub(super) fn hover_holds(&self, window: Rect, sx: i32, sy: i32) -> bool {
        let Some((l, t, r, b)) = self.hover_rect().filter(|_| self.on_monitor(sx, sy)) else {
            return false;
        };
        let (x, y) = (sx - window.left, sy - window.top);
        let bottom = b.max(self.strip_bottom(window) - window.top);
        (l..r).contains(&x) && (t..bottom).contains(&y)
    }

    /// The lowest screen row (exclusive) of the strip for the dock at `window`: where something of ours tells the dock about
    /// the cursor. The rows of the window under the glass are the input window's; with the trigger's band (an auto-hiding
    /// dock that is not under a fullscreen app) reaching them, the strip goes on to the monitor's edge. A band that stays
    /// below a stretch of dead rows (a gap taller than the film and a small zone) is not joined to them.
    fn strip_bottom(&self, window: Rect) -> i32 {
        let reach = window.bottom.min(self.monitor.bottom);
        let band = (self.ah.is_some() && !self.fullscreen)
            .then(|| self.trigger_zone())
            .flatten();
        match band {
            Some(zone) if zone.bounds.top <= reach => self.monitor.bottom,
            _ => reach,
        }
    }

    /// The rows of the dock's window under `base` (the glass, or the glass and the raised icons; window pixels), across its
    /// columns, in the input window's region; `window_h` is the window's height. `None` when there is no such row.
    pub(super) fn strip_span(base: (i32, i32, i32, i32), window_h: i32) -> Option<Span> {
        (base.3 < window_h).then_some((base.0, base.3, base.2, window_h))
    }

    /// The trigger tells the dock about the cursor's moves ([`crate::dock::trigger::Event::Move`]) while the dock is up.
    pub(super) fn trigger_feeds(&self) -> bool {
        self.ah
            .is_some_and(|m| matches!(m.phase(), Phase::Revealing | Phase::Shown))
    }

    /// What the dock hears of the cursor at `cursor` for a move of the trigger: [`View::cursor_event`], and a move at the
    /// cursor's point when the hover stays on, so the magnification follows the cursor along the strip.
    pub(super) fn cursor_moved(&self, window: Rect, cursor: (i32, i32)) -> Option<Mouse> {
        self.cursor_event(window, cursor).or_else(|| {
            (self.state.inside && self.hover_holds(window, cursor.0, cursor.1))
                .then(|| Self::move_at(window, cursor))
        })
    }

    /// A move at the screen point `cursor`, in the window's pixels.
    pub(super) fn move_at(window: Rect, cursor: (i32, i32)) -> Mouse {
        Mouse::new(
            Kind::Move,
            (cursor.0 - window.left) as f32,
            (cursor.1 - window.top) as f32,
        )
    }

    /// A button message of the input window (`m` in its pixels) that landed in the strip under the glass: the dock does not
    /// take it, as the trigger does not in the rows it covers. The release of a press the dock holds is still its own.
    pub(super) fn eats_strip_click(&self, m: Mouse) -> bool {
        let button = !matches!(m.kind, Kind::Move | Kind::Leave);
        let below = self
            .hover_rect()
            .is_some_and(|(_, _, _, b)| m.y as i32 >= b);
        button && below && !self.state.holds(m.kind)
    }

    /// The leave of the input window `m` is the cursor going from it onto the trigger, in the strip: the hover stays on. The
    /// cursor is read from the system; `under_trigger` says whether the trigger is what lies under it. Only while the
    /// trigger feeds the dock ([`View::trigger_feeds`]); anywhere else (a menu over the glass, the window below the dock)
    /// the leave is heard.
    pub(super) fn hands_over(
        &self,
        window: Rect,
        cursor: Option<(i32, i32)>,
        under_trigger: bool,
    ) -> bool {
        under_trigger
            && self.state.inside
            && self.trigger_feeds()
            && cursor.is_some_and(|c| self.hover_holds(window, c.0, c.1))
    }

    /// [`View::hands_over`] for a message `m` of the input window, reading the window under the cursor (only for a leave).
    pub(super) fn is_handover(&self, m: Mouse, window: Rect, cursor: Option<(i32, i32)>) -> bool {
        if m.kind != Kind::Leave || !self.state.inside || !self.trigger_feeds() {
            return false;
        }
        let under = cursor.and_then(|(x, y)| dbb_win::window::window_from_point(x, y));
        let under_trigger = self
            .trigger
            .as_ref()
            .is_some_and(|t| Some(t.hwnd()) == under);
        self.hands_over(window, cursor, under_trigger)
    }
}
