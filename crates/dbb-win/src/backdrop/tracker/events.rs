//! The window events the tracker reacts to: show, hide, destroy, minimise start and end, and the
//! rest (which rebuild the list or move a thumbnail).

use std::sync::atomic::Ordering;

use super::super::{
    anim::{curves::curves_for, Kind as AnimKind},
    fidelity::WindowFacts,
    win_events::Kind,
    windows_set,
};
use super::{is_zoomed, ThumbTracker};

impl ThumbTracker {
    /// `at`: when the hook callback was entered ([`qpc_100ns`] units), the time an animation counts
    /// from.
    pub(super) fn on_window(&mut self, kind: Kind, h: isize, at: i64) {
        match kind {
            Kind::Destroy => self.on_destroy(h, at),
            Kind::Show | Kind::Uncloaked => self.on_show(kind, h, at),
            Kind::Hide => self.on_hide(h, at),
            Kind::MinimizeStart => self.on_minimize_start(h, at),
            Kind::MinimizeEnd => self.on_minimize_end(h, at),
            _ => {
                // A window that was hidden for having no content may have some now.
                self.set.recheck(h);
                match kind {
                    Kind::MoveSizeStart => {
                        self.sizing.insert(h);
                    }
                    Kind::MoveSizeEnd => {
                        self.sizing.remove(&h);
                    }
                    _ => {}
                }
                if kind.is_structural() {
                    // A cloak of a window that is nowhere near the region changes nothing in the list.
                    if kind != Kind::Cloaked || self.can_change_list(h) {
                        self.rebuild();
                    }
                } else if kind == Kind::Location {
                    self.on_location(h, at);
                }
            }
        }
    }

    /// `EVENT_SYSTEM_MINIMIZESTART`: the window shrinks into its taskbar button (DWM keeps drawing
    /// its thumbnail); it is no longer in the window list, so the animation holds its slot.
    fn on_minimize_start(&mut self, h: isize, at: i64) {
        self.set.recheck(h);
        if self
            .animator
            .get(h)
            .is_some_and(|a| a.kind == AnimKind::Minimize)
        {
            // Found by the rebuild of the reorder that came first: this event is the time the
            // curves were measured from.
            let hook_ms = f64::from(curves_for(AnimKind::Minimize.event()).call_to_hook_ms);
            self.animator.retime(h, at - (hook_ms * 10_000.0) as i64);
        } else if !self.animator.is_exiting(h) {
            self.begin(AnimKind::Minimize, h, at);
        }
        self.rebuild();
    }

    /// `EVENT_SYSTEM_MINIMIZEEND`: the window grows back from the button. DWM draws it from its
    /// first frame, so it behaves like an arriving window (the list has it again).
    fn on_minimize_end(&mut self, h: isize, at: i64) {
        // Restored while it was still shrinking: no animation measured for that.
        self.animator.cancel(h);
        self.remember_rects(h);
        self.begin(AnimKind::Restore, h, at);
        self.rebuild();
    }

    /// `Destroy` is delivered for every window object that goes (child windows too, and for
    /// windows that no longer exist: `GetAncestor` could not tell): only a window of the set
    /// matters.
    fn on_destroy(&mut self, h: isize, at: i64) {
        self.seen.remove(&h);
        self.rects.remove(&h);
        self.visibles.remove(&h);
        self.zoomed.remove(&h);
        self.sizing.remove(&h);
        if !self.set.contains(h) {
            return;
        }
        // A window that is minimising or being destroyed while minimised has no close animation.
        if self
            .animator
            .get(h)
            .is_some_and(|a| a.kind == AnimKind::Minimize)
        {
            self.animator.cancel(h);
            self.rebuild();
            return;
        }
        // `DestroyWindow` of a visible window hides it first: the `Hide` event came before and
        // started an animation, which is the close.
        if self.animator.is_exiting(h) {
            // Nothing changed for the list since the hide: no rebuild. The animation counts as a
            // close.
            if self.animator.retarget(h, AnimKind::Close) {
                let s = &self.shared.stats;
                let _ = s
                    .hides
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
                s.closes.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        self.begin(AnimKind::Close, h, at);
        self.rebuild();
    }

    fn on_hide(&mut self, h: isize, at: i64) {
        self.set.recheck(h);
        if self.set.contains(h) && !self.animator.is_exiting(h) {
            self.begin(AnimKind::Hide, h, at);
        }
        if self.can_change_list(h) {
            self.rebuild();
        }
    }

    /// Whether a show, hide or cloak of window `h` can change the list: the window is in it (or animates), or it
    /// reaches the region. One that does not changes nothing a rebuild would find, and a rebuild costs a DWM query
    /// per window below the mirror. A window that moves into the region later is picked up by its location event
    /// ([`on_location`](Self::on_location)). A window whose rectangle is not known (gone) counts: it may have been
    /// anywhere.
    fn can_change_list(&self, h: isize) -> bool {
        self.set.contains(h)
            || self.animator.get(h).is_some()
            || windows_set::window_rect(h).is_none_or(|rect| {
                windows_set::touches(h, rect, self.options.shadows, &self.region().rect())
            })
    }

    /// A window was shown or uncloaked. Only the first show of a window DWM draws is an "open": a
    /// window shown again after a hide has no animation, and a window that starts cloaked or comes
    /// back from a shell cloak (another desktop) has none that was measured.
    fn on_show(&mut self, kind: Kind, h: isize, at: i64) {
        self.set.recheck(h);
        let drawn = WindowFacts::read(h).skip_reason().is_none();
        if drawn {
            self.remember_rects(h);
            // A window that shows already maximised does not morph.
            if is_zoomed(h) {
                self.zoomed.insert(h);
            } else {
                self.zoomed.remove(&h);
            }
        }
        if self.animator.is_exiting(h) {
            // Shown again while it was leaving: DWM does not animate that either.
            self.animator.cancel(h);
        } else if drawn && self.seen.insert(h) && kind == Kind::Show {
            self.begin(AnimKind::Open, h, at);
        } else if drawn {
            self.seen.insert(h);
        }
        if self.can_change_list(h) {
            self.rebuild();
        }
    }
}
