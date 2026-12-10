//! The worker thread of the microphone: the loop that applies jobs and publishes the state. The Core Audio objects it
//! owns are in `engine`.

mod engine;
mod plan;
mod sessions;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use self::engine::Core;
use super::{ignore_list, lock, Job, MicState, GENERATION, SHARED, WANT_LEVEL};
use crate::audio::{service, SWITCH_ENABLED};

/// A set-volume job with the ones queued right behind it taken in: the last value wins. Returns it and how many jobs
/// it stands for. The first job of another kind stays in `next`.
fn coalesce(queue: &Receiver<Job>, mut volume: f32, next: &mut Option<Job>) -> (f32, u32) {
    let mut jobs = 1;
    loop {
        match queue.try_recv() {
            Ok(Job::SetVolume(v)) => {
                volume = v;
                jobs += 1;
            }
            Ok(other) => {
                *next = Some(other);
                break;
            }
            Err(_) => break,
        }
    }
    (volume, jobs)
}

/// The `Changed` jobs queued right behind a `Changed` job, taken in: one read after the job covers them all (an app's AGC
/// sends bursts). Returns how many it took. The first job of another kind stays in `next`.
pub(super) fn drain_changed(queue: &Receiver<Job>, next: &mut Option<Job>) -> u32 {
    let mut taken = 0;
    loop {
        match queue.try_recv() {
            Ok(Job::Changed) => taken += 1,
            Ok(other) => {
                *next = Some(other);
                break;
            }
            Err(_) => break,
        }
    }
    taken
}

/// The worker's ends of the service: its queue, its generation and the UI's `notify`.
struct Link {
    queue: Receiver<Job>,
    /// For the objects the worker builds again on `Job::Rebuild`.
    jobs: Sender<Job>,
    generation: u64,
    notify: Box<dyn Fn() + Send>,
}

impl Link {
    fn current(&self) -> bool {
        GENERATION.load(Ordering::SeqCst) == self.generation
    }

    /// The worker applied `n` set jobs. A newer worker has its own count: an old one must not touch it.
    fn applied(&self, n: u32) {
        let mut shared = lock(&SHARED);
        if self.current() {
            shared.applied(n);
        }
    }

    /// The next job: the one kept in `queued`, else the next in the queue. Blocks until a callback or the UI sends a job:
    /// no timer, no polling. Only while a switch is pending (`wait`) it gives up after that long with `Job::Expire`.
    /// `None`: the queue is closed.
    fn next(&self, queued: &mut Option<Job>, wait: Option<Duration>) -> Option<Job> {
        if let Some(job) = queued.take() {
            return Some(job);
        }
        match wait {
            None => self.queue.recv().ok(),
            Some(d) => match self.queue.recv_timeout(d) {
                Ok(job) => Some(job),
                Err(RecvTimeoutError::Timeout) => Some(Job::Expire),
                Err(RecvTimeoutError::Disconnected) => None,
            },
        }
    }
}

/// The loop's state.
struct Run<'a> {
    link: &'a Link,
    /// `None` while the audio service is down and the objects could not be built again.
    core: Option<Core>,
    published: MicState,
    /// A job taken from the queue and not applied yet.
    queued: Option<Job>,
    /// A service error already caused a rebuild and nothing was available since.
    retried: bool,
}

impl Run<'_> {
    fn run(&mut self) {
        self.queued = Some(Job::Rescan { devices: true });
        while self.link.current() {
            let now = Instant::now();
            if let Some(core) = self.core.as_mut() {
                core.expire(now);
            }
            let wait = self.core.as_ref().and_then(|c| c.wait(now));
            let Some(job) = self.link.next(&mut self.queued, wait) else {
                break;
            };
            if !self.apply(job) {
                break;
            }
            let state = self.read();
            if state.available {
                self.retried = false;
            }
            if !self.publish(state) {
                break;
            }
        }
    }

    /// Applies a job. `false`: stop.
    fn apply(&mut self, job: Job) -> bool {
        match job {
            Job::Stop => return false,
            Job::Rebuild => return self.rebuild(),
            Job::SetVolume(_) | Job::SetMuted(_) | Job::ToggleMuted if self.core.is_none() => {
                self.link.applied(1)
            }
            _ if self.core.is_none() => {}
            Job::SetVolume(v) => {
                let (v, n) = coalesce(&self.link.queue, v, &mut self.queued);
                if let Some(core) = self.core.as_mut() {
                    core.set_volume(v);
                }
                self.link.applied(n);
            }
            job => self.apply_to_core(job),
        }
        true
    }

    /// The jobs that need the objects (and the one that is not a set-volume job).
    fn apply_to_core(&mut self, job: Job) {
        let Some(core) = self.core.as_mut() else {
            return;
        };
        match job {
            Job::Rescan { devices } => core.rescan(devices),
            Job::DeviceEvent(id) => {
                if core.is_capture(&id) {
                    core.rescan(true);
                }
            }
            Job::Disconnected(key) => core.session_disconnected(&key),
            Job::SetMuted(m) => {
                core.set_muted(m);
                self.link.applied(1);
            }
            Job::ToggleMuted => {
                core.toggle_muted();
                self.link.applied(1);
            }
            Job::SetDefault { id } => core.switch(&id),
            Job::Switching(on) => core.set_switching(on),
            Job::DefaultChanged(id) => {
                core.default_changed(id.as_deref());
                core.rescan(true);
            }
            // Read and published after every job: the level, the mute, the sessions, the switch status. The `Changed`
            // jobs behind this one need no read of their own.
            Job::Changed => {
                drain_changed(&self.link.queue, &mut self.queued);
            }
            Job::Expire => {}
            Job::SetVolume(_) | Job::Rebuild | Job::Stop => {}
        }
    }

    /// Drops every Core Audio object, publishes "not available" and builds them again. `false`: this worker is not
    /// current any more.
    fn rebuild(&mut self) -> bool {
        self.core = None;
        if !self.publish(MicState::default()) {
            return false;
        }
        match Core::new(
            self.link.jobs.clone(),
            SWITCH_ENABLED.load(Ordering::SeqCst),
        ) {
            Ok(mut core) => {
                core.rescan(true);
                self.core = Some(core);
            }
            Err(e) => log::warn!(
                "audio mic: cannot build Core Audio again: {e}; waiting for the audio service"
            ),
        }
        true
    }

    /// Reads the state after a job. A call that failed because the audio service is gone asks for one rebuild.
    fn read(&mut self) -> MicState {
        let Some(core) = self.core.as_mut() else {
            return MicState::default();
        };
        let state = core.read(&ignore_list());
        if core.take_service_error() && !self.retried && self.queued.is_none() {
            self.retried = true;
            self.queued = Some(Job::Rebuild);
        }
        state
    }

    /// Hands the state to the UI's shared copy and calls `notify` when the result differs from the last one published.
    /// `false`: this worker is not current any more.
    fn publish(&mut self, state: MicState) -> bool {
        let changed = {
            let mut shared = lock(&SHARED);
            // Checked under the lock: `stop` moves the generation on before it clears the state.
            if !self.link.current() {
                return false;
            }
            shared.publish(state, WANT_LEVEL.load(Ordering::SeqCst));
            shared.state != self.published && {
                self.published = shared.state.clone();
                true
            }
        };
        if changed {
            (self.link.notify)();
        }
        true
    }
}

pub(super) fn worker(
    queue: Receiver<Job>,
    jobs: Sender<Job>,
    generation: u64,
    notify: Box<dyn Fn() + Send>,
) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let rebuild = jobs.clone();
    let watch = service::watch(move || {
        let _ = rebuild.send(Job::Rebuild);
    });
    let link = Link {
        queue,
        jobs,
        generation,
        notify,
    };
    match Core::new(link.jobs.clone(), SWITCH_ENABLED.load(Ordering::SeqCst)) {
        Ok(core) => Run {
            link: &link,
            core: Some(core),
            published: MicState::default(),
            queued: None,
            retried: false,
        }
        .run(),
        Err(e) => log::warn!("audio mic: no Core Audio: {e}; the microphone item stays hidden"),
    }
    drop(watch);
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}
