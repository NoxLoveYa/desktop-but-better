//! Where the dock is: its reservation and window on one monitor, and the move to another one
//! (docs/shell-design.md 4.3, S1b approach A: the bar stays registered and only asks `QUERYPOS` + `SETPOS` on the
//! target monitor, so maximised windows on both monitors resize once, about 25 ms after the call).

use dbb_config::{Dock, DockSpace};

use super::{metrics, piece, strip_thickness, window_rect, PLACEHOLDER_SLOTS};
use crate::appbar::Placed;
use crate::bar::window::BarWindow;
use crate::monitors::MonitorDesc;

/// How the dock gets to its new monitor. `Slide` is W13's animation; until then it acts as `Instant`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Instant,
    #[allow(dead_code)] // constructed by W13 (dock follows the cursor)
    Slide,
}

/// Reserves the bottom strip on `monitor` (when `dock.space` is `reserve`) and puts the dock window in it. The first
/// call registers the bar, later calls only move or resize.
pub fn layout(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock) -> Placed {
    let thickness = strip_thickness(dock, monitor.dpi);
    let reserved = dock.space == DockSpace::Reserve;
    if !reserved && dock.space == DockSpace::Autohide {
        log::debug!("dock.space = autohide is M3; the dock floats like overlay");
    }
    let placed = crate::bar::reserve(bar, monitor.rect, thickness, reserved);
    if let Placed::Strip { rect: strip, .. } = placed {
        let m = metrics(dock, monitor.dpi, PLACEHOLDER_SLOTS);
        if let Err(e) = bar.place(window_rect(strip, &m), &[piece(&m)]) {
            log::warn!("dock on {}: {e}", monitor.device);
        }
    }
    placed
}

/// Moves the dock to `monitor`: one `QUERYPOS` + `SETPOS` on the same registration, then the window. The strip on
/// the old monitor is released by explorer as part of that `SETPOS` (S1b: 2.7 ms later).
pub fn move_to(bar: &mut BarWindow, monitor: &MonitorDesc, dock: &Dock, _transition: Transition) -> Placed {
    bar.device = monitor.device.clone();
    layout(bar, monitor, dock)
}
