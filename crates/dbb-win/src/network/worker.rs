//! The worker: the list manager's `Core`, the system behind the `Backend` trait, and the loop that reads and publishes.

use std::sync::mpsc::{Receiver, Sender};

use windows::{
    core::{Interface, Result, GUID},
    Win32::{
        Foundation::E_FAIL,
        NetworkManagement::IpHelper::{
            GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
            GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, IP_ADAPTER_ADDRESSES_LH,
        },
        Networking::{
            NetworkListManager::{
                INetworkConnection, INetworkConnectionEvents, INetworkListManager,
                INetworkListManagerEvents, NetworkListManager,
            },
            WinSock::AF_UNSPEC,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IConnectionPoint,
            IConnectionPointContainer, CLSCTX_ALL, COINIT_MULTITHREADED,
        },
    },
};

use super::state::{
    arrange, attempt_done, attempt_failed, bars, classify, connectivity_of, guid_string, pick,
    Attempt, Candidate, Kind, State,
};
use super::wlan::{Backup, Wlan};
use super::{publish, Job, NetworkEvents};

struct Core {
    manager: INetworkListManager,
    /// The event subscriptions of the network list manager: the connection point and the cookie to undo it.
    subscriptions: Vec<(IConnectionPoint, u32)>,
    jobs: Sender<Job>,
    wlan: Option<Wlan>,
    /// The Wi-Fi side was synced since the last read (a scan request does it): the read does not do it again.
    synced: bool,
}

impl Core {
    /// Binds the list manager and subscribes to its events. An error when it cannot be created or when no
    /// subscription worked (it would answer reads but never wake the worker).
    fn new(jobs: Sender<Job>) -> Result<Self> {
        // SAFETY: plain COM calls on this MTA thread; the subscriptions are undone by `Drop`.
        let manager: INetworkListManager =
            unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)? };
        let sink: INetworkListManagerEvents = NetworkEvents { jobs: jobs.clone() }.into();
        let container: IConnectionPointContainer = manager.cast()?;
        let mut subscriptions = Vec::new();
        for iid in [
            INetworkListManagerEvents::IID,
            INetworkConnectionEvents::IID,
        ] {
            // SAFETY: as above; the sink implements both interfaces, the connection point asks for the one it needs.
            let point = unsafe { container.FindConnectionPoint(&iid) };
            match point {
                Ok(point) => match unsafe { point.Advise(&sink) } {
                    Ok(cookie) => subscriptions.push((point, cookie)),
                    Err(e) => log::warn!("network: no events from {iid:?}: {e}"),
                },
                Err(e) => log::warn!("network: no connection point {iid:?}: {e}"),
            }
        }
        if subscriptions.is_empty() {
            return Err(E_FAIL.into());
        }
        Ok(Self {
            manager,
            subscriptions,
            jobs,
            wlan: None,
            synced: false,
        })
    }

    /// The Wi-Fi side: opened when it was not (a service that started late, an adapter plugged in), its adapters read.
    /// A handle that fails (the WLAN service restarted) is dropped and opened again once; when that fails too the Wi-Fi
    /// side is off until the next read.
    fn sync_wlan(&mut self) {
        for _ in 0..2 {
            if self.wlan.is_none() {
                self.wlan = Wlan::open(&self.jobs);
            }
            match self.wlan.as_mut().map(Wlan::enumerate) {
                Some(false) => self.wlan = None,
                _ => return,
            }
        }
    }

    fn candidates(&self) -> Vec<Candidate> {
        let adapters = adapter_types();
        let mut out = Vec::new();
        // SAFETY: plain COM calls; every interface is owned by this scope.
        unsafe {
            let Ok(connections) = self.manager.GetNetworkConnections() else {
                return out;
            };
            loop {
                let mut item: [Option<INetworkConnection>; 1] = [None];
                let mut fetched = 0u32;
                if connections.Next(&mut item, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(connection) = item[0].take() else {
                    break;
                };
                let connectivity = connectivity_of(connection.GetConnectivity().map_or(0, |c| c.0));
                let if_type = connection
                    .GetAdapterId()
                    .ok()
                    .map(|g| guid_string(&g))
                    .and_then(|id| {
                        adapters
                            .iter()
                            .find(|(name, _)| name.eq_ignore_ascii_case(&id))
                            .map(|(_, t)| *t)
                    });
                let (kind, physical) = if_type.map_or((Kind::Wired, false), classify);
                let name = connection
                    .GetNetwork()
                    .and_then(|n| n.GetName())
                    .map(|n| n.to_string())
                    .unwrap_or_default();
                out.push(Candidate {
                    connectivity,
                    kind,
                    physical,
                    name,
                });
            }
        }
        out
    }

    /// `None` when the network list manager does not answer (its service restarted): the caller binds again. `wanted`:
    /// the popover is open, the list is read too.
    fn read(&mut self, wanted: bool) -> Option<State> {
        if !std::mem::take(&mut self.synced) {
            self.sync_wlan();
        }
        // SAFETY: plain COM call.
        let flags = match unsafe { self.manager.GetConnectivity() } {
            Ok(c) => c.0,
            Err(e) => {
                log::warn!("network: reading the connectivity: {e}");
                return None;
            }
        };
        let candidates = self.candidates();
        let chosen = pick(&candidates);
        let mut state = State {
            available: true,
            connectivity: connectivity_of(flags),
            kind: chosen.map(|c| c.kind),
            name: chosen.map(|c| c.name.clone()).unwrap_or_default(),
            wifi_adapter: self.wlan.as_ref().is_some_and(|w| !w.interfaces.is_empty()),
            ..State::empty()
        };
        if state.kind == Some(Kind::WiFi) {
            if let Some((ssid, quality)) = self.wlan.as_ref().and_then(Wlan::link) {
                state.bars = bars(quality);
                if !ssid.is_empty() {
                    state.name = ssid;
                }
            }
        }
        if wanted {
            state.listed = true;
            state.networks = arrange(self.wlan.as_ref().map(Wlan::networks).unwrap_or_default());
        }
        Some(state)
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        for (point, cookie) in self.subscriptions.drain(..) {
            // SAFETY: unregisters a subscription made by `Core::new`.
            let _ = unsafe { point.Unadvise(cookie) };
        }
        self.wlan = None;
    }
}

/// The adapters of the system: `AdapterName` (the guid in braces) and `IfType`.
fn adapter_types() -> Vec<(String, u32)> {
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    // The buffer is as large as the system says; the table can grow between the two calls, so it is asked a few times.
    let mut size = 16 * 1024u32;
    for _ in 0..3 {
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let head = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        // SAFETY: `buffer` is `size` bytes (8-aligned, as the structure wants); the list it holds is read inside it.
        let rc = unsafe {
            GetAdaptersAddresses(u32::from(AF_UNSPEC.0), flags, None, Some(head), &mut size)
        };
        match rc {
            0 => {
                let mut out = Vec::new();
                let mut next = head as *const IP_ADAPTER_ADDRESSES_LH;
                while !next.is_null() {
                    // SAFETY: the chain lives in `buffer` and ends with a null `Next`.
                    let a = unsafe { &*next };
                    if let Ok(name) = unsafe { a.AdapterName.to_string() } {
                        out.push((name, a.IfType));
                    }
                    next = a.Next;
                }
                return out;
            }
            // ERROR_BUFFER_OVERFLOW: `size` now says how much it needs.
            111 => {}
            _ => break,
        }
    }
    Vec::new()
}

/// What the worker's loop needs from the system (a fake in the tests).
pub(super) trait Backend {
    /// Binds the system's objects again (the old ones are dropped first). `false`: not possible now.
    fn bind(&mut self) -> bool;
    /// The state; `wanted`: with the list. `None` when nothing is bound or the list manager does not answer.
    fn read(&mut self, wanted: bool) -> Option<State>;
    /// Asks the adapters for a scan (and reads the adapters once; the next [`read`](Self::read) does not).
    fn scan(&mut self);
    /// `true` when the system took the connect request.
    fn connect(&mut self, interface: &GUID, profile: &str) -> bool;
}

/// The real system: the list manager and the WLAN handle, and the backup wake that outlives them.
pub(super) struct System {
    jobs: Sender<Job>,
    core: Option<Core>,
    _backup: Option<Backup>,
}

impl System {
    fn new(jobs: Sender<Job>) -> Self {
        let backup = Backup::new(&jobs);
        Self {
            jobs,
            core: None,
            _backup: backup,
        }
    }
}

impl Backend for System {
    fn bind(&mut self) -> bool {
        // The WLAN side survives (it has its own recovery); the list manager's objects and subscriptions do not.
        let wlan = self.core.take().and_then(|mut c| c.wlan.take());
        match Core::new(self.jobs.clone()) {
            Ok(mut core) => {
                core.wlan = wlan;
                self.core = Some(core);
                true
            }
            Err(e) => {
                log::warn!("network: no network list manager: {e}; the network item is hidden until the next change");
                false
            }
        }
    }

    fn read(&mut self, wanted: bool) -> Option<State> {
        self.core.as_mut()?.read(wanted)
    }

    fn scan(&mut self) {
        if let Some(core) = &mut self.core {
            core.sync_wlan();
            core.synced = true;
            if let Some(w) = &core.wlan {
                w.scan();
            }
        }
    }

    fn connect(&mut self, interface: &GUID, profile: &str) -> bool {
        self.core
            .as_ref()
            .and_then(|c| c.wlan.as_ref())
            .is_some_and(|w| w.connect(interface, profile))
    }
}

/// The worker's loop: applies the queued jobs (a burst is one read), reads, publishes and blocks for the next job. Ends
/// on [`Job::Stop`], when it was stopped meanwhile (`publish` refuses) or when the channel is gone. It never ends
/// because the system is gone: it publishes the empty state and tries to bind again on the next job.
pub(super) fn run(
    generation: u64,
    queue: &Receiver<Job>,
    backend: &mut impl Backend,
    notify: &dyn Fn(),
) {
    let mut published = State::default();
    let mut wanted = false;
    let mut attempt = Attempt::None;
    let mut job = Job::Refresh;
    loop {
        let (mut rebind, mut scan) = (false, false);
        // Every job that is waiting is applied before the one read.
        loop {
            match job {
                Job::Stop => return,
                Job::Refresh => {}
                Job::Backup => rebind = true,
                Job::Scan => {
                    wanted = true;
                    scan = true;
                    attempt = Attempt::None;
                }
                Job::ScanDone => {
                    wanted = false;
                    attempt = Attempt::None;
                    // The list is dropped without waking the UI: nothing shows it any more (`scan_done` cleared the
                    // shared copy already).
                    published.networks.clear();
                    published.listed = false;
                    published.attempt = Attempt::None;
                }
                Job::Connect { interface, profile } => {
                    attempt = if backend.connect(&interface, &profile) {
                        Attempt::Connecting
                    } else {
                        Attempt::Failed
                    };
                }
                Job::Done => attempt = attempt_done(attempt),
                Job::Failed => attempt = attempt_failed(attempt),
            }
            match queue.try_recv() {
                Ok(next) => job = next,
                Err(_) => break,
            }
        }
        if rebind {
            backend.bind();
        }
        if scan {
            backend.scan();
        }
        let mut read = backend.read(wanted);
        if read.is_none() && !rebind && backend.bind() {
            read = backend.read(wanted);
        }
        let mut state = read.unwrap_or_default();
        if !state.available || !wanted {
            attempt = Attempt::None;
        }
        state.attempt = attempt;
        match publish(generation, state) {
            // Stopped meanwhile: nothing is written and nobody is told.
            None => return,
            Some(shown) if shown != published => {
                published = shown;
                notify();
            }
            Some(_) => {}
        }
        // Blocks until a callback or the UI sends a job: no timer, no polling.
        job = match queue.recv() {
            Ok(next) => next,
            Err(_) => return,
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
        // The first read binds (no list manager yet: `read` is `None`, then `bind`).
        run(generation, &queue, &mut system, &*notify);
    }
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}
