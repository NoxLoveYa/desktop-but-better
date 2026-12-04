//! Composition for the shell's glass windows (`docs/shell-design.md` 5, option B): DWM's host
//! backdrop glass from Windows.UI.Composition **and** our wgpu content on top of it, in one
//! window. Built from what the S1a and S1a-2 spikes proved (`spikes/shell-host/README.md`).
//!
//! # The two trees of one window
//!
//! ```text
//! window (WS_EX_NOREDIRECTIONBITMAP, DWMWA_USE_HOSTBACKDROPBRUSH)
//!   WinComp target, non-topmost   GlassTarget   one GlassSprite per glass shape
//!   DComp target, topmost         OverlayTarget  one visual -> wgpu swap chain (LayerDevice::from_visual)
//! ```
//!
//! * [`CompHost`]: once per UI thread. `RoInitialize`, a dispatcher queue, the `Compositor`.
//! * [`GlassTarget`] and [`GlassSprite`]: the glass. A sprite is the host backdrop brush through an
//!   effect graph ([`GlassLook`], a pure mapping from `dbb_glass::GlassParams`), clipped to a
//!   rounded rectangle that [`set_rect`](GlassSprite::set_rect) moves, in [`RectMode::Resize`] (the
//!   sprite follows) or [`RectMode::ClipOnly`] (only the clip follows; the blurred backdrop stays
//!   still; for the magnifying dock).
//! * [`OverlayTarget`]: the DirectComposition device, topmost target and visual for the swap
//!   chain, made into a wgpu surface by [`LayerDevice::from_visual`].
//! * [`SystemWatch`]: `UISettings` events (transparency effects, theme, animations).
//!
//! [`LayerDevice::from_visual`]: crate::surface::LayerDevice::from_visual
//!
//! # A frame tick
//!
//! Everything runs on the UI thread. To change glass and overlay in the same DWM frame (the
//! magnifying dock: 0 mismatched frames in 22 000, S1a-2), the tick does, in this order and
//! within about 70 % of a frame after the compositor's own tick:
//! 1. set the overlay's quads and glass items; draw and present;
//! 2. `GlassSprite::set_rect` (and `set_look` if it changed);
//! 3. [`CompHost::commit`], then `WindowSurface::commit_visual` / [`OverlayTarget::commit`].
//!
//! The order barely matters; the deadline does. Do not drive a sprite with WinComp keyframe or
//! expression animations: it then updates on about a quarter of the frames.
//!
//! # What to expect
//!
//! * The host backdrop is blurred at σ ≈ 29.5 px by DWM: the clear end of the Appearance slider
//!   is not reachable ([`look`]).
//! * It refreshes at about 31 to 35 Hz whatever the compositor rate, and can be up to about
//!   23 ms stale during a fast drag behind it. It cannot be read back, so the scheme `auto`
//!   follows the app theme ([`SystemSnapshot::dark_theme`]).
//! * With "Transparency effects" off DWM keeps blurring; call
//!   [`GlassSprite::set_fallback`] from the [`SystemEvent::AdvancedEffects`] event.
//! * Hiding a sprite ([`GlassSprite::set_visible`]) leaves the wgpu content untouched; that is the
//!   switch to refraction mode.
//!
//! Not tried: R2 (our own swap chain in the WinComp tree), several windows at once, a 60 Hz
//! monitor, device lost, energy saver.

mod effect;
mod error;
mod events;
mod host;
mod look;
mod overlay;
mod place;
mod sprite;
mod target;

pub use error::CompError;
pub use events::{is_dark_theme, SystemEvent, SystemSnapshot, SystemWatch};
pub use host::CompHost;
pub use look::{
    color_matrix, extra_blur_sigma, fallback_tint, EffectGraph, GlassLook, Veil, HOST_BLUR_SIGMA_PX,
};
pub use overlay::OverlayTarget;
pub use place::{clamp_radius, place, Placement, RectMode};
pub use sprite::GlassSprite;
pub use target::{GlassTarget, REQUIRED_EX_STYLE};
