//! `impl View`: the auto-hide rule, its trigger window and the leave timer.

use std::time::{Duration, Instant};

use super::{View, HIDE};
use crate::anim::Anim;
use crate::bar::window::BarWindow;
use crate::bar::Rect;
use crate::dock::autohide::{self, notes, Machine};
use crate::dock::dodge;
use crate::dock::trigger::Trigger;
use crate::dock::window_rect;

impl View {
    /// The rule of a dock switched into the mode: new (no window placed yet) it starts hidden; one on the screen is shown
    /// and hides when `front` covers it and the cursor is not on it. Nothing known of the foreground window or of the
    /// glass counts as covered (the dock hides; it comes back at the first reading that says otherwise).
    pub(super) fn new_machine(&self, front: &dodge::Fronts) -> (Machine, bool) {
        let fresh = self.strip.is_none();
        let cover = self.covered_by(front).unwrap_or(true);
        let m = if fresh {
            Machine::new(true)
        } else {
            Machine::with(
                false,
                self.state.inside,
                self.drag.is_some() || self.menu_held || self.preview_hash.is_some(),
                cover,
            )
        };
        (m.with_start(self.start_here), fresh)
    }

    /// Brings the rule in line with `dock.space`: a dock new in the mode starts hidden (it comes up when nothing covers
    /// it, see [`View::sync_cover`]); one that was on the screen hides when the foreground window covers it and the
    /// cursor is not on it (after the leave time); leaving the mode brings it back.
    pub(super) fn sync_autohide(&mut self, front: &dodge::Fronts) {
        match (autohide::enabled(self.settings.space), self.ah.is_some()) {
            (true, false) => {
                // Without the trigger there would be no way to bring the dock back: no autohide then.
                let trigger = match Trigger::new() {
                    Ok(t) => t,
                    Err(e) => {
                        log::warn!("dock autohide: {e}; the dock stays where it is");
                        return;
                    }
                };
                // The inputs are set without stepping: the one `settle` decides on the timer (stepping them one by one
                // arms it at the first call and the answer is lost).
                let (mut m, fresh) = self.new_machine(front);
                let out = m.settle();
                log::info!(
                    "dock autohide: on ({})",
                    if fresh {
                        "starts hidden"
                    } else {
                        "hides after the cursor leaves"
                    }
                );
                self.ah = Some(m);
                self.trigger = Some(trigger);
                self.hide_f = if fresh {
                    autohide::HIDDEN
                } else {
                    autohide::SHOWN
                };
                self.slide_changed = true;
                self.leave_at = self.leave_after(out.timer);
            }
            (false, true) => {
                log::info!("dock autohide: off");
                self.ah = None;
                self.trigger = None;
                self.trigger_over = false;
                self.leave_at = None;
                self.animator.cancel(HIDE);
                self.hide_f = autohide::SHOWN;
                self.slide_changed = true;
            }
            _ => {}
        }
    }

    /// The leave time that follows a timer decision of the rule.
    fn leave_after(&self, timer: autohide::Timer) -> Option<Instant> {
        match timer {
            autohide::Timer::Arm => {
                Some(Instant::now() + Duration::from_millis(u64::from(autohide::LEAVE_MS)))
            }
            autohide::Timer::ArmReveal => {
                Some(Instant::now() + Duration::from_millis(u64::from(autohide::REVEAL_MS)))
            }
            autohide::Timer::Cancel => None,
            autohide::Timer::Keep => self.leave_at,
        }
    }

    /// The trigger window along the bottom edge of the monitor, or hidden (a fullscreen app runs there).
    ///
    /// As wide as the glass at rest. With another monitor under that span the bottom row is a pass-through edge: the
    /// reveal waits for a dwell there (`autohide::monitor_below`).
    pub(super) fn sync_trigger(&mut self, monitors: &[Rect]) {
        let (Some(strip), Some(g)) = (self.strip, self.geom) else {
            return;
        };
        let monitor = self.monitor;
        let fullscreen = self.fullscreen;
        let Some(t) = self.trigger.as_mut() else {
            return;
        };
        if fullscreen {
            t.hide();
        } else {
            let rect =
                autohide::trigger_rect(window_rect(strip, &g.metrics), g.metrics.glass_w, monitor);
            t.set_dwell(autohide::monitor_below(rect, monitors));
            t.place(rect);
        }
    }

    /// What the rule asked for: the leave timer and the slide.
    pub(super) fn apply_out(&mut self, bar: &mut BarWindow, out: autohide::Out) {
        self.leave_at = self.leave_after(out.timer);
        if let Some(to) = out.slide {
            self.slide_changed = true;
            if let Some(m) = &self.ah {
                notes::moving(&bar.device, to == autohide::SHOWN, m);
            }
            if to == autohide::SHOWN {
                // What changed while it was hidden (items, look, size) is drawn once, before it comes up.
                self.render(bar.glass());
            }
            // The input region is the glass again while it comes up.
            self.update_input(bar);
            if !self.animator.start(HIDE, Anim::slide(self.hide_f, to)) {
                // Animations off: it is there at once.
                self.hide_f = to;
                self.finish_hide(bar);
            }
        }
    }

    /// The slide of the hiding ended (or there is nothing to animate): the window is where it goes, and the rule moves on.
    fn finish_hide(&mut self, bar: &mut BarWindow) {
        self.apply_slide(bar);
        self.slide_changed = true;
        if let Some(m) = &self.ah {
            notes::arrived(&bar.device, m.phase());
        }
        let out = self.ah.as_mut().map(Machine::done);
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
        // Hidden: no input. Shown: the glass.
        self.update_input(bar);
    }

    /// After a frame: the window follows the animated value; when the slide ended the rule is told.
    pub(super) fn step_hide(&mut self, bar: &mut BarWindow) {
        let Some(phase) = self.ah.map(|m| m.phase()) else {
            return;
        };
        if let Some(v) = self.animator.value(HIDE) {
            self.hide_f = v;
        }
        if self.animator.is_running(HIDE) {
            self.apply_slide(bar);
        } else if matches!(phase, autohide::Phase::Revealing | autohide::Phase::Hiding) {
            self.finish_hide(bar);
        }
    }

    /// The screen point `cursor` is on the glass of this dock at rest (unknown: yes, nothing is changed).
    pub(super) fn cursor_on_glass(&self, bar: &mut BarWindow, cursor: Option<(i32, i32)>) -> bool {
        let (Some((x, y)), Some(g)) = (cursor, self.geom) else {
            return true;
        };
        let (w, p) = (bar.glass().rect(), crate::dock::piece(&g.metrics).rect);
        (w.left + p.left..w.left + p.right).contains(&x)
            && (w.top + p.top..w.top + p.bottom).contains(&y)
    }

    /// The cursor is on the trigger or the dock, or it is not.
    pub(super) fn sync_over(&mut self, bar: &mut BarWindow) {
        let over = self.trigger_over || self.state.inside;
        let out = self.ah.as_mut().map(|m| m.over(over));
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
    }

    /// A drag of a pinned icon, one of the dock's menus or an open hover preview holds the dock open.
    pub(super) fn sync_hold(&mut self, bar: &mut BarWindow) {
        let held = self.drag.is_some() || self.menu_held || self.preview_hash.is_some();
        let out = self.ah.as_mut().map(|m| m.hold(held));
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
    }

    /// Start (or search) opened (`on`) or closed on this dock's monitor: what the rule asks for; `None` when nothing changed
    /// or the dock is not in the mode.
    pub(super) fn start_out(&mut self, on: bool) -> Option<autohide::Out> {
        if std::mem::replace(&mut self.start_here, on) == on {
            return None;
        }
        self.ah.as_mut().map(|m| m.start_open(on))
    }

    /// [`View::start_out`] applied. A dock that comes up is put on top of the topmost windows once (never activated), so
    /// it shows beside Start; Start's own band stays above it and is not fought over.
    pub(super) fn sync_start(&mut self, bar: &mut BarWindow, on: bool) {
        if let Some(out) = self.start_out(on) {
            let reveal = out.slide == Some(autohide::SHOWN);
            self.apply_out(bar, out);
            if reveal {
                bar.set_topmost(true);
            }
        }
        // Start is open here and the dock is still down: the request was refused (the log has what the rule believed).
        if on {
            if let Some(m) = self.ah.filter(Machine::is_hidden) {
                notes::refused(
                    &bar.device,
                    "Start is open on its monitor",
                    &m,
                    self.fullscreen,
                );
            }
        }
    }

    /// The trigger of a hidden dock is what the cursor finds at its place, or something topmost lies over it (the sliver of
    /// explorer's auto-hide taskbar, a picture in picture window raised after it): then the cursor never reaches it and
    /// neither dock nor Start-less reveal works. Said in the log, and the trigger is put on top again. Called with every
    /// reading of the front windows.
    pub(super) fn check_trigger(&self, bar: &BarWindow) {
        let (true, Some(t)) = (self.is_hidden(), &self.trigger) else {
            return;
        };
        if let Some(under) = t.covered_by() {
            let class = dbb_win::backdrop::windows_set::class_name(under);
            notes::covered_trigger(&bar.device, under, &class);
            t.raise();
        }
    }

    /// The leave timer fired for the docks whose `leave_at` is not after `due`.
    pub(super) fn leave_due(&mut self, bar: &mut BarWindow, due: Instant) {
        if !self.leave_at.is_some_and(|at| at <= due) {
            return;
        }
        self.leave_at = None;
        let out = self.ah.as_mut().map(Machine::timer);
        if let Some(out) = out {
            self.apply_out(bar, out);
        }
    }
}
