//! `dbb --watchdog <h>`: internal process that restores the taskbar if the guard dies
//! (docs/taskbar-hide-restore.md 6.4). Build step 7.

/// `handle` is the inheritable handle value of the guard process, passed on the command line.
pub fn run(_handle: &str) -> dbb_taskbar::Result<()> {
    Err(dbb_taskbar::Error::NotImplemented("--watchdog (build step 7)"))
}
