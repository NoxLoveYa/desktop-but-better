//! Windows hidden by several opaque windows at once: what [`occluder_index`](super::occluder_index) cannot see, because no
//! single window covers the whole region. Two windows snapped side by side hide everything under them, and a registered
//! thumbnail of a hidden window keeps DWM rendering it (and its changes wake the mirror) for nothing. Pure geometry.

use super::HasRect;
use crate::backdrop::geometry::Rect;

/// What an opaque window hides, for [`cull_covered`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opaque {
    /// Its visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`).
    pub frame: Rect,
    /// The side of the corner squares it leaves open: a window with rounded corners shows what is below it in the part of
    /// the square outside the arc. 0 for a square window.
    pub corner: i32,
    /// The thickness of the translucent border DWM draws on the edge of the frame: what is below shows through it. 0 for
    /// a window without one.
    pub border: i32,
}

/// What `o` hides for sure: its frame less the border ring, less the four corner squares. Drawn as the two rectangles that
/// make the rest: the full height without the left and right corner columns, and the full width without the top and bottom
/// corner rows. A corner is measured from the frame's corner (so the border cuts it) and cut down to half the shorter
/// side; a negative corner or border counts as 0. `None` for a frame with no area inside its border (width or height 0 or
/// less, which another program's window can report): it hides nothing.
fn shape_rects(o: &Opaque) -> Option<[Rect; 2]> {
    let b = o.border.max(0);
    let inner = Rect {
        left: o.frame.left + b,
        top: o.frame.top + b,
        right: o.frame.right - b,
        bottom: o.frame.bottom - b,
    };
    let (w, h) = (inner.width(), inner.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let c = (o.corner - b).max(0).min(w.min(h) / 2);
    Some([
        Rect {
            left: inner.left + c,
            right: inner.right - c,
            ..inner
        },
        Rect {
            top: inner.top + c,
            bottom: inner.bottom - c,
            ..inner
        },
    ])
}

/// The up to four parts of `r` outside `hole` (a part of `r`): top and bottom strips, then the left and right pieces
/// between them. Empty parts are in the array too (zero or negative size).
fn pieces(r: Rect, hole: &Rect) -> [Rect; 4] {
    [
        Rect {
            bottom: hole.top,
            ..r
        },
        Rect {
            top: hole.bottom,
            ..r
        },
        Rect {
            top: hole.top,
            bottom: hole.bottom,
            right: hole.left,
            ..r
        },
        Rect {
            top: hole.top,
            bottom: hole.bottom,
            left: hole.right,
            ..r
        },
    ]
}

/// True when every pixel of `need` (a rectangle with an area) is inside one of `covers`. No allocation: the first cover
/// that overlaps `need` splits it into its remaining parts, and each of them is judged by the covers after it (the
/// covers before it miss `need`, so they miss its parts).
fn is_covered(need: Rect, covers: &[Rect]) -> bool {
    let Some((i, hole)) = covers
        .iter()
        .enumerate()
        .find_map(|(i, c)| need.intersect(c).map(|hole| (i, hole)))
    else {
        return false;
    };
    pieces(need, &hole)
        .iter()
        .filter(|p| p.width() > 0 && p.height() > 0)
        .all(|p| is_covered(*p, &covers[i + 1..]))
}

/// Who hides the culled windows: what the tracker needs to know when a window moves.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CullTrace {
    /// The windows that hide a culled window, with the visible frame each hides it with.
    pub covers: Vec<(isize, Rect)>,
}

impl CullTrace {
    /// True when window `h` hides a culled window.
    pub fn is_cover(&self, h: isize) -> bool {
        self.covers.iter().any(|&(c, _)| c == h)
    }

    /// True when `h` hides a culled window and its visible frame is not `frame` any more: what it hid may show now. A
    /// window that is no cover, or one whose frame did not change, never uncovers anything by moving.
    pub fn uncovered_by(&self, h: isize, frame: Rect) -> bool {
        self.covers.iter().any(|&(c, old)| c == h && old != frame)
    }

    /// Adds what `other` found.
    pub fn merge(&mut self, other: CullTrace) {
        for (h, frame) in other.covers {
            if !self.covers.contains(&(h, frame)) {
                self.covers.push((h, frame));
            }
        }
    }
}

/// The result of [`cull_covered`].
pub struct Covered {
    /// For each entry, bottom to top: its part of the region is hidden by the opaque windows above it.
    pub culled: Vec<bool>,
    /// Who hides what was culled.
    pub trace: CullTrace,
}

/// Finds every window whose part of `visible` is hidden by the opaque windows above it. `entries` are bottom to top.
///
/// * `reach` is where a window can show, its frame with its shadow; a window whose reach misses `visible` is left alone.
/// * `shape` is what an opaque window hides ([`Opaque`]), `None` for a window that hides nothing for sure (translucent,
///   animating, frame unknown).
///
/// Each window is judged by the windows above it that are not culled, so a hidden window never hides another one by
/// itself (it is covered anyway, and the shape of a window that is not drawn is not trusted). The covers are clipped to
/// `visible` once; one that misses it hides nothing and is not kept as a cover. The trace names the covers that touch a
/// culled window's hidden part.
pub fn cull_covered<E: HasRect>(
    entries: &[E],
    visible: &Rect,
    reach: impl Fn(&E) -> Rect,
    shape: impl Fn(&E) -> Option<Opaque>,
) -> Covered {
    // The covers' parts inside `visible`, and for each part the index in `covers` of its window.
    let mut parts: Vec<Rect> = Vec::new();
    let mut owner: Vec<usize> = Vec::new();
    // Window, frame, and whether a culled window's hidden part touches one of its parts.
    let mut covers: Vec<(isize, Rect, bool)> = Vec::new();
    let mut culled = vec![false; entries.len()];
    for (i, e) in entries.iter().enumerate().rev() {
        let need = reach(e)
            .intersect(visible)
            .filter(|need| is_covered(*need, &parts));
        if let Some(need) = need {
            for (part, &o) in parts.iter().zip(&owner) {
                if part.intersect(&need).is_some() {
                    covers[o].2 = true;
                }
            }
            culled[i] = true;
            continue;
        }
        // The bottom window has nothing under it to hide: its shape is not asked for.
        let shaped = (i > 0)
            .then(|| shape(e))
            .flatten()
            .and_then(|o| shape_rects(&o).map(|rects| (o.frame, rects)));
        if let Some((frame, rects)) = shaped {
            let before = parts.len();
            parts.extend(rects.iter().filter_map(|r| r.intersect(visible)));
            if parts.len() > before {
                owner.resize(parts.len(), covers.len());
                covers.push((e.hwnd(), frame, false));
            }
        }
    }
    let covers = covers
        .into_iter()
        .filter(|c| c.2)
        .map(|(h, frame, _)| (h, frame))
        .collect();
    Covered {
        culled,
        trace: CullTrace { covers },
    }
}

#[cfg(test)]
mod tests;
