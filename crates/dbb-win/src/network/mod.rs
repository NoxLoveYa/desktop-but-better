//! The network state for the top bar's network item (`docs/visual-design.md` 4): connectivity (none, local, internet),
//! the kind of the connection (wired or Wi-Fi), the Wi-Fi signal and, while the popover is open, the visible Wi-Fi
//! networks. Documented APIs only: `INetworkListManager` and its events, `GetAdaptersAddresses` (the adapter's type) and
//! the WLAN API (`WlanRegisterNotification`, `WlanQueryInterface`, `WlanGetAvailableNetworkList`, `WlanScan`,
//! `WlanConnect`).
//!
//! # No polling
//!
//! One worker thread (MTA) owns the COM objects and the WLAN handle and blocks on a channel. Callbacks only send a job:
//! `INetworkListManagerEvents` and `INetworkConnectionEvents` (connectivity or properties of a connection changed) and
//! the WLAN notifications (connected, disconnected, signal quality, radio, interface arrival and removal). The worker
//! reads the state, keeps it for [`state`] and calls the `notify` function given to [`start`] when the state differs from
//! the last one it published. The Wi-Fi list is only read, and the scan-related notifications only wake the worker,
//! between [`scan`] and [`scan_done`] (the popover is open); a scan is never requested otherwise.
//!
//! [`connect`] asks the worker to connect an interface to a network that has a saved profile; nothing here creates a
//! profile or handles a password. While the popover is open the state says how that went ([`Attempt`]).
//!
//! # Recovery
//!
//! The worker never ends because the system's network service is gone. A second wake source that does not depend on
//! that service (`NotifyNetworkConnectivityHintChange` of iphlpapi; its callback only sends a job) makes the worker
//! bind the list manager again on every connectivity change, so a restarted `netprofm` (whose old object answers but
//! sends no events) is picked up. While no list manager can be bound the state is the empty one (the item is hidden)
//! and the next job tries again.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard};

use windows::{
    core::{implement, Result, GUID},
    Win32::Networking::NetworkListManager::{
        INetworkConnectionEvents, INetworkConnectionEvents_Impl, INetworkListManagerEvents,
        INetworkListManagerEvents_Impl, NLM_CONNECTION_PROPERTY_CHANGE, NLM_CONNECTIVITY,
    },
};

mod state;
mod wlan;
mod worker;

pub use state::{
    arrange, bars, connectivity_of, Attempt, Connectivity, Kind, State, WifiNetwork, MAX_NETWORKS,
};

use self::worker::worker;

// --- the service --------------------------------------------------------------------------------------------------

enum Job {
    Refresh,
    /// The popover opened: read the list, ask for a scan.
    Scan,
    /// The popover closed.
    ScanDone,
    Connect {
        interface: GUID,
        profile: String,
    },
    /// The connectivity changed (a source that does not depend on the network list manager's service): bind its objects
    /// again, then read.
    Backup,
    /// A connection attempt completed.
    Done,
    /// A connection attempt failed.
    Failed,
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
/// Between [`scan`] and [`scan_done`]: the callbacks of the list wake the worker only then.
static LIST_WANTED: AtomicBool = AtomicBool::new(false);
/// The bars the last published state showed (`u8::MAX`: none yet): a signal change that keeps them wakes nobody.
static SHOWN_BARS: AtomicU8 = AtomicU8::new(u8::MAX);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state as the worker last read it.
pub fn state() -> State {
    lock(&STATE).clone()
}

/// Starts the worker (nothing happens when it runs already). `notify` is called from the worker thread each time
/// [`state`] changed: keep it short (a posted message).
pub fn start(notify: impl Fn() + Send + 'static) -> std::result::Result<(), String> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let (jobs, queue) = channel();
    let events = jobs.clone();
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::Builder::new()
        .name("network".into())
        .spawn(move || worker(generation, queue, events, Box::new(notify)))
        .map_err(|e| format!("network worker: {e}"))?;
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
    let mut shared = lock(&STATE);
    LIST_WANTED.store(false, Ordering::Release);
    *shared = State::default();
    SHOWN_BARS.store(u8::MAX, Ordering::Release);
}

/// Sets [`LIST_WANTED`] under the lock of the shared state, so that [`publish`] (which reads it under the same lock)
/// cannot write a list after the flag went false. `false` also drops the list and the attempt at once.
fn set_wanted(wanted: bool) {
    let mut shared = lock(&STATE);
    LIST_WANTED.store(wanted, Ordering::Release);
    if !wanted {
        shared.networks.clear();
        shared.listed = false;
        shared.attempt = Attempt::None;
    }
}

/// Publishes `state` for the worker of `generation` and returns what was written; `None` (nothing written) when the
/// worker was stopped meanwhile. The list and the attempt are dropped when nothing asks for them any more (the popover
/// closed after the read began): the flag is read under the lock of the shared state, as [`set_wanted`] writes it.
fn publish(generation: u64, mut state: State) -> Option<State> {
    let mut shared = lock(&STATE);
    if GENERATION.load(Ordering::Acquire) != generation {
        return None;
    }
    if !LIST_WANTED.load(Ordering::Acquire) {
        state.networks.clear();
        state.listed = false;
        state.attempt = Attempt::None;
    }
    SHOWN_BARS.store(state.bars, Ordering::Release);
    *shared = state.clone();
    Some(state)
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

fn send(job: Job) -> bool {
    lock(&SERVICE)
        .as_ref()
        .is_some_and(|s| s.jobs.send(job).is_ok())
}

/// The popover opened: the worker reads the list of Wi-Fi networks and asks the adapters for a scan, and keeps the list
/// up to date until [`scan_done`]. No effect while the worker does not run.
pub fn scan() {
    set_wanted(true);
    if !send(Job::Scan) {
        set_wanted(false);
    }
}

/// The popover closed: the list is dropped and its notifications stop waking the worker.
pub fn scan_done() {
    // At once, not when the worker gets to it: the next open must not show this list for a moment.
    set_wanted(false);
    send(Job::ScanDone);
}

/// Connects the adapter of `network` to it with its saved profile. `false` (and nothing happens) for a network without
/// a profile or while the worker does not run.
pub fn connect(network: &WifiNetwork) -> bool {
    match &network.profile {
        Some(profile) => send(Job::Connect {
            interface: network.interface,
            profile: profile.clone(),
        }),
        None => false,
    }
}

// --- the worker ---------------------------------------------------------------------------------------------------

/// The network list manager's events: every one asks the worker for a new read.
#[implement(INetworkListManagerEvents, INetworkConnectionEvents)]
struct NetworkEvents {
    jobs: Sender<Job>,
}

impl INetworkListManagerEvents_Impl for NetworkEvents_Impl {
    fn ConnectivityChanged(&self, _: NLM_CONNECTIVITY) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh);
        Ok(())
    }
}

impl INetworkConnectionEvents_Impl for NetworkEvents_Impl {
    fn NetworkConnectionConnectivityChanged(&self, _: &GUID, _: NLM_CONNECTIVITY) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh);
        Ok(())
    }
    fn NetworkConnectionPropertyChanged(
        &self,
        _: &GUID,
        _: NLM_CONNECTION_PROPERTY_CHANGE,
    ) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
