//! `dbb --watchdog <h>`: internal process that restores the taskbar if the guard dies
//! (docs/taskbar-hide-restore.md 6.4). Build step 7. The work is in `dbb_taskbar::run_watchdog`.

/// `handle` is the inheritable handle value of the guard process, passed on the command line.
pub fn run(handle: &str) -> dbb_taskbar::Result<()> {
    let outcome = dbb_taskbar::run_watchdog(handle)?;
    log::info!("watchdog: {outcome:?}");
    Ok(())
}
