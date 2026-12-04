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
}

impl Default for MirrorOptions {
    fn default() -> Self {
        Self {
            shadows: true,
            occlusion_cull: true,
            window_filter: None,
            anim: AnimOptions::default(),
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
        assert!(o.anim.enabled);
    }
}
