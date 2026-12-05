//! The system events that matter to refraction and arrive as window messages of the app window (docs/shell-design.md 5.4):
//!
//! * **Energy saver** (`GUID_POWER_SAVING_STATUS`): refraction is off while it is on (docs 5.2). A change arrives as
//!   `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE`; the UI reads the state again (`bar::render::Env`).
//! * **Unlock and reconnect** (`WM_WTSSESSION_CHANGE`): the secure desktop closes the capture of the mirror; when the user
//!   is back, a source that failed starts again.
//!
//! No polling: both are notifications the OS posts to our window, registered once.

use windows::{
    core::GUID,
    Win32::{
        Foundation::{HANDLE, HWND},
        System::{
            Power::{
                RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY, POWERBROADCAST_SETTING,
            },
            RemoteDesktop::{WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION},
        },
        UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
    },
};

/// `WM_POWERBROADCAST`.
pub const WM_POWERBROADCAST: u32 = 0x0218;
/// `wParam` of `WM_POWERBROADCAST` for a power setting that changed (`lParam` points at a `POWERBROADCAST_SETTING`).
pub const PBT_POWERSETTINGCHANGE: usize = 0x8013;
/// `wParam` of `WM_POWERBROADCAST`: the machine is about to sleep.
pub const PBT_APMSUSPEND: usize = 0x0004;
/// `wParam` of `WM_POWERBROADCAST`: it woke after a user action (`PBT_APMRESUMEAUTOMATIC` comes first for every wake).
pub const PBT_APMRESUMESUSPEND: usize = 0x0007;
/// `wParam` of `WM_POWERBROADCAST`: it woke up.
pub const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
/// `WM_WTSSESSION_CHANGE`.
pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;

/// A sleep (`Some(false)`) or a wake-up (`Some(true)`) from the `wParam` of `WM_POWERBROADCAST`; `None` for the rest.
pub fn sleep_change(wparam: usize) -> Option<bool> {
    match wparam {
        PBT_APMSUSPEND => Some(false),
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(true),
        _ => None,
    }
}

/// `GUID_POWER_SAVING_STATUS`: energy saver on or off (`{E00958C0-C213-4ACE-AC77-FECCED2EEEA5}`).
const GUID_POWER_SAVING_STATUS: GUID = GUID::from_u128(0xE00958C0_C213_4ACE_AC77_FECCED2EEEA5);

/// The energy-saver state a `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE` message carries, from its `lParam`
/// (a `POWERBROADCAST_SETTING`). `None` for another setting or an unreadable payload.
///
/// # Safety
/// `lparam` must be the `lParam` of such a message: null, or a pointer to a `POWERBROADCAST_SETTING` that stays valid
/// for the call.
pub unsafe fn energy_saver_of(lparam: isize) -> Option<bool> {
    let setting = lparam as *const POWERBROADCAST_SETTING;
    if setting.is_null() {
        return None;
    }
    // SAFETY: per the contract; `Data` is `DataLength` bytes that follow the header, which the slice below covers.
    let (guid, data) = unsafe {
        let s = &*setting;
        let data = std::slice::from_raw_parts(std::ptr::addr_of!(s.Data).cast::<u8>(), s.DataLength as usize);
        (s.PowerSetting, data)
    };
    energy_saver_from(&guid, data)
}

/// The value of the power setting `guid` with payload `data`, when it is the energy saver: a DWORD, 0 off and 1 on.
fn energy_saver_from(guid: &GUID, data: &[u8]) -> Option<bool> {
    if *guid != GUID_POWER_SAVING_STATUS {
        return None;
    }
    let bytes: [u8; 4] = data.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes) != 0)
}

/// Session events after which a failed source tries again: console connect (1), remote connect (3), logon (5), unlock (8).
pub fn is_retry_event(wparam: usize) -> bool {
    matches!(wparam, 1 | 3 | 5 | 8)
}

/// The registrations; dropping them unregisters.
pub struct Triggers {
    hwnd: HWND,
    power: Option<HPOWERNOTIFY>,
    session: bool,
}

impl Triggers {
    /// Registers `hwnd` for energy-saver changes and session changes. A registration that fails is logged: refraction then
    /// follows that event at the next system change only.
    pub fn register(hwnd: HWND) -> Self {
        // SAFETY: `hwnd` is our live window; the GUID outlives the call; the handle is unregistered in `Drop`.
        let power = unsafe { RegisterPowerSettingNotification(HANDLE(hwnd.0), &GUID_POWER_SAVING_STATUS, DEVICE_NOTIFY_WINDOW_HANDLE) }
            .map_err(|e| log::warn!("RegisterPowerSettingNotification: {e}"))
            .ok();
        // SAFETY: as above.
        let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
            .map_err(|e| log::warn!("WTSRegisterSessionNotification: {e}"))
            .is_ok();
        Self { hwnd, power, session }
    }
}

impl Drop for Triggers {
    fn drop(&mut self) {
        if let Some(p) = self.power.take() {
            // SAFETY: the handle came from `RegisterPowerSettingNotification` and is released once.
            let _ = unsafe { UnregisterPowerSettingNotification(p) };
        }
        if self.session {
            // SAFETY: registered in `register` for this window.
            let _ = unsafe { WTSUnRegisterSessionNotification(self.hwnd) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlock_and_reconnect_retry_a_failed_source_and_a_lock_does_not() {
        for event in [1, 3, 5, 8] {
            assert!(is_retry_event(event), "{event}");
        }
        // 7 is the lock (WTS_SESSION_LOCK), 2 the console disconnect, 4 the remote disconnect, 6 the logoff.
        for event in [0, 2, 4, 6, 7, 9] {
            assert!(!is_retry_event(event), "{event}");
        }
    }

    #[test]
    fn the_energy_saver_value_comes_from_the_notification_data() {
        assert_eq!(energy_saver_from(&GUID_POWER_SAVING_STATUS, &1u32.to_le_bytes()), Some(true));
        assert_eq!(energy_saver_from(&GUID_POWER_SAVING_STATUS, &0u32.to_le_bytes()), Some(false));
        assert_eq!(energy_saver_from(&GUID_POWER_SAVING_STATUS, &[1]), None, "a payload that is too short says nothing");
        assert_eq!(energy_saver_from(&GUID::from_u128(7), &1u32.to_le_bytes()), None, "another setting");
        // SAFETY: a null pointer is allowed by the contract.
        assert_eq!(unsafe { energy_saver_of(0) }, None);
    }

    #[test]
    fn sleep_and_wake_are_told_apart_from_the_other_power_events() {
        assert_eq!(sleep_change(PBT_APMSUSPEND), Some(false));
        assert_eq!(sleep_change(PBT_APMRESUMEAUTOMATIC), Some(true));
        assert_eq!(sleep_change(PBT_APMRESUMESUSPEND), Some(true));
        assert_eq!(sleep_change(PBT_POWERSETTINGCHANGE), None);
        assert_eq!(sleep_change(0x000A), None, "PBT_APMPOWERSTATUSCHANGE");
    }

    #[test]
    fn the_energy_saver_guid_is_the_documented_one() {
        let g = GUID_POWER_SAVING_STATUS;
        assert_eq!((g.data1, g.data2, g.data3), (0xE00958C0, 0xC213, 0x4ACE));
        assert_eq!(g.data4, [0xAC, 0x77, 0xFE, 0xCC, 0xED, 0x2E, 0xEE, 0xA5]);
    }
}
