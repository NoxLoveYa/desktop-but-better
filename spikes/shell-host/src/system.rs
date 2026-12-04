//! The "Transparency effects" setting: read it, switch it for a few seconds, put it back.
//!
//! The setting is `EnableTransparency` under `HKCU\Software\Microsoft\Windows\CurrentVersion\
//! Themes\Personalize`; DWM and `UISettings.AdvancedEffectsEnabled` follow a `WM_SETTINGCHANGE`
//! ("ImmersiveColorSet") broadcast. [`TransparencyGuard`] restores the value in `drop`, so a
//! panic restores it too.

use std::sync::mpsc;
use std::time::Duration;

use windows::{
    core::{w, IInspectable, PCWSTR},
    Foundation::TypedEventHandler,
    UI::ViewManagement::UISettings,
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
            KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_VALUE_TYPE,
        },
        UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        },
    },
};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const VALUE: PCWSTR = w!("EnableTransparency");

/// `EnableTransparency` from the registry (1 when absent, as Windows treats it).
pub fn enable_transparency() -> u32 {
    let mut key = HKEY::default();
    // SAFETY: plain registry calls with live locals.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_QUERY_VALUE, &mut key).is_err() {
            return 1;
        }
        let (mut data, mut size, mut kind) = (1u32, 4u32, REG_VALUE_TYPE::default());
        let r = RegQueryValueExW(
            key,
            VALUE,
            None,
            Some(&mut kind),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        if r.is_ok() && kind == REG_DWORD {
            data
        } else {
            1
        }
    }
}

fn set_enable_transparency(value: u32) -> Result<(), String> {
    let mut key = HKEY::default();
    // SAFETY: plain registry calls with live locals.
    unsafe {
        let r = RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_SET_VALUE, &mut key);
        if r.is_err() {
            return Err(format!("RegOpenKeyExW: {r:?}"));
        }
        let r = RegSetValueExW(key, VALUE, None, REG_DWORD, Some(&value.to_le_bytes()));
        let _ = RegCloseKey(key);
        if r.is_err() {
            return Err(format!("RegSetValueExW: {r:?}"));
        }
        let mut result = 0usize;
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").0 as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut result),
        );
    }
    Ok(())
}

/// `UISettings.AdvancedEffectsEnabled` and a counter of its change events.
pub struct Effects {
    ui: UISettings,
    rx: mpsc::Receiver<()>,
    _token: i64,
}

impl Effects {
    pub fn new() -> Result<Self, String> {
        let ui = UISettings::new().map_err(|e| format!("UISettings: {e}"))?;
        let (tx, rx) = mpsc::channel();
        let token = ui
            .AdvancedEffectsEnabledChanged(&TypedEventHandler::<UISettings, IInspectable>::new(
                move |_, _| {
                    let _ = tx.send(());
                    Ok(())
                },
            ))
            .map_err(|e| format!("AdvancedEffectsEnabledChanged: {e}"))?;
        Ok(Self { ui, rx, _token: token })
    }

    pub fn enabled(&self) -> bool {
        self.ui.AdvancedEffectsEnabled().unwrap_or(true)
    }

    /// Waits up to `timeout` for a change event; true when one arrived.
    pub fn wait_changed(&self, timeout: Duration) -> bool {
        self.rx.recv_timeout(timeout).is_ok()
    }
}

/// Switches transparency effects off; puts the old value back when dropped.
pub struct TransparencyGuard {
    original: u32,
    restored: bool,
}

impl TransparencyGuard {
    pub fn off() -> Result<Self, String> {
        let original = enable_transparency();
        let guard = Self { original, restored: false };
        set_enable_transparency(0)?;
        Ok(guard)
    }

    /// Restores now (also done by `drop`).
    pub fn restore(&mut self) -> Result<(), String> {
        if self.restored {
            return Ok(());
        }
        self.restored = true;
        set_enable_transparency(self.original)
    }
}

impl Drop for TransparencyGuard {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("!! could not restore EnableTransparency={}: {e}", self.original);
        }
    }
}
