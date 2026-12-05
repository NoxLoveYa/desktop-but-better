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
//! profile or handles a password.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};

use windows::{
    core::{implement, Interface, Result, GUID, PCWSTR},
    Win32::{
        Foundation::HANDLE,
        NetworkManagement::{
            IpHelper::{
                GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                GAA_FLAG_SKIP_UNICAST, IP_ADAPTER_ADDRESSES_LH,
            },
            WiFi::{
                dot11_BSS_type_infrastructure, wlan_connection_mode_profile, wlan_interface_state_connected,
                wlan_intf_opcode_current_connection, WlanCloseHandle, WlanConnect, WlanEnumInterfaces, WlanFreeMemory,
                WlanGetAvailableNetworkList, WlanOpenHandle, WlanQueryInterface, WlanRegisterNotification, WlanScan,
                L2_NOTIFICATION_DATA, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
                WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS,
                WLAN_INTERFACE_INFO_LIST, WLAN_NOTIFICATION_SOURCES, WLAN_NOTIFICATION_SOURCE_ACM,
                WLAN_NOTIFICATION_SOURCE_MSM, WLAN_NOTIFICATION_SOURCE_NONE,
            },
        },
        Networking::{
            NetworkListManager::{
                INetworkConnection, INetworkConnectionEvents, INetworkConnectionEvents_Impl, INetworkListManager,
                INetworkListManagerEvents, INetworkListManagerEvents_Impl, NetworkListManager, NLM_CONNECTION_PROPERTY_CHANGE,
                NLM_CONNECTIVITY,
            },
            WinSock::AF_UNSPEC,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IConnectionPoint, IConnectionPointContainer, CLSCTX_ALL,
            COINIT_MULTITHREADED,
        },
    },
};

/// The most Wi-Fi networks [`State::networks`] holds.
pub const MAX_NETWORKS: usize = 10;

/// How far the network reaches (the system's own judgement, `NLM_CONNECTIVITY`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Connectivity {
    /// No connection.
    #[default]
    None,
    /// Connected to a network that reaches no internet (or is still being checked).
    Local,
    Internet,
}

/// What kind of adapter carries the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Ethernet, and any other adapter that is not Wi-Fi (a VPN, a mobile broadband modem).
    Wired,
    WiFi,
}

/// One Wi-Fi network in range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    /// Signal quality, 0 to 100.
    pub quality: u32,
    /// The network asks for a key.
    pub secured: bool,
    /// The adapter is connected to it.
    pub connected: bool,
    /// The name of the saved profile (a known network); `None`: never connected from here.
    pub profile: Option<String>,
    /// The Wi-Fi adapter that sees it.
    pub interface: GUID,
}

/// What the top bar and the popover show.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// The system's network list manager answers. `false`: the item stays hidden.
    pub available: bool,
    pub connectivity: Connectivity,
    /// The kind of the connection the item shows; `None` without a connection.
    pub kind: Option<Kind>,
    /// The network's name (the SSID for Wi-Fi).
    pub name: String,
    /// The PC has a Wi-Fi adapter.
    pub wifi_adapter: bool,
    /// Signal of the Wi-Fi connection in bars, 0 to 3 ([`bars`]).
    pub bars: u8,
    /// The list was read (only between [`scan`] and [`scan_done`]).
    pub listed: bool,
    /// The Wi-Fi networks in range, strongest first, at most [`MAX_NETWORKS`] ([`arrange`]).
    pub networks: Vec<WifiNetwork>,
}

impl State {
    const fn empty() -> Self {
        Self {
            available: false,
            connectivity: Connectivity::None,
            kind: None,
            name: String::new(),
            wifi_adapter: false,
            bars: 0,
            listed: false,
            networks: Vec::new(),
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::empty()
    }
}

// --- pure parts ---------------------------------------------------------------------------------------------------

/// The bars (0 to 3) of a signal quality (0 to 100). [U: taste] Under 20 % is a dot only, then a third each.
pub fn bars(quality: u32) -> u8 {
    match quality {
        0..=19 => 0,
        20..=44 => 1,
        45..=69 => 2,
        _ => 3,
    }
}

/// `NLM_CONNECTIVITY` flags as [`Connectivity`]: any internet bit is internet; any other bit (local network, subnet, "no
/// traffic") is local; none is no connection.
pub fn connectivity_of(flags: i32) -> Connectivity {
    const INTERNET: i32 = 64 | 1024;
    if flags & INTERNET != 0 {
        Connectivity::Internet
    } else if flags != 0 {
        Connectivity::Local
    } else {
        Connectivity::None
    }
}

/// `IfType` of an adapter: 6 Ethernet, 71 Wi-Fi (IEEE 802.11); `physical` is false for what is neither (a VPN, a tunnel,
/// a virtual switch, loopback), which loses against a physical adapter of the same reach.
fn classify(if_type: u32) -> (Kind, bool) {
    match if_type {
        71 => (Kind::WiFi, true),
        6 => (Kind::Wired, true),
        // Mobile broadband.
        243 | 244 => (Kind::Wired, true),
        _ => (Kind::Wired, false),
    }
}

/// One connection of the network list manager, with the adapter it runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate {
    connectivity: Connectivity,
    kind: Kind,
    physical: bool,
    name: String,
}

/// The connection the item shows: the one that reaches farthest, then a physical adapter over a virtual one, then wired
/// over Wi-Fi (Windows prefers the wired route). The first of equals wins.
fn pick(candidates: &[Candidate]) -> Option<&Candidate> {
    let key = |c: &Candidate| (c.connectivity, c.physical, c.kind == Kind::Wired);
    let mut best: Option<&Candidate> = None;
    for c in candidates.iter().filter(|c| c.connectivity != Connectivity::None) {
        if best.is_none_or(|b| key(c) > key(b)) {
            best = Some(c);
        }
    }
    best
}

/// The list the popover shows: one entry per SSID (the connected, then the known, then the strongest one), strongest
/// first (ties by name), at most [`MAX_NETWORKS`]; the connected network stays in even when it is not among the
/// strongest. Hidden networks (no name) are left out.
pub fn arrange(list: Vec<WifiNetwork>) -> Vec<WifiNetwork> {
    let rank = |n: &WifiNetwork| (n.connected, n.profile.is_some(), n.quality);
    let mut unique: Vec<WifiNetwork> = Vec::new();
    for n in list.into_iter().filter(|n| !n.ssid.is_empty()) {
        match unique.iter_mut().find(|u| u.ssid == n.ssid) {
            Some(u) if rank(&n) > rank(u) => *u = n,
            Some(_) => {}
            None => unique.push(n),
        }
    }
    unique.sort_by(|a, b| b.quality.cmp(&a.quality).then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase())));
    if unique.len() > MAX_NETWORKS {
        let connected = unique.iter().position(|n| n.connected).filter(|i| *i >= MAX_NETWORKS).map(|i| unique[i].clone());
        unique.truncate(MAX_NETWORKS);
        if let Some(c) = connected {
            unique[MAX_NETWORKS - 1] = c;
        }
    }
    unique
}

/// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`, the form of `IP_ADAPTER_ADDRESSES::AdapterName`.
fn guid_string(g: &GUID) -> String {
    let d = g.data4;
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

/// An SSID as text (lossy: an SSID is bytes, mostly UTF-8).
fn ssid_text(len: u32, bytes: &[u8; 32]) -> String {
    String::from_utf8_lossy(&bytes[..(len as usize).min(32)]).trim().to_string()
}

/// What a WLAN notification means for the worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    /// The connection or its signal changed: read the state.
    Link,
    /// The list of networks changed: read the state when the popover is open.
    List,
    /// Nothing the item shows.
    No,
}

/// The wake of a WLAN notification (`source` is a `WLAN_NOTIFICATION_SOURCE_*` value, `code` the source's own code).
fn wake_for(source: u32, code: u32) -> Wake {
    if source == WLAN_NOTIFICATION_SOURCE_ACM.0 {
        match code {
            // connection_complete, disconnected, interface_arrival, interface_removal
            10 | 21 | 13 | 14 => Wake::Link,
            // scan_complete, scan_fail, network_not_available, network_available
            7 | 8 | 18 | 19 => Wake::List,
            _ => Wake::No,
        }
    } else if source == WLAN_NOTIFICATION_SOURCE_MSM.0 {
        match code {
            // connected, radio_state_change, signal_quality_change, disconnected
            4 | 7 | 8 | 10 => Wake::Link,
            _ => Wake::No,
        }
    } else {
        Wake::No
    }
}

// --- the service --------------------------------------------------------------------------------------------------

enum Job {
    Refresh,
    /// The popover opened: read the list, ask for a scan.
    Scan,
    /// The popover closed.
    ScanDone,
    Connect { interface: GUID, profile: String },
    Stop,
}

struct Service {
    jobs: Sender<Job>,
    /// The worker's generation (`GENERATION` when it started).
    generation: u64,
}

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static STATE: Mutex<State> = Mutex::new(State::empty());
/// Counts starts and stops. A worker writes the state and calls `notify` only while the number is the one it started
/// with, so a worker that was stopped (and may hang in a system call for a while) can never publish again, and
/// [`stop`] does not wait for it.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Between [`scan`] and [`scan_done`]: the callbacks of the list wake the worker only then.
static LIST_WANTED: AtomicBool = AtomicBool::new(false);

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
    *service = Some(Service { jobs, generation });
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
    LIST_WANTED.store(false, Ordering::Release);
    *lock(&STATE) = State::default();
}

/// The worker of `generation` ends (its start failed or its service broke twice): the service is forgotten, so
/// [`start`] can spawn another. Does nothing when a stop or a newer start came first.
fn retire(generation: u64) {
    let mut service = lock(&SERVICE);
    if service.as_ref().is_some_and(|s| s.generation == generation) {
        *service = None;
    }
}

/// Publishes `state` for the worker of `generation` and returns what was written; `None` (nothing written) when the
/// worker was stopped meanwhile. The list is dropped when nothing asks for it any more (the popover closed after the
/// read began).
fn publish(generation: u64, mut state: State) -> Option<State> {
    if !LIST_WANTED.load(Ordering::Acquire) {
        state.networks.clear();
        state.listed = false;
    }
    let mut shared = lock(&STATE);
    if GENERATION.load(Ordering::Acquire) != generation {
        return None;
    }
    *shared = state.clone();
    Some(state)
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

fn send(job: Job) -> bool {
    lock(&SERVICE).as_ref().is_some_and(|s| s.jobs.send(job).is_ok())
}

/// The popover opened: the worker reads the list of Wi-Fi networks and asks the adapters for a scan, and keeps the list
/// up to date until [`scan_done`]. No effect while the worker does not run.
pub fn scan() {
    LIST_WANTED.store(true, Ordering::Release);
    if !send(Job::Scan) {
        LIST_WANTED.store(false, Ordering::Release);
    }
}

/// The popover closed: the list is dropped and its notifications stop waking the worker.
pub fn scan_done() {
    LIST_WANTED.store(false, Ordering::Release);
    // At once, not when the worker gets to it: the next open must not show this list for a moment.
    {
        let mut shared = lock(&STATE);
        shared.networks.clear();
        shared.listed = false;
    }
    send(Job::ScanDone);
}

/// Connects the adapter of `network` to it with its saved profile. `false` (and nothing happens) for a network without
/// a profile or while the worker does not run.
pub fn connect(network: &WifiNetwork) -> bool {
    match &network.profile {
        Some(profile) => send(Job::Connect { interface: network.interface, profile: profile.clone() }),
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
    fn NetworkConnectionPropertyChanged(&self, _: &GUID, _: NLM_CONNECTION_PROPERTY_CHANGE) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh);
        Ok(())
    }
}

/// The WLAN notification callback (a thread of the WLAN client's pool): sends a job, calls nothing of the WLAN API.
unsafe extern "system" fn on_wlan(data: *mut L2_NOTIFICATION_DATA, context: *mut c_void) {
    if data.is_null() || context.is_null() {
        return;
    }
    // SAFETY: the system hands out its notification for the duration of the call; `context` is the boxed sender that
    // `Wlan::open` registered and frees only after the handle is closed.
    let (n, jobs) = unsafe { (&*data, &*(context as *const Sender<Job>)) };
    match wake_for(n.NotificationSource.0, n.NotificationCode) {
        Wake::Link => {
            let _ = jobs.send(Job::Refresh);
        }
        Wake::List if LIST_WANTED.load(Ordering::Acquire) => {
            let _ = jobs.send(Job::Refresh);
        }
        _ => {}
    }
}

/// The WLAN client handle with our notification registered.
struct Wlan {
    handle: HANDLE,
    /// The sender the callback uses (freed by `Drop`, after the handle is closed).
    context: *mut Sender<Job>,
    /// The Wi-Fi adapters: interface guid and whether it is connected.
    interfaces: Vec<(GUID, bool)>,
}

impl Wlan {
    /// `None` when there is no WLAN service (a PC without a Wi-Fi adapter).
    fn open(jobs: &Sender<Job>) -> Option<Self> {
        let (mut version, mut handle) = (0u32, HANDLE::default());
        // SAFETY: plain calls with valid out pointers; the handle is closed by `Drop`.
        if unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) } != 0 {
            return None;
        }
        let context = Box::into_raw(Box::new(jobs.clone()));
        let sources = WLAN_NOTIFICATION_SOURCES(WLAN_NOTIFICATION_SOURCE_ACM.0 | WLAN_NOTIFICATION_SOURCE_MSM.0);
        // SAFETY: `context` stays valid until `Drop`, which unregisters and closes the handle before freeing it.
        let registered =
            unsafe { WlanRegisterNotification(handle, sources, true, Some(on_wlan), Some(context as *const c_void), None, None) };
        let wlan = Self { handle, context, interfaces: Vec::new() };
        if registered != 0 {
            log::warn!("network: WlanRegisterNotification failed ({registered}); the Wi-Fi signal is read on connectivity changes only");
        }
        Some(wlan)
    }

    /// Reads the adapters (and which are connected) again. `false` when the call failed: the handle is no good any more
    /// (the WLAN service restarted).
    fn enumerate(&mut self) -> bool {
        self.interfaces.clear();
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        // SAFETY: the list is allocated by the system, read inside its `dwNumberOfItems` and freed.
        unsafe {
            if WlanEnumInterfaces(self.handle, None, &mut list) != 0 || list.is_null() {
                return false;
            }
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            self.interfaces = items.iter().map(|i| (i.InterfaceGuid, i.isState == wlan_interface_state_connected)).collect();
            WlanFreeMemory(list as *const c_void);
        }
        true
    }

    /// The SSID and the signal quality of the first connected adapter.
    fn link(&self) -> Option<(String, u32)> {
        self.interfaces.iter().filter(|(_, connected)| *connected).find_map(|(guid, _)| {
            let (mut size, mut data) = (0u32, std::ptr::null_mut::<c_void>());
            // SAFETY: the returned block is a `WLAN_CONNECTION_ATTRIBUTES` for this opcode, read once and freed.
            unsafe {
                let rc = WlanQueryInterface(self.handle, guid, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None);
                if rc != 0 || data.is_null() {
                    return None;
                }
                let a = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                let ssid = &a.wlanAssociationAttributes.dot11Ssid;
                let link = (ssid_text(ssid.uSSIDLength, &ssid.ucSSID), a.wlanAssociationAttributes.wlanSignalQuality);
                WlanFreeMemory(data);
                Some(link)
            }
        })
    }

    /// The visible networks of every adapter, unsorted.
    fn networks(&self) -> Vec<WifiNetwork> {
        let mut all = Vec::new();
        for (guid, _) in &self.interfaces {
            let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            // SAFETY: the list is allocated by the system, read inside its `dwNumberOfItems` and freed.
            unsafe {
                if WlanGetAvailableNetworkList(self.handle, guid, 0, None, &mut list) != 0 || list.is_null() {
                    continue;
                }
                let items = std::slice::from_raw_parts((*list).Network.as_ptr(), (*list).dwNumberOfItems as usize);
                for n in items.iter().filter(|n| n.dot11BssType == dot11_BSS_type_infrastructure) {
                    let profile_len = n.strProfileName.iter().position(|c| *c == 0).unwrap_or(n.strProfileName.len());
                    let profile = (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && profile_len > 0)
                        .then(|| String::from_utf16_lossy(&n.strProfileName[..profile_len]));
                    all.push(WifiNetwork {
                        ssid: ssid_text(n.dot11Ssid.uSSIDLength, &n.dot11Ssid.ucSSID),
                        quality: n.wlanSignalQuality.min(100),
                        secured: n.bSecurityEnabled.as_bool(),
                        connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                        profile,
                        interface: *guid,
                    });
                }
                WlanFreeMemory(list as *const c_void);
            }
        }
        all
    }

    /// Asks every adapter for a scan (the system limits how often it really scans).
    fn scan(&self) {
        for (guid, _) in &self.interfaces {
            // SAFETY: plain call; the result only says whether the request was accepted.
            let rc = unsafe { WlanScan(self.handle, guid, None, None, None) };
            if rc != 0 {
                log::debug!("network: WlanScan returned {rc}");
            }
        }
    }

    fn connect(&self, interface: &GUID, profile: &str) {
        let wide: Vec<u16> = profile.encode_utf16().chain([0]).collect();
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(wide.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        // SAFETY: `params` and the profile name outlive the call; the call only starts the connection.
        let rc = unsafe { WlanConnect(self.handle, interface, &params, None) };
        if rc != 0 {
            log::warn!("network: WlanConnect to profile {profile:?} returned {rc}");
        }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        // SAFETY: unregisters, then closes the handle (no callback runs after that), then frees what the callback read.
        unsafe {
            let _ = WlanRegisterNotification(self.handle, WLAN_NOTIFICATION_SOURCE_NONE, true, None, None, None, None);
            WlanCloseHandle(self.handle, None);
            drop(Box::from_raw(self.context));
        }
    }
}

struct Core {
    manager: INetworkListManager,
    /// The event subscriptions of the network list manager: the connection point and the cookie to undo it.
    subscriptions: Vec<(IConnectionPoint, u32)>,
    jobs: Sender<Job>,
    wlan: Option<Wlan>,
    wanted: bool,
}

impl Core {
    fn new(jobs: Sender<Job>) -> Result<Self> {
        // SAFETY: plain COM calls on this MTA thread; the subscriptions are undone by `Drop`.
        let manager: INetworkListManager = unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)? };
        let sink: INetworkListManagerEvents = NetworkEvents { jobs: jobs.clone() }.into();
        let container: IConnectionPointContainer = manager.cast()?;
        let mut subscriptions = Vec::new();
        for iid in [INetworkListManagerEvents::IID, INetworkConnectionEvents::IID] {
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
        Ok(Self { manager, subscriptions, jobs, wlan: None, wanted: false })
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
            let Ok(connections) = self.manager.GetNetworkConnections() else { return out };
            loop {
                let mut item: [Option<INetworkConnection>; 1] = [None];
                let mut fetched = 0u32;
                if connections.Next(&mut item, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(connection) = item[0].take() else { break };
                let connectivity = connectivity_of(connection.GetConnectivity().map_or(0, |c| c.0));
                let if_type = connection
                    .GetAdapterId()
                    .ok()
                    .map(|g| guid_string(&g))
                    .and_then(|id| adapters.iter().find(|(name, _)| name.eq_ignore_ascii_case(&id)).map(|(_, t)| *t));
                let (kind, physical) = if_type.map_or((Kind::Wired, false), classify);
                let name = connection.GetNetwork().and_then(|n| n.GetName()).map(|n| n.to_string()).unwrap_or_default();
                out.push(Candidate { connectivity, kind, physical, name });
            }
        }
        out
    }

    /// `None` when the network list manager does not answer (its service restarted): the caller binds again.
    fn read(&mut self) -> Option<State> {
        self.sync_wlan();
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
        if self.wanted {
            state.listed = true;
            state.networks = arrange(self.wlan.as_ref().map(Wlan::networks).unwrap_or_default());
        }
        Some(state)
    }

    /// [`read`](Self::read); when the list manager does not answer, its objects are made again once (the subscriptions
    /// of the old ones went with the service) and read again.
    fn read_or_rebind(&mut self) -> Option<State> {
        if let Some(state) = self.read() {
            return Some(state);
        }
        let mut fresh = Core::new(self.jobs.clone()).ok()?;
        fresh.wanted = self.wanted;
        *self = fresh;
        self.read()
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
    let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    // The buffer is as large as the system says; the table can grow between the two calls, so it is asked a few times.
    let mut size = 16 * 1024u32;
    for _ in 0..3 {
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let head = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        // SAFETY: `buffer` is `size` bytes (8-aligned, as the structure wants); the list it holds is read inside it.
        let rc = unsafe { GetAdaptersAddresses(u32::from(AF_UNSPEC.0), flags, None, Some(head), &mut size) };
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

fn worker(generation: u64, queue: Receiver<Job>, jobs: Sender<Job>, notify: Box<dyn Fn() + Send>) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    match Core::new(jobs) {
        Ok(mut core) => {
            let mut published = State::default();
            let mut job = Job::Refresh;
            loop {
                match job {
                    Job::Stop => break,
                    Job::Refresh => {}
                    Job::Scan => {
                        core.wanted = true;
                        core.sync_wlan();
                        if let Some(w) = &core.wlan {
                            w.scan();
                        }
                    }
                    Job::ScanDone => {
                        core.wanted = false;
                        // The list is dropped without waking the UI: nothing shows it any more (`scan_done` cleared
                        // the shared copy already).
                        published.networks.clear();
                        published.listed = false;
                    }
                    Job::Connect { interface, profile } => {
                        if let Some(w) = &core.wlan {
                            w.connect(&interface, &profile);
                        }
                    }
                }
                let Some(state) = core.read_or_rebind() else {
                    // The system's network service does not come back: the item goes, and `start` can try again.
                    log::warn!("network: the network list manager is gone; the network item is hidden");
                    if published != State::default() && publish(generation, State::default()).is_some() {
                        notify();
                    }
                    retire(generation);
                    break;
                };
                match publish(generation, state) {
                    // Stopped meanwhile: nothing is written and nobody is told.
                    None => break,
                    Some(shown) if shown != published => {
                        published = shown;
                        notify();
                    }
                    Some(_) => {}
                }
                // Blocks until a callback or the UI sends a job: no timer, no polling.
                job = match queue.recv() {
                    Ok(j) => j,
                    Err(_) => break,
                };
            }
        }
        Err(e) => {
            log::warn!("network: no network list manager: {e}; the network item stays hidden");
            retire(generation);
        }
    }
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// The service is one per process: the tests that start or stop it run one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn wifi(ssid: &str, quality: u32) -> WifiNetwork {
        WifiNetwork { ssid: ssid.into(), quality, secured: true, connected: false, profile: None, interface: GUID::zeroed() }
    }

    fn candidate(connectivity: Connectivity, kind: Kind, physical: bool, name: &str) -> Candidate {
        Candidate { connectivity, kind, physical, name: name.into() }
    }

    #[test]
    fn the_quality_maps_to_bars_in_thirds_with_a_dot_for_a_weak_signal() {
        let at = |q| bars(q);
        assert_eq!((at(0), at(19), at(20), at(44), at(45), at(69), at(70), at(100)), (0, 0, 1, 1, 2, 2, 3, 3));
        assert_eq!(bars(1000), 3, "a value over 100 is still the top");
    }

    #[test]
    fn the_flags_say_internet_local_or_none() {
        assert_eq!(connectivity_of(0), Connectivity::None);
        assert_eq!(connectivity_of(64), Connectivity::Internet);
        assert_eq!(connectivity_of(1024), Connectivity::Internet);
        assert_eq!(connectivity_of(64 | 32), Connectivity::Internet);
        assert_eq!(connectivity_of(32), Connectivity::Local);
        assert_eq!(connectivity_of(16 | 256), Connectivity::Local, "subnet only");
        assert_eq!(connectivity_of(1), Connectivity::Local, "no traffic");
        assert!(Connectivity::None < Connectivity::Local && Connectivity::Local < Connectivity::Internet);
    }

    #[test]
    fn the_adapter_type_decides_wired_or_wifi_and_whether_it_is_physical() {
        assert_eq!(classify(6), (Kind::Wired, true));
        assert_eq!(classify(71), (Kind::WiFi, true));
        assert_eq!(classify(243), (Kind::Wired, true));
        // PPP, a tunnel, loopback: not physical.
        for t in [23, 131, 24, 53, 0] {
            assert_eq!(classify(t), (Kind::Wired, false), "{t}");
        }
    }

    #[test]
    fn the_shown_connection_reaches_farthest_then_is_physical_then_wired() {
        use Connectivity::{Internet, Local, None as Off};
        assert!(pick(&[]).is_none());
        assert!(pick(&[candidate(Off, Kind::Wired, true, "x")]).is_none(), "nothing connected");
        let wifi_net = candidate(Internet, Kind::WiFi, true, "home");
        let wired = candidate(Internet, Kind::Wired, true, "Network");
        let vpn = candidate(Internet, Kind::Wired, false, "vpn");
        let local = candidate(Local, Kind::Wired, true, "lab");
        assert_eq!(pick(&[wifi_net.clone(), wired.clone()]), Some(&wired), "wired over Wi-Fi");
        assert_eq!(pick(&[wired.clone(), wifi_net.clone()]), Some(&wired));
        assert_eq!(pick(&[vpn.clone(), wifi_net.clone()]), Some(&wifi_net), "a virtual adapter loses");
        assert_eq!(pick(&[local.clone(), wifi_net.clone()]), Some(&wifi_net), "internet over local");
        assert_eq!(pick(std::slice::from_ref(&local)), Some(&local));
    }

    #[test]
    fn the_list_is_strongest_first_one_per_name_and_limited() {
        let list = vec![wifi("b", 40), wifi("a", 40), wifi("far", 5), wifi("near", 90), wifi("", 99), wifi("a", 10)];
        let names: Vec<_> = arrange(list).into_iter().map(|n| n.ssid).collect();
        assert_eq!(names, ["near", "a", "b", "far"], "ties by name; the hidden network is out; one entry per name");

        let many: Vec<_> = (0..25).map(|i| wifi(&format!("net{i:02}"), 100 - i)).collect();
        let out = arrange(many);
        assert_eq!(out.len(), MAX_NETWORKS);
        assert_eq!((out[0].ssid.as_str(), out[9].ssid.as_str()), ("net00", "net09"));
    }

    #[test]
    fn the_connected_network_survives_the_limit_and_duplicates_keep_the_best() {
        let mut many: Vec<_> = (0..25).map(|i| wifi(&format!("net{i:02}"), 100 - i)).collect();
        many[24].connected = true;
        let out = arrange(many);
        assert_eq!(out.len(), MAX_NETWORKS);
        assert_eq!(out[MAX_NETWORKS - 1].ssid, "net24");
        assert!(out[MAX_NETWORKS - 1].connected);

        // Two entries of one name: the connected one wins over a stronger one.
        let mut a = wifi("home", 30);
        a.connected = true;
        let b = wifi("home", 80);
        let out = arrange(vec![b, a]);
        assert_eq!(out.len(), 1);
        assert!(out[0].connected);
        // Then the one with a profile.
        let mut known = wifi("cafe", 20);
        known.profile = Some("cafe".into());
        let out = arrange(vec![wifi("cafe", 60), known]);
        assert_eq!(out[0].profile.as_deref(), Some("cafe"));
    }

    #[test]
    fn a_guid_prints_as_the_adapter_name_does() {
        let g = GUID::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        assert_eq!(guid_string(&g), "{01234567-89AB-CDEF-0123-456789ABCDEF}");
    }

    #[test]
    fn an_ssid_is_cut_at_its_length() {
        let mut bytes = [0u8; 32];
        bytes[..4].copy_from_slice(b"home");
        bytes[4..8].copy_from_slice(b"JUNK");
        assert_eq!(ssid_text(4, &bytes), "home");
        assert_eq!(ssid_text(0, &bytes), "");
        assert_eq!(ssid_text(99, &[b'a'; 32]).len(), 32, "a length past the buffer is cut");
        bytes[..2].copy_from_slice(&[0xff, 0xfe]);
        assert!(!ssid_text(2, &bytes).is_empty(), "invalid UTF-8 is replaced, not dropped");
    }

    #[test]
    fn the_notifications_that_matter_wake_the_worker() {
        let acm = WLAN_NOTIFICATION_SOURCE_ACM.0;
        let msm = WLAN_NOTIFICATION_SOURCE_MSM.0;
        for code in [10, 21, 13, 14] {
            assert_eq!(wake_for(acm, code), Wake::Link, "acm {code}");
        }
        for code in [7, 8, 18, 19] {
            assert_eq!(wake_for(acm, code), Wake::List, "acm {code}");
        }
        for code in [4, 7, 8, 10] {
            assert_eq!(wake_for(msm, code), Wake::Link, "msm {code}");
        }
        // Profile changes, connection start, other sources: nothing the item shows.
        assert_eq!(wake_for(acm, 15), Wake::No);
        assert_eq!(wake_for(acm, 9), Wake::No);
        assert_eq!(wake_for(msm, 1), Wake::No);
        assert_eq!(wake_for(0x4, 10), Wake::No);
    }

    #[test]
    fn nothing_is_sent_while_the_service_does_not_run() {
        let _one = lock(&ONE_AT_A_TIME);
        stop();
        scan();
        scan_done();
        assert!(!connect(&WifiNetwork { profile: Some("p".into()), ..wifi("x", 50) }));
        assert!(!connect(&wifi("x", 50)), "no profile: nothing to connect with");
        assert_eq!(state(), State::default());
        assert!(!running());
    }

    /// Opens the list as the popover does (a scan request, then the list; nothing is connected) and prints it. Run by
    /// hand: `cargo test -p dbb-win lists_the_wifi_networks -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks the Wi-Fi adapter for a scan"]
    fn lists_the_wifi_networks_like_the_popover() {
        let _one = lock(&ONE_AT_A_TIME);
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        start(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        })
        .expect("the worker starts");
        scan();
        let begun = Instant::now();
        while !state().listed && begun.elapsed() < Duration::from_millis(5000) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let s = state();
        println!("network state: {s:?}\nwoke the UI {} times", count.load(Ordering::SeqCst));
        assert!(s.networks.len() <= MAX_NETWORKS);
        if s.wifi_adapter {
            assert!(s.listed, "the list was read");
        } else {
            assert!(s.networks.is_empty());
        }
        scan_done();
        assert!(state().networks.is_empty() && !state().listed);
        stop();
    }

    /// Starts the real service (read only: nothing is connected or scanned), waits for its first read and stops it.
    #[test]
    fn the_service_reads_the_system_and_stops_cleanly() {
        let _one = lock(&ONE_AT_A_TIME);
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        start(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        })
        .expect("the worker starts");
        assert!(running());
        assert!(start(|| {}).is_ok(), "a second start changes nothing");
        let begun = Instant::now();
        while count.load(Ordering::SeqCst) == 0 && begun.elapsed() < Duration::from_millis(3000) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let s = state();
        println!("network state: {s:?}");
        assert!(s.available, "the network list manager answers: {s:?}");
        assert!(s.networks.is_empty() && !s.listed, "no list before a scan was asked for");
        assert!(s.bars <= 3);
        if s.connectivity == Connectivity::None {
            assert_eq!(s.kind, None);
        }
        stop();
        assert!(!running());
        assert_eq!(state(), State::default());
    }
}
