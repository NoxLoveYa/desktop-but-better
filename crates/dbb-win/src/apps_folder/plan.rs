//! The pure decisions of the apps folder worker: the dedupe of a list, the debounce of changes, what a wait result means.
//! No operating system here, so the tests need none.

use std::time::{Duration, Instant};

use super::AppEntry;

/// How long after the **last** change the list is read again (start-launcher.md §3).
pub(super) const DEBOUNCE: Duration = Duration::from_secs(2);

/// Drops entries with no id or no name, and later entries with an id seen before (the first one keeps its place; it takes
/// over a target the later one has and it lacks). Order is otherwise the folder's.
pub(super) fn dedupe(list: Vec<AppEntry>) -> Vec<AppEntry> {
    let mut seen: std::collections::HashMap<String, usize> =
        std::collections::HashMap::with_capacity(list.len());
    let mut out: Vec<AppEntry> = Vec::with_capacity(list.len());
    for entry in list {
        if entry.id.is_empty() || entry.name.is_empty() {
            continue;
        }
        match seen.get(&entry.id) {
            Some(&at) => {
                if out[at].target.is_none() {
                    out[at].target = entry.target;
                }
            }
            None => {
                seen.insert(entry.id.clone(), out.len());
                out.push(entry);
            }
        }
    }
    out
}

/// True for a local or UNC file path: a drive letter followed by `\`, or `\\`. A URL (`https://…`), a shell parsing
/// name and a relative path are not file targets.
pub(super) fn is_file_path(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with(r"\\")
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
}

/// A new list is worth a post when it differs from the last one posted (or none was posted yet).
pub(super) fn is_news(last: Option<&[AppEntry]>, new: &[AppEntry]) -> bool {
    last != Some(new)
}

/// Waits before the retries of a failed read: 2 s, 10 s, 60 s after the failures. After the third retry fails the worker
/// waits for the next change notification.
pub(super) const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(60),
];

/// The dirty flag with its clock: every change moves the deadline to `DEBOUNCE` after it, so a burst of changes (an
/// installer writing many files) makes one read, 2 s after the last of them. A failed read sets a later deadline
/// ([`Debounce::retry_after_failure`]) through the same clock; a change resets the retry count.
#[derive(Debug, Default)]
pub(super) struct Debounce {
    deadline: Option<Instant>,
    failures: usize,
}

impl Debounce {
    /// A change was seen at `now`. Any number of changes seen in one wake count as one: only the latest time matters.
    /// The retry count starts again.
    pub(super) fn mark(&mut self, now: Instant) {
        self.deadline = Some(now + DEBOUNCE);
        self.failures = 0;
    }

    /// A read failed at `now`: the next read is due after the next of [`RETRY_DELAYS`]. False (and clean) once the
    /// delays are used up; only a change notification brings the next read then.
    pub(super) fn retry_after_failure(&mut self, now: Instant) -> bool {
        match RETRY_DELAYS.get(self.failures) {
            Some(delay) => {
                self.failures += 1;
                self.deadline = Some(now + *delay);
                true
            }
            None => {
                self.deadline = None;
                false
            }
        }
    }

    /// A read succeeded: the retry count starts again.
    pub(super) fn succeeded(&mut self) {
        self.failures = 0;
    }

    /// How long the wait may sleep: `None` (forever) while clean, otherwise the time left to the deadline (zero when due).
    pub(super) fn timeout(&self, now: Instant) -> Option<Duration> {
        Some(self.deadline?.saturating_duration_since(now))
    }

    /// Dirty and the deadline has come.
    pub(super) fn due(&self, now: Instant) -> bool {
        self.timeout(now) == Some(Duration::ZERO)
    }

    /// The list was read: clean again.
    pub(super) fn clear(&mut self) {
        self.deadline = None;
    }
}

/// What a `MsgWaitForMultipleObjectsEx` result means for a wait on `n` handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wake {
    /// Handle `i` of the list is signalled.
    Signal(usize),
    /// A message is in the queue (the apartment must pump it).
    Messages,
    Timeout,
    Failed,
}

const WAIT_TIMEOUT: u32 = 258;

pub(super) fn decode(result: u32, n: usize) -> Wake {
    let n = n as u32;
    match result {
        r if r < n => Wake::Signal(r as usize),
        r if r == n => Wake::Messages,
        WAIT_TIMEOUT => Wake::Timeout,
        _ => Wake::Failed,
    }
}

/// The wait's timeout in milliseconds: rounded up (never wake a hair early and sleep again for 0 ms), `INFINITE` for
/// `None`, and never `INFINITE` by accident for a long finite time.
pub(super) fn timeout_ms(t: Option<Duration>) -> u32 {
    const INFINITE: u32 = u32::MAX;
    match t {
        None => INFINITE,
        Some(d) => u32::try_from(d.as_nanos().div_ceil(1_000_000))
            .map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1)),
    }
}
