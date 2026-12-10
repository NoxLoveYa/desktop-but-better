//! Locale codes (`docs/status-items-extra.md` 4.1) and layout display names (4.4): the registry side.

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SABBREVLANGNAME, LOCALE_SISO3166CTRYNAME,
    LOCALE_SISO639LANGNAME, LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegLoadMUIStringW, RegOpenKeyExW, HKEY,
    HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
};

const LAYOUTS_KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";
/// The most characters of a name: registry values and third-party TIP descriptions are untrusted.
const NAME_CAP: usize = 64;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn trim_nul(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// A name from the registry or a TIP: control characters dropped, 64 characters at most, trimmed.
pub fn clean(s: &str) -> String {
    let kept: String = s.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(NAME_CAP).collect()
}

// --- codes --------------------------------------------------------------------------------------------------------

/// What the code of an entry is made from (one locale).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    pub langid: u16,
    /// `LOCALE_SISO639LANGNAME`, empty when the locale has no two-letter name.
    pub lang: String,
    /// `LOCALE_SISO3166CTRYNAME`.
    pub region: String,
    /// `LOCALE_SABBREVLANGNAME`: three letters.
    pub abbrev: String,
}

impl Locale {
    /// The language part: the two-letter name, else the three-letter one (rule 3), else the id in hex.
    fn base(&self) -> String {
        if !self.lang.is_empty() {
            self.lang.to_uppercase()
        } else if !self.abbrev.is_empty() {
            self.abbrev.to_uppercase()
        } else {
            format!("{:04X}", self.langid)
        }
    }
}

/// The codes of the list, in its order (`docs/status-items-extra.md` 4.1):
///
/// 1. entries that share the language but not the locale get language and region (`EN-US`, `EN-GB`);
/// 2. entries that still share a code (the same locale twice, as French AZERTY and BÉPO) get their 1-based position
///    among them (`FR1`, `FR2`);
/// 3. a locale without a two-letter name uses its three-letter one.
pub fn codes(locales: &[Locale]) -> Vec<String> {
    let bases: Vec<String> = locales.iter().map(Locale::base).collect();
    let first: Vec<String> = locales
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mixed = locales
                .iter()
                .enumerate()
                .any(|(j, o)| bases[j] == bases[i] && o.langid != l.langid);
            if mixed && !l.region.is_empty() {
                format!("{}-{}", bases[i], l.region.to_uppercase())
            } else {
                bases[i].clone()
            }
        })
        .collect();
    first
        .iter()
        .enumerate()
        .map(|(i, code)| {
            let same = first.iter().filter(|c| *c == code).count();
            if same > 1 {
                let position = first[..i].iter().filter(|c| *c == code).count() + 1;
                format!("{code}{position}")
            } else {
                code.clone()
            }
        })
        .collect()
}

fn locale_name(langid: u16) -> String {
    let mut buf = [0u16; 85];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { LCIDToLocaleName(u32::from(langid), Some(&mut buf), 0) };
    if n <= 0 {
        return String::new();
    }
    trim_nul(&buf)
}

fn locale_info(name: &[u16], lctype: u32) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `name` is NUL terminated and outlives the call; the buffer too.
    let len = unsafe { GetLocaleInfoEx(PCWSTR(name.as_ptr()), lctype, Some(&mut buf)) };
    if len <= 0 {
        return String::new();
    }
    trim_nul(&buf)
}

/// The locale of a language id, with the three names a code can use.
pub fn locale_of(langid: u16) -> Locale {
    let name = wide(&locale_name(langid));
    if name.len() <= 1 {
        return Locale {
            langid,
            ..Locale::default()
        };
    }
    Locale {
        langid,
        lang: locale_info(&name, LOCALE_SISO639LANGNAME),
        region: locale_info(&name, LOCALE_SISO3166CTRYNAME),
        abbrev: locale_info(&name, LOCALE_SABBREVLANGNAME),
    }
}

/// The code of a language id alone (no list to disambiguate against): `fr` gives `FR`.
pub fn code_of(langid: u16) -> String {
    locale_of(langid).base()
}

/// "French (France)".
pub fn language_display(langid: u16) -> String {
    let name = wide(&locale_name(langid));
    if name.len() <= 1 {
        return String::new();
    }
    clean(&locale_info(&name, LOCALE_SLOCALIZEDDISPLAYNAME))
}

// --- layout names -------------------------------------------------------------------------------------------------

/// How a layout handle maps to the registry (`docs/status-items-extra.md` 4.4).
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

pub(super) struct Key(pub(super) HKEY);

impl Key {
    pub(super) fn open(parent: HKEY, path: &str) -> Option<Key> {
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
        let found = Key::open(root.0, &sub)
            .and_then(|k| k.string("Layout Id"))
            .and_then(|s| u16::from_str_radix(s.trim(), 16).ok());
        if found == Some(id) {
            return Some(sub);
        }
    }
    None
}

/// The display name of a layout handle ("US", "French"), empty when the registry has none.
pub fn layout_name(hkl: usize) -> String {
    let key = match klid_of(hkl) {
        Klid::Hex(s) => Some(s),
        Klid::LayoutId(id) => key_by_layout_id(id),
    };
    let Some(key) = key else {
        return String::new();
    };
    let Some(k) = Key::open(HKEY_LOCAL_MACHINE, &format!("{LAYOUTS_KEY}\\{key}")) else {
        return String::new();
    };
    let name = k
        .mui_string("Layout Display Name")
        .or_else(|| k.string("Layout Text"))
        .unwrap_or_default();
    clean(&name)
}
