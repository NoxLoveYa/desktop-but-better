//! `Host::handle`: what one raw message does to a popup.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_CANCEL, TME_LEAVE, TRACKMOUSEEVENT,
};

use super::{
    dispatch::hwnd, input::press_for_bar, pin::Lost, CloseReason, Event, Host, Outcome, Raw, Reply,
    FAR, QUEUE,
};
use crate::glass_window::Look;

impl Host {
    /// What the popup asks the list for: `Close` when it is over, `Pin` or `Unpin` when the user asked to move it.
    /// `user_window`: for a press on a pinned popup, the window the user had (see `Hosts::user_window`), else 0.
    pub(super) fn handle(&mut self, raw: Raw, user_window: isize) -> Outcome {
        // The press as the window got it: a press passed on to a bar keeps its own button.
        let original = raw;
        // Everything below sees the middle button as the content asked for it (`Content::wants_middle`).
        let raw = match raw {
            Raw::Event(event) if !self.content.wants_middle() => Raw::Event(event.without_middle()),
            raw => raw,
        };
        if let Some(outcome) = self.closing(raw) {
            return outcome;
        }
        let reply = match self.reply_to(raw, original, user_window) {
            Ok(reply) => reply,
            Err(outcome) => return outcome,
        };
        if reply.close {
            return Outcome::Close(CloseReason::Content);
        }
        if reply.redraw {
            let plans = self.content.plan();
            if plans.is_empty() {
                return Outcome::Close(CloseReason::Content);
            }
            self.sync(plans);
        }
        self.apply_timer(reply.timer);
        self.follow_content();
        match self.content.take_pin_request() {
            Some(true) if !self.mode.is_pinned() => Outcome::Pin,
            Some(false) if self.mode.is_pinned() => Outcome::Unpin,
            _ => Outcome::Stay,
        }
    }

    /// The messages that end the popup (or are ignored by a pinned one) without the content hearing of them. `None`:
    /// not one of them.
    fn closing(&mut self, raw: Raw) -> Option<Outcome> {
        match raw {
            Raw::Dismiss => Some(Outcome::Close(CloseReason::Dismissed)),
            // The app's key goes to the active popup only.
            Raw::ToActive(_) if self.mode.is_pinned() => Some(Outcome::Stay),
            Raw::DismissActive => Some(if self.mode.is_pinned() {
                Outcome::Stay
            } else {
                Outcome::Close(CloseReason::Dismissed)
            }),
            Raw::System(dpi) => Some(
                if self.mode.system_change_closes() && !self.content.expects_system_change(dpi) {
                    Outcome::Close(CloseReason::Dismissed)
                } else {
                    Outcome::Stay
                },
            ),
            _ => None,
        }
    }

    /// The reply of the content to `raw`, or (`Err`) the answer of the host when the content hears nothing: the
    /// messages for the windows and the refraction sources never reach it. `original`: `raw` before the middle button was
    /// turned into another one for the content.
    fn reply_to(&mut self, raw: Raw, original: Raw, user_window: isize) -> Result<Reply, Outcome> {
        match raw {
            Raw::Lost => self.lost(),
            Raw::Leave => {
                self.tracking = false;
                Ok(self.content.event(Event::MouseMove { x: FAR, y: FAR }))
            }
            Raw::Event(event)
                if event.is_press()
                    && self.mode.outside_press_closes()
                    && event
                        .button_position()
                        .is_some_and(|(x, y)| !self.over_glass(x, y)) =>
            {
                if let Raw::Event(first) = original {
                    self.pass_press_on(first);
                }
                Err(Outcome::Close(CloseReason::Dismissed))
            }
            Raw::ToActive(event) => Ok(self.content.event(event)),
            Raw::Activated => {
                self.content.raised();
                self.follow_content();
                Err(Outcome::Stay)
            }
            Raw::Event(event) => {
                if event == Event::Timer {
                    let window = self.timer_window();
                    self.timer.fired(window);
                }
                if self.mode.is_pinned() {
                    self.pinned_pointer(event, user_window);
                }
                Ok(self.content.event(event))
            }
            Raw::Frame { wp, lp } => self.frame(wp, lp),
            Raw::TimeChanged => Ok(self.content.time_changed()),
            Raw::External => Ok(self.content.external_changed()),
            Raw::Look(look) => self.look_changed(look),
            Raw::Redraw => {
                // A window with nothing owed costs a flag test.
                for window in &mut self.windows {
                    window.draw();
                }
                Err(Outcome::Stay)
            }
            Raw::Backdrop => {
                for window in &mut self.windows {
                    window.on_backdrop_wake();
                }
                self.after_backdrop();
                Err(Outcome::Stay)
            }
            Raw::BackdropDeadline => {
                for window in &mut self.windows {
                    window.on_backdrop_deadline();
                }
                self.after_backdrop();
                Err(Outcome::Stay)
            }
            Raw::Facts => {
                self.feed_all();
                Err(Outcome::Stay)
            }
            Raw::Retry => {
                for window in &mut self.windows {
                    window.retry_refraction();
                }
                self.after_backdrop();
                Err(Outcome::Stay)
            }
            // Answered by `closing` before (`DismissWidget`: by `step`, which never hands it to a host).
            Raw::Dismiss | Raw::DismissActive | Raw::DismissWidget(_) | Raw::System(_) => {
                Err(Outcome::Stay)
            }
        }
    }

    /// A press outside the glass that closes the popup: when the content asks for it (`Content::outside_press_reaches_bars`)
    /// and a bar is under the pointer, the bar gets the press too. The mouse is still captured here, which is why the bar
    /// would never hear it; the release that follows the close reaches the bar by itself.
    fn pass_press_on(&self, press: Event) {
        if !self.content.outside_press_reaches_bars() {
            return;
        }
        if let (Some((x, y)), Some((msg, mk))) = (press.button_position(), press_for_bar(press)) {
            crate::glass_window::press_to_bar(x, y, msg, mk);
        }
    }

    /// The look the bars have changed: drawn again, only when it differs from the one in use.
    fn look_changed(&mut self, look: Look) -> Result<Reply, Outcome> {
        if look == self.look {
            return Err(Outcome::Stay);
        }
        self.look = look;
        Ok(Reply {
            redraw: true,
            ..Reply::IDLE
        })
    }

    /// Activation, focus or capture was lost: the reply of the content, or the end of the popup.
    fn lost(&mut self) -> Result<Reply, Outcome> {
        // The capture may be what went: a flag that says "held" would keep a pinned popup from taking it again.
        if self.captured && !self.has_capture() {
            self.captured = false;
        }
        match self.mode.on_lost(self.foreground_is_ours()) {
            Lost::Close => Err(Outcome::Close(CloseReason::Dismissed)),
            // The user went to another program: a pinned popup lets the foreground go and stays.
            Lost::Disengage => {
                self.disengage();
                Ok(self.content.event(Event::CaptureLost))
            }
            // The popup keeps the foreground but lost the mouse capture (or focus): the button-up that would end a
            // press or a drag may never arrive.
            Lost::Stay => Ok(self.content.event(Event::CaptureLost)),
        }
    }
}

/// `TrackMouseEvent` on `window` is cancelled: no `WM_MOUSELEAVE` comes for it later (the window may belong to another
/// popup by then).
pub(super) fn cancel_tracking(window: isize) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_CANCEL | TME_LEAVE,
        hwndTrack: hwnd(window),
        dwHoverTime: 0,
    };
    // SAFETY: a live local and a window of ours; a window that is gone fails.
    let _ = unsafe { TrackMouseEvent(&mut track) };
}

/// Drops what is queued for `windows`: the messages that hiding them sent (activation, focus, capture) are for a popup that
/// is over, and the next popup may own these very windows.
pub(super) fn forget_messages_of(windows: &[isize]) {
    let _ = QUEUE.try_with(|q| {
        q.borrow_mut()
            .retain(|m| m.win == 0 || !windows.contains(&m.win))
    });
}
