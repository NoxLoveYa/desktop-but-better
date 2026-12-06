//! What the glass sprite shows, as pure numbers: [`GlassLook`] is worked out from
//! [`GlassParams`] and turned into an [`EffectGraph`] description; nothing here touches the
//! system, so every mapping is unit-tested.
//!
//! Option B of `docs/shell-design.md` 5.2: DWM paints the blurred host backdrop and we only add
//! to it.
//!
//! * **Blur.** The host backdrop arrives blurred at σ ≈ 29.5 px (S1a, measured on screen). An
//!   extra effect blur adds in quadrature, so the blur to ask for is `sqrt(σ² − 29.5²)`, and
//!   nothing below the floor ([`extra_blur_sigma`]). The clear end of the Appearance slider is
//!   not reachable in this mode.
//! * **Saturation and veil: one colour matrix after one blur.** The veil is
//!   `(1 − a) B' + a (base + slope luma(B'))` with `B'` the saturated blur. Both terms are linear in
//!   the colour, so one 5x4 matrix does it ([`color_matrix`]). The look doc's version, an
//!   arithmetic composite of the blur and its grayscale, reads the blur node twice and
//!   composition refuses it ("non-tree shaped effect graph", S1a). The shader's clamp of the
//!   veil colour is lost: up to about 6 levels too dark over near-white backdrops.
//! * **Fallback tint.** With "Transparency effects" off DWM keeps blurring the host backdrop
//!   (S1a), so the shell swaps the brush itself, for a fully **opaque** colour: with alpha
//!   below 1 the sharp desktop shows through. The colour is the veil over a typical grey
//!   backdrop ([`fallback_tint`]), the same body `b0` the overlay is matched at.

use dbb_glass::GlassParams;

/// Sigma, in px, of the blur DWM applies to the host backdrop (S1a: 29.5 on screen).
pub const HOST_BLUR_SIGMA_PX: f32 = 29.5;

/// Rec. 709 luma weights, as `dbb_glass::scheme::mean_luma` uses.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// Grey backdrop the fallback tint and the overlay are matched at: luma on the dark scheme and on
/// the light one (`dbb_glass::Resolved::overlay_body`).
const TYPICAL_LUMA_DARK: f32 = 0.10;
const TYPICAL_LUMA_LIGHT: f32 = 0.35;
/// Largest saturation the matrix is built for (1 = unchanged, 0 = grey).
const MAX_SATURATION: f32 = 4.0;
/// Blur sigmas under this are not worth a blur node (the effect would round to nothing).
const MIN_EXTRA_SIGMA_PX: f32 = 0.05;

/// The blur to ask the effect graph for so that the glass ends up at `target_sigma_px` after
/// DWM's own blur of [`HOST_BLUR_SIGMA_PX`]: `sqrt(σ² − 29.5²)`, 0 at or below the floor. NaN and
/// negative targets count as 0.
pub fn extra_blur_sigma(target_sigma_px: f32) -> f32 {
    if target_sigma_px.is_nan() || target_sigma_px <= HOST_BLUR_SIGMA_PX {
        return 0.0;
    }
    (target_sigma_px * target_sigma_px - HOST_BLUR_SIGMA_PX * HOST_BLUR_SIGMA_PX).sqrt()
}

/// The veil: `mix(B, base + slope * luma(B), amount)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Veil {
    /// How much of the veil colour replaces the backdrop, 0..1.
    pub amount: f32,
    /// Veil colour at luma 0, straight RGB.
    pub base: [f32; 3],
    /// How much the veil follows the backdrop's luma.
    pub slope: f32,
}

/// The 5x4 colour matrix of D2D1's colour matrix effect, row-major `[f32; 20]`: rows 0 to 3 are
/// the input channels r, g, b, a and row 4 is the offset; columns are the output channels.
///
/// Saturate (`s` = 1 unchanged, 0 grey), then veil:
/// `out_c = (1 − a) (s B_c + (1 − s) luma(B)) + a (slope luma(B) + base_c)`.
/// Alpha passes through.
pub fn color_matrix(saturation: f32, veil: Veil) -> [f32; 20] {
    let s = if saturation.is_nan() {
        1.0
    } else {
        saturation.clamp(0.0, MAX_SATURATION)
    };
    let a = unit(veil.amount);
    // Coefficient every colour channel gets from luma(B): the grey of the saturation and the
    // veil's slope. Saturation keeps luma, so the veil's luma is the backdrop's.
    let luma_gain = (1.0 - a) * (1.0 - s) + a * veil.slope;
    let mut m = [0.0f32; 20];
    for input in 0..3 {
        for output in 0..3 {
            let own = if input == output { (1.0 - a) * s } else { 0.0 };
            m[input * 4 + output] = own + luma_gain * LUMA[input];
        }
    }
    m[3 * 4 + 3] = 1.0;
    for c in 0..3 {
        m[4 * 4 + c] = a * veil.base[c];
    }
    m
}

/// The identity matrix: a graph with it needs no colour matrix node.
fn is_identity(m: &[f32; 20]) -> bool {
    let mut id = [0.0f32; 20];
    for i in 0..4 {
        id[i * 4 + i] = 1.0;
    }
    m.iter().zip(&id).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// The opaque colour of the "transparency effects off" fallback: the veil over a grey backdrop
/// of luma 0.10 (`scheme` 0, dark) to 0.35 (`scheme` 1, light), `alpha` 1.
///
/// The luma of this colour is `Resolved::overlay_body`, the body the overlay's hairlines are
/// matched at, so the overlay still fits.
pub fn fallback_tint(scheme: f32, veil: Veil) -> [f32; 4] {
    let grey = lerp(TYPICAL_LUMA_DARK, TYPICAL_LUMA_LIGHT, unit(scheme));
    let a = unit(veil.amount);
    let c = |ch: usize| lerp(grey, (veil.base[ch] + veil.slope * grey).clamp(0.0, 1.0), a);
    [c(0), c(1), c(2), 1.0]
}

/// Which effect nodes the glass brush needs, in order from the backdrop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectGraph {
    /// Gaussian blur of this sigma first; `None` below the floor.
    pub blur_sigma_px: Option<f32>,
    /// Then this colour matrix; `None` when it would change nothing.
    pub matrix: Option<[f32; 20]>,
}

impl EffectGraph {
    /// No node at all: the host backdrop brush as it is.
    pub fn is_plain(&self) -> bool {
        self.blur_sigma_px.is_none() && self.matrix.is_none()
    }
}

/// Everything the glass sprite needs from a [`GlassParams`] in option B.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassLook {
    /// Blur added to DWM's, px (see [`extra_blur_sigma`]).
    pub extra_sigma_px: f32,
    /// Saturation, 1 = unchanged.
    pub saturation: f32,
    /// The veil of the scheme and Appearance.
    pub veil: Veil,
    /// Opacity of the whole sprite, 0..1 (`GlassParams::opacity`).
    pub opacity: f32,
    /// Opaque colour for "transparency effects off".
    pub fallback: [f32; 4],
}

impl GlassLook {
    /// The look of `params` in option B: the blur sigma, veil and saturation Appearance, `scheme`
    /// and `veil_scale` ask for. The overlay flag is ignored (it exists to skip the blur, which
    /// this mapping needs).
    pub fn from_params(params: &GlassParams) -> Self {
        let mut full = params.clone();
        full.overlay = false;
        let r = full.resolve();
        let veil = Veil {
            amount: r.veil_amount,
            base: r.veil_base_rgb,
            slope: r.veil_slope,
        };
        Self {
            extra_sigma_px: extra_blur_sigma(r.sigma_px),
            saturation: full.saturation,
            veil,
            opacity: unit(full.opacity),
            fallback: fallback_tint(full.scheme, veil),
        }
    }

    /// The effect nodes this look needs.
    pub fn graph(&self) -> EffectGraph {
        let matrix = color_matrix(self.saturation, self.veil);
        EffectGraph {
            blur_sigma_px: (self.extra_sigma_px >= MIN_EXTRA_SIGMA_PX)
                .then_some(self.extra_sigma_px),
            matrix: (!is_identity(&matrix)).then_some(matrix),
        }
    }
}

fn unit(x: f32) -> f32 {
    if x.is_nan() {
        0.0
    } else {
        x.clamp(0.0, 1.0)
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests;
