//! Where the dock is: its reservation and window on one monitor, and the move to another one
//! (docs/shell-design.md 4.3, S1b approach A: the bar stays registered and only asks `QUERYPOS` + `SETPOS` on the
//! target monitor, so maximised windows on both monitors resize once, about 25 ms after the call).

use dbb_config::{Dock, DockSpace};

use super::{metrics, piece, strip_thickness, window_rect, Metrics, PLACEHOLDER_SLOTS};
use crate::appbar::Placed;
use crate::bar::window::BarWindow;
use crate::bar::{Piece, Rect};
use crate::monitors::MonitorDesc;

/// How the dock gets to its new monitor. `Slide` is W13's animation; until then it acts as `Instant`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Instant,
    #[allow(dead_code)] // constructed by W13 (dock follows the cursor)
    Slide,
}

/// Reserves the bottom strip on `monitor` (when `dock.space` is `reserve`) and puts the dock window in it, sized for
/// the placeholder glass. The first call registers the bar, later calls only move or resize. The content (W7a) uses
/// [`layout_with`].
///
/// `dpi` is the layout DPI (`bar::ui_dpi`: the monitor's DPI times `ui.scale`).
pub fn layout(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock, dpi: u32) -> Placed {
    let m = metrics(dock, dpi, PLACEHOLDER_SLOTS);
    layout_with(bar, monitor, dock, dpi, &m, piece(&m)).0
}

/// [`layout`] for a window of `m` with the glass at `glass` (window pixels). Also returns the reserved strip, when
/// there is one.
pub fn layout_with(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock, dpi: u32, m: &Metrics, glass: Piece) -> (Placed, Option<Rect>) {
    let thickness = strip_thickness(dock, dpi);
    let reserved = dock.space == DockSpace::Reserve;
    if !reserved && dock.space == DockSpace::Autohide {
        log::debug!("dock.space = autohide is M3; the dock floats like overlay");
    }
    let placed = crate::bar::reserve(bar, monitor.rect, thickness, reserved);
    let mut strip = None;
    if let Placed::Strip { rect, .. } = placed {
        strip = Some(rect);
        if let Err(e) = bar.place(window_rect(rect, m), &[glass]) {
            log::warn!("dock on {}: {e}", monitor.device);
        }
    }
    (placed, strip)
}

/// Moves the dock to `monitor`: one `QUERYPOS` + `SETPOS` on the same registration, then the window. The strip on
/// the old monitor is released by explorer as part of that `SETPOS` (S1b: 2.7 ms later).
pub fn move_to(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock, dpi: u32, _transition: Transition) -> Placed {
    bar.device = monitor.device.clone();
    layout(bar, monitor, dock, dpi)
}
