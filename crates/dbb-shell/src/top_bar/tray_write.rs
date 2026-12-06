//! The write of `top_bar.tray_expanded` after a click on the chevron, off the UI thread (the settings file is a disk write
//! and a rename; the bar must not wait for it). One worker at a time; clicks that come while it writes are coalesced to the
//! last value. Every click has a sequence number: [`done`] is the number of the last one the worker is through with, so the
//! UI can tell an echo of the settings watcher that is older than its last click ([`super::bars`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The last value waiting for the worker, and whether a worker runs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Slot {
    pending: Option<(bool, u64)>,
    running: bool,
}

impl Slot {
    /// Stores `value` (click number `seq`) over the one waiting. `true`: no worker runs, one must be started.
    fn put(&mut self, value: bool, seq: u64) -> bool {
        self.pending = Some((value, seq));
        !std::mem::replace(&mut self.running, true)
    }

    /// The next write for the worker. `None`: nothing waits, the worker is done (it is not running any more).
    fn take(&mut self) -> Option<(bool, u64)> {
        let next = self.pending.take();
        if next.is_none() {
            self.running = false;
        }
        next
    }
}

static SLOT: Mutex<Slot> = Mutex::new(Slot { pending: None, running: false });
static DONE: AtomicU64 = AtomicU64::new(0);

fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|p| p.into_inner())
}

/// The number of the last click whose write is over (done or failed).
pub fn done() -> u64 {
    DONE.load(Ordering::Acquire)
}

/// Whether a click (number `seq`, 0: none yet) has not been written yet: the file may still hold an older value.
pub fn pending(seq: u64) -> bool {
    done() < seq
}

/// Writes `top_bar.tray_expanded = value` on a worker (click number `seq`, increasing).
pub fn queue(value: bool, seq: u64) {
    if !slot().put(value, seq) {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("tray-setting".into()).spawn(work) {
        log::warn!("top bar: no worker to write top_bar.tray_expanded: {e}");
        slot().running = false;
        DONE.fetch_max(seq, Ordering::AcqRel);
    }
}

fn work() {
    loop {
        let Some((value, seq)) = slot().take() else { return };
        match dbb_config::settings_path() {
            Some(path) => {
                if let Err(e) = dbb_config::update(&path, |s| s.top_bar.tray_expanded = value) {
                    log::warn!("top bar: cannot write top_bar.tray_expanded: {e}");
                }
            }
            None => log::warn!("top bar: no settings file (LOCALAPPDATA is not set)"),
        }
        // Over, written or not: an echo older than this click is no longer possible.
        DONE.fetch_max(seq, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_that_come_while_a_write_runs_are_coalesced_to_the_last_value() {
        let mut s = Slot::default();
        assert!(s.put(true, 1), "the first click starts the worker");
        assert_eq!(s.take(), Some((true, 1)), "the worker takes it and writes");
        // Three clicks during the write: one worker already runs, nobody starts another.
        assert!(!s.put(false, 2));
        assert!(!s.put(true, 3));
        assert!(!s.put(false, 4));
        assert_eq!(s.take(), Some((false, 4)), "only the last value is written");
        assert_eq!(s.take(), None, "then the worker ends");
        assert!(s.put(true, 5), "a click after that starts a new worker");
    }

    #[test]
    fn a_click_is_pending_until_its_write_is_over() {
        assert!(pending(u64::MAX), "a click that was never written");
        assert!(!pending(0), "no click yet: nothing pending");
    }
}
