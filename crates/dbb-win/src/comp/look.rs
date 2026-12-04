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
mod tests {
    use super::*;

    const LIGHT: Veil = Veil {
        amount: 0.25,
        base: [0.59, 0.59, 0.60],
        slope: 0.53,
    };

    /// Applies a matrix to a straight RGB colour as the colour matrix effect does.
    fn apply(m: &[f32; 20], rgb: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|c| (0..3).map(|r| rgb[r] * m[r * 4 + c]).sum::<f32>() + m[16 + c])
    }

    fn luma(rgb: [f32; 3]) -> f32 {
        (0..3).map(|c| rgb[c] * LUMA[c]).sum()
    }

    #[test]
    fn extra_sigma_adds_in_quadrature_and_stops_at_the_floor() {
        assert_eq!(extra_blur_sigma(0.0), 0.0);
        assert_eq!(extra_blur_sigma(3.0), 0.0);
        assert_eq!(extra_blur_sigma(HOST_BLUR_SIGMA_PX), 0.0);
        assert_eq!(extra_blur_sigma(f32::NAN), 0.0);
        assert_eq!(extra_blur_sigma(-40.0), 0.0);
        // The S1a table: sigma_e 10, 20, 40 gave 31.1, 35.6, 49.7 predicted.
        for e in [3.0f32, 10.0, 20.0, 40.0] {
            let total = (HOST_BLUR_SIGMA_PX * HOST_BLUR_SIGMA_PX + e * e).sqrt();
            assert!((extra_blur_sigma(total) - e).abs() < 1e-3, "{e}");
        }
    }

    #[test]
    fn matrix_is_the_veil_formula() {
        // The S1a check: a 0.25, slope 0.5, base 0.1 over a 40 | 215 step gave 40.9 | 194.0.
        let veil = Veil {
            amount: 0.25,
            base: [0.1; 3],
            slope: 0.5,
        };
        let m = color_matrix(1.0, veil);
        for (grey, expected) in [(40.0 / 255.0, 41.0), (215.0 / 255.0, 194.0)] {
            let out = apply(&m, [grey; 3]);
            assert!(
                (out[0] * 255.0 - expected).abs() < 1.0,
                "{} vs {expected}",
                out[0] * 255.0
            );
        }
        // Colour backdrop: (1 - a) B + a * slope * luma(B) + a * base, per channel.
        let b = [0.8f32, 0.3, 0.1];
        let out = apply(&m, b);
        for c in 0..3 {
            let want = 0.75 * b[c] + 0.25 * 0.5 * luma(b) + 0.25 * 0.1;
            assert!((out[c] - want).abs() < 1e-5, "{c}");
        }
        // Alpha passes through, untouched by the offset row.
        assert_eq!(m[15], 1.0);
        assert_eq!(&m[12..15], &[0.0, 0.0, 0.0]);
        assert_eq!(m[19], 0.0);
    }

    #[test]
    fn saturation_zero_gives_grey_and_one_changes_nothing() {
        let none = Veil {
            amount: 0.0,
            base: [0.0; 3],
            slope: 0.0,
        };
        let grey = apply(&color_matrix(0.0, none), [0.9, 0.2, 0.4]);
        assert!(grey
            .iter()
            .all(|c| (c - luma([0.9, 0.2, 0.4])).abs() < 1e-5));
        let same = apply(&color_matrix(1.0, none), [0.9, 0.2, 0.4]);
        assert!(same
            .iter()
            .zip([0.9, 0.2, 0.4])
            .all(|(a, b)| (a - b).abs() < 1e-6));
        // Saturation keeps luma, so the veil sees the backdrop's luma whatever s is.
        let a = apply(&color_matrix(1.5, LIGHT), [0.5; 3]);
        let b = apply(&color_matrix(0.5, LIGHT), [0.5; 3]);
        assert!(
            a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5),
            "greys stay put"
        );
        // NaN saturation counts as 1.
        assert_eq!(color_matrix(f32::NAN, LIGHT), color_matrix(1.0, LIGHT));
    }

    #[test]
    fn neutral_look_needs_no_nodes() {
        let none = Veil {
            amount: 0.0,
            base: [0.5; 3],
            slope: 0.3,
        };
        let look = GlassLook {
            extra_sigma_px: 0.0,
            saturation: 1.0,
            veil: none,
            opacity: 1.0,
            fallback: [0.0, 0.0, 0.0, 1.0],
        };
        assert!(look.graph().is_plain());
        let veiled = GlassLook {
            veil: LIGHT,
            ..look
        };
        assert_eq!(veiled.graph().blur_sigma_px, None);
        assert!(veiled.graph().matrix.is_some());
        let blurred = GlassLook {
            extra_sigma_px: 12.0,
            ..look
        };
        assert_eq!(blurred.graph().blur_sigma_px, Some(12.0));
        assert_eq!(blurred.graph().matrix, None);
    }

    #[test]
    fn fallback_is_opaque_and_matches_the_overlay_body() {
        for scheme in [0.0f32, 0.3, 1.0] {
            let p = GlassParams {
                scheme,
                ..GlassParams::default()
            };
            let look = GlassLook::from_params(&p);
            assert_eq!(
                look.fallback[3], 1.0,
                "opaque: a lower alpha leaks the sharp desktop"
            );
            assert!(look.fallback[..3].iter().all(|c| (0.0..=1.0).contains(c)));
            let body = p.resolve().overlay_body;
            let l = luma([look.fallback[0], look.fallback[1], look.fallback[2]]);
            assert!((l - body).abs() < 1e-4, "scheme {scheme}: {l} vs {body}");
        }
        // Dark is darker than light.
        let dark = fallback_tint(0.0, LIGHT);
        let light = fallback_tint(1.0, LIGHT);
        assert!(dark[1] < light[1]);
    }

    #[test]
    fn from_params_follows_appearance_scheme_and_overlay() {
        // 160 px glass at appearance 1: sigma 40 px, over the floor: extra sqrt(40^2 - 29.5^2).
        let tinted = GlassParams {
            size_px: [400.0, 160.0],
            appearance: 1.0,
            ..GlassParams::default()
        };
        let look = GlassLook::from_params(&tinted);
        assert!(
            (look.extra_sigma_px - 27.0).abs() < 0.1,
            "{}",
            look.extra_sigma_px
        );
        assert!((look.veil.amount - 0.27).abs() < 1e-5);
        // A dock-sized glass at the default appearance is under the floor: no blur node.
        let dock = GlassParams {
            size_px: [600.0, 79.0],
            ..GlassParams::default()
        };
        assert_eq!(GlassLook::from_params(&dock).extra_sigma_px, 0.0);
        // The overlay flag zeroes the resolved sigma; the look ignores it.
        let overlay = GlassParams {
            overlay: true,
            ..tinted.clone()
        };
        assert_eq!(GlassLook::from_params(&overlay), look);
        // Scheme moves the veil colour.
        let dark = GlassLook::from_params(&GlassParams {
            scheme: 0.0,
            ..tinted.clone()
        });
        assert!(dark.veil.base[0] < look.veil.base[0]);
        // Opacity is clamped.
        let faint = GlassParams {
            opacity: 3.0,
            ..tinted
        };
        assert_eq!(GlassLook::from_params(&faint).opacity, 1.0);
    }
}
