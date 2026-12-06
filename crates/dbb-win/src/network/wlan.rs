//! The two system wake sources the worker holds: the connectivity hint of the IP helper (`Backup`) and the WLAN client
//! handle with its notifications (`Wlan`).

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;

use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Foundation::HANDLE,
        NetworkManagement::{
            IpHelper::{CancelMibChangeNotify2, NotifyNetworkConnectivityHintChange},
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
        Networking::WinSock::NL_NETWORK_CONNECTIVITY_HINT,
    },
};

use super::state::{resolve, ssid_text, wake_for, Wake, WifiNetwork};
use super::{Job, LIST_WANTED, SHOWN_BARS};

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
pub(super) struct Backup {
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
    pub(super) fn new(jobs: &Sender<Job>) -> Option<Self> {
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
pub(super) struct Wlan {
    handle: HANDLE,
    /// The sender the callback uses (freed by `Drop`, after the handle is closed).
    context: *mut Sender<Job>,
    /// The Wi-Fi adapters: interface guid and whether it is connected.
    pub(super) interfaces: Vec<(GUID, bool)>,
}

impl Wlan {
    /// `None` when there is no WLAN service (a PC without a Wi-Fi adapter).
    pub(super) fn open(jobs: &Sender<Job>) -> Option<Self> {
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
    pub(super) fn enumerate(&mut self) -> bool {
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
    pub(super) fn link(&self) -> Option<(String, u32)> {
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
    pub(super) fn networks(&self) -> Vec<WifiNetwork> {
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
    pub(super) fn scan(&self) {
        for (guid, _) in &self.interfaces {
            // SAFETY: plain call; the result only says whether the request was accepted.
            let rc = unsafe { WlanScan(self.handle, guid, None, None, None) };
            if rc != 0 {
                log::debug!("network: WlanScan returned {rc}");
            }
        }
    }

    /// `true` when the system took the request (the result comes as a notification).
    pub(super) fn connect(&self, interface: &GUID, profile: &str) -> bool {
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
