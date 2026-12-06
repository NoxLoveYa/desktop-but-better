//! The one mapping from the `glass.*` settings to [`GlassParams`]: the bars, the menus and the settings preview all
//! build their glass from [`base_params`], so the same settings give the same glass everywhere. Pure numbers, no GPU.

use crate::params::GlassParams;

/// The settings the glass depends on, already resolved (the scheme is 0 dark .. 1 light, not `auto`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SettingsLook {
    /// `glass.appearance`, 0 clear .. 1 frosted.
    pub appearance: f32,
    /// Veil colour, 0 dark .. 1 light.
    pub scheme: f32,
    /// `glass.opacity`.
    pub opacity: f32,
    /// `glass.edge_dark`.
    pub edge_dark: f32,
    /// `glass.blur`: times the default blur.
    pub blur: f32,
    /// `glass.refraction`: times the default lens bending.
    pub refraction: f32,
    /// High contrast: a plain edge, no light, no shadow.
    pub high_contrast: bool,
}

/// The shader's own shadow strength, and the factor the light scheme gets (docs/liquid-glass-look.md, "Shadow light
/// cut": the overlay cannot see the backdrop, so one strength per scheme) [U: taste].
const SHADOW_DARK: f32 = 0.05;
const SHADOW_LIGHT: f32 = 0.05 * 0.65;
/// Hairline floor of the DPI rule (liquid-glass-look.md 9): a 1 px line at reduced strength.
const HAIRLINE_FLOOR_PX: f32 = 0.7;

/// The glass parameters of one piece before the overlay flag and the fit: size, radius, scheme, Appearance, blur,
/// lens and the DPI rule for hairlines.
pub fn base_params(look: &SettingsLook, size: [f32; 2], radius: f32, dpi: u32) -> GlassParams {
    let d = GlassParams::default();
    // Hairlines are measured in device px at 2x; the product scales them by `monitor_scale / 2`, floor 0.7 px.
    let hair = (dpi.max(1) as f32 / 96.0) / 2.0;
    let scheme = look.scheme.clamp(0.0, 1.0);
    let hc = look.high_contrast;
    GlassParams {
        size_px: size,
        corner_radius_px: radius,
        margin_px: 0,
        opacity: look.opacity,
        appearance: look.appearance,
        scheme,
        edge_dark: if hc { 1.0 } else { look.edge_dark },
        // Both are times today's value; 1 leaves the defaults bit for bit. Only the refraction path draws the lens,
        // option B's DWM blur cannot go below its own host blur, and `flatten` zeroes the lens.
        blur_scale: d.blur_scale * look.blur.max(0.0),
        lens_disp_rel: d.lens_disp_rel * look.refraction.max(0.0),
        rim_width_px: (d.rim_width_px * hair).max(HAIRLINE_FLOOR_PX),
        dark_width_px: (d.dark_width_px * hair).max(HAIRLINE_FLOOR_PX),
        dark_offset_px: d.dark_offset_px * hair,
        shadow_opacity: if hc {
            0.0
        } else {
            SHADOW_DARK + (SHADOW_LIGHT - SHADOW_DARK) * scheme
        },
        // A plain edge in high contrast: no light, no glow.
        rim_peak: if hc { 0.0 } else { d.rim_peak },
        glow_top: if hc { 0.0 } else { d.glow_top },
        glow_bottom: if hc { 0.0 } else { d.glow_bottom },
        ..d
    }
}

/// `p` without the lens: no edge bending and no colour spread or spill, the rest (blur, veil, rim, glow, dark line,
/// shadow) as it is. What option B shows of the glass body: DWM blurs and veils, the overlay draws the edge.
pub fn without_lens(p: GlassParams) -> GlassParams {
    GlassParams {
        lens_disp_rel: 0.0,
        chroma_max: 0.0,
        dispersion: 0.0,
        spill: 0.0,
        ..p
    }
}

/// `p` as a flat panel: the body of the glass (blur, veil, opacity) and nothing at its edge: no rim, no glow, no dark
/// line, no shadow, no lens bending and no colour spread. The margin then is the 2 px minimum, so the panel may sit
/// anywhere in a window whose canvas reaches 2 px past it.
pub fn flatten(p: GlassParams) -> GlassParams {
    GlassParams {
        rim_peak: 0.0,
        glow_top: 0.0,
        glow_bottom: 0.0,
        edge_dark: 0.0,
        shadow_opacity: 0.0,
        lens_height_px: 0.0,
        ..without_lens(p)
    }
}

/// `p` degraded until its draw rect fits `room` px, or `None` when it cannot be drawn there (no area, or less than the 2
/// px the dark line needs). The scene refuses a glass whose draw rect (the glass plus its margin on every side) leaves
/// the canvas, so the shadow gives way first: its reach shrinks to the room, then it goes, then the dark line.
pub fn fit_params(mut p: GlassParams, room: i32) -> Option<GlassParams> {
    let size = p.size_px;
    if !(size[0] >= 1.0 && size[1] >= 1.0) {
        return None;
    }
    let fits = |p: &GlassParams| i64::from(p.resolve().margin) <= i64::from(room);
    if fits(&p) {
        return Some(p);
    }
    if p.shadow_opacity > 0.0 {
        let min_side = size[0].min(size[1]);
        let reach = (p.shadow_radius_rel.max(0.0) + p.shadow_offset_rel.abs()) * min_side;
        if reach > 0.0 && room >= 1 {
            // `reach` just under `room` resolves to a margin of `room` (ceil).
            let k = (room as f32 - 0.5) / reach;
            p.shadow_radius_rel *= k;
            p.shadow_offset_rel *= k;
            if fits(&p) {
                return Some(p);
            }
        }
        p.shadow_opacity = 0.0;
        if fits(&p) {
            return Some(p);
        }
    }
    p.edge_dark = 0.0;
    fits(&p).then_some(p)
}

#[cfg(test)]
mod tests;
