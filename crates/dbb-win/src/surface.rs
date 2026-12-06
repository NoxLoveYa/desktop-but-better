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
//!
//! The shell's windows are different: they also show the DWM glass of [`comp`](crate::comp), and a
//! window takes only two composition targets, so the shell owns the topmost DirectComposition
//! target and wgpu gets only its visual ([`LayerDevice::from_visual`]).

use dbb_glass::{Gpu, FORMAT};
use windows::{core::Interface, Win32::Graphics::DirectComposition::IDCompositionDevice};

use crate::comp::OverlayTarget;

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

/// The adapter preference of the shell's windows ([`LayerDevice::from_visual`], [`LayerDevice::headless`]) when the
/// adapter that drives the monitors cannot be found ([`gpu_pick`](crate::gpu_pick)): the power-saving adapter (owner,
/// 2026-12-05). The adapter that drives the monitors is the first choice: on a laptop with the panel on the integrated
/// GPU that is the integrated one, so the shell never wakes the discrete card; on a desktop with the monitors on the
/// discrete card it is that card (no cross-adapter presents and captures); with one adapter nothing changes. The capture
/// device follows the wgpu device's adapter by LUID (`WindowFeed::start`), so both stay on the same card.
pub const SHELL_POWER: wgpu::PowerPreference = wgpu::PowerPreference::LowPower;

/// The adapter preference of the tools that open a window through [`LayerDevice::new`] / [`LayerDevice::with_present`]
/// (glass-preview, the live-backdrop spike): unchanged, the high-performance adapter.
const TOOL_POWER: wgpu::PowerPreference = wgpu::PowerPreference::HighPerformance;

/// A wgpu adapter for the shell's windows: the one that drives the monitors, else [`SHELL_POWER`]; with a `surface`,
/// one that can present to it. Logs the choice. See [`gpu_pick`](crate::gpu_pick).
pub fn request_shell_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    crate::gpu_pick::request_shell_adapter(instance, surface, SHELL_POWER)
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
pub fn choose_present_mode(
    request: PresentRequest,
    offered: &[wgpu::PresentMode],
) -> PresentChoice {
    let used = match request {
        PresentRequest::Mailbox if offered.contains(&wgpu::PresentMode::Mailbox) => {
            wgpu::PresentMode::Mailbox
        }
        _ => wgpu::PresentMode::AutoVsync,
    };
    PresentChoice {
        requested: request,
        used,
    }
}

/// A window's surface and the configuration it was last configured with.
pub struct WindowSurface {
    /// The wgpu surface; `get_current_texture` takes the swap chain image.
    pub surface: wgpu::Surface<'static>,
    /// What the surface was configured with: size, format, alpha mode.
    pub config: wgpu::SurfaceConfiguration,
    /// The DirectComposition device of a surface made from a visual (`LayerDevice::from_visual`),
    /// committed after every configure because wgpu does not.
    commit: Option<IDCompositionDevice>,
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
        let instance = new_instance();
        let surface = instance
            .create_surface(target)
            .map_err(|e| format!("create glass surface: {e}"))?;
        Self::finish(instance, surface, size, label, request, None, false)
    }

    /// Like [`with_present`](Self::with_present), but the surface is made from the visual of an
    /// [`OverlayTarget`] instead of from a window: the shell owns the topmost DirectComposition
    /// target (a window takes at most two targets, and the other one holds the glass sprites of
    /// `comp`), and wgpu only gets the visual.
    ///
    /// wgpu never commits the DirectComposition device after it configures the surface, and
    /// without a commit nothing shows. The returned [`WindowSurface`] commits `overlay`'s device
    /// itself after this first configure and after every `resize` and `reconfigure`.
    ///
    /// `overlay` must stay alive as long as the surface. The adapter is the one that drives the monitors
    /// ([`request_shell_adapter`]).
    pub fn from_visual(
        overlay: &OverlayTarget,
        size: [u32; 2],
        label: &str,
        request: PresentRequest,
    ) -> Result<(Self, WindowSurface, PresentChoice), String> {
        let t = std::time::Instant::now();
        let instance = new_instance();
        let surface = visual_surface_of(&instance, overlay)?;
        log::info!(
            "LayerDevice: instance + surface {:.1} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Self::finish(
            instance,
            surface,
            size,
            label,
            request,
            Some(overlay.device()),
            true,
        )
    }

    /// The instance, adapter and device with no surface yet, so it can be made on a worker thread while the windows
    /// are still being created (the shell's start-up). The adapter is the one [`from_visual`](Self::from_visual) would
    /// pick ([`request_shell_adapter`]: DX12 presents to a visual on any adapter). Surfaces come later, from
    /// [`visual_surface`](Self::visual_surface).
    pub fn headless(label: &str) -> Result<Self, String> {
        let instance = new_instance();
        let adapter = request_shell_adapter(&instance, None)?;
        let gpu = Self::open(&adapter, label)?;
        Ok(Self {
            instance,
            adapter,
            gpu,
        })
    }

    /// A surface for the visual of another window's [`OverlayTarget`], on this device (one device
    /// serves every bar). Same commit behaviour as [`from_visual`](Self::from_visual). Fails when
    /// the device's adapter cannot present to it.
    pub fn visual_surface(
        &self,
        overlay: &OverlayTarget,
        size: [u32; 2],
        request: PresentRequest,
    ) -> Result<(WindowSurface, PresentChoice), String> {
        let surface = visual_surface_of(&self.instance, overlay)?;
        configure_new(
            surface,
            &self.adapter,
            &self.gpu.device,
            size,
            request,
            Some(overlay.device()),
        )
    }

    /// Switches `surface` to the present mode `request` asks for ([`PresentRequest::Mailbox`] while a live backdrop
    /// refracts, [`PresentRequest::AutoVsync`] for the rare frames of option B), reconfiguring the swap chain only when
    /// the mode actually changes. The returned choice says which mode the surface has now.
    pub fn set_present_mode(
        &self,
        surface: &mut WindowSurface,
        request: PresentRequest,
    ) -> PresentChoice {
        let caps = surface.surface.get_capabilities(&self.adapter);
        let choice = choose_present_mode(request, &caps.present_modes);
        if surface.config.present_mode != choice.used {
            surface.config.present_mode = choice.used;
            surface.reconfigure(&self.gpu.device);
        }
        choice
    }

    fn finish(
        instance: wgpu::Instance,
        surface: wgpu::Surface<'static>,
        size: [u32; 2],
        label: &str,
        request: PresentRequest,
        commit: Option<IDCompositionDevice>,
        shell: bool,
    ) -> Result<(Self, WindowSurface, PresentChoice), String> {
        let t = std::time::Instant::now();
        let adapter = if shell {
            request_shell_adapter(&instance, Some(&surface))?
        } else {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: TOOL_POWER,
                compatible_surface: Some(&surface),
                ..Default::default()
            }))
            .map_err(|e| format!("no adapter: {e}"))?
        };
        let adapter_ms = t.elapsed().as_secs_f64() * 1000.0;
        let gpu = Self::open(&adapter, label)?;
        let device_ms = t.elapsed().as_secs_f64() * 1000.0;
        let (surface, choice) =
            configure_new(surface, &adapter, &gpu.device, size, request, commit)?;
        log::info!(
            "LayerDevice: adapter {adapter_ms:.1} ms, device +{:.1} ms, first surface configured +{:.1} ms",
            device_ms - adapter_ms,
            t.elapsed().as_secs_f64() * 1000.0 - device_ms
        );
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

/// The limits the windows' device asks for: the defaults, except `max_non_sampler_bindings`.
///
/// wgpu's DX12 backend sizes its shader-visible CBV/SRV/UAV descriptor heap by this limit (default 1 000 000 entries:
/// about 31 MB of private memory, committed at device creation). The glass windows bind a few hundred views in all, so
/// the heap is made 32 times smaller (1 MB). `MemoryHints::MemoryUsage` does the same for the allocator's blocks
/// (128 MB device + 64 MB host by default, of which the windows use under 10 MB).
fn device_limits() -> wgpu::Limits {
    wgpu::Limits {
        max_non_sampler_bindings: 32_768,
        ..Default::default()
    }
}

impl LayerDevice {
    /// The device and queue of `adapter` (with `TIMESTAMP_QUERY` when it has it), wrapped in a [`Gpu`].
    fn open(adapter: &wgpu::Adapter, label: &str) -> Result<Gpu, String> {
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some(label),
            required_features: if timestamps {
                wgpu::Features::TIMESTAMP_QUERY
            } else {
                wgpu::Features::empty()
            },
            required_limits: device_limits(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| format!("no device: {e}"))?;
        Ok(Gpu::from_parts(
            device,
            queue,
            adapter.get_info(),
            timestamps,
        ))
    }
}

/// The DX12 instance; swap chains made from a DirectComposition visual are the only way wgpu's
/// DX12 backend offers premultiplied alpha.
fn new_instance() -> wgpu::Instance {
    let mut options = wgpu::BackendOptions::from_env_or_default();
    options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        backend_options: options,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

/// A wgpu surface presenting into the visual of `overlay`.
fn visual_surface_of(
    instance: &wgpu::Instance,
    overlay: &OverlayTarget,
) -> Result<wgpu::Surface<'static>, String> {
    // SAFETY: the visual is a live `IDCompositionVisual`; wgpu takes its own reference to it, and
    // the caller keeps `overlay` (the device and target behind the visual) alive as long as the
    // surface, as the constructors document.
    unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CompositionVisual(
            overlay.visual().as_raw(),
        ))
    }
    .map_err(|e| format!("create visual surface: {e}"))
}

/// Checks that `surface` offers the glass format and premultiplied alpha, configures it, and
/// commits `commit`'s DirectComposition device when there is one.
fn configure_new(
    surface: wgpu::Surface<'static>,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    size: [u32; 2],
    request: PresentRequest,
    commit: Option<IDCompositionDevice>,
) -> Result<(WindowSurface, PresentChoice), String> {
    let caps = surface.get_capabilities(adapter);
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
    let surface = WindowSurface {
        surface,
        config,
        commit,
    };
    surface.reconfigure(device);
    surface.commit_visual()?;
    Ok((surface, choice))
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
    Ok((
        WindowSurface {
            surface,
            config,
            commit: None,
        },
        format,
    ))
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
            self.reconfigure(device);
        }
    }

    /// Configures the swap chain again with the current configuration, after the surface
    /// reported `Outdated` or `Lost`. A surface made from a visual commits its DirectComposition
    /// device afterwards; a failed commit is not reported here (it means the DirectComposition
    /// device is gone, and the next present says `Lost`): use [`commit_visual`](Self::commit_visual)
    /// to see it.
    pub fn reconfigure(&self, device: &wgpu::Device) {
        self.surface.configure(device, &self.config);
        let _ = self.commit_visual();
    }

    /// Commits the DirectComposition device of a surface made from a visual; does nothing for
    /// any other surface.
    pub fn commit_visual(&self) -> Result<(), String> {
        match &self.commit {
            // SAFETY: plain call on the live device this surface holds.
            Some(device) => unsafe { device.Commit() }
                .map_err(|e| format!("commit the DirectComposition device: {e}")),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_asks_for_small_descriptor_heaps_and_small_memory_blocks() {
        let wanted = device_limits();
        let default = wgpu::Limits::default();
        assert!(wanted.max_non_sampler_bindings < default.max_non_sampler_bindings / 16);
        assert_eq!(
            wgpu::Limits {
                max_non_sampler_bindings: default.max_non_sampler_bindings,
                ..wanted.clone()
            },
            default
        );

        // On a real adapter: the device keeps the limit, and the allocator's blocks are the small ones (DX12 only; the
        // test is skipped without an adapter).
        let Ok(device) = LayerDevice::headless("dbb-win test") else {
            eprintln!("no DX12 adapter: skipped");
            return;
        };
        assert_eq!(
            device.gpu.device.limits().max_non_sampler_bindings,
            wanted.max_non_sampler_bindings
        );
        let buffer = device.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe"),
            size: 256,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        if let Some(report) = device.gpu.device.generate_allocator_report() {
            let reserved = report.total_reserved_bytes;
            assert!(
                reserved > 0 && reserved <= 64 << 20,
                "the first blocks are small, got {reserved} bytes"
            );
        }
        drop(buffer);
    }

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
