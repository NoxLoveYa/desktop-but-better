//! Who still holds the glass's wgpu device after the app let go of it.
//!
//! After a driver reset the app replaces the lost device only when nothing refers to it any more (D3D12 gives one device
//! per adapter to a process; a new one falls back to the software adapter while the removed one is referenced). Two kinds
//! of holder are out of the app's sight: the copies of [`GpuHandles`](super::share::GpuHandles) that a source's threads
//! carry, and those threads themselves (`mirror-start`, `mirror-stop`), which end the capture session and drop the ring's
//! textures when they finish. Both tell the app when they end, so a replacement that waits is checked again on that event.
//! A holder that tells nothing (a popup list in use) is caught by the app's 200 ms one-shot timer, which runs only while
//! a replacement waits and for at most 60 s (the warm-up's fatal deadline); there is no polling loop.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, OnceLock,
};

/// One count of a device holder: every clone of a `GpuHandles` carries one, and the app counts the clones through the
/// `Arc` it keeps (`Arc::downgrade`). Dropping a token tells the app ([`HolderToken::new`]'s `notify`), after the count
/// went down.
#[derive(Clone, Debug)]
pub struct HolderToken {
    count: Option<Arc<()>>,
    notify: fn(),
}

impl HolderToken {
    /// A holder of `count` (the app's `Arc<()>`); `notify` runs when this token is dropped, on the dropping thread: it
    /// must only post a message.
    pub fn new(count: Arc<()>, notify: fn()) -> Self {
        Self {
            count: Some(count),
            notify,
        }
    }
}

impl Drop for HolderToken {
    fn drop(&mut self) {
        // The count first: whoever the notice wakes must already see this holder gone.
        drop(self.count.take());
        (self.notify)();
    }
}

/// Source worker threads running now (`mirror-start`, `mirror-stop`).
static RUNNING: AtomicUsize = AtomicUsize::new(0);
/// What runs when one of them ends.
static END_HOOK: OnceLock<fn()> = OnceLock::new();

/// Sets what runs when a worker thread ends (once; later calls are ignored). It runs on that thread and must only post a
/// message.
pub fn set_worker_end_hook(hook: fn()) {
    let _ = END_HOOK.set(hook);
}

/// How many source worker threads run now. Each may hold the glass device (a capture session, ring textures) until it ends.
pub fn running_workers() -> usize {
    RUNNING.load(Ordering::Acquire)
}

/// Counts a worker thread while it lives. Made before the thread starts and moved into it, so the count never misses a
/// thread that was started and has not run yet; a failed start drops it with the closure.
pub(super) struct WorkerGuard(());

impl WorkerGuard {
    pub(super) fn new() -> Self {
        RUNNING.fetch_add(1, Ordering::AcqRel);
        Self(())
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        end_worker(&RUNNING, END_HOOK.get().copied());
    }
}

/// A worker ended: the count goes down first (whoever the hook wakes must already see it gone), then the hook runs.
fn end_worker(running: &AtomicUsize, hook: Option<fn()>) {
    running.fetch_sub(1, Ordering::AcqRel);
    if let Some(hook) = hook {
        hook();
    }
}

#[cfg(test)]
mod tests;
