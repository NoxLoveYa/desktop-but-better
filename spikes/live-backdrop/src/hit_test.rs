//! Click-through outside the glass shape (copied in spirit from glass-preview's
//! `hit_test.rs` and `shape.rs`, our own code).
//!
//! The glass window is the glass plus its draw margin. Clicks on the margin must reach the
//! window underneath, so the window answers `WM_NCHITTEST` with `HTTRANSPARENT` for every
//! pixel outside the glass shape. LB1 checks that a scripted click in the margin reaches the
//! stage.

use std::sync::atomic::{AtomicU32, Ordering};

use glass_shader::params::GlassParams;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{GetClientRect, WM_NCHITTEST},
    },
};

/// The glass silhouette: a rounded box centred in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub half_w: f32,
    pub half_h: f32,
    pub radius: f32,
}

impl Shape {
    pub fn from_params(p: &GlassParams) -> Self {
        Self {
            half_w: p.size_px[0] / 2.0,
            half_h: p.size_px[1] / 2.0,
            radius: p.corner_radius_px,
        }
    }

    /// Signed distance in px from the silhouette, negative inside, for a point given as its
    /// offset from the glass centre.
    pub fn sdf(&self, dx: f32, dy: f32) -> f32 {
        let r = self.radius.clamp(0.0, self.half_w.min(self.half_h));
        let qx = dx.abs() - (self.half_w - r);
        let qy = dy.abs() - (self.half_h - r);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    }

    /// True when pixel `(x, y)` of a `client_w` x `client_h` window (glass centred in it)
    /// lies on the glass, with half a pixel of slack so the anti-aliased rim counts.
    pub fn contains_pixel(&self, x: i32, y: i32, client_w: u32, client_h: u32) -> bool {
        let dx = x as f32 + 0.5 - (client_w / 2) as f32;
        let dy = y as f32 + 0.5 - (client_h / 2) as f32;
        self.sdf(dx, dy) <= 0.5
    }
}

/// Arbitrary id of our subclass.
const SUBCLASS_ID: usize = 0x6c62_6b64;

/// `HTTRANSPARENT`: "treat this point as not part of the window".
const HTTRANSPARENT: isize = -1;

static HALF_W: AtomicU32 = AtomicU32::new(0);
static HALF_H: AtomicU32 = AtomicU32::new(0);
static RADIUS: AtomicU32 = AtomicU32::new(0);

fn shape() -> Shape {
    Shape {
        half_w: f32::from_bits(HALF_W.load(Ordering::Relaxed)),
        half_h: f32::from_bits(HALF_H.load(Ordering::Relaxed)),
        radius: f32::from_bits(RADIUS.load(Ordering::Relaxed)),
    }
}

/// Installs the hit test on the glass window and tells it the silhouette.
pub fn install(hwnd: HWND, shape: Shape) -> Result<(), String> {
    HALF_W.store(shape.half_w.to_bits(), Ordering::Relaxed);
    HALF_H.store(shape.half_h.to_bits(), Ordering::Relaxed);
    RADIUS.store(shape.radius.to_bits(), Ordering::Relaxed);
    unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0) }
        .ok()
        .map_err(|e| format!("SetWindowSubclass: {e}"))
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        // lParam: screen coordinates, signed 16 bit each (physical pixels: per-monitor v2).
        let mut p = POINT {
            x: i32::from(lparam.0 as i16),
            y: i32::from((lparam.0 >> 16) as i16),
        };
        let mut client = RECT::default();
        let converted = unsafe { ScreenToClient(hwnd, &mut p) }.as_bool()
            && unsafe { GetClientRect(hwnd, &mut client) }.is_ok();
        if converted {
            let (w, h) = (
                (client.right - client.left).max(0) as u32,
                (client.bottom - client.top).max(0) as u32,
            );
            if !shape().contains_pixel(p.x, p.y, w, h) {
                return LRESULT(HTTRANSPARENT);
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCK: Shape = Shape {
        half_w: 200.0,
        half_h: 80.0,
        radius: 60.0,
    };

    #[test]
    fn sdf_is_signed_and_exact_on_the_straight_parts() {
        assert!((DOCK.sdf(0.0, 0.0) + 80.0).abs() < 1e-4);
        assert!(DOCK.sdf(200.0, 0.0).abs() < 1e-4);
        assert!((DOCK.sdf(210.0, 0.0) - 10.0).abs() < 1e-4);
    }

    #[test]
    fn corners_are_cut_off() {
        assert!(DOCK.sdf(199.0, 79.0) > 0.0);
        assert!(DOCK.sdf(140.0, 20.0) < 0.0);
    }

    #[test]
    fn margin_pixels_are_not_glass() {
        // 400x160 glass in a 436x196 window (18 px margin).
        let (w, h) = (436, 196);
        assert!(DOCK.contains_pixel(218, 98, w, h));
        assert!(!DOCK.contains_pixel(0, 0, w, h));
        assert!(!DOCK.contains_pixel(10, 98, w, h));
        assert!(DOCK.contains_pixel(18, 98, w, h));
        assert!(!DOCK.contains_pixel(18, 18, w, h));
    }

    #[test]
    fn shape_follows_the_params() {
        let p = GlassParams {
            size_px: [300.0, 100.0],
            corner_radius_px: 34.0,
            ..GlassParams::default()
        };
        assert_eq!(
            Shape::from_params(&p),
            Shape {
                half_w: 150.0,
                half_h: 50.0,
                radius: 34.0
            }
        );
    }
}
