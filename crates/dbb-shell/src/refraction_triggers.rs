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
//! * **Displays on or off** (`top_bar.stats`): `GUID_CONSOLE_DISPLAY_STATE` arrives as the same `PBT_POWERSETTINGCHANGE`; the
//!   stats item stops reading while every display sleeps. Registered only while the item is on ([`Triggers::set_screen`]).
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

/// `GUID_CONSOLE_DISPLAY_STATE`: the displays are on, off or dimmed (`{6FE69556-704A-47A0-8F24-C28D936FDA47}`).
const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6FE69556_704A_47A0_8F24_C28D936FDA47);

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

/// Whether the message says the displays are on (`Some(true)`: on or dimmed) or all asleep (`Some(false)`); `None` for another
/// setting or an unreadable payload.
///
/// # Safety
/// As [`energy_saver_of`].
pub unsafe fn displays_on_of(lparam: isize) -> Option<bool> {
    // SAFETY: per the contract.
    let (guid, data) = unsafe { setting_of(lparam) }?;
    displays_on_from(&guid, data)
}

/// `GUID_CONSOLE_DISPLAY_STATE` with a DWORD payload: 0 off, 1 on, 2 dimmed (still on).
fn displays_on_from(guid: &GUID, data: &[u8]) -> Option<bool> {
    if *guid != GUID_CONSOLE_DISPLAY_STATE {
        return None;
    }
    let bytes: [u8; 4] = data.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes) != 0)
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
    /// The displays' state, while `top_bar.stats` is on.
    screen: Option<HPOWERNOTIFY>,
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
            screen: None,
            session,
        }
    }

    /// Registers (`on`) or releases the notification of the displays going on and off. Registered already: nothing happens.
    /// A registration that fails is logged: the stats item then reads while the displays sleep.
    pub fn set_screen(&mut self, on: bool) {
        if !on {
            if let Some(h) = self.screen.take() {
                // SAFETY: the handle came from `RegisterPowerSettingNotification` and is released once.
                let _ = unsafe { UnregisterPowerSettingNotification(h) };
            }
        } else if self.screen.is_none() {
            // SAFETY: `hwnd` is our live window; the GUID outlives the call; the handle is released above or in `Drop`.
            match unsafe {
                RegisterPowerSettingNotification(
                    HANDLE(self.hwnd.0),
                    &GUID_CONSOLE_DISPLAY_STATE,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            } {
                Ok(h) => self.screen = Some(h),
                Err(e) => log::warn!("RegisterPowerSettingNotification (displays): {e}"),
            }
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
        self.set_screen(false);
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
mod tests;
