//! The wgpu side of a window: one instance, adapter and device for every window of the process,
//! the premultiplied-alpha DirectComposition surface of a glass window, and the ordinary opaque
//! surface of a normal window (a control panel).
//!
//! wgpu's DX12 backend presents through DirectComposition when the instance asks for
//! `Dx12SwapchainKind::DxgiFromVisual`: it creates a DirectComposition device, target and
//! visual for the window and a swap chain for composition, and the surface then offers
//! `CompositeAlphaMode::PreMultiplied`, the only way the backend gets per-pixel alpha. The
//! window itself must have no redirection bitmap (`WS_EX_NOREDIRECTIONBITMAP`, winit's
//! `with_no_redirection_bitmap`), so the swap chain is its only content. The glass pass already
//! outputs premultiplied `(rgb * coverage, coverage)`, so the glass is drawn straight into the
//! swap chain over a transparent clear.
//!
//! A surface target is anything wgpu accepts: a winit `Arc<Window>`, or any owner of a window
//! and display handle. Nothing here needs winit.

use dbb_glass::{Gpu, FORMAT};

/// The wgpu instance (DX12 with DirectComposition presentation), the adapter that can present
/// to the first glass surface, and the `dbb_glass::Gpu` made from its device.
///
/// One per process: every window, glass or opaque, presents through the same device.
pub struct LayerDevice {
    /// The instance; needed to create further surfaces.
    pub instance: wgpu::Instance,
    /// The adapter chosen for the first surface.
    pub adapter: wgpu::Adapter,
    /// The device and queue, with the error counter of `dbb-glass`.
    pub gpu: Gpu,
}

/// The present mode a glass surface asks for.
///
/// `AutoVsync` (wgpu's `Fifo` on DX12) queues every present behind the previous one: the refraction
/// over a live backdrop then lags 3 to 4 frames at 280 Hz. `Mailbox` (DXGI flip model, sync
/// interval 0 without the tearing flag) shows the newest queued buffer and replaces an older one:
/// 1 to 2 frames (LB4, `docs/live-backdrop.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentRequest {
    /// `wgpu::PresentMode::AutoVsync`: what the glass preview has always used.
    #[default]
    AutoVsync,
    /// `wgpu::PresentMode::Mailbox` when the surface offers it, else `AutoVsync`.
    Mailbox,
}

/// What a surface was configured with for a [`PresentRequest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentChoice {
    /// What the caller asked for.
    pub requested: PresentRequest,
    /// The mode the swap chain uses.
    pub used: wgpu::PresentMode,
}

impl PresentChoice {
    /// True when `Mailbox` was asked for and the surface did not offer it.
    pub fn fell_back(&self) -> bool {
        self.requested == PresentRequest::Mailbox && self.used != wgpu::PresentMode::Mailbox
    }
}

/// The mode to configure for `request` on a surface that offers `offered`.
pub fn choose_present_mode(request: PresentRequest, offered: &[wgpu::PresentMode]) -> PresentChoice {
    let used = match request {
        PresentRequest::Mailbox if offered.contains(&wgpu::PresentMode::Mailbox) => {
            wgpu::PresentMode::Mailbox
        }
        _ => wgpu::PresentMode::AutoVsync,
    };
    PresentChoice { requested: request, used }
}

/// A window's surface and the configuration it was last configured with.
pub struct WindowSurface {
    /// The wgpu surface; `get_current_texture` takes the swap chain image.
    pub surface: wgpu::Surface<'static>,
    /// What the surface was configured with: size, format, alpha mode.
    pub config: wgpu::SurfaceConfiguration,
}

impl LayerDevice {
    /// Creates the instance with DirectComposition presentation (`DxgiFromVisual`), the glass
    /// window's surface from `target`, then an adapter and device that can present to it.
    /// `size` is the window's client size in pixels. `label` names the device in wgpu's
    /// messages. The surface is configured premultiplied, `dbb_glass::FORMAT`, vsynced
    /// ([`PresentRequest::AutoVsync`]).
    ///
    /// Fails when no adapter can present, or when the surface lacks the format or the
    /// premultiplied alpha mode.
    pub fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
        label: &str,
    ) -> Result<(Self, WindowSurface), String> {
        let (device, surface, _) =
            Self::with_present(target, size, label, PresentRequest::AutoVsync)?;
        Ok((device, surface))
    }

    /// [`new`](Self::new) with a present mode. With [`PresentRequest::Mailbox`] the swap chain
    /// uses `Mailbox` when the surface offers it and `AutoVsync` otherwise; the returned
    /// [`PresentChoice`] says which one it got.
    pub fn with_present(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: [u32; 2],
        label: &str,
        request: PresentRequest,
    ) -> Result<(Self, WindowSurface, PresentChoice), String> {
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
            .create_surface(target)
            .map_err(|e| format!("create glass surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter: {e}"))?;
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some(label),
            required_features: if timestamps {
                wgpu::Features::TIMESTAMP_QUERY
            } else {
                wgpu::Features::empty()
            },
            ..Default::default()
        }))
        .map_err(|e| format!("no device: {e}"))?;
        let gpu = Gpu::from_parts(device, queue, adapter.get_info(), timestamps);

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
        let choice = choose_present_mode(request, &caps.present_modes);
        let config = surface_config(
            FORMAT,
            wgpu::CompositeAlphaMode::PreMultiplied,
            choice.used,
            size,
        );
        surface.configure(&gpu.device, &config);
        let surface = WindowSurface { surface, config };
        Ok((
            Self {
                instance,
                adapter,
                gpu,
            },
            surface,
            choice,
        ))
    }
}

/// A surface for an ordinary opaque window (a control panel), on the device of a
/// [`LayerDevice`]. Returns the surface and its format: the first 8-bit unorm format it
/// offers (`Bgra8Unorm`, else `Rgba8Unorm`), a gamma-space format as egui wants.
pub fn opaque_surface(
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    target: impl Into<wgpu::SurfaceTarget<'static>>,
    size: [u32; 2],
) -> Result<(WindowSurface, wgpu::TextureFormat), String> {
    let surface = instance
        .create_surface(target)
        .map_err(|e| format!("create opaque surface: {e}"))?;
    let caps = surface.get_capabilities(adapter);
    let format = [
        wgpu::TextureFormat::Bgra8Unorm,
        wgpu::TextureFormat::Rgba8Unorm,
    ]
    .into_iter()
    .find(|f| caps.formats.contains(f))
    .ok_or("opaque surface has no 8-bit unorm format")?;
    let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        caps.alpha_modes[0]
    };
    let config = surface_config(format, alpha_mode, wgpu::PresentMode::AutoVsync, size);
    surface.configure(device, &config);
    Ok((WindowSurface { surface, config }, format))
}

fn surface_config(
    format: wgpu::TextureFormat,
    alpha_mode: wgpu::CompositeAlphaMode,
    present_mode: wgpu::PresentMode,
    size: [u32; 2],
) -> wgpu::SurfaceConfiguration {
    wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format,
        width: size[0].max(1),
        height: size[1].max(1),
        present_mode,
        desired_maximum_frame_latency: 1,
        alpha_mode,
        view_formats: vec![],
        color_space: wgpu::SurfaceColorSpace::Srgb,
    }
}

impl WindowSurface {
    /// Configures the swap chain for a new window size (at least 1x1). Does nothing when the
    /// size is the one it already has.
    pub fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (self.config.width, self.config.height) != (w, h) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(device, &self.config);
        }
    }

    /// Configures the swap chain again with the current configuration, after the surface
    /// reported `Outdated` or `Lost`.
    pub fn reconfigure(&self, device: &wgpu::Device) {
        self.surface.configure(device, &self.config);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_is_vsynced_with_one_frame_of_latency_and_never_empty() {
        let vsync = choose_present_mode(PresentRequest::default(), &[]).used;
        let c = surface_config(
            FORMAT,
            wgpu::CompositeAlphaMode::PreMultiplied,
            vsync,
            [0, 0],
        );
        assert_eq!((c.width, c.height), (1, 1));
        assert_eq!(c.format, FORMAT);
        assert_eq!(c.alpha_mode, wgpu::CompositeAlphaMode::PreMultiplied);
        assert_eq!(c.present_mode, wgpu::PresentMode::AutoVsync);
        assert_eq!(c.desired_maximum_frame_latency, 1);
        let c = surface_config(
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::CompositeAlphaMode::Opaque,
            wgpu::PresentMode::AutoVsync,
            [560, 880],
        );
        assert_eq!((c.width, c.height), (560, 880));
    }

    #[test]
    fn the_default_request_is_auto_vsync_whatever_the_surface_offers() {
        use wgpu::PresentMode::{AutoVsync, Fifo, Immediate, Mailbox};
        assert_eq!(PresentRequest::default(), PresentRequest::AutoVsync);
        let all = [Fifo, Mailbox, Immediate];
        let c = choose_present_mode(PresentRequest::AutoVsync, &all);
        assert_eq!(c.used, AutoVsync);
        assert!(!c.fell_back());
    }

    #[test]
    fn mailbox_is_used_when_offered_and_falls_back_to_auto_vsync_when_not() {
        use wgpu::PresentMode::{AutoVsync, Fifo, Immediate, Mailbox};
        let c = choose_present_mode(PresentRequest::Mailbox, &[Fifo, Mailbox]);
        assert_eq!((c.used, c.fell_back()), (Mailbox, false));
        let c = choose_present_mode(PresentRequest::Mailbox, &[Fifo, Immediate]);
        assert_eq!((c.used, c.fell_back()), (AutoVsync, true));
        assert_eq!(c.requested, PresentRequest::Mailbox);
    }
}
