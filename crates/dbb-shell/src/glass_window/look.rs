//! The look of a glass window as pure numbers: what the sprites and the overlay are made from, and how an overlay
//! glass is fitted into the room the window leaves around a piece. No windows, no GPU: everything here is unit-tested.
//!
//! Option B (docs/shell-design.md 5.2): DWM paints the blurred, veiled body (`dbb_win::comp::GlassLook`, from the same
//! `GlassParams`), and the wgpu overlay adds what does not depend on the backdrop: hairlines, dark line, film. The two
//! must come from one `GlassParams` per piece, so the overlay's `b0` matches the sprite's body.

pub use dbb_glass::look::flatten;
use dbb_glass::look::{fit_params, SettingsLook};
use dbb_glass::{GlassParams, RectF};
use dbb_win::comp::GlassLook;

/// How the sprites are painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// The host backdrop through the effect graph (the glass).
    Glass,
    /// "Transparency effects" off: an opaque colour, the veil over a typical grey (`GlassLook::fallback`).
    Tint,
    /// High contrast: an opaque system colour (straight RGB), a plain edge, no film.
    HighContrast([f32; 3]),
}

/// Everything the look depends on except the size of a piece and the monitor scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// `glass.appearance`, 0 clear .. 1 frosted.
    pub appearance: f32,
    /// Veil colour, 0 dark .. 1 light (already resolved from `glass.scheme` and the Windows theme).
    pub scheme: f32,
    /// `glass.opacity`.
    pub opacity: f32,
    /// `glass.edge_dark`.
    pub edge_dark: f32,
    /// `glass.blur`: times today's blur.
    pub blur: f32,
    /// `glass.refraction`: times today's lens bending.
    pub refraction: f32,
    pub paint: Paint,
    /// `glass.scheme` is `auto`: in refraction the scheme follows the luma of the backdrop under the glass instead of
    /// the Windows theme (`dbb_glass::scheme`), and `scheme` above then holds the value in use.
    pub scheme_auto: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            appearance: 0.5,
            scheme: 1.0,
            opacity: 1.0,
            edge_dark: 0.5,
            blur: 1.0,
            refraction: 1.0,
            paint: Paint::Glass,
            scheme_auto: false,
        }
    }
}

impl Look {
    /// The settings `dbb_glass::look::base_params` maps to glass parameters.
    fn settings(&self) -> SettingsLook {
        SettingsLook {
            appearance: self.appearance,
            scheme: self.scheme,
            opacity: self.opacity,
            edge_dark: self.edge_dark,
            blur: self.blur,
            refraction: self.refraction,
            high_contrast: matches!(self.paint, Paint::HighContrast(_)),
        }
    }
}

/// The pixel-aligned shape of a piece: the overlay glass is placed by an integer centre and an integer size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapped {
    pub left: i32,
    pub top: i32,
    pub w: i32,
    pub h: i32,
}

impl Snapped {
    pub fn of(r: RectF) -> Self {
        let f = |v: f32| if v.is_finite() { v.round() as i32 } else { 0 };
        Self {
            left: f(r.x),
            top: f(r.y),
            w: f(r.w).max(0),
            h: f(r.h).max(0),
        }
    }

    /// The integer centre `GlassItem` is placed by. The glass edges then fall on `left` and `left + w` exactly for
    /// even and odd sizes alike (the draw rect starts `draw_w / 2` left of the centre, rounded down).
    pub fn centre(&self) -> [i32; 2] {
        [self.left + self.w / 2, self.top + self.h / 2]
    }

    /// Smallest distance from the piece to an edge of a `window` sized canvas; negative when it sticks out.
    pub fn room(&self, window: [u32; 2]) -> i32 {
        let (w, h) = (window[0] as i32, window[1] as i32);
        self.left
            .min(self.top)
            .min(w - (self.left + self.w))
            .min(h - (self.top + self.h))
    }
}

/// The glass parameters of one piece before the overlay flag and the fit: size, radius, scheme, Appearance and the
/// DPI rule for hairlines. The sprite's `GlassLook` is made from these. The mapping is `dbb_glass::look::base_params`,
/// shared with the settings preview.
pub fn base_params(look: &Look, size: [f32; 2], radius: f32, dpi: u32) -> GlassParams {
    dbb_glass::look::base_params(&look.settings(), size, radius, dpi)
}

/// The overlay glass of a piece, fitted into `room` px around it, or `None` when it cannot be drawn there (no area, or
/// less than the 2 px the dark line needs). The scene refuses a glass whose draw rect (the glass plus its margin on
/// every side) leaves the canvas, and the window only has a thin film around a piece (the dock has 6 px below its
/// glass, the top bar 4), so the shadow gives way first: its reach shrinks to the room, then it goes, then the dark
/// line.
pub fn overlay_params(
    look: &Look,
    size: [f32; 2],
    radius: f32,
    dpi: u32,
    room: i32,
) -> Option<GlassParams> {
    fit_params(
        GlassParams {
            overlay: true,
            ..base_params(look, size, radius, dpi)
        },
        room,
    )
}

/// The full glass of a piece (refraction): [`base_params`] fitted into `room` px the same way as the overlay. The room is
/// the distance to the edge of the backdrop texture, which the window grows by the blur reach, so the glass almost always
/// fits whole.
pub fn glass_params(
    look: &Look,
    size: [f32; 2],
    radius: f32,
    dpi: u32,
    room: i32,
) -> Option<GlassParams> {
    fit_params(base_params(look, size, radius, dpi), room)
}

/// [`glass_params`] of a flat panel (see [`flatten`]), refraction only: in option B a flat panel has no overlay at all.
pub fn flat_glass_params(
    look: &Look,
    size: [f32; 2],
    radius: f32,
    dpi: u32,
    room: i32,
) -> Option<GlassParams> {
    fit_params(flatten(base_params(look, size, radius, dpi)), room)
}

/// The sprite's look for a piece. In `Tint` and `HighContrast` the sprite is a fully opaque colour: with any
/// transparency the sharp desktop shows through (comp docs), so its opacity is 1 whatever `glass.opacity` says.
pub fn sprite_look(look: &Look, size: [f32; 2], radius: f32, dpi: u32) -> GlassLook {
    let mut g = GlassLook::from_params(&base_params(look, size, radius, dpi));
    match look.paint {
        Paint::Glass => {}
        Paint::Tint => g.opacity = 1.0,
        Paint::HighContrast([r, gr, b]) => {
            g.opacity = 1.0;
            g.fallback = [r, gr, b, 1.0];
        }
    }
    g
}

#[cfg(test)]
mod tests;
