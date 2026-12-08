//! `impl Host`: the frame hook (`Content::animating`) and the text input glue (`Content::wants_text`, `Content::caret`).
//! The rules are in `frame` and `text` (pure); this file asks the content and does the windows.

use dbb_win::frame_clock::{Frame, FrameClock, FrameClockOptions};
use windows::Win32::Foundation::{LPARAM, WPARAM};

use crate::popup::{
    dispatch::hwnd,
    frame::{self, Pacer, WM_FRAME},
    text::{self, CaretStep},
    Event, Host, Outcome, Reply, FACTS,
};

impl Host {
    /// After an event, and at open: the frame clock and the text input follow what the content says now.
    pub(in crate::popup) fn follow_content(&mut self) {
        // A redraw the run still owed when it ended (or the jump of a content with no clock) is drawn now; the popup has
        // no way to close from here, so a content with no window left is left to its next event.
        if self.follow_frames() {
            let plans = self.content.plan();
            if !plans.is_empty() {
                self.sync(plans);
            }
        }
        if !self.mode.is_pinned() {
            // The message loop asks `popup::wants_text` for the window that has the keyboard: the active popup's first.
            text::set_wanting(self.windows[0].input_hwnd(), self.content.wants_text());
        }
    }

    /// The clock is held while the content animates (made when it first does) and given back when it stops. `true`: a
    /// frame is owed to the screen (the last redraw of the motion was skipped by the limit, or the content jumped to its
    /// end because there is no clock).
    fn follow_frames(&mut self) -> bool {
        let animating = self.content.animating();
        if self.pacer.is_none() && animating && !self.no_clock {
            let input = hwnd(self.windows[0].input_hwnd());
            match FrameClock::new(input, WM_FRAME, FrameClockOptions::default()) {
                Ok(clock) => self.pacer = Some(Pacer::new(clock)),
                Err(e) => {
                    self.no_clock = true;
                    log::warn!("popup: no frame clock ({e}); the motion jumps to its end");
                }
            }
        }
        if frame::finishes_now(animating, self.pacer.is_some()) {
            let reply = self.content.event(Event::Frame {
                now: frame::FINISH_NOW,
            });
            self.apply_timer(reply.timer);
            return reply.redraw;
        }
        let starting = animating && self.pacer.as_ref().is_some_and(|p| !p.is_held());
        let rate = if starting {
            self.frame_rate()
        } else {
            (1.0, 0)
        };
        self.pacer
            .as_mut()
            .is_some_and(|pacer| pacer.follow(animating, || rate))
    }

    /// The frame limit of the monitor the popup is on: `motion.fps_ratio` on its refresh rate (0 Hz, no limit, while the
    /// app has not told the popups the monitors).
    fn frame_rate(&self) -> (f32, u32) {
        let device = self.device();
        let hz = FACTS
            .try_with(|f| {
                f.borrow()
                    .place(device.as_deref())
                    .monitor
                    .map_or(0, |m| m.refresh_hz)
            })
            .unwrap_or(0);
        frame::current_rate(device.as_deref(), hz)
    }

    /// One tick of the clock: the content moves on, and the popup draws if the limit says a frame is due (the last tick
    /// always does). A tick that arrives with no run on (one posted before the clock was given back) is acknowledged and
    /// dropped.
    pub(in crate::popup) fn frame(&mut self, wp: usize, lp: isize) -> Result<Reply, Outcome> {
        let lparam = LPARAM(lp);
        let Some(pacer) = self.pacer.as_mut() else {
            return Err(Outcome::Stay);
        };
        if !pacer.ack(lparam) || !pacer.is_held() {
            return Err(Outcome::Stay);
        }
        let frame = Frame::from_message(WPARAM(wp), lparam);
        let mut reply = self.content.event(Event::Frame { now: frame.target });
        let running = self.content.animating();
        reply.redraw = pacer.settle(frame.target, frame.period, running, reply.redraw);
        Ok(reply)
    }

    /// After a redraw: the hidden caret and the IME's windows go where the content is typing, when that changed.
    pub(in crate::popup) fn place_caret(&mut self) {
        if self.mode.is_pinned() {
            return;
        }
        let wanted = if self.content.wants_text() {
            self.content.caret()
        } else {
            None
        };
        let step = self.caret.step(wanted);
        text::apply_caret(self.windows[0].input_hwnd(), step);
    }

    /// No more text for the message loop (and no half surrogate left of this popup's), no caret: the popup is closing or
    /// pinned (a pinned popup never takes the keyboard on its own).
    pub(in crate::popup) fn end_text(&mut self) {
        let input = self.windows[0].input_hwnd();
        text::set_wanting(input, false);
        if self.caret.is_placed() {
            self.caret.step(None);
            text::apply_caret(input, CaretStep::Remove);
        }
    }

    /// The popup is closing: no more text for the message loop, no caret, no clock (its thread is joined before the
    /// windows go).
    pub(in crate::popup) fn end_motion_and_text(&mut self) {
        self.end_text();
        self.pacer = None;
    }
}
