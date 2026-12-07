//! Windows hidden by several opaque windows at once: what [`cull_occluded`](super::cull_occluded) cannot see, because no
//! single window covers the whole region. Two windows snapped side by side hide everything under them, and a registered
//! thumbnail of a hidden window keeps DWM rendering it (and its changes wake the mirror) for nothing. Pure geometry.

use super::HasRect;
use crate::backdrop::geometry::Rect;

/// What an opaque window hides: its visible frame `rect`, less the four corner squares of side `corner` (a window with
/// rounded corners shows what is below it in the part of the square outside the arc). Drawn as the two rectangles
/// that make the rest: the full height without the left and right `corner` columns, and the full width without the top and
/// bottom `corner` rows. `corner` is cut down to half the shorter side.
fn opaque_shape(rect: Rect, corner: i32) -> Vec<Rect> {
    let c = corner.clamp(0, rect.width().min(rect.height()) / 2);
    [
        Rect {
            left: rect.left + c,
            right: rect.right - c,
            ..rect
        },
        Rect {
            top: rect.top + c,
            bottom: rect.bottom - c,
            ..rect
        },
    ]
    .into_iter()
    .filter(|r| r.width() > 0 && r.height() > 0)
    .collect()
}

/// The parts of `r` outside `hole`: at most four rectangles, none of them empty.
fn minus(r: Rect, hole: &Rect) -> Vec<Rect> {
    let Some(h) = r.intersect(hole) else {
        return vec![r];
    };
    [
        Rect { bottom: h.top, ..r },
        Rect { top: h.bottom, ..r },
        Rect {
            top: h.top,
            bottom: h.bottom,
            right: h.left,
            ..r
        },
        Rect {
            top: h.top,
            bottom: h.bottom,
            left: h.right,
            ..r
        },
    ]
    .into_iter()
    .filter(|p| p.width() > 0 && p.height() > 0)
    .collect()
}

/// True when every pixel of `need` is inside one of `covers`.
fn is_covered(need: Rect, covers: &[Rect]) -> bool {
    let mut left = vec![need];
    for c in covers {
        left = left.into_iter().flat_map(|r| minus(r, c)).collect();
        if left.is_empty() {
            return true;
        }
    }
    left.is_empty()
}

/// Drops every window whose part of `visible` is hidden by the opaque windows above it. `entries` are bottom to top.
///
/// * `reach` is where a window can show, its frame with its shadow; a window whose reach misses `visible` is left alone.
/// * `shape` is what an opaque window hides: its visible frame and the size of its rounded corners, `None` for a window
///   that hides nothing for sure (translucent, animating, frame unknown).
///
/// Each window is judged by the windows above it in the list that are kept, so a hidden window never hides another one
/// by itself (it is covered anyway, and the shape of a window that is not drawn is not trusted).
pub fn cull_covered<E: HasRect>(
    entries: Vec<E>,
    visible: &Rect,
    reach: impl Fn(&E) -> Rect,
    shape: impl Fn(&E) -> Option<(Rect, i32)>,
) -> Vec<E> {
    let mut covers: Vec<Rect> = Vec::new();
    let mut kept: Vec<E> = Vec::with_capacity(entries.len());
    for e in entries.into_iter().rev() {
        let hidden = reach(&e)
            .intersect(visible)
            .is_some_and(|need| is_covered(need, &covers));
        if hidden {
            continue;
        }
        if let Some((rect, corner)) = shape(&e) {
            covers.extend(opaque_shape(rect, corner));
        }
        kept.push(e);
    }
    kept.reverse();
    kept
}

#[cfg(test)]
mod tests;
