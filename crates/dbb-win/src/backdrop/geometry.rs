//! Rectangles of the live backdrop: the region the source delivers, window rectangles, the
//! DWM shadow margin and the layout of one window's thumbnail. All pure, in physical pixels of
//! the virtual desktop.

use crate::monitor::MonitorInfo;

/// The part of the virtual desktop a source delivers: the glass plus its draw margin and blur
/// reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// Left, virtual-desktop pixels.
    pub x: i32,
    /// Top, virtual-desktop pixels.
    pub y: i32,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
}

impl Region {
    /// Right edge, exclusive.
    pub fn right(&self) -> i32 {
        self.x + self.w as i32
    }

    /// Bottom edge, exclusive.
    pub fn bottom(&self) -> i32 {
        self.y + self.h as i32
    }

    /// Number of pixels.
    pub fn pixels(&self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    /// The same area as a [`Rect`].
    pub fn rect(&self) -> Rect {
        Rect {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
}

/// A rectangle in virtual-desktop pixels, `right` and `bottom` exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub left: i32,
    /// Top edge.
    pub top: i32,
    /// Right edge, exclusive.
    pub right: i32,
    /// Bottom edge, exclusive.
    pub bottom: i32,
}

impl Rect {
    /// Width in pixels (negative for an inverted rectangle).
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    /// Height in pixels (negative for an inverted rectangle).
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// The part of `self` that lies inside `clip`, if any.
    pub fn intersect(&self, clip: &Rect) -> Option<Rect> {
        let r = Rect {
            left: self.left.max(clip.left),
            top: self.top.max(clip.top),
            right: self.right.min(clip.right),
            bottom: self.bottom.min(clip.bottom),
        };
        (r.right > r.left && r.bottom > r.top).then_some(r)
    }

    /// The smallest rectangle that holds both.
    pub fn union(&self, other: &Rect) -> Rect {
        Rect {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// True when `self` contains every pixel of `inner`.
    pub fn covers(&self, inner: &Rect) -> bool {
        self.left <= inner.left
            && self.top <= inner.top
            && self.right >= inner.right
            && self.bottom >= inner.bottom
    }

    /// The monitor's rectangle.
    pub fn of_monitor(m: &MonitorInfo) -> Rect {
        Rect {
            left: m.x,
            top: m.y,
            right: m.x + m.w as i32,
            bottom: m.y + m.h as i32,
        }
    }
}

/// A distance per side, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margin {
    /// Left.
    pub left: i32,
    /// Top.
    pub top: i32,
    /// Right.
    pub right: i32,
    /// Bottom.
    pub bottom: i32,
}

impl Margin {
    /// No margin.
    pub const ZERO: Margin = Margin {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// `rect` grown by the margin on every side.
    pub fn grow(&self, rect: Rect) -> Rect {
        Rect {
            left: rect.left - self.left,
            top: rect.top - self.top,
            right: rect.right + self.right,
            bottom: rect.bottom + self.bottom,
        }
    }
}

/// Shadow reach beyond `GetWindowRect` at 96 DPI (left, top, right, bottom): the measured reach
/// of an active window is 38 / 30 / 38 / 72 px (an active window's top shadow is more than
/// twice as tall as an inactive one's), plus headroom. A thumbnail whose source extends past the
/// window rectangle draws the window's own DWM shadow there, so the mirror needs no synthetic
/// shadow (`docs/live-backdrop.md`, "Shadows and animations").
pub const SHADOW_MARGIN_96: Margin = Margin {
    left: 48,
    top: 40,
    right: 48,
    bottom: 88,
};

/// The shadow margin at `dpi` (0 counts as 96): every side scaled by `dpi / 96`, rounded up.
/// Measured at 96 DPI only; the scaling at other DPIs is an assumption.
pub fn shadow_margin(dpi: u32) -> Margin {
    let dpi = if dpi == 0 { 96 } else { dpi } as i64;
    let scale = |v: i32| ((i64::from(v) * dpi + 95) / 96) as i32;
    Margin {
        left: scale(SHADOW_MARGIN_96.left),
        top: scale(SHADOW_MARGIN_96.top),
        right: scale(SHADOW_MARGIN_96.right),
        bottom: scale(SHADOW_MARGIN_96.bottom),
    }
}

/// `(rcSource, rcDestination)` of the thumbnail of a window at `window` for a mirror that covers
/// `region`. The source is the window rectangle grown by `margin` (window coordinates, negative
/// on the left and top: DWM draws the window's own shadow in the part past the window), the
/// destination is the same rectangle in mirror coordinates, 1:1. No hand clipping: DWM clips the
/// destination to the mirror. `None` when the grown rectangle does not touch the region.
pub fn layout_thumbnail(window: Rect, margin: Margin, region: Region) -> Option<(Rect, Rect)> {
    let grown = margin.grow(window);
    grown.intersect(&region.rect())?;
    let source = Rect {
        left: -margin.left,
        top: -margin.top,
        right: window.width() + margin.right,
        bottom: window.height() + margin.bottom,
    };
    let dest = Rect {
        left: grown.left - region.x,
        top: grown.top - region.y,
        right: grown.right - region.x,
        bottom: grown.bottom - region.y,
    };
    Some((source, dest))
}

/// The part of `region` that lies on `monitor`, in region-local pixels (`x0, y0, x1, y1`). The
/// rest of the region repeats the monitor's edge pixels.
pub fn valid_rect(region: Region, monitor: &MonitorInfo) -> Option<(u32, u32, u32, u32)> {
    let x0 = (monitor.x - region.x).max(0);
    let y0 = (monitor.y - region.y).max(0);
    let x1 = (monitor.x + monitor.w as i32 - region.x).min(region.w as i32);
    let y1 = (monitor.y + monitor.h as i32 - region.y).min(region.h as i32);
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
}

#[cfg(test)]
mod tests;
