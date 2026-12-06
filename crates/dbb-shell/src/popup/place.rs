//! Where a popup goes (docs/shell-design.md 9, W11): pure functions from an anchor, a size and the work area of a
//! monitor to the glass rectangle. Everything is in virtual-desktop pixels; `right` and `bottom` are exclusive.
//!
//! Rules: the popup stays inside the work area; when it does not fit on the side it was asked for, it flips to the
//! other side of its anchor; when it fits on neither, it keeps the side with more room and is pushed inside.

use dbb_win::backdrop::Rect;

/// What a popup opens next to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// Above an item (the dock's items): centred on it, its bottom edge `gap` above the item.
    Above(Rect),
    /// Below an item (the top bar's items): its left edge on the item's, its top edge `gap` below the item.
    Below(Rect),
    /// Below an item, centred on it (the top bar's popovers): its top edge `gap` below the item.
    BelowCentred(Rect),
    /// At a point (the cursor): the corner is on the point, and the popup opens the other way at the screen edges.
    Point { x: i32, y: i32 },
}

/// Pushes a `w` x `h` rectangle with its top-left at `(x, y)` inside `work`. A rectangle larger than the work area
/// keeps its top-left corner on it.
pub fn clamp_into(x: i32, y: i32, w: i32, h: i32, work: Rect) -> Rect {
    let left = x.min(work.right - w).max(work.left);
    let top = y.min(work.bottom - h).max(work.top);
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

/// The glass rectangle of a menu or popover of `size` = (width, height) next to `anchor`, inside `work`; `gap` is the
/// distance to the anchor.
pub fn place(anchor: Anchor, size: (i32, i32), work: Rect, gap: i32) -> Rect {
    let (w, h) = size;
    match anchor {
        Anchor::Above(item) => {
            let x = item.left + (item.width() - w) / 2;
            let above = item.top - gap - h;
            let below = item.bottom + gap;
            let y = vertical(above, below, h, work);
            clamp_into(x, y, w, h, work)
        }
        Anchor::Below(item) => {
            let below = item.bottom + gap;
            let above = item.top - gap - h;
            let y = vertical(below, above, h, work);
            clamp_into(item.left, y, w, h, work)
        }
        Anchor::BelowCentred(item) => {
            let x = item.left + (item.width() - w) / 2;
            let below = item.bottom + gap;
            let above = item.top - gap - h;
            let y = vertical(below, above, h, work);
            clamp_into(x, y, w, h, work)
        }
        Anchor::Point { x, y } => {
            let left = if x + w > work.right && x - w >= work.left {
                x - w
            } else {
                x
            };
            let top = if y + h > work.bottom && y - h >= work.top {
                y - h
            } else {
                y
            };
            clamp_into(left, top, w, h, work)
        }
    }
}

/// The top edge for a popup of height `h`: `wanted` if it fits in `work`, else `other` if that fits, else whichever
/// leaves more of it inside.
fn vertical(wanted: i32, other: i32, h: i32, work: Rect) -> i32 {
    let fits = |y: i32| y >= work.top && y + h <= work.bottom;
    if fits(wanted) {
        wanted
    } else if fits(other) {
        other
    } else {
        let inside = |y: i32| (y + h).min(work.bottom) - y.max(work.top);
        if inside(other) > inside(wanted) {
            other
        } else {
            wanted
        }
    }
}

/// The glass rectangle of a submenu of `size` opened from the row at `row` (screen pixels) of the menu whose glass is
/// `parent`. It sits to the right, overlapping the parent by `overlap`; its first row lines up with the opening row
/// (`inset` is the distance from a menu's top edge to its first row). At the right edge of the work area it opens to
/// the left instead.
pub fn place_submenu(
    parent: Rect,
    row: Rect,
    size: (i32, i32),
    work: Rect,
    overlap: i32,
    inset: i32,
) -> Rect {
    let (w, h) = size;
    let right = parent.right - overlap;
    let x = if right + w <= work.right || parent.left + overlap - w < work.left {
        right
    } else {
        parent.left + overlap - w
    };
    clamp_into(x, row.top - inset, w, h, work)
}

#[cfg(test)]
mod tests;
