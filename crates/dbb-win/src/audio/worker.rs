//! The worker thread: the loop that applies jobs and publishes the state. The Core Audio objects it owns are in `engine`.

mod engine;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use self::engine::Core;
use super::service;
use super::{lock, Job, State, GENERATION, STATE, SWITCH_ENABLED};

/// A set-volume job with the ones queued right behind it taken in: the last value wins. Returns it and how many jobs
/// it stands for. The first job of another kind stays in `next`.
pub(super) fn coalesce(
    queue: &Receiver<Job>,
    mut volume: f32,
    next: &mut Option<Job>,
) -> (f32, u32) {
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

/// What a job asks of the state read that follows it.
#[derive(Default)]
struct Read {
    /// List the devices again (and follow the default device).
    devices: bool,
    /// The system's own report of the level: newer than a read that may have raced with it.
    level: Option<(f32, bool)>,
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
        let mut shared = lock(&STATE);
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
    published: State,
    /// A job taken from the queue and not applied yet.
    queued: Option<Job>,
    /// A service error already caused a rebuild and nothing was available since.
    retried: bool,
}

impl Run<'_> {
    fn run(&mut self) {
        self.queued = Some(Job::Refresh { devices: true });
        while self.link.current() {
            let now = Instant::now();
            if let Some(core) = self.core.as_mut() {
                core.expire(now);
            }
            let wait = self.core.as_ref().and_then(|c| c.wait(now));
            let Some(job) = self.link.next(&mut self.queued, wait) else {
                break;
            };
            let Some(read) = self.apply(job) else { break };
            let state = self.read(read);
            if state.available {
                self.retried = false;
            }
            if !self.publish(state) {
                break;
            }
        }
    }

    /// Applies a job. `None`: stop. Otherwise what the read after it must do.
    fn apply(&mut self, job: Job) -> Option<Read> {
        let mut read = Read::default();
        match job {
            Job::Stop => return None,
            Job::Rebuild => {
                if !self.rebuild() {
                    return None;
                }
                read.devices = true;
            }
            Job::SetVolume(_) | Job::SetMuted(_) if self.core.is_none() => self.link.applied(1),
            _ if self.core.is_none() => {}
            Job::Refresh { devices } => read.devices = devices,
            Job::DeviceEvent(id) => {
                read.devices = self.core.as_ref().is_some_and(|c| c.is_render(&id));
            }
            Job::Level { volume, muted } => read.level = Some((volume.clamp(0.0, 1.0), muted)),
            Job::SetVolume(v) => {
                let (v, n) = coalesce(&self.link.queue, v, &mut self.queued);
                if let Some(core) = self.core.as_mut() {
                    core.set_volume(v);
                }
                self.link.applied(n);
            }
            Job::SetMuted(m) => {
                if let Some(core) = self.core.as_mut() {
                    core.set_muted(m);
                }
                self.link.applied(1);
            }
            Job::SetDefault { id } => {
                if let Some(core) = self.core.as_mut() {
                    core.switch(&id);
                }
            }
            Job::Switching(on) => {
                if let Some(core) = self.core.as_mut() {
                    core.set_switching(on);
                }
            }
            Job::DefaultChanged(id) => {
                if let Some(core) = self.core.as_mut() {
                    core.default_changed(id.as_deref());
                }
                read.devices = true;
            }
            Job::Expire => read.devices = true,
        }
        Some(read)
    }

    /// Drops every Core Audio object, publishes "not available" and builds them again. `false`: this worker is not
    /// current any more.
    fn rebuild(&mut self) -> bool {
        self.core = None;
        if !self.publish(State::default()) {
            return false;
        }
        match Core::new(
            self.link.jobs.clone(),
            SWITCH_ENABLED.load(Ordering::SeqCst),
        ) {
            Ok(core) => self.core = Some(core),
            Err(e) => log::warn!(
                "audio: cannot build Core Audio again: {e}; waiting for the audio service"
            ),
        }
        true
    }

    /// Reads the state after a job. A call that failed because the audio service is gone asks for one rebuild.
    fn read(&mut self, read: Read) -> State {
        let Some(core) = self.core.as_mut() else {
            return State::default();
        };
        let mut state = core.read(read.devices);
        if let (Some((volume, muted)), true) = (read.level, state.available) {
            state.volume = volume;
            state.muted = muted;
        }
        if core.take_service_error() && !self.retried && self.queued.is_none() {
            self.retried = true;
            self.queued = Some(Job::Rebuild);
        }
        state
    }

    /// Hands the state to the UI's shared copy and calls `notify` when the result differs from the last one published.
    /// `false`: this worker is not current any more.
    fn publish(&mut self, state: State) -> bool {
        let changed = {
            let mut shared = lock(&STATE);
            // Checked under the lock: `stop` moves the generation on before it clears the state.
            if !self.link.current() {
                return false;
            }
            shared.publish(state);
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
            published: State::default(),
            queued: None,
            retried: false,
        }
        .run(),
        Err(e) => log::warn!("audio: no Core Audio: {e}; the volume item stays hidden"),
    }
    drop(watch);
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}
