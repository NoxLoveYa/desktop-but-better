//! The Windows.UI.Composition tree of a glass window: a non-topmost desktop window target, a
//! root container and one [`GlassSprite`] per glass shape.
//!
//! The window must have no redirection bitmap ([`REQUIRED_EX_STYLE`]); [`GlassTarget::new`] sets
//! `DWMWA_USE_HOSTBACKDROPBRUSH` itself. The window's content comes from the *other* tree, the
//! DirectComposition target of [`OverlayTarget`](super::OverlayTarget), which sits above this one
//! because it is the topmost target.

use windows::{
    core::{Interface, BOOL},
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE},
        System::WinRT::Composition::ICompositorDesktopInterop,
        UI::WindowsAndMessaging::{WINDOW_EX_STYLE, WS_EX_NOREDIRECTIONBITMAP},
    },
    UI::Composition::{
        CompositionBrush, Compositor, ContainerVisual, Desktop::DesktopWindowTarget, Visual,
    },
};
use windows_numerics::{Vector2, Vector3};

use super::error::CompError;
use super::host::CompHost;
use super::look::GlassLook;
use super::sprite::GlassSprite;

/// The extended window style a glass window needs: no redirection bitmap, so the two composition
/// trees are its only content. `WS_EX_LAYERED | WS_EX_TRANSPARENT` (click-through) may be added;
/// S1a measured both trees unchanged with them.
pub const REQUIRED_EX_STYLE: WINDOW_EX_STYLE = WS_EX_NOREDIRECTIONBITMAP;

/// `DWMWA_USE_HOSTBACKDROPBRUSH` (Windows 11, build 22000): lets the window's visuals use
/// `Compositor::CreateHostBackdropBrush`.
const DWMWA_USE_HOSTBACKDROPBRUSH: i32 = 17;

/// The WinComp side of one window: target, root container, and the glass sprites on it.
///
/// Drop it before the window is destroyed. Everything runs on the UI thread of the
/// [`CompHost`] it was made from.
pub struct GlassTarget {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
}

impl GlassTarget {
    /// Makes the non-topmost target for `hwnd` (a window of this thread) with a root container of
    /// `size` window pixels, and turns on `DWMWA_USE_HOSTBACKDROPBRUSH`. Either order with the
    /// DirectComposition target works.
    pub fn new(host: &CompHost, hwnd: HWND, size: [f32; 2]) -> Result<Self, CompError> {
        enable_host_backdrop(hwnd)?;
        let compositor = host.compositor().clone();
        let interop: ICompositorDesktopInterop = compositor
            .cast()
            .map_err(CompError::at("ICompositorDesktopInterop"))?;
        // SAFETY: `hwnd` is a live window of this thread, as the contract of `new` says.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false) }
            .map_err(CompError::at("CreateDesktopWindowTarget(non-topmost)"))?;
        let root = compositor
            .CreateContainerVisual()
            .map_err(CompError::at("CreateContainerVisual"))?;
        root.SetSize(vec2(size))
            .map_err(CompError::at("root.SetSize"))?;
        let root_visual: Visual = root.cast().map_err(CompError::at("root as Visual"))?;
        target
            .SetRoot(&root_visual)
            .map_err(CompError::at("SetRoot"))?;
        Ok(Self {
            compositor,
            _target: target,
            root,
        })
    }

    /// Sets the root container's size after the window was resized.
    pub fn set_size(&self, size: [f32; 2]) -> Result<(), CompError> {
        self.root
            .SetSize(vec2(size))
            .map_err(CompError::at("root.SetSize"))
    }

    /// The window-level presence of the glass: the root container (and with it every sprite) moves `dy` pixels down
    /// (negative: up) and takes `opacity` (0 to 1). Two property sets; the caller commits ([`GlassTarget::commit`]).
    pub fn set_presence(&self, dy: f32, opacity: f32) -> Result<(), CompError> {
        let root: Visual = self.root.cast().map_err(CompError::at("root as Visual"))?;
        root.SetOffset(Vector3 {
            X: 0.0,
            Y: dy,
            Z: 0.0,
        })
        .map_err(CompError::at("root.SetOffset"))?;
        root.SetOpacity(opacity.clamp(0.0, 1.0))
            .map_err(CompError::at("root.SetOpacity"))
    }

    /// Adds a glass sprite above the ones already there. It is empty (no area) until
    /// [`GlassSprite::set_rect`] places it. Each sprite has its own host backdrop brush.
    pub fn add_sprite(&self, look: &GlassLook) -> Result<GlassSprite, CompError> {
        let backdrop: CompositionBrush = self
            .compositor
            .CreateHostBackdropBrush()
            .map_err(CompError::at("CreateHostBackdropBrush"))?
            .cast()
            .map_err(CompError::at("backdrop brush cast"))?;
        let sprite = GlassSprite::new(&self.compositor, backdrop, look)?;
        self.root
            .Children()
            .and_then(|children| children.InsertAtTop(sprite.visual()))
            .map_err(CompError::at("Children.InsertAtTop"))?;
        Ok(sprite)
    }

    /// Takes a sprite off the tree.
    pub fn remove_sprite(&self, sprite: &GlassSprite) -> Result<(), CompError> {
        self.root
            .Children()
            .and_then(|children| children.Remove(sprite.visual()))
            .map_err(CompError::at("Children.Remove"))
    }

    /// Sends the pending changes now, as [`CompHost::commit`].
    pub fn commit(&self) -> Result<(), CompError> {
        self.compositor
            .RequestCommitAsync()
            .map(|_| ())
            .map_err(CompError::at("RequestCommitAsync"))
    }
}

fn enable_host_backdrop(hwnd: HWND) -> Result<(), CompError> {
    let on = BOOL(1);
    // SAFETY: `on` outlives the call and the size passed is its size.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_USE_HOSTBACKDROPBRUSH),
            &on as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        )
    }
    .map_err(CompError::at(
        "DwmSetWindowAttribute(USE_HOSTBACKDROPBRUSH)",
    ))
}

pub(super) fn vec2(v: [f32; 2]) -> Vector2 {
    Vector2 { X: v[0], Y: v[1] }
}
