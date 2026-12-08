//! `impl View`: one frame of the clock (the animators advance, the frame limit decides, the dock draws) and the switch of
//! the animations.

use dbb_win::frame_clock::Frame as ClockFrame;

use super::shared::Shared;
use super::tick::{self, Phases};
use super::{anim_id, View, HIDE, PRESS, SCALE, SHIFT, SLIDE};
use crate::bar::window::BarWindow;
use crate::dock::items::Slot;
use crate::monitors::MonitorDesc;

impl View {
    /// The state of the two slides after the animator advanced, for [`tick::draws`].
    fn phases(&self) -> Phases {
        Phases {
            slide: self.slide.is_some(),
            slide_running: self.animator.is_running(SLIDE),
            hide: self.is_sliding(),
            hide_running: self.animator.is_running(HIDE),
        }
    }

    /// One frame of the clock (the clock was acknowledged by `DockUi`): advance the animations and draw. A dock with a
    /// frame-rate limit (`motion.fps_ratio`, [`View::limit`]) draws on some ticks only; the tick that ends the run
    /// always draws (the clock parks with it), and so does one on which a slide changes phase ([`tick::draws`]).
    pub(super) fn on_frame(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
        frame: ClockFrame,
    ) {
        let sliding = self.is_sliding();
        let running = self.animator.on_frame(frame.target);
        let phases = self.phases();
        if !tick::draws(&mut self.limit, frame.target, frame.period, running, phases) {
            // Not drawn, but the animation is on: the refraction keeps deferring its backdrop frames to the next draw
            // (below 20 fps the grace period would otherwise run out between two draws and they would present alone).
            bar.glass().set_animating(true);
            return;
        }
        self.step_slide(sh, bar, monitors);
        self.step_hide(bar);
        // The window moved under a cursor that may be still: the hover follows it, in the same turn as the slide.
        if sliding {
            self.sync_cursor(sh, bar, None);
        }
        // A refraction frame that arrives while the dock animates rides on this tick's present (and the next ones).
        bar.glass().set_animating(running || self.slide.is_some());
        self.render(bar.glass());
        if !running && !self.state.inside {
            // Everything is at rest: forget the values (they equal the defaults).
            for it in self.slots.iter().filter_map(Slot::item) {
                self.animator.cancel(anim_id(it.hash(), SCALE));
                self.animator.cancel(anim_id(it.hash(), PRESS));
                if self.drag.is_none() {
                    self.animator.cancel(anim_id(it.hash(), SHIFT));
                }
            }
        }
    }

    /// `UISettings.AnimationsEnabled`. Off: running animations end where they were going.
    pub(super) fn set_animations(
        &mut self,
        sh: &mut Shared,
        bar: &mut BarWindow,
        monitors: &[MonitorDesc],
        on: bool,
    ) {
        if self.animator.set_enabled(on) {
            // A running slide is finished: its phases run through now (no frame will come for them).
            if self.slide.is_some() {
                self.step_slide(sh, bar, monitors);
            }
            self.step_hide(bar);
            self.render(bar.glass());
        }
    }
}
