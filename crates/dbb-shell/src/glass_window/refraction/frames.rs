//! `impl GlassWindow`: taking source frames and drawing them, and the hand-overs between option B and refraction.

use std::time::Instant;

use dbb_win::backdrop::BackdropSource;

use super::throttle::Go;
use crate::glass_window::{
    mode::{Failure, Phase},
    GlassWindow,
};

impl GlassWindow {
    // --- frames -----------------------------------------------------------------------------------------------------

    /// Takes the newest frame of the source and draws it (or keeps it for the hand-over). A frame of another region than
    /// the current one is stale (the window moved after it was captured) and is dropped.
    pub(super) fn take_and_draw(&mut self, now: Instant) {
        let Some(frame) = self
            .refraction
            .source
            .as_mut()
            .and_then(BackdropSource::take)
        else {
            return;
        };
        crate::trace::count("bd-taken", 0);
        if self.refraction.region != Some(frame.region) {
            crate::trace::count("bd-stale", 0);
            self.refraction.stats.stale += 1;
            self.drop_source_frame();
            return;
        }
        match self.refraction.machine.phase() {
            Phase::Starting { .. } => {
                self.refraction.first = Some(frame);
                let actions = self.refraction.machine.first_frame();
                self.run(actions, now);
            }
            Phase::Live => {
                // The luma read of an earlier frame, if one is in flight: looked at with every frame, never waited for.
                if self.refraction.read_due.is_some() {
                    self.poll_luma(now);
                }
                let uploaded = self.render.as_mut().is_some_and(|r| r.upload(frame));
                if !uploaded {
                    self.drop_source_frame();
                } else {
                    crate::trace::count("bd-uploaded", 0);
                    self.refraction.pace.done(now);
                    self.backdrop_new = true;
                    // A dock animation presents a frame at every compositor frame: this one rides on the next of them
                    // instead of presenting twice in one (`Animating` owes the draw at a deadline if that never comes).
                    // A hand-over still waiting for its first luma presents nothing (`draw_frame`): `finish_first` does.
                    if !self.refraction.animating.defers(now) {
                        self.draw_frame();
                    }
                    self.refraction.stats.drawn += 1;
                    self.note_backdrop_changed(now);
                }
            }
            Phase::Paused | Phase::Dwm => {}
        }
    }

    /// A frame the source published was not put on the glass: the source must not compare the next one with it.
    fn drop_source_frame(&mut self) {
        if let Some(source) = self.refraction.source.as_mut() {
            source.frame_dropped();
        }
    }

    /// The first frame is here: full glass items over the new backdrop texture, then the first frame is drawn and
    /// presented. With an automatic scheme the first luma is read first (a few milliseconds, never waited for), so the
    /// frame has the right scheme at once. The sprites go one compositor frame after that frame ([`hide_sprites`]).
    pub(super) fn hand_over(&mut self, now: Instant) {
        let Some(frame) = self.refraction.first.take() else {
            return;
        };
        let grow = self.refraction.grow;
        let Some(render) = self.render.as_mut() else {
            return;
        };
        render.enter_refraction(grow);
        if !render.upload(frame) {
            let actions = self.refraction.machine.fail(Failure::SourceError);
            self.run(actions, now);
            return;
        }
        self.refraction.shown = false;
        self.refraction.hide_due = None;
        self.refraction.leave_due = None;
        self.refraction.stats.hand_overs += 1;
        self.refraction.pace.done(now);
        self.refraction.luma_gate.done(now);
        self.backdrop_new = true;
        self.dirty = true;
        self.refraction.first_waits = self.start_measure(now);
        if !self.refraction.first_waits {
            self.present_first();
        }
    }

    /// Presents the first refraction frame.
    pub(super) fn present_first(&mut self) {
        self.draw_frame();
        log::info!("refraction {:#x}: live", self.hwnd());
        if self.refraction.popup {
            let stats = self.refraction.stats;
            crate::trace::launcher::liquid(self.hwnd(), stats.sessions, stats.reused);
        }
    }

    /// The first refraction frame is on screen: the DWM sprites go now (see `draw_frame`). They are left for one
    /// compositor frame so a frame DWM composes late still shows glass; for that frame both are visible.
    pub(super) fn hide_sprites(&mut self) {
        self.refraction.hide_due = None;
        if !self.refraction.live() {
            return;
        }
        self.refraction.set_shown(true);
        self.sprites_stale = true;
        self.draw_frame();
    }

    /// Back to option B: the sprites show again, committed at once; the scene gets overlay-only glass, `AutoVsync`, one
    /// compositor frame later ([`leave_overlay`](Self::leave_overlay)). Until then the refraction frame stays under the
    /// returning sprites, the one frame where both are visible.
    pub(super) fn show_dwm(&mut self, now: Instant) {
        self.refraction.shown = false;
        self.refraction.hide_due = None;
        self.refraction.fade_due = None;
        self.abandon_luma();
        // The scheme in use goes back to the app's: the content follows it.
        self.apply_scheme();
        self.sprites_stale = true;
        if !self.shown {
            // Off the screen (a popup that was hidden, or is being parked): nobody sees a frame in between, so there is
            // no compositor frame to wait for and nothing to present or commit.
            self.refraction.leave_due = None;
            self.leave_overlay();
            return;
        }
        self.commit_sprites();
        self.refraction.leave_due = Some(now + self.frame_delay());
        crate::msgs::post_backdrop();
    }

    /// The second half of [`show_dwm`](Self::show_dwm). A window that is off the screen only swaps its scene: what it
    /// owes is drawn when it is shown again.
    pub(super) fn leave_overlay(&mut self) {
        self.refraction.leave_due = None;
        if let Some(render) = self.render.as_mut() {
            render.leave_refraction();
        }
        self.dirty = true;
        if self.shown {
            self.draw_frame();
        }
    }

    /// A new backdrop frame is on the glass: the scheme may need to follow it.
    fn note_backdrop_changed(&mut self, now: Instant) {
        // Also nothing while the scheme is held and already measured: the gate would arm its timer for no read.
        if !self.refraction.may_measure(self.look.scheme_auto) {
            return;
        }
        match self.refraction.luma_gate.request(now) {
            Go::Now => {
                self.refraction.luma_gate.done(now);
                self.measure_scheme(now);
            }
            Go::Later(_) | Go::Queued => {}
        }
    }
}
