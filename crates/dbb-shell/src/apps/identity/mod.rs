//! Which app a window belongs to, and the facts the model needs about a window (docs/shell-design.md 6.2).
//!
//! Identity is the AppUserModelID of the window's property store, else the process image path
//! (`QueryFullProcessImageNameW`), else the process id. [`resolve`] is the pure rule; the rest reads the system.
//! Every call takes a window handle by value and treats a vanished window as "no answer".

mod late;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HWND, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{
                GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW,
                MONITOR_DEFAULTTONEAREST,
            },
        },
        Storage::{
            EnhancedStorage::PKEY_AppUserModel_ID, Packaging::Appx::GetApplicationUserModelId,
        },
        System::{
            Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc},
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
                InternalGetWindowText, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
                WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
};

use super::model::{Candidate, Facts};
use super::{AppId, Hwnd};
pub(crate) use late::{forget, set_notify, take_ready};
use late::{probe, window_aumid_probe};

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

/// The window's title (empty when it has none or is gone). The stored caption: `InternalGetWindowText` never sends
/// `WM_GETTEXT` to the window, so an app that is hung or busy cannot hold the UI thread here (`GetWindowText` sends it
/// for a window of the calling process).
pub fn title(h: Hwnd) -> String {
    let mut buf = [0u16; TITLE_UNITS];
    // SAFETY: `buf` is a live local slice the call writes into.
    let n = unsafe { InternalGetWindowText(hwnd(h), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is a live local and the size passed is that of a `u32`, which is what the attribute writes.
    let r = unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    r.is_ok() && cloaked != 0
}

/// The AppUserModelID of the window's property store, when it has a non-empty one [U: availability per app]. WinUI
/// windows of packaged apps (Arc, Dia) answer with an empty value: that is no AUMID. COM must be initialised on the
/// calling thread (a window of another process answers through COM, so this can block on an app that is busy
/// starting: the UI thread asks through [`window_aumid_probe`] instead).
pub(crate) fn aumid(h: HWND) -> Option<String> {
    // SAFETY: plain calls; the interface and the string are released here. If COM is not initialised on the thread
    // the call fails and the image path is used.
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

/// The AUMID of a window: its own property, else the one of its process when that is packaged. Never blocks the
/// calling thread for long and never pumps its messages ([`probe`]); a window that is too slow to answer has its
/// process's AUMID, if any. It looks at an answer the tracker has not taken yet but never uses it up: the tracker's
/// [`window_aumid_probe`] is the only reader that consumes one.
pub(crate) fn window_aumid(h: HWND) -> Option<String> {
    match probe(h, false) {
        Aumid::Found(a) => a,
        Aumid::Slow => process_aumid(process_id(h)),
    }
}

/// The answer of [`window_aumid_probe`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Aumid {
    /// The window's identity: its AUMID, or none.
    Found(Option<String>),
    /// The window did not answer in time (it is busy, usually still starting). The answer is kept when it arrives and
    /// the tracker is told ([`set_notify`], [`take_ready`]). After [`SLOW_FALLBACK`] of this the window is given its
    /// process's AUMID instead (`Found`), so a hung app still shows in the dock.
    Slow,
}

/// The full image path of process `pid`, when it can be opened with limited rights.
pub(crate) fn image_path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed before returning; `buf` outlives the call and `len` is its capacity in units.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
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
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                rcMonitor: RECT::default(),
                rcWork: RECT::default(),
                dwFlags: 0,
            },
            szDevice: [0; 32],
        };
        if !GetMonitorInfoW(m, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return None;
        }
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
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
            return Some(Candidate {
                visible,
                ..Default::default()
            });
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
            // A window that is slow to answer does not count yet: giving it an identity from its image alone would
            // make it a second app next to its pin. The answer is read again when it arrives (`take_ready`).
            let Aumid::Found(aumid) = window_aumid_probe(w) else {
                return None;
            };
            resolve(
                aumid.as_deref(),
                image_path(pid).as_deref(),
                pid,
                &class_name(w),
            )
        }
    };
    // SAFETY: a plain call with a handle by value.
    let minimized = unsafe { IsIconic(w) }.as_bool();
    // A minimised window has no useful position (its restored one is not what `MonitorFromWindow` looks at).
    let monitor = if minimized { None } else { monitor_device(h) };
    Some(Facts {
        id,
        title: title(h),
        monitor,
        minimized,
    })
}

#[cfg(test)]
mod tests;
