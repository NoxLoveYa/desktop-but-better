//! The panel follows the cursor to another monitor (`docs/start-launcher.md` 8.1). It is the same session moved, not a
//! new one: the query, the caret, the selection, the menu and the scroll stay, and the keys typed meanwhile are heard
//! by the session as before (the panel keeps the foreground and the capture; only its window moves).
//!
//! The app tells the panel where the cursor is (`link::request_follow`, answered in `external_changed`). On another
//! monitor than the panel's the close run plays (`Motion::leave`, 90 ms), the panel takes no input meanwhile, then the
//! work area and the scale of the monitor it reached are given to the session and the layout (as an open does), the
//! window plan is the one of that monitor, and the open run plays there (`Motion::arrive`, 140 ms). With animations off
//! it moves at once.

use dbb_launcher::layout::RectI;

use super::content::Panel;
use super::drag::Drag;
use super::geo::plan_of;
use super::paint::px;
use crate::popup::Reply;

/// A DPI change that reaches the host within this long of a move is the move's: it does not close the popup
/// (`Content::expects_system_change`).
pub(super) const SETTLE_MS: u64 = 500;

impl Panel {
    /// The cursor is at `at`. A panel whose monitor is not the one at `at` goes there; one that is on it stays (a panel
    /// that was leaving for another monitor and finds the cursor back stays too).
    pub(super) fn follow(&mut self, at: (i32, i32)) -> Reply {
        if self.motion.closing() {
            return Reply::IDLE;
        }
        let Some((work, dpi)) = (self.ports.work_area_at)(at.0, at.1) else {
            return Reply::IDLE;
        };
        let work = RectI::new(work.left, work.top, work.right, work.bottom);
        let here = (work, dpi) == (self.work, self.dpi);
        self.dest = (!here).then_some((work, dpi));
        if self.dest.is_none() || self.motion.in_transit() {
            // Nothing to start: the run that plays (if one does) ends at the right place.
            return Reply::IDLE;
        }
        if self.motion.leave() {
            self.drag.cancel();
            self.pressed = None;
            return Reply {
                redraw: true,
                ..Reply::IDLE
            };
        }
        self.settle_move();
        Reply {
            redraw: true,
            ..Reply::IDLE
        }
    }

    /// A frame of the clock found the close run of a move over: the panel is put where it goes.
    pub(super) fn arrive_if_away(&mut self) -> bool {
        if !self.motion.away() {
            return false;
        }
        self.settle_move();
        true
    }

    /// Puts the panel on the monitor of `dest` (or where it is when the cursor came back) and starts the open run there.
    fn settle_move(&mut self) {
        if let Some((work, dpi)) = self.dest.take() {
            self.work = work;
            self.dpi = dpi;
            // Page keys, the selection's scroll and the drag threshold are those of the new monitor; scrolling by zero
            // brings the first row back in range for its size.
            self.session.set_viewport(work, dpi);
            let _ = self.session.scroll(0);
            self.drag = Drag::new(px(4, dpi));
            self.wheel = 0;
            self.refresh();
            self.plan = plan_of(&self.geo, dpi);
            // The window is made for the new monitor: its blur, its region and the held scheme are set again.
            self.first_paint = true;
            self.moved_at = Some(self.now());
        }
        self.motion.arrive();
    }

    /// The host asks whether a system change that just reached it (a DPI change) is the move's.
    pub(super) fn moved_just_now(&self) -> bool {
        self.moved_at
            .is_some_and(|at| self.now().saturating_sub(at) < SETTLE_MS)
    }
}

#[cfg(test)]
mod tests;
