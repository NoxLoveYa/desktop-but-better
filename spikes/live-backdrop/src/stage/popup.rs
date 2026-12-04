//! The popups a script opens over the stage: a popup window, a menu and a tooltip.

use super::*;

/// Palette entry of the tooltip-like popup.
pub const POPUP_PALETTE: usize = 9;

/// Opens a popup, holds it for `spec.hold`, closes it.
pub(super) fn open_popup(stage: HWND, kind: Popup, spec: PopupSpec) -> PopupSpan {
    match kind {
        Popup::Menu => open_menu(stage, spec),
        Popup::Tooltip => open_tooltip(spec),
    }
}

/// A real menu: the system's `#32768` window, shown by `TrackPopupMenuEx` without a fade
/// (`TPM_NOANIMATION`), ended by a timer message after `hold`. Runs the menu's own message
/// loop, so the stage does nothing else meanwhile.
pub(super) fn open_menu(stage: HWND, spec: PopupSpec) -> PopupSpan {
    let opened = qpc_100ns();
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return PopupSpan {
            opened,
            closed: qpc_100ns(),
        };
    };
    for i in 1..=5usize {
        let text = wide(&format!("Menu item {i}"));
        let _ = unsafe { AppendMenuW(menu, MF_STRING, i, PCWSTR(text.as_ptr())) };
    }
    unsafe { SetTimer(Some(stage), 1, spec.hold.as_millis() as u32, None) };
    let _ = unsafe {
        TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_NOANIMATION).0,
            spec.x,
            spec.y,
            stage,
            None,
        )
    };
    let _ = unsafe { KillTimer(Some(stage), 1) };
    let _ = unsafe { DestroyMenu(menu) };
    PopupSpan {
        opened,
        closed: qpc_100ns(),
    }
}

/// A tooltip-like window: topmost tool window, never activated, one solid colour.
pub(super) fn open_tooltip(spec: PopupSpec) -> PopupSpan {
    let opened = qpc_100ns();
    let failed = || PopupSpan {
        opened,
        closed: qpc_100ns(),
    };
    let Ok(instance) = (unsafe { GetModuleHandleW(None) }) else {
        return failed();
    };
    let class_name = wide("live-backdrop-popup");
    let [r, g, b] = palette(POPUP_PALETTE);
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(popup_proc),
        hInstance: instance.into(),
        hbrBackground: unsafe {
            CreateSolidBrush(windows::Win32::Foundation::COLORREF(
                u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16,
            ))
        },
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            spec.x,
            spec.y,
            spec.w,
            spec.h,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }) else {
        return failed();
    };
    let insert_after = spec.below.map_or(HWND_TOPMOST, hwnd_from_value);
    let opened = qpc_100ns();
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(insert_after),
            spec.x,
            spec.y,
            spec.w,
            spec.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
    sleep_pumping(spec.hold);
    let _ = unsafe { DestroyWindow(hwnd) };
    PopupSpan {
        opened,
        closed: qpc_100ns(),
    }
}

unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(3), // MA_NOACTIVATE
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
