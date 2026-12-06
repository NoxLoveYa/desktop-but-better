//! The fidelity rule: which windows the thumbnail mirror shows, and how.
//!
//! The mirror holds exactly the windows DWM composes on the monitor, and a thumbnail draws what
//! the window's DWM surface holds, which is not always what the monitor shows. So:
//!
//! * a window that is not visible, minimised or cloaked is left out: DWM does not compose it;
//! * a layered window with `LWA_ALPHA` and alpha 0 is left out: DWM composes nothing of it, but its
//!   thumbnail draws the surface at full opacity, opaque black when the program never painted it
//!   (the NVIDIA overlay sits like this over the whole monitor);
//! * a layered window with a partial alpha is thumbnailed at that opacity ([`WindowFacts::opacity`]);
//! * a thumbnail that is DWM's 200x109 "no preview" placeholder is hidden ([`is_placeholder`]).
//!
//! The decisions are pure functions of [`WindowFacts`]; reading the facts is the only OS call.

use std::ffi::c_void;

use windows::Win32::{
    Foundation::{COLORREF, HWND},
    UI::WindowsAndMessaging::{
        GetLayeredWindowAttributes, GetWindowLongPtrW, IsIconic, GWL_EXSTYLE,
        LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
        WS_EX_TRANSPARENT,
    },
};

use super::geometry::Rect;
use crate::window::{is_cloaked, is_visible};

/// What the fidelity rule looks at in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFacts {
    /// `IsWindowVisible`.
    pub visible: bool,
    /// `IsIconic`: minimised.
    pub minimised: bool,
    /// `DWMWA_CLOAKED` is not 0.
    pub cloaked: bool,
    /// The window's alpha when it is layered and `LWA_ALPHA` is in effect; `None` otherwise (not
    /// layered, per-pixel alpha, colour key).
    pub layered_alpha: Option<u8>,
}

/// Why a window in the z-order is left out of the backdrop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// `IsWindowVisible` is false.
    NotVisible,
    /// Minimised.
    Minimised,
    /// Cloaked: DWM does not compose it.
    Cloaked,
    /// Layered at alpha 0: DWM composes nothing, its thumbnail would be opaque.
    LayeredAlphaZero,
}

impl SkipReason {
    /// The reason in words, for logs.
    pub fn describe(self) -> &'static str {
        match self {
            Self::NotVisible => "not visible",
            Self::Minimised => "minimised",
            Self::Cloaked => "cloaked",
            Self::LayeredAlphaZero => {
                "layered, alpha 0 (DWM composes nothing, its thumbnail would be opaque)"
            }
        }
    }
}

impl WindowFacts {
    /// Reads the facts of window `h` (`HWND` as an integer).
    pub fn read(h: isize) -> Self {
        let hwnd = hwnd(h);
        Self {
            visible: is_visible(hwnd),
            // SAFETY: a plain call with a handle by value; a stale handle gives false.
            minimised: unsafe { IsIconic(hwnd) }.as_bool(),
            cloaked: is_cloaked(hwnd),
            layered_alpha: layered_alpha(hwnd),
        }
    }

    /// The opacity DWM composes the window with on the monitor because of its layered
    /// attributes: the alpha for `LWA_ALPHA`, 255 for everything else.
    pub fn opacity(&self) -> u8 {
        self.layered_alpha.unwrap_or(255)
    }

    /// Why the mirror must not thumbnail the window, `None` when it must.
    pub fn skip_reason(&self) -> Option<SkipReason> {
        if !self.visible {
            Some(SkipReason::NotVisible)
        } else if self.minimised {
            Some(SkipReason::Minimised)
        } else if self.cloaked {
            Some(SkipReason::Cloaked)
        } else if self.layered_alpha == Some(0) {
            Some(SkipReason::LayeredAlphaZero)
        } else {
            None
        }
    }
}

pub(crate) fn hwnd(value: isize) -> HWND {
    HWND(value as *mut c_void)
}

fn ex_style(hwnd: HWND) -> u32 {
    // SAFETY: a plain call with a handle by value; a stale handle gives 0.
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 }
}

fn layered_alpha(hwnd: HWND) -> Option<u8> {
    if ex_style(hwnd) & WS_EX_LAYERED.0 == 0 {
        return None;
    }
    let (mut key, mut alpha, mut flags) = (COLORREF(0), 0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    // SAFETY: the three out pointers are live locals. The call fails for a window that is layered
    // through `UpdateLayeredWindow` (its alpha is per pixel): then there is no `LWA_ALPHA`.
    unsafe { GetLayeredWindowAttributes(hwnd, Some(&mut key), Some(&mut alpha), Some(&mut flags)) }
        .ok()?;
    (flags.0 & LWA_ALPHA.0 != 0).then_some(alpha)
}

/// The opacity DWM composes window `h` with on the monitor ([`WindowFacts::opacity`]).
pub fn layered_opacity(h: isize) -> u8 {
    layered_alpha(hwnd(h)).unwrap_or(255)
}

/// A window that draws every pixel of its rectangle opaquely, judged from its extended styles:
/// not layered, not click-through, with a redirection bitmap. A conservative guess: a window with
/// a transparent part but none of these styles (a DWM backdrop material) counts as opaque.
pub fn is_opaque_style(ex_style: u32) -> bool {
    ex_style & (WS_EX_LAYERED.0 | WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_TRANSPARENT.0) == 0
}

/// [`is_opaque_style`] of window `h`.
pub fn is_opaque(h: isize) -> bool {
    is_opaque_style(ex_style(hwnd(h)))
}

/// The source size DWM reports for a thumbnail whose window has no surface of its own (a layered
/// window nobody ever painted, like the 16x16 message windows of Tao and winit): the generic "no
/// preview" picture, 200x109 on build 26300, whatever the window's size. Drawn into the mirror it
/// is a visible error.
pub const PLACEHOLDER_SIZE: (i32, i32) = (200, 109);

/// How far the placeholder's size may be from [`PLACEHOLDER_SIZE`]: the same build 26300 reports 200x110 on another
/// run (seen 2026-12-06, when the white square showed at the top-left corner of the bar), so the size is not exact.
const PLACEHOLDER_SLACK: i32 = 2;

/// True when `source` (what `DwmQueryThumbnailSourceSize` says) is the placeholder and the window
/// is not itself about that size (a real 200x109 window reports its own size; a window reports at
/// most its frame less the invisible resize border, 16 px).
pub fn is_placeholder(source: (i32, i32), window: Rect) -> bool {
    let near = |v: i32, to: i32| (v - to).abs() <= PLACEHOLDER_SLACK;
    near(source.0, PLACEHOLDER_SIZE.0)
        && near(source.1, PLACEHOLDER_SIZE.1)
        && ((window.width() - PLACEHOLDER_SIZE.0).abs() > 16
            || (window.height() - PLACEHOLDER_SIZE.1).abs() > 16)
}

/// A window of a bottom-to-top list with its rectangle (the part of a list entry this module
/// needs).
pub trait HasRect {
    /// The window as an integer handle.
    fn hwnd(&self) -> isize;
    /// Its rectangle.
    fn rect(&self) -> Rect;
}

/// Drops every window below the highest one that covers `visible` and is opaque: what is under an
/// opaque window cannot show in the region, and its updates (a live wallpaper, a game) would keep
/// the mirror busy for nothing. `entries` are bottom to top.
pub fn cull_occluded<E: HasRect>(
    entries: Vec<E>,
    visible: &Rect,
    opaque: impl Fn(isize) -> bool,
) -> Vec<E> {
    match entries
        .iter()
        .rposition(|e| e.rect().covers(visible) && opaque(e.hwnd()))
    {
        Some(i) => entries.into_iter().skip(i).collect(),
        None => entries,
    }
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

    fn facts() -> WindowFacts {
        WindowFacts {
            visible: true,
            minimised: false,
            cloaked: false,
            layered_alpha: None,
        }
    }

    #[test]
    fn a_plain_visible_window_is_thumbnailed_at_full_opacity() {
        assert_eq!(facts().skip_reason(), None);
        assert_eq!(facts().opacity(), 255);
    }

    #[test]
    fn every_reason_has_words() {
        assert!(SkipReason::LayeredAlphaZero.describe().contains("alpha 0"));
        assert_eq!(SkipReason::Minimised.describe(), "minimised");
    }

    #[test]
    fn windows_dwm_does_not_compose_are_skipped() {
        let hidden = WindowFacts {
            visible: false,
            ..facts()
        };
        assert_eq!(hidden.skip_reason(), Some(SkipReason::NotVisible));
        let iconic = WindowFacts {
            minimised: true,
            ..facts()
        };
        assert_eq!(iconic.skip_reason(), Some(SkipReason::Minimised));
        let cloaked = WindowFacts {
            cloaked: true,
            ..facts()
        };
        assert_eq!(cloaked.skip_reason(), Some(SkipReason::Cloaked));
        // Not visible wins over the other reasons (the order is the rule's).
        let all = WindowFacts {
            visible: false,
            minimised: true,
            cloaked: true,
            ..facts()
        };
        assert_eq!(all.skip_reason(), Some(SkipReason::NotVisible));
    }

    #[test]
    fn a_layered_window_is_skipped_at_alpha_0_and_kept_with_its_opacity_otherwise() {
        let layered = |alpha| WindowFacts {
            layered_alpha: Some(alpha),
            ..facts()
        };
        assert_eq!(layered(0).skip_reason(), Some(SkipReason::LayeredAlphaZero));
        assert_eq!(layered(0).opacity(), 0);
        for alpha in [1u8, 128, 254, 255] {
            assert_eq!(layered(alpha).skip_reason(), None);
            assert_eq!(layered(alpha).opacity(), alpha);
        }
    }

    #[test]
    fn per_pixel_alpha_and_colour_key_windows_are_shown_at_full_opacity() {
        // `layered_alpha` is None when LWA_ALPHA is not in effect: alpha 0 in the attribute of a
        // window that uses a colour key does not hide it.
        assert_eq!(facts().skip_reason(), None);
        assert_eq!(facts().opacity(), 255);
    }

    #[test]
    fn the_desktop_window_is_not_layered() {
        let desktop = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert_eq!(layered_opacity(desktop.0 as isize), 255);
    }

    #[test]
    fn the_no_preview_placeholder_is_told_from_a_real_window() {
        let tiny = r(0, 0, 16, 16);
        assert!(is_placeholder((200, 109), tiny));
        // Seen on build 26300 on 2026-12-06: the Tao windows of BetterMic and BetterCam report 200x110.
        assert!(is_placeholder((200, 110), tiny));
        assert!(!is_placeholder((200, 113), tiny) && !is_placeholder((197, 109), tiny));
        // Real windows report their own size (less the invisible border).
        assert!(!is_placeholder((2560, 1392), r(-8, -8, 2568, 1400)));
        assert!(!is_placeholder((16, 16), tiny));
        // A genuine 200x109 window (or one whose frame is that size) is not hidden.
        assert!(!is_placeholder((200, 109), r(0, 0, 200, 109)));
        assert!(!is_placeholder((200, 109), r(0, 0, 214, 117)));
    }

    #[test]
    fn styles_decide_whether_a_window_can_occlude() {
        assert!(is_opaque_style(0));
        assert!(!is_opaque_style(WS_EX_LAYERED.0));
        assert!(!is_opaque_style(WS_EX_NOREDIRECTIONBITMAP.0));
        assert!(!is_opaque_style(WS_EX_TRANSPARENT.0));
    }

    struct Entry(isize, Rect);

    impl HasRect for Entry {
        fn hwnd(&self) -> isize {
            self.0
        }
        fn rect(&self) -> Rect {
            self.1
        }
    }

    #[test]
    fn an_opaque_window_that_covers_the_region_culls_what_is_below() {
        let e = |h, l, t, rr, b| Entry(h, r(l, t, rr, b));
        let visible = r(0, 0, 100, 40);
        // Bottom to top: a full-size window, a bigger one, a partial one, an exact cover.
        let list = || {
            vec![
                e(1, 0, 0, 500, 500),
                e(2, -5, -5, 300, 300),
                e(3, 10, 0, 60, 40),
                e(4, 0, 0, 100, 40),
            ]
        };
        let hwnds = |v: Vec<Entry>| v.into_iter().map(|e| e.0).collect::<Vec<_>>();
        // Everything opaque: the topmost cover (4) hides all below it.
        assert_eq!(hwnds(cull_occluded(list(), &visible, |_| true)), vec![4]);
        // 4 is translucent: the next cover down (2) is the cut.
        assert_eq!(
            hwnds(cull_occluded(list(), &visible, |h| h != 4)),
            vec![2, 3, 4]
        );
        // Nothing both covers and is opaque: nothing is culled.
        assert_eq!(
            hwnds(cull_occluded(list(), &visible, |_| false)),
            vec![1, 2, 3, 4]
        );
        // A window that stops one pixel short does not cover.
        let short = vec![e(1, 0, 0, 99, 40), e(2, 5, 5, 20, 20)];
        assert_eq!(hwnds(cull_occluded(short, &visible, |_| true)), vec![1, 2]);
    }
}
