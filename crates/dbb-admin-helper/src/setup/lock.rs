//! The lock of the elevated side: one `--install` or `--uninstall` at a time on the machine. The unelevated claim of
//! [`super::request`] (a mutex in the session's namespace) dies with the program that holds it, and a program that ends
//! while its UAC prompt is open can start a second prompt while the first elevated run goes on; two approved runs would then
//! delete and rename the same files. This mutex is taken by the elevated run itself, before it touches anything, and lives
//! as long as that run.

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

use crate::winproc::Handle;

/// How long an elevated run waits for another one to end before it gives up without changing anything.
pub(super) const WAIT_MS: u32 = 30_000;

/// The held lock: released when dropped, on the thread that took it.
pub(super) struct SetupLock(Handle);

impl Drop for SetupLock {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex (a lock is only made by a successful wait on it).
        let _ = unsafe { ReleaseMutex(self.0.raw()) };
    }
}

/// Takes the machine-wide setup lock, waiting up to [`WAIT_MS`]. `None`: another run held it all that time, or the mutex
/// could not be opened (a program of the user made it first with a DACL that refuses this one): nothing is touched.
pub(super) fn acquire() -> Option<SetupLock> {
    acquire_named(w!("Global\\desktop-but-better.admin-helper-setup"), WAIT_MS)
}

pub(super) fn acquire_named(name: PCWSTR, wait_ms: u32) -> Option<SetupLock> {
    // SAFETY: plain calls on a handle owned by the guard from here on.
    unsafe {
        let mutex = Handle(CreateMutexW(None, false, name).ok()?);
        // A run that ended while it held the lock leaves it abandoned; the lock is ours then too.
        let waited = WaitForSingleObject(mutex.raw(), wait_ms);
        (waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED).then_some(SetupLock(mutex))
    }
}

#[cfg(test)]
mod tests;
