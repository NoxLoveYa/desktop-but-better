//! The window and its GPU state: the glass base under the egui surface, or an opaque window when the glass cannot be set
//! up.
//!
//! **Glass base** (docs/shell-design.md 5.2, the recipe of `dbb_win::comp`): the window has no redirection bitmap, so
//! two composition trees are its only content. The lower one (Windows.UI.Composition) holds one host-backdrop sprite
//! over the whole client area, through the effect graph of `glass.appearance` and the scheme; the upper one
//! (DirectComposition, topmost) holds the wgpu swap chain that egui draws into, premultiplied alpha over a transparent
//! clear. The cards and text of egui therefore sit on real DWM glass. The sprite is clipped to a rounded rectangle and
//! the window has no native frame: `ui` draws the drag strip, the minimise and close buttons, the hairline and the
//! resize border (`drag_window` / `drag_resize_window` of winit do the moving).
//!
//! **Opaque fallback**: when any step of the glass setup fails (no composition, a missing host-backdrop attribute on an
//! old Windows), an ordinary window with an opaque swap chain is made instead, and the UI paints its own dark or light
//! background. The settings window must open even when the glass cannot, because it is where a broken look is fixed.

use std::sync::Arc;

use dbb_glass::{GlassParams, RectF, FORMAT};
use dbb_win::{
    comp::{CompHost, GlassLook, GlassSprite, GlassTarget, OverlayTarget},
    surface::{opaque_surface, LayerDevice, PresentRequest, WindowSurface},
    window::hwnd_of,
};
use winit::{
    dpi::{LogicalSize, PhysicalPosition},
    event_loop::ActiveEventLoop,
    platform::windows::{CornerPreference, WindowAttributesExtWindows},
    window::{Theme, Window, WindowAttributes, WindowLevel},
};

use crate::shadow_win::ShadowWindow;
use crate::ui::WINDOW_RADIUS;
use crate::Flavor;

pub const TITLE: &str = "dbb Settings";

/// The look of the sprite for the window's own `glass.appearance` and scheme (`light`: the light veil).
pub fn glass_look(appearance: f32, light: bool) -> GlassLook {
    let params = GlassParams {
        appearance,
        scheme: if light { 1.0 } else { 0.0 },
        ..GlassParams::default()
    };
    GlassLook::from_params(&params)
}

/// The composition trees of a glass window. Fields drop in this order: the sprite, its target, the overlay target, the
/// host. The overlay target is only held: the swap chain presents into its visual.
struct GlassBase {
    sprite: GlassSprite,
    target: GlassTarget,
    _overlay: OverlayTarget,
    host: CompHost,
}

pub struct Gfx {
    /// Before `base`: the swap chain must go before the visual it presents into.
    pub surface: WindowSurface,
    base: Option<GlassBase>,
    pub dev: LayerDevice,
    /// What egui's renderer is built for.
    pub format: wgpu::TextureFormat,
    /// The window's scale factor: the glass corner radius is [`WINDOW_RADIUS`] points.
    scale: f32,
    /// The glass window's shadow, a window of its own (`shadow_win.rs`); none on the opaque fallback.
    shadow: Option<ShadowWindow>,
}

/// The window and what draws into it.
pub struct Opened {
    pub window: Arc<Window>,
    pub gfx: Gfx,
}

/// The glass window has no native frame: our own rounded outline, title strip, buttons and resize border (`ui`), and a
/// shadow window of our own behind it (`shadow_win.rs`). The opaque fallback keeps the native frame, so it can always be moved and closed.
fn attributes(
    flavor: Flavor,
    glass: bool,
    dark: bool,
    position: Option<PhysicalPosition<i32>>,
) -> WindowAttributes {
    let mut a = Window::default_attributes()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(880.0, 640.0))
        .with_min_inner_size(LogicalSize::new(640.0, 480.0))
        .with_class_name(flavor.class_name())
        .with_theme(Some(if dark { Theme::Dark } else { Theme::Light }))
        .with_no_redirection_bitmap(glass);
    if glass {
        // Winit's "undecorated" window keeps WS_CAPTION | WS_BORDER | WS_SIZEBOX and only zeroes the non-client area in
        // WM_NCCALCSIZE, so on Windows 11 DWM still draws its 1 px border and rounds the corners at the HWND's edge,
        // which is the window's rectangle. No border colour and no DWM rounding: the only outline is our own rounded
        // one. The shadow is a window of its own behind this one (`shadow_win.rs`).
        a = a
            .with_decorations(false)
            .with_border_color(None)
            .with_corner_preference(CornerPreference::DoNotRound);
    }
    if let Some(p) = position {
        // A placed window is a dev check on another monitor: it must not take the foreground from the owner's work.
        a = a
            .with_position(p)
            .with_active(false)
            .with_window_level(WindowLevel::AlwaysOnTop);
    }
    a
}

/// Opens the window on glass; on any failure of the glass setup, opens the opaque one. `position` places it (a dev
/// switch, `--monitor secondary`); `None` leaves it to Windows.
pub fn open(
    el: &ActiveEventLoop,
    flavor: Flavor,
    look: &GlassLook,
    dark: bool,
    position: Option<PhysicalPosition<i32>>,
) -> Result<Opened, String> {
    match open_glass(el, flavor, look, dark, position) {
        Ok(o) => Ok(o),
        Err(e) => {
            log::warn!("glass base unavailable ({e}); using an opaque window");
            open_plain(el, flavor, dark, position)
        }
    }
}

fn open_glass(
    el: &ActiveEventLoop,
    flavor: Flavor,
    look: &GlassLook,
    dark: bool,
    position: Option<PhysicalPosition<i32>>,
) -> Result<Opened, String> {
    let window = Arc::new(
        el.create_window(attributes(flavor, true, dark, position))
            .map_err(|e| format!("create window: {e}"))?,
    );
    let hwnd = hwnd_of(&*window).ok_or("no window handle")?;
    let scale = window.scale_factor() as f32;
    let size = window.inner_size();
    let (w, h) = (size.width.max(1), size.height.max(1));

    let host = CompHost::new().map_err(|e| e.to_string())?;
    let target = GlassTarget::new(&host, hwnd, [w as f32, h as f32]).map_err(|e| e.to_string())?;
    let overlay = OverlayTarget::new(hwnd).map_err(|e| e.to_string())?;
    let mut sprite = target.add_sprite(look).map_err(|e| e.to_string())?;
    sprite
        .set_rect(body(w, h), WINDOW_RADIUS * scale)
        .map_err(|e| e.to_string())?;
    let (dev, surface, _) =
        LayerDevice::from_visual(&overlay, [w, h], "dbb-settings", PresentRequest::AutoVsync)?;
    host.commit().map_err(|e| e.to_string())?;
    log::info!(
        "glass window on {} ({:?})",
        dev.gpu.info.name,
        dev.gpu.info.backend
    );
    // The window is shown by now; a missing shadow is a lesser look, not a reason to fall back to the opaque window.
    let shadow = ShadowWindow::attach(hwnd, dark)
        .map_err(|e| log::warn!("window shadow: {e}"))
        .ok();
    Ok(Opened {
        window,
        gfx: Gfx {
            surface,
            base: Some(GlassBase {
                sprite,
                target,
                _overlay: overlay,
                host,
            }),
            dev,
            format: FORMAT,
            scale,
            shadow,
        },
    })
}

fn open_plain(
    el: &ActiveEventLoop,
    flavor: Flavor,
    dark: bool,
    position: Option<PhysicalPosition<i32>>,
) -> Result<Opened, String> {
    let window = Arc::new(
        el.create_window(attributes(flavor, false, dark, position))
            .map_err(|e| format!("create window: {e}"))?,
    );
    let size = window.inner_size();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = dbb_win::surface::request_shell_adapter(&instance, None)?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("dbb-settings"),
        ..Default::default()
    }))
    .map_err(|e| format!("no device: {e}"))?;
    let gpu = dbb_glass::Gpu::from_parts(device, queue, adapter.get_info(), false);
    let (surface, format) = opaque_surface(
        &instance,
        &adapter,
        &gpu.device,
        window.clone(),
        [size.width, size.height],
    )?;
    Ok(Opened {
        window,
        gfx: Gfx {
            surface,
            base: None,
            dev: LayerDevice {
                instance,
                adapter,
                gpu,
            },
            format,
            scale: 1.0,
            shadow: None,
        },
    })
}

/// The glass body: the whole window (its shadow is another window).
fn body(w: u32, h: u32) -> RectF {
    RectF {
        x: 0.0,
        y: 0.0,
        w: w as f32,
        h: h as f32,
    }
}

/// How a frame ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Painted {
    Done,
    /// The swap chain was outdated or lost and has been configured again: draw once more.
    Again,
}

impl Gfx {
    /// True when the window is on glass; false for the opaque fallback.
    pub fn is_glass(&self) -> bool {
        self.base.is_some()
    }

    /// The window was resized: the swap chain, the root container and the sprite follow.
    pub fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        self.surface.resize(&self.dev.gpu.device, w, h);
        let radius = WINDOW_RADIUS * self.scale;
        if let Some(b) = &mut self.base {
            let result = b
                .target
                .set_size([w as f32, h as f32])
                .and_then(|()| b.sprite.set_rect(body(w, h), radius));
            match result.and_then(|()| b.host.commit()) {
                Ok(()) => {}
                Err(e) => log::warn!("glass resize: {e}"),
            }
        }
    }

    /// The window moved to a monitor with another scale: the corner radius follows at the next `resize`.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    /// A new look for the glass (a `glass.*` key or the Windows theme changed); `dark` is the scheme the shadow follows.
    pub fn set_look(&mut self, look: &GlassLook, dark: bool) {
        if let Some(s) = &self.shadow {
            s.set_dark(dark);
        }
        if let Some(b) = &mut self.base {
            let result = b.sprite.set_look(look).and_then(|()| b.host.commit());
            if let Err(e) = result {
                log::warn!("glass look: {e}");
            }
        }
    }

    /// "Transparency effects" off: the sprite shows its opaque tint (DWM would keep blurring).
    pub fn set_tint(&mut self, on: bool) {
        if let Some(b) = &mut self.base {
            let result = b.sprite.set_fallback(on).and_then(|()| b.host.commit());
            if let Err(e) = result {
                log::warn!("glass tint: {e}");
            }
        }
    }

    /// Draws one egui frame. `clear` is transparent on glass and the page colour on the opaque fallback.
    pub fn paint(
        &mut self,
        renderer: &mut egui_wgpu::Renderer,
        jobs: &[egui::ClippedPrimitive],
        mut textures: egui::TexturesDelta,
        pixels_per_point: f32,
        clear: wgpu::Color,
    ) -> Painted {
        let device = &self.dev.gpu.device;
        let queue = &self.dev.gpu.queue;
        for (id, deltas) in textures.set.drain() {
            for delta in &deltas {
                renderer.update_texture(device, queue, id, delta);
            }
        }
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.surface.config.width, self.surface.config.height],
            pixels_per_point,
        };
        let painted = match self.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                let view = frame
                    .texture
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let mut encoder =
                    device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let extra = renderer.update_buffers(device, queue, &mut encoder, jobs, &screen);
                {
                    let mut pass = encoder
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("egui"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(clear),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        })
                        .forget_lifetime();
                    renderer.render(&mut pass, jobs, &screen);
                }
                queue.submit(extra.into_iter().chain([encoder.finish()]));
                queue.present(frame);
                Painted::Done
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.reconfigure(device);
                Painted::Again
            }
            _ => Painted::Done,
        };
        for id in textures.free.drain() {
            renderer.free_texture(&id);
        }
        painted
    }
}
