//! Glue: runs a hide sweep (5.2), an auto-hide check (6.7) or a restore (5.8) through the [`crate::os::Shell`] trait
//! and `policy` (docs/taskbar-hide-restore.md). Build step 5. Compiles and tests on any OS with a `FakeShell`.
//!
//! The caller (step 6: the message loop) owns the clock and the timers. Methods take `now` (milliseconds) and return
//! the delays to arm.

use crate::guarantees::{watchdog_action, WatchdogAction};
use crate::os::{Shell, Taskbar};
use crate::policy::{
    AutohideTracker, BackoffEntry, Observation, Policy, ReassertTimer, SweepGate, Timings,
    WriteGate, WriteOutcome,
};
use crate::state::{self, Startup, StateFile};
use crate::{Error, RestoreOutcome, Result};
use std::path::PathBuf;

/// Where the state file lives (6.1). A trait so tests can watch the order of writes against the shell calls.
pub trait StateStore {
    /// `None` when the file does not exist.
    fn read(&self) -> Result<Option<String>>;
    /// Atomic: the old content or the new one is always there.
    fn write(&self, s: &StateFile) -> Result<()>;
    /// Not an error when the file is already gone.
    fn delete(&self) -> Result<()>;
}

/// The state file on disk: `%LOCALAPPDATA%\desktop-but-better\taskbar-state.txt` (6.1).
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The default location, `None` when `LOCALAPPDATA` is not set.
    pub fn default_location() -> Option<Self> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(Self::new(
            PathBuf::from(base)
                .join("desktop-but-better")
                .join("taskbar-state.txt"),
        ))
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl StateStore for FileStore {
    fn read(&self) -> Result<Option<String>> {
        match std::fs::read_to_string(&self.path) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, s: &StateFile) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, state::serialize(s))?;
        // MoveFileExW with MOVEFILE_REPLACE_EXISTING on Windows (6.1).
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Who writes the state file: this process (6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub pid: u32,
    /// Process creation time (`FILETIME` as u64).
    pub created: u64,
}

/// Result of [`Guard::start`].
pub enum Started<S: Shell, T: StateStore> {
    /// The state file is written; the guard may now change the desktop.
    Guard(Box<Guard<S, T>>),
    /// The state file names a live process: change nothing and exit (6.1).
    AnotherInstance,
    /// No taskbar yet (explorer starting or gone): nothing read, nothing written. Retry when one appears.
    NoTaskbar,
    /// A taskbar exists but explorer did not answer `ABM_GETSTATE` (busy, or hung): nothing read, nothing written. Retry
    /// on the next natural event.
    NoAnswer,
}

/// How a call to [`Guard::hide_sweep`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SweepOutcome {
    /// Steps 2 to 8 ran (some may have had nothing to do).
    #[default]
    Ran,
    /// A sweep was already running; it will ask for a rerun.
    Reentered,
    /// Fight breaker back-off (5.6); `arm_timer_ms` is `Some` only for the first sweep of a back-off.
    BackOff { arm_timer_ms: Option<u64> },
    /// No taskbar (explorer not up).
    NoTaskbars,
}

/// What a hide sweep did and what the caller must arm.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SweepReport {
    pub outcome: SweepOutcome,
    /// Windows we asked to hide.
    pub hid: usize,
    pub autohide_written: bool,
    pub focus_moved: bool,
    /// Arm the settle timer for this long (restarts the schedule). The first settle also runs the confirm check.
    pub settle_ms: Option<u64>,
    /// The write was held back (rate limit or re-assert delay): sweep again after this long.
    pub write_retry_ms: Option<u64>,
    pub backoff: Option<BackoffEntry>,
    /// Arm or cancel the re-assert timer after an inline auto-hide check.
    pub reassert: Option<ReassertTimer>,
    /// A request came in while the sweep ran: the caller requests another sweep.
    pub rerun: bool,
}

/// What a restore did (5.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreReport {
    /// Taskbars found fresh.
    pub taskbars: usize,
    /// `ABM_SETSTATE` was sent with this value; `None` when the state already matched, when the auto-hide setting is to
    /// be left alone, or when the send was skipped.
    pub autohide_set: Option<bool>,
    /// The auto-hide value the restore put or left in place (`None` when it was left alone: no state file).
    pub target: Option<bool>,
    /// Hidden windows we asked to show.
    pub shown: usize,
    /// The primary taskbar is hung: the synchronous app-bar write was skipped (5.7 rule 6).
    pub skipped_hung: bool,
    /// The app-bar write failed.
    pub autohide_failed: bool,
    /// `ABM_GETSTATE` got no answer, so the restore value could not be worked out and no `ABM_SETSTATE` was sent.
    pub autohide_unread: bool,
}

impl RestoreReport {
    /// Everything that had to happen did: safe to delete the state file.
    pub fn complete(&self) -> bool {
        self.taskbars > 0 && !self.skipped_hung && !self.autohide_failed && !self.autohide_unread
    }
}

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
    let (restore, had_file) = match store.read()? {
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
        store.delete()?;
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
/// `now`: monotonic milliseconds.
pub fn restore_with_wait<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    timeout_ms: u64,
    mut now: impl FnMut() -> u64,
    mut wait_for_taskbar: impl FnMut(u64) -> bool,
) -> Result<RestoreOutcome> {
    if store.read()?.is_some() {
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
    restore_from_store(shell, store)
}

/// What the watchdog did once its parent was gone (6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogOutcome {
    /// No state file: the parent restored and exited cleanly.
    NoStateFile,
    /// The state file names another process: left alone.
    NotOurs,
    Restored(RestoreOutcome),
}

/// The watchdog's work after the wait (6.4 step 2). `parent`: pid and creation time of the process that ended. The file
/// is read only now, so a value adopted while the parent ran (6.7) is the one restored. Same restore and same 30 s wait
/// for a taskbar as `--restore`.
pub fn watchdog_restore<S: Shell + ?Sized, T: StateStore + ?Sized>(
    shell: &mut S,
    store: &T,
    parent: Option<(u32, u64)>,
    timeout_ms: u64,
    now: impl FnMut() -> u64,
    wait_for_taskbar: impl FnMut(u64) -> bool,
) -> Result<WatchdogOutcome> {
    let text = store.read()?;
    match watchdog_action(text.as_deref(), parent) {
        WatchdogAction::Exit => Ok(WatchdogOutcome::NoStateFile),
        WatchdogAction::NotOurs => {
            log::warn!(
                "watchdog: the state file is not the dead process's ({parent:?}); leaving it alone"
            );
            Ok(WatchdogOutcome::NotOurs)
        }
        WatchdogAction::Restore | WatchdogAction::Corrupt => {
            restore_with_wait(shell, store, timeout_ms, now, wait_for_taskbar)
                .map(WatchdogOutcome::Restored)
        }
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

fn on_off(v: bool) -> &'static str {
    if v {
        "on"
    } else {
        "off"
    }
}

/// One guard: the shell, the state store, the policy and the auto-hide tracker, owned by the main thread (9.3).
pub struct Guard<S: Shell, T: StateStore> {
    shell: S,
    store: T,
    me: Identity,
    policy: Policy,
    tracker: AutohideTracker,
    /// The tracker's `restore_autohide` changed and the state file write failed: retry before any `ABM_SETSTATE`.
    state_dirty: bool,
    /// The `restore_autohide` value the state file holds now (what the watchdog and `--restore` will read).
    persisted: bool,
}

impl<S: Shell, T: StateStore> Guard<S, T> {
    /// Start-up (6.1): startup selection, then the state file is written **before** any change. Reads
    /// `ABM_GETSTATE` once. A failed state file write is an error and nothing has changed.
    ///
    /// `process_created(pid)`: creation time of the live process `pid`, `None` if it is gone.
    pub fn start(
        mut shell: S,
        store: T,
        timings: Timings,
        me: Identity,
        process_created: impl FnOnce(u32) -> Option<u64>,
    ) -> Result<Started<S, T>> {
        if shell.taskbars().is_empty() {
            return Ok(Started::NoTaskbar);
        }
        let Some(current) = shell.autohide() else {
            log::warn!("start: a taskbar exists but ABM_GETSTATE got no answer; nothing changed, retrying on the next event");
            return Ok(Started::NoAnswer);
        };
        let text = store.read()?;
        let startup = state::select_startup(text.as_deref(), current, process_created);
        match startup {
            Startup::AnotherInstance => {
                log::warn!("another instance is running (state file names a live process); changing nothing");
                return Ok(Started::AnotherInstance);
            }
            Startup::Fresh { .. } => {
                log::info!("start: fresh, original auto-hide {}", on_off(current))
            }
            Startup::Recovered { restore_autohide } => {
                log::warn!(
                    "recovered from unclean exit; original auto-hide {}",
                    on_off(restore_autohide)
                );
            }
            Startup::Corrupt { restore_autohide } => {
                log::error!(
                    "state file unparsable; taking the current auto-hide {}",
                    on_off(restore_autohide)
                );
            }
        }
        let Some(restore) = startup.restore_autohide() else {
            return Ok(Started::AnotherInstance);
        };
        // 6.1: saved before the first ABM_SETSTATE or SW_HIDE. If this fails we have changed nothing.
        store.write(&StateFile {
            pid: me.pid,
            pid_created: me.created,
            restore_autohide: restore,
        })?;

        // Every `restore` above is `<= current`, so the 6.7 step 4 precondition (cache off => restore off) holds.
        let mut tracker = AutohideTracker::new(restore, timings);
        // Seed the cache with the value just read (first read adopts nothing): a sweep never reads ABM_GETSTATE itself.
        tracker.observe(current, 0);
        Ok(Started::Guard(Box::new(Self {
            shell,
            store,
            me,
            policy: Policy::new(timings),
            tracker,
            state_dirty: false,
            persisted: restore,
        })))
    }

    /// The value every restore path puts back (6.7).
    pub fn restore_autohide(&self) -> bool {
        self.tracker.restore_autohide()
    }

    /// The value the state file holds: the tracker's value once its write went through. The panic hook and the
    /// end-session handler get this one (through the atomics), so they agree with the watchdog (9.3).
    pub fn persisted_restore_autohide(&self) -> bool {
        self.persisted
    }

    /// The next check is the confirm check: run [`Guard::check_autohide`] with the first settle timer (5.5).
    pub fn confirm_pending(&self) -> bool {
        self.tracker.confirm_pending()
    }

    pub fn policy_mut(&mut self) -> &mut Policy {
        &mut self.policy
    }

    pub fn tracker(&self) -> &AutohideTracker {
        &self.tracker
    }

    /// The shell, for the OS layer's own needs (shell pid, the hook's taskbar list).
    pub fn shell_mut(&mut self) -> &mut S {
        &mut self.shell
    }

    /// Rebuild the taskbar list on the next use (`WM_DISPLAYCHANGE`, a new taskbar window, 5.1).
    pub fn invalidate_taskbars(&mut self) {
        self.shell.invalidate();
    }

    /// New explorer instance (`TaskbarCreated`, 5.4).
    pub fn explorer_restarted(&mut self) {
        self.shell.invalidate();
        self.tracker.explorer_restarted();
    }

    fn primary(&mut self) -> Option<Taskbar> {
        self.shell.taskbars().iter().find(|t| t.is_primary).cloned()
    }

    fn persist(&mut self) -> Result<()> {
        let restore = self.tracker.restore_autohide();
        self.store.write(&StateFile {
            pid: self.me.pid,
            pid_created: self.me.created,
            restore_autohide: restore,
        })?;
        self.persisted = restore;
        Ok(())
    }

    /// Auto-hide check (6.7 step 2): the only place that reads `ABM_GETSTATE`. Returns `None` when it was skipped (no
    /// primary taskbar, or hung): the cache stays and the next trigger tries again. An adopted change is written to the
    /// state file here, before the caller can send any `ABM_SETSTATE`.
    pub fn check_autohide(&mut self, now: u64) -> Result<Option<Observation>> {
        let Some(primary) = self.primary() else {
            return Ok(None);
        };
        if self.shell.is_hung(&primary) {
            log::debug!("auto-hide check skipped: primary taskbar is hung");
            return Ok(None);
        }
        let Some(current) = self.shell.autohide() else {
            return Ok(None);
        };
        let obs = self.tracker.observe(current, now);
        if let Some(v) = obs.adopted {
            log::info!("adopted auto-hide change: {}", on_off(v));
            self.state_dirty = true;
        }
        match obs.write {
            Some(WriteOutcome::Confirmed) => log::debug!("auto-hide write confirmed"),
            Some(WriteOutcome::Unconfirmed { attempts, capped }) => {
                log::warn!("auto-hide write not confirmed (attempt {attempts})");
                if capped {
                    log::error!("auto-hide write capped: something blocks it; no more writes for this explorer");
                }
            }
            None => {}
        }
        if self.state_dirty {
            self.persist()?; // stays dirty on failure; retried by the next sweep before any write
            self.state_dirty = false;
        }
        Ok(Some(obs))
    }

    /// Hide sweep of 5.2. Runs on the main thread from the sweep message; never from the WinEvent callback.
    pub fn hide_sweep(&mut self, now: u64) -> SweepReport {
        self.hide_sweep_as(now, true)
    }

    /// `evidence`: this sweep has a sign that explorer showed a window after our last hide (a fresh show event, or a
    /// settle check). Without it a hide may only repeat one that explorer has not processed yet (`ShowWindowAsync` is
    /// queued behind a slow `ABM_SETSTATE`), so it does not count towards the fight breaker (5.6).
    pub fn hide_sweep_as(&mut self, now: u64, evidence: bool) -> SweepReport {
        let mut report = SweepReport::default();
        match self.policy.begin_sweep(now) {
            SweepGate::Reentered => {
                report.outcome = SweepOutcome::Reentered;
                return report;
            }
            SweepGate::BackOff { arm_timer_ms } => {
                report.outcome = SweepOutcome::BackOff { arm_timer_ms };
                return report;
            }
            SweepGate::Run => {}
        }
        self.sweep_inner(now, evidence, &mut report);
        report.rerun = self.policy.end_sweep();
        report
    }

    fn sweep_inner(&mut self, now: u64, evidence: bool, report: &mut SweepReport) {
        if let Some(n) = self.policy.take_absorbed(now) {
            log::info!("auto-hide grace window over: {n} re-show hide(s) after our write did not count towards the breaker");
        }
        // 2. Taskbars (cache refreshed when stale).
        let taskbars: Vec<Taskbar> = self.shell.taskbars().to_vec();
        if taskbars.is_empty() {
            report.outcome = SweepOutcome::NoTaskbars;
            return;
        }
        let primary = taskbars.iter().find(|t| t.is_primary).cloned();
        let hung = primary.as_ref().is_some_and(|p| self.shell.is_hung(p));

        // Cached auto-hide unknown (first sweep after an explorer restart): run the check inline first.
        if self.tracker.cached().is_none() {
            match self.check_autohide(now) {
                Ok(Some(obs)) => report.reassert = Some(obs.timer),
                Ok(None) => {}
                Err(e) => log::error!("auto-hide check: state file write failed: {e}"),
            }
        }

        // 3. Visible windows; stop if there is nothing to hide and nothing to write.
        let visible: Vec<Taskbar> = taskbars
            .iter()
            .filter(|t| self.shell.is_visible(t))
            .cloned()
            .collect();
        let gate = if primary.is_some() && !hung {
            self.tracker.write_gate(now)
        } else {
            WriteGate::Unknown
        };
        let write_now = matches!(gate, WriteGate::Allowed);
        match gate {
            WriteGate::RateLimited { retry_in_ms } | WriteGate::Reassert { retry_in_ms } => {
                report.write_retry_ms = Some(retry_in_ms);
            }
            WriteGate::CapReached => log::debug!("auto-hide write skipped: attempt cap reached"),
            _ => {}
        }
        if visible.is_empty() && !write_now {
            return;
        }

        // 5. Auto-hide first: its state change re-shows the taskbar, and we want that before our hide. Only after the
        //    state file holds the current restore value (an adoption whose write failed is retried here).
        if write_now && self.state_dirty {
            match self.persist() {
                Ok(()) => self.state_dirty = false,
                Err(e) => log::error!("state file write failed; auto-hide not set this sweep: {e}"),
            }
        }
        if write_now && !self.state_dirty {
            if let Some(p) = &primary {
                // An attempt counts even if the call fails: a failing call ends at the attempt cap.
                let started = std::time::Instant::now();
                match self.shell.set_autohide(true) {
                    // `now` was stamped before the call, which can block; the window runs from when it returned.
                    Ok(()) => self
                        .policy
                        .open_grace(now + started.elapsed().as_millis() as u64),
                    Err(e) => log::warn!("ABM_SETSTATE failed: {e}"),
                }
                self.tracker.note_write(now);
                report.autohide_written = true;
                log::info!("ABM_SETSTATE auto-hide on (primary {:#x})", p.hwnd);
            }
        }

        // Steps 6 and 7 are for windows that are shown; "step 5 only" otherwise.
        if !visible.is_empty() {
            // 6. Focus: explorer keeps a focused taskbar shown (5.3).
            if !hung && self.shell.taskbar_is_foreground() && self.policy.try_focus_move(now) {
                match self.shell.move_focus_to_desktop() {
                    Ok(()) => {
                        report.focus_moved = true;
                        log::info!("focus moved to the desktop");
                    }
                    Err(e) => log::warn!("focus move failed: {e}"),
                }
            }
            // 7. Hide.
            for t in &visible {
                match self.shell.hide_async(t) {
                    Ok(()) => report.hid += 1,
                    Err(e) => log::debug!("hide failed (window gone?): {e}"),
                }
            }
        }

        // 8. Fight breaker bookkeeping and the settle check.
        if report.hid > 0 && evidence && self.policy.in_grace(now) {
            // Explorer re-showing after our own ABM_SETSTATE: hide again, but the breaker does not count it (5.6).
            let n = self.policy.note_absorbed();
            log::debug!("hide absorbed by the auto-hide grace window ({n} so far)");
            report.settle_ms = Some(self.policy.arm_settle());
        } else if report.hid > 0 && evidence {
            let h = self.policy.note_hide(now);
            report.settle_ms = Some(h.settle_delay_ms);
            if let Some(b) = h.backoff {
                log::warn!(
                    "fight breaker: {} hiding sweeps in the window, back-off {} ms",
                    b.hides,
                    b.delay_ms
                );
            }
            report.backoff = h.backoff;
        } else if report.hid > 0 || report.autohide_written {
            report.settle_ms = Some(self.policy.arm_settle());
        }
    }

    /// 3.6: show every taskbar window with `SW_SHOWNA`. Changes nothing else (not the auto-hide setting, not the state
    /// file), so every restore path stays valid. Returns `true` when all of them were visible already (no show event
    /// will follow).
    pub fn show_taskbars(&mut self) -> bool {
        let taskbars: Vec<Taskbar> = self.shell.taskbars().to_vec();
        let mut all_visible = true;
        for t in &taskbars {
            if !self.shell.is_visible(t) {
                all_visible = false;
            }
            if let Err(e) = self.shell.show_async(t) {
                log::debug!("reveal: show failed (window gone?): {e}");
            }
        }
        all_visible
    }

    /// 3.6: the focus to the taskbar on the monitor of `point` (the primary one without it). The shell skips a taskbar
    /// that is hung (the call would wait for it).
    pub fn focus_taskbar(&mut self, point: Option<crate::reveal::Point>) {
        if self.primary().is_none() {
            return;
        }
        if let Err(e) = self.shell.focus_taskbar(point) {
            log::warn!("reveal: {e}");
        }
    }

    /// Restore (5.8 steps 2 to 5). The caller has already unhooked and killed its timers (step 1). Deletes the state
    /// file only when everything went through; otherwise `Err(Error::Incomplete)` and the file stays.
    pub fn restore(&mut self) -> Result<RestoreReport> {
        let report = restore_taskbars(&mut self.shell, Some(self.tracker.restore_autohide()));
        if !report.complete() {
            return Err(Error::Incomplete(
                "restore did not complete; state file kept",
            ));
        }
        self.store.delete()?;
        Ok(report)
    }

    /// A retry of a restore that was incomplete (the file was kept): runs only while the state file still names this
    /// process. When it is gone (`--restore` finished) or another process owns it, nothing is sent: the setting may
    /// have changed since and must not be overwritten. A file that cannot be read or understood (corruption: writes are
    /// atomic) keeps the restore possible with the value in memory, but the file stays: its owner is unknown, and the
    /// watchdog finishes the job. A read error (antivirus, sharing lock) is brief and the file is likely still ours:
    /// the restore runs from memory, then the file is read again (see `restore_after_read_error`).
    pub fn retry_restore(&mut self) -> Result<RetryOutcome> {
        let claim = match self.store.read() {
            Ok(text) => state_claim(text.as_deref(), self.me),
            Err(e) => {
                log::warn!("restore retry: the state file cannot be read ({e}); restoring from memory, then reading again");
                return self.restore_after_read_error();
            }
        };
        match claim {
            StateClaim::Ours => self.restore().map(RetryOutcome::Restored),
            StateClaim::Unknown => {
                let report =
                    restore_taskbars(&mut self.shell, Some(self.tracker.restore_autohide()));
                if !report.complete() {
                    return Err(Error::Incomplete(
                        "restore did not complete; state file kept",
                    ));
                }
                Ok(RetryOutcome::RestoredFileKept(report))
            }
            StateClaim::Gone | StateClaim::Other => Ok(RetryOutcome::Skipped(claim)),
        }
    }

    /// The state file could not be read at the start of a retry. Restore with the value in memory, then read the file
    /// again: ours is deleted (a kept file would put the old value over a newer user choice at exit), gone or another
    /// owner's is left alone, still unreadable is `Incomplete` (the caller gives the claim back; a later event retries).
    fn restore_after_read_error(&mut self) -> Result<RetryOutcome> {
        let report = restore_taskbars(&mut self.shell, Some(self.tracker.restore_autohide()));
        if !report.complete() {
            return Err(Error::Incomplete(
                "restore did not complete; state file kept",
            ));
        }
        match self.store.read() {
            Ok(text) => match state_claim(text.as_deref(), self.me) {
                StateClaim::Ours => self.store.delete()?,
                StateClaim::Gone | StateClaim::Other => {}
                // Junk: the owner is unknown, the file stays for the watchdog.
                StateClaim::Unknown => return Ok(RetryOutcome::RestoredFileKept(report)),
            },
            Err(e) => {
                log::warn!("restore retry: the state file still cannot be read ({e}); file kept, retry later");
                return Err(Error::Incomplete(
                    "state file unreadable after restore; file kept",
                ));
            }
        }
        Ok(RetryOutcome::Restored(report))
    }

    /// Show the known taskbar windows that are hidden: no `ABM_GETSTATE`, no `ABM_SETSTATE`, no state file, never blocks.
    pub fn show_hidden_taskbars(&mut self) -> RestoreReport {
        restore_taskbars(&mut self.shell, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Ev {
        GetState,
        SetAutohide(bool),
        Hide(isize),
        Show(isize),
        Focus,
        StateWrite { restore: bool },
        StateDelete,
    }

    struct Win {
        tb: Taskbar,
        visible: bool,
    }

    struct World {
        events: Vec<Ev>,
        autohide: bool,
        windows: Vec<Win>,
        hung: bool,
        foreground_taskbar: bool,
        /// A policy that ignores our write.
        ignore_set: bool,
        /// `ABM_GETSTATE` fails (explorer did not answer): `autohide()` is `None`.
        fail_get: bool,
        /// `ABM_SETSTATE` fails (explorer did not take the message).
        fail_set: bool,
        /// `ShowWindowAsync` fails (window gone).
        fail_hide: bool,
        file: Option<String>,
        fail_state_write: bool,
    }

    type W = Rc<RefCell<World>>;

    fn world(autohide: bool, taskbars: usize) -> W {
        let windows = (0..taskbars)
            .map(|i| Win {
                tb: Taskbar {
                    hwnd: 0x100 + i as isize,
                    is_primary: i == 0,
                },
                visible: true,
            })
            .collect();
        Rc::new(RefCell::new(World {
            events: vec![],
            autohide,
            windows,
            hung: false,
            foreground_taskbar: false,
            ignore_set: false,
            fail_get: false,
            fail_set: false,
            fail_hide: false,
            file: None,
            fail_state_write: false,
        }))
    }

    struct FakeShell {
        w: W,
        cache: Vec<Taskbar>,
    }

    impl FakeShell {
        fn new(w: &W) -> Self {
            Self {
                w: w.clone(),
                cache: vec![],
            }
        }
    }

    impl Shell for FakeShell {
        fn taskbars(&mut self) -> &[Taskbar] {
            self.cache = self
                .w
                .borrow()
                .windows
                .iter()
                .map(|x| x.tb.clone())
                .collect();
            &self.cache
        }
        fn invalidate(&mut self) {}
        fn is_visible(&self, t: &Taskbar) -> bool {
            self.w
                .borrow()
                .windows
                .iter()
                .any(|x| x.tb == *t && x.visible)
        }
        fn is_hung(&self, _t: &Taskbar) -> bool {
            self.w.borrow().hung
        }
        fn autohide(&self) -> Option<bool> {
            let mut w = self.w.borrow_mut();
            if w.windows.is_empty() {
                return None;
            }
            w.events.push(Ev::GetState);
            if w.fail_get {
                return None;
            }
            Some(w.autohide)
        }
        fn set_autohide(&self, on: bool) -> Result<()> {
            let mut w = self.w.borrow_mut();
            w.events.push(Ev::SetAutohide(on));
            if w.fail_set {
                return Err(Error::Os {
                    code: 0,
                    op: "ABM_SETSTATE (no answer)",
                });
            }
            if !w.ignore_set {
                w.autohide = on;
            }
            Ok(())
        }
        fn hide_async(&self, t: &Taskbar) -> Result<()> {
            let mut w = self.w.borrow_mut();
            w.events.push(Ev::Hide(t.hwnd));
            if w.fail_hide {
                return Err(Error::Os {
                    code: 1400,
                    op: "ShowWindowAsync",
                });
            }
            for x in w.windows.iter_mut().filter(|x| x.tb == *t) {
                x.visible = false;
            }
            Ok(())
        }
        fn show_async(&self, t: &Taskbar) -> Result<()> {
            let mut w = self.w.borrow_mut();
            w.events.push(Ev::Show(t.hwnd));
            for x in w.windows.iter_mut().filter(|x| x.tb == *t) {
                x.visible = true;
            }
            Ok(())
        }
        fn taskbar_is_foreground(&self) -> bool {
            self.w.borrow().foreground_taskbar
        }
        fn move_focus_to_desktop(&self) -> Result<()> {
            let mut w = self.w.borrow_mut();
            w.events.push(Ev::Focus);
            w.foreground_taskbar = false;
            Ok(())
        }
        fn focus_taskbar(&self, _point: Option<crate::reveal::Point>) -> Result<()> {
            Ok(())
        }
        fn foreground_surface(&self) -> crate::reveal::Surface {
            crate::reveal::Surface::Ignored
        }
    }

    struct FakeStore(W);

    impl StateStore for FakeStore {
        fn read(&self) -> Result<Option<String>> {
            Ok(self.0.borrow().file.clone())
        }
        fn write(&self, s: &StateFile) -> Result<()> {
            let mut w = self.0.borrow_mut();
            if w.fail_state_write {
                return Err(Error::StateFile("disk full".into()));
            }
            w.events.push(Ev::StateWrite {
                restore: s.restore_autohide,
            });
            w.file = Some(state::serialize(s));
            Ok(())
        }
        fn delete(&self) -> Result<()> {
            let mut w = self.0.borrow_mut();
            w.events.push(Ev::StateDelete);
            w.file = None;
            Ok(())
        }
    }

    const ME: Identity = Identity {
        pid: 10,
        created: 99,
    };

    fn start(w: &W) -> Box<Guard<FakeShell, FakeStore>> {
        match Guard::start(
            FakeShell::new(w),
            FakeStore(w.clone()),
            Timings::default(),
            ME,
            |_| None,
        )
        .unwrap()
        {
            Started::Guard(g) => g,
            _ => panic!("expected a guard"),
        }
    }

    fn take(w: &W) -> Vec<Ev> {
        std::mem::take(&mut w.borrow_mut().events)
    }

    fn count(evs: &[Ev], f: impl Fn(&Ev) -> bool) -> usize {
        evs.iter().filter(|e| f(e)).count()
    }

    fn pos(evs: &[Ev], e: &Ev) -> usize {
        evs.iter()
            .position(|x| x == e)
            .unwrap_or_else(|| panic!("{e:?} not in {evs:?}"))
    }

    // --- start ---

    #[test]
    fn state_file_is_written_before_the_first_change() {
        for (current, want) in [(false, false), (true, true)] {
            let w = world(current, 2);
            let mut g = start(&w);
            g.hide_sweep(1000);
            let ev = take(&w);
            assert_eq!(ev[0], Ev::GetState); // start reads once
            assert_eq!(ev[1], Ev::StateWrite { restore: want });
            let first_change = ev
                .iter()
                .position(|e| matches!(e, Ev::SetAutohide(_) | Ev::Hide(_)))
                .unwrap();
            assert!(1 < first_change, "{ev:?}");
            let f = state::parse(w.borrow().file.as_deref().unwrap()).unwrap();
            assert_eq!((f.pid, f.pid_created, f.restore_autohide), (10, 99, want));
        }
    }

    #[test]
    fn failed_state_write_changes_nothing() {
        let w = world(false, 2);
        w.borrow_mut().fail_state_write = true;
        let r = Guard::start(
            FakeShell::new(&w),
            FakeStore(w.clone()),
            Timings::default(),
            ME,
            |_| None,
        );
        assert!(matches!(r, Err(Error::StateFile(_))));
        assert!(!take(&w)
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Hide(_) | Ev::Show(_))));
    }

    #[test]
    fn another_instance_changes_nothing() {
        let w = world(true, 2);
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 7,
            restore_autohide: false,
        }));
        let r = Guard::start(
            FakeShell::new(&w),
            FakeStore(w.clone()),
            Timings::default(),
            ME,
            |pid| {
                assert_eq!(pid, 5);
                Some(7)
            },
        );
        assert!(matches!(r, Ok(Started::AnotherInstance)));
        let ev = take(&w);
        assert!(!ev.iter().any(|e| !matches!(e, Ev::GetState)), "{ev:?}");
    }

    #[test]
    fn no_taskbar_reads_and_writes_nothing() {
        let w = world(false, 0);
        let r = Guard::start(
            FakeShell::new(&w),
            FakeStore(w.clone()),
            Timings::default(),
            ME,
            |_| None,
        );
        assert!(matches!(r, Ok(Started::NoTaskbar)));
        assert!(take(&w).is_empty());
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn unclean_exit_file_is_adopted_by_the_restore_rule() {
        // Crash left the forced state: file says the original was off, current is on. Off must stay the original.
        let w = world(true, 1);
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 7,
            restore_autohide: false,
        }));
        let g = start(&w);
        assert!(!g.restore_autohide());
        assert!(take(&w).contains(&Ev::StateWrite { restore: false }));
        // And the original-on case.
        let w = world(true, 1);
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 7,
            restore_autohide: true,
        }));
        assert!(start(&w).restore_autohide());
    }

    // --- hide sweep ---

    #[test]
    fn autohide_is_set_before_any_hide_and_focus_moves_before_hide() {
        let w = world(false, 2);
        w.borrow_mut().foreground_taskbar = true;
        let mut g = start(&w);
        take(&w);
        let r = g.hide_sweep(1000);
        let ev = take(&w);
        assert_eq!(r.hid, 2);
        assert!(r.autohide_written && r.focus_moved);
        let set = pos(&ev, &Ev::SetAutohide(true));
        let focus = pos(&ev, &Ev::Focus);
        let h1 = pos(&ev, &Ev::Hide(0x100));
        let h2 = pos(&ev, &Ev::Hide(0x101));
        assert!(set < focus && focus < h1 && focus < h2, "{ev:?}");
        assert_eq!(r.settle_ms, Some(300));
        assert!(g.confirm_pending());
    }

    #[test]
    fn nothing_visible_and_autohide_on_does_nothing() {
        let w = world(true, 2);
        let mut g = start(&w);
        g.hide_sweep(1000);
        take(&w);
        let r = g.hide_sweep(1100);
        assert!(take(&w).is_empty());
        assert_eq!(r, SweepReport::default());
    }

    #[test]
    fn nothing_visible_but_autohide_off_writes_only() {
        let w = world(false, 2);
        let mut g = start(&w);
        for x in &mut w.borrow_mut().windows {
            x.visible = false;
        }
        take(&w);
        let r = g.hide_sweep(1000);
        assert_eq!(take(&w), vec![Ev::SetAutohide(true)]);
        assert_eq!((r.hid, r.autohide_written), (0, true));
        assert_eq!(r.settle_ms, Some(300)); // so the confirm check has a timer
    }

    #[test]
    fn setstate_skipped_when_state_already_matches() {
        let w = world(true, 2);
        let mut g = start(&w);
        take(&w);
        let r = g.hide_sweep(1000);
        let ev = take(&w);
        assert!(!r.autohide_written);
        assert_eq!(count(&ev, |e| matches!(e, Ev::SetAutohide(_))), 0);
        assert_eq!(r.hid, 2);
    }

    #[test]
    fn getstate_is_read_only_by_the_check() {
        let w = world(false, 2);
        let mut g = start(&w); // one read at start
        take(&w);
        g.hide_sweep(1000);
        g.hide_sweep(1100);
        for x in &mut w.borrow_mut().windows {
            x.visible = true; // explorer re-showed
        }
        g.hide_sweep(3000);
        assert_eq!(count(&take(&w), |e| *e == Ev::GetState), 0);
        // The check does read it.
        assert!(g.check_autohide(3500).unwrap().is_some());
        assert_eq!(take(&w), vec![Ev::GetState]);
    }

    #[test]
    fn unknown_cache_runs_the_check_inline_first() {
        let w = world(false, 1);
        let mut g = start(&w);
        g.explorer_restarted();
        take(&w);
        g.hide_sweep(5000);
        let ev = take(&w);
        assert_eq!(ev[0], Ev::GetState);
        assert!(pos(&ev, &Ev::GetState) < pos(&ev, &Ev::SetAutohide(true)));
    }

    #[test]
    fn adoption_rewrites_the_state_file_before_any_setstate() {
        // dbb holds auto-hide on; the user turns it off in Settings.
        let w = world(true, 1);
        let mut g = start(&w);
        g.hide_sweep(1000);
        assert!(g.restore_autohide());
        w.borrow_mut().autohide = false;
        take(&w);
        let obs = g.check_autohide(10_000).unwrap().unwrap();
        assert_eq!(obs.adopted, Some(false));
        assert_eq!(obs.timer, ReassertTimer::Arm(3000));
        // Sweep inside the re-assert delay: no write, and the retry time is reported.
        w.borrow_mut().windows[0].visible = true;
        let r = g.hide_sweep(11_000);
        assert!(!r.autohide_written);
        assert_eq!(r.write_retry_ms, Some(2000));
        // After the delay: the write goes out, after the state file.
        w.borrow_mut().windows[0].visible = true;
        let r = g.hide_sweep(13_500);
        assert!(r.autohide_written);
        let ev = take(&w);
        assert!(
            pos(&ev, &Ev::StateWrite { restore: false }) < pos(&ev, &Ev::SetAutohide(true)),
            "{ev:?}"
        );
        assert!(
            !state::parse(w.borrow().file.as_deref().unwrap())
                .unwrap()
                .restore_autohide
        );
        assert!(!g.restore_autohide());
    }

    #[test]
    fn failed_adoption_write_blocks_setstate_until_retried() {
        let w = world(true, 1);
        let mut g = start(&w);
        w.borrow_mut().autohide = false;
        w.borrow_mut().fail_state_write = true;
        assert!(g.check_autohide(1000).is_err());
        take(&w);
        w.borrow_mut().windows[0].visible = true;
        let r = g.hide_sweep(10_000); // delay over, but the file is stale
        assert!(!r.autohide_written);
        assert_eq!(count(&take(&w), |e| matches!(e, Ev::SetAutohide(_))), 0);
        w.borrow_mut().fail_state_write = false;
        w.borrow_mut().windows[0].visible = true;
        let r = g.hide_sweep(10_100);
        assert!(r.autohide_written);
        let ev = take(&w);
        assert!(pos(&ev, &Ev::StateWrite { restore: false }) < pos(&ev, &Ev::SetAutohide(true)));
    }

    #[test]
    fn setstate_is_rate_limited() {
        let w = world(false, 1);
        w.borrow_mut().ignore_set = true; // a policy blocks the write; state stays off
        let mut g = start(&w);
        assert!(g.hide_sweep(1000).autohide_written);
        g.check_autohide(1300).unwrap(); // confirm check reads off
        w.borrow_mut().windows[0].visible = true;
        let r = g.hide_sweep(1500);
        assert!(!r.autohide_written);
        assert_eq!(r.write_retry_ms, Some(1500));
    }

    #[test]
    fn unconfirmed_writes_stop_at_the_cap() {
        let w = world(false, 1);
        w.borrow_mut().ignore_set = true;
        let mut g = start(&w);
        let mut t = 1000;
        let mut writes = 0;
        for _ in 0..10 {
            w.borrow_mut().windows[0].visible = true;
            if g.hide_sweep(t).autohide_written {
                writes += 1;
            }
            t += 300;
            g.check_autohide(t).unwrap(); // confirm check: reads off, unconfirmed
            t += 2500; // past the rate limit
        }
        assert_eq!(writes, 3);
    }

    #[test]
    fn hung_taskbar_skips_synchronous_calls_but_still_hides() {
        let w = world(false, 2);
        let mut g = start(&w);
        w.borrow_mut().hung = true;
        w.borrow_mut().foreground_taskbar = true;
        take(&w);
        let r = g.hide_sweep(1000);
        let ev = take(&w);
        assert_eq!(r.hid, 2);
        assert!(
            !ev.iter()
                .any(|e| matches!(e, Ev::GetState | Ev::SetAutohide(_) | Ev::Focus)),
            "{ev:?}"
        );
        assert!(g.check_autohide(2000).unwrap().is_none());
        assert!(take(&w).is_empty());
    }

    #[test]
    fn focus_move_is_rate_limited() {
        let w = world(true, 1);
        let mut g = start(&w);
        w.borrow_mut().foreground_taskbar = true;
        assert!(g.hide_sweep(1000).focus_moved);
        w.borrow_mut().windows[0].visible = true;
        w.borrow_mut().foreground_taskbar = true;
        assert!(!g.hide_sweep(1500).focus_moved);
        w.borrow_mut().windows[0].visible = true;
        w.borrow_mut().foreground_taskbar = true;
        assert!(g.hide_sweep(2100).focus_moved);
    }

    #[test]
    fn vanished_window_does_not_stop_the_sweep() {
        let w = world(true, 2);
        let mut g = start(&w);
        w.borrow_mut().fail_hide = true;
        let r = g.hide_sweep(1000);
        assert_eq!(r.hid, 0);
        assert_eq!(count(&take(&w), |e| matches!(e, Ev::Hide(_))), 2);
        assert_eq!(r.settle_ms, None);
    }

    #[test]
    fn no_taskbars_ends_the_sweep() {
        let w = world(true, 1);
        let mut g = start(&w);
        w.borrow_mut().windows.clear();
        take(&w);
        let r = g.hide_sweep(1000);
        assert_eq!(r.outcome, SweepOutcome::NoTaskbars);
        assert!(take(&w).is_empty());
        // The sweep ended: the next one starts normally (end_sweep ran).
        assert_ne!(g.hide_sweep(1100).outcome, SweepOutcome::Reentered);
    }

    #[test]
    fn fight_breaker_backs_off() {
        let w = world(true, 1);
        let mut g = start(&w);
        let mut last = SweepReport::default();
        for i in 0..9 {
            w.borrow_mut().windows[0].visible = true;
            last = g.hide_sweep(1000 + i * 10);
        }
        assert!(last.backoff.is_some());
        assert!(matches!(
            g.hide_sweep(1100).outcome,
            SweepOutcome::BackOff {
                arm_timer_ms: Some(_)
            }
        ));
    }

    // --- restore ---

    #[test]
    fn restore_applies_the_restore_rule_for_all_pairs() {
        // (restore_autohide in memory, current) -> value put back
        for (restore, current, target) in [
            (false, false, false),
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            let w = world(current, 2);
            let mut sh = FakeShell::new(&w);
            let r = restore_taskbars(&mut sh, Some(restore));
            assert_eq!(
                r.target,
                Some(target),
                "restore={restore} current={current}"
            );
            assert_eq!(w.borrow().autohide, target);
            let sets = count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_)));
            assert_eq!(sets, usize::from(current != target));
            assert_eq!(r.autohide_set, (current != target).then_some(target));
        }
    }

    #[test]
    fn restore_shows_only_hidden_windows_and_is_idempotent() {
        let w = world(true, 3);
        w.borrow_mut().windows[1].visible = false;
        let mut sh = FakeShell::new(&w);
        let r = restore_taskbars(&mut sh, Some(false));
        assert_eq!((r.shown, r.autohide_set), (1, Some(false)));
        let ev = take(&w);
        assert_eq!(
            ev.iter()
                .filter(|e| matches!(e, Ev::Show(_)))
                .collect::<Vec<_>>(),
            vec![&Ev::Show(0x101)]
        );
        // Second run: nothing to send.
        let r = restore_taskbars(&mut sh, Some(false));
        assert_eq!((r.shown, r.autohide_set), (0, None));
        assert!(!take(&w)
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_))));
    }

    #[test]
    fn restore_without_a_value_leaves_autohide_alone() {
        let w = world(true, 2);
        w.borrow_mut().windows[0].visible = false;
        let mut sh = FakeShell::new(&w);
        let r = restore_taskbars(&mut sh, None);
        assert_eq!((r.shown, r.target, r.autohide_set), (1, None, None));
        assert!(w.borrow().autohide);
        assert!(!take(&w)
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::GetState)));
    }

    #[test]
    fn restore_hung_skips_the_app_bar_write() {
        let w = world(true, 1);
        w.borrow_mut().hung = true;
        w.borrow_mut().windows[0].visible = false;
        let mut sh = FakeShell::new(&w);
        let r = restore_taskbars(&mut sh, Some(false));
        assert!(r.skipped_hung && !r.complete());
        let ev = take(&w);
        assert!(!ev
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::GetState)));
        assert!(ev.contains(&Ev::Show(0x100))); // async show still goes out
    }

    #[test]
    fn guard_restore_puts_back_the_original_and_deletes_the_file() {
        let w = world(false, 2);
        let mut g = start(&w);
        g.hide_sweep(1000);
        assert!(w.borrow().autohide);
        take(&w);
        let r = g.restore().unwrap();
        assert!(r.complete());
        assert!(!w.borrow().autohide);
        assert!(w.borrow().windows.iter().all(|x| x.visible));
        assert!(w.borrow().file.is_none());
        assert!(take(&w).contains(&Ev::StateDelete));
    }

    #[test]
    fn guard_restore_keeps_the_file_when_incomplete() {
        let w = world(false, 1);
        let mut g = start(&w);
        g.hide_sweep(1000);
        w.borrow_mut().hung = true;
        assert!(matches!(g.restore(), Err(Error::Incomplete(_))));
        assert!(w.borrow().file.is_some());
    }

    #[test]
    fn guard_restore_honours_a_user_change_nobody_reported() {
        // Original on, user turned it off while we held it on and no trigger fired: off wins (6.7 step 5).
        let w = world(true, 1);
        let mut g = start(&w);
        w.borrow_mut().autohide = false;
        let r = g.restore().unwrap();
        assert_eq!(r.target, Some(false));
        assert!(!w.borrow().autohide);
    }

    // --- restore from the state file (--restore) ---

    fn put_file(w: &W, restore: bool) {
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 7,
            restore_autohide: restore,
        }));
    }

    #[test]
    fn restore_from_file_end_to_end_and_idempotent() {
        // The dev sweep left: auto-hide forced on, windows hidden, file says original off.
        let w = world(true, 2);
        for x in &mut w.borrow_mut().windows {
            x.visible = false;
        }
        put_file(&w, false);
        let mut sh = FakeShell::new(&w);
        let store = FakeStore(w.clone());
        let r = restore_from_store(&mut sh, &store).unwrap();
        assert_eq!(
            r,
            RestoreOutcome::Restored {
                autohide: false,
                shown: 2
            }
        );
        assert!(!w.borrow().autohide);
        assert!(w.borrow().windows.iter().all(|x| x.visible));
        assert!(w.borrow().file.is_none());
        // Second run: nothing left.
        take(&w);
        assert_eq!(
            restore_from_store(&mut sh, &store).unwrap(),
            RestoreOutcome::NothingToRestore
        );
        assert!(!take(&w)
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_) | Ev::StateWrite { .. })));
    }

    #[test]
    fn restore_from_file_original_on_stays_on() {
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        put_file(&w, true);
        let mut sh = FakeShell::new(&w);
        let r = restore_from_store(&mut sh, &FakeStore(w.clone())).unwrap();
        assert_eq!(
            r,
            RestoreOutcome::Restored {
                autohide: true,
                shown: 1
            }
        );
        assert!(w.borrow().autohide);
        assert_eq!(
            count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
            0
        );
    }

    #[test]
    fn restore_without_a_file_shows_hidden_windows_and_leaves_autohide() {
        let w = world(true, 2);
        w.borrow_mut().windows[1].visible = false;
        let mut sh = FakeShell::new(&w);
        let r = restore_from_store(&mut sh, &FakeStore(w.clone())).unwrap();
        assert_eq!(r, RestoreOutcome::ShownOnly { shown: 1 });
        assert!(w.borrow().autohide);
    }

    #[test]
    fn restore_with_a_corrupt_file_does_not_guess() {
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        w.borrow_mut().file = Some("garbage".into());
        let mut sh = FakeShell::new(&w);
        let r = restore_from_store(&mut sh, &FakeStore(w.clone())).unwrap();
        assert_eq!(r, RestoreOutcome::ShownOnly { shown: 1 });
        assert!(w.borrow().autohide);
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn restore_without_taskbar_or_with_hung_explorer_keeps_the_file() {
        let w = world(true, 0);
        put_file(&w, false);
        let mut sh = FakeShell::new(&w);
        assert!(matches!(
            restore_from_store(&mut sh, &FakeStore(w.clone())),
            Err(Error::Incomplete(_))
        ));
        assert!(w.borrow().file.is_some());

        let w = world(true, 1);
        w.borrow_mut().hung = true;
        put_file(&w, false);
        let mut sh = FakeShell::new(&w);
        assert!(matches!(
            restore_from_store(&mut sh, &FakeStore(w.clone())),
            Err(Error::Incomplete(_))
        ));
        assert!(w.borrow().file.is_some());
    }

    // --- persisted value (what the atomics publish) ---

    #[test]
    fn persisted_value_follows_the_state_file() {
        let w = world(true, 1);
        let mut g = start(&w);
        assert!(g.persisted_restore_autohide());
        // The user turns auto-hide off: adopted, and persisted unless the write fails.
        w.borrow_mut().autohide = false;
        w.borrow_mut().fail_state_write = true;
        g.check_autohide(1000).unwrap_err();
        assert!(!g.restore_autohide());
        assert!(
            g.persisted_restore_autohide(),
            "the file still says on: the failed write is not published"
        );
        w.borrow_mut().fail_state_write = false;
        g.hide_sweep(5000); // retries the write before any ABM_SETSTATE
        assert!(!g.persisted_restore_autohide());
    }

    // --- --restore waits for a taskbar (6.6 step 2) ---

    fn add_taskbar(w: &W) {
        w.borrow_mut().windows.push(Win {
            tb: Taskbar {
                hwnd: 0x100,
                is_primary: true,
            },
            visible: false,
        });
    }

    #[test]
    fn restore_waits_for_a_taskbar_and_then_restores() {
        let w = world(true, 0);
        put_file(&w, false);
        let clock = std::cell::Cell::new(0u64);
        let mut waits = vec![];
        let r = restore_with_wait(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            30_000,
            || clock.get(),
            |left| {
                waits.push(left);
                clock.set(clock.get() + 4000);
                add_taskbar(&w); // explorer came back during the wait
                true
            },
        )
        .unwrap();
        assert_eq!(waits, vec![30_000]);
        assert_eq!(
            r,
            RestoreOutcome::Restored {
                autohide: false,
                shown: 1
            }
        );
        assert!(!w.borrow().autohide);
        assert!(w.borrow().windows[0].visible);
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn restore_gives_up_after_the_timeout_and_keeps_the_file() {
        let w = world(true, 0);
        put_file(&w, false);
        let clock = std::cell::Cell::new(0u64);
        let mut waits = vec![];
        let r = restore_with_wait(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            30_000,
            || clock.get(),
            |left| {
                waits.push(left);
                clock.set(clock.get() + left); // the whole remaining time passes
                false
            },
        );
        assert!(matches!(r, Err(Error::Incomplete(_))));
        assert_eq!(waits, vec![30_000]);
        assert!(w.borrow().file.is_some());
    }

    #[test]
    fn restore_keeps_waiting_only_for_the_remaining_time() {
        // Wakes without a taskbar (a spurious show event): the next wait gets what is left, never more.
        let w = world(true, 0);
        put_file(&w, false);
        let clock = std::cell::Cell::new(0u64);
        let mut waits = vec![];
        let r = restore_with_wait(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            30_000,
            || clock.get(),
            |left| {
                waits.push(left);
                clock.set(clock.get() + 20_000);
                true
            },
        );
        assert!(matches!(r, Err(Error::Incomplete(_))));
        assert_eq!(waits, vec![30_000, 10_000]);
    }

    #[test]
    fn restore_does_not_wait_when_a_taskbar_exists_or_there_is_no_file() {
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        put_file(&w, false);
        let r = restore_with_wait(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            30_000,
            || 0,
            |_| panic!("no wait"),
        );
        assert_eq!(
            r.unwrap(),
            RestoreOutcome::Restored {
                autohide: false,
                shown: 1
            }
        );

        // No state file and no taskbar: nothing is hidden, nothing to wait for (6.6 step 3).
        let w = world(true, 0);
        let r = restore_with_wait(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            30_000,
            || 0,
            |_| panic!("no wait"),
        );
        assert!(matches!(r, Err(Error::Incomplete(_)))); // the no-taskbar error of restore_from_store, immediately
    }

    // --- the watchdog's restore (6.4) ---

    fn watchdog(w: &W, parent: Option<(u32, u64)>) -> Result<WatchdogOutcome> {
        watchdog_restore(
            &mut FakeShell::new(w),
            &FakeStore(w.clone()),
            parent,
            30_000,
            || 0,
            |_| false,
        )
    }

    #[test]
    fn watchdog_restores_the_file_of_the_dead_main_process() {
        // The main process died after adopting "restore off" while the taskbars were hidden and auto-hide forced on.
        let w = world(true, 2);
        for x in &mut w.borrow_mut().windows {
            x.visible = false;
        }
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 7,
            restore_autohide: false,
        }));
        let r = watchdog(&w, Some((5, 7))).unwrap();
        assert_eq!(
            r,
            WatchdogOutcome::Restored(RestoreOutcome::Restored {
                autohide: false,
                shown: 2
            })
        );
        assert!(!w.borrow().autohide);
        assert!(w.borrow().windows.iter().all(|x| x.visible));
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn watchdog_after_a_clean_exit_changes_nothing() {
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        assert_eq!(
            watchdog(&w, Some((5, 7))).unwrap(),
            WatchdogOutcome::NoStateFile
        );
        assert!(!w.borrow().windows[0].visible);
        assert!(!take(&w)
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_) | Ev::StateDelete)));
    }

    #[test]
    fn watchdog_leaves_a_newer_instances_file_alone() {
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 9,
            pid_created: 1,
            restore_autohide: false,
        }));
        assert_eq!(
            watchdog(&w, Some((5, 7))).unwrap(),
            WatchdogOutcome::NotOurs
        );
        assert!(w.borrow().file.is_some());
        assert!(!take(&w)
            .iter()
            .any(|e| matches!(e, Ev::SetAutohide(_) | Ev::Show(_))));
    }

    #[test]
    fn watchdog_waits_for_explorer_when_it_died_with_the_main_process() {
        let w = world(true, 0);
        w.borrow_mut().file = Some(state::serialize(&StateFile {
            pid: 5,
            pid_created: 7,
            restore_autohide: true,
        }));
        let mut waited = false;
        let r = watchdog_restore(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            Some((5, 7)),
            30_000,
            || 0,
            |_| {
                waited = true;
                add_taskbar(&w);
                true
            },
        );
        assert!(waited);
        assert_eq!(
            r.unwrap(),
            WatchdogOutcome::Restored(RestoreOutcome::Restored {
                autohide: true,
                shown: 1
            })
        );
    }

    // --- end of session (6.5) ---

    #[test]
    fn end_session_puts_back_the_value_without_showing_windows_and_deletes_the_file() {
        let w = world(true, 2);
        for x in &mut w.borrow_mut().windows {
            x.visible = false;
        }
        put_file(&w, false);
        let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false).unwrap();
        assert_eq!(
            r,
            AppBarRestore {
                target: false,
                confirmed: true
            }
        );
        assert!(!w.borrow().autohide);
        assert!(w.borrow().file.is_none());
        let ev = take(&w);
        assert_eq!(
            count(&ev, |e| matches!(e, Ev::GetState)),
            2,
            "read, write, read again to confirm"
        );
        assert!(
            !ev.iter().any(|e| matches!(e, Ev::Show(_))),
            "windows stay hidden at logoff"
        );
        assert!(pos(&ev, &Ev::SetAutohide(false)) < pos(&ev, &Ev::StateDelete));
    }

    #[test]
    fn end_session_keeps_the_file_when_the_second_read_disagrees() {
        let w = world(true, 1);
        put_file(&w, false);
        w.borrow_mut().ignore_set = true; // explorer is going down: the write does not land
        let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false).unwrap();
        assert_eq!(
            r,
            AppBarRestore {
                target: false,
                confirmed: false
            }
        );
        assert!(w.borrow().file.is_some());
    }

    #[test]
    fn end_session_keeps_the_file_when_the_state_cannot_be_read() {
        // A read that got no answer must not look like "auto-hide off": nothing is written, the file stays.
        let w = world(true, 1);
        put_file(&w, false);
        w.borrow_mut().fail_get = true;
        assert!(matches!(
            end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false),
            Err(Error::Incomplete(_))
        ));
        assert!(w.borrow().file.is_some());
        assert_eq!(
            count(&w.borrow().events, |e| matches!(
                e,
                Ev::SetAutohide(_) | Ev::StateDelete
            )),
            0
        );
    }

    #[test]
    fn end_session_keeps_the_file_when_the_setstate_send_fails() {
        let w = world(true, 1);
        put_file(&w, false);
        w.borrow_mut().fail_set = true;
        assert!(
            end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false).is_err()
        );
        assert!(w.borrow().file.is_some());
        assert!(w.borrow().autohide);
    }

    #[test]
    fn end_session_keeps_the_file_when_the_confirming_read_fails() {
        // The write lands but the second read gets no answer: not confirmed, file kept.
        // A shell whose reads fail from the second one on models it.
        let w2 = world(true, 1);
        put_file(&w2, false);
        struct FailSecondRead(FakeShell, std::cell::Cell<u32>);
        impl Shell for FailSecondRead {
            fn taskbars(&mut self) -> &[Taskbar] {
                self.0.taskbars()
            }
            fn invalidate(&mut self) {}
            fn is_visible(&self, t: &Taskbar) -> bool {
                self.0.is_visible(t)
            }
            fn is_hung(&self, t: &Taskbar) -> bool {
                self.0.is_hung(t)
            }
            fn autohide(&self) -> Option<bool> {
                self.1.set(self.1.get() + 1);
                if self.1.get() > 1 {
                    None
                } else {
                    self.0.autohide()
                }
            }
            fn set_autohide(&self, on: bool) -> Result<()> {
                self.0.set_autohide(on)
            }
            fn hide_async(&self, t: &Taskbar) -> Result<()> {
                self.0.hide_async(t)
            }
            fn show_async(&self, t: &Taskbar) -> Result<()> {
                self.0.show_async(t)
            }
            fn taskbar_is_foreground(&self) -> bool {
                false
            }
            fn move_focus_to_desktop(&self) -> Result<()> {
                Ok(())
            }
            fn focus_taskbar(&self, _point: Option<crate::reveal::Point>) -> Result<()> {
                Ok(())
            }
            fn foreground_surface(&self) -> crate::reveal::Surface {
                crate::reveal::Surface::Ignored
            }
        }
        let mut s = FailSecondRead(FakeShell::new(&w2), std::cell::Cell::new(0));
        let r = end_session_restore(&mut s, &FakeStore(w2.clone()), false).unwrap();
        assert_eq!(
            r,
            AppBarRestore {
                target: false,
                confirmed: false
            }
        );
        assert!(w2.borrow().file.is_some());
    }

    #[test]
    fn a_failed_read_adopts_nothing_and_a_failed_start_read_starts_no_guard() {
        let w = world(true, 1);
        let mut g = start(&w);
        take(&w);
        w.borrow_mut().autohide = false;
        w.borrow_mut().fail_get = true;
        assert!(g.check_autohide(10_000).unwrap().is_none());
        assert!(g.restore_autohide(), "no adoption from a read that failed");

        let w = world(false, 1);
        w.borrow_mut().fail_get = true;
        let r = Guard::start(
            FakeShell::new(&w),
            FakeStore(w.clone()),
            Timings::default(),
            ME,
            |_| None,
        );
        assert!(
            matches!(r, Ok(Started::NoAnswer)),
            "a taskbar with no answer is not 'no taskbar'"
        );
        assert!(w.borrow().file.is_none());
    }

    #[test]
    fn restore_with_an_unanswered_get_state_keeps_the_file_and_shows_the_windows() {
        // Guard::restore
        let w = world(false, 2);
        let mut g = start(&w); // restore value: off
        w.borrow_mut().fail_get = true;
        for win in &mut w.borrow_mut().windows {
            win.visible = false;
        }
        assert!(matches!(g.restore(), Err(Error::Incomplete(_))));
        assert!(
            w.borrow().file.is_some(),
            "no ABM_GETSTATE answer: the file stays"
        );
        assert!(
            w.borrow().windows.iter().all(|x| x.visible),
            "the windows are shown either way"
        );

        // restore_taskbars: the report says why
        let w = world(true, 1);
        w.borrow_mut().fail_get = true;
        w.borrow_mut().windows[0].visible = false;
        let report = restore_taskbars(&mut FakeShell::new(&w), Some(false));
        assert!(report.autohide_unread && !report.autohide_failed && !report.complete());
        assert_eq!(report.autohide_set, None);
        assert!(w.borrow().windows[0].visible);

        // restore_from_store
        put_file(&w, false);
        let r = restore_from_store(&mut FakeShell::new(&w), &FakeStore(w.clone()));
        assert!(matches!(r, Err(Error::Incomplete(m)) if m.contains("ABM_GETSTATE")));
        assert!(w.borrow().file.is_some());

        // With the answer back, the same restore completes and deletes the file.
        w.borrow_mut().fail_get = false;
        assert!(restore_from_store(&mut FakeShell::new(&w), &FakeStore(w.clone())).is_ok());
        assert!(w.borrow().file.is_none());
        assert!(!w.borrow().autohide);

        // No state file: the auto-hide part is not asked for, so an unanswered read is no failure.
        let w = world(true, 1);
        w.borrow_mut().fail_get = true;
        assert!(restore_taskbars(&mut FakeShell::new(&w), None).complete());
    }

    #[test]
    fn end_session_applies_the_restore_rule_and_skips_a_matching_state() {
        // Original on, nobody changed it: nothing to write, the file goes.
        let w = world(true, 1);
        put_file(&w, true);
        let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), true).unwrap();
        assert_eq!(
            r,
            AppBarRestore {
                target: true,
                confirmed: true
            }
        );
        assert_eq!(
            count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
            0
        );
        assert!(w.borrow().file.is_none());

        // Original on, the user turned it off and no trigger reported it: off wins.
        let w = world(false, 1);
        put_file(&w, true);
        let r = end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), true).unwrap();
        assert!(!r.target);
        assert_eq!(
            count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
            0
        );
    }

    #[test]
    fn end_session_with_a_hung_or_missing_taskbar_keeps_the_file() {
        let w = world(true, 1);
        w.borrow_mut().hung = true;
        put_file(&w, false);
        assert!(matches!(
            end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false),
            Err(Error::Incomplete(_))
        ));
        assert!(w.borrow().file.is_some());
        assert_eq!(
            count(&w.borrow().events, |e| matches!(e, Ev::SetAutohide(_))),
            0
        );

        let w = world(true, 0);
        put_file(&w, false);
        assert!(matches!(
            end_session_restore(&mut FakeShell::new(&w), &FakeStore(w.clone()), false),
            Err(Error::Incomplete(_))
        ));
        assert!(w.borrow().file.is_some());
    }

    // --- retry of an incomplete restore (a retired guard) ---

    /// A guard (ME) whose restore was incomplete: auto-hide on, original off, windows shown again, file kept.
    fn retired_guard(w: &W) -> Box<Guard<FakeShell, FakeStore>> {
        let mut g = start(w); // file: ME, restore off
        take(w);
        w.borrow_mut().fail_get = true;
        assert!(g.restore().is_err());
        w.borrow_mut().fail_get = false;
        take(w);
        g
    }

    #[test]
    fn a_restore_retry_with_the_file_gone_sends_nothing() {
        // `--restore` finished meanwhile and the user then turned auto-hide on in Settings.
        let w = world(false, 1);
        let mut g = retired_guard(&w);
        w.borrow_mut().file = None;
        w.borrow_mut().autohide = true;
        assert_eq!(
            g.retry_restore().unwrap(),
            RetryOutcome::Skipped(StateClaim::Gone)
        );
        assert!(take(&w).is_empty(), "no GET, no SET, no delete");
        assert!(w.borrow().autohide, "the user's choice stands");
    }

    #[test]
    fn a_restore_retry_with_another_owner_sends_nothing() {
        let w = world(false, 1);
        let mut g = retired_guard(&w);
        w.borrow_mut().autohide = true;
        for text in [
            state::serialize(&StateFile {
                pid: ME.pid + 1,
                pid_created: ME.created,
                restore_autohide: false,
            }),
            state::serialize(&StateFile {
                pid: ME.pid,
                pid_created: ME.created + 1,
                restore_autohide: false,
            }),
        ] {
            w.borrow_mut().file = Some(text.clone());
            assert_eq!(
                g.retry_restore().unwrap(),
                RetryOutcome::Skipped(StateClaim::Other),
                "{text:?}"
            );
            assert!(take(&w).is_empty());
        }
        assert!(w.borrow().autohide);
        assert!(
            w.borrow().file.is_some(),
            "someone else's file is left alone"
        );
    }

    #[test]
    fn a_restore_retry_with_a_junk_file_restores_with_the_value_in_memory_and_keeps_the_file() {
        // Writes are temp file plus rename: junk is corruption, not another owner.
        let w = world(false, 1);
        let mut g = retired_guard(&w);
        w.borrow_mut().autohide = true;
        w.borrow_mut().file = Some("junk".into());
        let RetryOutcome::RestoredFileKept(report) = g.retry_restore().unwrap() else {
            panic!("expected a kept file")
        };
        assert!(report.complete());
        assert!(!w.borrow().autohide, "the value in memory went back");
        assert_eq!(
            w.borrow().file.as_deref(),
            Some("junk"),
            "the file stays for the watchdog"
        );
        let ev = take(&w);
        assert!(ev.contains(&Ev::SetAutohide(false)));
        assert!(!ev.contains(&Ev::StateDelete));
    }

    #[test]
    fn a_restore_retry_with_a_junk_file_that_does_not_complete_is_an_error() {
        let w = world(false, 1);
        let mut g = retired_guard(&w);
        w.borrow_mut().file = Some("junk".into());
        w.borrow_mut().fail_get = true;
        assert!(
            g.retry_restore().is_err(),
            "the caller gives the claim back and retries later"
        );
        assert!(w.borrow().file.is_some());
    }

    #[test]
    fn a_restore_retry_with_our_file_restores_and_deletes_it() {
        let w = world(false, 1);
        let mut g = retired_guard(&w);
        w.borrow_mut().autohide = true; // a failed first attempt left it on
        let RetryOutcome::Restored(report) = g.retry_restore().unwrap() else {
            panic!("expected a restore")
        };
        assert!(report.complete());
        assert!(!w.borrow().autohide);
        assert!(w.borrow().file.is_none());
        assert!(take(&w).contains(&Ev::SetAutohide(false)));
    }

    /// A store whose next `fails` reads error out (a sharing lock); readable at start.
    struct Locked(W, std::cell::Cell<u32>);
    impl StateStore for Locked {
        fn read(&self) -> Result<Option<String>> {
            if self.1.get() > 0 {
                self.1.set(self.1.get() - 1);
                return Err(Error::StateFile("locked".into()));
            }
            FakeStore(self.0.clone()).read()
        }
        fn write(&self, s: &StateFile) -> Result<()> {
            FakeStore(self.0.clone()).write(s)
        }
        fn delete(&self) -> Result<()> {
            FakeStore(self.0.clone()).delete()
        }
    }

    fn locked_guard(w: &W, fails: u32) -> Guard<FakeShell, Locked> {
        let store = Locked(w.clone(), std::cell::Cell::new(0));
        let Ok(Started::Guard(g)) =
            Guard::start(FakeShell::new(w), store, Timings::default(), ME, |_| None)
        else {
            panic!("expected a guard")
        };
        w.borrow_mut().autohide = true; // a failed first attempt left it on
        g.store.1.set(fails);
        take(w);
        *g
    }

    #[test]
    fn a_restore_retry_with_a_brief_read_error_restores_then_deletes_our_file() {
        // The first read fails (antivirus), the read after the restore works: the file is ours and goes.
        let w = world(false, 1);
        let mut g = locked_guard(&w, 1);
        let RetryOutcome::Restored(report) = g.retry_restore().unwrap() else {
            panic!("expected a full restore")
        };
        assert!(report.complete());
        let ev = take(&w);
        assert!(ev.contains(&Ev::SetAutohide(false)));
        assert!(ev.contains(&Ev::StateDelete));
        assert!(
            w.borrow().file.is_none(),
            "no old value left for the watchdog or the next start"
        );
    }

    #[test]
    fn a_restore_retry_with_a_brief_read_error_leaves_a_gone_or_foreign_file() {
        let foreign = state::serialize(&StateFile {
            pid: ME.pid + 1,
            pid_created: ME.created,
            restore_autohide: false,
        });
        for file in [None, Some(foreign)] {
            let w = world(false, 1);
            let mut g = locked_guard(&w, 1);
            w.borrow_mut().file = file.clone();
            assert!(matches!(g.retry_restore(), Ok(RetryOutcome::Restored(_))));
            assert!(!take(&w).contains(&Ev::StateDelete));
            assert_eq!(w.borrow().file, file);
        }
    }

    #[test]
    fn a_restore_retry_that_cannot_read_the_file_twice_is_an_error_and_keeps_it() {
        let w = world(false, 1);
        let mut g = locked_guard(&w, 2);
        assert!(
            g.retry_restore().is_err(),
            "the caller gives the claim back and retries later"
        );
        let ev = take(&w);
        assert!(ev.contains(&Ev::SetAutohide(false)));
        assert!(
            !ev.contains(&Ev::StateDelete),
            "an unreadable file is not deleted blind"
        );
        assert!(w.borrow().file.is_some());
    }

    #[test]
    fn show_hidden_taskbars_shows_windows_and_sends_no_app_bar_message() {
        let w = world(true, 2);
        let mut g = start(&w);
        for x in &mut w.borrow_mut().windows {
            x.visible = false;
        }
        take(&w);
        let report = g.show_hidden_taskbars();
        assert_eq!(report.shown, 2);
        let ev = take(&w);
        assert_eq!(ev, [Ev::Show(0x100), Ev::Show(0x101)]);
        assert!(w.borrow().file.is_some(), "the file stays");
    }

    #[test]
    fn state_claim_tells_gone_ours_and_other_apart() {
        let ours = state::serialize(&StateFile {
            pid: ME.pid,
            pid_created: ME.created,
            restore_autohide: true,
        });
        assert_eq!(state_claim(None, ME), StateClaim::Gone);
        assert_eq!(state_claim(Some(&ours), ME), StateClaim::Ours);
        assert_eq!(
            state_claim(
                Some(&ours),
                Identity {
                    pid: ME.pid,
                    created: ME.created + 1
                }
            ),
            StateClaim::Other
        );
        assert_eq!(state_claim(Some("junk"), ME), StateClaim::Unknown);
    }

    #[test]
    fn end_session_for_a_restart_manager_close_shows_the_windows_first() {
        // close_app: the session goes on, so the hidden taskbar windows come back; the app-bar part runs as at logoff.
        let w = world(true, 2);
        for x in &mut w.borrow_mut().windows {
            x.visible = false;
        }
        put_file(&w, false);
        let r = end_session_job(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            Some(FILE_OWNER),
            false,
            true,
        )
        .unwrap();
        assert_eq!(
            r,
            EndSession::Restored(AppBarRestore {
                target: false,
                confirmed: true
            })
        );
        assert!(w.borrow().windows.iter().all(|x| x.visible));
        let ev = take(&w);
        assert_eq!(count(&ev, |e| matches!(e, Ev::Show(_))), 2);
        assert!(
            pos(&ev, &Ev::Show(0x101)) < pos(&ev, &Ev::GetState),
            "the cheap, non-blocking part comes first"
        );
        assert!(pos(&ev, &Ev::SetAutohide(false)) < pos(&ev, &Ev::StateDelete));

        // A real logoff: windows stay as they are.
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        put_file(&w, false);
        end_session_job(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            Some(FILE_OWNER),
            false,
            false,
        )
        .unwrap();
        assert!(!take(&w).iter().any(|e| matches!(e, Ev::Show(_))));
    }

    /// The identity `put_file` writes.
    const FILE_OWNER: Identity = Identity { pid: 5, created: 7 };

    #[test]
    fn end_session_skips_the_app_bar_part_when_the_file_is_gone_or_another_owners() {
        // A retired guard gave its claim back; the user (or a new instance) changed things since.
        for text in [
            None,
            Some(state::serialize(&StateFile {
                pid: 6,
                pid_created: 7,
                restore_autohide: false,
            })),
            Some(state::serialize(&StateFile {
                pid: 5,
                pid_created: 8,
                restore_autohide: false,
            })),
        ] {
            let w = world(true, 1);
            w.borrow_mut().file = text.clone();
            let r = end_session_job(
                &mut FakeShell::new(&w),
                &FakeStore(w.clone()),
                Some(FILE_OWNER),
                false,
                false,
            )
            .unwrap();
            let claim = if text.is_none() {
                StateClaim::Gone
            } else {
                StateClaim::Other
            };
            assert_eq!(r, EndSession::Skipped(claim), "{text:?}");
            assert!(w.borrow().autohide, "the user's choice stands");
            assert_eq!(w.borrow().file, text, "the other owner's file stays");
            let ev = take(&w);
            assert!(
                !ev.iter()
                    .any(|e| matches!(e, Ev::GetState | Ev::SetAutohide(_) | Ev::StateDelete)),
                "{ev:?}"
            );
        }
    }

    #[test]
    fn end_session_for_a_restart_manager_close_still_shows_the_windows_when_the_file_is_not_ours() {
        let w = world(true, 1);
        w.borrow_mut().windows[0].visible = false;
        let r = end_session_job(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            Some(FILE_OWNER),
            false,
            true,
        )
        .unwrap();
        assert_eq!(r, EndSession::Skipped(StateClaim::Gone));
        assert!(w.borrow().windows[0].visible);
    }

    #[test]
    fn end_session_with_an_unreadable_or_junk_file_restores_and_keeps_the_file() {
        // Junk: corruption, not another owner.
        let w = world(true, 1);
        w.borrow_mut().file = Some("junk".into());
        let r = end_session_job(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            Some(FILE_OWNER),
            false,
            false,
        )
        .unwrap();
        assert_eq!(
            r,
            EndSession::RestoredFileKept(AppBarRestore {
                target: false,
                confirmed: true
            })
        );
        assert!(!w.borrow().autohide);
        assert_eq!(w.borrow().file.as_deref(), Some("junk"));
        assert!(!take(&w).contains(&Ev::StateDelete));

        // No identity to compare with: the file is not ours to delete either.
        let w = world(true, 1);
        put_file(&w, false);
        let r = end_session_job(
            &mut FakeShell::new(&w),
            &FakeStore(w.clone()),
            None,
            false,
            false,
        )
        .unwrap();
        assert!(matches!(r, EndSession::RestoredFileKept(_)));
        assert!(w.borrow().file.is_some());

        // A read error.
        struct Unreadable(W);
        impl StateStore for Unreadable {
            fn read(&self) -> Result<Option<String>> {
                Err(Error::StateFile("locked".into()))
            }
            fn write(&self, s: &StateFile) -> Result<()> {
                FakeStore(self.0.clone()).write(s)
            }
            fn delete(&self) -> Result<()> {
                FakeStore(self.0.clone()).delete()
            }
        }
        let w = world(true, 1);
        put_file(&w, false);
        let r = end_session_job(
            &mut FakeShell::new(&w),
            &Unreadable(w.clone()),
            Some(FILE_OWNER),
            false,
            false,
        )
        .unwrap();
        assert!(matches!(r, EndSession::RestoredFileKept(_)));
        assert!(!w.borrow().autohide);
        assert!(w.borrow().file.is_some());
    }

    // --- FileStore ---

    #[test]
    fn file_store_round_trip_atomic_and_idempotent_delete() {
        let dir = std::env::temp_dir().join(format!("dbb-taskbar-test-{}", std::process::id()));
        let store = FileStore::new(dir.join("sub").join("taskbar-state.txt"));
        assert_eq!(store.read().unwrap(), None);
        let a = StateFile {
            pid: 1,
            pid_created: 2,
            restore_autohide: true,
        };
        store.write(&a).unwrap();
        store
            .write(&StateFile {
                restore_autohide: false,
                ..a
            })
            .unwrap(); // replaces
        assert!(
            !state::parse(&store.read().unwrap().unwrap())
                .unwrap()
                .restore_autohide
        );
        assert!(!store.path().with_extension("txt.tmp").exists());
        store.delete().unwrap();
        store.delete().unwrap();
        assert_eq!(store.read().unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
