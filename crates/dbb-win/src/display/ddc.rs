//! Brightness of an external monitor over DDC/CI (`docs/display-item.md` 4.1 to 4.3): one worker per `HMONITOR`, the
//! write mailbox and its coalescer, the probe and the failure counting. Work package WP2.
//!
//! # Use
//!
//! * [`read`] when the popover opens (and when a wheel needs a base value): starts the worker of that `HMONITOR` when
//!   it has none and asks it to read VCP 0x10. The first read is the probe. Then [`state`] says what the row shows.
//! * [`write`] from the slider or the wheel: puts the wanted percent in the worker's mailbox (the latest wins) and
//!   returns at once; the worker sends it at most every [`MIN_GAP`] after the end of the last command.
//! * [`set_open`] says whether the popover is open: a worker leaves 5 s after its last job while it is closed.
//! * [`stop`] and [`stop_all`] (a display change: the handles of a changed topology are not trusted again). Neither
//!   waits for a worker; a worker that was stopped publishes nothing any more.
//!
//! The worker calls the `notify` given to [`read`] after each read or write that changed [`state`]. Nothing here runs
//! on the UI thread but a lock and a channel send, and nothing polls: a worker blocks on its channel.
//!
//! The cache per `monitorDevicePath` (the `cached` of [`Brightness::Checking`]) is the caller's: [`state`] answers
//! `Checking { cached: None }` before the first read ends.
//!
//! One mailbox and one coalescer per `HMONITOR`, not per physical monitor: in Duplicate mode one wanted percent goes to
//! every physical monitor of the `HMONITOR` that answered the probe, in turn, as one command.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use super::{Brightness, Job, Notify};

mod coalesce;
mod health;
mod system;
mod worker;

pub use coalesce::MIN_GAP;
pub use worker::{IDLE, STALL};

use worker::{Context, Shared};

struct Entry {
    jobs: Sender<Job>,
    shared: Arc<Shared>,
}

static WORKERS: Mutex<Option<HashMap<isize, Entry>>> = Mutex::new(None);
/// Starts the numbers the workers carry (0 is "stopped").
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The popover is open; read and written under the lock of [`WORKERS`].
static OPEN: AtomicBool = AtomicBool::new(false);

fn workers() -> MutexGuard<'static, Option<HashMap<isize, Entry>>> {
    WORKERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads the brightness of `monitor` (an `HMONITOR` as an integer). Starts its worker when it has none (or the one it
/// had was given up as hung). `notify` is called from the worker thread each time [`state`] changed: keep it short (a
/// posted message). It is only used when a worker starts.
pub fn read(monitor: isize, notify: &Notify) -> Result<(), String> {
    let mut all = workers();
    let all = all.get_or_insert_with(HashMap::new);
    if let Some(entry) = all.get(&monitor) {
        if !entry.shared.dead() && entry.jobs.send(Job::Read).is_ok() {
            return Ok(());
        }
    }
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let shared = Arc::new(Shared::new(generation));
    let (jobs, queue) = channel();
    let _ = jobs.send(Job::Read);
    let cx = (
        Arc::clone(&shared),
        Arc::clone(notify),
        OPEN.load(Ordering::Acquire),
    );
    std::thread::Builder::new()
        .name("display-ddc".into())
        .spawn(move || thread_main(monitor, generation, cx, queue))
        .map_err(|e| format!("display ddc worker: {e}"))?;
    if let Some(old) = all.insert(monitor, Entry { jobs, shared }) {
        give_up(&old);
    }
    Ok(())
}

/// Asks the worker of `monitor` to set `percent` (0 to 100). `false` when nothing was queued: the monitor has no
/// worker, does not take writes (`Unsupported`, `NotResponding`), or its worker has been in one call for 2 s: it is
/// given up and [`state`] says `NotResponding` from now on (the decision is made on this input; no timer).
pub fn write(monitor: isize, percent: u8) -> bool {
    let all = workers();
    let Some(entry) = all.as_ref().and_then(|all| all.get(&monitor)) else {
        return false;
    };
    if entry.shared.dead() {
        return false;
    }
    if entry.shared.stalled(Instant::now()) {
        entry.shared.slot().brightness = Brightness::NotResponding;
        give_up(entry);
        return false;
    }
    if matches!(
        entry.shared.slot().brightness,
        Brightness::Unsupported | Brightness::NotResponding
    ) {
        return false;
    }
    // Under the registry's lock a worker cannot leave between the mailbox and the job.
    let was_empty = entry.shared.mailbox().replace(percent).is_none();
    !was_empty || entry.jobs.send(Job::Write).is_ok()
}

/// What the brightness row of `monitor` shows; `None` when it has no worker (never read, ended after the idle time,
/// or stopped).
pub fn state(monitor: isize) -> Option<Brightness> {
    let all = workers();
    let entry = all.as_ref()?.get(&monitor)?;
    let brightness = entry.shared.slot().brightness;
    Some(brightness)
}

/// The popover opened or closed. While it is closed a worker leaves 5 s after its last job (one wake, then gone).
pub fn set_open(open: bool) {
    let all = workers();
    OPEN.store(open, Ordering::Release);
    for entry in all.iter().flat_map(HashMap::values) {
        let _ = entry.jobs.send(Job::Watch(open));
    }
}

/// Stops the worker of `monitor` and forgets its state. Does not wait for it.
pub fn stop(monitor: isize) {
    if let Some(entry) = workers().as_mut().and_then(|all| all.remove(&monitor)) {
        give_up(&entry);
    }
}

/// Stops every worker (a display change). Does not wait for them.
pub fn stop_all() {
    let all = workers().take();
    for entry in all.iter().flat_map(HashMap::values) {
        give_up(entry);
    }
}

/// The worker publishes nothing and sends nothing after this; it leaves when it next looks at its channel.
fn give_up(entry: &Entry) {
    entry.shared.generation.store(0, Ordering::Release);
    let _ = entry.jobs.send(Job::Stop);
}

fn thread_main(
    monitor: isize,
    generation: u64,
    (shared, notify, open): (Arc<Shared>, Notify, bool),
    queue: Receiver<Job>,
) {
    // The handles are taken here, on the worker's thread, and released when `run` returns, on every path.
    let bus = system::Physical::new(monitor);
    let cx = Context {
        generation,
        shared: &shared,
        notify: &*notify,
        open,
        idle: IDLE,
    };
    let leave = &mut || {
        let mut all = workers();
        if let Ok(job) = queue.try_recv() {
            return Some(job);
        }
        if let Some(all) = all.as_mut() {
            if all
                .get(&monitor)
                .is_some_and(|e| Arc::ptr_eq(&e.shared, &shared))
            {
                all.remove(&monitor);
            }
        }
        None
    };
    worker::run(cx, bus, &queue, leave);
}

#[cfg(test)]
mod tests;
