//! The system stats item's logic that is not drawing (`docs/status-items-extra.md` 6): the sampling gate, what the bar shows
//! of a sample (the hysteresis), and the service that tells the app when the shown text changed.
//!
//! The work is `dbb_win::stats` (one worker with a waitable timer). Here [`start`] hands it the function that filters its
//! ticks: [`crate::msgs::WM_APP_STATS`] is posted only when the shown text changed, or when the popover or the graph style
//! needs every tick. [`apply`] tells the worker how often to read whenever an input of the [`Gate`] changed.
//!
//! * `gate`: [`rate`] and [`wanted`] (pure): when and what to read.
//! * `shown`: [`Shown`] (pure): the values as the bar draws them, with the 2-point hysteresis.
//! * `format`: the texts of the bar and the popover (`12%`, `62°`, `↓1.2M ↑80K`, `11.2 of 31.9 GB · 35 %`).
//! * `slots`: [`slots`] and [`current`] (pure): which sample each slot of the popover's graphs shows.

mod format;
mod gate;
mod shown;
mod slots;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use dbb_win::stats::{Rate, Sample, Wanted};

pub use format::{
    fahrenheit_locale, memory_line, network, network_line, percent, percent_line, share,
    temperature, temperature_line, temperature_widest,
};
pub use gate::{rate, session_unlocked, visible_bar, wanted, Gate};
pub use shown::Shown;
pub use slots::{current, slots};

/// What the worker's notify function decides with (it runs on the worker's thread).
struct Live {
    /// The values the worker reads now.
    wanted: Wanted,
    /// The bar draws graphs: every tick moves them.
    graph: bool,
    /// The popover is shown: every tick moves it.
    popover: bool,
    shown: Shown,
}

impl Live {
    const fn new() -> Self {
        Self {
            wanted: Wanted::NONE,
            graph: false,
            popover: false,
            shown: Shown::EMPTY,
        }
    }
}

static LIVE: Mutex<Live> = Mutex::new(Live::new());
/// What the worker was last told ([`apply`]); `None` after it was started or stopped.
static SENT: Mutex<Option<(Rate, Wanted)>> = Mutex::new(None);
/// The stats popover is open, or pinned and on screen (`Content::opened`, `visibility`, `closed` of the popover).
static POPOVER: AtomicBool = AtomicBool::new(false);
/// The bar's sampling interval in milliseconds (`top_bar.stats_interval`), as [`apply`] last heard it: the popover's graphs
/// hold a sample for 2.5 of these ([`slots`]).
static INTERVAL_MS: AtomicU32 = AtomicU32::new(2000);

/// The tests that start and stop the one worker take turns (the worker and its state are global).
#[cfg(test)]
pub(crate) static WORKER_TESTS: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The regional settings changed (`WM_SETTINGCHANGE` "intl"): the unit of the temperature is asked again, and the app is
/// woken so the item and the popover show it without waiting for the next tick.
pub fn locale_changed() {
    format::forget_locale();
    wake_for_locale(dbb_win::stats::running(), crate::msgs::post_stats);
}

/// Wakes the app for a regional change only while the service runs: with the item off there is nothing to redraw, and
/// `WM_APP_STATS` would only make the app read a gate that is off.
fn wake_for_locale(running: bool, post: impl FnOnce()) {
    if running {
        post();
    }
}

/// Starts the stats service with its timer off ([`apply`] arms it). Harmless when it runs already.
pub fn start() {
    *lock(&LIVE) = Live::new();
    *lock(&SENT) = None;
    if let Err(e) = dbb_win::stats::start(on_sample) {
        log::warn!("stats: {e}; the item is not shown");
    }
}

/// Stops the stats service (the setting went off, or the UI leaves).
pub fn stop() {
    dbb_win::stats::stop();
    *lock(&LIVE) = Live::new();
    *lock(&SENT) = None;
}

/// The worker's tick, on its thread: counts it, takes the sample into what the bar shows, and wakes the app only when that
/// changed (always for the popover and the graphs, and when the worker's own state changed).
fn on_sample(sample: Option<&Sample>) {
    if sample.is_some() {
        crate::trace::stats_tick();
    }
    if wakes(&mut lock(&LIVE), sample) {
        crate::msgs::post_stats();
    }
}

/// Whether the tick moves anything on screen: `sample` is `None` when only the worker's own state changed (it failed).
fn wakes(live: &mut Live, sample: Option<&Sample>) -> bool {
    let Some(sample) = sample else { return true };
    let changed = live.shown.update(sample, &live.wanted);
    changed || live.graph || live.popover
}

/// The values as the bar draws them now.
pub fn shown() -> Shown {
    lock(&LIVE).shown.clone()
}

/// The popover opened, closed, or went off the screen behind a fullscreen app or came back: the gate reads again.
pub fn set_popover(shown: bool) {
    if POPOVER.swap(shown, Ordering::AcqRel) != shown {
        crate::msgs::post_stats();
    }
}

/// The stats popover is on the screen.
pub fn popover_shown() -> bool {
    POPOVER.load(Ordering::Acquire)
}

/// The bar's sampling interval now.
pub fn interval() -> Duration {
    Duration::from_millis(u64::from(INTERVAL_MS.load(Ordering::Relaxed)))
}

/// Tells the worker the rate and values the gate `g` asks for (`bar`: the values the bar shows; `graph`: it draws graphs).
/// Sent only when it differs from what the worker has; nothing while the worker does not run.
pub fn apply(g: &Gate, bar: Wanted, graph: bool) {
    apply_with(
        g,
        (bar, graph),
        dbb_win::stats::running(),
        dbb_win::stats::set_rate,
    );
}

/// [`apply`] over a worker that runs or not (`running`) and the way to tell it (`send`): a fake in the tests.
fn apply_with(
    g: &Gate,
    (bar, graph): (Wanted, bool),
    running: bool,
    send: impl FnOnce(Rate, Wanted),
) {
    let millis = u32::try_from(g.interval.as_millis()).unwrap_or(u32::MAX);
    INTERVAL_MS.store(millis, Ordering::Relaxed);
    if !running {
        return;
    }
    let rate = rate(g);
    let wanted = if rate == Rate::Off {
        Wanted::NONE
    } else {
        wanted(g.popover_shown, bar)
    };
    {
        let mut live = lock(&LIVE);
        live.wanted = wanted;
        live.graph = graph;
        live.popover = g.popover_shown;
    }
    let mut sent = lock(&SENT);
    if *sent != Some((rate, wanted)) {
        *sent = Some((rate, wanted));
        send(rate, wanted);
    }
}

#[cfg(test)]
mod tests;
