//! What the owner of a [`ThumbnailMirror`](super::ThumbnailMirror) can ask for besides the region.
//!
//! Every switch here is a plain value: the library reads no environment variable. The defaults are
//! the product behaviour; the other values exist for measurements (a negative control that must
//! fail, a desktop where another program renders continuously under the region).

use std::sync::Arc;

use super::anim::settings::AnimOptions;

/// Accepts the windows that may be part of the backdrop (`HWND` as an integer).
pub type WindowFilter = Arc<dyn Fn(isize) -> bool + Send + Sync>;

/// Options of the thumbnail mirror.
#[derive(Clone)]
pub struct MirrorOptions {
    /// Grow every thumbnail's source by the DPI-scaled shadow margin so DWM draws the window's own
    /// shadow. Off: the plain window rectangle (the layout before shadows).
    pub shadows: bool,
    /// Drop every window below the highest opaque one that covers the region: what is under it
    /// cannot show, and its updates would keep the mirror busy for nothing.
    pub occlusion_cull: bool,
    /// Only windows this accepts are part of the backdrop; `None`: every window.
    pub window_filter: Option<WindowFilter>,
    /// The window animations.
    pub anim: AnimOptions,
    /// `MinUpdateInterval` of the capture session in 100 ns units: the capture delivers at most one frame per
    /// interval. 1 ms by default (LB2 found that a cap equal to the refresh period drops about one frame in five);
    /// an owner that draws at most N frames a second sets 1/N s, so its thread is not woken for frames it would not
    /// draw.
    pub capture_interval_100ns: i64,
    /// Drop a captured frame whose reduced pixels equal the frame published last ([`ChangeGate`](super::gate::ChangeGate)):
    /// DWM reports the whole thumbnail as changed when a window behind the region redraws somewhere else. On by
    /// default; off for a before / after measurement.
    pub pixel_gate: bool,
}

/// The default `MinUpdateInterval`: 1 ms in 100 ns units.
pub const DEFAULT_CAPTURE_INTERVAL_100NS: i64 = 10_000;

impl Default for MirrorOptions {
    fn default() -> Self {
        Self {
            shadows: true,
            occlusion_cull: true,
            window_filter: None,
            anim: AnimOptions::default(),
            capture_interval_100ns: DEFAULT_CAPTURE_INTERVAL_100NS,
            pixel_gate: true,
        }
    }
}

impl std::fmt::Debug for MirrorOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MirrorOptions")
            .field("shadows", &self.shadows)
            .field("occlusion_cull", &self.occlusion_cull)
            .field("window_filter", &self.window_filter.is_some())
            .field("anim", &self.anim)
            .field("capture_interval_100ns", &self.capture_interval_100ns)
            .field("pixel_gate", &self.pixel_gate)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_product_behaviour() {
        let o = MirrorOptions::default();
        assert!(o.shadows && o.occlusion_cull && o.window_filter.is_none());
        assert!(o.anim.enabled && o.pixel_gate);
    }
}
