//! [`FrameTap`]: a read-only look at every frame the capture session delivers, for tests and
//! diagnostics.
//!
//! The mirror publishes only frames whose content changed, and the GPU path never reads a pixel on
//! the CPU. A test that wants to know what the compositor made, frame by frame (the colour at a
//! few points, the whole frame to compare with a clean screen grab), asks for it through a tap on
//! the [`SourceContext`](super::SourceContext). While [`FrameTap::wants_pixels`] is true the
//! source also reads the frames the dirty-region report calls clean and, on the GPU path, reads
//! each published slot back. The product runs without a tap and pays nothing.

use super::geometry::Region;

/// One OS frame as the tap sees it.
pub struct TapFrame<'a> {
    /// `SystemRelativeTime` of the frame, 100 ns, the clock of [`qpc_100ns`](crate::clock::qpc_100ns).
    pub time: i64,
    /// What the pixels cover.
    pub region: Region,
    /// The part of `region` that is on the monitor, in region-local pixels (`x0, y0, x1, y1`); the
    /// rest repeats the monitor's edge once published. `None`: none of it is.
    pub valid: Option<(u32, u32, u32, u32)>,
    /// The pixels came from a slot of the GPU ring (the edge is already repeated and alpha is not
    /// what DWM drew); false: straight from the capture texture, as DWM drew it.
    pub gpu: bool,
    /// BGRA, `region.w * region.h * 4` bytes.
    pub bgra: &'a [u8],
}

/// Receives the frames of the capture session. Called on the capture pool thread.
pub trait FrameTap: Send + Sync {
    /// True while the tap wants the pixels of every OS frame. Cheap: asked once per frame.
    fn wants_pixels(&self) -> bool;

    /// One OS frame, while [`wants_pixels`](Self::wants_pixels) is true.
    fn frame(&self, frame: &TapFrame<'_>);
}
