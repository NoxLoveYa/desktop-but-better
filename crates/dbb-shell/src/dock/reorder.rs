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
mod tests {
    use super::*;

    /// Five pinned icons of 42 px with a 6 px gap, the first at x 100.
    fn strip() -> Strip {
        Strip {
            first_left: 100.0,
            pitch: 48.0,
            icon: 42.0,
            count: 5,
        }
    }

    fn offsets(s: &Strip, from: usize, to: usize) -> Vec<f32> {
        let mut v = Vec::new();
        s.offsets(from, to, &mut v);
        v
    }

    #[test]
    fn the_threshold_is_four_px_at_scale_and_at_least_two() {
        assert_eq!(threshold(96), 4);
        assert_eq!(threshold(72), 3);
        assert_eq!(threshold(144), 6);
        assert_eq!(threshold(24), 2);
        assert_eq!(lift(96), 4.0);
    }

    #[test]
    fn the_icon_follows_the_cursor_by_the_distance_it_travelled() {
        let s = strip();
        assert_eq!(s.dragged_dx(2, 200.0, 200.0), 0.0);
        assert_eq!(s.dragged_dx(2, 200.0, 230.0), 30.0);
        assert_eq!(s.dragged_dx(2, 200.0, 170.0), -30.0);
    }

    #[test]
    fn the_icon_stays_within_the_pinned_part() {
        let s = strip();
        // Icon 2 rests at 196; the first place is 100, the last 292.
        assert_eq!(s.dragged_dx(2, 200.0, -500.0), 100.0 - 196.0);
        assert_eq!(s.dragged_dx(2, 200.0, 900.0), 292.0 - 196.0);
        assert_eq!(
            strip().dragged_dx(0, 0.0, -9.0),
            0.0,
            "the first icon cannot go left of the first place"
        );
        assert_eq!(Strip { count: 0, ..s }.dragged_dx(0, 0.0, 50.0), 0.0);
    }

    #[test]
    fn the_drop_place_is_the_one_nearest_the_icon_centre() {
        let s = strip();
        assert_eq!(s.drop_index(1, 0.0), 1, "not moved: back where it was");
        assert_eq!(s.drop_index(1, 23.0), 1, "just under half a pitch");
        assert_eq!(s.drop_index(1, 25.0), 2, "past half a pitch");
        assert_eq!(s.drop_index(1, 48.0 * 3.0), 4);
        assert_eq!(s.drop_index(3, -48.0 * 2.0 - 10.0), 1);
        // Never outside the pinned part, whatever dx says.
        assert_eq!(s.drop_index(3, -9999.0), 0);
        assert_eq!(s.drop_index(3, 9999.0), 4);
        assert_eq!(Strip { count: 0, ..s }.drop_index(0, 40.0), 0);
    }

    #[test]
    fn the_icons_between_slide_toward_the_place_the_dragged_one_left() {
        let s = strip();
        assert_eq!(
            offsets(&s, 1, 3),
            vec![0.0, 0.0, -48.0, -48.0, 0.0],
            "dragged right: the ones passed move left"
        );
        assert_eq!(
            offsets(&s, 3, 1),
            vec![0.0, 48.0, 48.0, 0.0, 0.0],
            "dragged left: the ones passed move right"
        );
        assert_eq!(
            offsets(&s, 2, 2),
            vec![0.0; 5],
            "over its own place nothing moves"
        );
        assert_eq!(offsets(&s, 0, 4), vec![0.0, -48.0, -48.0, -48.0, -48.0]);
        assert_eq!(offsets(&s, 4, 0), vec![48.0, 48.0, 48.0, 48.0, 0.0]);
    }

    #[test]
    fn after_the_drop_every_icon_is_where_the_new_order_puts_it() {
        let s = strip();
        let (from, to) = (1, 3);
        let off = offsets(&s, from, to);
        // Old order [a b c d e]; new order [a c d b e]. Place of each icon = rest + its offset (the dragged one: shift).
        let mut order: Vec<usize> = (0..5).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        for (new_place, icon) in order.iter().enumerate() {
            let shift = if *icon == from {
                s.settled_shift(from, to)
            } else {
                off[*icon]
            };
            assert_eq!(s.left(*icon) + shift, s.left(new_place), "icon {icon}");
        }
    }

    #[test]
    fn dragging_a_little_over_a_neighbour_swaps_nothing_until_past_half() {
        let s = strip();
        let mut last = 2;
        for step in 0..=60 {
            let dx = step as f32;
            let now = s.drop_index(2, dx);
            assert!(
                now >= last,
                "the place only moves one way while the cursor moves one way"
            );
            last = now;
        }
        assert_eq!(last, 3);
    }
}
