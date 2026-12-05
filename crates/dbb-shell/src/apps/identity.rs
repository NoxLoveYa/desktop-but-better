//! Which app a window belongs to, and the facts the model needs about a window (docs/shell-design.md 6.2).
//!
//! Identity is the AppUserModelID of the window's property store, else the process image path
//! (`QueryFullProcessImageNameW`), else the process id. [`resolve`] is the pure rule; the rest reads the system.
//! Every call takes a window handle by value and treats a vanished window as "no answer".

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST},
        },
        Storage::{EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId},
        System::{
            Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc},
            Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
                IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
};

use super::model::{Candidate, Facts};
use super::{AppId, Hwnd};

/// Longest title kept, in UTF-16 units. The bar truncates with an ellipsis long before this.
const TITLE_UNITS: usize = 512;

/// Window classes of File Explorer's folder windows (the classic one and the older explorer-view one).
fn is_explorer_class(class: &str) -> bool {
    matches!(class, "CabinetWClass" | "ExploreWClass")
}

/// The identity from what could be read: a folder window of `explorer.exe` is File Explorer (its windows carry no
/// AUMID that matches the pin, and the process image alone would also cover the desktop and the taskbar), else the
/// AUMID wins, then the image path, then the process. An empty AUMID counts as none.
pub fn resolve(aumid: Option<&str>, image_path: Option<&str>, pid: u32, class: &str) -> AppId {
    if is_explorer_class(class) && image_path.is_some_and(AppId::is_explorer_image) {
        return AppId::explorer();
    }
    aumid
        .and_then(AppId::from_aumid)
        .or_else(|| image_path.and_then(AppId::from_path))
        .unwrap_or(AppId::Process(pid))
}

fn hwnd(h: Hwnd) -> HWND {
    HWND(h as *mut _)
}

pub(crate) fn process_id(h: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes through.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The window's title (empty when it has none or is gone).
pub fn title(h: Hwnd) -> String {
    let mut buf = [0u16; TITLE_UNITS];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { GetWindowTextW(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live local and the size passed is that of a `u32`, which is what the attribute writes.
    let r = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32) };
    r.is_ok() && cloaked != 0
}

/// The AppUserModelID of the window's property store, when it has a non-empty one [U: availability per app]. WinUI
/// windows of packaged apps (Arc, Dia) answer with an empty value: that is no AUMID.
pub(crate) fn aumid(h: HWND) -> Option<String> {
    // SAFETY: plain calls; the interface and the string are released here. COM must be initialised on the thread
    // (the composition host does it); if it is not, the call fails and the image path is used.
    let text = unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s
    };
    text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The AppUserModelID of a packaged (MSIX/UWP) process, `<package family>!<app id>`; `None` for a classic process
/// (`APPMODEL_ERROR_NO_APPLICATION`) or one that cannot be opened.
pub(crate) fn process_aumid(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; `buf` outlives the call and `len` is its capacity in units.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 130]; // APPLICATION_USER_MODEL_ID_MAX_LENGTH
        let mut len = buf.len() as u32;
        let r = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        if r != ERROR_SUCCESS || len < 2 {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..len as usize - 1]);
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    }
}

/// The AUMID of a window: its own property, else the one of its process when that is packaged.
pub(crate) fn window_aumid(h: HWND) -> Option<String> {
    aumid(h).or_else(|| process_aumid(process_id(h)))
}

/// The full image path of process `pid`, when it can be opened with limited rights.
pub(crate) fn image_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; `buf` outlives the call and `len` is its capacity in units.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Device name (`\\.\DISPLAY1`) of the monitor the window is mostly on.
pub fn monitor_device(h: Hwnd) -> Option<String> {
    // SAFETY: plain calls; `info` is a live local whose `cbSize` is set, as the call requires.
    unsafe {
        let m = MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST);
        if m.is_invalid() {
            return None;
        }
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO { cbSize: size_of::<MONITORINFOEXW>() as u32, rcMonitor: RECT::default(), rcWork: RECT::default(), dwFlags: 0 },
            szDevice: [0; 32],
        };
        if !GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return None;
        }
        let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
        Some(String::from_utf16_lossy(&info.szDevice[..len]))
    }
}

/// What the system says about the window, for the taskbar-button rule. `None` when the window is gone.
pub fn candidate(h: Hwnd, our_pid: u32) -> Option<Candidate> {
    let w = hwnd(h);
    // SAFETY: plain calls with a handle by value.
    unsafe {
        if !IsWindow(Some(w)).as_bool() {
            return None;
        }
        let visible = IsWindowVisible(w).as_bool();
        if !visible {
            // Nothing else matters: it does not count. Skip the other calls (hidden windows are most of the events).
            return Some(Candidate { visible, ..Default::default() });
        }
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        Some(Candidate {
            visible,
            owned: GetWindow(w, GW_OWNER).is_ok_and(|o| !o.0.is_null()),
            appwindow: ex & WS_EX_APPWINDOW.0 != 0,
            toolwindow: ex & WS_EX_TOOLWINDOW.0 != 0,
            noactivate: ex & WS_EX_NOACTIVATE.0 != 0,
            cloaked: is_cloaked(w),
            ours: process_id(w) == our_pid,
            class: class_name(w),
        })
    }
}

/// The facts of a window that counts as a taskbar window; `None` when it is gone or does not count. `known` is
/// the identity the model already has: it is kept instead of asking the property store again (a window's app does
/// not change, and `HSHELL_REDRAW` arrives for every title change).
pub fn read(h: Hwnd, our_pid: u32, known: Option<&AppId>) -> Option<Facts> {
    if !candidate(h, our_pid)?.counts() {
        return None;
    }
    let w = hwnd(h);
    let id = match known {
        Some(id) => id.clone(),
        None => {
            let pid = process_id(w);
            resolve(window_aumid(w).as_deref(), image_path(pid).as_deref(), pid, &class_name(w))
        }
    };
    // SAFETY: a plain call with a handle by value.
    let minimized = unsafe { IsIconic(w) }.as_bool();
    // A minimised window has no useful position (its restored one is not what `MonitorFromWindow` looks at).
    let monitor = if minimized { None } else { monitor_device(h) };
    Some(Facts { id, title: title(h), monitor, minimized })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aumid_wins_over_the_path() {
        assert_eq!(resolve(Some("Foo.Bar"), Some("C:\\x.exe"), 7, "Foo"), AppId::Aumid("foo.bar".into()));
    }

    #[test]
    fn the_path_is_used_without_an_aumid_or_with_an_empty_one() {
        assert_eq!(resolve(None, Some("C:\\X.EXE"), 7, ""), AppId::Path("c:\\x.exe".into()));
        assert_eq!(resolve(Some("  "), Some("C:\\X.EXE"), 7, ""), AppId::Path("c:\\x.exe".into()));
    }

    #[test]
    fn the_process_is_the_last_resort() {
        assert_eq!(resolve(None, None, 7, ""), AppId::Process(7));
        assert_eq!(resolve(Some(""), Some(""), 7, ""), AppId::Process(7));
    }

    #[test]
    fn an_explorer_folder_window_is_file_explorer_whatever_it_reports() {
        let exe = Some(r"C:\Windows\explorer.exe");
        for class in ["CabinetWClass", "ExploreWClass"] {
            for aumid in [None, Some(""), Some("Microsoft.Windows.Explorer"), Some("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\explorer.exe")] {
                assert_eq!(resolve(aumid, exe, 7, class), AppId::explorer(), "{class} {aumid:?}");
            }
        }
        // The class alone is not enough: the image must be explorer.exe.
        assert_eq!(resolve(None, Some(r"C:\x\other.exe"), 7, "CabinetWClass"), AppId::Path(r"c:\x\other.exe".into()));
        assert_eq!(resolve(None, None, 7, "CabinetWClass"), AppId::Process(7));
        // Other windows of explorer.exe (the desktop, popups) keep their image identity.
        assert_eq!(resolve(None, exe, 7, "Progman"), AppId::Path(r"c:\windows\explorer.exe".into()));
        assert_eq!(resolve(None, exe, 7, "#32770"), AppId::Path(r"c:\windows\explorer.exe".into()));
    }

    #[test]
    fn a_window_that_is_gone_has_no_facts() {
        assert!(candidate(1, 0).is_none());
        assert!(read(1, 0, None).is_none());
        assert_eq!(title(1), "");
        assert!(image_path(0xFFFF_FFF0).is_none());
    }

    /// Read-only dump of every top-level window of a process whose image path contains `DBB_DIAG_EXE` (default
    /// `WindowsApps`): class, title, styles, AUMID, cloaking, and what `resolve` makes of it.
    /// `cargo test -p dbb-shell windows_dry_run -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the windows of this PC"]
    fn windows_dry_run() {
        use windows::Win32::{
            Foundation::LPARAM,
            System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
            UI::WindowsAndMessaging::EnumWindows,
        };
        unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> windows::core::BOOL {
            // SAFETY: `lp` is the `&mut Vec<isize>` below, alive for the whole call.
            unsafe { &mut *(lp.0 as *mut Vec<isize>) }.push(h.0 as isize);
            windows::core::BOOL(1)
        }
        let needle = std::env::var("DBB_DIAG_EXE").unwrap_or_else(|_| "WindowsApps".into()).to_lowercase();
        // SAFETY: COM for the property store; never uninitialised (the test process ends).
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut list: Vec<isize> = Vec::new();
        // SAFETY: the callback only pushes into `list`.
        let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize)) };
        for h in list {
            let w = hwnd(h);
            let pid = process_id(w);
            let Some(image) = image_path(pid) else { continue };
            if !image.to_lowercase().contains(&needle) {
                continue;
            }
            let cand = candidate(h, 0).unwrap_or_default();
            let class = class_name(w);
            let (a, proc_a) = (aumid(w), process_aumid(pid));
            let a = a.or_else(|| proc_a.clone());
            // SAFETY: plain calls.
            let (owner, ex) = unsafe { (GetWindow(w, GW_OWNER).map(|o| o.0 as isize).unwrap_or(0), GetWindowLongPtrW(w, GWL_EXSTYLE) as u32) };
            println!(
                "hwnd={h:#x} pid={pid} class={class:?} title={:?} visible={} cloaked={} owner={owner:#x} ex={ex:#x} counts={}\n    image={image}\n    window aumid={:?} process aumid={proc_a:?}\n    resolve={:?}",
                title(h),
                cand.visible,
                cand.cloaked,
                cand.counts(),
                aumid(w),
                resolve(a.as_deref(), Some(&image), pid, &class),
            );
        }
    }

    #[test]
    fn a_classic_process_has_no_package_aumid() {
        assert_eq!(process_aumid(std::process::id()), None);
        assert_eq!(process_aumid(0xFFFF_FFF0), None);
    }

    #[test]
    fn our_own_process_has_an_image_path() {
        let p = image_path(std::process::id()).expect("own image path");
        assert!(p.to_lowercase().ends_with(".exe"));
    }
}
