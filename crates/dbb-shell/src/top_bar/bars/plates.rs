//! The strip's line, the hover plates' quad and the window's placement.

use dbb_glass::Fill;

use super::paint::rect_f;
use super::{Geometry, QUAD_STRIP_LINE, Z_PLATE};
use crate::bar::window::BarWindow;
use crate::bar::Rect;
use crate::glass_window::{GlassWindow, Look, Paint, QuadSpec};
use crate::top_bar::compose::{self, Frame};
use crate::top_bar::style::{self, Ink};

/// The bottom outline of the full-width strip (quad `QUAD_STRIP_LINE`): a hairline in the family opposite to the glass,
/// above the glass and below the content. `None`: no strip, no line. The glass has no edge of its own (it is a flat
/// piece), so this is the one outline the strip has.
pub(super) fn strip_line(glass: &mut GlassWindow, line: Option<(Rect, Ink)>, look: &Look) {
    match line {
        Some((r, ink)) => {
            // The theme's text colour in high contrast (read only then).
            let hc_text = if matches!(look.paint, Paint::HighContrast(_)) {
                let [r, g, b, _] = crate::menu::style::system_hc().text;
                [r, g, b]
            } else {
                [0.0; 3]
            };
            glass.set_quad(
                QUAD_STRIP_LINE,
                QuadSpec {
                    z: Z_PLATE - 1,
                    rect: rect_f(r),
                    radius: 0.0,
                    fill: Fill::Solid(style::strip_line_rgba(look, ink, hc_text)),
                    image: None,
                    opacity: 1.0,
                },
            )
        }
        None => glass.clear_quad(QUAD_STRIP_LINE),
    }
}

/// The hover plate of an item: a pill the height of the plate, stronger while pressed.
pub(super) fn plate_quad(rect: Rect, pressed: bool, ink: Ink) -> QuadSpec {
    QuadSpec {
        z: Z_PLATE,
        rect: rect_f(rect),
        radius: rect.height() as f32 / 2.0,
        fill: Fill::Solid(style::plate_rgba_with(
            ink,
            pressed,
            crate::accent::highlight(),
        )),
        image: None,
        opacity: 1.0,
    }
}

/// The window's geometry: the strip's piece (none at 0 % opacity) and the mouse areas.
pub(super) fn place(bar: &mut BarWindow, g: Geometry, frame: &Frame, background: bool) {
    let areas: Vec<Rect> = frame.areas.iter().map(|a| a.rect).collect();
    let piece = compose::background(background, g.window.width(), g.strip_h);
    if let Err(e) = bar.place_flat(g.window, piece, &areas) {
        log::warn!("top bar on {}: {e}", bar.device);
    }
}
