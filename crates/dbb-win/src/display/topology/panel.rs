//! The laptop panel on the control worker (`docs/display-item.md` 4.3 and 7.3): the `wmi::Panel` the jobs `Read`, `Write`
//! and `Watch` drive, and the `wmi::Shared` the UI shares with it.
//!
//! The UI never makes the panel: it offers a percent to [`panel_shared`] (`Shared::offer`; send `Job::Write` only when it
//! said `true`) and reads `Shared::brightness` in the popover's `external_changed`. The worker makes the [`Panel`] at a
//! `Job::Read` (every popover open: the pairing with a display is made again) and drops it with the worker, which cancels
//! the event query.

use std::sync::{Arc, OnceLock};

use super::super::{snapshot, wmi::Panel, wmi::Shared, Job, Notify};

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// The UI's end of the laptop panel: the write mailbox and the state its row shows. One per process.
pub fn panel_shared() -> Arc<Shared> {
    Arc::clone(SHARED.get_or_init(Shared::new))
}

/// What the control worker holds of the panel.
pub(super) struct Holder {
    shared: Arc<Shared>,
    notify: Notify,
    panel: Option<Panel>,
    /// The popover is open: the event query runs (again after a `Read` made a new panel).
    watching: bool,
}

impl Holder {
    pub(super) fn new(notify: Notify) -> Self {
        Self::with_shared(panel_shared(), notify)
    }

    fn with_shared(shared: Arc<Shared>, notify: Notify) -> Self {
        Self {
            shared,
            notify,
            panel: None,
            watching: false,
        }
    }

    /// Runs one of `Read`, `Write`, `Watch`; any other job does nothing. `true` while the event query runs: the worker
    /// then does not leave after its idle time.
    pub(super) fn run(&mut self, job: Job) -> bool {
        match job {
            Job::Read => self.read(),
            Job::Write => match &mut self.panel {
                Some(panel) => panel.write(),
                // No panel (never opened, or none paired): the value in the mailbox goes nowhere. Left there, the next
                // `offer` would say "a write is queued" for the rest of the session and the slider would stay dead.
                None => self.shared.clear_mailbox(),
            },
            Job::Watch(on) => {
                self.watching = on;
                if let Some(panel) = &mut self.panel {
                    panel.watch(on);
                }
            }
            _ => {}
        }
        self.watching && self.panel.is_some()
    }

    fn read(&mut self) {
        // The old panel goes first: its event query is cancelled before a new one may start.
        self.panel = None;
        let displays = snapshot::snapshot().displays;
        self.panel = Panel::open(&self.shared, &self.notify, &displays)
            .ok()
            .flatten();
        if let Some(panel) = &mut self.panel {
            panel.watch(self.watching);
        }
        // `Panel::open` holds the first reading (or `Unsupported`) now: the row reads it.
        (self.notify)();
    }
}

#[cfg(test)]
mod tests;
