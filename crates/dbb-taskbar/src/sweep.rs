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
mod tests;
