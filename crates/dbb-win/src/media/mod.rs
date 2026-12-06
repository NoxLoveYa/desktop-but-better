//! What is playing, for the top bar's media item and popover (`docs/media-player.md` 4): the system's media sessions
//! (`Windows.Media.Control`, "GSMTC": the list the Windows media flyout and the hardware keys use), their title,
//! artist, album, cover, status, controls and, while the popover is open, their timeline; and the calls that control them.
//!
//! # No polling
//!
//! One worker thread (`dbb-media`, MTA) owns the manager, the sessions and every event token, and blocks on a channel.
//! The WinRT event handlers only send a job. Every call that can take time (the manager request, properties,
//! thumbnails, decoding, commands) is async and comes back as a job, so a player that hangs holds up its own session
//! only. `GetSessions`, `GetPlaybackInfo` and `GetTimelineProperties` are synchronous calls to the media broker: they
//! are expected to answer at once, and a broker that hangs would hold the worker [U]. The worker merges a burst of
//! jobs (the latest per kind and session), reads what changed, and calls the `notify` function given to [`start`]
//! **only when the published [`State`] differs** from the last one (a repeated event changes nothing the UI shows).
//! One properties request and one cover chain run per session at a time; events that come meanwhile ask for one more
//! run when it ends. Nothing runs while nothing changes; the one timer is armed only after the media service went
//! away, to ask for it again (after 5 s, then after longer waits up to 60 s while it stays away).
//!
//! The UI calls [`state`], [`command`], [`set_shown`], [`set_timeline_wanted`], [`set_cover_px`] and [`refresh`]; all
//! return at once. Which session is the *shown* one is the UI's rule (`docs/media-player.md` 3); the worker only needs
//! to be told ([`set_shown`]) to give that session the timeline events and the large cover.
//!
//! [`stop`] does not wait for the worker: each worker has a generation and publishes only while it is the current one.

mod command;
mod cover;
mod cover_load;
mod flight;
mod jobs;
mod manager;
mod rebind;
mod session;
mod state;
mod worker;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard};

pub use cover::{cover_height, Cover, Image, MAX_BYTES, MAX_PIXELS};
pub use session::filetime_now;
pub use state::{now_ms, Command, Controls, Repeat, Session, State, Status, Timeline};

use jobs::Job;
use state::replace_if_changed;

struct Service {
    jobs: Sender<Job>,
    /// The worker sends one `()` when it is done; a disconnected channel means the same.
    done: Receiver<()>,
}

/// Lock order: `SERVICE`, then `STATE`.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static STATE: Mutex<State> = Mutex::new(State {
    available: false,
    sessions: Vec::new(),
    system_current: None,
});
/// Which worker is the current one: [`start`] and [`stop`] move it on; a worker publishes only while its own is current.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state as the worker last published it (a clone; covers are shared).
pub fn state() -> State {
    lock(&STATE).clone()
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Starts the worker (nothing happens when it runs already; one that ended is started again). `notify` is called from
/// the worker thread each time [`state`] changed: keep it short (a posted message).
pub fn start(notify: impl Fn() + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if let Some(s) = service.as_ref() {
        if matches!(s.done.try_recv(), Err(TryRecvError::Empty)) {
            return Ok(());
        }
        let _ = s.jobs.send(Job::Stop);
        *service = None;
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&STATE) = State::default();
    let (jobs, queue) = channel();
    let (finished, done) = channel();
    let events = jobs.clone();
    std::thread::Builder::new()
        .name("dbb-media".into())
        .spawn(move || {
            let current = move || GENERATION.load(Ordering::SeqCst) == generation;
            let publish = move |next: State| {
                let changed = {
                    let mut slot = lock(&STATE);
                    // Checked under the lock: `stop` moves the generation on before it clears the state.
                    if !current() {
                        return false;
                    }
                    replace_if_changed(&mut slot, next)
                };
                if changed {
                    notify();
                }
                true
            };
            worker::run(queue, events, current, publish);
            let _ = finished.send(());
        })
        .map_err(|e| format!("media worker: {e}"))?;
    *service = Some(Service { jobs, done });
    Ok(())
}

/// Stops the worker and forgets the state. Does not wait: the worker releases its objects on its own, and what it does
/// after this call is not published. Harmless when it does not run.
pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let service = lock(&SERVICE).take();
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
    }
    *lock(&STATE) = State::default();
}

/// Sends a job; no effect while the worker does not run.
fn send(job: Job) {
    if let Some(s) = lock(&SERVICE).as_ref() {
        let _ = s.jobs.send(job);
    }
}

/// Runs `command` on session `id`. The answer is the session's next event (nothing is flipped in advance).
pub fn command(id: u64, command: Command) {
    send(Job::Command { id, command });
}

/// The session the UI shows. It gets the timeline events (while [`set_timeline_wanted`]) and the large cover (while
/// [`set_cover_px`] gives a size for it).
pub fn set_shown(id: Option<u64>) {
    send(Job::Shown(id));
}

/// Whether the shown session's timeline is wanted: `true` while the popover is open or pinned and visible. While it is
/// `false` no timeline event wakes the worker and [`Session::timeline`] is `None`.
pub fn set_timeline_wanted(wanted: bool) {
    send(Job::TimelineWanted(wanted));
}

/// The box sizes, in physical pixels, covers are decoded in: `small` for every session (the bar and the popover's
/// rows), `big` for the shown session (the popover's large cover; `None` while the popover is closed). `None` for both:
/// no cover is read.
pub fn set_cover_px(small: Option<u32>, big: Option<u32>) {
    send(Job::CoverPx {
        small: small.map(|p| p.clamp(1, 4096)),
        big: big.map(|p| p.clamp(1, 4096)),
    });
}

/// The explorer restarted or the session was unlocked: asks for the manager again when there is none, reads every
/// session again when there is.
pub fn refresh() {
    send(Job::Refresh);
}

#[cfg(test)]
mod tests;
