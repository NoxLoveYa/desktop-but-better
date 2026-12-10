//! Per-app volume of every active output while the Sound popover is open (`docs/audio-items.md` 6, 7.2): one row per app
//! on each active render endpoint, with its level; [`set_volume`] and [`set_muted`] set every session of the row.
//!
//! # Only while the popover is open
//!
//! Nothing runs until [`start`] and nothing is registered after [`stop`]. While it runs, one worker thread
//! (`audio-mixer`, MTA) blocks on a channel. Its wake-ups are COM callbacks that only send a job: a device was added,
//! removed or changed state or the default moved (the endpoint set is synced), a session was created on an endpoint (that
//! endpoint is scanned again), a session's volume, mute, state or name changed (the rows are read again), or a session
//! ended (its endpoint is scanned again). The audio service restarting rebuilds everything (`service::watch`). It keeps
//! the rows for [`state`] and calls `notify` when they differ from the last ones published. No polling.
//!
//! # Rows
//!
//! The group of a session is `group::group_key`: the AUMID, else the image path, else the pid, so Chrome's processes and
//! Discord's helpers are one row; the system sounds session is `system`. The level of a row is the loudest of its
//! sessions, muted only when all are. Expired sessions, ours and those of a process that is gone are left out
//! (`group::keep`). The order of [`MixerState::rows`] is the worker's (active rows, then inactive, the system sounds
//! last); the popover keeps its own order while it is open (6.3) and puts the rows of the current output first.
//!
//! [`set_volume`] and [`set_muted`] update the shared row at once and ask the worker to apply it; until it has applied
//! every such job for that row, a read of the system must not overwrite what the UI set (the pattern of [`super::app`]).
//! Sets of one row that are queued together are applied as one (`worker::coalesce`). Our own calls carry
//! [`EVENT_CONTEXT`], so their echo is not taken as a change from outside.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard};

use windows::core::GUID;

mod events;
mod group;
mod worker;

use worker::worker;

/// The id of our own volume and mute changes.
const EVENT_CONTEXT: GUID = GUID::from_u128(0x9d3e_6b14_52a7_4f08_a1c6_3e7b_80d2_f5a9);

/// One row of the mixer: an app on an output device.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RowKey {
    /// The endpoint id of the output device the sessions are on.
    pub device_id: String,
    /// The group of the app: `aumid:<lower case AUMID>`, `path:<lower case image path>`, `pid:<n>` or `system`.
    pub group: String,
}

/// An app's row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: RowKey,
    /// The pid of the app's process (of its first active session; for a WebView2 helper, the app that hosts it). 0 for
    /// the system sounds.
    pub pid: u32,
    pub image: Option<String>,
    pub aumid: Option<String>,
    /// The display name a session set, when it is not empty. It can be a resource string (`@dll,-n`).
    pub display_name: Option<String>,
    /// The system sounds row.
    pub system: bool,
    /// At least one session of the row is playing.
    pub active: bool,
    /// The loudest session's volume, 0.0 to 1.0.
    pub volume: f32,
    /// Every session of the row is muted.
    pub muted: bool,
}

/// What the Sound popover shows of the apps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixerState {
    /// In the worker's order; the popover freezes its own (6.3).
    pub rows: Vec<Row>,
}

enum Job {
    /// The set of active output devices may have changed: sync it, scanning the new ones.
    Devices,
    /// Scan the sessions of this endpoint again.
    Rescan(String),
    /// A volume, mute, state or name changed: read the rows again.
    Changed,
    SetVolume(RowKey, f32),
    SetMuted(RowKey, bool),
    /// The audio service stopped or runs again: drop every Core Audio object and build them again.
    Rebuild,
    Stop,
}

struct Service {
    jobs: Sender<Job>,
    /// The worker sends one `()` when it is done; a disconnected channel means the same.
    done: Receiver<()>,
}

/// The rows the UI sees, and how many set jobs the worker has not applied yet, per row.
#[derive(Default)]
struct Shared {
    rows: Vec<Row>,
    pending: Vec<(RowKey, u32)>,
}

impl Shared {
    fn is_pending(&self, key: &RowKey) -> bool {
        self.pending.iter().any(|(k, _)| k == key)
    }

    /// What the worker read. A row with a set job pending keeps the volume and mute the UI set; the rest is the
    /// system's. `true` when the rows changed.
    fn publish(&mut self, read: Vec<Row>) -> bool {
        let mut next = read;
        for row in &mut next {
            if !self.is_pending(&row.key) {
                continue;
            }
            if let Some(held) = self.rows.iter().find(|r| r.key == row.key) {
                row.volume = held.volume;
                row.muted = held.muted;
            }
        }
        let changed = next != self.rows;
        self.rows = next;
        changed
    }

    /// `false` when there is no such row.
    fn volume_set(&mut self, key: &RowKey, volume: f32) -> bool {
        let Some(row) = self.rows.iter_mut().find(|r| r.key == *key) else {
            return false;
        };
        row.volume = volume;
        if volume > 0.0 {
            row.muted = false;
        }
        self.add_pending(key);
        true
    }

    fn muted_set(&mut self, key: &RowKey, muted: bool) -> bool {
        let Some(row) = self.rows.iter_mut().find(|r| r.key == *key) else {
            return false;
        };
        row.muted = muted;
        self.add_pending(key);
        true
    }

    fn add_pending(&mut self, key: &RowKey) {
        match self.pending.iter_mut().find(|(k, _)| k == key) {
            Some((_, n)) => *n += 1,
            None => self.pending.push((key.clone(), 1)),
        }
    }

    /// The worker applied `n` set jobs of `key`.
    fn applied(&mut self, key: &RowKey, n: u32) {
        if let Some(at) = self.pending.iter().position(|(k, _)| k == key) {
            self.pending[at].1 = self.pending[at].1.saturating_sub(n);
            if self.pending[at].1 == 0 {
                self.pending.swap_remove(at);
            }
        }
    }
}

/// Lock order: `SERVICE`, then `SHARED`.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static SHARED: Mutex<Shared> = Mutex::new(Shared {
    rows: Vec::new(),
    pending: Vec::new(),
});
/// Which worker is the current one: [`start`] and [`stop`] move it on; a worker publishes only while its own is current.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The rows as the worker last read them (with the changes of [`set_volume`] and [`set_muted`] applied). Empty until the
/// first read, and when no output device has an app.
pub fn state() -> MixerState {
    MixerState {
        rows: lock(&SHARED).rows.clone(),
    }
}

/// `true` while the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Starts the worker (the popover is open). Nothing happens when it runs already; one that ended is started again.
/// `notify` is called from the worker thread each time [`state`] changed: keep it short (a posted message).
pub fn start(notify: impl Fn() + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if let Some(s) = service.as_ref() {
        if matches!(s.done.try_recv(), Err(TryRecvError::Empty)) {
            return Ok(());
        }
        // The worker is gone (or about to be): make sure of it, then replace it.
        let _ = s.jobs.send(Job::Stop);
        *service = None;
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&SHARED) = Shared::default();
    let (jobs, queue) = channel();
    let (finished, done) = channel();
    let events = jobs.clone();
    std::thread::Builder::new()
        .name("audio-mixer".into())
        .spawn(move || {
            worker(queue, events, generation, Box::new(notify));
            let _ = finished.send(());
        })
        .map_err(|e| format!("audio mixer worker: {e}"))?;
    *service = Some(Service { jobs, done });
    Ok(())
}

/// Stops the worker (it unregisters every callback on its own) and forgets the rows. Does not wait; what the worker does
/// after this call is not published. Harmless when it does not run.
pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let service = lock(&SERVICE).take();
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
    }
    *lock(&SHARED) = Shared::default();
}

/// Sends a set job for a row the UI sees and counts it as pending, both before the worker can see either.
fn submit(key: &RowKey, job: Job, change: impl FnOnce(&mut Shared) -> bool) {
    let service = lock(&SERVICE);
    let Some(s) = service.as_ref() else { return };
    let mut shared = lock(&SHARED);
    if !change(&mut shared) {
        return;
    }
    if s.jobs.send(job).is_err() {
        shared.applied(key, 1);
    }
}

/// Sets the volume of every session of the row, 0.0 to 1.0. Raising it above 0 also unmutes. No effect while the worker
/// does not run or the row is not in [`state`].
pub fn set_volume(key: &RowKey, volume: f32) {
    if !volume.is_finite() {
        return;
    }
    let volume = volume.clamp(0.0, 1.0);
    submit(key, Job::SetVolume(key.clone(), volume), |s| {
        s.volume_set(key, volume)
    });
}

/// Mutes or unmutes every session of the row. No effect while the worker does not run or the row is not in [`state`].
pub fn set_muted(key: &RowKey, muted: bool) {
    submit(key, Job::SetMuted(key.clone(), muted), |s| {
        s.muted_set(key, muted)
    });
}

#[cfg(test)]
mod tests;
