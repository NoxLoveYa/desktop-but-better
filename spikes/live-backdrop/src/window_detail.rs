//! One-line diagnostics of a top-level window: class, process, rectangle, styles, extended
//! styles, display affinity, cloak state, layered attributes, owner. Used by the fidelity test
//! to name the windows that explain a difference between the mirror and a clean grab (the
//! fidelity rule of `windows_set::skip_reason`), and by the shadow test for its window rectangles.

use std::ffi::c_void;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, COLORREF, RECT},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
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

use crate::windows_set::{class_name, hwnd, title, window_rect, Rect};

/// What a layered window reports (`GetLayeredWindowAttributes`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayeredInfo {
    /// `LWA_ALPHA` is in effect: `alpha` applies to the whole window.
    pub uses_alpha: bool,
    pub alpha: u8,
    /// `LWA_COLORKEY` is in effect.
    pub uses_key: bool,
}

/// The window's `DWMWA_EXTENDED_FRAME_BOUNDS` (the visible frame, without the invisible resize
/// border), when DWM answers.
pub fn frame_bounds(h: isize) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    Some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

/// The opacity DWM composes the window with on the monitor because of its layered attributes:
/// `alpha` for `LWA_ALPHA`, 255 for everything else (not layered, per-pixel alpha, colour key).
pub fn layered_opacity(h: isize) -> u8 {
    match layered_info(h) {
        Some(l) if l.uses_alpha => l.alpha,
        _ => 255,
    }
}

/// Whether DWM plays its open, hide and close animations for a window with these styles: only a
/// window with a system frame does (`WS_CAPTION`: a `WS_OVERLAPPEDWINDOW`, an owned dialog), and not
/// when it is a tool window or layered. Popups, tooltips, menus, tool windows and layered windows
/// appear and vanish in one frame (the LB2b-2 matrix, `anim_curves::kind_is_animated`). A window
/// whose app set `DWMWA_TRANSITIONS_FORCEDISABLED` also does not animate; that attribute is set-only,
/// so those windows cannot be told apart and get a short synthetic animation they should not have.
pub fn animates_by_style(style: u32, ex_style: u32) -> bool {
    /// `WS_CAPTION` = `WS_BORDER | WS_DLGFRAME`.
    const WS_CAPTION_BITS: u32 = 0x00C0_0000;
    style & WS_CAPTION_BITS == WS_CAPTION_BITS
        && ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0) == 0
}

/// [`animates_by_style`] for a window that exists.
pub fn animates(h: isize) -> bool {
    animates_by_style(style(h), ex_style(h))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout::Region, mirror::create_hidden_window, windows_set::skip_reason};
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, SetLayeredWindowAttributes, LWA_ALPHA,
    };

    #[test]
    fn a_layered_window_is_skipped_at_alpha_0_and_kept_with_its_opacity_otherwise() {
        let region = Region { x: 0, y: 0, w: 64, h: 32 };
        let w = create_hidden_window(region).expect("a window");
        let h = w.0 as isize;
        let set = |alpha: u8| unsafe { SetLayeredWindowAttributes(w, Default::default(), alpha, LWA_ALPHA) }.unwrap();
        set(255);
        assert_eq!((layered_opacity(h), skip_reason(h)), (255, None));
        set(128);
        assert_eq!((layered_opacity(h), skip_reason(h)), (128, None));
        set(1);
        assert_eq!((layered_opacity(h), skip_reason(h)), (1, None));
        set(0);
        assert_eq!(layered_opacity(h), 0);
        assert!(skip_reason(h).is_some_and(|r| r.contains("alpha 0")));
        let _ = unsafe { DestroyWindow(w) };
    }

    #[test]
    fn only_windows_with_a_system_frame_animate() {
        use windows::Win32::UI::WindowsAndMessaging::{
            WS_CAPTION, WS_EX_DLGMODALFRAME, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU,
        };
        let styles = |s: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE| s.0;
        // A framed window and an owned dialog (`WS_POPUP | WS_CAPTION`) animate.
        assert!(animates_by_style(styles(WS_OVERLAPPEDWINDOW), 0));
        assert!(animates_by_style(
            styles(WS_POPUP | WS_CAPTION | WS_SYSMENU),
            WS_EX_DLGMODALFRAME.0
        ));
        // A popup, a tool window and a layered window do not.
        assert!(!animates_by_style(styles(WS_POPUP), 0));
        assert!(!animates_by_style(styles(WS_OVERLAPPEDWINDOW), WS_EX_TOOLWINDOW.0));
        assert!(!animates_by_style(styles(WS_OVERLAPPEDWINDOW), WS_EX_LAYERED.0));
        assert!(!animates_by_style(styles(WS_POPUP), WS_EX_LAYERED.0));
        // A window that is gone has no styles.
        assert!(!animates_by_style(0, 0));
        // The message-only / thickframe-only styles of some apps are not "framed" (not measured).
        assert!(!animates_by_style(0x0004_0000, 0));
    }

    #[test]
    fn a_window_that_is_not_layered_has_full_opacity() {
        // The desktop window is not layered.
        let desktop = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert_eq!(layered_opacity(desktop.0 as isize), 255);
    }
}
