//! The frame a capture session hands to its handler, and the frame a handler keeps past the call.

use std::cell::RefCell;

use windows::{
    Graphics::Capture::Direct3D11CaptureFrame, Win32::Graphics::Direct3D11::ID3D11Texture2D,
};

/// One frame of a session, valid inside the handler call.
pub struct FrameView {
    /// The frame's texture (on the session's device).
    pub texture: ID3D11Texture2D,
    /// Its size in pixels.
    pub size: (u32, u32),
    /// The size of the captured window's content when the frame was made (`ContentSize`): the pool's buffers keep
    /// the size of the item at the start, so this is what tells that the window has not taken its size yet.
    pub content: (u32, u32),
    /// `SystemRelativeTime` in 100 ns, the clock of [`crate::clock::qpc_100ns`].
    pub time: i64,
    /// Number of dirty rectangles the frame reports (`DirtyRegionMode::ReportOnly`); `None` when
    /// the OS does not offer them.
    pub dirty_count: Option<u32>,
    /// Frames of the same batch that were closed unread because a newer one was waiting (the
    /// handler was still busy with the one before).
    pub skipped_before: u32,
    /// The capture frame, until the handler [`retain`](Self::retain)s it; closed after the handler call otherwise.
    pub(super) frame: RefCell<Option<Direct3D11CaptureFrame>>,
}

impl FrameView {
    /// A view of `texture` that is not a live capture frame (a retained one, see [`RetainedFrame`]): nothing to close.
    pub fn detached(texture: ID3D11Texture2D, size: (u32, u32), time: i64) -> Self {
        Self {
            texture,
            size,
            content: size,
            time,
            dirty_count: None,
            skipped_before: 0,
            frame: RefCell::new(None),
        }
    }

    /// Takes the capture frame out of the view, so it is not closed when the handler returns: its pool buffer stays
    /// pinned (DWM cannot write into it) until the [`RetainedFrame`] is dropped. `None` for a detached view or the
    /// second call. Keep one at most: the pool has few buffers.
    pub fn retain(&self) -> Option<RetainedFrame> {
        let frame = self.frame.take()?;
        Some(RetainedFrame {
            texture: self.texture.clone(),
            size: self.size,
            frame,
        })
    }
}

/// A capture frame that outlives its handler call: it closes (returns its buffer to the pool) when dropped, on any
/// thread.
pub struct RetainedFrame {
    /// The frame's texture (on the session's device), valid while this is alive.
    pub texture: ID3D11Texture2D,
    /// Its size in pixels.
    pub size: (u32, u32),
    frame: Direct3D11CaptureFrame,
}

impl Drop for RetainedFrame {
    fn drop(&mut self) {
        let _ = self.frame.Close();
    }
}
