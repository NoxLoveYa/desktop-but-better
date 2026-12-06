//! The glass strip behind the bar's content and its bottom line.

use crate::bar::{Piece, Rect};

/// The glass strip behind the bar's content (`top_bar.background`): the whole window, edge to edge, square. It is a flat
/// piece (`GlassWindow::set_glass_flat`): the body of the glass with no rim, glow, dark line or shadow, so it needs no
/// room around it; the one line at its bottom is a quad the bar draws itself ([`strip_line`]).
///
/// `None` while `on` is false (see [`background_shown`]): no piece means no glass window resources and no refraction
/// source.
pub fn background(on: bool, window_w: i32, strip_h: i32) -> Option<Piece> {
    on.then(|| Piece {
        rect: Rect {
            left: 0,
            top: 0,
            right: window_w.max(0),
            bottom: strip_h.max(0),
        },
        radius: 0,
    })
}

/// The bottom outline of the strip: a line of one physical pixel along the window's bottom edge, full width, at every
/// scale (a hairline, not a border that grows with the bar).
pub fn strip_line(window_w: i32, strip_h: i32) -> Rect {
    let bottom = strip_h.max(0);
    Rect {
        left: 0,
        top: (bottom - 1).max(0),
        right: window_w.max(0),
        bottom,
    }
}

/// Whether the glass of the bar's pieces exists: the setting `on` and the opacity above 0 %. At 0 % there is nothing to
/// see, and a piece would still cost a sprite (in refraction a source, a blur and readbacks) or, with transparency off
/// or high contrast (opacity forced to 1), a solid band.
pub fn background_shown(background: bool, opacity_pct: u32) -> bool {
    background && opacity_pct > 0
}
