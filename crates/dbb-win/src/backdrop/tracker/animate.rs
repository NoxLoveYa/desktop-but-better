//! The animating half of the tracker: starting an animation ([`ThumbTracker::begin`]), the clock
//! tick that lays the poses out, and the location changes that may start a maximise or a
//! restore-down morph or only move a thumbnail.

use std::sync::atomic::Ordering;

use super::super::{
    anim::{
        curves::curves_for, eligibility::animates, probe::LandingRecord, Animation,
        Kind as AnimKind,
    },
    geometry::{shadow_margin, Margin, Rect},
    thumbs::{self, Posing},
    windows_set::{frame_bounds, reach, visible_region, window_rect},
};
use super::{
    exit::{deferred_rebuild_due, under_of},
    is_iconic, is_zoomed, ThumbTracker,
};
use crate::{clock::qpc_100ns, monitor::monitor_at};

/// The height of the Windows taskbar at 96 DPI: where a minimising window goes when the shell gave
/// no answer (the measured anchor of the primary monitor is its top edge).
const TASKBAR_HEIGHT_96: f32 = 48.0;

/// Where a window with no answer from the shell shrinks to when it minimises: the top edge of the
/// taskbar at the middle of the monitor that holds `rect` (the measured anchor on the test machine
/// was the top edge of the taskbar, at the x of the window's button, which is not known without the
/// shell).
pub fn fallback_button(rect: Rect, dpi_scale: f32) -> (f32, f32) {
    let (cx, cy) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    match monitor_at(cx, cy) {
        Some(m) => (
            m.x as f32 + m.w as f32 / 2.0,
            (m.y + m.h as i32) as f32 - TASKBAR_HEIGHT_96 * dpi_scale,
        ),
        None => (cx as f32, rect.bottom as f32),
    }
}

/// The rectangle a window flying between `rect` and the point `p` ranges over.
fn flight(rect: Rect, p: (f32, f32)) -> Rect {
    rect.union(&Rect {
        left: p.0.floor() as i32,
        top: p.1.floor() as i32,
        right: p.0.ceil() as i32 + 1,
        bottom: p.1.ceil() as i32 + 1,
    })
}

/// The DPI whose shadow margin is the widest a window has (500 % scaling is the top of Windows' range, 480 is the
/// nearest standard step): [`far_from`] must not ask the window for its own.
const WIDEST_SHADOW_DPI: u32 = 480;

/// Whether a window at `rect` (and at `prev`, where it was before) is surely nowhere near `clip`: with the widest
/// shadow and the slack of [`ThumbTracker::reaches`], neither rectangle nor anything between them touches it.
fn far_from(rect: Rect, prev: Option<Rect>, clip: &Rect) -> bool {
    let range = prev.map_or(rect, |p| rect.union(&p));
    let slack = Margin {
        left: 16,
        top: 16,
        right: 16,
        bottom: 16,
    };
    slack
        .grow(shadow_margin(WIDEST_SHADOW_DPI).grow(range))
        .intersect(clip)
        .is_none()
}

/// The visible frame of a window that now has window rectangle `rect`, from the pair `(rect_before, visible_before)`
/// it had: the invisible border stays the same.
fn shift_visible(rect_before: Rect, visible_before: Rect, rect: Rect) -> Rect {
    Rect {
        left: rect.left + (visible_before.left - rect_before.left),
        top: rect.top + (visible_before.top - rect_before.top),
        right: rect.right + (visible_before.right - rect_before.right),
        bottom: rect.bottom + (visible_before.bottom - rect_before.bottom),
    }
}

impl ThumbTracker {
    /// Starts the animation of `kind` for `h`, if the options allow it, DWM animates this kind of
    /// window and it reaches the region. `at`: when the hook callback of the event was entered.
    /// Returns whether one started.
    pub(super) fn begin(&mut self, kind: AnimKind, h: isize, at: i64) -> bool {
        if !self.options.anim.plays(kind) || self.clock.is_none() {
            return false;
        }
        let mut button = None;
        let (rect, dpi_scale) = match kind {
            AnimKind::Open => {
                let Some(rect) = window_rect(h) else {
                    return false;
                };
                if !animates(h) || !self.reaches(h, rect) {
                    return false;
                }
                (rect, thumbs::dpi_scale(h))
            }
            // A window that leaves is already in the set (so it reaches the region), and the
            // window itself may be gone: what the thumbnail remembers is what there is.
            AnimKind::Hide | AnimKind::Close => match self.set.info(h) {
                Some(info) if info.animated => (info.rect, info.dpi_scale),
                _ => return false,
            },
            // A window that minimises may not be in the set (its list entry went with the first
            // location change of the minimise, or it never touched the region before the flight):
            // the rectangle it had is the last one seen. The flight to the button may cross the
            // region.
            AnimKind::Minimize => {
                let (rect, dpi_scale, animated) = match self.set.info(h) {
                    Some(i) => (i.rect, i.dpi_scale, i.animated),
                    None => match self.rects.get(&h) {
                        Some(&r) => (r, thumbs::dpi_scale(h), animates(h)),
                        None => return false,
                    },
                };
                if !animated {
                    return false;
                }
                let b = self.button_for(rect, dpi_scale);
                if !self.reaches(h, flight(rect, b)) {
                    return false;
                }
                button = Some(b);
                (rect, dpi_scale)
            }
            AnimKind::Restore => {
                let Some(rect) = window_rect(h) else {
                    return false;
                };
                if !animates(h) {
                    return false;
                }
                let dpi_scale = thumbs::dpi_scale(h);
                let b = self.button_for(rect, dpi_scale);
                if !self.reaches(h, flight(rect, b)) {
                    return false;
                }
                button = Some(b);
                (rect, dpi_scale)
            }
            // `begin_morph` calls `launch` itself (it knows the old rectangle).
            AnimKind::Maximize | AnimKind::RestoreDown => return false,
        };
        self.launch(kind, h, at, rect, dpi_scale, Morph::None, button);
        true
    }

    /// Maximise or restore-down of `h`: `old` is its visible frame before (its rectangle when that
    /// is not known), `new` the window rectangle it has now and `visible` the visible frame in it.
    fn begin_morph(
        &mut self,
        kind: AnimKind,
        h: isize,
        old: Option<Rect>,
        (new, visible): (Rect, Rect),
        at: i64,
    ) -> bool {
        if !self.options.anim.plays(kind) || self.clock.is_none() {
            return false;
        }
        let Some(old) = old else {
            return false;
        };
        if old == visible || !animates(h) || !self.reaches(h, old.union(&new)) {
            return false;
        }
        self.launch(
            kind,
            h,
            at,
            new,
            thumbs::dpi_scale(h),
            Morph::From { old, visible },
            None,
        );
        true
    }

    /// Whether a window whose rectangle ranges over `r` (animating) touches the region; a window
    /// that does not costs a clock for nothing. The animated rectangle stays within a few px of `r`.
    fn reaches(&self, h: isize, r: Rect) -> bool {
        let slack = Margin {
            left: 16,
            top: 16,
            right: 16,
            bottom: 16,
        };
        slack
            .grow(reach(h, r, self.options.shadows))
            .intersect(&self.region().rect())
            .is_some()
    }

    /// The point a minimise or restore scales about: [`TrackerShared::button`] when something knows
    /// the window's taskbar button, else the middle of the taskbar's top edge
    /// ([`fallback_button`]).
    fn button_for(&self, rect: Rect, dpi_scale: f32) -> (f32, f32) {
        let known = *self.shared.button.lock().unwrap_or_else(|p| p.into_inner());
        known.unwrap_or_else(|| fallback_button(rect, dpi_scale))
    }

    /// Starts the animation (the checks are done).
    #[allow(clippy::too_many_arguments)]
    fn launch(
        &mut self,
        kind: AnimKind,
        h: isize,
        at: i64,
        rect: Rect,
        dpi_scale: f32,
        morph: Morph,
        button: Option<(f32, f32)>,
    ) {
        let curves = curves_for(kind.event());
        let t0 = at - (f64::from(curves.call_to_hook_ms) * 10_000.0) as i64;
        let under = if kind.is_exit() {
            under_of(&self.order, h)
        } else {
            Vec::new()
        };
        let (from, visible) = match morph {
            Morph::None => (None, None),
            Morph::From { old, visible } => (Some(old), Some(visible)),
        };
        self.animator.start(Animation {
            hwnd: h,
            kind,
            t0,
            rect,
            dpi_scale,
            under,
            from,
            visible,
            button,
        });
        let s = &self.shared.stats;
        let counter = match kind {
            AnimKind::Open => &s.opens,
            AnimKind::Hide => &s.hides,
            AnimKind::Close => &s.closes,
            AnimKind::Minimize => &s.minimizes,
            AnimKind::Restore => &s.restores,
            AnimKind::Maximize => &s.maximizes,
            AnimKind::RestoreDown => &s.restore_downs,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    /// A compositor frame (at most the cap): lays the animated thumbnails out for the time the next
    /// frame shows, ends the animations that are over.
    pub(super) fn on_tick(&mut self) {
        if self.animator.is_empty() {
            // An animation that ended without a last tick of its own (the set was rebuilt, the window went away) leaves
            // the probe armed and samples in the burst: they end here, not at the start of the next burst.
            if self.last_arm.is_some() || self.estimate.burst_len() > 0 {
                self.end_burst();
            }
            self.sync_clock();
            return;
        }
        // The sample of the previous tick's update, if its mirror frame has come.
        self.take_landing();
        // The time of the compositor frame the clock woke for, not of this handler (a thread hop
        // later, by a varying amount), plus the lead.
        let tick = self
            .clock_state
            .as_ref()
            .map_or(0, |c| c.tick_at.load(Ordering::SeqCst));
        let at = if tick > 0 {
            tick + self.lead_100ns()
        } else {
            self.frame_time()
        };
        let over = self.animator.expire(at);
        // This is the last tick of the burst: the clock parks after it.
        let burst_over = self.animator.is_empty();
        // A window that left is gone first (a last full-opacity pose for it would show for a
        // frame).
        let mut rebuild = false;
        // Only looked up (a monitor query) when an animation ends: most ticks end none.
        let mut looked_up = None;
        for a in &over {
            if a.kind.is_exit() {
                self.set.remove(a.hwnd);
            } else {
                let visible = *looked_up.get_or_insert_with(|| visible_region(self.set.region()));
                if a.rect.intersect(&visible) == Some(visible) {
                    // A window that covers the region may now hide what is under it: the
                    // occlusion cull (held off while it faded in) applies again. Any other window
                    // changes nothing.
                    rebuild = true;
                }
            }
        }
        // The rebuild held back while a window was leaving: due when the last one is gone.
        if deferred_rebuild_due(self.dirty, self.animator.exiting().count()) {
            rebuild = true;
        }
        self.set.update_poses(&Posing::at(&self.animator, at));
        self.shared
            .stats
            .thumbs
            .store(self.set.len(), Ordering::Relaxed);
        if rebuild {
            self.rebuild();
        } else {
            self.sync_clock();
        }
        if burst_over {
            self.end_burst();
        } else if tick > 0 {
            // The update calls have returned: from now on the first mirror frame is the one it landed in.
            let posted_at = qpc_100ns();
            self.shared.probe.arm(tick, posted_at);
            self.last_arm = Some((tick, posted_at));
            self.shared.stats.probe_arms.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Takes the landing sample of the tick armed last (the probe has it, or the mirror has not shown a
    /// frame since) into the burst, and into the trace when the spike asks for one.
    fn take_landing(&mut self) {
        let Some((tick_at, posted_at)) = self.last_arm.take() else {
            return;
        };
        let landing = self.shared.probe.take();
        if let Some(l) = landing {
            self.estimate.sample(l, self.frame_ms);
            let s = &self.shared.stats;
            s.landing_samples
                .store(self.estimate.accepted(), Ordering::Relaxed);
            s.landing_rejected
                .store(self.estimate.rejected(), Ordering::Relaxed);
        }
        if self.shared.probe.tracing() {
            self.shared.probe.record(LandingRecord {
                tick_at,
                posted_at,
                landing,
            });
        }
    }

    /// The animation burst is over (the last animation ended, or the mirror paused): its samples fold into
    /// the estimate, and the probe stops waiting. The only place the estimate changes.
    pub(super) fn end_burst(&mut self) {
        self.take_landing();
        self.estimate.end_burst(self.frame_ms);
        self.shared.probe.clear();
        self.shared.stats.landing_est_100ns.store(
            self.estimate.current().unwrap_or(i64::MIN),
            Ordering::Relaxed,
        );
    }

    /// A location change of a window that is not listed and nowhere near the region, before and after: nothing
    /// to lay out and no morph to start. Only what a later morph or minimise needs is kept, with the cheap calls: no
    /// DWM query for the visible frame (the old border offsets are applied to the new rectangle), no DPI query.
    fn note_far_window(&mut self, h: isize, rect: Rect, prev: Option<Rect>) {
        if !is_iconic(h) {
            self.rects.insert(h, rect);
            let visible = match (prev, self.visibles.get(&h)) {
                (Some(pr), Some(pv)) => shift_visible(pr, *pv, rect),
                _ => rect,
            };
            self.visibles.insert(h, visible);
            // Kept in step, so a later location change does not read as a zoom change.
            if is_zoomed(h) {
                self.zoomed.insert(h);
            } else {
                self.zoomed.remove(&h);
            }
        }
        self.shared
            .stats
            .ignored_moves
            .fetch_add(1, Ordering::Relaxed);
    }

    /// A window moved or resized: a maximise or restore-down morph starts, or its thumbnail is
    /// laid out again, or the list changes because it now reaches the region (or no longer does).
    pub(super) fn on_location(&mut self, h: isize, at: i64) {
        let Some(rect) = window_rect(h) else {
            return;
        };
        let prev = self.rects.get(&h).copied();
        if !self.set.contains(h)
            && self.animator.get(h).is_none()
            && !self.cull.is_cover(h)
            && far_from(rect, prev, &self.region().rect())
        {
            self.note_far_window(h, rect, prev);
            return;
        }
        // Read once: the maps below, the morph and the cull all use it.
        let visible = frame_bounds(h).unwrap_or(rect);
        // A minimised window is parked far off screen: its rectangle is not one to remember.
        if !is_iconic(h) {
            let old = self.rects.insert(h, rect);
            let old_visible = self.visibles.insert(h, visible);
            let zoomed = is_zoomed(h);
            if zoomed != self.zoomed.contains(&h) {
                if zoomed {
                    self.zoomed.insert(h);
                } else {
                    self.zoomed.remove(&h);
                }
                // A window dragged off its maximised state (or snapped by hand) is not morphed by
                // DWM.
                let kind = if zoomed {
                    AnimKind::Maximize
                } else {
                    AnimKind::RestoreDown
                };
                let free = !self.sizing.contains(&h) && !self.animator.is_exiting(h);
                if free && self.begin_morph(kind, h, old_visible.or(old), (rect, visible), at) {
                    // The thumbnail is laid out with the first pose now, not at the next tick (it
                    // would show once at the new rectangle), and a window that did not reach the
                    // region before joins the list.
                    self.rebuild();
                    return;
                }
            }
        }
        // A window that hid what the list culled and may not cover that any more makes a new list wherever it is (also
        // one that is not registered, or no longer touches the region): `may_uncover` is false for any other window.
        if self.may_uncover(h, visible) {
            self.rebuild();
            return;
        }
        let clip = self.region().rect();
        // The shadow counts as part of the window.
        let touches = reach(h, rect, self.options.shadows)
            .intersect(&clip)
            .is_some();
        if self.set.contains(h) {
            // Still touching the region: two rectangles. Otherwise the list changes.
            if touches {
                self.set.move_window(h, rect);
                self.shared.stats.moves.fetch_add(1, Ordering::Relaxed);
            } else {
                self.rebuild();
            }
        } else if touches {
            // A window that was elsewhere now reaches the region.
            self.rebuild();
        } else {
            self.shared
                .stats
                .ignored_moves
                .fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// What a maximise or a restore-down morphs from and to.
enum Morph {
    /// Not a morph.
    None,
    /// From the visible frame `old` to the visible frame `visible`.
    From { old: Rect, visible: Rect },
}

#[cfg(test)]
mod tests;
