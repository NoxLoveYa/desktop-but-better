//! The write of `top_bar.tray_expanded` of one monitor after a click on its chevron, off the UI thread (the settings file is
//! a disk write and a rename; the bar must not wait for it). One worker at a time; clicks that come while it writes are
//! coalesced to the last value of each monitor and written together. Every click has a sequence number: [`done`] is the
//! number of the last one the worker is through with, so the UI can tell an echo of the settings watcher that is older than
//! its last click ([`super::bars`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The last value of each monitor waiting for the worker (with the number of the click), and whether a worker runs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Slot {
    pending: BTreeMap<String, (bool, u64)>,
    running: bool,
}

impl Slot {
    /// Stores `value` of `device` (click number `seq`) over the one of that monitor that waits. `true`: no worker runs, one
    /// must be started.
    fn put(&mut self, device: &str, value: bool, seq: u64) -> bool {
        self.pending.insert(device.to_string(), (value, seq));
        !std::mem::replace(&mut self.running, true)
    }

    /// The next write for the worker: the values of every monitor that waits, and the number of the last click among them.
    /// `None`: nothing waits, the worker is done (it is not running any more).
    fn take(&mut self) -> Option<(Vec<(String, bool)>, u64)> {
        if self.pending.is_empty() {
            self.running = false;
            return None;
        }
        let batch = std::mem::take(&mut self.pending);
        let seq = batch.values().map(|(_, seq)| *seq).max().unwrap_or(0);
        Some((
            batch
                .into_iter()
                .map(|(device, (value, _))| (device, value))
                .collect(),
            seq,
        ))
    }
}

static SLOT: Mutex<Slot> = Mutex::new(Slot {
    pending: BTreeMap::new(),
    running: false,
});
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

/// Writes `top_bar.tray_expanded` of monitor `device` = `value` on a worker (click number `seq`, increasing).
pub fn queue(device: &str, value: bool, seq: u64) {
    if !slot().put(device, value, seq) {
        return;
    }
    if let Err(e) = std::thread::Builder::new()
        .name("tray-setting".into())
        .spawn(work)
    {
        log::warn!("top bar: no worker to write top_bar.tray_expanded: {e}");
        slot().running = false;
        DONE.fetch_max(seq, Ordering::AcqRel);
    }
}

fn work() {
    loop {
        let Some((batch, seq)) = slot().take() else {
            return;
        };
        match dbb_config::settings_path() {
            Some(path) => {
                let set = |s: &mut dbb_config::Settings| {
                    batch
                        .iter()
                        .for_each(|(device, value)| s.top_bar.tray_expanded.set(device, *value))
                };
                if let Err(e) = dbb_config::update(&path, set) {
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
mod tests;
