//! The timers of the panel, the bubble retries and the self-tests. One-shot deadlines only: nothing
//! here polls.

use std::time::{Duration, Instant};

use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

use crate::{app::UserEvent, running::Running};

pub(super) const STATS_INTERVAL: Duration = Duration::from_millis(250);
pub(super) const IDLE_AFTER: Duration = Duration::from_millis(350);
pub(super) const INITIAL_SNAPSHOT_DELAY: Duration = Duration::from_millis(500);

impl Running {
    /// Timers for the panel and the snapshot test; returns when to wake next (`None` =
    /// sleep until an event). One-shot deadlines only: nothing here polls.
    pub(crate) fn schedule(
        &mut self,
        el: &ActiveEventLoop,
        proxy: &EventLoopProxy<UserEvent>,
    ) -> Option<Instant> {
        let now = Instant::now();
        let mut wake: Option<Instant> = None;
        let mut soonest = |t: Instant| wake = Some(wake.map_or(t, |w| w.min(t)));

        if let Some(t) = self.panel.repaint_at {
            if t <= now {
                self.panel.repaint_at = None;
                self.panel.window.request_redraw();
            } else {
                soonest(t);
            }
        }
        for slot in [&mut self.panel_due, &mut self.idle_due] {
            if let Some(t) = *slot {
                if t <= now {
                    *slot = None;
                    self.panel.window.request_redraw();
                } else {
                    soonest(t);
                }
            }
        }
        if let Some(t) = self.initial_due {
            if t <= now {
                self.initial_due = None;
                if let Err(e) = self.initial_snapshot() {
                    errln!("error: {e}");
                    self.failure_exit(el, e);
                }
            } else {
                soonest(t);
            }
        }
        for slot in [&mut self.bubble_retry, &mut self.fade_due] {
            if let Some(t) = *slot {
                if t <= now {
                    *slot = None;
                    self.bubble.window.request_redraw();
                } else {
                    soonest(t);
                }
            }
        }
        // Live backdrop: the 60 fps cap held a frame back until this deadline.
        if let Some(t) = self.live.as_ref().and_then(|l| l.due) {
            if t <= now {
                if let Err(e) = self.on_capture(el) {
                    errln!("error: {e}");
                    self.failure_exit(el, e);
                }
            } else {
                soonest(t);
            }
        }
        if let Some(t) = self.snapshot_wake(el, proxy) {
            soonest(t);
        }
        if let Some(t) = self.drop_test_wake(el) {
            soonest(t);
        }
        wake
    }
}
