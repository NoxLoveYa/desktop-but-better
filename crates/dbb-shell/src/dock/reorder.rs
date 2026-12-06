//! Dragging a pinned icon to a new place (pure, docs/visual-design.md 1): where the dragged icon is, which place it
//! would drop at, and how far every other pinned icon slides to make room. Nothing here reads a clock, a window or a
//! file; `ui.rs` feeds it the cursor and animates the offsets it returns.
//!
//! Only the pinned part reorders: the pinned items come first in the dock and sit side by side (no divider among them),
//! so pinned icon `i` rests at `first_left + i * pitch`.

use crate::bar::scale;

/// The cursor must move this far (px at 100 %, horizontally) from where the button went down before a press turns
/// into a drag.
pub const THRESHOLD_PX: i32 = 4;
/// The dragged icon is lifted: drawn this much bigger and this far (px at 100 %) above its place.
pub const DRAG_SCALE: f32 = 1.1;
pub const DRAG_LIFT_PX: i32 = 4;

/// The drag threshold at `dpi` (the layout DPI), at least 2 px.
pub fn threshold(dpi: u32) -> i32 {
    scale(THRESHOLD_PX, dpi).max(2)
}

/// How far the dragged icon rises at `dpi`.
pub fn lift(dpi: u32) -> f32 {
    scale(DRAG_LIFT_PX, dpi) as f32
}

/// The pinned icons at rest, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// Left edge of pinned icon 0.
    pub first_left: f32,
    /// Distance from one icon's left edge to the next: icon width plus gap.
    pub pitch: f32,
    pub icon: f32,
    /// How many pinned icons there are.
    pub count: usize,
}

impl Strip {
    /// Rest position of pinned icon `i`'s left edge.
    pub fn left(&self, i: usize) -> f32 {
        self.first_left + self.pitch * i as f32
    }

    /// How far icon `item` is from its rest place while the cursor is at `cursor_x` and the button went down at
    /// `press_x`: the cursor's travel, limited so that the icon stays within the pinned part.
    pub fn dragged_dx(&self, item: usize, press_x: f32, cursor_x: f32) -> f32 {
        if self.count == 0 {
            return 0.0;
        }
        let rest = self.left(item);
        let wanted = rest + (cursor_x - press_x);
        wanted.clamp(self.left(0), self.left(self.count - 1)) - rest
    }

    /// The place the dragged icon `item`, `dx` off its rest place, would drop at: the pinned place whose centre is
    /// nearest to the icon's centre.
    pub fn drop_index(&self, item: usize, dx: f32) -> usize {
        if self.count == 0 || self.pitch <= 0.0 {
            return item;
        }
        let from_first = self.left(item) + dx - self.left(0);
        let at = (from_first / self.pitch).round();
        at.clamp(0.0, (self.count - 1) as f32) as usize
    }

    /// Where every pinned icon wants to be, as an offset from its rest place, while icon `from` is dragged over
    /// place `to`: the icons between the two places slide one pitch toward the place `from` leaves. The dragged icon
    /// itself is 0 here (the cursor places it).
    pub fn offsets(&self, from: usize, to: usize, out: &mut Vec<f32>) {
        out.clear();
        out.extend((0..self.count).map(|j| {
            if j == from {
                0.0
            } else if from < to && j > from && j <= to {
                -self.pitch
            } else if from > to && j >= to && j < from {
                self.pitch
            } else {
                0.0
            }
        }));
    }

    /// The offset icon `from` has from its place in the *new* order when dropped at `to` (it rests `to - from`
    /// pitches from where it started).
    pub fn settled_shift(&self, from: usize, to: usize) -> f32 {
        (to as f32 - from as f32) * self.pitch
    }
}

#[cfg(test)]
mod tests;
