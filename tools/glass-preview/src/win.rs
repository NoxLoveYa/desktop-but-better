//! What the preview adds to `dbb-win`: winit adapters that find the `HWND` of a `Window` and
//! call the `dbb_win::window` functions, the legacy capture exclusion of live mode, the hide
//! counter of the drop self-test, and the preview's refresh hotkey.

use std::sync::atomic::{AtomicU64, Ordering};

use dbb_win::{
    hotkey::{self, Modifiers},
    window::{self, Edges, HideMethod},
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};
use winit::window::Window;

/// Live backdrop only: keep the window out of every capture (WGC, desktop duplication,
/// screenshots) so the bubble never shows up in its own backdrop. `exclude = false` removes
/// the affinity again (`WDA_NONE`). NVIDIA's overlay treats any window with an affinity as
/// protected content and stops Instant Replay, so the default mode never calls this with `true`.
pub fn set_capture_exclusion(window: &Window, exclude: bool) -> Result<(), String> {
    let hwnd = window::hwnd_of(window).ok_or("no Win32 window handle")?;
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    // SAFETY: a plain call with a handle and a constant by value.
    unsafe { SetWindowDisplayAffinity(hwnd, affinity) }.map_err(|e| e.to_string())
}

/// What `GetWindowDisplayAffinity` reports for the window, as `WDA_NONE (0x0)`.
pub fn display_affinity(window: &Window) -> String {
    match window::hwnd_of(window) {
        Some(hwnd) => window::display_affinity(hwnd),
        None => "no handle".into(),
    }
}

/// How many times the bubble was taken off the screen (cloak or hide), ever. The drop self-test
/// compares it before and after a drop: a flicker-free drop must not move it.
pub static HIDE_CALLS: AtomicU64 = AtomicU64::new(0);

/// Takes the window off the screen and counts the call in [`HIDE_CALLS`].
pub fn hide(window: &Window, method: HideMethod) -> Result<(), String> {
    HIDE_CALLS.fetch_add(1, Ordering::SeqCst);
    let hwnd = window::hwnd_of(window).ok_or("no Win32 window handle")?;
    window::hide(hwnd, method)
}

/// Brings the window back without activating it.
pub fn show(window: &Window, method: HideMethod) -> Result<(), String> {
    let hwnd = window::hwnd_of(window).ok_or("no Win32 window handle")?;
    window::show(hwnd, method)
}

/// `dbb_win::window::window_rect` of a winit window.
pub fn window_rect(window: &Window) -> Option<Edges> {
    window::window_rect(window::hwnd_of(window)?)
}

/// `dbb_win::window::raw_window_rect` of a winit window.
pub fn raw_window_rect(window: &Window) -> Option<Edges> {
    window::raw_window_rect(window::hwnd_of(window)?)
}

/// `dbb_win::window::set_window_rect` of a winit window.
pub fn set_window_rect(
    window: &Window,
    x: i32,
    y: i32,
    size: Option<(u32, u32)>,
) -> Result<(), String> {
    let hwnd = window::hwnd_of(window).ok_or("no Win32 window handle")?;
    window::set_window_rect(hwnd, x, y, size)
}

/// `dbb_win::window::is_cloaked` of a winit window.
pub fn is_cloaked(window: &Window) -> bool {
    window::hwnd_of(window).is_some_and(window::is_cloaked)
}

/// `dbb_win::window::is_visible` of a winit window.
pub fn is_visible(window: &Window) -> bool {
    window::hwnd_of(window).is_some_and(window::is_visible)
}

/// The "refresh backdrop" hotkey, shown in the panel.
pub const HOTKEY_NAME: &str = "Ctrl+Alt+R";
const HOTKEY_ID: i32 = 0x6c61; // arbitrary
const VK_R: u32 = 0x52;

/// Registers the global refresh hotkey (Ctrl+Alt+R); each press calls `on_press` on the
/// hotkey thread. Returns once the registration has succeeded or failed.
pub fn spawn_hotkey(on_press: impl Fn() + Send + 'static) -> Result<(), String> {
    let modifiers = Modifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };
    hotkey::spawn_hotkey(HOTKEY_ID, modifiers, VK_R, on_press)
}
