//! The dock follows the cursor to another monitor (docs/shell-design.md 4.3, W13, M1.5). W7a only reserves the file
//! and the signature: until W13 the dock stays on the monitor `dock.monitor = "primary"` names.

use dbb_config::{Dock, DockMonitor};

/// Whether the dock follows the cursor across monitors. Always `false` until W13 builds the cursor-monitor source.
#[allow(dead_code)] // called by W13
pub fn enabled(dock: &Dock) -> bool {
    let _ = dock.monitor == DockMonitor::Follow;
    false
}
