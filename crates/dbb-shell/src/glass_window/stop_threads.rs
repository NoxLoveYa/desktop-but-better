//! The `mirror-stop` threads: a refraction source ends on a thread of its own (the capture session, the device given back,
//! the tracker's unhook), so the UI thread never waits for it. At exit the process must not leave them running: it would
//! unload DLLs under them. Their handles are kept here, and `end_app` joins them for a short time.

use std::{
    sync::{mpsc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

/// How long the exit waits for all the stop threads together.
pub const EXIT_WAIT: Duration = Duration::from_secs(2);

/// The stop threads that may still run. A finished one is dropped at the next `track`, so a long run does not collect
/// the handles of every monitor change.
static PENDING: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Keeps the handle of a stop thread (`None`: there was no thread).
pub(super) fn track(handle: Option<JoinHandle<()>>) {
    let Some(handle) = handle else {
        return;
    };
    let mut pending = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    pending.retain(|h| !h.is_finished());
    pending.push(handle);
}

/// Waits for the stop threads, `limit` in all. `true` when none runs any more; otherwise the log says how many were left
/// and the caller exits anyway.
pub fn join_all(limit: Duration) -> bool {
    let handles = std::mem::take(&mut *PENDING.lock().unwrap_or_else(|p| p.into_inner()));
    let count = handles.len();
    let done = join_within(handles, limit);
    if !done {
        log::warn!("exit: {count} source stop thread(s) did not end within {limit:?}; the process exits anyway");
    }
    done
}

/// Joins every handle, `limit` in all (not per handle). The joins run on a helper thread that the caller waits for with
/// a timeout: a thread that never ends costs the limit, not a hang. `false` when the limit ran out (or no helper could
/// be made).
fn join_within(handles: Vec<JoinHandle<()>>, limit: Duration) -> bool {
    if handles.iter().all(JoinHandle::is_finished) {
        return true;
    }
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("mirror-stop-join".into())
        .spawn(move || {
            for h in handles {
                let _ = h.join();
            }
            let _ = tx.send(());
        });
    spawned.is_ok() && rx.recv_timeout(limit).is_ok()
}

#[cfg(test)]
mod tests;
