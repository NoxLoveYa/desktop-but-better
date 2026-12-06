//! The restore paths: `--restore`, the watchdog, the end-session worker, and the retry rules (docs/taskbar-hide-restore.md 5.8, 6.5, 6.6).

use super::{on_off, Identity, RestoreReport, StateStore};
use crate::guarantees::{watchdog_action, WatchdogAction};
use crate::os::{Shell, Taskbar};
use crate::state::{self, StateFile};
use crate::{Error, RestoreOutcome, Result};

/// Restore procedure of 5.8 steps 2 to 4 (the caller kills hooks and timers first, and deletes the file after).
///
/// `restore_autohide`: the value from the state file, or `None` to leave the auto-hide setting alone and only show
/// hidden windows (no state file, 6.6 step 3). With `Some`, the value put back is the restore rule `restore && current`.
/// Idempotent: nothing is sent when the state already matches or every taskbar is visible.
pub fn restore_taskbars<S: Shell + ?Sized>(
    shell: &mut S,
    restore_autohide: Option<bool>,
) -> RestoreReport {
    shell.invalidate(); // find the taskbars fresh, never trust the cache
    let taskbars: Vec<Taskbar> = shell.taskbars().to_vec();
    let mut report = RestoreReport {
        taskbars: taskbars.len(),
        autohide_set: None,
        target: None,
        shown: 0,
        skipped_hung: false,
        autohide_failed: false,
        autohide_unread: false,
    };
    if taskbars.is_empty() {
        return report;
    }

    if let Some(restore) = restore_autohide {
        let hung = taskbars
            .iter()
            .find(|t| t.is_primary)
            .is_some_and(|t| shell.is_hung(t));
        if hung {
            report.skipped_hung = true;
            log::warn!("restore: primary taskbar is hung, ABM_SETSTATE skipped");
        } else if let Some(current) = shell.autohide() {
            let target = state::restore_value(restore, current);
            report.target = Some(target);
            if current != target {
                match shell.set_autohide(target) {
                    Ok(()) => {
                        report.autohide_set = Some(target);
                        log::info!("restore: ABM_SETSTATE auto-hide {}", on_off(target));
                    }
                    Err(e) => {
                        report.autohide_failed = true;
                        log::error!("restore: ABM_SETSTATE failed: {e}");
                    }
                }
            }
        } else {
            report.autohide_unread = true;
            log::error!("restore: ABM_GETSTATE got no answer, auto-hide not restored; state file must be kept");
        }
    }

    for t in &taskbars {
        if !shell.is_visible(t) {
            match shell.show_async(t) {
                Ok(()) => report.shown += 1,
                Err(e) => log::debug!("restore: show failed (window gone?): {e}"),
            }
        }
    }
    log::info!("restore: {report:?}");
    report
}

/// `dbb --restore` without the single-instance check (6.6 steps 2 and 3): read the file, apply the restore rule, show
/// the hidden windows, delete the file. Safe to run twice.
///
/// `Err(Error::Incomplete)` when there is no taskbar, or explorer is hung, or the app-bar write failed: the file is
/// kept so the next try still knows the original.
pub fn restore_from_store<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
) -> Result<RestoreOutcome> {
    let text = store.read()?;
    restore_with_text(shell, store, text, None)
}

/// [`restore_from_store`] with the file text already read. `owner`: when set, the file is deleted only if it still names
/// that process at the moment of the delete (the watchdog: a new guard may have written its own file meanwhile).
fn restore_with_text<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    text: Option<String>,
    owner: Option<Identity>,
) -> Result<RestoreOutcome> {
    let (restore, had_file) = match text {
        None => (None, false),
        Some(text) => match state::parse(&text) {
            Ok(s) => (Some(s.restore_autohide), true),
            Err(e) => {
                // Cannot know the original: do not guess (6.6 step 3). Show only; the file is junk, drop it.
                log::error!(
                    "restore: unparsable state file ({e}); leaving the auto-hide setting alone"
                );
                (None, true)
            }
        },
    };
    let report = restore_taskbars(shell, restore);
    if report.taskbars == 0 {
        return Err(Error::Incomplete(
            "no taskbar found; explorer is not up. State file kept",
        ));
    }
    if report.skipped_hung {
        return Err(Error::Incomplete(
            "the taskbar is hung; app-bar write skipped. State file kept",
        ));
    }
    if report.autohide_failed {
        return Err(Error::Incomplete("ABM_SETSTATE failed. State file kept"));
    }
    if report.autohide_unread {
        return Err(Error::Incomplete(
            "ABM_GETSTATE got no answer; auto-hide not restored. State file kept",
        ));
    }
    if had_file {
        let still_ours = match owner {
            None => true,
            Some(me) => state_claim(store.read()?.as_deref(), me) == StateClaim::Ours,
        };
        if still_ours {
            store.delete()?;
        } else {
            log::warn!("restore: the state file changed owner during the restore; left alone");
        }
    }
    Ok(match (restore, report.shown) {
        (Some(_), shown) => RestoreOutcome::Restored {
            autohide: report.target.unwrap_or(false),
            shown,
        },
        (None, 0) if !had_file => RestoreOutcome::NothingToRestore,
        (None, shown) => RestoreOutcome::ShownOnly { shown },
    })
}

/// `dbb --restore` (6.6 step 2): when a state file exists and explorer has no taskbar yet, wait for one, at most
/// `timeout_ms`, then restore. An event wait, not a poll: `wait_for_taskbar(remaining_ms)` blocks until a taskbar may
/// have appeared (`true`) or the time ran out (`false`), and the taskbar list is read fresh after each return. Without a
/// state file nothing is waited for: no taskbar means nothing hidden to show (6.6 step 3).
///
/// The caller must own the state file for the whole call (`--restore` holds the instance mutex): the file is read again
/// after the wait and deleted without an owner check.
///
/// `now`: monotonic milliseconds.
pub fn restore_with_wait<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    timeout_ms: u64,
    now: impl FnMut() -> u64,
    wait_for_taskbar: impl FnMut(u64) -> bool,
) -> Result<RestoreOutcome> {
    if store.read()?.is_some() {
        wait_for_taskbars(shell, timeout_ms, now, wait_for_taskbar);
    }
    restore_from_store(shell, store)
}

/// Waits (event wait, never a poll) until the shell has a taskbar, at most `timeout_ms`.
fn wait_for_taskbars<S: Shell + ?Sized>(
    shell: &mut S,
    timeout_ms: u64,
    mut now: impl FnMut() -> u64,
    mut wait_for_taskbar: impl FnMut(u64) -> bool,
) {
    let deadline = now().saturating_add(timeout_ms);
    loop {
        shell.invalidate();
        if !shell.taskbars().is_empty() {
            break;
        }
        let left = deadline.saturating_sub(now());
        if left == 0 {
            log::error!("restore: no taskbar after {timeout_ms} ms; state file kept");
            break;
        }
        log::info!("restore: explorer has no taskbar yet; waiting up to {left} ms");
        if !wait_for_taskbar(left) {
            log::error!("restore: no taskbar appeared; state file kept");
            break;
        }
    }
}

/// What the watchdog did once its parent was gone (6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogOutcome {
    /// No state file: the parent restored and exited cleanly.
    NoStateFile,
    /// The state file names another process: left alone.
    NotOurs,
    /// A guard or `--restore` holds the single-instance mutex. It started after the parent died and owns the state file
    /// (a guard takes the old one over through `select_startup`): nothing was touched.
    InstanceRunning,
    Restored(RestoreOutcome),
}

/// The watchdog's whole job after its parent died (6.4 step 2): take the single-instance mutex through `acquire`, then
/// [`watchdog_restore`] with the mutex held until the restore ends, as `--restore` does. No guard can then start, read
/// the junk or old file and write its own between the watchdog's last read and its delete.
///
/// `acquire`: `Ok(Some(held))` when the instance is ours (`held` stays alive to the end), `Ok(None)` when another
/// process holds it: nothing is touched. An `Err` (the mutex call itself failed) is logged and the restore goes on
/// without the mutex: a taskbar that stays hidden is worse than the small race the mutex closes.
pub fn watchdog_run<I, S: Shell + ?Sized, T: StateStore + ?Sized>(
    acquire: impl FnOnce() -> Result<Option<I>>,
    shell: &mut S,
    store: &T,
    parent: Option<(u32, u64)>,
    timeout_ms: u64,
    now: impl FnMut() -> u64,
    wait_for_taskbar: impl FnMut(u64) -> bool,
) -> Result<WatchdogOutcome> {
    let _held = match acquire() {
        Ok(Some(held)) => Some(held),
        Ok(None) => {
            log::info!("watchdog: another dbb holds the instance; it owns the state file, leaving it alone");
            return Ok(WatchdogOutcome::InstanceRunning);
        }
        Err(e) => {
            log::error!("watchdog: the instance mutex failed ({e}); restoring without it");
            None
        }
    };
    watchdog_restore(shell, store, parent, timeout_ms, now, wait_for_taskbar)
}

/// The watchdog's work after the wait (6.4 step 2). `parent`: pid and creation time of the process that ended. The file
/// is read only now, so a value adopted while the parent ran (6.7) is the one restored. Same restore and same 30 s wait
/// for a taskbar as `--restore`. The caller holds the instance mutex ([`watchdog_run`]).
pub fn watchdog_restore<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    parent: Option<(u32, u64)>,
    timeout_ms: u64,
    now: impl FnMut() -> u64,
    wait_for_taskbar: impl FnMut(u64) -> bool,
) -> Result<WatchdogOutcome> {
    let text = store.read()?;
    if let Some(done) = watchdog_verdict(&text, parent) {
        return Ok(done);
    }
    // The file is read and judged again after the wait, and deleted only if it still names the dead process: a second
    // line of defence for a caller without the instance mutex (`watchdog_run` falls back to that when the mutex call
    // fails).
    wait_for_taskbars(shell, timeout_ms, now, wait_for_taskbar);
    let text = store.read()?;
    if let Some(done) = watchdog_verdict(&text, parent) {
        return Ok(done);
    }
    let owner = match watchdog_action(text.as_deref(), parent) {
        WatchdogAction::Restore => parent.map(|(pid, created)| Identity { pid, created }),
        _ => None, // junk: nobody to check against
    };
    restore_with_text(shell, store, text, owner).map(WatchdogOutcome::Restored)
}

/// `Some` when the watchdog has nothing to restore for this file text.
fn watchdog_verdict(text: &Option<String>, parent: Option<(u32, u64)>) -> Option<WatchdogOutcome> {
    match watchdog_action(text.as_deref(), parent) {
        WatchdogAction::Exit => Some(WatchdogOutcome::NoStateFile),
        WatchdogAction::NotOurs => {
            log::warn!(
                "watchdog: the state file is not the dead process's ({parent:?}); leaving it alone"
            );
            Some(WatchdogOutcome::NotOurs)
        }
        WatchdogAction::Restore | WatchdogAction::Corrupt => None,
    }
}

/// What the end-session restore did (6.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppBarRestore {
    /// The auto-hide value put back (the restore rule).
    pub target: bool,
    /// A second `ABM_GETSTATE` showed `target`; only then the state file was deleted.
    pub confirmed: bool,
}

/// `WM_ENDSESSION` (6.5): the app-bar part of the restore (5.8 step 3) only: windows are not shown (pointless at
/// logoff). The state file is deleted only when a second read confirms the value; otherwise it stays and 6.6 applies at
/// the next run. Runs on a worker thread because `SHAppBarMessage` calls into an explorer that may be shutting down.
pub fn end_session_restore<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    restore_autohide: bool,
) -> Result<AppBarRestore> {
    shell.invalidate();
    let taskbars: Vec<Taskbar> = shell.taskbars().to_vec();
    let Some(primary) = taskbars.iter().find(|t| t.is_primary) else {
        return Err(Error::Incomplete(
            "end session: no primary taskbar. State file kept",
        ));
    };
    if shell.is_hung(primary) {
        return Err(Error::Incomplete(
            "end session: the taskbar is hung; app-bar write skipped. State file kept",
        ));
    }
    let Some(current) = shell.autohide() else {
        return Err(Error::Incomplete(
            "end session: ABM_GETSTATE unavailable. State file kept",
        ));
    };
    let target = state::restore_value(restore_autohide, current);
    let confirmed = if current == target {
        true
    } else {
        shell.set_autohide(target)?;
        log::info!("end session: ABM_SETSTATE auto-hide {}", on_off(target));
        shell.autohide() == Some(target)
    };
    if confirmed {
        store.delete()?;
    }
    Ok(AppBarRestore { target, confirmed })
}

/// [`end_session_restore`] without the delete: the value is put back and confirmed, the state file stays (its owner is
/// unknown; the watchdog or the next run finishes the job).
fn end_session_put_back<S: Shell + ?Sized>(
    shell: &mut S,
    restore_autohide: bool,
) -> Result<AppBarRestore> {
    struct KeepFile;
    impl StateStore for KeepFile {
        fn read(&self) -> Result<Option<String>> {
            Ok(None)
        }
        fn write(&self, _: &StateFile) -> Result<()> {
            Ok(())
        }
        fn delete(&self) -> Result<()> {
            Ok(())
        }
    }
    end_session_restore(shell, &KeepFile, restore_autohide)
}

/// What the end-session worker did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndSession {
    /// The app-bar part ran; the state file goes when `confirmed` (see [`AppBarRestore`]).
    Restored(AppBarRestore),
    /// The app-bar part ran but the state file was kept: its owner could not be told (unreadable or junk).
    RestoredFileKept(AppBarRestore),
    /// The state file is gone or another process's: nothing was sent (the user may have changed auto-hide since).
    Skipped(StateClaim),
}

/// The end-session worker's job (6.5). `close_app`: the message came from a Restart Manager close
/// (`ENDSESSION_CLOSEAPP`), the session goes on and the shell stays: the taskbar windows are shown first (a
/// `ShowWindowAsync` per known window, nothing else, never blocking), then the app-bar part runs as at logoff.
/// The app-bar part runs only while the state file still names `me` (a retired guard gave its claim back, and a newer
/// choice or a new instance's file must stay). A file that cannot be read or understood does not stop the restore, but
/// stays on disk.
pub fn end_session_job<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    me: Option<Identity>,
    restore_autohide: bool,
    close_app: bool,
) -> Result<EndSession> {
    if close_app {
        let shown = restore_taskbars(shell, None).shown;
        log::info!("end session (close for restart): {shown} taskbar window(s) shown");
    }
    let claim = match (store.read(), me) {
        (Ok(text), Some(me)) => state_claim(text.as_deref(), me),
        (Ok(None), None) => StateClaim::Gone,
        (Ok(Some(_)), None) => StateClaim::Unknown,
        (Err(e), _) => {
            log::warn!("end session: the state file cannot be read ({e}); restoring anyway");
            StateClaim::Unknown
        }
    };
    match claim {
        StateClaim::Ours => {
            end_session_restore(shell, store, restore_autohide).map(EndSession::Restored)
        }
        StateClaim::Unknown => {
            end_session_put_back(shell, restore_autohide).map(EndSession::RestoredFileKept)
        }
        StateClaim::Gone | StateClaim::Other => {
            log::info!("end session: the state file is {claim:?}; nothing sent");
            Ok(EndSession::Skipped(claim))
        }
    }
}

/// Whose state file is on disk, seen from a process that already tried to restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateClaim {
    /// The file names this process: its restore may still be owed.
    Ours,
    /// No file: `--restore`, the watchdog or an earlier attempt finished the restore.
    Gone,
    /// The file names another process: it is not ours to apply.
    Other,
    /// The file is unreadable or junk. Writes are temp file plus rename, so that is corruption, not another owner: the
    /// restore stays owed, but the file stays too (its owner is unknown; the watchdog finishes the job).
    Unknown,
}

/// `file`: the state file text, `me`: this process.
pub fn state_claim(file: Option<&str>, me: Identity) -> StateClaim {
    match file.map(state::parse) {
        None => StateClaim::Gone,
        Some(Ok(s)) if s.pid == me.pid && s.pid_created == me.created => StateClaim::Ours,
        Some(Ok(_)) => StateClaim::Other,
        Some(Err(_)) => StateClaim::Unknown,
    }
}

/// What a retry of an incomplete restore did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryOutcome {
    /// The restore ran again.
    Restored(RestoreReport),
    /// The restore ran again, but the state file stays: its owner is unknown (unreadable or junk).
    RestoredFileKept(RestoreReport),
    /// The state file is gone or not ours: the restore is over, nothing was sent (the user may have changed auto-hide
    /// since, which would be overwritten with the old value).
    Skipped(StateClaim),
}
