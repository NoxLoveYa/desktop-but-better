//! The pure part of a thumbnail: what DWM was last told, whether a new request changes it, and the rectangle a source
//! of a given size takes inside a box.
//!
//! DWM produces a frame for every `DwmUpdateThumbnailProperties`, also an unchanged one, so a thumbnail is told
//! something only when the placement it results in differs from the last one told ([`Applied::tell`]).

use windows::Win32::{
    Foundation::RECT,
    Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
        DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    },
};

use crate::backdrop::Rect;

/// What a thumbnail should look like now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Not drawn (offscreen row of a list, a placeholder the caller draws its own picture over).
    Hidden,
    /// Drawn into `dest` (client coordinates of the destination window) at `opacity` (0 to 255).
    Shown {
        /// Where the source goes, scaled to fit it.
        dest: Rect,
        /// 255 is opaque.
        opacity: u8,
    },
}

/// What DWM was last told about one thumbnail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applied {
    /// Nothing yet: DWM draws a new thumbnail at its defaults (the whole destination, visible).
    Never,
    Hidden,
    Shown {
        dest: Rect,
        opacity: u8,
    },
}

impl Applied {
    /// What to tell DWM so the thumbnail looks as `want`, or `None` when it already does. A hidden thumbnail stays
    /// hidden whatever rectangle was asked for: DWM is not told about a rectangle nobody sees.
    pub(super) fn tell(self, want: Placement) -> Option<Applied> {
        let next = match want {
            Placement::Hidden => Applied::Hidden,
            Placement::Shown { dest, opacity } => Applied::Shown { dest, opacity },
        };
        (next != self).then_some(next)
    }

    /// The DWM request that makes the thumbnail look as `self` (`fSourceClientAreaOnly` false: the frame is drawn too).
    pub(super) fn properties(self) -> DWM_THUMBNAIL_PROPERTIES {
        match self {
            Applied::Shown { dest, opacity } => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_OPACITY
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: rect_of(dest),
                opacity,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            },
            Applied::Hidden | Applied::Never => DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE,
                fVisible: false.into(),
                ..Default::default()
            },
        }
    }
}

fn rect_of(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// Where a source of `source` pixels (what DWM reports) goes inside `within`: its aspect ratio kept, centred, never
/// scaled above 100 %. A source or a box with no area gives an empty rectangle at the centre of the box.
pub fn fit(source: (i32, i32), within: Rect) -> Rect {
    let (bw, bh) = (within.width().max(0), within.height().max(0));
    let (sw, sh) = (source.0.max(0), source.1.max(0));
    let (w, h) = if sw == 0 || sh == 0 || bw == 0 || bh == 0 {
        (0, 0)
    } else if sw <= bw && sh <= bh {
        (sw, sh)
    } else if i64::from(sw) * i64::from(bh) >= i64::from(sh) * i64::from(bw) {
        // Wider than the box (in proportion): the width fills it.
        let h = (i64::from(sh) * i64::from(bw) + i64::from(sw) / 2) / i64::from(sw);
        (bw, (h as i32).clamp(1, bh))
    } else {
        let w = (i64::from(sw) * i64::from(bh) + i64::from(sh) / 2) / i64::from(sh);
        ((w as i32).clamp(1, bw), bh)
    };
    let left = within.left + (bw - w) / 2;
    let top = within.top + (bh - h) / 2;
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}
