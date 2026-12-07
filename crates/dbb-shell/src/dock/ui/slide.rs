//! `impl View`: the slide of the dock to another monitor.

use super::shared::{slide_end, Shared, Slide, SlideCheck, SlideEnd, SlidePhase};
use super::{View, SLIDE};
use crate::anim::Anim;
use crate::bar::window::BarWindow;
use crate::dock::{placement, window_rect};
use crate::monitors::MonitorDesc;

impl View {
    // --- the move to another monitor (W13) -----------------------------------------------------------------------

    /// The device the dock is moving to while it slides, `None` at rest.
    pub(super) fn sliding_to(&self) -> Option<&str> {
        self.slide.as_ref().map(|s| s.to.device.as_str())
    }

    /// Moves the dock to monitor `to`: it slides down off its monitor, the reservation (one `QUERYPOS` + `SETPOS`,
    /// same registration) and the window go to `to` below its bottom edge, and it slides up. With animations off, or
    /// before the dock was placed, it jumps. Called again during a slide it turns toward the new monitor from where
    /// the window is.
    pub(super) fn move_to(&mut self, sh: &mut Shared, bar: &mut BarWindow, to: &MonitorDesc) {
        // A hidden dock is not on the screen: nothing to slide, it is there when it is revealed.
        if self.strip.is_none() || !self.animator.is_enabled() || self.is_hidden() {
            self.end_slide();
            bar.device = to.device.clone();
            self.layout(sh, bar, to);
            return;
        }
        let from = match &self.slide {
            Some(s) if s.phase == SlidePhase::Out => s.from.clone(),
            Some(s) => s.to.device.clone(),
            None => bar.device.clone(),
        };
        if from == to.device && self.slide.is_none() {
            return;
        }
        log::debug!("dock slides from {from} to {}", to.device);
        self.slide = Some(Slide {
            phase: SlidePhase::Out,
            from,
            to: to.clone(),
        });
        self.slide_changed = true;
        if !self.animator.start(SLIDE, Anim::slide(self.slide_f, 1.0)) {
            self.step_slide(sh, bar, std::slice::from_ref(to));
        }
    }

    /// Ends the slide where it stands: the window goes back to rest on the next placement.
    fn end_slide(&mut self) {
        self.slide_changed |= self.slide.is_some();
        self.slide = None;
        self.slide_f = 0.0;
        self.animator.cancel(SLIDE);
    }

    /// Ends the slide to `to` before its time: logs the cause and tells the app that follow's home may be wrong.
    pub(super) fn cut_slide(&mut self, sh: &mut Shared, to: &str, why: SlideEnd) {
        log::debug!("dock slide to {to} ends: {}", why.cause());
        sh.slide_cut = true;
        self.end_slide();
    }

    /// One step of the slide after a frame (or after a start that had nothing to animate): follows the animated value
    /// with the window, and changes the phase when one ended. `monitors` are the current ones: the target is read from
    /// them when the dock is below the old monitor's edge.
    pub(super) fn step_slide(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
    ) {
        while let Some((phase, to)) = self.slide.as_ref().map(|s| (s.phase, s.to.clone())) {
            if let Some(v) = self.animator.value(SLIDE) {
                self.slide_f = v;
            }
            if self.animator.is_running(SLIDE) {
                self.apply_slide(bar);
                return;
            }
            match phase {
                SlidePhase::Out => {
                    // The target as it is now: gone (unplugged) or no longer `follow` ends the slide here, the dock
                    // stays on its monitor.
                    let from = self
                        .slide
                        .as_ref()
                        .map(|s| s.from.clone())
                        .unwrap_or_default();
                    let now = slide_end(
                        sh.settings.monitor,
                        phase,
                        &from,
                        &to.device,
                        SlideCheck::Step(monitors),
                    );
                    let target = monitors.iter().find(|m| m.device == to.device).cloned();
                    let (Some(to), None) = (target, now) else {
                        self.cut_slide(sh, &to.device, now.unwrap_or(SlideEnd::TargetGone));
                        self.apply_slide(bar);
                        return;
                    };
                    // Below the old monitor's edge: the reservation and the window move, still out of sight.
                    if let Some(s) = self.slide.as_mut() {
                        s.phase = SlidePhase::In;
                    }
                    self.slide_f = 1.0;
                    bar.device = to.device.clone();
                    let t = std::time::Instant::now();
                    self.layout(sh, bar, &to);
                    log::debug!(
                        "dock slid out; reservation and window moved to {} in {} ms",
                        to.device,
                        t.elapsed().as_millis()
                    );
                    self.animator.start(SLIDE, Anim::slide(1.0, 0.0));
                }
                SlidePhase::In => {
                    log::debug!("dock slid in on {}", to.device);
                    self.end_slide();
                    self.apply_slide(bar);
                    return;
                }
            }
        }
    }

    /// The window at the current slide value, clipped to its monitor.
    pub(super) fn apply_slide(&mut self, bar: &mut BarWindow) {
        let (Some(strip), Some(g)) = (self.strip, self.geom) else {
            return;
        };
        let at = placement::slid(
            window_rect(strip, &g.metrics),
            self.monitor.bottom,
            self.offset(),
        );
        bar.glass().set_clip(placement::clip(at, self.monitor));
        if let Err(e) = bar.glass().move_to(at) {
            log::warn!("dock slide: {e}");
        }
        // The input window is cut like the visible one (only a clipped frame changes it).
        self.update_input(bar);
    }
}
