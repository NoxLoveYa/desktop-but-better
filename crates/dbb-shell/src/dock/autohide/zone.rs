//! The reveal zone of an auto-hiding dock (pure, docs/shell-design.md 4): the shape of the trigger window along the
//! bottom edge of the monitor.
//!
//! A hidden dock comes up when the cursor enters a band `dock.reveal_zone_px` tall (logical pixels at the monitor's DPI)
//! across the span the dock covers once it is up, plus [`MARGIN_PX`] on each side. The dock covers that area when it is
//! shown anyway, so the clicks the band takes are taken where the dock appears.
//!
//! The glass of the dock stands `bottom_gap` above the edge, and a taller band reaches into its lower rows. While the dock
//! is on its way or hidden the band is whole (the cursor stays on the trigger while the glass rises under it). Once the
//! dock is settled shown, the band gives the glass back: the glass rows of the widest glass are a hole in the shape, so
//! the dock takes the cursor, its clicks and its hover there. What stays of the band is the gap under the glass and the
//! margins: the cursor under the dock still counts as "on the dock".

use crate::bar::{scale, Rect};

/// How far the band reaches past the glass on each side, in logical pixels.
pub const MARGIN_PX: i32 = 16;

/// Where the trigger window is and what of it takes the mouse (screen pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
    /// The window's rectangle.
    pub bounds: Rect,
    /// A hole in the window (inside `bounds`): the cursor passes to what lies under it.
    pub cutout: Option<Rect>,
}

/// What the zone is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The glass of the dock at rest (not slid, not magnified), screen pixels.
    pub glass: Rect,
    /// The width of the room the glass grows into while magnified (the sprite's bounds), centred on the glass.
    pub widest: i32,
    /// The monitor the dock is on.
    pub monitor: Rect,
    /// The monitor's DPI (not the dock's own scale): the band and its margin are logical pixels of the screen.
    pub dpi: u32,
    /// `dock.reveal_zone_px`.
    pub zone_px: u32,
}

/// The zone of `p`. `settled`: the dock is at rest on the screen; the band then leaves the dock's glass free.
pub fn zone(p: &Place, settled: bool) -> Zone {
    let m = p.monitor;
    let band = scale(p.zone_px.max(1) as i32, p.dpi)
        .max(1)
        .min(m.bottom - m.top);
    let margin = scale(MARGIN_PX, p.dpi);
    let bounds = Rect {
        left: (p.glass.left - margin).max(m.left),
        top: m.bottom - band,
        right: (p.glass.right + margin).min(m.right),
        bottom: m.bottom,
    };
    Zone {
        bounds,
        cutout: settled.then(|| cutout(p, bounds)).flatten(),
    }
}

/// The glass rows of the widest glass inside `bounds`; `None` when the band does not reach them.
fn cutout(p: &Place, bounds: Rect) -> Option<Rect> {
    let left = (p.glass.left + p.glass.right - p.widest).div_euclid(2);
    let hole = Rect {
        left: left.max(bounds.left),
        top: p.glass.top.max(bounds.top),
        right: (left + p.widest).min(bounds.right),
        bottom: p.glass.bottom.min(bounds.bottom),
    };
    (hole.left < hole.right && hole.top < hole.bottom).then_some(hole)
}

#[cfg(test)]
mod tests;
