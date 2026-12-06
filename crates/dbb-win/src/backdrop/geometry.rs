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
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    fn region() -> Region {
        Region {
            x: 100,
            y: 50,
            w: 400,
            h: 100,
        }
    }

    fn monitor() -> MonitorInfo {
        MonitorInfo {
            handle: 1,
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
            refresh_hz: 60,
        }
    }

    #[test]
    fn the_union_holds_both_rectangles() {
        assert_eq!(r(0, 10, 5, 20).union(&r(3, 0, 9, 12)), r(0, 0, 9, 20));
        assert_eq!(r(1, 2, 3, 4).union(&r(1, 2, 3, 4)), r(1, 2, 3, 4));
    }

    #[test]
    fn intersection_clips_and_rejects() {
        let clip = r(0, 0, 100, 50);
        assert_eq!(r(-10, -10, 20, 20).intersect(&clip), Some(r(0, 0, 20, 20)));
        assert_eq!(
            r(90, 40, 200, 200).intersect(&clip),
            Some(r(90, 40, 100, 50))
        );
        assert_eq!(r(100, 0, 200, 50).intersect(&clip), None);
        assert_eq!(r(0, 50, 10, 60).intersect(&clip), None);
        assert_eq!(r(10, 10, 10, 20).intersect(&clip), None);
    }

    #[test]
    fn a_region_is_a_rect_of_its_size() {
        let region = Region {
            x: -10,
            y: -10,
            w: 2580,
            h: 57,
        };
        let rect = region.rect();
        assert_eq!((rect.width(), rect.height()), (2580, 57));
        assert_eq!((region.right(), region.bottom()), (2570, 47));
        assert_eq!(region.pixels(), 2580 * 57);
    }

    #[test]
    fn covers_needs_every_edge() {
        let visible = r(0, 0, 100, 40);
        assert!(r(0, 0, 100, 40).covers(&visible));
        assert!(r(-5, -5, 300, 300).covers(&visible));
        assert!(!r(0, 0, 99, 40).covers(&visible));
        assert!(!r(1, 0, 100, 40).covers(&visible));
    }

    #[test]
    fn the_margin_at_96_dpi_is_the_table() {
        assert_eq!(shadow_margin(96), SHADOW_MARGIN_96);
        assert_eq!(shadow_margin(0), SHADOW_MARGIN_96);
    }

    #[test]
    fn the_margin_scales_with_dpi_and_rounds_up() {
        let m = |left, top, right, bottom| Margin {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(shadow_margin(120), m(60, 50, 60, 110));
        assert_eq!(shadow_margin(144), m(72, 60, 72, 132));
        assert_eq!(shadow_margin(192), m(96, 80, 96, 176));
        assert_eq!(shadow_margin(96), m(48, 40, 48, 88));
        // A DPI that does not divide evenly: rounded up, never down.
        let odd = shadow_margin(106);
        assert!(odd.left * 96 >= 48 * 106 && odd.bottom * 96 >= 88 * 106);
        assert!(odd.left * 96 < 48 * 106 + 96 && odd.bottom * 96 < 88 * 106 + 96);
    }

    #[test]
    fn growing_a_rectangle_adds_the_margin_per_side() {
        let rect = r(100, 50, 300, 150);
        assert_eq!(SHADOW_MARGIN_96.grow(rect), r(52, 10, 348, 238));
        assert_eq!(Margin::ZERO.grow(rect), rect);
    }

    #[test]
    fn without_a_margin_a_window_inside_the_region_maps_one_to_one() {
        let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), Margin::ZERO, region()).unwrap();
        assert_eq!(src, r(0, 0, 150, 80));
        assert_eq!(dst, r(50, 10, 200, 90));
    }

    #[test]
    fn the_source_is_negative_on_the_left_and_top_and_past_the_window_on_the_right_and_bottom() {
        let m = Margin {
            left: 48,
            top: 16,
            right: 48,
            bottom: 88,
        };
        let (src, dst) = layout_thumbnail(r(150, 60, 300, 140), m, region()).unwrap();
        assert_eq!(src, r(-48, -16, 198, 168));
        // The destination is the grown rectangle in mirror coordinates, same size as the source.
        assert_eq!(dst, r(2, -6, 248, 178));
        assert_eq!((src.width(), src.height()), (dst.width(), dst.height()));
    }

    #[test]
    fn a_window_sticking_out_keeps_its_whole_rectangle_and_leaves_the_clipping_to_dwm() {
        let region = Region {
            x: 0,
            y: 0,
            w: 200,
            h: 50,
        };
        // Starts 30 px left of the region and ends 100 px below it: the destination is
        // partly negative and partly past the mirror, the source is the whole window.
        let (src, dst) = layout_thumbnail(r(-30, 10, 120, 150), Margin::ZERO, region).unwrap();
        assert_eq!(src, r(0, 0, 150, 140));
        assert_eq!(dst, r(-30, 10, 120, 150));
    }

    #[test]
    fn only_a_shadow_in_the_region_is_enough() {
        let region = Region {
            x: 0,
            y: 0,
            w: 200,
            h: 50,
        };
        let m = Margin {
            left: 48,
            top: 16,
            right: 48,
            bottom: 88,
        };
        // The window starts 10 px below the region: its top shadow (16 px) reaches 6 rows in.
        let (src, dst) = layout_thumbnail(r(20, 60, 120, 200), m, region).unwrap();
        assert_eq!(src.top, -16);
        assert_eq!(dst.top, 44);
        // 17 px below: out of reach. A window left of the region whose right shadow (48 px)
        // reaches in, and one whose shadow stops short.
        assert!(layout_thumbnail(r(20, 67, 120, 200), m, region).is_none());
        assert!(layout_thumbnail(r(-100, 0, -40, 50), m, region).is_some());
        assert!(layout_thumbnail(r(-100, 0, -48, 50), m, region).is_none());
        // Below the window: its bottom shadow (88 px) falls into a region under it.
        let under = Region {
            x: 0,
            y: 200,
            w: 200,
            h: 50,
        };
        assert!(layout_thumbnail(r(20, 10, 120, 150), m, under).is_some());
        assert!(layout_thumbnail(r(20, 10, 120, 110), m, under).is_none());
    }

    #[test]
    fn a_window_outside_the_region_has_no_thumbnail() {
        let region = Region {
            x: 0,
            y: 0,
            w: 200,
            h: 50,
        };
        assert!(layout_thumbnail(r(0, 50, 100, 100), Margin::ZERO, region).is_none());
        assert!(layout_thumbnail(r(-100, 0, 0, 50), Margin::ZERO, region).is_none());
    }

    #[test]
    fn valid_part_of_a_top_bar_region() {
        // Region 2580x57 at (-10, -10): 10 px stick out left, right and above.
        let top_bar = Region {
            x: -10,
            y: -10,
            w: 2580,
            h: 57,
        };
        assert_eq!(valid_rect(top_bar, &monitor()), Some((10, 10, 2570, 57)));
        // Fully on the monitor: everything is valid.
        let inside = Region {
            x: 100,
            y: 100,
            w: 50,
            h: 20,
        };
        assert_eq!(valid_rect(inside, &monitor()), Some((0, 0, 50, 20)));
        // Fully off the monitor: nothing to repeat.
        let off = Region {
            x: -500,
            y: 0,
            w: 100,
            h: 10,
        };
        assert_eq!(valid_rect(off, &monitor()), None);
    }
}
