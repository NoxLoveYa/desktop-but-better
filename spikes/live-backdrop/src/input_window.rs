//! The input window of the glass: invisible, the size of the glass window, shaped like the
//! glass by a window region, so only the glass takes clicks while the transparent margin
//! (and everything the mirror covers) lets every click through to other programs. See
//! `hit_test.rs` for why the visible glass window cannot do this itself.
//!
//! The window has no redirection bitmap and no swap chain, so DWM composes nothing for it: it
//! is only a hit-test target. No display affinity; it is registered for the A1 check.

use std::sync::Arc;

use dbb_glass::params::GlassParams;
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::ActiveEventLoop,
    platform::windows::WindowAttributesExtWindows,
    window::{Window, WindowLevel},
};

use crate::{
    hit_test::{self, Shape},
    layout::Layout,
    sys::win,
};

pub struct InputWindow {
    window: Arc<Window>,
}

impl InputWindow {
    /// Creates the window hidden at the glass window's rect and shapes it like the glass.
    pub fn create(
        el: &ActiveEventLoop,
        layout: &Layout,
        params: &GlassParams,
    ) -> Result<Self, String> {
        let w = &layout.window;
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("live-backdrop glass input")
                    .with_decorations(false)
                    .with_no_redirection_bitmap(true)
                    .with_skip_taskbar(true)
                    .with_resizable(false)
                    .with_active(false)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_inner_size(PhysicalSize::new(w.w, w.h))
                    .with_position(PhysicalPosition::new(w.x, w.y))
                    .with_visible(false),
            )
            .map_err(|e| format!("create input window: {e}"))?,
        );
        let hwnd = win::hwnd_of(&window).ok_or("no Win32 window handle (input window)")?;
        win::add_ex_style(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE.0
                | windows::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW.0,
        );
        let spans = hit_test::glass_spans(&Shape::from_params(params), w.w, w.h);
        hit_test::apply_region(hwnd, &spans)?;
        Ok(Self { window })
    }

    pub fn hwnd(&self) -> isize {
        win::hwnd_of(&self.window).map_or(0, |h| h.0 as isize)
    }

    /// Shows the window and puts it above every other topmost window (so above the glass).
    pub fn show_on_top(&self) {
        self.window.set_visible(true);
        if let Some(hwnd) = win::hwnd_of(&self.window) {
            win::raise_topmost(hwnd);
        }
    }
}
