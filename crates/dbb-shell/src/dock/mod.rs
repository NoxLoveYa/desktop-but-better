//! The dock: one for the whole desktop, floating and centred on one monitor, 6 px above the bottom edge
//! (`docs/visual-design.md` Overall, `docs/shell-design.md` 6.1). Geometry only in W4a; icons, magnification and
//! input are W6/W7a, the glass is W4b.
//!
//! The reserved strip is `height_px + bottom_gap_px` thick (79 + 6 = 85). The window is the glass plus a film margin
//! on three sides; below the glass it reaches at most the bottom of the strip (a window must not spill onto the
//! monitor below). W7a adds the magnification headroom above.

pub mod placement;

use crate::bar::{scale, Piece, Rect};
use dbb_config::Dock;

/// Film and shadow margin around the glass (shell-design 4.1: about 9 px).
pub const FILM: i32 = 9;
/// Icon slots the placeholder glass is sized for until the model exists (W6a).
pub const PLACEHOLDER_SLOTS: i32 = 6;

/// Thickness of the reserved strip in device pixels.
pub fn strip_thickness(d: &Dock, dpi: u32) -> i32 {
    scale((d.height_px + d.bottom_gap_px) as i32, dpi)
}

/// Sizes of the dock window at one scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub glass_w: i32,
    pub glass_h: i32,
    pub radius: i32,
    pub bottom_gap: i32,
    pub margin: i32,
}

/// `slots` icons wide: `2 * padding + slots * icon + (slots - 1) * gap`, every part scaled on its own.
pub fn metrics(d: &Dock, dpi: u32, slots: i32) -> Metrics {
    let slots = slots.max(1);
    let glass_w = 2 * scale(d.padding_px as i32, dpi) + slots * scale(d.icon_px as i32, dpi) + (slots - 1) * scale(d.gap_px as i32, dpi);
    let glass_h = scale(d.height_px as i32, dpi);
    Metrics {
        glass_w,
        glass_h,
        radius: (glass_h * 3 + 4) / 8,
        bottom_gap: scale(d.bottom_gap_px as i32, dpi),
        margin: scale(FILM, dpi),
    }
}

/// The dock window for a reserved `strip` (full monitor width, `strip_thickness` tall): centred, the glass
/// `bottom_gap` above the strip's bottom edge.
pub fn window_rect(strip: Rect, m: &Metrics) -> Rect {
    let w = m.glass_w + 2 * m.margin;
    let left = strip.left + (strip.width() - w) / 2;
    let below = m.margin.min(m.bottom_gap);
    let bottom = strip.bottom - m.bottom_gap + below;
    Rect { left, top: bottom - below - m.glass_h - m.margin, right: left + w, bottom }
}

/// The glass of the dock in window pixels.
pub fn piece(m: &Metrics) -> Piece {
    Piece {
        rect: Rect { left: m.margin, top: m.margin, right: m.margin + m.glass_w, bottom: m.margin + m.glass_h },
        radius: m.radius,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dock() -> Dock {
        Dock::default()
    }

    #[test]
    fn the_strip_is_the_glass_plus_the_gap() {
        assert_eq!(strip_thickness(&dock(), 96), 85);
        assert_eq!(strip_thickness(&dock(), 144), 128); // 127.5
    }

    #[test]
    fn the_glass_is_sized_by_padding_icons_and_gaps() {
        let m = metrics(&dock(), 96, 6);
        assert_eq!(m.glass_w, 2 * 12 + 6 * 56 + 5 * 8);
        assert_eq!((m.glass_h, m.bottom_gap, m.margin), (79, 6, 9));
    }

    #[test]
    fn the_window_is_centred_and_ends_at_the_strip_bottom() {
        let m = metrics(&dock(), 96, 6);
        let strip = Rect { left: -2560, top: 1307, right: 0, bottom: 1392 };
        let w = window_rect(strip, &m);
        assert_eq!(w.bottom, 1392, "the film below the glass stops at the strip");
        assert_eq!(w.left + w.right, -2560, "centred on the monitor");
        assert_eq!(w.width(), m.glass_w + 18);
        // The glass sits 6 px above the strip's bottom edge.
        let g = piece(&m);
        assert_eq!(w.top + g.rect.bottom, 1392 - 6);
    }

    #[test]
    fn a_large_bottom_gap_keeps_the_film_inside_the_gap() {
        let d = Dock { bottom_gap_px: 20, ..dock() };
        let m = metrics(&d, 96, 6);
        let strip = Rect { left: 0, top: 1300, right: 2560, bottom: 1440 };
        let w = window_rect(strip, &m);
        assert_eq!(w.bottom, 1440 - 20 + 9);
        assert_eq!(w.height(), m.glass_h + 18);
    }
}
