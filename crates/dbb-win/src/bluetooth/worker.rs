//! The worker: the system behind the `Backend` trait, and the loop that applies jobs, reads and publishes.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Instant;

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::audio;
use super::battery::{gatt_level, BatteryWatch};
use super::devices::Watch;
use super::model::{Detail, Model, Probe, Timing};
use super::radio::{request_access, Arrivals, RadioLink};
use super::state::{Access, RadioState, State};
use super::{publish, Job};

/// What binding the radio found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bind {
    /// No adapter, or no radio: the item is hidden.
    Missing,
    Ready(Access),
}

/// What the worker's loop needs from the system (a fake in the tests).
pub(super) trait Backend {
    /// Binds the default adapter's radio and its events again (every old object, the device watchers included, is
    /// dropped first), and the radio arrival watcher when there is none yet. The permission to switch the radio is the
    /// one already asked for, else `Access::Unknown`: asking is [`Backend::access`], and waits for the popover.
    fn bind(&mut self) -> Bind;
    /// Asks the system for the permission to switch the radio (kept once the system answered).
    fn access(&mut self) -> Access;
    /// The radio's state now.
    fn radio(&mut self) -> RadioState;
    /// `true` when the system took the request.
    fn set_radio(&mut self, on: bool) -> bool;
    /// Starts the paired-device watcher (a running one is replaced) or stops it.
    fn watch(&mut self, on: bool);
    /// The audio endpoints and the cached GATT battery of the devices, read once.
    fn details(&mut self, probes: &[Probe]) -> Vec<Detail>;
    /// Watches the battery property of the connected devices among `probes`; none: stops every battery watcher.
    fn battery_watch(&mut self, probes: &[Probe]);
    /// `true` when the system took the connect (or disconnect) request.
    fn switch(&mut self, probe: &Probe, connect: bool) -> bool;
}

/// The real system.
pub(super) struct System {
    jobs: Sender<Job>,
    link: Option<RadioLink>,
    arrivals: Option<Arrivals>,
    access: Option<Access>,
    watch: Option<Watch>,
    batteries: Vec<(String, BatteryWatch)>,
}

impl System {
    fn new(jobs: Sender<Job>) -> Self {
        Self {
            jobs,
            link: None,
            arrivals: None,
            access: None,
            watch: None,
            batteries: Vec::new(),
        }
    }
}

impl Backend for System {
    fn bind(&mut self) -> Bind {
        self.watch = None;
        self.batteries.clear();
        self.link = None;
        if self.arrivals.is_none() {
            match Arrivals::start(&self.jobs) {
                Ok(arrivals) => self.arrivals = Some(arrivals),
                Err(e) => log::warn!("bluetooth: no radio arrival watcher: {e}"),
            }
        }
        match RadioLink::bind(&self.jobs) {
            Ok(link) => {
                self.link = Some(link);
                Bind::Ready(self.access.unwrap_or(Access::Unknown))
            }
            Err(e) => {
                log::warn!(
                    "bluetooth: no adapter or radio: {e}; the item is hidden until a radio arrives"
                );
                Bind::Missing
            }
        }
    }

    fn access(&mut self) -> Access {
        let asked = request_access();
        if asked != Access::Unknown {
            self.access = Some(asked);
        }
        asked
    }

    fn radio(&mut self) -> RadioState {
        self.link
            .as_ref()
            .map_or(RadioState::Unknown, RadioLink::state)
    }

    fn set_radio(&mut self, on: bool) -> bool {
        self.link.as_ref().is_some_and(|link| link.set(on))
    }

    fn watch(&mut self, on: bool) {
        self.watch = None;
        if on {
            match Watch::start(&self.jobs) {
                Ok(watch) => self.watch = Some(watch),
                Err(e) => log::warn!("bluetooth: the paired-device watcher does not start: {e}"),
            }
        }
    }

    fn details(&mut self, probes: &[Probe]) -> Vec<Detail> {
        let containers: Vec<Option<&str>> = probes.iter().map(|p| p.container.as_deref()).collect();
        let audio = audio::has_endpoints(&containers);
        probes
            .iter()
            .zip(audio)
            .map(|(p, audio)| Detail {
                id: p.id.clone(),
                audio,
                gatt: if p.connected && p.le {
                    gatt_level(&p.id)
                } else {
                    None
                },
            })
            .collect()
    }

    fn battery_watch(&mut self, probes: &[Probe]) {
        let wanted = |p: &&Probe| p.connected && p.container.is_some();
        self.batteries
            .retain(|(id, _)| probes.iter().filter(wanted).any(|p| &p.id == id));
        for probe in probes.iter().filter(wanted) {
            let Some(container) = &probe.container else {
                continue;
            };
            if self.batteries.iter().any(|(id, _)| *id == probe.id) {
                continue;
            }
            match BatteryWatch::start(&probe.id, container, &self.jobs) {
                Ok(watch) => self.batteries.push((probe.id.clone(), watch)),
                Err(e) => log::debug!("bluetooth: no battery watcher: {e}"),
            }
        }
    }

    fn switch(&mut self, probe: &Probe, connect: bool) -> bool {
        let Some(container) = &probe.container else {
            return false;
        };
        match audio::switch(container, connect) {
            Ok(()) => true,
            Err(e) => {
                log::debug!("bluetooth: connect or disconnect failed: {e}");
                false
            }
        }
    }
}

/// The loop's state besides the model.
struct Pump<'a, B> {
    backend: &'a mut B,
    timing: Timing,
    model: Model,
    /// The paired-device watcher runs.
    watching: bool,
    /// A watcher stopped that nobody stopped (the Bluetooth service went away): nothing is read or watched until the
    /// radio binds again, which the next radio event asks for.
    lost: bool,
    /// A bind is asked for (waits for `Timing::rebind_gap` after the last one).
    rebind: bool,
    last_bind: Option<Instant>,
    /// The devices the details were read for: they are read again when this list changes.
    seen: Option<Vec<Probe>>,
    /// The permission was asked for during this popover session (an answer of "unknown" is not asked for again until the
    /// popover opens anew).
    asked: bool,
}

impl<B: Backend> Pump<'_, B> {
    /// Applies one job. `false`: stop.
    fn apply(&mut self, job: Job, now: Instant) -> bool {
        match job {
            Job::Stop => return false,
            Job::Tick => {}
            Job::Refresh => self.rebind |= self.lost,
            Job::Rebind => self.rebind = true,
            Job::WatcherLost => {
                self.lost = true;
                self.model.set_radio(RadioState::Unknown);
            }
            Job::SetRadio(on) => {
                if !self.backend.set_radio(on) {
                    self.model.failed_switch();
                }
            }
            Job::PopoverOpen => {
                self.model.detailed = true;
                self.seen = None;
            }
            Job::PopoverClosed => {
                self.model.close();
                self.backend.battery_watch(&[]);
                self.seen = None;
                self.asked = false;
            }
            Job::Connect(id) => self.switch(&id, true, now),
            Job::Disconnect(id) => self.switch(&id, false, now),
            Job::Added(info) => self.model.added(info),
            Job::Updated(info) => self.model.updated(info),
            Job::Removed(id) => self.model.removed(&id),
            Job::Battery { id, level } => self.model.set_battery(&id, level),
        }
        true
    }

    fn switch(&mut self, id: &str, want: bool, now: Instant) {
        if let Some(probe) = self.model.target(id, want) {
            let taken = self.backend.switch(&probe, want);
            self.model.begin(id, want, taken, now, self.timing);
        }
    }

    /// Binds when asked and not too soon after the last bind.
    fn bind_if_due(&mut self, now: Instant) {
        if !self.rebind || self.rebind_at().is_some_and(|at| now < at) {
            return;
        }
        self.rebind = false;
        self.last_bind = Some(now);
        self.lost = false;
        // The bind dropped the watcher with the rest.
        self.watching = false;
        match self.backend.bind() {
            Bind::Missing => self.model.set_missing(),
            Bind::Ready(access) => {
                self.model.available = true;
                self.model.access = access;
            }
        }
    }

    /// When the next bind may run (`None`: now, or none is asked for).
    fn rebind_at(&self) -> Option<Instant> {
        self.last_bind.map(|last| last + self.timing.rebind_gap)
    }

    /// The paired-device watcher runs while the radio is on.
    fn sync_watcher(&mut self) {
        let want = self.model.available && !self.lost && self.model.radio == RadioState::On;
        if want != self.watching {
            if want {
                // It reports every device anew.
                self.model.forget_devices();
            }
            self.backend.watch(want);
            self.watching = want;
        }
    }

    /// While the popover is open: the audio endpoints, the cached battery and the battery watchers, again whenever
    /// a device comes, goes or flips its connection.
    fn sync_details(&mut self) {
        if !self.model.detailed {
            return;
        }
        let probes = self.model.probes();
        if self.seen.as_ref() == Some(&probes) {
            return;
        }
        let details = self.backend.details(&probes);
        self.model.set_details(details);
        self.backend.battery_watch(&probes);
        self.seen = Some(probes);
    }

    /// The permission to switch the radio is asked for once the popover is open (it is all the toggle needs it for): a
    /// bar with the item and no click never makes the call. Until it is answered the toggle counts as allowed, and a
    /// refused switch is handled as ever (`Model::failed_switch`).
    fn sync_access(&mut self) {
        let wanted = self.model.detailed
            && self.model.available
            && self.model.access == Access::Unknown
            && !self.asked;
        if wanted {
            self.asked = true;
            self.model.access = self.backend.access();
        }
    }

    /// Everything after a batch of jobs.
    fn step(&mut self, now: Instant) {
        self.bind_if_due(now);
        self.sync_access();
        if self.model.available && !self.lost {
            let radio = self.backend.radio();
            self.model.set_radio(radio);
        }
        self.sync_watcher();
        self.sync_details();
        self.model.settle(now, self.timing);
    }

    /// The next job; a deadline (an attempt, a bind that waits) turns into a `Tick`. `None`: the channel is gone.
    fn wait(&self, queue: &Receiver<Job>) -> Option<Job> {
        let deadline = [
            self.model.next_deadline(),
            self.rebind.then(|| self.rebind_at()).flatten(),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(at) = deadline else {
            return queue.recv().ok();
        };
        match queue.recv_timeout(at.saturating_duration_since(Instant::now())) {
            Ok(job) => Some(job),
            Err(RecvTimeoutError::Timeout) => Some(Job::Tick),
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }
}

/// The worker's loop: applies the queued jobs (a burst is one read), reads, publishes and blocks for the next job. Ends
/// on [`Job::Stop`], when it was stopped meanwhile (`publish` refuses) or when the channel is gone. It never ends
/// because the system is gone. The only wake without a job is a deadline: a connect attempt, or a bind that waits.
pub(super) fn run(
    generation: u64,
    queue: &Receiver<Job>,
    backend: &mut impl Backend,
    timing: Timing,
    notify: &dyn Fn(),
) {
    let mut pump = Pump {
        backend,
        timing,
        model: Model::default(),
        watching: false,
        lost: false,
        rebind: false,
        last_bind: None,
        seen: None,
        asked: false,
    };
    let mut published = State::default();
    // The first job binds.
    let mut job = Job::Rebind;
    loop {
        let now = Instant::now();
        // Every job that is waiting is applied before the one read.
        loop {
            if !pump.apply(job, now) {
                return;
            }
            match queue.try_recv() {
                Ok(next) => job = next,
                Err(_) => break,
            }
        }
        pump.step(Instant::now());
        match publish(generation, pump.model.view()) {
            // Stopped meanwhile: nothing is written and nobody is told.
            None => return,
            Some(shown) if shown != published => {
                published = shown;
                notify();
            }
            Some(_) => {}
        }
        job = match pump.wait(queue) {
            Some(next) => next,
            None => return,
        };
    }
}

pub(super) fn worker(
    generation: u64,
    queue: Receiver<Job>,
    jobs: Sender<Job>,
    notify: Box<dyn Fn() + Send>,
) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    {
        let mut system = System::new(jobs);
        run(generation, &queue, &mut system, Timing::DEFAULT, &*notify);
    }
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}
