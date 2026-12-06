//! A live DWM thumbnail of another program's window, for the window list and the Alt+Tab switcher
//! (`docs/window-switching.md` 4.2).
//!
//! * [`Thumbnail`]: one registration (`DwmRegisterThumbnail`), told where to draw ([`Thumbnail::place`]) only when
//!   that changed, unregistered when dropped.
//! * [`ThumbLayer`]: the click-through window the thumbnails draw into (the mirror window's recipe).
//! * [`fit`]: the rectangle a source of a given size takes inside a card's thumbnail box.
//!
//! The cost exists only while a thumbnail is registered: DWM composes the live source into the destination. Nothing
//! runs on our side; there is no thread, no timer and no polling.

mod layer;
mod place;

use std::ffi::c_void;

use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties,
    },
};

use crate::backdrop::{fidelity::is_placeholder, BackdropError, Rect, Result};

pub use layer::ThumbLayer;
use place::Applied;
pub use place::{fit, Placement};

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

fn win32(what: &'static str) -> impl FnOnce(windows::core::Error) -> BackdropError {
    move |source| BackdropError::Win32 { what, source }
}

/// One thumbnail of `src` drawn into `dest`. Dropping it unregisters it.
///
/// A new thumbnail is visible and covers the whole destination until the first [`place`](Self::place): register
/// it and place it in the same turn.
#[derive(Debug)]
pub struct Thumbnail {
    handle: isize,
    applied: Applied,
}

impl Thumbnail {
    /// Registers a thumbnail of the window `src` (an `HWND` as an integer) in the window `dest`, which must belong to
    /// this process and be on this thread's desktop. DWM draws thumbnails in registration order.
    pub fn register(dest: isize, src: isize) -> Result<Self> {
        // SAFETY: a plain call with two window handles; a window that is gone makes it fail.
        let handle = unsafe { DwmRegisterThumbnail(hwnd(dest), hwnd(src)) }
            .map_err(win32("DwmRegisterThumbnail"))?;
        Ok(Self {
            handle,
            applied: Applied::Never,
        })
    }

    /// The size of the source in pixels, as DWM sees it now (the window with its frame).
    pub fn source_size(&self) -> Result<(i32, i32)> {
        // SAFETY: `handle` is a live thumbnail of this value.
        let size = unsafe { DwmQueryThumbnailSourceSize(self.handle) }
            .map_err(win32("DwmQueryThumbnailSourceSize"))?;
        Ok((size.cx, size.cy))
    }

    /// True when DWM shows its generic "no preview" picture for the source: a window with no content of its own, in
    /// practice a minimised one. `window` is the source's rectangle (the placeholder test needs it). The caller then
    /// hides the thumbnail and draws the app icon instead. This is a round trip to DWM: ask once per window.
    pub fn is_placeholder(&self, window: Rect) -> bool {
        self.source_size()
            .is_ok_and(|size| is_placeholder(size, window))
    }

    /// Makes the thumbnail look as `want`. DWM is told only when that differs from the last request: a second identical
    /// call does nothing. Returns whether DWM was asked (a refused request, a source that is gone, counts).
    pub fn place(&mut self, want: Placement) -> bool {
        let Some(next) = self.applied.tell(want) else {
            return false;
        };
        let props = next.properties();
        // SAFETY: `handle` is a live thumbnail of this value, `props` a valid description. A stale handle makes the
        // call fail, not misbehave.
        let _ = unsafe { DwmUpdateThumbnailProperties(self.handle, &props) };
        // A refused update is not retried by the next identical call: the source is gone, and the owner drops this.
        self.applied = next;
        true
    }

    /// [`place`](Self::place) with [`Placement::Hidden`].
    pub fn hide(&mut self) -> bool {
        self.place(Placement::Hidden)
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: registered by `register` and unregistered once, here.
        let _ = unsafe { DwmUnregisterThumbnail(self.handle) };
    }
}

#[cfg(test)]
mod tests;
