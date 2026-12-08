//! `impl GlassWindow`: the scheme of the backdrop: the luma read, its poll and the cross-fade.

use std::time::Instant;

use dbb_glass::{scheme::mean_luma, SchemeMode, Shape};

use super::{
    geometry::{combine_luma, luma_pieces},
    Refraction, FADE_STEP, READ_POLL, READ_POLLS_MAX,
};
use crate::glass_window::{gpu::ReadState, GlassWindow};

/// A luma read may start: the scheme is automatic and refraction is live, and a hold (`GlassWindow::hold_scheme`) has
/// not already got its read of this live period.
pub(super) fn may_measure(
    scheme_auto: bool,
    live: bool,
    held: bool,
    measured_since_live: bool,
) -> bool {
    scheme_auto && live && !(held && measured_since_live)
}

impl Refraction {
    pub(in crate::glass_window) fn set_scheme_held(&mut self, held: bool) {
        self.scheme_held = held;
    }

    /// A luma read may start now (see [`may_measure`]).
    pub(super) fn may_measure(&self, scheme_auto: bool) -> bool {
        may_measure(
            scheme_auto,
            self.machine.is_live(),
            self.scheme_held,
            self.measured_since_live,
        )
    }

    /// A luma read completed with a measurement.
    pub(super) fn note_measured(&mut self) {
        self.measured_since_live = true;
    }

    /// The window left live (paused, suspended, failed, back to option B): the next live period gets a read again.
    pub(super) fn left_live(&mut self) {
        self.measured_since_live = false;
    }
}

impl GlassWindow {
    /// Starts a luma measurement (at most `LUMA_FPS` times a second, by the callers).
    pub(super) fn measure_scheme(&mut self, now: Instant) {
        self.start_measure(now);
    }

    /// Starts reading the backdrop under the pieces back: one copy of every piece's rectangle into one buffer, no wait.
    /// The result is collected by [`poll_luma`](Self::poll_luma) at the next look (a few milliseconds on, or the next
    /// frame). `false` when nothing was started (scheme not automatic, not live, a read in flight, no rectangles).
    pub(super) fn start_measure(&mut self, now: Instant) -> bool {
        if !self.refraction.may_measure(self.look.scheme_auto) {
            return false;
        }
        let Some(render) = self.render.as_mut() else {
            return false;
        };
        let grow = self.refraction.grow as i32;
        let (mut rects, mut shapes) = (Vec::new(), Vec::new());
        for p in luma_pieces(&self.content.pieces) {
            let s = crate::glass_window::look::Snapped::of(p.rect);
            if s.w < 1 || s.h < 1 {
                continue;
            }
            rects.push([s.left + grow, s.top + grow, s.w, s.h]);
            shapes.push((
                [s.w as u32, s.h as u32],
                Shape {
                    half_w: s.w as f32 / 2.0,
                    half_h: s.h as f32 / 2.0,
                    radius: p.radius,
                },
            ));
        }
        if !render.start_readback(&rects) {
            return false;
        }
        self.refraction.read_shapes = shapes;
        self.refraction.read_polls = 0;
        self.refraction.read_due = Some(now + READ_POLL);
        crate::msgs::post_backdrop();
        true
    }

    /// Looks at the luma read in flight, without blocking: done, it gives the scheme state the mean luma; not yet done,
    /// it is looked at again shortly (a bounded number of times); stale or failed, it is dropped. A hand-over that waited
    /// for it presents its first frame whatever came of it.
    pub(super) fn poll_luma(&mut self, now: Instant) {
        self.refraction.read_due = None;
        let hwnd = self.hwnd();
        let Some(render) = self.render.as_mut() else {
            self.finish_first();
            return;
        };
        match render.poll_readback() {
            ReadState::Waiting => {
                self.refraction.read_polls += 1;
                if self.refraction.read_polls >= READ_POLLS_MAX {
                    log::debug!(
                        "refraction {hwnd:#x}: a luma read did not finish in time; dropped"
                    );
                    render.abandon_readback();
                    self.finish_first();
                } else {
                    self.refraction.read_due = Some(now + READ_POLL);
                    crate::msgs::post_backdrop();
                }
            }
            ReadState::Done(bgra) => {
                let shapes = std::mem::take(&mut self.refraction.read_shapes);
                let samples: Vec<(f32, f32)> = bgra
                    .iter()
                    .zip(&shapes)
                    .filter_map(|(px, (size, shape))| {
                        mean_luma(px, *size, *shape).map(|l| (l, (size[0] * size[1]) as f32))
                    })
                    .collect();
                if let Some(luma) = combine_luma(&samples) {
                    self.refraction.note_measured();
                    self.refraction.scheme.measure(luma);
                    if self.refraction.scheme.retarget(SchemeMode::Auto, now) {
                        self.refraction.fade_due = self
                            .refraction
                            .scheme
                            .animating()
                            .then_some(now + FADE_STEP);
                        self.apply_scheme();
                    }
                }
                self.finish_first();
            }
            ReadState::Idle => self.finish_first(),
        }
    }

    /// The hand-over was waiting for the first luma: its frame is presented now.
    fn finish_first(&mut self) {
        if self.refraction.release_first() {
            self.present_first();
        }
    }

    /// Gives up the luma read in flight (the source stops, the window is suspended or leaves refraction). A hand-over
    /// that waited for it never happens.
    pub(super) fn abandon_luma(&mut self) {
        // Rule 3 of the scheme hold (start-launcher.md §8.2.2): every way out of live passes here, so the next live
        // period gets its first read again. Keep this call if the function moves.
        self.refraction.left_live();
        self.refraction.read_due = None;
        self.refraction.read_shapes.clear();
        self.refraction.first_waits = false;
        if let Some(render) = self.render.as_mut() {
            render.abandon_readback();
        }
    }

    /// One step of a scheme cross-fade.
    pub(super) fn step_fade(&mut self, now: Instant) {
        self.refraction.scheme.advance(now);
        self.refraction.fade_due = self
            .refraction
            .scheme
            .animating()
            .then_some(now + FADE_STEP);
        self.apply_scheme();
        // A step that moved the look is followed by the owner's repaint (`take_look_changed`), which draws the frame: this
        // one would be a second present for the same step. A step that moved nothing has nothing to draw either way.
        if !self.refraction.look_changed {
            self.draw_frame();
        }
    }
}
