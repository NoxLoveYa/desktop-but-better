//! What an opaque window hides, read from the OS: the guesses of the occlusion cull ([`window_is_opaque`]) and the shape
//! the union cull covers with ([`cover_shape`]).

use std::ffi::c_void;

use windows::Win32::{
    Foundation::RECT,
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE},
        Gdi::{GetWindowRgnBox, RGN_ERROR},
    },
};

use super::{drawn_dpi, frame_bounds, is_square, judged_frame, window_rect, Judged, RegionScreen};
use crate::backdrop::{
    fidelity::{border_size, corner_size, hwnd, is_opaque, Opaque},
    geometry::Rect,
};

/// The system backdrop type of window `h` (`DWMWA_SYSTEMBACKDROP_TYPE`), `None` when DWM does not answer.
fn system_backdrop_type(h: isize) -> Option<i32> {
    let mut value = 0i32;
    // SAFETY: `value` is a live local and the size passed is that of an `i32`, which is what the attribute writes.
    unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            DWMWA_SYSTEMBACKDROP_TYPE,
            &mut value as *mut i32 as *mut c_void,
            std::mem::size_of::<i32>() as u32,
        )
    }
    .ok()?;
    Some(value)
}

/// True when window `h` has a window region (`SetWindowRgn`): it is not a rectangle, and DWM does not draw what is
/// outside the region.
fn has_region(h: isize) -> bool {
    let mut r = RECT::default();
    // SAFETY: `r` is a live local the call writes into; a stale handle gives an error type.
    let kind = unsafe { GetWindowRgnBox(hwnd(h), &mut r) };
    kind != RGN_ERROR
}

/// True when DWM draws the acrylic backdrop (the system backdrop type "transient window"), which lets what is behind the
/// window show through.
fn blurs_what_is_behind(h: isize) -> bool {
    system_backdrop_type(h) == Some(DWMSBT_TRANSIENTWINDOW.0)
}

/// A window that draws every pixel of its frame opaquely, as far as the OS tells: not layered, not click-through,
/// with a redirection bitmap ([`is_opaque`]), no window region, and no acrylic backdrop. A guess: a window whose frame
/// is extended over its whole client area (`DwmExtendFrameIntoClientArea`), one that blurs what is behind it
/// (`DwmEnableBlurBehindWindow`, `SetWindowCompositionAttribute`) or one that uses the host backdrop brush shows through
/// and cannot be told from an opaque one (DWM has no getter for these), and a program that draws transparent pixels into
/// a plain surface is counted opaque.
pub fn window_is_opaque(h: isize) -> bool {
    is_opaque(h) && !has_region(h) && !blurs_what_is_behind(h)
}

/// What window `j` hides of `visible`, for [`cull_covered`](crate::backdrop::fidelity::cull_covered): its visible frame
/// ([`judged_frame`]), the corner squares it leaves open and the translucent border on the edge of its frame (both 0 for a
/// maximised or fullscreen window, else [`corner_size`] and [`border_size`] at [`drawn_dpi`]: the rules of the
/// single-window cull). `None` for a window that hides nothing for sure: `not_a_cover` says it fades, moves or has no
/// content in the mirror, its frame is unknown or misses `visible`, or it is not opaque.
pub(super) fn cover_shape(
    j: &Judged,
    visible: &Rect,
    screen: Option<&RegionScreen>,
    not_a_cover: &dyn Fn(isize) -> bool,
) -> Option<Opaque> {
    let h = j.entry.hwnd;
    if not_a_cover(h) {
        return None;
    }
    let frame = judged_frame(frame_bounds(h), || window_rect(h), screen.map(|s| &s.rect))?;
    // A frame that misses the region hides nothing in it: the opacity questions are not asked.
    frame.intersect(visible)?;
    if !window_is_opaque(h) {
        return None;
    }
    let drawn = drawn_dpi(j.dpi, screen);
    let (corner, border) = if is_square(j.zoomed, &frame, screen) {
        (0, 0)
    } else {
        (corner_size(drawn), border_size(drawn))
    };
    Some(Opaque {
        frame,
        corner,
        border,
    })
}
