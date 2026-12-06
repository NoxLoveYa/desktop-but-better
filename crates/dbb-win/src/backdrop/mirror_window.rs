//! The mirror window: a window of ours the size of the region, directly under the glass, that DWM
//! fills with the thumbnails.
//!
//! No redirection bitmap (the thumbnails are its only content), layered and click-through (the
//! system hit test skips the window altogether, also for windows of other threads: `HTTRANSPARENT`
//! from the window procedure only reaches windows of the same thread), never activated, no taskbar
//! button. Its window procedure also forwards `WM_SETTINGCHANGE`, which reaches every top-level
//! window, hidden and cloaked ones included, to the animation settings.

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, LoadCursorW, RegisterClassExW,
            SetLayeredWindowAttributes, ShowWindow, IDC_ARROW, LWA_ALPHA, SW_SHOWNOACTIVATE,
            WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_SETTINGCHANGE, WNDCLASSEXW,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
            WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

use super::{
    anim::settings::on_setting_change,
    error::{win32, Result},
    geometry::Region,
    source::HideMode,
};

/// `HTTRANSPARENT`: the hit test passes to the window below.
const HTTRANSPARENT: isize = -1;
/// `MA_NOACTIVATE`: a click does not activate the window.
const MA_NOACTIVATE: isize = 3;

/// Where "off every monitor" is.
pub(super) const OFFSCREEN: i32 = -30_000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // The mirror never takes input: the window itself hands every click to what is below.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_ERASEBKGND => LRESULT(1),
        // The animation settings are read again when the person changes one.
        WM_SETTINGCHANGE => {
            on_setting_change(wparam.0);
            LRESULT(0)
        }
        // SAFETY: forwarding the message this procedure was called with.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Where the mirror window goes for `region`.
pub(super) fn position(region: Region, hide: HideMode) -> (i32, i32) {
    if hide == HideMode::Offscreen {
        (OFFSCREEN, OFFSCREEN)
    } else {
        (region.x, region.y)
    }
}

/// The mirror window, created hidden on the calling (UI) thread.
pub(super) fn create_window(region: Region, hide: HideMode) -> Result<HWND> {
    // SAFETY: a plain call; null asks for this process's module.
    let instance = unsafe { GetModuleHandleW(None) }.map_err(win32("GetModuleHandleW"))?;
    let class_name = wide("dbb-backdrop-mirror");
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        // SAFETY: a plain call loading a system cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    // SAFETY: `class` points at live strings. Registering twice fails with "class exists": harmless.
    unsafe { RegisterClassExW(&class) };
    let ex = WS_EX_TOPMOST
        | WS_EX_TOOLWINDOW
        | WS_EX_NOACTIVATE
        | WS_EX_LAYERED
        | WS_EX_TRANSPARENT
        | WS_EX_NOREDIRECTIONBITMAP;
    let (x, y) = position(region, hide);
    let title = wide("dbb backdrop mirror");
    // SAFETY: the class and title strings are live for the call.
    unsafe {
        CreateWindowExW(
            ex,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            region.w as i32,
            region.h as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(win32("CreateWindowExW (mirror)"))
}

/// A mirror-kind window the size of `region`, off every monitor, layered at full opacity,
/// click-through and shown: a destination for tests that put thumbnails into it and capture it.
/// The caller destroys it.
pub fn create_hidden_window(region: Region) -> Result<HWND> {
    let hwnd = create_window(region, HideMode::Offscreen)?;
    // SAFETY: plain calls on the window just created.
    unsafe { SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA) }
        .map_err(win32("SetLayeredWindowAttributes"))?;
    // SAFETY: as above; the return value is the previous visibility, not an error.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    Ok(hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

    #[test]
    fn the_window_is_off_every_monitor_only_for_the_offscreen_variant() {
        let region = Region {
            x: 40,
            y: -10,
            w: 300,
            h: 60,
        };
        assert_eq!(position(region, HideMode::Cloak), (40, -10));
        assert_eq!(position(region, HideMode::Under), (40, -10));
        assert_eq!(
            position(region, HideMode::Offscreen),
            (OFFSCREEN, OFFSCREEN)
        );
    }

    #[test]
    fn a_hidden_window_can_be_made_and_destroyed() {
        let region = Region {
            x: 0,
            y: 0,
            w: 64,
            h: 32,
        };
        let hwnd = create_hidden_window(region).expect("a window");
        // SAFETY: the window was made above, on this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}
