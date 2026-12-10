//! The program names of the Run command's completions (`docs/launcher-extras.md` §3.2.3): when they are read, how long
//! they are kept, and when they are dropped. The read itself is `Os::read_run_words` (one short-lived worker).
//!
//! Never a timer and never while the panel is closed: a read starts only for a `Need(RunWords)` of an open panel, when
//! the list is missing or older than ten minutes, and the cache is dropped when the environment changed and when the
//! panel closes with a list older than ten minutes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dbb_launcher::run::RunWords;

/// How long a read list is reused.
pub(in crate::launcher) const MAX_AGE: Duration = Duration::from_secs(10 * 60);

/// The held list, and the read that is on its way.
#[derive(Default)]
pub(in crate::launcher) struct Cache {
    /// The list the completions use (also while a newer read is on its way) and when it was read; `None` when it is
    /// empty: a failed read is tried again at the next ask.
    words: Option<(Arc<RunWords>, Option<Instant>)>,
    /// The newest read asked for; an answer of another token is dropped.
    token: u64,
    reading: bool,
}

impl Cache {
    /// A read to start for a `Need(RunWords)` at `now`: its token. `None` when one is on its way or the list is
    /// younger than [`MAX_AGE`].
    pub(in crate::launcher) fn ask(&mut self, now: Instant) -> Option<u64> {
        let fresh = matches!(&self.words, Some((_, Some(at))) if now.duration_since(*at) < MAX_AGE);
        if self.reading || fresh {
            return None;
        }
        self.reading = true;
        self.token += 1;
        Some(self.token)
    }

    /// The thread of the read could not start: no answer will come.
    pub(in crate::launcher) fn not_started(&mut self) {
        self.reading = false;
    }

    /// The answer of the read `token`. Whether it was taken (a stale one is dropped).
    pub(in crate::launcher) fn answered(
        &mut self,
        token: u64,
        words: Arc<RunWords>,
        now: Instant,
    ) -> bool {
        if token != self.token || !self.reading {
            return false;
        }
        self.reading = false;
        let at = (!words.is_empty()).then_some(now);
        self.words = Some((words, at));
        true
    }

    /// The names the completions use; `None` before the first read came.
    pub(in crate::launcher) fn words(&self) -> Option<Arc<RunWords>> {
        self.words.as_ref().map(|(w, _)| Arc::clone(w))
    }

    /// The panel closed at `now`: a list older than [`MAX_AGE`] goes (it would only serve until the next read answers, and
    /// the next ask starts that read anyway), and so does one that is empty. A younger one stays for the next open.
    pub(in crate::launcher) fn panel_closed(&mut self, now: Instant) {
        let stale = match &self.words {
            Some((_, Some(at))) => now.saturating_duration_since(*at) >= MAX_AGE,
            Some((_, None)) => true,
            None => false,
        };
        if stale {
            self.words = None;
        }
    }

    /// The PATH or `App Paths` may have changed (`WM_SETTINGCHANGE "Environment"`): the list goes, and an answer of a
    /// read that was on its way is stale.
    pub(in crate::launcher) fn environment_changed(&mut self) {
        self.words = None;
        self.reading = false;
        self.token += 1;
    }
}

#[cfg(test)]
mod tests;
