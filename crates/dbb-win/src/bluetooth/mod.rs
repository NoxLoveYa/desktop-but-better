//! The Bluetooth state for the top bar's Bluetooth item (docs/status-items-extra.md 5): the radio (on, off, disabled),
//! the paired devices with their connection state, kind and, while the popover is open, battery and audio ability;
//! switching the radio; connecting and disconnecting audio devices.
//!
//! # No polling
//!
//! One worker thread (MTA) owns the radio and the watchers and blocks on a channel. Every handler (the radio's
//! `StateChanged`, the paired-device watcher, the radio arrival watcher, the battery watchers) only sends a job; the
//! worker keeps the model, publishes it for [`state`] and calls the `notify` function given to [`start`] when the
//! state differs from the last one it published. The only wake without an event is a deadline: the 10 s of a connect
//! attempt, or a rebind that waits out its 5 s gap.
//!
//! The paired-device watcher runs while the radio is on, with a filter that cannot start an inquiry scan
//! ([`devices::aqs`]: a scan makes headset audio stutter). Battery, audio endpoints and the connect attempts exist only
//! between [`popover_open`] and [`popover_closed`].
//!
//! # Recovery
//!
//! A watcher that stops on its own (the Bluetooth service went away) makes the state `Unknown`; the worker binds the
//! radio again on the next radio event, at most once per 5 s. Without a radio the item is hidden ([`State::available`]);
//! a radio that arrives later (a dongle) makes the worker bind again.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard};

mod audio;
mod battery;
mod devices;
mod model;
mod radio;
mod state;
mod worker;

pub use state::{
    battery_of, clean_name, kind_of, order, Access, Device, Kind, Link, RadioState, State, MAX_NAME,
};

use self::model::Info;
use self::worker::worker;

enum Job {
    /// The radio's state changed (or a bind is due after a loss): read it.
    Refresh,
    /// A radio arrived or left, or the PC woke from sleep: bind again.
    Rebind,
    /// The paired-device watcher stopped without being stopped.
    WatcherLost,
    /// A deadline passed.
    Tick,
    SetRadio(bool),
    PopoverOpen,
    PopoverClosed,
    Connect(String),
    Disconnect(String),
    Added(Info),
    Updated(Info),
    Removed(String),
    Battery {
        id: String,
        level: Option<u8>,
    },
    Stop,
}

struct Service {
    jobs: Sender<Job>,
}

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static STATE: Mutex<State> = Mutex::new(State::empty());
/// Counts starts and stops. A worker writes the state and calls `notify` only while the number is the one it started
/// with, so a worker that was stopped (and may hang in a system call for a while) can never publish again, and
/// [`stop`] does not wait for it.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state as the worker last read it.
pub fn state() -> State {
    lock(&STATE).clone()
}

/// Starts the worker (nothing happens when it runs already). `notify` is called from the worker thread each time
/// [`state`] changed: keep it short (a posted message).
pub fn start(notify: impl Fn() + Send + 'static) -> Result<(), String> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let (jobs, queue) = channel();
    let events = jobs.clone();
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::Builder::new()
        .name("bluetooth".into())
        .spawn(move || worker(generation, queue, events, Box::new(notify)))
        .map_err(|e| format!("bluetooth worker: {e}"))?;
    *service = Some(Service { jobs });
    Ok(())
}

/// Stops the worker and forgets the state. Does not wait for the worker: it leaves on its own (and publishes nothing
/// any more); a hung system call must not hold the UI thread. Harmless when it does not run.
pub fn stop() {
    let service = lock(&SERVICE).take();
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
    }
    *lock(&STATE) = State::default();
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Sends a job; `false` while the worker does not run.
fn send(job: Job) -> bool {
    lock(&SERVICE)
        .as_ref()
        .is_some_and(|s| s.jobs.send(job).is_ok())
}

/// Switches the radio on or off. The switch in the popover shows the wish at once; [`State::radio`] follows, and
/// [`State::set_failed`] grows when the system refused. No effect while the worker does not run.
pub fn set_radio(on: bool) -> bool {
    send(Job::SetRadio(on))
}

/// The popover opened: batteries, audio endpoints and connect attempts are read and kept up to date until
/// [`popover_closed`]. No effect while the worker does not run.
pub fn popover_open() -> bool {
    send(Job::PopoverOpen)
}

/// The popover closed: batteries, audio endpoints and attempts are dropped.
pub fn popover_closed() -> bool {
    send(Job::PopoverClosed)
}

/// Asks the audio device `id` ([`Device::id`], with [`Device::audio`] set) to connect. The row says
/// [`Link::Connecting`] until the device is connected, or [`Link::Failed`] after 10 s (or at once when the system
/// refused). Nothing happens for another device, a connected one, or while the popover is closed.
pub fn connect(id: &str) -> bool {
    send(Job::Connect(id.to_string()))
}

/// Asks the audio device `id` to disconnect: the same as [`connect`], the other way.
pub fn disconnect(id: &str) -> bool {
    send(Job::Disconnect(id.to_string()))
}

/// The PC woke from sleep (`PBT_APMRESUMEAUTOMATIC`): the watchers may have stopped, bind again.
pub fn rebind() -> bool {
    send(Job::Rebind)
}

/// Publishes `state` for the worker of `generation` and returns what was written; `None` (nothing written) when the
/// worker was stopped meanwhile.
fn publish(generation: u64, state: State) -> Option<State> {
    let mut shared = lock(&STATE);
    if GENERATION.load(Ordering::Acquire) != generation {
        return None;
    }
    *shared = state.clone();
    Some(state)
}

#[cfg(test)]
mod tests;
