//! The worker: the job queue, the waitable timer, the pure rate control, the sampler over a [`Sources`] trait (a fake in
//! the tests) and the loop that reads and publishes. See the module documentation of `stats`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        CancelWaitableTimer, CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimerEx,
        WaitForMultipleObjects, INFINITE,
    },
};

use super::cpu::{self, Cpu, CpuTimes};
use super::gpu::{self, Adapter, Gpu, NodeRun};
use super::meter::timed;
use super::net::{Net, NetCounters, NetReader, OsIfs};
use super::{lock, publish, Costs, Info, Rate, Sample, Support, Wanted};

/// After a resume from `Off`: the baseline is read at once and the first values come this long after it.
pub(super) const RESUME_DELAY: Duration = Duration::from_millis(500);
/// The shortest period taken (a zero period would make the timer one-shot).
const MIN_INTERVAL: Duration = Duration::from_millis(100);
/// `TIMER_ALL_ACCESS` (synchronize, modify state, query state).
const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

// --- the timer and the queue ------------------------------------------------------------------------------------------

/// What the control needs from the timer (a fake in the tests).
pub(super) trait Timer {
    /// Fires after `due`, then every `period`; replaces the previous setting.
    fn arm(&mut self, due: Duration, period: Duration);
    /// No more wakes.
    fn cancel(&mut self);
}

/// An auto-reset waitable timer, not high resolution, so that Windows can coalesce its wakes.
struct WaitableTimer(HANDLE);

impl WaitableTimer {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: plain call; the handle is closed by `Drop`.
        unsafe { CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS) }.map(Self)
    }
}

impl Timer for WaitableTimer {
    fn arm(&mut self, due: Duration, period: Duration) {
        // A negative due time is relative, in 100 ns units.
        let due = -((due.as_nanos() / 100) as i64);
        let period_ms = period.as_millis().clamp(1, i32::MAX as u128) as i32;
        let tolerance_ms = (period.as_millis() / 10).min(u32::MAX as u128) as u32;
        // SAFETY: `due` outlives the call; no completion routine.
        let rc =
            unsafe { SetWaitableTimerEx(self.0, &due, period_ms, None, None, None, tolerance_ms) };
        if let Err(e) = rc {
            log::warn!("stats: arming the timer: {e}");
        }
    }

    fn cancel(&mut self) {
        // SAFETY: plain call on the timer this value owns.
        let _ = unsafe { CancelWaitableTimer(self.0) };
    }
}

impl Drop for WaitableTimer {
    fn drop(&mut self) {
        // SAFETY: closes the handle `new` created.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// An auto-reset event the queue sets.
struct Event(HANDLE);

// SAFETY: an event handle is a kernel object that any thread may set or wait on.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: closes the handle `Jobs::new` created.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(super) enum Job {
    SetRate { rate: Rate, wanted: Wanted },
    RepickGpu,
    Stop,
}

/// The jobs for the worker and the event that wakes it.
pub(super) struct Jobs {
    queue: Mutex<Vec<Job>>,
    event: Event,
}

impl Jobs {
    pub fn new() -> windows::core::Result<Arc<Self>> {
        // SAFETY: plain call; the handle is closed by `Event::drop`.
        let event = unsafe { CreateEventW(None, false, false, None) }?;
        Ok(Arc::new(Self {
            queue: Mutex::new(Vec::new()),
            event: Event(event),
        }))
    }

    pub fn push(&self, job: Job) {
        lock(&self.queue).push(job);
        // SAFETY: plain call on the event this value owns.
        let _ = unsafe { SetEvent(self.event.0) };
    }

    fn take(&self) -> Vec<Job> {
        std::mem::take(&mut *lock(&self.queue))
    }
}

// --- the rate control -------------------------------------------------------------------------------------------------

/// What the sampler must do after a rate change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    None,
    /// Read once now and drop the result: the baseline of the deltas.
    Baseline,
    /// Sampling stopped: forget every baseline.
    Pause,
}

/// The rate the timer runs at. `apply` is the one place that arms and cancels it.
pub(super) struct Control {
    rate: Rate,
}

impl Control {
    pub fn new() -> Self {
        Self { rate: Rate::Off }
    }

    /// Whether a tick of the timer is still wanted. `false` after `Off`: a tick that fired just before the cancel stays
    /// signalled (`CancelWaitableTimer` does not clear it) and would read once while sampling is paused.
    pub fn ticking(&self) -> bool {
        self.rate != Rate::Off
    }

    pub fn apply(&mut self, rate: Rate, timer: &mut impl Timer) -> Action {
        let rate = match rate {
            Rate::Every(i) => Rate::Every(i.max(MIN_INTERVAL)),
            Rate::Off => Rate::Off,
        };
        match (std::mem::replace(&mut self.rate, rate), rate) {
            (Rate::Off, Rate::Off) => Action::None,
            (old, new) if old == new => Action::None,
            (Rate::Off, Rate::Every(i)) => {
                timer.arm(RESUME_DELAY.min(i), i);
                Action::Baseline
            }
            (Rate::Every(_), Rate::Every(i)) => {
                timer.cancel();
                timer.arm(i, i);
                Action::None
            }
            (Rate::Every(_), Rate::Off) => {
                timer.cancel();
                Action::Pause
            }
        }
    }
}

// --- the sampler ------------------------------------------------------------------------------------------------------

/// What the sampler reads from the system (a fake in the tests). `None`: the read failed.
pub(super) trait Sources {
    fn cpu_times(&mut self) -> Option<CpuTimes>;
    /// Used and total physical memory in bytes.
    fn memory(&mut self) -> Option<(u64, u64)>;
    /// The running time of the given GPU engines, or of every engine for `None`.
    fn gpu_runs(&mut self, nodes: Option<&[u32]>) -> Option<Vec<NodeRun>>;
    /// The GPU temperature in deci-Celsius as the driver reports it.
    fn gpu_temp_deci(&mut self) -> Option<u32>;
    fn net(&mut self) -> Option<NetCounters>;
    /// The adapter's name, the top of its temperature graph and its engine count; `None` while no adapter is open.
    fn adapter(&self) -> Option<(String, Option<f32>, u32)>;
}

/// The five sources and the baselines of their deltas.
pub(super) struct Sampler<S> {
    pub sources: S,
    cpu: Cpu,
    gpu: Gpu,
    net: Net,
    gpu_load: Support,
    gpu_temp: Support,
}

impl<S: Sources> Sampler<S> {
    pub fn new(sources: S) -> Self {
        Self {
            sources,
            cpu: Cpu::default(),
            gpu: Gpu::default(),
            net: Net::default(),
            gpu_load: Support::Unknown,
            gpu_temp: Support::Unknown,
        }
    }

    /// Reads what is `wanted`. A source that is not wanted loses its baseline, so a later read starts a new one.
    pub fn sample(&mut self, wanted: Wanted, at: Instant) -> Sample {
        let mut costs = Costs::default();
        let cpu = if wanted.cpu {
            let (times, us) = timed(|| self.sources.cpu_times());
            costs.cpu_us = us;
            times.and_then(|t| self.cpu.step(t))
        } else {
            self.cpu.reset();
            None
        };
        let ram = if wanted.ram {
            let (memory, us) = timed(|| self.sources.memory());
            costs.ram_us = us;
            memory
        } else {
            None
        };
        let gpu = if wanted.gpu {
            let full = self.gpu.full_scan_due(at);
            let (runs, us) = timed(|| {
                let nodes = (!full).then(|| self.gpu.active());
                self.sources.gpu_runs(nodes)
            });
            costs.gpu_us = us;
            self.gpu_load = if runs.is_some() {
                Support::Yes
            } else {
                Support::No
            };
            runs.and_then(|r| self.gpu.step(&r, full, at))
        } else {
            self.gpu.reset();
            None
        };
        let gpu_temp_c = if wanted.gpu_temp {
            let (deci, us) = timed(|| self.sources.gpu_temp_deci());
            costs.gpu_temp_us = us;
            let degrees = deci.and_then(gpu::celsius);
            self.gpu_temp = if degrees.is_some() {
                Support::Yes
            } else {
                Support::No
            };
            degrees
        } else {
            None
        };
        let rate = if wanted.net {
            let (counters, us) = timed(|| self.sources.net());
            costs.net_us = us;
            counters.and_then(|c| self.net.step(c, at))
        } else {
            self.net.reset();
            None
        };
        Sample {
            at,
            cpu,
            ram_used: ram.map(|(used, _)| used),
            ram_total: ram.map(|(_, total)| total),
            gpu,
            gpu_temp_c,
            net_down: rate.map(|(down, _)| down),
            net_up: rate.map(|(_, up)| up),
            costs,
        }
    }

    /// Sampling paused: every baseline goes.
    pub fn reset(&mut self) {
        self.cpu.reset();
        self.gpu.reset();
        self.net.reset();
    }

    /// The GPU was picked again: its baseline and what was learned about it go.
    pub fn reset_gpu(&mut self) {
        self.gpu.reset();
        self.gpu_load = Support::Unknown;
        self.gpu_temp = Support::Unknown;
    }

    /// What is known about the GPU now.
    pub fn info(&self) -> Info {
        let adapter = self.sources.adapter();
        Info {
            available: true,
            gpu_name: adapter.as_ref().map(|a| a.0.clone()).unwrap_or_default(),
            gpu_load: self.gpu_load,
            gpu_temp: self.gpu_temp,
            temp_max_c: adapter.as_ref().and_then(|a| a.1),
            gpu_nodes: adapter.map_or(0, |a| a.2),
        }
    }
}

// --- the system -------------------------------------------------------------------------------------------------------

/// The real sources. The GPU adapter is opened at the first GPU read, once per pick.
#[derive(Default)]
struct System {
    adapter: Option<Adapter>,
    tried: bool,
    /// The network list, built at the first network read; it registers for interface changes while it lives.
    net: Option<NetReader<OsIfs>>,
}

impl System {
    /// The GPU is picked again at the next GPU read.
    fn repick_gpu(&mut self) {
        self.adapter = None;
        self.tried = false;
    }

    fn adapter_mut(&mut self) -> Option<&Adapter> {
        if !std::mem::replace(&mut self.tried, true) {
            self.adapter = Adapter::open();
            if self.adapter.is_none() {
                log::warn!("stats: no GPU adapter: GPU values left out");
            }
        }
        self.adapter.as_ref()
    }
}

impl Sources for System {
    fn cpu_times(&mut self) -> Option<CpuTimes> {
        cpu::read_times()
    }

    fn memory(&mut self) -> Option<(u64, u64)> {
        cpu::read_memory()
    }

    fn gpu_runs(&mut self, nodes: Option<&[u32]>) -> Option<Vec<NodeRun>> {
        let adapter = self.adapter_mut().filter(|a| a.has_load())?;
        adapter.node_runs(nodes)
    }

    fn gpu_temp_deci(&mut self) -> Option<u32> {
        self.adapter_mut()?.temperature_deci()
    }

    fn net(&mut self) -> Option<NetCounters> {
        self.net
            .get_or_insert_with(|| NetReader::new(OsIfs::new()))
            .read()
    }

    fn adapter(&self) -> Option<(String, Option<f32>, u32)> {
        self.adapter
            .as_ref()
            .map(|a| (a.name.clone(), a.temp_max_c, a.nodes))
    }
}

// --- the loop ---------------------------------------------------------------------------------------------------------

type Notify = Box<dyn Fn(Option<&Sample>) + Send>;

/// What woke the worker.
enum Wake {
    Job,
    Tick,
    Failed,
}

fn wait(event: &Event, timer: &WaitableTimer) -> Wake {
    // SAFETY: both handles are alive for the whole call.
    let rc = unsafe { WaitForMultipleObjects(&[event.0, timer.0], false, INFINITE) };
    match rc.0.wrapping_sub(WAIT_OBJECT_0.0) {
        0 => Wake::Job,
        1 => Wake::Tick,
        _ => Wake::Failed,
    }
}

/// The worker's thread body: runs the loop and turns a panic into "unavailable".
pub(super) fn worker(generation: u64, jobs: &Jobs, notify: Notify) {
    let outcome = catch_unwind(AssertUnwindSafe(|| match WaitableTimer::new() {
        Ok(timer) => run(generation, jobs, timer, &notify),
        Err(e) => {
            log::error!("stats: no waitable timer: {e}");
            false
        }
    }));
    if !matches!(outcome, Ok(true)) {
        if outcome.is_err() {
            log::error!(
                "stats: the worker panicked; the stats item is hidden until it is started again"
            );
        }
        let info = Info::default();
        if publish(generation, None, Some(info)) {
            notify(None);
        }
    }
}

/// Publishes one tick (the sample, and the info when it changed) and tells the app. `false`: stopped meanwhile.
fn publish_tick(
    generation: u64,
    sampler: &Sampler<impl Sources>,
    sample: Option<Sample>,
    shown: &mut Info,
    notify: &Notify,
) -> bool {
    let info = sampler.info();
    let changed = info != *shown;
    if !publish(generation, sample, changed.then(|| info.clone())) {
        return false;
    }
    *shown = info;
    if let Some(sample) = &sample {
        notify(Some(sample));
    } else if changed {
        notify(None);
    }
    true
}

/// The loop. `true` when it ended on a stop, `false` when it cannot go on (the wait failed).
fn run(generation: u64, jobs: &Jobs, mut timer: WaitableTimer, notify: &Notify) -> bool {
    let mut control = Control::new();
    let mut sampler = Sampler::new(System::default());
    let mut wanted = Wanted::NONE;
    let mut shown = Info::default();
    loop {
        match wait(&jobs.event, &timer) {
            Wake::Failed => return false,
            Wake::Tick if !control.ticking() => {}
            Wake::Tick => {
                let sample = sampler.sample(wanted, Instant::now());
                if !publish_tick(generation, &sampler, Some(sample), &mut shown, notify) {
                    return true;
                }
            }
            Wake::Job => {
                let (mut rate, mut repick) = (None, false);
                for job in jobs.take() {
                    match job {
                        Job::Stop => return true,
                        Job::SetRate { rate: r, wanted: w } => rate = Some((r, w)),
                        Job::RepickGpu => repick = true,
                    }
                }
                if repick {
                    sampler.sources.repick_gpu();
                    sampler.reset_gpu();
                }
                if let Some((rate, w)) = rate {
                    wanted = w;
                    match control.apply(rate, &mut timer) {
                        Action::None => {}
                        Action::Pause => sampler.reset(),
                        Action::Baseline => {
                            sampler.sample(wanted, Instant::now());
                            if !publish_tick(generation, &sampler, None, &mut shown, notify) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
}
