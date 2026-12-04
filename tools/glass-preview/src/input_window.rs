//! The input window of the bubble: invisible, the size of the bubble window, and shaped like
//! the glass by a window region, so only the glass takes the drag, the wheel and the keyboard
//! focus while the transparent stage frame lets every click through to other programs.
//! See `dbb_win::hit_test` for why the visible bubble window cannot do this itself.
//!
//! The window has no redirection bitmap and no swap chain, so DWM composes nothing for it:
//! it is only a hit-test target. No display affinity, nothing excluded from capture. This file
//! is the winit half (creating the window); the region and the following belong to
//! `dbb_win::hit_test::HitTest`.

use std::sync::Arc;

use dbb_win::{hit_test::HitTest, window::Edges};
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::ActiveEventLoop,
    platform::windows::WindowAttributesExtWindows,
    window::{CursorIcon, Window, WindowAttributes, WindowId, WindowLevel},
};

use dbb_glass::Shape;

pub struct InputWindow {
    window: Arc<Window>,
    hit: HitTest,
}

impl InputWindow {
    /// Creates the window hidden, at `pos` with `size` (physical pixels). Shown by `show`
    /// together with the bubble.
    pub fn create(
        el: &ActiveEventLoop,
        pos: PhysicalPosition<i32>,
        size: PhysicalSize<u32>,
    ) -> Result<Self, String> {
        let attributes: WindowAttributes = Window::default_attributes()
            .with_title("glass bubble input")
            .with_decorations(false)
            .with_no_redirection_bitmap(true)
            .with_skip_taskbar(true)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(size)
            .with_position(pos)
            .with_visible(false);
        let window = Arc::new(
            el.create_window(attributes)
                .map_err(|e| format!("create input window: {e}"))?,
        );
        window.set_cursor(CursorIcon::Move);
        let hwnd = dbb_win::window::hwnd_of(&*window).ok_or("no Win32 window handle")?;
        Ok(Self {
            window,
            hit: HitTest::new(hwnd),
        })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn show(&self) {
        self.window.set_visible(true);
    }

    /// Makes the window cover `rect` (left, top, right, bottom) of the virtual desktop, the
    /// bubble window's rect, in one `SetWindowPos`. A no-op when it already does.
    pub fn follow(&self, rect: Edges) -> Result<(), String> {
        self.hit.follow(rect)
    }

    /// Shapes the window like the glass inside a `size` window. Only does work when the shape
    /// or the window size changed (a plain move keeps the region: it is window-relative).
    pub fn shape_to(&mut self, shape: Shape, size: [u32; 2]) -> Result<(), String> {
        self.hit.shape_to(shape, size)
    }
}
