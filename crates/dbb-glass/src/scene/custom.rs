//! The hook for items the scene does not know how to draw.

use crate::{geom::Rect, gpu::Gpu};

/// One destination a custom item is painted into this frame (see [`CustomPaint::prepare`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PaintView {
    /// Canvas pixel of the destination texture's top-left texel.
    pub origin: [i32; 2],
    /// Size of the destination texture in px.
    pub size: [u32; 2],
    /// Canvas pixels the item may touch in this destination: its bounds clipped to the
    /// destination (and to the work region in `W`). Empty (`w == 0`) when nothing is left;
    /// the scene then does not call `paint` for this view.
    pub scissor: Rect,
}

/// Hook for content the scene does not know: text, egui. The scene plans with `bounds`,
/// calls `prepare` when it draws, and `paint` inside the pass of each destination.
pub trait CustomPaint: Send {
    /// Canvas-pixel bounds, conservative: used for the dependency check and the scissor.
    /// When they change, call [`Scene::invalidate`](crate::Scene::invalidate); the scene paints with the bounds it
    /// planned with.
    fn bounds(&self) -> Rect;

    /// Called by [`Scene::prepare`](crate::Scene::prepare) whenever it returns `true` while the item is in the
    /// draw order, after the plan is up to date. `views[0]` is the output target, `views[1]`
    /// (only when the item is also drawn into the work texture `W`, Layer mode below a
    /// dependent glass) is `W`. Upload buffers here; return `true` when anything was
    /// uploaded (counted in `PrepareStats::custom_updated`).
    fn prepare(&mut self, gpu: &Gpu, views: &[PaintView]) -> bool;

    /// Records draws into `pass` for `views[view_index]`: premultiplied colour, src-over
    /// blend, target format `FORMAT`. The viewport covers the whole destination and the
    /// scissor is already set; do not widen it. Set your own pipeline and bind groups: the
    /// pass state left by other items is unspecified.
    fn paint(&self, pass: &mut wgpu::RenderPass<'_>, view_index: usize);
}
