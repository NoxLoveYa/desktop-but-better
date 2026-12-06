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

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn only_reserve_is_an_app_bar_and_the_other_modes_float_in_the_strip_they_would_have_had() {
        assert!(reserves(DockSpace::Reserve));
        assert!(!reserves(DockSpace::Overlay) && !reserves(DockSpace::Autohide));
        // Not registered: the strip is cut from the whole monitor, so the window sits where it does in `reserve` with
        // nothing else on that edge.
        let monitor = r(0, 0, 2560, 1440);
        let strip = crate::appbar::cut(crate::bar::Edge::Bottom, monitor, 85);
        assert_eq!(strip, r(0, 1355, 2560, 1440));
    }

    #[test]
    fn the_slide_takes_the_window_top_to_the_monitor_bottom() {
        // Window (taskbar hidden, strip to the monitor's bottom edge): 1440 tall monitor.
        let w = r(100, 1300, 700, 1440);
        assert_eq!(slid(w, 1440, 0.0), w);
        assert_eq!(slid(w, 1440, 1.0), r(100, 1440, 700, 1580));
        assert_eq!(slid(w, 1440, 0.5), r(100, 1370, 700, 1510));
        assert_eq!(
            slid(w, 1440, 2.0),
            slid(w, 1440, 1.0),
            "past the end stays at the end"
        );
        assert_eq!(slid(w, 1440, -1.0), w);
    }

    #[test]
    fn a_window_that_is_already_below_the_edge_does_not_move() {
        let w = r(0, 1500, 10, 1600);
        assert_eq!(slid(w, 1440, 1.0), w);
    }

    #[test]
    fn the_clip_shows_what_is_still_above_the_monitor_bottom() {
        let mon = r(-2560, 0, 0, 1440);
        let at_rest = r(-1500, 1300, -900, 1440);
        assert_eq!(clip(at_rest, mon), None, "inside: no clip");
        // With the taskbar visible the window ends 48 px above the edge: a small slide still needs no clip.
        assert_eq!(clip(slid(r(-1500, 1252, -900, 1392), 1440, 0.1), mon), None);
        let half = slid(at_rest, 1440, 0.5);
        assert_eq!(
            clip(half, mon),
            Some(r(0, 0, 600, 70)),
            "the upper half of the window shows"
        );
        let gone = slid(at_rest, 1440, 1.0);
        assert_eq!(clip(gone, mon), Some(r(0, 0, 600, 0)), "nothing shows");
    }
}
