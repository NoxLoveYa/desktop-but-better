//! The display control worker (`docs/display-item.md` 7.3): runs the jobs that may take seconds (`SDC_VALIDATE` for the
//! four modes, a topology apply and its revert, an HDR write) and keeps the configuration a revert needs.
//!
//! It follows `dbb_win::network`: a `Job` channel, a generation counter (`stop` never waits, so a hung mode-set call can
//! neither block the UI nor publish late), the results behind a mutex ([`take`]) and a `notify` that only posts a
//! message. It is MTA and runs the laptop panel's jobs too (`Read`, `Write`, `Watch`: `super::panel`). It ends on its own
//! 5 s after its last job, unless it holds a saved configuration or the panel's event query runs (`Job::Watch(true)`
//! until `Job::Watch(false)`). The next [`send`] starts it again.
//!
//! The saved configuration stays until the app answers: `Job::Keep` drops it, `Job::Revert` uses it. The app's 15 s
//! timer runs from the `Applied` outcome, so the worker counts its own limit ([`SAVED_KEPT`], a safety net for a lost
//! answer) from the moment the mode set returned, never from before it: a mode set may take seconds.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::{
    Foundation::ERROR_NOT_FOUND,
    System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
};

use super::panel::Holder;
use super::{apply, revert, validate_all, Modes, Saved, Win32Error};
use crate::display::{hdr, Job, Notify, TargetId, Topology};

/// How long an idle worker lives.
const IDLE: Duration = Duration::from_secs(5);
/// How long a worker that holds the panel's event query blocks for a job: the popover that wants the events is open, so
/// the worker stays (the app's `Job::Watch(false)` ends the wait for it). Not a poll: it only bounds one block.
const WATCHING: Duration = Duration::from_secs(3600);
/// How long a saved configuration is kept at most, counted from the end of the mode set. The app answers long before
/// (`Job::Keep` or `Job::Revert`, 15 s); this only frees it when no answer ever comes.
const SAVED_KEPT: Duration = Duration::from_secs(60);

/// What a job produced; [`take`] hands them to the UI in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// `Job::Validate`: which modes the system accepts.
    Validated(Modes),
    /// `Job::Topology`: `Ok` means the new mode is on and the old configuration is saved for `Job::Revert`.
    Applied {
        mode: Topology,
        result: Result<(), Win32Error>,
    },
    /// `Job::Revert`: an error when nothing was saved (kept, reverted or expired already) or both restores failed.
    Reverted(Result<(), Win32Error>),
    /// `Job::Hdr`.
    Hdr {
        target: TargetId,
        on: bool,
        result: Result<(), Win32Error>,
    },
}

/// The system calls of the worker, so the job logic can be tested without touching a screen.
pub(super) trait Ccd {
    fn validate_all(&mut self) -> Modes;
    fn apply(&mut self, mode: Topology) -> Result<Saved, Win32Error>;
    fn revert(&mut self, saved: &Saved) -> Result<(), Win32Error>;
    fn hdr_write(&mut self, target: TargetId, on: bool) -> Result<(), Win32Error>;
    /// Runs `Read`, `Write` or `Watch` on the laptop panel. `true` while its event query runs.
    fn panel(&mut self, job: Job) -> bool;
    /// The time now; read after a mode set returns, which stamps the saved configuration.
    fn now(&mut self) -> Instant;
}

struct System {
    panel: Holder,
}

impl Ccd for System {
    fn panel(&mut self, job: Job) -> bool {
        self.panel.run(job)
    }
    fn validate_all(&mut self) -> Modes {
        validate_all()
    }
    fn apply(&mut self, mode: Topology) -> Result<Saved, Win32Error> {
        apply(mode)
    }
    fn revert(&mut self, saved: &Saved) -> Result<(), Win32Error> {
        revert(saved)
    }
    fn hdr_write(&mut self, target: TargetId, on: bool) -> Result<(), Win32Error> {
        hdr::hdr_write(target, on)
    }
    fn now(&mut self) -> Instant {
        Instant::now()
    }
}

/// The worker's state: the configuration `Job::Topology` saved, and when its mode set returned; whether the panel's
/// event query runs.
#[derive(Default)]
pub(super) struct Core {
    saved: Option<(Saved, Instant)>,
    watching: bool,
}

impl Core {
    /// Runs one job. The CCD jobs return their outcome; the panel jobs (`Read`, `Write`, `Watch`) publish through the
    /// panel itself and return `None`, as do `Keep` and `Stop`.
    pub(super) fn handle(&mut self, job: Job, system: &mut impl Ccd) -> Option<Outcome> {
        match job {
            Job::Validate => Some(Outcome::Validated(system.validate_all())),
            Job::Topology(mode) => {
                let result = system.apply(mode).map(|saved| {
                    // After the call: it may have taken seconds, and the app's timer starts at its outcome.
                    self.saved = Some((saved, system.now()));
                });
                if let Err(e) = result {
                    log::warn!("display: switching to {mode:?} failed: {e}");
                }
                Some(Outcome::Applied { mode, result })
            }
            Job::Revert => {
                let result = match self.saved.take() {
                    Some((saved, _)) => system.revert(&saved),
                    None => Err(Win32Error(ERROR_NOT_FOUND.0)),
                };
                if let Err(e) = result {
                    log::warn!("display: revert failed: {e}");
                }
                Some(Outcome::Reverted(result))
            }
            Job::Keep => {
                self.saved = None;
                None
            }
            Job::Hdr { target, on } => Some(Outcome::Hdr {
                target,
                on,
                result: system.hdr_write(target, on),
            }),
            Job::Read | Job::Write | Job::Watch(_) => {
                self.watching = system.panel(job);
                None
            }
            Job::Stop => None,
        }
    }

    /// How long to block for the next job: until the saved configuration expires, else a long time while the panel's
    /// event query runs, else the idle time.
    pub(super) fn wait(&self, now: Instant) -> Duration {
        match &self.saved {
            Some((_, at)) => (*at + SAVED_KEPT).saturating_duration_since(now),
            None if self.watching => WATCHING,
            None => IDLE,
        }
    }

    /// Drops the saved configuration when it is older than [`SAVED_KEPT`].
    pub(super) fn expire(&mut self, now: Instant) {
        if self
            .saved
            .as_ref()
            .is_some_and(|(_, at)| now.duration_since(*at) >= SAVED_KEPT)
        {
            self.saved = None;
        }
    }

    #[cfg(test)]
    pub(super) fn holds_saved(&self) -> bool {
        self.saved.is_some()
    }

    /// The worker may not leave: a saved configuration waits for its revert, or the popover watches the panel.
    pub(super) fn busy(&self) -> bool {
        self.saved.is_some() || self.watching
    }
}

// --- the service --------------------------------------------------------------------------------------------------

static SERVICE: Mutex<Option<Sender<Job>>> = Mutex::new(None);
static OUTCOMES: Mutex<VecDeque<Outcome>> = Mutex::new(VecDeque::new());
static NOTIFY: Mutex<Option<Notify>> = Mutex::new(None);
/// Counts starts and stops: a worker publishes only while the number is the one it started with.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts the worker (nothing happens when it runs already) and remembers `notify` for the restarts after an idle
/// exit. `notify` is called from the worker thread after each outcome: keep it short (a posted message).
pub fn start(notify: impl Fn() + Send + Sync + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let notify: Notify = Arc::new(notify);
    *lock(&NOTIFY) = Some(notify.clone());
    *service = Some(spawn(notify)?);
    Ok(())
}

fn spawn(notify: Notify) -> Result<Sender<Job>, String> {
    let (jobs, queue) = channel();
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::Builder::new()
        .name("display".into())
        .spawn(move || worker(generation, queue, notify))
        .map_err(|e| format!("display worker: {e}"))?;
    Ok(jobs)
}

/// Stops the worker and forgets its outcomes and its saved configuration. Does not wait for it: it leaves on its own
/// (and publishes nothing any more); a hung call must not hold the UI thread. Harmless when it does not run.
pub fn stop() {
    let service = lock(&SERVICE).take();
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Some(jobs) = service {
        let _ = jobs.send(Job::Stop);
    }
    *lock(&NOTIFY) = None;
    lock(&OUTCOMES).clear();
}

/// Sends a job; the worker is started again when it left after its idle time. `false` after [`stop`] or before
/// [`start`], or when no thread could be made. Jobs the worker does not handle (the WMI jobs) are dropped by it.
pub fn send(job: Job) -> bool {
    let mut service = lock(&SERVICE);
    if service.as_ref().is_some_and(|jobs| jobs.send(job).is_ok()) {
        return true;
    }
    // The worker left (or never ran): start it again, with the `notify` of `start`.
    let Some(notify) = lock(&NOTIFY).clone() else {
        return false;
    };
    match spawn(notify) {
        Ok(jobs) => {
            let sent = jobs.send(job).is_ok();
            *service = Some(jobs);
            sent
        }
        Err(e) => {
            log::warn!("display: {e}");
            false
        }
    }
}

/// The outcomes since the last call, oldest first.
pub fn take() -> Vec<Outcome> {
    lock(&OUTCOMES).drain(..).collect()
}

/// Stores an outcome for the worker of `generation` and tells the UI; `false` when the worker was stopped meanwhile.
fn publish(generation: u64, outcome: Outcome, notify: &Notify) -> bool {
    {
        let mut outcomes = lock(&OUTCOMES);
        if GENERATION.load(Ordering::Acquire) != generation {
            return false;
        }
        outcomes.push_back(outcome);
    }
    notify();
    true
}

/// The next job, `None` when the worker leaves: the idle time passed with nothing saved, or the channel is gone. The
/// last check and the removal from [`SERVICE`] are under its lock, so a job sent meanwhile is not lost: [`send`] either
/// reached this queue first or finds no worker and starts one.
fn next_job(generation: u64, queue: &Receiver<Job>, core: &mut Core) -> Option<Job> {
    loop {
        match queue.recv_timeout(core.wait(Instant::now())) {
            Ok(job) => return Some(job),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {
                core.expire(Instant::now());
                if core.busy() {
                    continue;
                }
                let mut service = lock(&SERVICE);
                if let Ok(job) = queue.try_recv() {
                    return Some(job);
                }
                if GENERATION.load(Ordering::Acquire) == generation {
                    *service = None;
                }
                return None;
            }
        }
    }
}

/// The `notify` of the panel: silent once the worker was stopped, as its outcomes are.
fn publisher(generation: u64, notify: &Notify) -> Notify {
    let notify = Arc::clone(notify);
    Arc::new(move || {
        if GENERATION.load(Ordering::Acquire) == generation {
            notify();
        }
    })
}

fn worker(generation: u64, queue: Receiver<Job>, notify: Notify) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut core = Core::default();
    let mut system = System {
        panel: Holder::new(publisher(generation, &notify)),
    };
    while let Some(job) = next_job(generation, &queue, &mut core) {
        if job == Job::Stop {
            break;
        }
        if let Some(outcome) = core.handle(job, &mut system) {
            if !publish(generation, outcome, &notify) {
                break;
            }
        }
    }
    // The panel (and its event query) goes before COM does.
    drop(system);
    if com {
        // SAFETY: balances the successful `CoInitializeEx`.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests;
