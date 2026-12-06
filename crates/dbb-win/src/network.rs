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

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};

use windows::{
    core::{implement, Interface, Result, GUID, PCWSTR},
    Win32::{
        Foundation::{E_FAIL, HANDLE},
        NetworkManagement::{
            IpHelper::{
                CancelMibChangeNotify2, GetAdaptersAddresses, NotifyNetworkConnectivityHintChange,
                GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                GAA_FLAG_SKIP_UNICAST, IP_ADAPTER_ADDRESSES_LH,
            },
            WiFi::{
                dot11_BSS_type_infrastructure, wlan_connection_mode_profile,
                wlan_interface_state_connected, wlan_intf_opcode_current_connection,
                WlanCloseHandle, WlanConnect, WlanEnumInterfaces, WlanFreeMemory,
                WlanGetAvailableNetworkList, WlanOpenHandle, WlanQueryInterface,
                WlanRegisterNotification, WlanScan, L2_NOTIFICATION_DATA,
                WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
                WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES,
                WLAN_CONNECTION_NOTIFICATION_DATA, WLAN_CONNECTION_PARAMETERS,
                WLAN_INTERFACE_INFO_LIST, WLAN_NOTIFICATION_SOURCES, WLAN_NOTIFICATION_SOURCE_ACM,
                WLAN_NOTIFICATION_SOURCE_MSM, WLAN_NOTIFICATION_SOURCE_NONE,
            },
        },
        Networking::{
            NetworkListManager::{
                INetworkConnection, INetworkConnectionEvents, INetworkConnectionEvents_Impl,
                INetworkListManager, INetworkListManagerEvents, INetworkListManagerEvents_Impl,
                NetworkListManager, NLM_CONNECTION_PROPERTY_CHANGE, NLM_CONNECTIVITY,
            },
            WinSock::{AF_UNSPEC, NL_NETWORK_CONNECTIVITY_HINT},
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IConnectionPoint,
            IConnectionPointContainer, CLSCTX_ALL, COINIT_MULTITHREADED,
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

/// How the last [`connect`] went; only set while the popover is open (between [`scan`] and [`scan_done`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attempt {
    #[default]
    None,
    /// The system was asked to connect and has not answered yet.
    Connecting,
    /// The system could not connect (the request was refused, or the attempt failed).
    Failed,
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
    /// How the last [`connect`] went (only while the list is wanted).
    pub attempt: Attempt,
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
            attempt: Attempt::None,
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
    for c in candidates
        .iter()
        .filter(|c| c.connectivity != Connectivity::None)
    {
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
    unique.sort_by(|a, b| {
        b.quality
            .cmp(&a.quality)
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    if unique.len() > MAX_NETWORKS {
        let connected = unique
            .iter()
            .position(|n| n.connected)
            .filter(|i| *i >= MAX_NETWORKS)
            .map(|i| unique[i].clone());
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
    String::from_utf8_lossy(&bytes[..(len as usize).min(32)])
        .trim()
        .to_string()
}

/// What a WLAN notification means for the worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    /// The connection or its signal changed: read the state.
    Link,
    /// The signal quality changed (the new quality is in the notification): read only when the bars differ ([`resolve`]).
    Signal,
    /// A connection attempt completed (its reason code is in the notification: not 0 is a failure, [`resolve`]).
    Done,
    /// A connection attempt failed.
    Failed,
    /// The list of networks changed: read the state when the popover is open.
    List,
    /// Nothing the item shows.
    No,
}

/// The wake of a WLAN notification (`source` is a `WLAN_NOTIFICATION_SOURCE_*` value, `code` the source's own code).
fn wake_for(source: u32, code: u32) -> Wake {
    if source == WLAN_NOTIFICATION_SOURCE_ACM.0 {
        match code {
            // disconnected, interface_arrival, interface_removal
            21 | 13 | 14 => Wake::Link,
            // connection_complete
            10 => Wake::Done,
            // connection_attempt_fail
            11 => Wake::Failed,
            // scan_complete, scan_fail, network_not_available, network_available
            7 | 8 | 18 | 19 => Wake::List,
            _ => Wake::No,
        }
    } else if source == WLAN_NOTIFICATION_SOURCE_MSM.0 {
        match code {
            // connected, radio_state_change, disconnected
            4 | 7 | 10 => Wake::Link,
            // signal_quality_change
            8 => Wake::Signal,
            _ => Wake::No,
        }
    } else {
        Wake::No
    }
}

/// The wake once the notification's data is read: `payload` is the quality of a [`Wake::Signal`] and the reason code of
/// a [`Wake::Done`] (`None`: no data). A signal change that keeps the bars wakes nothing; a completion with a reason
/// code is a failure. `shown_bars` is what the last read showed.
fn resolve(wake: Wake, payload: Option<u32>, shown_bars: u8) -> Wake {
    match (wake, payload) {
        (Wake::Signal, Some(quality)) if bars(quality) == shown_bars => Wake::No,
        (Wake::Signal, _) => Wake::Link,
        (Wake::Done, Some(reason)) if reason != 0 => Wake::Failed,
        (w, _) => w,
    }
}

/// `attempt` once the system said a connection attempt completed.
fn attempt_done(attempt: Attempt) -> Attempt {
    if attempt == Attempt::Connecting {
        Attempt::None
    } else {
        attempt
    }
}

/// `attempt` once the system said a connection attempt failed (an attempt nobody here asked for is not shown).
fn attempt_failed(attempt: Attempt) -> Attempt {
    if attempt == Attempt::Connecting {
        Attempt::Failed
    } else {
        attempt
    }
}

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

/// The WLAN notification callback (a thread of the WLAN client's pool): sends a job, calls nothing of the WLAN API.
unsafe extern "system" fn on_wlan(data: *mut L2_NOTIFICATION_DATA, context: *mut c_void) {
    if data.is_null() || context.is_null() {
        return;
    }
    // SAFETY: the system hands out its notification for the duration of the call; `context` is the boxed sender that
    // `Wlan::open` registered and frees only after the handle is closed.
    let (n, jobs) = unsafe { (&*data, &*(context as *const Sender<Job>)) };
    let wake = wake_for(n.NotificationSource.0, n.NotificationCode);
    let has = |size: usize| !n.pData.is_null() && n.dwDataSize as usize >= size;
    // SAFETY: `pData` holds `dwDataSize` bytes for the duration of the call; a signal change carries the quality (a
    // `WLAN_SIGNAL_QUALITY`, a ULONG), a completion a `WLAN_CONNECTION_NOTIFICATION_DATA`.
    let payload = match wake {
        Wake::Signal if has(size_of::<u32>()) => {
            Some(unsafe { (n.pData as *const u32).read_unaligned() })
        }
        Wake::Done if has(size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>()) => Some(unsafe {
            std::ptr::addr_of!(
                (*(n.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA)).wlanReasonCode
            )
            .read_unaligned()
        }),
        _ => None,
    };
    let job = match resolve(wake, payload, SHOWN_BARS.load(Ordering::Acquire)) {
        Wake::Link | Wake::Signal => Some(Job::Refresh),
        Wake::Done => Some(Job::Done),
        Wake::Failed => Some(Job::Failed),
        Wake::List if LIST_WANTED.load(Ordering::Acquire) => Some(Job::Refresh),
        Wake::List | Wake::No => None,
    };
    if let Some(job) = job {
        let _ = jobs.send(job);
    }
}

/// The backup wake source: the connectivity hint of the IP helper changes (a connection came or went), whatever state
/// the network list manager's service is in. The callback only sends a job.
struct Backup {
    handle: HANDLE,
    /// The sender the callback uses (freed by `Drop`, after the notification is cancelled).
    context: *mut Sender<Job>,
}

unsafe extern "system" fn on_hint(context: *const c_void, _: NL_NETWORK_CONNECTIVITY_HINT) {
    if !context.is_null() {
        // SAFETY: `context` is the boxed sender that `Backup::new` registered, freed only after the cancel.
        let _ = unsafe { &*(context as *const Sender<Job>) }.send(Job::Backup);
    }
}

impl Backup {
    /// `None` (logged) when the system refuses: the worker then relies on the list manager's events alone.
    fn new(jobs: &Sender<Job>) -> Option<Self> {
        let context = Box::into_raw(Box::new(jobs.clone()));
        let mut handle = HANDLE::default();
        // SAFETY: `context` stays valid until `Drop` cancels the notification; no initial notification is asked for.
        let rc = unsafe {
            NotifyNetworkConnectivityHintChange(
                Some(on_hint),
                Some(context as *const c_void),
                false,
                &mut handle,
            )
        };
        if rc.0 != 0 {
            log::warn!(
                "network: NotifyNetworkConnectivityHintChange failed ({}); no backup wake",
                rc.0
            );
            // SAFETY: nothing registered the pointer.
            drop(unsafe { Box::from_raw(context) });
            return None;
        }
        Some(Self { handle, context })
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        // SAFETY: the cancel returns after the last callback ran; only then is the sender freed.
        unsafe {
            let _ = CancelMibChangeNotify2(self.handle);
            drop(Box::from_raw(self.context));
        }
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
        let sources = WLAN_NOTIFICATION_SOURCES(
            WLAN_NOTIFICATION_SOURCE_ACM.0 | WLAN_NOTIFICATION_SOURCE_MSM.0,
        );
        // SAFETY: `context` stays valid until `Drop`, which unregisters and closes the handle before freeing it.
        let registered = unsafe {
            WlanRegisterNotification(
                handle,
                sources,
                true,
                Some(on_wlan),
                Some(context as *const c_void),
                None,
                None,
            )
        };
        let wlan = Self {
            handle,
            context,
            interfaces: Vec::new(),
        };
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
            let items = std::slice::from_raw_parts(
                (*list).InterfaceInfo.as_ptr(),
                (*list).dwNumberOfItems as usize,
            );
            self.interfaces = items
                .iter()
                .map(|i| (i.InterfaceGuid, i.isState == wlan_interface_state_connected))
                .collect();
            WlanFreeMemory(list as *const c_void);
        }
        true
    }

    /// The SSID and the signal quality of the first connected adapter.
    fn link(&self) -> Option<(String, u32)> {
        self.interfaces
            .iter()
            .filter(|(_, connected)| *connected)
            .find_map(|(guid, _)| {
                let (mut size, mut data) = (0u32, std::ptr::null_mut::<c_void>());
                // SAFETY: the returned block is a `WLAN_CONNECTION_ATTRIBUTES` for this opcode, read once and freed.
                unsafe {
                    let rc = WlanQueryInterface(
                        self.handle,
                        guid,
                        wlan_intf_opcode_current_connection,
                        None,
                        &mut size,
                        &mut data,
                        None,
                    );
                    if rc != 0 || data.is_null() {
                        return None;
                    }
                    let a = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                    let ssid = &a.wlanAssociationAttributes.dot11Ssid;
                    let link = (
                        ssid_text(ssid.uSSIDLength, &ssid.ucSSID),
                        a.wlanAssociationAttributes.wlanSignalQuality,
                    );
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
                if WlanGetAvailableNetworkList(self.handle, guid, 0, None, &mut list) != 0
                    || list.is_null()
                {
                    continue;
                }
                let items = std::slice::from_raw_parts(
                    (*list).Network.as_ptr(),
                    (*list).dwNumberOfItems as usize,
                );
                for n in items
                    .iter()
                    .filter(|n| n.dot11BssType == dot11_BSS_type_infrastructure)
                {
                    let profile_len = n
                        .strProfileName
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(n.strProfileName.len());
                    let profile = (n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0
                        && profile_len > 0)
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

    /// `true` when the system took the request (the result comes as a notification).
    fn connect(&self, interface: &GUID, profile: &str) -> bool {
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
            // The profile name is the network's name: only the code is logged.
            log::warn!("network: WlanConnect returned {rc}");
        }
        rc == 0
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        // SAFETY: unregisters, then closes the handle (no callback runs after that), then frees what the callback read.
        unsafe {
            let _ = WlanRegisterNotification(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_NONE,
                true,
                None,
                None,
                None,
                None,
            );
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
trait Backend {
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
struct System {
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
fn run(generation: u64, queue: &Receiver<Job>, backend: &mut impl Backend, notify: &dyn Fn()) {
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

fn worker(generation: u64, queue: Receiver<Job>, jobs: Sender<Job>, notify: Box<dyn Fn() + Send>) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// The service is one per process: the tests that start or stop it run one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn wifi(ssid: &str, quality: u32) -> WifiNetwork {
        WifiNetwork {
            ssid: ssid.into(),
            quality,
            secured: true,
            connected: false,
            profile: None,
            interface: GUID::zeroed(),
        }
    }

    fn candidate(connectivity: Connectivity, kind: Kind, physical: bool, name: &str) -> Candidate {
        Candidate {
            connectivity,
            kind,
            physical,
            name: name.into(),
        }
    }

    #[test]
    fn the_quality_maps_to_bars_in_thirds_with_a_dot_for_a_weak_signal() {
        let at = |q| bars(q);
        assert_eq!(
            (
                at(0),
                at(19),
                at(20),
                at(44),
                at(45),
                at(69),
                at(70),
                at(100)
            ),
            (0, 0, 1, 1, 2, 2, 3, 3)
        );
        assert_eq!(bars(1000), 3, "a value over 100 is still the top");
    }

    #[test]
    fn the_flags_say_internet_local_or_none() {
        assert_eq!(connectivity_of(0), Connectivity::None);
        assert_eq!(connectivity_of(64), Connectivity::Internet);
        assert_eq!(connectivity_of(1024), Connectivity::Internet);
        assert_eq!(connectivity_of(64 | 32), Connectivity::Internet);
        assert_eq!(connectivity_of(32), Connectivity::Local);
        assert_eq!(
            connectivity_of(16 | 256),
            Connectivity::Local,
            "subnet only"
        );
        assert_eq!(connectivity_of(1), Connectivity::Local, "no traffic");
        assert!(
            Connectivity::None < Connectivity::Local
                && Connectivity::Local < Connectivity::Internet
        );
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
        assert!(
            pick(&[candidate(Off, Kind::Wired, true, "x")]).is_none(),
            "nothing connected"
        );
        let wifi_net = candidate(Internet, Kind::WiFi, true, "home");
        let wired = candidate(Internet, Kind::Wired, true, "Network");
        let vpn = candidate(Internet, Kind::Wired, false, "vpn");
        let local = candidate(Local, Kind::Wired, true, "lab");
        assert_eq!(
            pick(&[wifi_net.clone(), wired.clone()]),
            Some(&wired),
            "wired over Wi-Fi"
        );
        assert_eq!(pick(&[wired.clone(), wifi_net.clone()]), Some(&wired));
        assert_eq!(
            pick(&[vpn.clone(), wifi_net.clone()]),
            Some(&wifi_net),
            "a virtual adapter loses"
        );
        assert_eq!(
            pick(&[local.clone(), wifi_net.clone()]),
            Some(&wifi_net),
            "internet over local"
        );
        assert_eq!(pick(std::slice::from_ref(&local)), Some(&local));
    }

    #[test]
    fn the_list_is_strongest_first_one_per_name_and_limited() {
        let list = vec![
            wifi("b", 40),
            wifi("a", 40),
            wifi("far", 5),
            wifi("near", 90),
            wifi("", 99),
            wifi("a", 10),
        ];
        let names: Vec<_> = arrange(list).into_iter().map(|n| n.ssid).collect();
        assert_eq!(
            names,
            ["near", "a", "b", "far"],
            "ties by name; the hidden network is out; one entry per name"
        );

        let many: Vec<_> = (0..25)
            .map(|i| wifi(&format!("net{i:02}"), 100 - i))
            .collect();
        let out = arrange(many);
        assert_eq!(out.len(), MAX_NETWORKS);
        assert_eq!(
            (out[0].ssid.as_str(), out[9].ssid.as_str()),
            ("net00", "net09")
        );
    }

    #[test]
    fn the_connected_network_survives_the_limit_and_duplicates_keep_the_best() {
        let mut many: Vec<_> = (0..25)
            .map(|i| wifi(&format!("net{i:02}"), 100 - i))
            .collect();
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
        assert_eq!(
            ssid_text(99, &[b'a'; 32]).len(),
            32,
            "a length past the buffer is cut"
        );
        bytes[..2].copy_from_slice(&[0xff, 0xfe]);
        assert!(
            !ssid_text(2, &bytes).is_empty(),
            "invalid UTF-8 is replaced, not dropped"
        );
    }

    #[test]
    fn the_notifications_that_matter_wake_the_worker() {
        let acm = WLAN_NOTIFICATION_SOURCE_ACM.0;
        let msm = WLAN_NOTIFICATION_SOURCE_MSM.0;
        for code in [21, 13, 14] {
            assert_eq!(wake_for(acm, code), Wake::Link, "acm {code}");
        }
        assert_eq!(
            (wake_for(acm, 10), wake_for(acm, 11)),
            (Wake::Done, Wake::Failed)
        );
        for code in [7, 8, 18, 19] {
            assert_eq!(wake_for(acm, code), Wake::List, "acm {code}");
        }
        for code in [4, 7, 10] {
            assert_eq!(wake_for(msm, code), Wake::Link, "msm {code}");
        }
        assert_eq!(wake_for(msm, 8), Wake::Signal);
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
        assert!(!connect(&WifiNetwork {
            profile: Some("p".into()),
            ..wifi("x", 50)
        }));
        assert!(
            !connect(&wifi("x", 50)),
            "no profile: nothing to connect with"
        );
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
        println!(
            "network state: {s:?}\nwoke the UI {} times",
            count.load(Ordering::SeqCst)
        );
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
        if !s.available {
            // No network list manager here (a stripped system, a container): the worker waits, hidden, and stops.
            eprintln!("skipped: the network list manager does not answer on this machine");
            assert_eq!(s, State::default());
            stop();
            assert!(!running());
            return;
        }
        assert!(
            s.networks.is_empty() && !s.listed,
            "no list before a scan was asked for"
        );
        assert!(s.bars <= 3);
        if s.connectivity == Connectivity::None {
            assert_eq!(s.kind, None);
        }
        stop();
        assert!(!running());
        assert_eq!(state(), State::default());
    }

    // --- the state logic, without the system -------------------------------------------------------------------

    #[test]
    fn a_signal_change_wakes_only_when_the_bars_change() {
        // Quality 50 is 2 bars; 60 is still 2.
        assert_eq!(resolve(Wake::Signal, Some(60), 2), Wake::No);
        assert_eq!(resolve(Wake::Signal, Some(80), 2), Wake::Link);
        assert_eq!(resolve(Wake::Signal, Some(10), 2), Wake::Link);
        assert_eq!(
            resolve(Wake::Signal, Some(60), u8::MAX),
            Wake::Link,
            "nothing shown yet"
        );
        assert_eq!(
            resolve(Wake::Signal, None, 2),
            Wake::Link,
            "no data: read to be safe"
        );
    }

    #[test]
    fn a_completion_with_a_reason_code_is_a_failure() {
        assert_eq!(resolve(Wake::Done, Some(0), 0), Wake::Done);
        assert_eq!(resolve(Wake::Done, None, 0), Wake::Done);
        assert_eq!(resolve(Wake::Done, Some(0x0002_8001), 0), Wake::Failed);
        assert_eq!(resolve(Wake::Failed, None, 0), Wake::Failed);
        assert_eq!(resolve(Wake::Link, Some(5), 0), Wake::Link);
    }

    #[test]
    fn an_attempt_only_follows_what_was_asked_for_here() {
        use Attempt::{Connecting, Failed, None as Idle};
        assert_eq!(
            (
                attempt_done(Connecting),
                attempt_done(Idle),
                attempt_done(Failed)
            ),
            (Idle, Idle, Failed)
        );
        assert_eq!(
            (
                attempt_failed(Connecting),
                attempt_failed(Idle),
                attempt_failed(Failed)
            ),
            (Failed, Idle, Failed)
        );
    }

    fn up(bars: u8) -> State {
        State {
            available: true,
            connectivity: Connectivity::Internet,
            kind: Some(Kind::WiFi),
            wifi_adapter: true,
            bars,
            ..State::default()
        }
    }

    fn listed(bars: u8) -> State {
        State {
            listed: true,
            networks: vec![wifi("a", 50)],
            ..up(bars)
        }
    }

    /// The loop's system: scripted answers, and the jobs it sends itself after each read (so every job is a batch of
    /// its own).
    struct Fake {
        jobs: Sender<Job>,
        /// Sent one per read.
        script: std::collections::VecDeque<Job>,
        reads: std::collections::VecDeque<Option<State>>,
        binds: std::collections::VecDeque<bool>,
        connect_ok: bool,
        log: Vec<&'static str>,
    }

    impl Backend for Fake {
        fn bind(&mut self) -> bool {
            self.log.push("bind");
            self.binds.pop_front().unwrap_or(true)
        }
        fn read(&mut self, _: bool) -> Option<State> {
            self.log.push("read");
            if let Some(job) = self.script.pop_front() {
                self.jobs.send(job).unwrap();
            }
            self.reads.pop_front().unwrap_or_else(|| Some(up(3)))
        }
        fn scan(&mut self) {
            self.log.push("scan");
        }
        fn connect(&mut self, _: &GUID, _: &str) -> bool {
            self.log.push("connect");
            self.connect_ok
        }
    }

    /// Runs the loop on a fake as generation `generation` (`None`: the current one); returns the fake and the states
    /// that the loop announced (as the shared state read at each `notify`).
    fn run_fake(
        script: Vec<Job>,
        reads: Vec<Option<State>>,
        binds: Vec<bool>,
        connect_ok: bool,
        generation: Option<u64>,
    ) -> (Fake, Vec<State>) {
        let (jobs, queue) = channel();
        let mut fake = Fake {
            jobs,
            script: script.into(),
            reads: reads.into(),
            binds: binds.into(),
            connect_ok,
            log: Vec::new(),
        };
        let announced = std::cell::RefCell::new(Vec::new());
        let generation = generation.unwrap_or_else(|| GENERATION.load(Ordering::Acquire));
        run(generation, &queue, &mut fake, &|| {
            announced.borrow_mut().push(state())
        });
        (fake, announced.into_inner())
    }

    /// Resets the globals the loop writes (the tests run one at a time).
    fn fresh() {
        stop();
        set_wanted(false);
    }

    #[test]
    fn a_burst_of_jobs_is_one_read() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        let (jobs, queue) = channel();
        for _ in 0..5 {
            jobs.send(Job::Refresh).unwrap();
        }
        jobs.send(Job::Backup).unwrap();
        drop(jobs);
        let (keep, _) = channel();
        let mut fake = Fake {
            jobs: keep,
            script: Default::default(),
            reads: Default::default(),
            binds: Default::default(),
            connect_ok: true,
            log: Vec::new(),
        };
        run(
            GENERATION.load(Ordering::Acquire),
            &queue,
            &mut fake,
            &|| {},
        );
        assert_eq!(
            fake.log,
            ["bind", "read"],
            "one bind for the backup wake, one read for all"
        );
    }

    #[test]
    fn a_failed_read_binds_again_once_and_a_failed_bind_keeps_the_worker_waiting() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        // The first read answers; the backup wake finds the list manager gone and the bind fails: hidden, still alive;
        // the next wake binds again and shows the item.
        let script = vec![Job::Backup, Job::Refresh, Job::Stop];
        let reads = vec![Some(up(3)), None, None, Some(up(2))];
        let (fake, announced) = run_fake(script, reads, vec![false, true], true, None);
        assert_eq!(fake.log, ["read", "bind", "read", "read", "bind", "read"]);
        let shown: Vec<_> = announced.iter().map(|s| (s.available, s.bars)).collect();
        assert_eq!(
            shown,
            [(true, 3), (false, 0), (true, 2)],
            "visible, hidden, visible again"
        );
        assert_eq!(announced[1], State::default());
    }

    #[test]
    fn a_read_that_fails_gets_one_bind_and_one_new_read() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        let (fake, announced) = run_fake(
            vec![Job::Stop],
            vec![None, Some(up(1))],
            vec![true],
            true,
            None,
        );
        assert_eq!(fake.log, ["read", "bind", "read"]);
        assert_eq!(announced.len(), 1);
        assert_eq!(announced[0].bars, 1);
    }

    #[test]
    fn a_scan_request_scans_once_and_reads_the_list() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        set_wanted(true);
        let reads = vec![Some(up(3)), Some(listed(3)), Some(up(3))];
        let (fake, announced) = run_fake(
            vec![Job::Scan, Job::ScanDone, Job::Stop],
            reads,
            vec![],
            true,
            None,
        );
        assert_eq!(
            fake.log,
            ["read", "scan", "read", "read"],
            "one scan, and the close does not scan"
        );
        // The close drops the list without a wake: the read without it equals what was kept.
        assert_eq!(announced.len(), 2);
        assert!(announced[1].listed);
        set_wanted(false);
    }

    #[test]
    fn a_connect_shows_connecting_then_the_result_and_the_close_drops_it() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        set_wanted(true);
        let connect = || Job::Connect {
            interface: GUID::zeroed(),
            profile: "p".into(),
        };
        let script = vec![
            Job::Scan,
            connect(),
            Job::Failed,
            connect(),
            Job::Done,
            connect(),
            Job::Failed,
            Job::Stop,
        ];
        let (_, announced) = run_fake(script, vec![Some(listed(3)); 8], vec![], true, None);
        let seen: Vec<_> = announced.iter().map(|s| s.attempt).collect();
        assert_eq!(
            seen,
            [
                Attempt::None,
                Attempt::Connecting,
                Attempt::Failed,
                Attempt::Connecting,
                Attempt::None,
                Attempt::Connecting,
                Attempt::Failed
            ]
        );
        set_wanted(false);
    }

    #[test]
    fn a_refused_connect_fails_at_once() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        set_wanted(true);
        let connect = Job::Connect {
            interface: GUID::zeroed(),
            profile: "p".into(),
        };
        let (_, announced) = run_fake(
            vec![Job::Scan, connect, Job::Stop],
            vec![Some(listed(3)); 3],
            vec![],
            false,
            None,
        );
        assert_eq!(announced.last().map(|s| s.attempt), Some(Attempt::Failed));
        set_wanted(false);
    }

    #[test]
    fn a_stopped_worker_publishes_and_announces_nothing() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        let old = GENERATION.load(Ordering::Acquire);
        stop();
        let (fake, announced) = run_fake(
            vec![Job::Refresh],
            vec![Some(up(3))],
            vec![],
            true,
            Some(old),
        );
        assert_eq!(
            fake.log,
            ["read"],
            "it read once, found itself stopped and left"
        );
        assert!(announced.is_empty());
        assert_eq!(state(), State::default());
    }

    #[test]
    fn the_list_flag_is_read_under_the_lock_so_a_late_publish_cannot_bring_the_list_back() {
        let _one = lock(&ONE_AT_A_TIME);
        fresh();
        let generation = GENERATION.load(Ordering::Acquire);
        set_wanted(true);
        let shown = publish(
            generation,
            State {
                attempt: Attempt::Connecting,
                ..listed(2)
            },
        )
        .unwrap();
        assert!(shown.listed && shown.attempt == Attempt::Connecting);
        assert_eq!(SHOWN_BARS.load(Ordering::Acquire), 2);
        assert_eq!(state(), shown);
        // The popover closes: the shared copy loses the list and the attempt at once ...
        set_wanted(false);
        assert!(state().networks.is_empty() && !state().listed && state().attempt == Attempt::None);
        assert!(state().available, "the rest of the state stays");
        // ... and a read that began before it cannot write them back.
        let late = publish(
            generation,
            State {
                attempt: Attempt::Connecting,
                ..listed(2)
            },
        )
        .unwrap();
        assert!(late.networks.is_empty() && !late.listed && late.attempt == Attempt::None);
        assert_eq!(state(), late);
        // A worker of an older generation writes nothing.
        assert!(publish(generation.wrapping_sub(1), up(0)).is_none());
        assert_eq!(state(), late);
    }
}
