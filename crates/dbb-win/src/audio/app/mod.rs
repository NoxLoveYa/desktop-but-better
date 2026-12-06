//! The volume of the app behind a media session, for the media popover: the audio sessions of its processes
//! (`IAudioSessionManager2`, `ISimpleAudioVolume`), or the master volume of the default output device when the app has
//! none (the level then says `Scope::System`).
//!
//! # Only while the popover is open
//!
//! Nothing runs until [`start`] and nothing is registered after [`stop`]: the popover starts it when it opens and stops it
//! when it closes (or a pinned one goes off the screen). While it runs, one worker thread (`audio-app`, MTA) blocks on a
//! channel. Its wake-ups are COM callbacks that only send a job: a session was created or ended on the default device, the
//! default device changed, `OnSimpleVolumeChanged` of a watched session, or the master volume changed (the fallback). It
//! reads the level, keeps it for [`state`] and calls `notify` when it differs from the last one published. No polling.
//!
//! Which sessions belong to the app is `pick::matches`: by pid, by the process's AUMID, by the image path of the app's
//! window, or by the file name when the AUMID is an image name. A browser has several processes; the sessions of all of
//! them are set together and the loudest is shown (`pick::combine`).
//!
//! [`set_volume`] and [`set_muted`] update the shared level at once and ask the worker to apply it; until it has applied
//! every such job a read of the system must not overwrite them (the pattern of the top bar's [`super`] service). Our own
//! calls carry [`EVENT_CONTEXT`], so their echo is not taken as a change from outside.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard};

use windows::core::GUID;

mod events;
mod pick;
mod worker;

pub use pick::{combine, level_of, matches, Level, Process, Reading, Scope, Target};

use worker::worker;

/// The id of our own volume and mute changes.
const EVENT_CONTEXT: GUID = GUID::from_u128(0x2b7d_41c8_9e03_4a6f_b5d1_70c8_3e92_a4f6);

enum Job {
    /// The media session shown is another app.
    Target(Target),
    /// Scan the sessions again; `device`: the default device may have changed, bind again first.
    Rescan {
        device: bool,
    },
    /// A watched session or the master volume changed: read the level again.
    Changed,
    /// `Scope`: the one the UI saw when it asked. The worker applies a job only to that target.
    SetVolume(f32, Scope),
    SetMuted(bool, Scope),
    Stop,
}

struct Service {
    jobs: Sender<Job>,
    /// The worker sends one `()` when it is done; a disconnected channel means the same.
    done: Receiver<()>,
}

/// The level the UI sees, and how many set jobs the worker has not applied yet.
#[derive(Default)]
struct Shared {
    level: Option<Level>,
    pending: u32,
}

impl Shared {
    /// What the worker read. The volume and mute stay as they are while a set job is pending. `true` when it changed.
    fn publish(&mut self, read: Option<Level>) -> bool {
        let mut next = read;
        if self.pending > 0 {
            if let (Some(n), Some(held)) = (next.as_mut(), self.level) {
                n.volume = held.volume;
                n.muted = held.muted;
            }
        }
        let changed = next != self.level;
        self.level = next;
        changed
    }

    /// `false` when there is nothing to set (no level yet).
    fn volume_set(&mut self, volume: f32) -> bool {
        let Some(level) = self.level.as_mut() else {
            return false;
        };
        level.volume = volume;
        if volume > 0.0 {
            level.muted = false;
        }
        self.pending += 1;
        true
    }

    fn muted_set(&mut self, muted: bool) -> bool {
        let Some(level) = self.level.as_mut() else {
            return false;
        };
        level.muted = muted;
        self.pending += 1;
        true
    }

    fn applied(&mut self, n: u32) {
        self.pending = self.pending.saturating_sub(n);
    }
}

/// Lock order: `SERVICE`, then `SHARED`.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static SHARED: Mutex<Shared> = Mutex::new(Shared {
    level: None,
    pending: 0,
});
/// Which worker is the current one: [`start`] and [`stop`] move it on; a worker publishes only while its own is current.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The level as the worker last read it (with the changes of [`set_volume`] and [`set_muted`] applied). `None`: not read
/// yet, or no session and no output device.
pub fn state() -> Option<Level> {
    lock(&SHARED).level
}

/// `true` while the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Starts the worker for `target` (the popover is open). Runs already: it is pointed at `target` instead. `notify` is
/// called from the worker thread each time [`state`] changed: keep it short (a posted message).
pub fn start(target: Target, notify: impl Fn() + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if let Some(s) = service.as_ref() {
        if matches!(s.done.try_recv(), Err(TryRecvError::Empty)) {
            let _ = s.jobs.send(Job::Target(target));
            // The old app's level is not the new one's: nothing is shown until the worker has read it (it publishes the
            // change). A set job still pending finds no level to hold, so it keeps nothing of the old app either.
            lock(&SHARED).level = None;
            return Ok(());
        }
        let _ = s.jobs.send(Job::Stop);
        *service = None;
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&SHARED) = Shared::default();
    let (jobs, queue) = channel();
    let (finished, done) = channel();
    let events = jobs.clone();
    std::thread::Builder::new()
        .name("audio-app".into())
        .spawn(move || {
            worker(queue, events, generation, target, Box::new(notify));
            let _ = finished.send(());
        })
        .map_err(|e| format!("audio app worker: {e}"))?;
    *service = Some(Service { jobs, done });
    Ok(())
}

/// Stops the worker (it unregisters every callback on its own) and forgets the level. Does not wait; what the worker does
/// after this call is not published. Harmless when it does not run.
pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let service = lock(&SERVICE).take();
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
    }
    *lock(&SHARED) = Shared::default();
}

/// Sends a set job aimed at the scope of the level the UI sees now, and counts it as pending, both before the worker can
/// see either.
fn submit(job: impl FnOnce(Scope) -> Job, change: impl FnOnce(&mut Shared) -> bool) {
    let service = lock(&SERVICE);
    let Some(s) = service.as_ref() else { return };
    let mut shared = lock(&SHARED);
    if !change(&mut shared) {
        return;
    }
    let Some(level) = shared.level else { return };
    if s.jobs.send(job(level.scope)).is_err() {
        shared.applied(1);
    }
}

/// Sets the volume of the app's sessions (or of the output device, `Scope::System`), 0.0 to 1.0. Raising it above 0 also
/// unmutes. No effect while the worker does not run.
pub fn set_volume(volume: f32) {
    if !volume.is_finite() {
        return;
    }
    let volume = volume.clamp(0.0, 1.0);
    submit(
        |scope| Job::SetVolume(volume, scope),
        |s| s.volume_set(volume),
    );
}

/// Mutes or unmutes the app's sessions (or the output device). No effect while the worker does not run.
pub fn set_muted(muted: bool) {
    submit(|scope| Job::SetMuted(muted, scope), |s| s.muted_set(muted));
}

#[cfg(test)]
mod tests;
