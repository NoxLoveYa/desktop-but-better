//! The top bar: one per monitor, three floating islands in one window (`docs/visual-design.md` Overall).
//! Geometry only in W4a; the content (names, clock, status items) is W7b, the glass is W4b.
//!
//! At 100 %: reserved strip `top_bar.height_px` (37), islands 32 px tall with 5 px above and 6 px at the sides,
//! corner radius 16, a 4 px film margin below the strip that is visible but click-through (shell-design 4.1).

use dbb_config::TopBar;

use crate::appbar::Placed;
use crate::bar::{scale, window::BarWindow, Piece, Rect};
use crate::monitors::MonitorDesc;

pub const TOP_INSET: i32 = 5;
pub const SIDE_INSET: i32 = 6;
pub const RADIUS: i32 = 16;
/// Film and shadow margin below the strip.
pub const FILM: i32 = 4;

/// Island widths at 100 %. W7b fills them from the measured content; `right: None` is the empty right island,
/// which is not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widths {
    pub left: i32,
    pub centre: i32,
    pub right: Option<i32>,
}

/// Placeholder widths until W7b measures the content.
pub const PLACEHOLDER: Widths = Widths { left: 220, centre: 180, right: None };

/// Thickness of the reserved strip in device pixels.
pub fn strip_thickness(height_px: u32, dpi: u32) -> i32 {
    scale(height_px as i32, dpi)
}

/// The bar window for a reserved `strip`: the strip plus the film margin below it.
pub fn window_rect(strip: Rect, dpi: u32) -> Rect {
    Rect { bottom: strip.bottom + scale(FILM, dpi), ..strip }
}

/// The islands inside a window `window_w` wide with a reserved strip `strip_h` tall, in window pixels: left island at
/// the left inset, centre island centred, right island at the right inset (only when it has content). The islands
/// fill the strip below the top inset, so inset plus height is exactly the strip at every scale.
pub fn islands(window_w: i32, strip_h: i32, dpi: u32, widths: Widths) -> Vec<Piece> {
    let top = scale(TOP_INSET, dpi).min(strip_h);
    let h = strip_h - top;
    let side = scale(SIDE_INSET, dpi);
    let radius = scale(RADIUS, dpi).min(h / 2);
    let piece = |left: i32, w: i32| Piece { rect: Rect { left, top, right: left + w, bottom: top + h }, radius };
    let (l, c) = (scale(widths.left, dpi), scale(widths.centre, dpi));
    let mut out = vec![piece(side, l), piece((window_w - c) / 2, c)];
    if let Some(r) = widths.right {
        let r = scale(r, dpi);
        out.push(piece(window_w - side - r, r));
    }
    out
}

/// Reserves the strip on `monitor` and puts the bar window and its islands in it. Returns what the reservation did,
/// so the caller can tell the guard and retry after a hung explorer.
pub fn layout(bar: &mut BarWindow, monitor: &MonitorDesc, settings: &TopBar) -> Placed {
    let thickness = strip_thickness(settings.height_px, monitor.dpi);
    let placed = crate::bar::reserve(bar, monitor.rect, thickness, true);
    if let Placed::Strip { rect: strip, .. } = placed {
        let window = window_rect(strip, monitor.dpi);
        let pieces = islands(window.width(), thickness, monitor.dpi, PLACEHOLDER);
        if let Err(e) = bar.place(window, &pieces) {
            log::warn!("top bar on {}: {e}", monitor.device);
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_100_percent_the_islands_are_32_tall_5_down_6_in_radius_16() {
        let v = islands(1920, strip_thickness(37, 96), 96, Widths { right: Some(120), ..PLACEHOLDER });
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].rect, Rect { left: 6, top: 5, right: 226, bottom: 37 });
        assert_eq!(v[1].rect, Rect { left: 870, top: 5, right: 1050, bottom: 37 });
        assert_eq!(v[2].rect, Rect { left: 1794, top: 5, right: 1914, bottom: 37 });
        assert!(v.iter().all(|p| p.radius == 16 && p.rect.height() == 32));
    }

    #[test]
    fn the_empty_right_island_is_not_drawn() {
        assert_eq!(islands(1920, 37, 96, PLACEHOLDER).len(), 2);
    }

    #[test]
    fn inset_plus_island_is_the_strip_at_every_scale() {
        for dpi in [96, 120, 144, 168, 192, 240] {
            let strip = strip_thickness(37, dpi);
            for p in islands(2560, strip, dpi, PLACEHOLDER) {
                assert_eq!(p.rect.bottom, strip, "dpi {dpi}");
                assert!(p.rect.top > 0 && p.radius <= p.rect.height() / 2);
            }
        }
    }

    #[test]
    fn a_taller_bar_setting_grows_the_islands_not_the_inset() {
        let v = islands(1920, 48, 96, PLACEHOLDER);
        assert_eq!((v[0].rect.top, v[0].rect.height()), (5, 43));
    }

    #[test]
    fn the_window_is_the_strip_plus_the_film_below() {
        let strip = Rect { left: -2560, top: 0, right: 0, bottom: 37 };
        assert_eq!(window_rect(strip, 96), Rect { left: -2560, top: 0, right: 0, bottom: 41 });
        assert_eq!(window_rect(Rect { bottom: 56, ..strip }, 144).bottom, 62);
    }
}
