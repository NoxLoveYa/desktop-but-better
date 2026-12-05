//! What the bars draw (docs/shell-design.md 5.2, option B): the look of the glass from `settings.json` and from the
//! Windows environment, and the glass pieces of a bar handed to its `GlassWindow`. The pieces are `bar::Piece`s, the
//! look is `glass_window::Look`; the sprites and the overlay are made by the window.
//!
//! The host backdrop cannot be read back, so the scheme `auto` follows the Windows app theme here (the luma rule of
//! `dbb_glass::scheme` needs a backdrop; it comes with refraction in M2).

use dbb_config::{Glass, Scheme};
use dbb_glass::RectF;
use dbb_win::comp::SystemSnapshot;
use windows::Win32::{
    Graphics::Gdi::{GetSysColor, COLOR_WINDOW},
    System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS},
    },
};

use super::Piece;
use crate::glass_window::{GlassWindow, Look, Paint};

/// The facts about the system that change how the glass looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
    /// The app theme is dark (`UISettings`).
    pub dark_theme: bool,
    /// "Transparency effects" are on. Off: the glass is an opaque tint.
    pub advanced_effects: bool,
    /// High contrast is on: the colour of `COLOR_WINDOW` (straight RGB).
    pub high_contrast: Option<[f32; 3]>,
    /// Energy saver is on. Option B is unchanged by it; refraction is off while it is on (docs/shell-design.md 5.2).
    pub energy_saver: bool,
}

impl Default for Env {
    fn default() -> Self {
        Self { dark_theme: false, advanced_effects: true, high_contrast: None, energy_saver: false }
    }
}

impl Env {
    /// The system as it is now. `snapshot` is `SystemWatch::snapshot`; `None` (no watch could start) counts as the
    /// defaults: light theme, effects on. `energy_saver` is the value the power notification carried
    /// (`refraction_triggers::energy_saver_of`) when the app has heard one; without it the status is asked.
    pub fn read(snapshot: Option<SystemSnapshot>, energy_saver: Option<bool>) -> Self {
        let s = snapshot.unwrap_or(SystemSnapshot { advanced_effects: true, animations: true, dark_theme: false });
        Self {
            dark_theme: s.dark_theme,
            advanced_effects: s.advanced_effects,
            high_contrast: high_contrast_colour(),
            energy_saver: energy_saver.unwrap_or_else(energy_saver_on),
        }
    }

    /// Refraction may run: transparency effects on, no high contrast, no energy saver.
    pub fn refraction_ok(&self) -> bool {
        self.advanced_effects && self.high_contrast.is_none() && !self.energy_saver
    }
}

/// Energy saver (battery saver) is on: `SYSTEM_POWER_STATUS::SystemStatusFlag` is 1.
fn energy_saver_on() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a live local the call writes into.
    unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.SystemStatusFlag == 1
}

/// `COLOR_WINDOW` when high contrast is on (`SPI_GETHIGHCONTRAST`), else `None`.
fn high_contrast_colour() -> Option<[f32; 3]> {
    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    // SAFETY: `hc` is a live local of the size passed in `cbSize`, which is what this query reads and writes.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some((&mut hc as *mut HIGHCONTRASTW).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    if ok.is_err() || hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 == 0 {
        return None;
    }
    // SAFETY: a plain call.
    Some(colorref_rgb(unsafe { GetSysColor(COLOR_WINDOW) }))
}

/// A `COLORREF` (0x00BBGGRR) as straight RGB, 0..1.
pub fn colorref_rgb(c: u32) -> [f32; 3] {
    [c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF].map(|v| v as f32 / 255.0)
}

/// 0 dark .. 1 light, from `glass.scheme` and the Windows app theme.
pub fn scheme_value(scheme: Scheme, dark_theme: bool) -> f32 {
    match scheme {
        Scheme::Light => 1.0,
        Scheme::Dark => 0.0,
        Scheme::Auto => {
            if dark_theme {
                0.0
            } else {
                1.0
            }
        }
    }
}

/// The look the bars get from the `glass.*` settings and the system. High contrast beats "transparency off", which
/// beats the glass.
pub fn look(glass: &Glass, env: &Env) -> Look {
    let paint = match env.high_contrast {
        Some(rgb) => Paint::HighContrast(rgb),
        None if !env.advanced_effects => Paint::Tint,
        None => Paint::Glass,
    };
    Look {
        appearance: glass.appearance,
        scheme: scheme_value(glass.scheme, env.dark_theme),
        opacity: glass.opacity,
        edge_dark: glass.edge_dark,
        paint,
        scheme_auto: glass.scheme == Scheme::Auto,
    }
}

/// The look of a top bar: the bars' look with the opacity of `top_bar.background_opacity` (percent) on top of
/// `glass.opacity`, so 0 % shows no glass and 100 % is the glass the dock has. Without a background the opacity is
/// not used (no piece), and the look is the bars' own.
pub fn top_bar_look(look: Look, background_opacity: u32) -> Look {
    Look { opacity: look.opacity * background_opacity.min(100) as f32 / 100.0, ..look }
}

/// A piece as the float rectangle the glass window takes.
pub fn piece_rect(p: &Piece) -> RectF {
    RectF { x: p.rect.left as f32, y: p.rect.top as f32, w: p.rect.width() as f32, h: p.rect.height() as f32 }
}

/// Sets the glass pieces of a bar window (the islands, or the dock) and drops the ones past the end. The window
/// draws them at its next `draw`.
pub fn set_pieces(window: &mut GlassWindow, pieces: &[Piece]) {
    for (i, p) in pieces.iter().enumerate() {
        window.set_glass(i, piece_rect(p), p.radius as f32);
    }
    window.truncate_glass(pieces.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::Rect;

    fn glass(scheme: Scheme) -> Glass {
        Glass { scheme, ..Glass::default() }
    }

    #[test]
    fn auto_follows_the_windows_theme_and_the_overrides_do_not() {
        assert_eq!(scheme_value(Scheme::Auto, true), 0.0);
        assert_eq!(scheme_value(Scheme::Auto, false), 1.0);
        assert_eq!(scheme_value(Scheme::Light, true), 1.0);
        assert_eq!(scheme_value(Scheme::Dark, false), 0.0);
    }

    #[test]
    fn the_look_carries_the_settings() {
        let g = Glass { appearance: 0.25, opacity: 0.8, edge_dark: 0.3, ..glass(Scheme::Dark) };
        let l = look(&g, &Env::default());
        assert_eq!((l.appearance, l.opacity, l.edge_dark, l.scheme, l.paint), (0.25, 0.8, 0.3, 0.0, Paint::Glass));
    }

    #[test]
    fn only_the_auto_scheme_follows_the_backdrop_in_refraction() {
        let env = Env::default();
        assert!(look(&glass(Scheme::Auto), &env).scheme_auto);
        assert!(!look(&glass(Scheme::Light), &env).scheme_auto);
        assert!(!look(&glass(Scheme::Dark), &env).scheme_auto);
    }

    #[test]
    fn refraction_needs_transparency_no_high_contrast_and_no_energy_saver() {
        assert!(Env::default().refraction_ok());
        assert!(!Env { advanced_effects: false, ..Env::default() }.refraction_ok());
        assert!(!Env { high_contrast: Some([0.0; 3]), ..Env::default() }.refraction_ok());
        assert!(!Env { energy_saver: true, ..Env::default() }.refraction_ok());
        // Option B does not change with energy saver: only the transparency and high contrast pick its paint.
        assert_eq!(look(&glass(Scheme::Auto), &Env { energy_saver: true, ..Env::default() }).paint, Paint::Glass);
    }

    #[test]
    fn transparency_off_is_a_tint_and_high_contrast_beats_it() {
        let g = glass(Scheme::Auto);
        let off = Env { advanced_effects: false, ..Env::default() };
        assert_eq!(look(&g, &off).paint, Paint::Tint);
        let hc = Env { high_contrast: Some([1.0, 1.0, 1.0]), ..off };
        assert_eq!(look(&g, &hc).paint, Paint::HighContrast([1.0, 1.0, 1.0]));
        assert_eq!(look(&g, &Env { high_contrast: Some([0.0; 3]), ..Env::default() }).paint, Paint::HighContrast([0.0; 3]));
    }

    #[test]
    fn the_top_bar_opacity_is_a_percent_of_the_glass_opacity() {
        let l = look(&Glass { opacity: 0.8, ..glass(Scheme::Dark) }, &Env::default());
        assert_eq!(top_bar_look(l, 100), l, "100 % is the dock's look");
        assert!((top_bar_look(l, 50).opacity - 0.4).abs() < 1e-6);
        assert_eq!(top_bar_look(l, 0).opacity, 0.0);
        assert_eq!(top_bar_look(l, 500), l, "a value past 100 counts as 100");
        let faded = top_bar_look(l, 25);
        assert_eq!((faded.scheme, faded.appearance, faded.paint, faded.scheme_auto), (l.scheme, l.appearance, l.paint, l.scheme_auto));
    }

    #[test]
    fn a_colorref_is_blue_green_red() {
        assert_eq!(colorref_rgb(0x00FF_0000), [0.0, 0.0, 1.0]);
        assert_eq!(colorref_rgb(0x0000_FF00), [0.0, 1.0, 0.0]);
        assert_eq!(colorref_rgb(0x0000_00FF), [1.0, 0.0, 0.0]);
        assert_eq!(colorref_rgb(0x00FF_FFFF), [1.0, 1.0, 1.0]);
    }

    #[test]
    fn a_piece_becomes_its_float_rectangle() {
        let p = Piece { rect: Rect { left: 6, top: 5, right: 226, bottom: 37 }, radius: 16 };
        assert_eq!(piece_rect(&p), RectF { x: 6.0, y: 5.0, w: 220.0, h: 32.0 });
    }
}
