//! System stats for the top bar's stats item (`docs/status-items-extra.md` 6): CPU load, memory, GPU load, GPU
//! temperature and the network rate, from documented APIs only (`GetSystemTimes`, `GlobalMemoryStatusEx`, the
//! D3DKMT thunks, `GetIfTable2` / `GetIfEntry2`). No webview, no vendor library, no admin rights.
//!
//! # Event driven
//!
//! One `stats` worker thread sleeps in `WaitForMultipleObjects([job event, waitable timer])`. The app tells it how often
//! to read with [`set_rate`]: [`Rate::Off`] cancels the timer (the thread then has no wake source but its job event),
//! [`Rate::Every`] arms it with a tolerable delay of a tenth of the period so Windows can merge the wake with others.
//! Resuming from `Off` takes one baseline read at once (CPU, GPU and network are deltas), the first values come 500 ms
//! later and the period follows. A source that is not in the [`Wanted`] set is not read and loses its baseline.
//!
//! Each tick pushes a [`Sample`] into a ring of [`HISTORY`] items, newest first ([`history`], [`latest`]), then calls the
//! `notify` function given to [`start`] with the sample (`None` when only [`info`] changed). The function runs on the worker thread: keep it short. The
//! app decides there whether the shown text changed (the rounding with hysteresis of 6.4) and posts its message only
//! then. The first sample after a resume has the delta values `None`, which is also what a source that failed gives;
//! [`Info`] tells the two apart.
//!
//! Every sample carries what each source cost in thread CPU microseconds ([`Costs`], `QueryThreadCycleTime`), for the `DBB_TRACE` lines and the
//! `stats-dump` example. A panic in a read is caught: [`Info::available`] becomes `false` and the worker ends.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

mod cpu;
mod gpu;
mod meter;
mod net;
mod ring;
mod worker;

use self::ring::Ring;
use self::worker::{worker, Job, Jobs};

/// Samples kept for [`history`].
pub const HISTORY: usize = 128;

/// How often the worker reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rate {
    /// No timer: nothing is read and every baseline is dropped.
    Off,
    /// A read every interval (the app keeps it between 1 and 5 seconds).
    Every(Duration),
}

/// The values to read at each tick. A value that is not wanted is `None` in the samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub cpu: bool,
    pub ram: bool,
    pub gpu: bool,
    pub gpu_temp: bool,
    pub net: bool,
}

impl Wanted {
    pub const NONE: Self = Self {
        cpu: false,
        ram: false,
        gpu: false,
        gpu_temp: false,
        net: false,
    };
    /// All of them (the popover is shown).
    pub const ALL: Self = Self {
        cpu: true,
        ram: true,
        gpu: true,
        gpu_temp: true,
        net: true,
    };
}

/// What each source of one sample cost, in microseconds of thread CPU time (0 for a source that was not read).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Costs {
    pub cpu_us: u32,
    pub ram_us: u32,
    pub gpu_us: u32,
    pub gpu_temp_us: u32,
    pub net_us: u32,
}

impl Costs {
    /// CPU, memory, GPU load and GPU temperature (the 0.3 ms budget of 6.3).
    pub fn without_net(&self) -> u32 {
        self.cpu_us + self.ram_us + self.gpu_us + self.gpu_temp_us
    }

    /// All five (the 0.5 ms budget).
    pub fn total(&self) -> u32 {
        self.without_net() + self.net_us
    }
}

/// One reading. Every value is `None` when it was not wanted, failed, or needs a second point (CPU, GPU load and
/// network are deltas).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub at: Instant,
    /// Percent, 0..=100.
    pub cpu: Option<f32>,
    /// Bytes.
    pub ram_used: Option<u64>,
    pub ram_total: Option<u64>,
    /// Percent, 0..=100: the busiest GPU engine.
    pub gpu: Option<f32>,
    /// Degrees Celsius, in tenths.
    pub gpu_temp_c: Option<f32>,
    /// Bytes per second.
    pub net_down: Option<u64>,
    pub net_up: Option<u64>,
    pub costs: Costs,
}

/// Whether a source works, as far as the worker has seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Support {
    /// Not read yet.
    #[default]
    Unknown,
    /// The last read gave a value.
    Yes,
    /// The last read failed (no adapter, no engine, the driver reports no temperature): leave the value out.
    No,
}

/// What is known about the GPU and the worker besides the samples.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// `false` after a panic in a read: hide the item. The next [`stop`] and [`start`] begin again.
    pub available: bool,
    /// The adapter the GPU values come from ("NVIDIA GeForce RTX 5080"); empty until one is open.
    pub gpu_name: String,
    pub gpu_load: Support,
    pub gpu_temp: Support,
    /// The top of the temperature graph in degrees, when the driver reports it.
    pub temp_max_c: Option<f32>,
    /// How many GPU engines the adapter has (0 until one is open).
    pub gpu_nodes: u32,
}

impl Info {
    /// The top of the temperature graph: the driver's maximum, else 100.
    pub fn temp_top_c(&self) -> f32 {
        self.temp_max_c.unwrap_or(gpu::DEFAULT_MAX_C)
    }
}

// --- the service --------------------------------------------------------------------------------------------------

struct Shared {
    history: Ring<Sample>,
    info: Info,
}

static SERVICE: Mutex<Option<Arc<Jobs>>> = Mutex::new(None);
static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(|| {
    Mutex::new(Shared {
        history: Ring::new(HISTORY),
        info: Info::default(),
    })
});
/// Counts starts and stops. A worker writes the shared data only while the number is the one it started with, so a
/// stopped worker never publishes again and [`stop`] does not wait for it.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The samples, newest first (at most [`HISTORY`]).
pub fn history() -> Vec<Sample> {
    lock(&SHARED).history.newest_first().copied().collect()
}

/// The newest sample.
pub fn latest() -> Option<Sample> {
    lock(&SHARED).history.newest().copied()
}

/// What is known about the GPU and the worker.
pub fn info() -> Info {
    lock(&SHARED).info.clone()
}

/// `true` when the worker was started (and not stopped).
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Starts the worker, with the timer off (nothing happens when it runs already). `notify` is called from the worker
/// thread after each tick, once the sample is in [`history`]: keep it short (a posted message), and filter there. It
/// gets `None` when only [`info`] changed (the worker failed).
pub fn start(notify: impl Fn(Option<&Sample>) + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let jobs = Jobs::new().map_err(|e| format!("stats worker: {e}"))?;
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    {
        let mut shared = lock(&SHARED);
        shared.history.clear();
        shared.info = Info {
            available: true,
            ..Info::default()
        };
    }
    let queue = Arc::clone(&jobs);
    std::thread::Builder::new()
        .name("stats".into())
        .spawn(move || worker(generation, &queue, Box::new(notify)))
        .map_err(|e| format!("stats worker: {e}"))?;
    *service = Some(jobs);
    Ok(())
}

/// Stops the worker and forgets the samples. Does not wait for it: it leaves on its own and publishes nothing any
/// more. Harmless when it does not run.
pub fn stop() {
    let service = lock(&SERVICE).take();
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Some(jobs) = service {
        jobs.push(Job::Stop);
    }
    let mut shared = lock(&SHARED);
    shared.history.clear();
    shared.info = Info::default();
}

/// Tells the worker how often to read and which values. Call it whenever an input of the gate changes. No effect
/// while the worker does not run.
pub fn set_rate(rate: Rate, wanted: Wanted) {
    if let Some(jobs) = lock(&SERVICE).as_ref() {
        jobs.push(Job::SetRate { rate, wanted });
    }
}

/// The display configuration changed (`WM_DISPLAYCHANGE`): the GPU is picked again at the next read.
pub fn repick_gpu() {
    if let Some(jobs) = lock(&SERVICE).as_ref() {
        jobs.push(Job::RepickGpu);
    }
}

/// Writes a tick for the worker of `generation`; `false` when it was stopped meanwhile.
fn publish(generation: u64, sample: Option<Sample>, info: Option<Info>) -> bool {
    let mut shared = lock(&SHARED);
    if GENERATION.load(Ordering::Acquire) != generation {
        return false;
    }
    if let Some(sample) = sample {
        shared.history.push(sample);
    }
    if let Some(info) = info {
        shared.info = info;
    }
    true
}

#[cfg(test)]
mod tests;
