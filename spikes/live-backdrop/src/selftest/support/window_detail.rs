//! One-line diagnostics of a top-level window: class, process, rectangle, styles, extended
//! styles, display affinity, cloak state, layered attributes, owner. Used by the fidelity test
//! to name the windows that explain a difference between the mirror and a clean grab (the
//! fidelity rule of `dbb_win::backdrop::fidelity`), and by the shadow test for its window rectangles.

use std::ffi::c_void;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, COLORREF},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::{
            GetLayeredWindowAttributes, GetWindow, GetWindowDisplayAffinity, GetWindowLongPtrW,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GWL_STYLE, GW_OWNER,
            LAYERED_WINDOW_ATTRIBUTES_FLAGS, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        },
    },
};

use dbb_win::backdrop::windows_set::{class_name, title, window_rect};

use crate::harness::os::hwnd_from_value as hwnd;

/// What a layered window reports (`GetLayeredWindowAttributes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayeredInfo {
    /// `LWA_ALPHA` is in effect: `alpha` applies to the whole window.
    pub uses_alpha: bool,
    pub alpha: u8,
    /// `LWA_COLORKEY` is in effect.
    pub uses_key: bool,
}

pub fn style(h: isize) -> u32 {
    unsafe { GetWindowLongPtrW(hwnd(h), GWL_STYLE) as u32 }
}

pub fn ex_style(h: isize) -> u32 {
    unsafe { GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32 }
}

/// `DWMWA_CLOAKED` value: 0 not cloaked, 1 by the app, 2 by the shell, 4 inherited.
pub fn cloak_value(h: isize) -> u32 {
    let mut cloaked = 0u32;
    let _ = unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    cloaked
}

/// `GetWindowDisplayAffinity` (0 = `WDA_NONE`; also 0 when the call fails).
pub fn display_affinity(h: isize) -> u32 {
    let mut affinity = 0u32;
    let _ = unsafe { GetWindowDisplayAffinity(hwnd(h), &mut affinity) };
    affinity
}

/// The layered attributes of a window with `WS_EX_LAYERED`, `None` when it is not layered or
/// the system refuses (a window that is layered through `UpdateLayeredWindow` has none: then
/// its alpha is per pixel).
pub fn layered_info(h: isize) -> Option<LayeredInfo> {
    if ex_style(h) & WS_EX_LAYERED.0 == 0 {
        return None;
    }
    let (mut key, mut alpha, mut flags) = (COLORREF(0), 0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    unsafe { GetLayeredWindowAttributes(hwnd(h), Some(&mut key), Some(&mut alpha), Some(&mut flags)) }
        .ok()?;
    Some(LayeredInfo {
        uses_alpha: flags.0 & 0x2 != 0,
        alpha,
        uses_key: flags.0 & 0x1 != 0,
    })
}

/// Executable name of the window's process (`?` when it cannot be opened).
pub fn process_name(h: isize) -> String {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return "?".into();
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    let _ = unsafe { CloseHandle(process) };
    if !ok {
        return "?".into();
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    path.rsplit('\\').next().unwrap_or(&path).to_string()
}

pub fn is_visible(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)) }.as_bool()
}

/// One line with everything the filter rule looks at.
pub fn describe_detail(h: isize) -> String {
    let rect = window_rect(h).map_or("no rect".to_string(), |r| {
        format!("({},{})-({},{}) {}x{}", r.left, r.top, r.right, r.bottom, r.width(), r.height())
    });
    let owner = unsafe { GetWindow(hwnd(h), GW_OWNER) }.map_or(0, |o| o.0 as isize);
    let layered = match layered_info(h) {
        Some(l) => format!(
            "layered(alpha {}{})",
            if l.uses_alpha { l.alpha.to_string() } else { "unset".into() },
            if l.uses_key { ", colorkey" } else { "" }
        ),
        None if ex_style(h) & WS_EX_LAYERED.0 != 0 => "layered(per-pixel, no attributes)".to_string(),
        None => "not layered".to_string(),
    };
    format!(
        "0x{h:X} {} [{}] {:?} {rect} visible {} iconic {} cloak {} style 0x{:08X} ex 0x{:08X} \
         (toolwindow {}, noactivate {}, transparent {}, noredirection {}) affinity 0x{:X} {layered} owner 0x{owner:X}",
        class_name(h),
        process_name(h),
        title(h).chars().take(28).collect::<String>(),
        unsafe { IsWindowVisible(hwnd(h)) }.as_bool(),
        unsafe { IsIconic(hwnd(h)) }.as_bool(),
        cloak_value(h),
        style(h),
        ex_style(h),
        ex_style(h) & WS_EX_TOOLWINDOW.0 != 0,
        ex_style(h) & WS_EX_NOACTIVATE.0 != 0,
        ex_style(h) & WS_EX_TRANSPARENT.0 != 0,
        ex_style(h) & WS_EX_NOREDIRECTIONBITMAP.0 != 0,
        display_affinity(h),
    )
}
