//! The display name of an app, for the top bar's app name (docs/shell-design.md 6.4): the name Windows shows for the
//! window's AppUserModelID (`shell:AppsFolder\<aumid>`), else the `FileDescription` of the process image, else the
//! image's file name or the id's last part.
//!
//! Resolving touches the shell and the disk (a few milliseconds, more for the first packaged app), so an answer is
//! cached by app id and the call happens once per app, on the UI thread, when it first becomes the front app.

use std::collections::HashMap;
use std::ffi::c_void;

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::Com::{CoTaskMemFree, IBindCtx},
        UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY},
    },
};

use crate::apps::{identity, AppId, Hwnd};

/// More apps than this in the cache and it starts over (a session never has this many front apps).
const MAX_CACHED: usize = 256;

/// Display names by app id.
#[derive(Default)]
pub struct Names {
    cache: HashMap<AppId, String>,
}

impl Names {
    /// The name of app `id`, whose window `hwnd` is used to read the AUMID and the process.
    pub fn name(&mut self, id: &AppId, hwnd: Hwnd) -> String {
        if let Some(n) = self.cache.get(id) {
            return n.clone();
        }
        let name = resolve(id, hwnd);
        log::debug!("app name of {id:?}: {name:?}");
        if self.cache.len() >= MAX_CACHED {
            self.cache.clear();
        }
        self.cache.insert(id.clone(), name.clone());
        name
    }
}

fn resolve(id: &AppId, hwnd: Hwnd) -> String {
    let h = HWND(hwnd as *mut c_void);
    if let Some(name) = identity::window_aumid(h).and_then(|a| apps_folder_name(&a)).and_then(|n| clean(&n)) {
        return name;
    }
    let path = identity::image_path(identity::process_id(h));
    if let Some(name) = path.as_deref().and_then(file_description).and_then(|n| clean(&n)) {
        return name;
    }
    fallback(id, path.as_deref())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A name without surrounding blanks; `None` when nothing is left.
fn clean(raw: &str) -> Option<String> {
    let s = raw.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// The name Windows shows for an AUMID in its apps folder (Start, "All apps"), when the app is in it. An empty AUMID
/// (some windows have the property set to "") is `shell:AppsFolder\` itself, the folder named "Applications".
pub(crate) fn apps_folder_name(aumid: &str) -> Option<String> {
    let aumid = aumid.trim();
    if aumid.is_empty() {
        return None;
    }
    let path = wide(&format!("shell:AppsFolder\\{aumid}"));
    // SAFETY: `path` lives through the call; the string the call returns is freed once, after it is copied.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None::<&IBindCtx>).ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const c_void));
        s
    }
}

/// `n` UTF-16 units at `p` (which may be unaligned) up to the first NUL.
///
/// # Safety
/// `p` must point to `n` readable units.
unsafe fn read_units(p: *const u16, n: usize) -> String {
    let units: Vec<u16> = (0..n).map(|i| unsafe { p.add(i).read_unaligned() }).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&units)
}

/// `FileDescription` from the version resource of the image at `path`.
fn file_description(path: &str) -> Option<String> {
    let wpath = wide(path);
    let file = PCWSTR(wpath.as_ptr());
    // SAFETY: `wpath` lives through the calls; `data` is as long as the size the call asked for, and every pointer
    // `VerQueryValueW` returns points into it, so it stays alive while they are read.
    unsafe {
        let size = GetFileVersionInfoSizeW(file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(file, None, size, data.as_mut_ptr().cast()).ok()?;

        let mut tables: Vec<(u16, u16)> = Vec::new();
        let (mut p, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
        let translation = wide("\\VarFileInfo\\Translation");
        if VerQueryValueW(data.as_ptr().cast(), PCWSTR(translation.as_ptr()), &mut p, &mut len).as_bool() && !p.is_null() {
            for pair in 0..(len as usize / 4) {
                let at = p.cast::<u16>().add(pair * 2);
                tables.push((at.read_unaligned(), at.add(1).read_unaligned()));
            }
        }
        // The usual English tables when the resource names none (or none has the string).
        tables.extend([(0x0409, 0x04b0), (0x0409, 0x04e4)]);
        for (lang, codepage) in tables {
            let sub = wide(&format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\FileDescription"));
            let (mut p, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
            if VerQueryValueW(data.as_ptr().cast(), PCWSTR(sub.as_ptr()), &mut p, &mut len).as_bool() && !p.is_null() && len > 1 {
                if let Some(s) = clean(&read_units(p.cast::<u16>(), len as usize)) {
                    return Some(s);
                }
            }
        }
        None
    }
}

/// What to show when the system has no name: the image's file name without `.exe`, or the last part of the id, with
/// a capital first letter.
pub fn fallback(id: &AppId, image: Option<&str>) -> String {
    let from_path = |p: &str| {
        let file = p.rsplit(['\\', '/']).next().unwrap_or(p);
        let stem = file.rsplit_once('.').map_or(file, |(stem, ext)| if ext.eq_ignore_ascii_case("exe") { stem } else { file });
        stem.to_string()
    };
    let raw = match (image, id) {
        (Some(p), _) => from_path(p),
        (None, AppId::Path(p)) => from_path(p),
        (None, AppId::Aumid(a)) => a.rsplit(['.', '!', '_']).find(|s| !s.is_empty()).unwrap_or(a).to_string(),
        (None, AppId::Process(_)) => String::new(),
    };
    let mut chars = raw.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "App".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fallback_is_the_image_name_without_exe() {
        let id = AppId::Path("c:\\windows\\notepad.exe".into());
        assert_eq!(fallback(&id, Some("C:\\Windows\\notepad.exe")), "Notepad");
        assert_eq!(fallback(&id, None), "Notepad");
        assert_eq!(fallback(&AppId::Process(4), Some("C:\\x\\my.tool.EXE")), "My.tool");
        assert_eq!(fallback(&AppId::Process(4), Some("C:\\x\\README")), "README");
    }

    #[test]
    fn the_fallback_of_an_aumid_is_its_last_part() {
        assert_eq!(fallback(&AppId::Aumid("microsoft.windows.explorer".into()), None), "Explorer");
        assert_eq!(fallback(&AppId::Aumid("microsoft.windowscalculator_8wekyb3d8bbwe!app".into()), None), "App");
        assert_eq!(fallback(&AppId::Aumid("solo".into()), None), "Solo");
    }

    #[test]
    fn an_unknown_process_is_just_app() {
        assert_eq!(fallback(&AppId::Process(9), None), "App");
    }

    #[test]
    fn an_empty_aumid_has_no_name() {
        assert_eq!(apps_folder_name(""), None);
        assert_eq!(apps_folder_name("  "), None);
    }

    #[test]
    fn names_are_trimmed_and_blank_ones_dropped() {
        assert_eq!(clean("  Notepad \r\n").as_deref(), Some("Notepad"));
        assert_eq!(clean("   "), None);
    }

    #[test]
    fn a_system_image_has_a_file_description() {
        let d = file_description("C:\\Windows\\System32\\notepad.exe").expect("notepad has a version resource");
        assert!(!d.is_empty());
    }

    #[test]
    fn our_own_image_carries_its_file_description() {
        // `build.rs` embeds the version resource; Windows' own parser must read it back.
        let exe = std::env::current_exe().expect("the test executable");
        assert_eq!(file_description(&exe.to_string_lossy()).as_deref(), Some("dbb shell"));
    }

    #[test]
    fn a_missing_image_has_none_and_the_name_falls_back_once() {
        assert!(file_description("C:\\no\\such\\file.exe").is_none());
        let mut names = Names::default();
        let id = AppId::Path("c:\\no\\such\\tool.exe".into());
        assert_eq!(names.name(&id, 1), "Tool");
        assert_eq!(names.cache.len(), 1);
        assert_eq!(names.name(&id, 1), "Tool");
    }
}
