//! The launcher's one deadline, for the app's `TIMER_LAUNCHER`: the delayed history write, and the feed from the window
//! model that waits for its turn (`Launcher::feed_later`, so a burst of window changes is one rebuild).

use std::time::Instant;

use super::Launcher;

impl Launcher {
    /// When the app's deadline timer must call [`Launcher::on_deadline`] (the history write) and, for the feed, ask
    /// [`Launcher::take_feed_due`]: the earlier of the two; `None` when nothing waits.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        [self.history.deadline(), self.feed_deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    pub(crate) fn on_deadline(&mut self, now: Instant) {
        self.history.write_if_due(now);
    }

    /// Writes the history pick that still waits for its deadline (the session ends: one atomic file write).
    pub(crate) fn flush_history(&mut self) {
        self.history.flush();
    }
}
