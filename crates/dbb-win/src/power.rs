//! The power state for the top bar's battery item (`docs/visual-design.md` 4): whether the machine has a battery, its
//! level, whether it charges, the time left, the energy saver and the effective power mode. Documented APIs only.
//!
//! * [`status`] reads `GetSystemPowerStatus` and `CallNtPowerInformation(SystemPowerCapabilities)` (cheap calls, made on
//!   demand: on an event, when a popover opens). The capabilities tell a UPS (short-term batteries, or no system
//!   battery) from a laptop's battery: no battery item for a UPS. Nothing is cached here except the power mode.
//! * What tells the app that the status changed is not here: the level, the power source and the energy saver arrive as
//!   `WM_POWERBROADCAST` messages at the app window (`RegisterPowerSettingNotification`, registered by the shell).
//! * The effective power mode (best power efficiency, balanced, best performance, ...) has no window message:
//!   [`start`] registers `PowerRegisterForEffectivePowerModeNotifications`, whose callback runs on a thread-pool thread;
//!   it keeps the value and calls the function [`start`] was given. No worker thread, no timer; [`stop`] undoes it.
//!
//! Windows has no documented call to *set* the power mode (`PowerSetActiveOverlayScheme` is undocumented), so the mode
//! is shown only.
//!
//! # Stale callbacks
//!
//! Every [`start`] opens a new generation, which the callback carries as its context. The mode and the generation share
//! one atomic, so a callback of an older registration that arrives after [`stop`] (or after a second [`start`]) cannot
//! write its value and does not call the notifier.

use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

use windows::Win32::System::Power::{
    CallNtPowerInformation, GetSystemPowerStatus, PowerRegisterForEffectivePowerModeNotifications,
    PowerUnregisterFromEffectivePowerModeNotifications, SystemPowerCapabilities,
    EFFECTIVE_POWER_MODE, EFFECTIVE_POWER_MODE_V2, SYSTEM_POWER_CAPABILITIES, SYSTEM_POWER_STATUS,
};

/// `BatteryFlag` bit: no system battery.
const FLAG_NO_BATTERY: u8 = 128;
/// `BatteryFlag` bit: charging.
const FLAG_CHARGING: u8 = 8;
/// `BatteryFlag` / `BatteryLifePercent` / `ACLineStatus` value: unknown.
const UNKNOWN: u8 = 255;
/// `SystemStatusFlag` bit: battery saver (the energy saver) is on.
const SYSTEM_FLAG_SAVER: u8 = 1;
/// `BatteryLifeTime` value: unknown (`-1`).
const LIFE_TIME_UNKNOWN: u32 = u32::MAX;

/// The effective power mode of the system (`EFFECTIVE_POWER_MODE`): what the slider in the Settings app and the power
/// plan add up to now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    BatterySaver,
    BetterBattery,
    Balanced,
    HighPerformance,
    MaxPerformance,
    GameMode,
    MixedReality,
}

impl Mode {
    /// The mode of an `EFFECTIVE_POWER_MODE` value; `None` for one this build does not know.
    pub fn from_raw(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::BatterySaver,
            1 => Self::BetterBattery,
            2 => Self::Balanced,
            3 => Self::HighPerformance,
            4 => Self::MaxPerformance,
            5 => Self::GameMode,
            6 => Self::MixedReality,
            _ => return None,
        })
    }
}

/// What the system says about the battery and the power now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The machine has a system battery (and the system could tell). `false` on a desktop and for a UPS: the item stays
    /// hidden. ([`from_raw`](Self::from_raw) decodes `GetSystemPowerStatus` only; [`status`] adds the UPS check.)
    pub present: bool,
    /// The charge, 0 to 100; `None` when the system does not know.
    pub percent: Option<u8>,
    /// On mains power (`Some(true)`), on the battery (`Some(false)`), or unknown.
    pub ac_online: Option<bool>,
    /// The battery is being charged.
    pub charging: bool,
    /// Seconds of battery left at the present drain; `None` when unknown (always, while on mains power).
    pub seconds_left: Option<u32>,
    /// The energy saver (battery saver) is on.
    pub energy_saver: bool,
    /// The effective power mode, once the system told ([`start`]); `None` before that and while it is not running.
    pub mode: Option<Mode>,
}

impl Status {
    /// Decodes the fields of a `SYSTEM_POWER_STATUS` (`ACLineStatus`, `BatteryFlag`, `BatteryLifePercent`,
    /// `SystemStatusFlag`, `BatteryLifeTime`). The power mode is not part of it: it stays `None`.
    pub fn from_raw(ac_line: u8, flag: u8, percent: u8, system_flag: u8, life_time: u32) -> Self {
        Self {
            present: flag != UNKNOWN && flag & FLAG_NO_BATTERY == 0,
            percent: (percent <= 100).then_some(percent),
            ac_online: match ac_line {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
            charging: flag != UNKNOWN && flag & FLAG_CHARGING != 0,
            seconds_left: (life_time != LIFE_TIME_UNKNOWN).then_some(life_time),
            energy_saver: system_flag & SYSTEM_FLAG_SAVER != 0,
            mode: None,
        }
    }
}

/// Whether the battery the system reports is the machine's own, from `SYSTEM_POWER_CAPABILITIES`: `SystemBatteriesPresent`
/// and not `BatteriesAreShortTerm`. A UPS on the serial or USB port shows up as a battery in `GetSystemPowerStatus`, but
/// its capabilities say "short term" (and a desktop that only has the UPS has no system battery at all): the item stays
/// hidden for it.
///
/// Known limit: the flag is machine-wide. A laptop that also has a USB UPS attached may report `BatteriesAreShortTerm`
/// and so hide the item although it has its own battery. Telling them apart needs the per-battery
/// `BATTERY_IS_SHORT_TERM` capability (SetupAPI over `GUID_DEVCLASS_BATTERY`, then `IOCTL_BATTERY_QUERY_INFORMATION` on
/// each battery), which is not done here.
pub fn system_battery(batteries_present: bool, batteries_are_short_term: bool) -> bool {
    batteries_present && !batteries_are_short_term
}

/// Whether the machine has a battery of its own: [`system_battery`] over `CallNtPowerInformation(SystemPowerCapabilities)`.
/// A call that fails says yes (the status of `GetSystemPowerStatus` decides alone).
fn has_system_battery() -> bool {
    let mut caps = SYSTEM_POWER_CAPABILITIES::default();
    // SAFETY: `caps` is a valid out structure of the size passed, alive for the call; there is no input buffer.
    let result = unsafe {
        CallNtPowerInformation(
            SystemPowerCapabilities,
            None,
            0,
            Some((&mut caps as *mut SYSTEM_POWER_CAPABILITIES).cast()),
            size_of::<SYSTEM_POWER_CAPABILITIES>() as u32,
        )
    };
    if result.0 < 0 {
        log::warn!(
            "power: CallNtPowerInformation(SystemPowerCapabilities): {:#x}",
            result.0
        );
        return true;
    }
    system_battery(caps.SystemBatteriesPresent, caps.BatteriesAreShortTerm)
}

/// The status now: `GetSystemPowerStatus`, the machine's power capabilities (read with it, a UPS is no battery item) and the
/// power mode that [`start`] keeps. A call that fails says "no battery".
pub fn status() -> Status {
    let mut raw = SYSTEM_POWER_STATUS::default();
    // SAFETY: `raw` is a valid out structure that lives for the call.
    if let Err(e) = unsafe { GetSystemPowerStatus(&mut raw) } {
        log::warn!("power: GetSystemPowerStatus: {e}");
        return Status::default();
    }
    let mut status = Status {
        mode: mode(),
        ..Status::from_raw(
            raw.ACLineStatus,
            raw.BatteryFlag,
            raw.BatteryLifePercent,
            raw.SystemStatusFlag,
            raw.BatteryLifeTime,
        )
    };
    status.present = status.present && has_system_battery();
    status
}

// --- the power mode notification ----------------------------------------------------------------------------------

/// The generation (the high 56 bits) and the mode (the low 8: 0 unknown, else the `EFFECTIVE_POWER_MODE` plus one).
static STATE: AtomicU64 = AtomicU64::new(0);
/// What the callback calls after it stored a mode.
static NOTIFY: Mutex<Option<fn()>> = Mutex::new(None);
/// The registration handle (as an integer, so the static is `Send`); `Some` while the notification runs.
static REGISTRATION: Mutex<Option<usize>> = Mutex::new(None);

fn generation_of(state: u64) -> u64 {
    state >> 8
}

fn pack(generation: u64, mode: Option<i32>) -> u64 {
    (generation << 8) | mode.map_or(0, |m| (m as u64 & 0x7F) + 1)
}

/// The mode the registration reported last, `None` before it did or when it is not running.
pub fn mode() -> Option<Mode> {
    match STATE.load(Ordering::Acquire) & 0xFF {
        0 => None,
        code => Mode::from_raw(code as i32 - 1),
    }
}

/// Stores `mode` for `generation`; `false` when that generation is not the current one (a stale callback).
fn store_mode(generation: u64, mode: i32) -> bool {
    STATE
        .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
            (generation_of(cur) == generation).then(|| pack(generation, Some(mode)))
        })
        .is_ok()
}

/// Opens a new generation with no mode, and returns it.
fn next_generation() -> u64 {
    let cur = STATE
        .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
            Some(pack(generation_of(cur) + 1, None))
        })
        .unwrap_or(0);
    generation_of(cur) + 1
}

/// The system's callback (a thread-pool thread). It only stores the value and tells the app; it takes no lock that
/// [`stop`] holds while it unregisters.
unsafe extern "system" fn on_mode(mode: EFFECTIVE_POWER_MODE, context: *const c_void) {
    if !store_mode(context as usize as u64, mode.0) {
        return;
    }
    let notify = NOTIFY.lock().ok().and_then(|n| *n);
    if let Some(f) = notify {
        f();
    }
}

/// Starts following the effective power mode; `notify` is called (from a system thread) whenever it changes, and once
/// after the registration with the current one. Harmless when it runs already. An error leaves the mode unknown: the
/// item shows without the mode line.
pub fn start(notify: fn()) -> Result<(), String> {
    let mut registration = REGISTRATION
        .lock()
        .map_err(|_| "power: registration lock poisoned".to_string())?;
    if registration.is_some() {
        return Ok(());
    }
    let generation = next_generation();
    if let Ok(mut n) = NOTIFY.lock() {
        *n = Some(notify);
    }
    let mut handle: *mut c_void = std::ptr::null_mut();
    // SAFETY: `on_mode` has the callback's signature and needs nothing but the generation passed as the context; the
    // handle is released in `stop`.
    let result = unsafe {
        PowerRegisterForEffectivePowerModeNotifications(
            EFFECTIVE_POWER_MODE_V2,
            Some(on_mode),
            Some(generation as usize as *const c_void),
            &mut handle,
        )
    };
    match result {
        Ok(()) if !handle.is_null() => {
            *registration = Some(handle as usize);
            Ok(())
        }
        Ok(()) => Err("power: the mode notification gave no handle".into()),
        Err(e) => Err(format!(
            "power: PowerRegisterForEffectivePowerModeNotifications: {e}"
        )),
    }
}

/// Stops following the power mode (the setting went off, or the UI leaves). A callback that is already running ends
/// without effect: its generation is over.
pub fn stop() {
    let handle = REGISTRATION.lock().ok().and_then(|mut r| r.take());
    next_generation();
    if let Some(h) = handle {
        // SAFETY: the handle came from `PowerRegisterForEffectivePowerModeNotifications` and is released once; the
        // registration lock is not held, and the callback takes no lock of ours that this call could wait on.
        if let Err(e) =
            unsafe { PowerUnregisterFromEffectivePowerModeNotifications(h as *const c_void) }
        {
            log::warn!("power: PowerUnregisterFromEffectivePowerModeNotifications: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_has_no_battery_and_an_unknown_state_hides_the_item_too() {
        // BatteryFlag 128: no system battery (a desktop); 255: the system cannot tell.
        assert!(!Status::from_raw(1, 128, 255, 0, LIFE_TIME_UNKNOWN).present);
        assert!(!Status::from_raw(255, 255, 255, 0, LIFE_TIME_UNKNOWN).present);
        // High, low, critical and charging are all "a battery".
        for flag in [1, 2, 4, 8, 9] {
            assert!(
                Status::from_raw(1, flag, 50, 0, LIFE_TIME_UNKNOWN).present,
                "{flag}"
            );
        }
    }

    #[test]
    fn a_ups_is_no_battery_item() {
        assert!(system_battery(true, false), "a laptop battery");
        assert!(!system_battery(false, false), "no system battery");
        assert!(
            !system_battery(true, true),
            "short-term batteries are a UPS"
        );
        assert!(!system_battery(false, true));
    }

    #[test]
    fn the_fields_are_decoded() {
        let s = Status::from_raw(0, 1, 83, 0, 11_520);
        assert_eq!(
            (
                s.present,
                s.percent,
                s.ac_online,
                s.charging,
                s.seconds_left,
                s.energy_saver,
                s.mode
            ),
            (
                true,
                Some(83),
                Some(false),
                false,
                Some(11_520),
                false,
                None
            )
        );
        let s = Status::from_raw(1, 9, 40, 1, LIFE_TIME_UNKNOWN);
        assert_eq!(
            (s.ac_online, s.charging, s.seconds_left, s.energy_saver),
            (Some(true), true, None, true)
        );
        assert_eq!(
            Status::from_raw(255, 1, 50, 0, 0).ac_online,
            None,
            "the power source is unknown"
        );
        assert_eq!(
            Status::from_raw(0, 1, 255, 0, 0).percent,
            None,
            "the level is unknown"
        );
        assert_eq!(
            Status::from_raw(0, 1, 101, 0, 0).percent,
            None,
            "past 100 is no level"
        );
        assert_eq!(Status::from_raw(0, 1, 100, 0, 0).percent, Some(100));
        assert!(
            !Status::from_raw(0, 255, 50, 0, 0).charging,
            "an unknown flag is not charging"
        );
    }

    #[test]
    fn the_effective_power_modes_are_the_documented_values() {
        use Mode::*;
        let all = [
            BatterySaver,
            BetterBattery,
            Balanced,
            HighPerformance,
            MaxPerformance,
            GameMode,
            MixedReality,
        ];
        for (i, m) in all.into_iter().enumerate() {
            assert_eq!(Mode::from_raw(i as i32), Some(m));
        }
        assert_eq!((Mode::from_raw(7), Mode::from_raw(-1)), (None, None));
        // The `windows` crate's own constants agree.
        assert_eq!(
            windows::Win32::System::Power::EffectivePowerModeBalanced.0,
            2
        );
        assert_eq!(
            windows::Win32::System::Power::EffectivePowerModeGameMode.0,
            5
        );
    }

    /// One test for everything that touches the statics (tests run in parallel threads).
    #[test]
    fn a_callback_of_an_older_generation_changes_nothing() {
        let first = next_generation();
        assert_eq!(mode(), None, "a new generation knows no mode");
        assert!(store_mode(first, 2));
        assert_eq!(mode(), Some(Mode::Balanced));
        // `stop` (or a second `start`) opens the next generation: the first one's late callback is ignored.
        let second = next_generation();
        assert!(second > first);
        assert_eq!(mode(), None, "the mode of the old registration is gone");
        assert!(!store_mode(first, 3), "a stale callback does not write");
        assert_eq!(mode(), None);
        assert!(store_mode(second, 3));
        assert_eq!(mode(), Some(Mode::HighPerformance));
        // An unknown value is stored as "unknown", not as another mode.
        assert!(store_mode(second, 99));
        assert_eq!(mode(), None);
        // A callback that does not carry the current generation does not notify either.
        fn must_not_run() {
            panic!("a stale callback notified");
        }
        *NOTIFY.lock().unwrap() = Some(must_not_run);
        // SAFETY: the callback's own signature; the context is a generation number.
        unsafe { on_mode(EFFECTIVE_POWER_MODE(2), first as usize as *const c_void) };
        *NOTIFY.lock().unwrap() = None;
        // `stop` without a registration is harmless.
        stop();
        assert_eq!(mode(), None);
    }

    /// With the real system: `cargo test -p dbb-win reads_the_power_state_of_this_machine -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the real machine; the mode arrives from a system thread"]
    fn reads_the_power_state_of_this_machine() {
        use std::sync::atomic::AtomicU32;
        static CALLS: AtomicU32 = AtomicU32::new(0);
        fn count() {
            CALLS.fetch_add(1, Ordering::SeqCst);
        }
        start(count).expect("registration");
        for _ in 0..50 {
            if mode().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let s = status();
        println!(
            "power status: {s:?}; notified {} times",
            CALLS.load(Ordering::SeqCst)
        );
        assert!(
            s.mode.is_some(),
            "the registration reports the current mode at once"
        );
        stop();
        assert_eq!(mode(), None);
    }
}
