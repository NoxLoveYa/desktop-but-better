//! The system events that matter to refraction and arrive as window messages of the app window (docs/shell-design.md 5.4):
//!
//! * **Energy saver** (`GUID_POWER_SAVING_STATUS`): refraction is off while it is on (docs 5.2). A change arrives as
//!   `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE`; the UI reads the state again (`bar::render::Env`).
//! * **Unlock and reconnect** (`WM_WTSSESSION_CHANGE`): the secure desktop closes the capture of the mirror; when the user
//!   is back, a source that failed starts again.
//!
//! * **Battery** (`top_bar.battery`): the battery level (`GUID_BATTERY_PERCENTAGE_REMAINING`) and the power source
//!   (`GUID_ACDC_POWER_SOURCE`) arrive as the same `PBT_POWERSETTINGCHANGE`, and `PBT_APMPOWERSTATUSCHANGE` (needs no
//!   registration) tells of the rest of the power status. The energy saver is the registration above: the battery item
//!   shares it, so nothing is registered twice. The two battery settings are registered only while the item is on
//!   ([`Triggers::set_battery`]); the effective power mode has its own callback (`dbb_win::power`).
//!
//! No polling: all are notifications the OS posts to our window, registered once.

use windows::{
    core::GUID,
    Win32::{
        Foundation::{HANDLE, HWND},
        System::{
            Power::{
                RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
                POWERBROADCAST_SETTING,
            },
            RemoteDesktop::{
                WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
                NOTIFY_FOR_THIS_SESSION,
            },
        },
        UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
    },
};

/// `WM_POWERBROADCAST`.
pub const WM_POWERBROADCAST: u32 = 0x0218;
/// `wParam` of `WM_POWERBROADCAST` for a power setting that changed (`lParam` points at a `POWERBROADCAST_SETTING`).
pub const PBT_POWERSETTINGCHANGE: usize = 0x8013;
/// `wParam` of `WM_POWERBROADCAST`: the power status changed (source, or the battery level crossed a threshold). Sent
/// to every top-level window; no registration needed.
pub const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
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

/// `GUID_BATTERY_PERCENTAGE_REMAINING`: the charge in percent (`{A7AD8041-B45A-4CAE-87A3-EECBB468A9E1}`).
const GUID_BATTERY_PERCENTAGE_REMAINING: GUID =
    GUID::from_u128(0xA7AD8041_B45A_4CAE_87A3_EECBB468A9E1);
/// `GUID_ACDC_POWER_SOURCE`: mains, battery or short-term power (`{5D3E9A59-E9D5-4B00-A6BD-FF34FF516548}`).
const GUID_ACDC_POWER_SOURCE: GUID = GUID::from_u128(0x5D3E9A59_E9D5_4B00_A6BD_FF34FF516548);

/// The power setting and its payload a `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE` message carries.
///
/// # Safety
/// `lparam` must be the `lParam` of such a message: null, or a pointer to a `POWERBROADCAST_SETTING` that stays valid
/// for as long as the result is used.
unsafe fn setting_of<'a>(lparam: isize) -> Option<(GUID, &'a [u8])> {
    let setting = lparam as *const POWERBROADCAST_SETTING;
    if setting.is_null() {
        return None;
    }
    // SAFETY: per the contract; `Data` is `DataLength` bytes that follow the header, which the slice below covers.
    unsafe {
        let s = &*setting;
        Some((
            s.PowerSetting,
            std::slice::from_raw_parts(
                std::ptr::addr_of!(s.Data).cast::<u8>(),
                s.DataLength as usize,
            ),
        ))
    }
}

/// The energy-saver state a `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE` message carries, from its `lParam`
/// (a `POWERBROADCAST_SETTING`). `None` for another setting or an unreadable payload.
///
/// # Safety
/// `lparam` must be the `lParam` of such a message: null, or a pointer to a `POWERBROADCAST_SETTING` that stays valid
/// for the call.
pub unsafe fn energy_saver_of(lparam: isize) -> Option<bool> {
    // SAFETY: per the contract.
    let (guid, data) = unsafe { setting_of(lparam) }?;
    energy_saver_from(&guid, data)
}

/// Whether the message is about the battery level or the power source (the settings the battery item registers).
///
/// # Safety
/// As [`energy_saver_of`].
pub unsafe fn battery_setting_of(lparam: isize) -> bool {
    // SAFETY: per the contract.
    unsafe { setting_of(lparam) }.is_some_and(|(guid, _)| is_battery_setting(&guid))
}

/// The battery level and the power source: what the battery item registers for.
fn is_battery_setting(guid: &GUID) -> bool {
    *guid == GUID_BATTERY_PERCENTAGE_REMAINING || *guid == GUID_ACDC_POWER_SOURCE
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
    /// The battery level and the power source, while `top_bar.battery` is on.
    battery: Vec<HPOWERNOTIFY>,
    session: bool,
}

impl Triggers {
    /// Registers `hwnd` for energy-saver changes and session changes. A registration that fails is logged: refraction then
    /// follows that event at the next system change only.
    pub fn register(hwnd: HWND) -> Self {
        // SAFETY: `hwnd` is our live window; the GUID outlives the call; the handle is unregistered in `Drop`.
        let power = unsafe {
            RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_POWER_SAVING_STATUS,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        }
        .map_err(|e| log::warn!("RegisterPowerSettingNotification: {e}"))
        .ok();
        // SAFETY: as above.
        let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
            .map_err(|e| log::warn!("WTSRegisterSessionNotification: {e}"))
            .is_ok();
        Self {
            hwnd,
            power,
            battery: Vec::new(),
            session,
        }
    }

    /// Registers (`on`) or releases the battery level and power source notifications. Registered already: nothing
    /// happens. A registration that fails is logged: the item then follows `PBT_APMPOWERSTATUSCHANGE` only.
    pub fn set_battery(&mut self, on: bool) {
        if !on {
            self.release_battery();
        } else if self.battery.is_empty() {
            for guid in [&GUID_BATTERY_PERCENTAGE_REMAINING, &GUID_ACDC_POWER_SOURCE] {
                // SAFETY: `hwnd` is our live window; the GUID outlives the call; the handle is released in
                // `release_battery`.
                match unsafe {
                    RegisterPowerSettingNotification(
                        HANDLE(self.hwnd.0),
                        guid,
                        DEVICE_NOTIFY_WINDOW_HANDLE,
                    )
                } {
                    Ok(h) => self.battery.push(h),
                    Err(e) => log::warn!("RegisterPowerSettingNotification ({guid:?}): {e}"),
                }
            }
        }
    }

    fn release_battery(&mut self) {
        for h in self.battery.drain(..) {
            // SAFETY: the handle came from `RegisterPowerSettingNotification` and is released once.
            let _ = unsafe { UnregisterPowerSettingNotification(h) };
        }
    }
}

impl Drop for Triggers {
    fn drop(&mut self) {
        self.release_battery();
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
        assert_eq!(
            energy_saver_from(&GUID_POWER_SAVING_STATUS, &1u32.to_le_bytes()),
            Some(true)
        );
        assert_eq!(
            energy_saver_from(&GUID_POWER_SAVING_STATUS, &0u32.to_le_bytes()),
            Some(false)
        );
        assert_eq!(
            energy_saver_from(&GUID_POWER_SAVING_STATUS, &[1]),
            None,
            "a payload that is too short says nothing"
        );
        assert_eq!(
            energy_saver_from(&GUID::from_u128(7), &1u32.to_le_bytes()),
            None,
            "another setting"
        );
        // SAFETY: a null pointer is allowed by the contract.
        assert_eq!(unsafe { energy_saver_of(0) }, None);
    }

    #[test]
    fn the_battery_settings_are_the_level_and_the_source_and_nothing_else() {
        assert!(
            is_battery_setting(&GUID_BATTERY_PERCENTAGE_REMAINING)
                && is_battery_setting(&GUID_ACDC_POWER_SOURCE)
        );
        assert!(
            !is_battery_setting(&GUID_POWER_SAVING_STATUS),
            "the energy saver has its own path (and registration)"
        );
        assert!(!is_battery_setting(&GUID::from_u128(7)));
        // SAFETY: a null pointer is allowed by the contract.
        assert!(!unsafe { battery_setting_of(0) });
        let (a, b) = (GUID_BATTERY_PERCENTAGE_REMAINING, GUID_ACDC_POWER_SOURCE);
        assert_eq!(
            (a.data1, a.data2, a.data3, a.data4),
            (
                0xA7AD8041,
                0xB45A,
                0x4CAE,
                [0x87, 0xA3, 0xEE, 0xCB, 0xB4, 0x68, 0xA9, 0xE1]
            )
        );
        assert_eq!(
            (b.data1, b.data2, b.data3, b.data4),
            (
                0x5D3E9A59,
                0xE9D5,
                0x4B00,
                [0xA6, 0xBD, 0xFF, 0x34, 0xFF, 0x51, 0x65, 0x48]
            )
        );
    }

    #[test]
    fn a_real_broadcast_structure_is_classified_by_its_guid() {
        // Build the structure the way the system does: header, then the payload. A `Vec<u32>` keeps it aligned.
        let size = std::mem::size_of::<POWERBROADCAST_SETTING>() + 4;
        let mut buffer = vec![0u32; size.div_ceil(4) + 1];
        let setting = buffer.as_mut_ptr().cast::<POWERBROADCAST_SETTING>();
        // SAFETY: the buffer is large and aligned enough for the header and 4 payload bytes after it.
        unsafe {
            (*setting).PowerSetting = GUID_BATTERY_PERCENTAGE_REMAINING;
            (*setting).DataLength = 4;
            std::ptr::addr_of_mut!((*setting).Data)
                .cast::<u32>()
                .write_unaligned(83);
            assert!(battery_setting_of(setting as isize));
            assert_eq!(
                energy_saver_of(setting as isize),
                None,
                "the level is not the energy saver"
            );
            (*setting).PowerSetting = GUID_POWER_SAVING_STATUS;
            std::ptr::addr_of_mut!((*setting).Data)
                .cast::<u32>()
                .write_unaligned(1);
            assert!(!battery_setting_of(setting as isize));
            assert_eq!(energy_saver_of(setting as isize), Some(true));
        }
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
