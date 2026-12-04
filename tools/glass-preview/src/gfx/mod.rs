//! wgpu side: one instance/device for both windows, the bubble's premultiplied-alpha
//! DirectComposition surface, the per-size scene (backdrop texture + glass / reference
//! renderers), GPU pass timing, and the offscreen render used by the PNG exports.

mod bubble_scene;
mod offscreen;
mod timer;

pub use bubble_scene::{PassNames, Scene};
pub use offscreen::{bgra_to_rgba_opaque, composite_over, render_offscreen};
pub use timer::{GpuTimer, PassTime};

use std::sync::Arc;

use dbb_glass::{
    blur::BlurPipeline,
    glass::{GlassPipeline, OutputMode},
    gpu::{Gpu, FORMAT},
    layers::LayerPipelines,
    reference::{ReferenceLayerPipeline, ReferencePipeline},
};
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
    pub timer: GpuTimer,
}

pub struct SurfaceWin {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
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
    /// Creates the instance with DirectComposition presentation (`DxgiFromVisual`), the
    /// bubble's surface, then an adapter and device that can present to it.
    pub fn new(bubble: Arc<Window>) -> Result<(Self, SurfaceWin, PresentInfo), String> {
        let mut options = wgpu::BackendOptions::from_env_or_default();
        // Swap chains made from a DirectComposition visual: the only way wgpu's DX12
        // backend offers premultiplied alpha.
        options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: options,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(bubble.clone())
            .map_err(|e| format!("create bubble surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("glass-preview"),
            required_features: if timestamps {
                wgpu::Features::TIMESTAMP_QUERY
            } else {
                wgpu::Features::empty()
            },
            ..Default::default()
        }))
        .map_err(|e| format!("no device: {e}"))?;
        let info = adapter.get_info();
        let gpu = Gpu::from_parts(device, queue, info.clone(), timestamps);

        let caps = surface.get_capabilities(&adapter);
        if !caps.formats.contains(&FORMAT) {
            return Err(format!(
                "surface does not offer {FORMAT:?}: {:?}",
                caps.formats
            ));
        }
        if !caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            return Err(format!(
                "surface does not offer premultiplied alpha: {:?}",
                caps.alpha_modes
            ));
        }
        let size = bubble.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: FORMAT,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        surface.configure(&gpu.device, &config);

        let present = PresentInfo {
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            alpha_mode: format!("{:?}", config.alpha_mode),
            format: format!("{:?}", config.format),
            present_mode: format!("{:?}", config.present_mode),
            timestamps,
        };
        let gfx = Self {
            glass: GlassPipeline::new(&gpu.device, OutputMode::Composite),
            blur: BlurPipeline::new(&gpu.device),
            reference: ReferencePipeline::new(&gpu.device),
            reference_layer: ReferenceLayerPipeline::new(&gpu.device),
            layers: LayerPipelines::new(&gpu.device, &gpu.queue),
            timer: GpuTimer::new(&gpu),
            instance,
            adapter,
            gpu,
        };
        Ok((gfx, SurfaceWin { surface, config }, present))
    }

    /// A surface for an ordinary opaque window (the control panel).
    pub fn panel_surface(
        &self,
        window: Arc<Window>,
    ) -> Result<(SurfaceWin, wgpu::TextureFormat), String> {
        let surface = self
            .instance
            .create_surface(window.clone())
            .map_err(|e| format!("create panel surface: {e}"))?;
        let caps = surface.get_capabilities(&self.adapter);
        // egui wants a gamma-space format.
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(f))
        .ok_or("panel surface has no 8-bit unorm format")?;
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        surface.configure(&self.gpu.device, &config);
        Ok((SurfaceWin { surface, config }, format))
    }
}

impl SurfaceWin {
    pub fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (self.config.width, self.config.height) != (w, h) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(device, &self.config);
        }
    }

    pub fn reconfigure(&self, device: &wgpu::Device) {
        self.surface.configure(device, &self.config);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(appearance: f32) -> Settings {
        let mut s = Settings::default();
        s.glass.appearance = appearance;
        s
    }

    #[test]
    fn stage_covers_margin_plus_blur_reach() {
        // The rule, derived from the library: margin plus blur reach, never under the minimum.
        for appearance in [0.0, 0.5, 1.0] {
            let s = at(appearance);
            let r = s.effective_glass().resolve();
            assert_eq!(
                stage_px(&s),
                MIN_STAGE_PX.max(r.margin + r.blur_reach_px()),
                "appearance {appearance}"
            );
        }
        // Today's numbers at 400x160 (decimation 8 with region rounding): reach 7 / 11 / 133 px,
        // margin 18 -> 25 / 29 / 151 px beyond the glass; the first two sit under the minimum.
        assert_eq!(stage_px(&at(0.0)), MIN_STAGE_PX);
        assert_eq!(stage_px(&at(0.5)), MIN_STAGE_PX);
        assert_eq!(at(1.0).effective_glass().resolve().blur_reach_px(), 133);
        assert_eq!(stage_px(&at(1.0)), 151);
        // Whatever the slider says, the frame holds the draw margin and the blur reach.
        for step in 0..=100 {
            let s = at(step as f32 / 100.0);
            let r = s.effective_glass().resolve();
            assert!(stage_px(&s) >= r.margin + r.blur_reach_px(), "step {step}");
        }
    }

    #[test]
    fn stage_follows_the_blur_switch_and_the_size() {
        let mut s = at(1.0);
        s.blur_enabled = false;
        assert_eq!(stage_px(&s), MIN_STAGE_PX);
        // A bigger glass blurs more at the same appearance, up to the kernel cap.
        let mut big = at(0.75);
        big.glass.size_px = [800.0, 320.0];
        assert!(stage_px(&big) > stage_px(&at(0.75)));
        // A big shadow margin alone can exceed the minimum.
        let mut shadow = at(0.0);
        shadow.glass.shadow_radius_rel = 0.3;
        assert_eq!(stage_px(&shadow), 52 + 7); // margin ceil(48 + 3.2), reach 7
    }

    #[test]
    fn window_is_glass_plus_two_stages() {
        let s = at(1.0);
        let stage = stage_px(&s);
        assert_eq!(window_size(&s), [400 + 2 * stage, 160 + 2 * stage]);
        // Today's concrete size at appearance 1 (stage 151 px).
        assert_eq!(window_size(&s), [702, 462]);
    }
}
