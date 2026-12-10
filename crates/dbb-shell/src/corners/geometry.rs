//! Which corners of which monitors are true corners (`docs/dock-extras.md` 6.1, 6.4). Pure.

use dbb_config::{CornerAction, HotCorners};
use windows::Win32::Foundation::POINT;

use crate::bar::Rect;

/// One corner of a monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];

    /// The pixel of this corner of `r` (the last pixel inside: `right` and `bottom` are exclusive) and the outward
    /// direction `(dx, dy)`.
    fn pixel(self, r: &Rect) -> (POINT, i32, i32) {
        let (x, dx) = match self {
            Corner::TopLeft | Corner::BottomLeft => (r.left, -1),
            Corner::TopRight | Corner::BottomRight => (r.right - 1, 1),
        };
        let (y, dy) = match self {
            Corner::TopLeft | Corner::TopRight => (r.top, -1),
            Corner::BottomLeft | Corner::BottomRight => (r.bottom - 1, 1),
        };
        (POINT { x, y }, dx, dy)
    }

    /// What `cfg` binds to this corner.
    pub fn action(self, cfg: &HotCorners) -> CornerAction {
        match self {
            Corner::TopLeft => cfg.top_left,
            Corner::TopRight => cfg.top_right,
            Corner::BottomLeft => cfg.bottom_left,
            Corner::BottomRight => cfg.bottom_right,
        }
    }
}

/// A corner that has an action and is a true corner: the place of one corner window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    /// Index into the monitor list the corners were computed from.
    pub monitor: usize,
    pub corner: Corner,
    /// The corner pixel (virtual-desktop pixels).
    pub point: POINT,
    pub action: CornerAction,
}

impl Want {
    /// The same window place (the action may differ; the monitor index may have moved in the list).
    pub fn same_place(&self, other: &Want) -> bool {
        self.corner == other.corner && self.point == other.point
    }
}

fn on_any(monitors: &[Rect], x: i32, y: i32) -> bool {
    monitors
        .iter()
        .any(|m| x >= m.left && x < m.right && y >= m.top && y < m.bottom)
}

/// The corners the cursor stops in: for the corner pixel `p` of a monitor and its outward direction `(dx, dy)`, none of
/// `p + (dx, 0)`, `p + (0, dy)`, `p + (dx, dy)` lies on any monitor. Each entry: the monitor's index, the corner and its
/// pixel; monitors in order, corners in [`Corner::ALL`] order. An empty monitor rectangle has none.
pub fn true_corners(monitors: &[Rect]) -> Vec<(usize, Corner, POINT)> {
    let mut out = Vec::new();
    for (i, m) in monitors.iter().enumerate() {
        if m.width() <= 0 || m.height() <= 0 {
            continue;
        }
        for corner in Corner::ALL {
            let (p, dx, dy) = corner.pixel(m);
            let open = !on_any(monitors, p.x + dx, p.y)
                && !on_any(monitors, p.x, p.y + dy)
                && !on_any(monitors, p.x + dx, p.y + dy);
            if open {
                out.push((i, corner, p));
            }
        }
    }
    out
}

/// The corner windows `cfg` asks for: the true corners whose action is not `none`.
pub fn wanted(cfg: &HotCorners, monitors: &[Rect]) -> Vec<Want> {
    true_corners(monitors)
        .into_iter()
        .filter_map(|(monitor, corner, point)| {
            let action = corner.action(cfg);
            (action != CornerAction::None).then_some(Want {
                monitor,
                corner,
                point,
                action,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
