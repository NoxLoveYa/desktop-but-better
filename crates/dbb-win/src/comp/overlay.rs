//! The DirectComposition side of a glass window: a device, a **topmost** target and one visual
//! that holds the wgpu swap chain (`crate::surface`).
//!
//! The target is topmost so it draws above the Windows.UI.Composition target that holds the
//! glass ([`GlassTarget`](super::GlassTarget)): a window takes at most two targets, one topmost
//! and one not. wgpu's own `DxgiFromVisual` would take the non-topmost slot, so the shell makes
//! the target itself and gives wgpu the visual (S1a). Either creation order works.
//!
//! wgpu's visual target calls `SetContent` and never `Commit`, so the content never shows until
//! the device is committed: [`OverlayTarget::commit`] after every `configure`. The surfaces made
//! by `LayerDevice::from_visual` and `LayerDevice::visual_surface` do that themselves, also on
//! `resize` and `reconfigure`.

use windows::{
    core::Interface,
    Win32::{
        Foundation::HWND,
        Graphics::DirectComposition::{
            DCompositionCreateDevice2, IDCompositionDevice, IDCompositionTarget,
            IDCompositionVisual, IDCompositionVisual3,
        },
    },
};

use super::error::CompError;

/// One DirectComposition device, target and visual for one window. The visual must outlive the
/// wgpu surface made from it, so keep this next to the surface.
pub struct OverlayTarget {
    device: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    /// The same visual through the interface that has an opacity (Windows 10); `None` where the system gives none:
    /// [`OverlayTarget::set_presence`] then only moves.
    opacity: Option<IDCompositionVisual3>,
}

impl OverlayTarget {
    /// Makes the device, a topmost target for `hwnd` (a window of this thread) and an empty visual
    /// as its root, and commits.
    pub fn new(hwnd: HWND) -> Result<Self, CompError> {
        // SAFETY: plain calls; `hwnd` is a live window of this thread, as the contract of `new`
        // says. The device, target and visual are COM objects owned by this struct.
        unsafe {
            let device: IDCompositionDevice = DCompositionCreateDevice2(None)
                .map_err(CompError::at("DCompositionCreateDevice2"))?;
            let target = device
                .CreateTargetForHwnd(hwnd, true)
                .map_err(CompError::at("CreateTargetForHwnd(topmost)"))?;
            let visual = device
                .CreateVisual()
                .map_err(CompError::at("CreateVisual"))?;
            target
                .SetRoot(&visual)
                .map_err(CompError::at("target.SetRoot"))?;
            device.Commit().map_err(CompError::at("Commit"))?;
            let opacity = visual.cast::<IDCompositionVisual3>().ok();
            if opacity.is_none() {
                log::info!("overlay visual has no opacity interface: a bar's presence slides without fading");
            }
            Ok(Self {
                device,
                _target: target,
                visual,
                opacity,
            })
        }
    }

    /// The window-level presence of the overlay: the whole visual (the swap chain with the text, the icons and, in
    /// refraction, the glass) moves `dy` pixels down (negative: up) and takes `opacity` (0 to 1). Two property sets, no
    /// redraw of the swap chain; the caller commits ([`OverlayTarget::commit`]). Without the opacity interface only the
    /// move is made (logged once when the overlay is made).
    pub fn set_presence(&self, dy: f32, opacity: f32) -> Result<(), CompError> {
        // SAFETY: plain calls on the live visual.
        unsafe {
            self.visual
                .SetOffsetY2(dy)
                .map_err(CompError::at("visual.SetOffsetY"))?;
            if let Some(v) = &self.opacity {
                v.SetOpacity2(opacity.clamp(0.0, 1.0))
                    .map_err(CompError::at("visual.SetOpacity"))?;
            }
        }
        Ok(())
    }

    /// The visual that holds the swap chain.
    pub fn visual(&self) -> &IDCompositionVisual {
        &self.visual
    }

    /// The DirectComposition device (a clone of the COM reference), for callers that add visuals
    /// of their own.
    pub fn device(&self) -> IDCompositionDevice {
        self.device.clone()
    }

    /// Takes the swap chain out of the visual and commits: after a device removal the old swap chain shows white, so the
    /// overlay is blank (the DWM glass alone shows) until a new surface is made on the visual. A no-op on an empty visual.
    pub fn clear_content(&self) -> Result<(), CompError> {
        // SAFETY: plain calls on the live visual and device; `None` removes the content.
        unsafe {
            self.visual
                .SetContent(None::<&windows::core::IUnknown>)
                .map_err(CompError::at("visual.SetContent(none)"))?;
        }
        self.commit()
    }

    /// Commits the device: what the swap chain's surface and the visual tree changed becomes
    /// visible. The frame tick calls it after the sprite update and the present.
    pub fn commit(&self) -> Result<(), CompError> {
        // SAFETY: plain call on the live device.
        unsafe { self.device.Commit() }.map_err(CompError::at("IDCompositionDevice::Commit"))
    }
}
