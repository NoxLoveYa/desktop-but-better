//! What an opaque window hides, read from the OS: the guesses of the occlusion cull ([`window_is_opaque`]) and the shape
//! the union cull covers with ([`cover_shape`]).

use std::ffi::c_void;

use windows::Win32::{
    Foundation::RECT,
    Graphics::{
        Dwm::{
            DwmGetWindowAttribute, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
            DWMWA_USE_HOSTBACKDROPBRUSH, DWMWINDOWATTRIBUTE,
        },
        Gdi::{GetWindowRgnBox, RGN_ERROR},
    },
};

use super::{drawn_dpi, frame_bounds, is_square, judged_frame, window_rect, RegionScreen};
use crate::backdrop::fidelity::{border_size, corner_size, hwnd, is_opaque, Opaque};

/// A DWM attribute of window `h` that is a 32-bit value, `None` when DWM does not answer.
fn dwm_value(h: isize, attribute: DWMWINDOWATTRIBUTE) -> Option<i32> {
    let mut value = 0i32;
    // SAFETY: `value` is a live local and the size passed is that of an `i32`, which is what these attributes write.
    unsafe {
        DwmGetWindowAttribute(
            hwnd(h),
            attribute,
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

/// True when DWM draws a material that lets what is behind the window show through: the acrylic backdrop (the system
/// backdrop type "transient window") or the host backdrop brush. The Mica types sample the wallpaper, not the windows.
fn blurs_what_is_behind(h: isize) -> bool {
    dwm_value(h, DWMWA_SYSTEMBACKDROP_TYPE) == Some(DWMSBT_TRANSIENTWINDOW.0)
        || dwm_value(h, DWMWA_USE_HOSTBACKDROPBRUSH).is_some_and(|on| on != 0)
}

/// A window that draws every pixel of its frame opaquely, as far as the OS tells: not layered, not click-through,
/// with a redirection bitmap ([`is_opaque`]), no window region, and no acrylic or host backdrop. A guess: a window
/// whose frame is extended over its whole client area (`DwmExtendFrameIntoClientArea`) or that blurs what is behind
/// it with `DwmEnableBlurBehindWindow` shows through and cannot be told from an opaque one (DWM has no getter for
/// either), and a program that draws transparent pixels into a plain surface is counted opaque.
pub fn window_is_opaque(h: isize) -> bool {
    is_opaque(h) && !has_region(h) && !blurs_what_is_behind(h)
}

/// What window `h` (of DPI `dpi`) hides, for [`cull_covered`](crate::backdrop::fidelity::cull_covered): its visible frame
/// ([`judged_frame`]), the corner squares it leaves open and the translucent border on the edge of its frame (both 0 for a
/// maximised or fullscreen window, else [`corner_size`] and [`border_size`] at [`drawn_dpi`]: the rules of the
/// single-window cull). `None` for a window that hides nothing for sure: `not_a_cover` says it fades, moves or has no
/// content in the mirror, it is not opaque, or its frame is unknown.
pub(super) fn cover_shape(
    h: isize,
    dpi: u32,
    screen: Option<&RegionScreen>,
    not_a_cover: &dyn Fn(isize) -> bool,
) -> Option<Opaque> {
    if not_a_cover(h) || !window_is_opaque(h) {
        return None;
    }
    let frame = judged_frame(frame_bounds(h), || window_rect(h), screen.map(|s| &s.rect))?;
    let drawn = drawn_dpi(dpi, screen);
    let (corner, border) = if is_square(h, &frame, screen) {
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
