//! The top bar: one per monitor, three floating islands in one window (`docs/visual-design.md` Overall).
//!
//! * `mod.rs`: the geometry of the strip, the window and the islands (W4a).
//! * `compose`: what the islands hold and how wide they are, as pure layout from text metrics (W7b).
//! * `bars`: the state of every top bar (front app, clock, hover) and what it draws and does; the app forwards its
//!   messages here.
//! * `input`: the mouse (hover, press, click) of the input windows; `system`: Start and the notification centre;
//!   `menus`: the menu requests (W14 fills them); `names`: app display names; `style`: colours.
//!
//! At 100 %: reserved strip `top_bar.height_px` (37), islands 32 px tall with 5 px above and 6 px at the sides,
//! corner radius 16, a 4 px film margin below the strip that is visible but click-through (shell-design 4.1).

mod bars;
pub mod compose;
mod input;
pub mod menus;
mod names;
mod style;
mod system;

pub use bars::{owns_message, TopBars, WM_APP_CLOCK};

use crate::bar::{scale, Piece, Rect};

pub const TOP_INSET: i32 = 5;
pub const SIDE_INSET: i32 = 6;
pub const RADIUS: i32 = 16;
/// Film and shadow margin below the strip.
pub const FILM: i32 = 4;

/// Thickness of the reserved strip in device pixels.
pub fn strip_thickness(height_px: u32, dpi: u32) -> i32 {
    scale(height_px as i32, dpi)
}

/// The bar window for a reserved `strip`: the strip plus the film margin below it.
pub fn window_rect(strip: Rect, dpi: u32) -> Rect {
    Rect { bottom: strip.bottom + scale(FILM, dpi), ..strip }
}

/// The islands inside a window `window_w` wide with a reserved strip `strip_h` tall, in window pixels, for island
/// widths in device pixels: left island at the left inset, centre island centred, right island at the right inset (only
/// when it has content, `Some`). The islands fill the strip below the top inset, so inset plus height is exactly the
/// strip at every scale.
pub fn islands_px(window_w: i32, strip_h: i32, dpi: u32, left: i32, centre: i32, right: Option<i32>) -> Vec<Piece> {
    let top = scale(TOP_INSET, dpi).min(strip_h);
    let h = strip_h - top;
    let side = scale(SIDE_INSET, dpi);
    let radius = scale(RADIUS, dpi).min(h / 2);
    let piece = |at: i32, w: i32| Piece { rect: Rect { left: at, top, right: at + w, bottom: top + h }, radius };
    let mut out = vec![piece(side, left), piece((window_w - centre) / 2, centre)];
    if let Some(r) = right {
        out.push(piece(window_w - side - r, r));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_100_percent_the_islands_are_32_tall_5_down_6_in_radius_16() {
        let v = islands_px(1920, strip_thickness(37, 96), 96, 220, 180, Some(120));
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].rect, Rect { left: 6, top: 5, right: 226, bottom: 37 });
        assert_eq!(v[1].rect, Rect { left: 870, top: 5, right: 1050, bottom: 37 });
        assert_eq!(v[2].rect, Rect { left: 1794, top: 5, right: 1914, bottom: 37 });
        assert!(v.iter().all(|p| p.radius == 16 && p.rect.height() == 32));
    }

    #[test]
    fn the_empty_right_island_is_not_drawn() {
        assert_eq!(islands_px(1920, 37, 96, 220, 180, None).len(), 2);
    }

    #[test]
    fn inset_plus_island_is_the_strip_at_every_scale() {
        for dpi in [96, 120, 144, 168, 192, 240] {
            let strip = strip_thickness(37, dpi);
            for p in islands_px(2560, strip, dpi, scale(220, dpi), scale(180, dpi), None) {
                assert_eq!(p.rect.bottom, strip, "dpi {dpi}");
                assert!(p.rect.top > 0 && p.radius <= p.rect.height() / 2);
            }
        }
    }

    #[test]
    fn a_taller_bar_setting_grows_the_islands_not_the_inset() {
        let v = islands_px(1920, 48, 96, 220, 180, None);
        assert_eq!((v[0].rect.top, v[0].rect.height()), (5, 43));
    }

    #[test]
    fn the_window_is_the_strip_plus_the_film_below() {
        let strip = Rect { left: -2560, top: 0, right: 0, bottom: 37 };
        assert_eq!(window_rect(strip, 96), Rect { left: -2560, top: 0, right: 0, bottom: 41 });
        assert_eq!(window_rect(Rect { bottom: 56, ..strip }, 144).bottom, 62);
    }
}
