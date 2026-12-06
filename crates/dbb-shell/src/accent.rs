//! The accent colour (`accent.color`, `accent.highlights`; docs/settings-presets.md 1.2): one resolver for the dock's
//! indicators, the calendar's today, the volume slider and, when `accent.highlights` is on, the menu rows and the plates
//! under the top bar's items.
//!
//! [`resolve`] is pure. The result lives on the UI thread ([`set`], read by [`rgb`] and [`highlight`]): every user is on
//! that thread and paints from it, so a change reaches the next paint without a new argument through each painter.
//! `App::sync_accent` sets it and repaints; it runs at start, when `accent.*` changes, and on the colour-change event the
//! shell already listens to (`SystemEvent::ColorValues`), so nothing new wakes at rest.

use std::cell::Cell;

use dbb_config::{Accent, AccentColor};

use crate::top_bar::style::DARK_TEXT;

/// The dbb blue (#3D7BFF): `accent.color = default`, and what the popovers used before the key existed.
pub const DEFAULT: [f32; 3] = [0x3d as f32 / 255.0, 0x7b as f32 / 255.0, 1.0];

/// The ink on an accent whose luma is under this is white, otherwise near-black.
const INK_SWITCH: f32 = 0.6;

/// `accent.color` as straight RGB. `system` is the Windows accent (`SystemWatch::accent`); `None` (it could not be read)
/// gives the default.
pub fn resolve(a: &Accent, system: Option<[u8; 3]>) -> [f32; 3] {
    match a.color {
        AccentColor::Default => DEFAULT,
        AccentColor::System => system.map_or(DEFAULT, to_float),
        AccentColor::Rgb(c) => to_float(c),
    }
}

/// What [`set`] takes for the settings `a`, the Windows accent `system` and high contrast: the colour, and whether the
/// highlights are on. High contrast keeps the system colours, so it has none.
pub fn state(a: &Accent, system: Option<[u8; 3]>, high_contrast: bool) -> ([f32; 3], bool) {
    (resolve(a, system), a.highlights && !high_contrast)
}

fn to_float(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

/// The ink on `accent`: white when its luma is under 0.6, else the near-black of the top bar's dark text (straight RGBA).
pub fn on_accent(accent: [f32; 3]) -> [f32; 4] {
    let luma = 0.2126 * accent[0] + 0.7152 * accent[1] + 0.0722 * accent[2];
    if luma < INK_SWITCH {
        [1.0, 1.0, 1.0, 1.0]
    } else {
        [DARK_TEXT[0], DARK_TEXT[1], DARK_TEXT[2], 1.0]
    }
}

/// The accent as the painters see it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Current {
    rgb: [f32; 3],
    /// `accent.highlights` is on and high contrast is not.
    highlights: bool,
}

thread_local! {
    static CURRENT: Cell<Current> = const { Cell::new(Current { rgb: DEFAULT, highlights: false }) };
}

/// Sets the accent the painters of this thread use (`highlights`: the menu rows and the top bar's plates take it). `true`
/// when it differs from what was set.
pub fn set(rgb: [f32; 3], highlights: bool) -> bool {
    let new = Current { rgb, highlights };
    CURRENT.with(|c| c.replace(new) != new)
}

/// The accent colour now (straight RGB).
pub fn rgb() -> [f32; 3] {
    CURRENT.with(|c| c.get().rgb)
}

/// The accent for the highlights of menus and top bar plates; `None` when `accent.highlights` is off (or high contrast is
/// on: it keeps the system colours).
pub fn highlight() -> Option<[f32; 3]> {
    CURRENT.with(|c| {
        let c = c.get();
        c.highlights.then_some(c.rgb)
    })
}

/// Logs once that `accent.color = system` could not be read.
pub fn warn_unreadable() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        log::warn!("accent.color is system, but the Windows accent colour cannot be read; the default is used");
    }
}

#[cfg(test)]
mod tests;
