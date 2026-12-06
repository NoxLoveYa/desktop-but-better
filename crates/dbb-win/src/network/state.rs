//! The state the network item shows and the pure rules that build it: connectivity, kinds, bars, the Wi-Fi list and
//! what a WLAN notification means.

use windows::core::GUID;
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_NOTIFICATION_SOURCE_ACM, WLAN_NOTIFICATION_SOURCE_MSM,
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
    pub(super) const fn empty() -> Self {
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
pub(super) fn classify(if_type: u32) -> (Kind, bool) {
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
pub(super) struct Candidate {
    pub(super) connectivity: Connectivity,
    pub(super) kind: Kind,
    pub(super) physical: bool,
    pub(super) name: String,
}

/// The connection the item shows: the one that reaches farthest, then a physical adapter over a virtual one, then wired
/// over Wi-Fi (Windows prefers the wired route). The first of equals wins.
pub(super) fn pick(candidates: &[Candidate]) -> Option<&Candidate> {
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
pub(super) fn guid_string(g: &GUID) -> String {
    let d = g.data4;
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

/// An SSID as text (lossy: an SSID is bytes, mostly UTF-8).
pub(super) fn ssid_text(len: u32, bytes: &[u8; 32]) -> String {
    String::from_utf8_lossy(&bytes[..(len as usize).min(32)])
        .trim()
        .to_string()
}

/// What a WLAN notification means for the worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wake {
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
pub(super) fn wake_for(source: u32, code: u32) -> Wake {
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
pub(super) fn resolve(wake: Wake, payload: Option<u32>, shown_bars: u8) -> Wake {
    match (wake, payload) {
        (Wake::Signal, Some(quality)) if bars(quality) == shown_bars => Wake::No,
        (Wake::Signal, _) => Wake::Link,
        (Wake::Done, Some(reason)) if reason != 0 => Wake::Failed,
        (w, _) => w,
    }
}

/// `attempt` once the system said a connection attempt completed.
pub(super) fn attempt_done(attempt: Attempt) -> Attempt {
    if attempt == Attempt::Connecting {
        Attempt::None
    } else {
        attempt
    }
}

/// `attempt` once the system said a connection attempt failed (an attempt nobody here asked for is not shown).
pub(super) fn attempt_failed(attempt: Attempt) -> Attempt {
    if attempt == Attempt::Connecting {
        Attempt::Failed
    } else {
        attempt
    }
}
