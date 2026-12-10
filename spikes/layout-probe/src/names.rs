//! Locale codes and layout display names (docs/status-items-extra.md 4.1 and 4.4).

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO639LANGNAME, LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegLoadMUIStringW, RegOpenKeyExW, HKEY,
    HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
};

const LAYOUTS_KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn trim_nul(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Cleaned like docs 4.4 says for untrusted names: control characters dropped, 64 characters at most.
pub fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(64).collect()
}

pub fn locale_name(langid: u16) -> String {
    let mut buf = [0u16; 85];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { LCIDToLocaleName(u32::from(langid), Some(&mut buf), 0) };
    if n <= 0 {
        return String::new();
    }
    trim_nul(&buf)
}

fn locale_info(name: &str, lctype: u32) -> String {
    let n = wide(name);
    let mut buf = [0u16; 128];
    // SAFETY: `n` is NUL terminated and outlives the call; the buffer too.
    let len = unsafe { GetLocaleInfoEx(PCWSTR(n.as_ptr()), lctype, Some(&mut buf)) };
    if len <= 0 {
        return String::new();
    }
    trim_nul(&buf)
}

/// "French (France)".
pub fn language_display(langid: u16) -> String {
    clean(&locale_info(
        &locale_name(langid),
        LOCALE_SLOCALIZEDDISPLAYNAME,
    ))
}

/// The two-letter code of docs 4.1 without the disambiguation: `fr` gives `FR`.
pub fn code(langid: u16) -> String {
    let name = locale_name(langid);
    locale_info(&name, LOCALE_SISO639LANGNAME).to_uppercase()
}

/// How a layout handle maps to the registry (docs 4.4).
#[derive(Debug, PartialEq, Eq)]
pub enum Klid {
    /// A key name under `Keyboard Layouts`, eight hex digits.
    Hex(String),
    /// High word `0xFxxx`: the key whose `Layout Id` equals these 12 bits.
    LayoutId(u16),
}

pub fn klid_of(hkl: usize) -> Klid {
    let low = (hkl & 0xFFFF) as u16;
    let high = ((hkl >> 16) & 0xFFFF) as u16;
    if high & 0xF000 == 0xF000 {
        Klid::LayoutId(high & 0x0FFF)
    } else if high == low {
        Klid::Hex(format!("{low:08X}"))
    } else {
        Klid::Hex(format!("{high:04X}{low:04X}"))
    }
}

struct Key(HKEY);

impl Key {
    fn open(parent: HKEY, path: &str) -> Option<Key> {
        let p = wide(path);
        let mut h = HKEY::default();
        // SAFETY: `p` is NUL terminated; `h` receives the handle.
        let r = unsafe { RegOpenKeyExW(parent, PCWSTR(p.as_ptr()), None, KEY_READ, &mut h) };
        (r == ERROR_SUCCESS).then_some(Key(h))
    }

    fn string(&self, value: &str) -> Option<String> {
        let v = wide(value);
        let mut buf = [0u16; 256];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: the buffer and its byte size outlive the call.
        let r = unsafe {
            RegGetValueW(
                self.0,
                PCWSTR::null(),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        (r == ERROR_SUCCESS).then(|| trim_nul(&buf))
    }

    fn mui_string(&self, value: &str) -> Option<String> {
        let v = wide(value);
        let mut buf = [0u16; 256];
        // SAFETY: the buffer and its byte size outlive the call.
        let r = unsafe {
            RegLoadMUIStringW(
                self.0,
                PCWSTR(v.as_ptr()),
                Some(PWSTR(buf.as_mut_ptr())),
                (buf.len() * 2) as u32,
                None,
                0,
                PCWSTR::null(),
            )
        };
        (r == ERROR_SUCCESS).then(|| trim_nul(&buf))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: closes the handle opened in `open`.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// The subkey of `Keyboard Layouts` whose `Layout Id` value equals `id`.
fn key_by_layout_id(id: u16) -> Option<String> {
    let root = Key::open(HKEY_LOCAL_MACHINE, LAYOUTS_KEY)?;
    for index in 0.. {
        let mut name = [0u16; 64];
        let mut len = name.len() as u32;
        // SAFETY: the name buffer and its length outlive the call.
        let r = unsafe {
            RegEnumKeyExW(
                root.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        let sub = trim_nul(&name);
        let Some(k) = Key::open(root.0, &sub) else {
            continue;
        };
        let found = k
            .string("Layout Id")
            .and_then(|s| u16::from_str_radix(s.trim(), 16).ok());
        if found == Some(id) {
            return Some(sub);
        }
    }
    None
}

/// The layout name and the registry key it came from.
pub fn layout_name(hkl: usize) -> (String, String) {
    let key = match klid_of(hkl) {
        Klid::Hex(s) => Some(s),
        Klid::LayoutId(id) => key_by_layout_id(id),
    };
    let Some(key) = key else {
        return (String::new(), "no key".into());
    };
    let Some(root) = Key::open(HKEY_LOCAL_MACHINE, &format!("{LAYOUTS_KEY}\\{key}")) else {
        return (String::new(), format!("{key} (not found)"));
    };
    let name = root
        .mui_string("Layout Display Name")
        .or_else(|| root.string("Layout Text"))
        .unwrap_or_default();
    (clean(&name), key)
}

/// `Preload` values (the numbered entries) under `HKCU\Keyboard Layout\Preload`, in key order.
pub fn preload() -> Vec<String> {
    use windows::Win32::System::Registry::{RegEnumValueW, HKEY_CURRENT_USER};
    let Some(k) = Key::open(HKEY_CURRENT_USER, "Keyboard Layout\\Preload") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 64];
        let mut nlen = name.len() as u32;
        let mut data = [0u16; 32];
        let mut dlen = (data.len() * 2) as u32;
        // SAFETY: both buffers and their lengths outlive the call.
        let r = unsafe {
            RegEnumValueW(
                k.0,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut nlen,
                None,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut dlen),
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        let words = &data[..(dlen as usize / 2).min(data.len())];
        out.push(format!("{}={}", trim_nul(&name), trim_nul(words)));
    }
    out
}

/// The `Languages` multi-string of the user's input profile (the language order of Settings).
pub fn profile_languages() -> String {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_MULTI_SZ};
    let Some(k) = Key::open(
        HKEY_CURRENT_USER,
        "Control Panel\\International\\User Profile",
    ) else {
        return "(key missing)".into();
    };
    let mut buf = [0u16; 512];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its byte size outlive the call.
    let r = unsafe {
        RegGetValueW(
            k.0,
            PCWSTR::null(),
            w!("Languages"),
            RRF_RT_REG_MULTI_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if r != ERROR_SUCCESS {
        return "(no Languages value)".into();
    }
    let used = (bytes as usize / 2).min(buf.len());
    buf[..used]
        .split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;
