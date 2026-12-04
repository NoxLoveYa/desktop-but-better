//! LB2b-1: how far a window's DWM shadow reaches beyond `GetWindowRect`, and so how far each
//! thumbnail's `rcSource` is grown. A thumbnail whose source extends past the window rectangle
//! draws the window's own DWM shadow there (`docs/live-backdrop.md`, "Shadows and animations"),
//! so the mirror needs no synthetic shadow.
//!
//! The margin is the measured reach (96 DPI, left / top / right / bottom, measured from
//! `GetWindowRect` on a white backdrop by `selftest/shadow_reach.rs`: inactive window 35 / 13 /
//! 36 / 70 px, **active window 38 / 30 / 38 / 72 px**: an active window's top shadow is more than
//! twice as tall) with headroom, scaled by the window's DPI.

use windows::Win32::UI::HiDpi::GetDpiForWindow;

use crate::windows_set::{hwnd, Rect};

/// A distance per side, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margin {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Margin {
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

/// Shadow reach beyond `GetWindowRect` at 96 DPI, with headroom over the measured (active window)
/// 38 / 30 / 38 / 72 px. The design note's 48 / 16 / 48 / 88 was too short at the top for an
/// active window (LB2b-1 measured 30 px).
pub const SHADOW_MARGIN_96: Margin = Margin {
    left: 48,
    top: 40,
    right: 48,
    bottom: 88,
};

/// The margin at `dpi` (0 counts as 96): every side scaled by `dpi / 96`, rounded up.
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

/// `LB_SHADOW=0` keeps the LB2 layout (the window rectangle, no shadow): the negative control
/// of the shadow test. Read once.
fn shadows_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LB_SHADOW").map_or(true, |v| v != "0"))
}

/// The DPI of window `h` (0 when the window is gone).
pub fn window_dpi(h: isize) -> u32 {
    unsafe { GetDpiForWindow(hwnd(h)) }
}

/// The margin to use for the window `h`: its DPI's shadow reach, zero with `LB_SHADOW=0`.
pub fn window_margin(h: isize) -> Margin {
    if !shadows_on() {
        return Margin::ZERO;
    }
    shadow_margin(window_dpi(h))
}

/// The rectangle of window `h` (at `rect`) together with its shadow.
pub fn reach(h: isize, rect: Rect) -> Rect {
    window_margin(h).grow(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_margin_at_96_dpi_is_the_table() {
        assert_eq!(shadow_margin(96), SHADOW_MARGIN_96);
        assert_eq!(shadow_margin(0), SHADOW_MARGIN_96);
    }

    #[test]
    fn the_margin_scales_with_dpi_and_rounds_up() {
        // 125 %, 150 %, 200 %: 48 / 40 / 48 / 88.
        assert_eq!(
            shadow_margin(120),
            Margin { left: 60, top: 50, right: 60, bottom: 110 }
        );
        assert_eq!(
            shadow_margin(144),
            Margin { left: 72, top: 60, right: 72, bottom: 132 }
        );
        assert_eq!(
            shadow_margin(192),
            Margin { left: 96, top: 80, right: 96, bottom: 176 }
        );
        assert_eq!(
            shadow_margin(96),
            Margin { left: 48, top: 40, right: 48, bottom: 88 }
        );
        // A DPI that does not divide evenly: rounded up, never down.
        let m = shadow_margin(106);
        assert!(m.left * 96 >= 48 * 106 && m.bottom * 96 >= 88 * 106);
        assert!(m.left * 96 < 48 * 106 + 96 && m.bottom * 96 < 88 * 106 + 96);
    }

    #[test]
    fn growing_a_rectangle_adds_the_margin_per_side() {
        let r = Rect {
            left: 100,
            top: 50,
            right: 300,
            bottom: 150,
        };
        let g = SHADOW_MARGIN_96.grow(r);
        assert_eq!(
            g,
            Rect {
                left: 52,
                top: 10,
                right: 348,
                bottom: 238
            }
        );
        assert_eq!(Margin::ZERO.grow(r), r);
    }
}
