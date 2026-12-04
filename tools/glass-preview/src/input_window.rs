//! The input window of the bubble: invisible, the size of the bubble window, and shaped like
//! the glass by a window region, so only the glass takes the drag, the wheel and the keyboard
//! focus while the transparent stage frame lets every click through to other programs.
//! See `hit_test.rs` for why the visible bubble window cannot do this itself.
//!
//! The window has no redirection bitmap and no swap chain, so DWM composes nothing for it:
//! it is only a hit-test target. No display affinity, nothing excluded from capture.

use std::sync::Arc;

use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::ActiveEventLoop,
    platform::windows::WindowAttributesExtWindows,
    window::{CursorIcon, Window, WindowAttributes, WindowId, WindowLevel},
};

use dbb_glass::Shape;

use crate::{hit_test, win};

pub struct InputWindow {
    window: Arc<Window>,
    /// The shape and window size the current region was made for.
    region_for: Option<(Shape, [u32; 2])>,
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
        Ok(Self {
            window,
            region_for: None,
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
    pub fn follow(&self, rect: win::Edges) -> Result<(), String> {
        if win::raw_window_rect(&self.window) == Some(rect) {
            return Ok(());
        }
        win::set_window_rect(
            &self.window,
            rect.0,
            rect.1,
            Some(((rect.2 - rect.0).max(1) as u32, (rect.3 - rect.1).max(1) as u32)),
        )
    }

    /// Shapes the window like the glass inside a `size` window. Only does work when the shape
    /// or the window size changed (a plain move keeps the region: it is window-relative).
    pub fn shape_to(&mut self, shape: Shape, size: [u32; 2]) -> Result<(), String> {
        if self.region_for == Some((shape, size)) {
            return Ok(());
        }
        let hwnd = win::hwnd_of(&self.window).ok_or("no Win32 window handle")?;
        let spans = hit_test::glass_spans(&shape, size[0], size[1]);
        hit_test::apply_region(hwnd, &spans, client_offset(&self.window))?;
        self.region_for = Some((shape, size));
        Ok(())
    }
}

/// Where the client area starts inside the window (regions are window-relative). Zero for
/// this borderless window; asked instead of assumed.
fn client_offset(window: &Window) -> (i32, i32) {
    match (window.inner_position(), window.outer_position()) {
        (Ok(inner), Ok(outer)) => (inner.x - outer.x, inner.y - outer.y),
        _ => (0, 0),
    }
}
