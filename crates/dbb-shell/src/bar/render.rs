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
        WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        },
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
        Self {
            dark_theme: false,
            advanced_effects: true,
            high_contrast: None,
            energy_saver: false,
        }
    }
}

impl Env {
    /// The system as it is now. `snapshot` is `SystemWatch::snapshot`; `None` (no watch could start) counts as the
    /// defaults: light theme, effects on. `energy_saver` is the value the power notification carried
    /// (`refraction_triggers::energy_saver_of`) when the app has heard one; without it the status is asked.
    pub fn read(snapshot: Option<SystemSnapshot>, energy_saver: Option<bool>) -> Self {
        let s = snapshot.unwrap_or(SystemSnapshot {
            advanced_effects: true,
            animations: true,
            dark_theme: false,
        });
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
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `hc` is a live local of the size passed in `cbSize`, which is what this query reads and writes.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&mut hc as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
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
    Look {
        opacity: look.opacity * background_opacity.min(100) as f32 / 100.0,
        ..look
    }
}

/// The look of menus and popovers: the dock's look (`look`, the bars' own from the settings), so that the same
/// `glass.*` settings give the same glass everywhere (`base_params` is the one mapping to the glass parameters). The one
/// difference is the scheme under `glass.scheme = auto`: in refraction the dock's scheme follows the luma of the backdrop
/// under it, not the Windows theme, and a popup in option B (which cannot read its backdrop) takes the scheme the dock is
/// showing at that moment instead of the theme's, so it is not a light grey frost over a dock that went dark. The dock's
/// scheme is rounded to 0 or 1 (a popup opened in the middle of a cross-fade would be half grey, and the app would draw
/// it again at every 16 ms step): the popup changes once, when the fade passes the middle. A popup that refracts
/// (`glass.mode = refraction`) uses this scheme only until its first source frame (the start of its cross-fade, so the
/// hand-over does not jump): then its own window measures the backdrop under it and the scheme follows that.
pub fn popup_look(look: Look, dock: Option<&Look>) -> Look {
    match dock {
        Some(dock) if look.scheme_auto && look.paint == Paint::Glass => Look {
            scheme: if dock.scheme < 0.5 { 0.0 } else { 1.0 },
            ..look
        },
        _ => look,
    }
}

/// A piece as the float rectangle the glass window takes.
pub fn piece_rect(p: &Piece) -> RectF {
    RectF {
        x: p.rect.left as f32,
        y: p.rect.top as f32,
        w: p.rect.width() as f32,
        h: p.rect.height() as f32,
    }
}

/// Sets the glass pieces of a bar window (the islands, or the dock) and drops the ones past the end. The window
/// draws them at its next `draw`.
pub fn set_pieces(window: &mut GlassWindow, pieces: &[Piece]) {
    for (i, p) in pieces.iter().enumerate() {
        window.set_glass(i, piece_rect(p), p.radius as f32);
    }
    window.truncate_glass(pieces.len());
}

/// The pieces of a top bar: the flat full-width strip (piece 0, when there is one) and then the plates behind single
/// elements, which are normal glass. Which piece is flat is set on every call, so a piece that changes its role (the
/// strip goes, the first plate becomes piece 0) never keeps the old one.
pub fn set_top_bar_pieces(window: &mut GlassWindow, strip: Option<Piece>, plates: &[Piece]) {
    let all: Vec<Piece> = strip.into_iter().chain(plates.iter().copied()).collect();
    set_pieces(window, &all);
    for i in 0..all.len() {
        window.set_glass_flat(i, i == 0 && strip.is_some());
        // Every top-bar piece blurs the plain backdrop, never the strip or a neighbour drawn before it: no dependent
        // glass, no extra passes (the dock and popups keep the default).
        window.set_glass_reads_backdrop(i, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::Rect;

    fn glass(scheme: Scheme) -> Glass {
        Glass {
            scheme,
            ..Glass::default()
        }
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
        let g = Glass {
            appearance: 0.25,
            opacity: 0.8,
            edge_dark: 0.3,
            ..glass(Scheme::Dark)
        };
        let l = look(&g, &Env::default());
        assert_eq!(
            (l.appearance, l.opacity, l.edge_dark, l.scheme, l.paint),
            (0.25, 0.8, 0.3, 0.0, Paint::Glass)
        );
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
        assert!(!Env {
            advanced_effects: false,
            ..Env::default()
        }
        .refraction_ok());
        assert!(!Env {
            high_contrast: Some([0.0; 3]),
            ..Env::default()
        }
        .refraction_ok());
        assert!(!Env {
            energy_saver: true,
            ..Env::default()
        }
        .refraction_ok());
        // Option B does not change with energy saver: only the transparency and high contrast pick its paint.
        assert_eq!(
            look(
                &glass(Scheme::Auto),
                &Env {
                    energy_saver: true,
                    ..Env::default()
                }
            )
            .paint,
            Paint::Glass
        );
    }

    #[test]
    fn transparency_off_is_a_tint_and_high_contrast_beats_it() {
        let g = glass(Scheme::Auto);
        let off = Env {
            advanced_effects: false,
            ..Env::default()
        };
        assert_eq!(look(&g, &off).paint, Paint::Tint);
        let hc = Env {
            high_contrast: Some([1.0, 1.0, 1.0]),
            ..off
        };
        assert_eq!(look(&g, &hc).paint, Paint::HighContrast([1.0, 1.0, 1.0]));
        assert_eq!(
            look(
                &g,
                &Env {
                    high_contrast: Some([0.0; 3]),
                    ..Env::default()
                }
            )
            .paint,
            Paint::HighContrast([0.0; 3])
        );
    }

    #[test]
    fn the_top_bar_opacity_is_a_percent_of_the_glass_opacity() {
        let l = look(
            &Glass {
                opacity: 0.8,
                ..glass(Scheme::Dark)
            },
            &Env::default(),
        );
        assert_eq!(top_bar_look(l, 100), l, "100 % is the dock's look");
        assert!((top_bar_look(l, 50).opacity - 0.4).abs() < 1e-6);
        assert_eq!(top_bar_look(l, 0).opacity, 0.0);
        assert_eq!(top_bar_look(l, 500), l, "a value past 100 counts as 100");
        let faded = top_bar_look(l, 25);
        assert_eq!(
            (
                faded.scheme,
                faded.appearance,
                faded.paint,
                faded.scheme_auto
            ),
            (l.scheme, l.appearance, l.paint, l.scheme_auto)
        );
    }

    /// The dock, a menu and a popover are made from the same settings: the same `Look`, so the same glass parameters and
    /// sprite for a piece of the same size.
    #[test]
    fn the_dock_a_menu_and_a_popover_have_the_same_glass_for_the_same_settings() {
        use crate::glass_window::look::{base_params, sprite_look};
        for scheme in [Scheme::Light, Scheme::Dark, Scheme::Auto] {
            let g = Glass {
                appearance: 0.7,
                opacity: 0.85,
                edge_dark: 0.4,
                ..glass(scheme)
            };
            let dock = look(&g, &Env::default());
            let popup = popup_look(dock, Some(&dock));
            assert_eq!(popup, dock, "{scheme:?}");
            let size = [300.0, 200.0];
            assert_eq!(
                sprite_look(&popup, size, 14.0, 96),
                sprite_look(&dock, size, 14.0, 96)
            );
            assert_eq!(
                format!("{:?}", base_params(&popup, size, 14.0, 96)),
                format!("{:?}", base_params(&dock, size, 14.0, 96))
            );
        }
    }

    #[test]
    fn under_auto_a_popup_takes_the_scheme_the_dock_shows_and_nothing_else() {
        let l = look(
            &glass(Scheme::Auto),
            &Env {
                dark_theme: false,
                ..Env::default()
            },
        );
        assert_eq!(l.scheme, 1.0, "the Windows theme is light");
        // Refraction chose dark from the backdrop under the dock.
        let dock = Look { scheme: 0.0, ..l };
        let popup = popup_look(l, Some(&dock));
        assert_eq!(popup.scheme, 0.0);
        assert_eq!(
            Look {
                scheme: l.scheme,
                ..popup
            },
            l,
            "only the scheme differs"
        );
        // No dock: the theme's scheme.
        assert_eq!(popup_look(l, None), l);
        // A dock in the middle of a cross-fade: the popup is never a half grey, it takes the nearer end.
        assert_eq!(popup_look(l, Some(&Look { scheme: 0.3, ..l })).scheme, 0.0);
        assert_eq!(popup_look(l, Some(&Look { scheme: 0.7, ..l })).scheme, 1.0);
        assert_eq!(popup_look(l, Some(&Look { scheme: 0.5, ..l })).scheme, 1.0);
        // A fixed scheme is not touched, nor is a tint or high contrast.
        let fixed = look(&glass(Scheme::Light), &Env::default());
        assert_eq!(popup_look(fixed, Some(&dock)), fixed);
        let tint = look(
            &glass(Scheme::Auto),
            &Env {
                advanced_effects: false,
                ..Env::default()
            },
        );
        assert_eq!(popup_look(tint, Some(&dock)), tint);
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
        let p = Piece {
            rect: Rect {
                left: 6,
                top: 5,
                right: 226,
                bottom: 37,
            },
            radius: 16,
        };
        assert_eq!(
            piece_rect(&p),
            RectF {
                x: 6.0,
                y: 5.0,
                w: 220.0,
                h: 32.0
            }
        );
    }
}
