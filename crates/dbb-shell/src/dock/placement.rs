//! Where the dock is: its reservation and window on one monitor, and the move to another one
//! (docs/shell-design.md 4.3, S1b approach A: the bar stays registered and only asks `QUERYPOS` + `SETPOS` on the
//! target monitor, so maximised windows on both monitors resize once, about 25 ms after the call).
//!
//! The slide between monitors (W13) moves only the window, never the reservation: [`slid`] is the window `f` of its way
//! below the monitor's bottom edge, [`clip`] what of it still shows.

use dbb_config::{Dock, DockSpace};

use super::{metrics, piece, strip_thickness, window_rect, Metrics, PLACEHOLDER_SLOTS};
use crate::appbar::Placed;
use crate::bar::window::BarWindow;
use crate::bar::{Piece, Rect};
use crate::monitors::MonitorDesc;
use dbb_win::hit_test::Span;

/// Whether the dock of this mode is an app bar (docs/shell-design.md 4 table): only `reserve`. `overlay` floats over
/// maximised windows and `autohide` is `overlay` plus our own reveal (`ABM_SETAUTOHIDEBAREX` is never called): in both
/// the dock leaves the registration (`ABM_REMOVE`) and floats in the strip it would have had; the top bars stay app bars.
pub fn reserves(space: DockSpace) -> bool {
    space == DockSpace::Reserve
}

/// Reserves the bottom strip on `monitor` (when `dock.space` is `reserve`) and puts the dock window in it, sized for
/// the placeholder glass. The first call registers the bar, later calls only move or resize. The content (W7a) uses
/// [`layout_with`].
///
/// `dpi` is the layout DPI (`bar::ui_dpi`: the monitor's DPI times `ui.scale`).
pub fn layout(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock, dpi: u32) -> Placed {
    let m = metrics(dock, dpi, PLACEHOLDER_SLOTS);
    layout_with(bar, monitor, dock, dpi, &m, piece(&m), 0.0).0
}

/// [`layout`] for a window of `m` with the glass at `glass` (window pixels). Also returns the reserved strip, when
/// there is one. `slide`: how far the window is down on its way off the monitor (0 at rest, 1 gone; see [`slid`]):
/// the reservation is the same either way.
pub fn layout_with(
    bar: &mut BarWindow,
    monitor: &MonitorDesc,
    dock: &Dock,
    dpi: u32,
    m: &Metrics,
    glass: Piece,
    slide: f32,
) -> (Placed, Option<Rect>) {
    let thickness = strip_thickness(dock, dpi);
    let placed = crate::bar::reserve(bar, monitor.rect, thickness, reserves(dock.space));
    let mut strip = None;
    if let Placed::Strip { rect, .. } = placed {
        strip = Some(rect);
        let at = slid(window_rect(rect, m), monitor.rect.bottom, slide);
        bar.glass().set_clip(clip(at, monitor.rect));
        if let Err(e) = bar.place(at, &[glass]) {
            log::warn!("dock on {}: {e}", monitor.device);
        }
        // Each `SetWindowPos` of the bar's windows sends `ABM_WINDOWPOSCHANGED` to explorer (`bar_proc`).
        crate::trace::step("bar place");
    }
    (placed, strip)
}

/// Moves the dock to `monitor`: one `QUERYPOS` + `SETPOS` on the same registration, then the window. The strip on
/// the old monitor is released by explorer as part of that `SETPOS` (S1b: 2.7 ms later).
pub fn move_to(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock, dpi: u32) -> Placed {
    bar.device = monitor.device.clone();
    layout(bar, monitor, dock, dpi)
}

/// `window` moved down by `f` (0 to 1) of the way that takes its top to `monitor_bottom`: at 1 it is just below the
/// monitor. A window already at or below the edge stays.
pub fn slid(window: Rect, monitor_bottom: i32, f: f32) -> Rect {
    let travel = (monitor_bottom - window.top).max(0);
    let dy = (travel as f32 * f.clamp(0.0, 1.0)).round() as i32;
    Rect {
        top: window.top + dy,
        bottom: window.bottom + dy,
        ..window
    }
}

/// What of `window` (screen pixels) shows inside `monitor`, in window pixels; `None` when all of it does. Only the
/// bottom edge matters: the slide is vertical. Fully outside gives an empty clip (nothing shows).
pub fn clip(window: Rect, monitor: Rect) -> Option<Rect> {
    if window.bottom <= monitor.bottom {
        return None;
    }
    Some(Rect {
        left: 0,
        top: 0,
        right: window.width(),
        bottom: (monitor.bottom - window.top).max(0),
    })
}

/// The input `spans` (window pixels) cut to `clip` (what [`clip`] says shows of the window): the window takes the mouse
/// only where it is seen. The part of a sliding dock below its monitor's bottom edge would otherwise take the cursor
/// of the monitor that lies there.
pub fn clip_spans(spans: Vec<Span>, clip: Option<Rect>) -> Vec<Span> {
    let Some(c) = clip else { return spans };
    spans
        .into_iter()
        .filter_map(|(l, t, r, b)| {
            let s = (l.max(c.left), t.max(c.top), r.min(c.right), b.min(c.bottom));
            (s.0 < s.2 && s.1 < s.3).then_some(s)
        })
        .collect()
}

#[cfg(test)]
mod tests;
