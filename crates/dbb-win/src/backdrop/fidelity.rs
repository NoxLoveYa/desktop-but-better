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

mod cover;

pub use cover::{cull_covered, CullTrace, Opaque};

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

/// True when `source` is bigger than the window itself could be: a thumbnail's source is at most the window's frame (the
/// invisible resize border is at most 16 px), so a bigger one is DWM's picture for a window with no surface, whatever size
/// that picture has on this build (200x109, 200x110, ... seen on 26300). Only for windows on the screen: a minimised
/// window's rectangle is not its size.
pub fn is_bigger_than_window(source: (i32, i32), window: Rect) -> bool {
    source.0 > window.width() + 16 || source.1 > window.height() + 16
}

/// A window of a bottom-to-top list with its rectangle (the part of a list entry this module
/// needs).
pub trait HasRect {
    /// The window as an integer handle.
    fn hwnd(&self) -> isize;
    /// Its rectangle.
    fn rect(&self) -> Rect;
}

/// Corner square a Windows 11 rounded window may leave uncovered, at 96 DPI. Conservative: the real radius is 8 px
/// (4 px for some windows), so a bigger square only makes the cull rarer.
const CORNER_AT_96: i32 = 16;

/// The side of the corner square [`frame_covers`] cuts out of each corner of a window's frame at `dpi`: 16 px at 96 DPI,
/// scaled. A `dpi` of 0 (unknown) counts as 96.
pub fn corner_size(dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi.min(1 << 14) };
    (CORNER_AT_96 as i64 * dpi as i64 / 96) as i32
}

/// The thickness of the border DWM draws on the edge of a window's frame at `dpi`: 1 px at 96 DPI, scaled up and rounded
/// up (a `dpi` of 0 counts as 96). The border is translucent: measured on build 26300 with two rounded windows side by
/// side, a mirror pixel on it is the border's grey at alpha 111 of 255 over what is below, so what is below shows. A
/// maximised or fullscreen window has none.
pub fn border_size(dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi.min(1 << 14) };
    ((i64::from(dpi) + 95) / 96) as i32
}

/// True when `visible` is inside `frame` and stays out of its `border` ring (the translucent edge, [`border_size`]).
pub fn inside_border(frame: &Rect, border: i32, visible: &Rect) -> bool {
    let b = border.max(0);
    frame.left + b <= visible.left
        && frame.top + b <= visible.top
        && frame.right - b >= visible.right
        && frame.bottom - b >= visible.bottom
}

/// True when a window with visible frame `frame` hides the whole of `visible`. The frame (`DWMWA_EXTENDED_FRAME_BOUNDS`)
/// leaves out the invisible resize border `GetWindowRect` has. A `square` window (maximised or fullscreen) fills its
/// frame; any other has rounded corners, so `visible` must also stay out of a `corner`-sized square at each corner of the
/// frame (`corner`: [`corner_size`], cut down to half the frame's shorter side). A frame with no area hides nothing.
pub fn frame_covers(frame: Rect, square: bool, corner: i32, visible: &Rect) -> bool {
    let (w, h) = (frame.width(), frame.height());
    if w <= 0 || h <= 0 || visible.width() <= 0 || visible.height() <= 0 {
        return false;
    }
    if !frame.covers(visible) {
        return false;
    }
    let c = if square {
        0
    } else {
        corner.min(w.min(h) / 2).max(0)
    };
    // The region is inside the frame. It touches a corner square when it reaches into both the corner's columns and
    // rows; one rectangle overlaps a corner square exactly then.
    let in_left = visible.left < frame.left + c;
    let in_right = visible.right > frame.right - c;
    let in_top = visible.top < frame.top + c;
    let in_bottom = visible.bottom > frame.bottom - c;
    !((in_left || in_right) && (in_top || in_bottom))
}

/// The place in `entries` (bottom to top) of the highest window that covers `visible` and is opaque: everything below it
/// is hidden. A window is a candidate only when its `rect()` covers `visible`; `opaque` then decides (the real test: the
/// visible frame, [`frame_covers`]).
pub fn occluder_index<E: HasRect>(
    entries: &[E],
    visible: &Rect,
    opaque: impl Fn(isize) -> bool,
) -> Option<usize> {
    entries
        .iter()
        .rposition(|e| e.rect().covers(visible) && opaque(e.hwnd()))
}

/// Drops every window below the highest one that covers `visible` and is opaque ([`occluder_index`]): what is under an
/// opaque window cannot show in the region, and its updates (a live wallpaper, a game) would keep the mirror busy for
/// nothing. `entries` are bottom to top.
pub fn cull_occluded<E: HasRect>(
    entries: Vec<E>,
    visible: &Rect,
    opaque: impl Fn(isize) -> bool,
) -> Vec<E> {
    match occluder_index(&entries, visible, opaque) {
        Some(i) => entries.into_iter().skip(i).collect(),
        None => entries,
    }
}

#[cfg(test)]
mod tests;
