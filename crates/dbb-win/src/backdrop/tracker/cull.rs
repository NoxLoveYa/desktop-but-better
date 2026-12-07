//! The tracker's side of the occlusion cull: which windows hide nothing, and when a change of a window makes a new list
//! because it may show what the last list left out.
//!
//! `Behind::cull` names the windows that hide a culled window (the covers) and the frame each hid it with. A cover that
//! moves or resizes may uncover it, so that is a new list; any other window moving changes nothing the cull decided. Two
//! gaps remain, both one frame at most and both only a missed hole in the glass for that frame: a cover that is moved
//! by a program (`SetWindowPos`, no move or size loop) is seen by its location event, after DWM drew the window there;
//! and a cover that turns translucent without moving (a style change makes no event) is seen at its next location
//! event or at the next structural event. A program that moves a cover in steps (a tiling window manager) makes a new
//! list at every step; each is a set of property updates, not new registrations.

use super::super::{
    geometry::Rect,
    windows_set::{self, behind, Behind, Rules},
};
use super::{is_zoomed, ThumbTracker};

impl ThumbTracker {
    /// The list of windows behind the region now, cut by the options' rules ([`behind`]).
    pub(super) fn windows_behind(&self) -> Behind {
        let animating = self.not_a_cover();
        let include = self
            .options
            .window_filter
            .as_ref()
            .map(|f| &**f as &dyn Fn(isize) -> bool);
        let rules = Rules {
            animating: &animating,
            occlusion_cull: self.options.occlusion_cull,
            shadows: self.options.shadows,
            include,
            skip_process: self.skip_process,
        };
        behind(self.mirror, self.region(), &self.own, &rules)
    }

    /// The windows that hide nothing for the occlusion cull ([`windows_set::Rules::animating`]): animating ones, ones
    /// in a move or size loop (they move at every frame, and are not covers: a drag would make a new list at each
    /// step), ones whose zoom state changes (a maximise or restore-down morph that has not been laid out yet: DWM still
    /// draws the old frame), and ones whose thumbnail is DWM's placeholder (the mirror shows nothing of them).
    pub(super) fn not_a_cover(&self) -> impl Fn(isize) -> bool + '_ {
        move |h| {
            self.animator.get(h).is_some()
                || self.sizing.contains(&h)
                || self.set.is_placeholder(h)
                || is_zoomed(h) != self.zoomed.contains(&h)
        }
    }

    /// True when window `h`, whose visible frame is now `frame`, may show what the last list culled: it hid a culled
    /// window and its frame is not the one it hid it with, or it is not opaque any more; or it is culled itself and
    /// has moved from where it was hidden. A window that hid nothing, or one whose frame is unchanged, never does.
    pub(super) fn may_uncover(&self, h: isize, frame: Rect) -> bool {
        self.set.is_culled(h)
            || (self.cull.is_cover(h)
                && (self.cull.uncovered_by(h, frame) || !windows_set::window_is_opaque(h)))
    }

    /// True when a window the last list counted as a cover turned out to have a placeholder thumbnail, which is known
    /// only once it is registered: the list is made again without it.
    pub(super) fn cover_is_placeholder(&self) -> bool {
        self.cull
            .covers
            .iter()
            .any(|&(h, _)| self.set.is_placeholder(h))
    }

    /// A move or size loop of window `h` starts: if it hid a culled window it stops being a cover now (its frame
    /// changes at every step), so what it hid is listed again before the first step shows it.
    pub(super) fn on_move_size_start(&mut self, h: isize) {
        self.sizing.insert(h);
        if self.cull.is_cover(h) {
            self.rebuild();
        }
    }

    /// A move or size loop of window `h` ends: it may be a cover again, so the list is made again (once, not at every
    /// step) when it is in the list and opaque.
    pub(super) fn on_move_size_end(&mut self, h: isize) {
        if self.sizing.remove(&h)
            && self.options.occlusion_cull
            && self.set.contains(h)
            && windows_set::window_is_opaque(h)
        {
            self.rebuild();
        }
    }
}

#[cfg(test)]
mod tests;
