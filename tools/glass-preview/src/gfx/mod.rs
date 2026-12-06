//! wgpu side: one instance/device for both windows (made by `dbb_win::surface`, with the
//! bubble's premultiplied-alpha DirectComposition surface), the preview's pipelines, the
//! per-size scene (backdrop texture + glass / reference renderers), GPU pass timing, and the
//! offscreen render used by the PNG exports.

mod bubble_scene;
mod offscreen;

pub use bubble_scene::Scene;
pub use offscreen::{bgra_to_rgba_opaque, composite_over, render_offscreen};

use std::sync::Arc;

use dbb_glass::{
    reference::{ReferenceLayerPipeline, ReferencePipeline},
    BlurPipeline, GlassPipeline, Gpu, LayerPipelines, OutputMode, PassTimer,
};
use dbb_win::surface::{opaque_surface, LayerDevice, WindowSurface};
use winit::window::Window;

use crate::settings::Settings;

/// Smallest transparent frame between the glass and the window edge.
pub const MIN_STAGE_PX: u32 = 48;

/// Transparent frame between the glass and the window edge: the resolved draw margin plus
/// the pixels the blur reads beyond the draw rect (`Resolved::blur_reach_px`), never less
/// than `MIN_STAGE_PX`. With that much frame the backdrop texture can be the window rect
/// itself: the window pixels and the captured pixels line up 1:1, the shader needs no extra
/// offsets, and the blur never samples past the capture (where clamp-to-edge would repeat
/// the edge). It follows the resolved blur, so it changes with Appearance, the glass size
/// and the blur switch (25 / 29 / 151 px beyond the glass at 400x160, appearance 0 / 0.5 / 1).
pub fn stage_px(settings: &Settings) -> u32 {
    let r = settings.effective_glass().resolve();
    (r.margin + r.blur_reach_px()).max(MIN_STAGE_PX)
}

/// Size of the bubble window: the glass plus the stage on every side.
pub fn window_size(settings: &Settings) -> [u32; 2] {
    let glass = settings.glass_size();
    let stage = stage_px(settings);
    [glass[0] + 2 * stage, glass[1] + 2 * stage]
}

/// The backdrop texture format: captures are BGRA, the shaders sample it as RGBA.
pub const BACKDROP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

pub struct Gfx {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub gpu: Gpu,
    pub glass: GlassPipeline,
    pub blur: BlurPipeline,
    pub reference: ReferencePipeline,
    pub reference_layer: ReferenceLayerPipeline,
    /// Pipelines of the layers demo's scenes (built once, shared by every rebuilt scene).
    pub layers: LayerPipelines,
    pub timer: PassTimer,
}

/// How the bubble reaches the screen, reported in the panel.
#[derive(Clone, Debug)]
pub struct PresentInfo {
    pub adapter: String,
    pub backend: String,
    pub alpha_mode: String,
    pub format: String,
    pub present_mode: String,
    pub timestamps: bool,
}

impl Gfx {
    /// Creates the device (DirectComposition presentation, see `dbb_win::surface`) with the
    /// bubble's surface, then the pipelines of the preview.
    pub fn new(bubble: Arc<Window>) -> Result<(Self, WindowSurface, PresentInfo), String> {
        let size = bubble.inner_size();
        let (
            LayerDevice {
                instance,
                adapter,
                gpu,
            },
            surface,
        ) = LayerDevice::new(bubble, [size.width, size.height], "glass-preview")?;
        let info = &gpu.info;
        let present = PresentInfo {
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            alpha_mode: format!("{:?}", surface.config.alpha_mode),
            format: format!("{:?}", surface.config.format),
            present_mode: format!("{:?}", surface.config.present_mode),
            timestamps: gpu.timestamps,
        };
        let gfx = Self {
            glass: GlassPipeline::new(&gpu.device, OutputMode::Composite),
            blur: BlurPipeline::new(&gpu.device),
            reference: ReferencePipeline::new(&gpu.device),
            reference_layer: ReferenceLayerPipeline::new(&gpu.device),
            layers: LayerPipelines::new(&gpu.device, &gpu.queue),
            timer: PassTimer::new(&gpu, "glass-preview timestamps"),
            instance,
            adapter,
            gpu,
        };
        Ok((gfx, surface, present))
    }

    /// A surface for an ordinary opaque window (the control panel).
    pub fn panel_surface(
        &self,
        window: Arc<Window>,
    ) -> Result<(WindowSurface, wgpu::TextureFormat), String> {
        let size = window.inner_size();
        opaque_surface(
            &self.instance,
            &self.adapter,
            &self.gpu.device,
            window,
            [size.width, size.height],
        )
    }
}

#[cfg(test)]
mod tests;
