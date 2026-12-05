//! The tip of a tray icon in the top bar: the text the app gave the icon, in a small label under it after the pointer
//! rested on the icon (docs/visual-design.md 4). It is the system's tooltip control in tracking mode (one window, made on
//! first use on the UI thread, hidden between tips): it never takes the activation or the mouse, and it needs no window of
//! ours. The look is the system's, not our glass: a glass label would be a window of its own on every bar.
//!
//! [`left_of`] (where the label goes) is pure; the rest is the control's messages.

use std::cell::Cell;

use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Controls::{
                InitCommonControlsEx, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, TOOLTIPS_CLASSW, TTF_ABSOLUTE, TTF_TRACK, TTM_ADDTOOLW,
                TTM_GETBUBBLESIZE, TTM_SETMAXTIPWIDTH, TTM_SETTOOLINFOW, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTS_ALWAYSTIP, TTS_NOPREFIX,
                TTTOOLINFOW,
            },
            WindowsAndMessaging::{CreateWindowExW, SendMessageW, CW_USEDEFAULT, WS_EX_TOPMOST, WS_POPUP},
        },
    },
};

/// The widest a tip gets before it wraps, in pixels.
const MAX_WIDTH: isize = 480;
/// The tool's id: there is one tool, the tip.
const TOOL_ID: usize = 1;

thread_local! {
    /// The tooltip window (0: not made yet) and whether a tip is shown. UI thread only.
    static TIP: Cell<isize> = const { Cell::new(0) };
    static SHOWN: Cell<bool> = const { Cell::new(false) };
}

/// The left edge of a label `w` wide centred on `cx`, kept inside `[min, max]` (the work area of the monitor): the label
/// of an icon near the edge of the screen slides in instead of going off it.
pub fn left_of(cx: i32, w: i32, min: i32, max: i32) -> i32 {
    let left = cx - w / 2;
    if w >= max - min {
        return min;
    }
    left.clamp(min, max - w)
}

fn tool(owner: HWND, text: Option<&mut Vec<u16>>) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        uId: TOOL_ID,
        lpszText: text.map_or(PWSTR::null(), |t| PWSTR(t.as_mut_ptr())),
        ..Default::default()
    }
}

/// The tooltip control, made on first use. `None` when the system refuses it (no tip then).
fn control(owner: HWND) -> Option<HWND> {
    let made = TIP.with(Cell::get);
    if made != 0 {
        return Some(HWND(made as *mut _));
    }
    // SAFETY: plain calls on a window made here, for `owner`'s thread; the tool's text is copied by the control.
    unsafe {
        let init = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES };
        let _ = InitCommonControlsEx(&init);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            None,
            WS_POPUP | WINDOW_STYLE_TT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(owner),
            None,
            None,
            None,
        )
        .ok()?;
        let mut empty = vec![0u16; 1];
        let info = tool(owner, Some(&mut empty));
        SendMessageW(hwnd, TTM_ADDTOOLW, None, Some(LPARAM(&info as *const _ as isize)));
        SendMessageW(hwnd, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(MAX_WIDTH)));
        TIP.with(|t| t.set(hwnd.0 as isize));
        Some(hwnd)
    }
}

/// The style bits of the control as `WINDOW_STYLE` (the control's own flags are plain numbers).
const WINDOW_STYLE_TT: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE =
    windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX);

/// Shows `text` under the point `(cx, y)` (screen pixels), centred on `cx` and kept inside `[min_x, max_x]`; a tip that is
/// shown already is replaced. `owner`: the app window.
pub fn show(owner: HWND, text: &str, cx: i32, y: i32, min_x: i32, max_x: i32) {
    let Some(hwnd) = control(owner) else { return };
    let mut wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let info = tool(owner, Some(&mut wide));
    let at = &info as *const _ as isize;
    // SAFETY: plain messages to our own control; `info` and `wide` outlive the calls, and the control copies the text.
    unsafe {
        SendMessageW(hwnd, TTM_SETTOOLINFOW, None, Some(LPARAM(at)));
        let size = SendMessageW(hwnd, TTM_GETBUBBLESIZE, None, Some(LPARAM(at))).0 as u32;
        let w = (size & 0xFFFF) as i32;
        let x = left_of(cx, w, min_x, max_x);
        // `MAKELONG(x, y)`: two signed 16-bit words, negative on a monitor left of or above the primary.
        let pos = (i32::from(y as i16) << 16 | (x as i16 as u16 as i32)) as isize;
        SendMessageW(hwnd, TTM_TRACKPOSITION, None, Some(LPARAM(pos)));
        SendMessageW(hwnd, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(LPARAM(at)));
    }
    SHOWN.with(|s| s.set(true));
}

/// Takes the tip down, if one is shown. `owner`: the app window.
pub fn hide(owner: HWND) {
    if !SHOWN.with(|s| s.replace(false)) {
        return;
    }
    let made = TIP.with(Cell::get);
    if made == 0 {
        return;
    }
    let info = tool(owner, None);
    // SAFETY: a plain message to our own control; `info` outlives the call.
    unsafe {
        SendMessageW(HWND(made as *mut _), TTM_TRACKACTIVATE, Some(WPARAM(0)), Some(LPARAM(&info as *const _ as isize)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_centred_on_the_icon_and_kept_on_the_monitor() {
        assert_eq!(left_of(1000, 200, 0, 1920), 900, "centred");
        assert_eq!(left_of(50, 200, 0, 1920), 0, "near the left edge it slides in");
        assert_eq!(left_of(1900, 200, 0, 1920), 1720, "near the right edge too");
        // A monitor left of the primary: negative coordinates work the same.
        assert_eq!(left_of(-100, 200, -1920, 0), -200);
        assert_eq!(left_of(-1900, 200, -1920, 0), -1920);
        // A label wider than the monitor starts at its left edge.
        assert_eq!(left_of(500, 3000, 0, 1920), 0);
    }
}
