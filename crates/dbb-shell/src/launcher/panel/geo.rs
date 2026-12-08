//! Where the panel's window is (pure): one rectangle for the whole open, whatever the query (§8.1, §8.2.2 rule 1).

use dbb_launcher::layout::{self, Geometry, RectI};
use dbb_win::backdrop::Rect;

use crate::popup::Plan;

/// The screen rectangle of a layout rectangle.
pub(super) fn rect_of(r: RectI) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// The plan of the panel's one window: the **maximum** glass, and the film around it that the layout's window has room
/// for (the host's windows are the glass grown by one margin on every side; the layout cuts the film at the work area, so
/// the margin is the smallest of its four sides). Built from the work area and DPI alone: every view of one open gives
/// the same plan, so the window is made once and never changes size or place.
pub(super) fn plan_of(geo: &Geometry, dpi: u32) -> Plan {
    let (glass, window) = (geo.max_glass(), geo.window());
    let margin = [
        glass.left - window.left,
        glass.top - window.top,
        window.right - glass.right,
        window.bottom - glass.bottom,
    ]
    .into_iter()
    .min()
    .unwrap_or(0)
    .max(0);
    Plan {
        glass: rect_of(glass),
        radius: layout::scale(layout::RADIUS, dpi),
        margin,
    }
}

#[cfg(test)]
mod tests;
