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
        blur: glass.blur,
        refraction: glass.refraction,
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
mod tests;
