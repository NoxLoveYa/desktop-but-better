//! The glass silhouette as a rounded box centred in its window. Pure geometry, no GPU: the
//! hit test (what a click can grab) and the scheme measurement (which backdrop pixels lie
//! under the glass, see [`scheme::mean_luma`](crate::scheme::mean_luma)) both ask it the same
//! question, so the glass has one definition of "on the glass".
//!
//! The window is the glass plus a frame (the margin, shadow and blur reach), and the glass sits
//! in the middle of it.

use crate::GlassParams;

/// The rounded box of the glass: half extents and corner radius, in px.
///
/// ```
/// use dbb_glass::Shape;
///
/// // A 400x160 glass with a 60 px corner radius in a 536x296 window (a 68 px frame).
/// let dock = Shape { half_w: 200.0, half_h: 80.0, radius: 60.0 };
/// let (w, h) = (536, 296);
/// assert!(dock.contains_pixel(268, 148, w, h)); // the centre
/// assert!(!dock.contains_pixel(0, 0, w, h)); // the frame is not glass
/// assert!(!dock.contains_pixel(68, 68, w, h)); // the corner of the bounding box is cut away
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Half the width.
    pub half_w: f32,
    /// Half the height.
    pub half_h: f32,
    /// Corner radius (clamped to the half extents when measured).
    pub radius: f32,
}

impl Shape {
    /// The silhouette of a glass: its size and corner radius.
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
    /// lies on the glass, judged at the pixel centre with half a pixel of slack so the
    /// anti-aliased rim still counts.
    pub fn contains_pixel(&self, x: i32, y: i32, client_w: u32, client_h: u32) -> bool {
        let dx = x as f32 + 0.5 - (client_w / 2) as f32;
        let dy = y as f32 + 0.5 - (client_h / 2) as f32;
        self.sdf(dx, dy) <= 0.5
    }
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
        assert!((DOCK.sdf(0.0, -90.0) - 10.0).abs() < 1e-4);
    }

    #[test]
    fn corners_are_cut_off() {
        // The bounding-box corner is outside a rounded box; the arc centre is well inside.
        assert!(DOCK.sdf(199.0, 79.0) > 0.0);
        assert!(DOCK.sdf(140.0, 20.0) < 0.0);
        // On the arc at 45 degrees from its centre (140, 20): 60 px away.
        let d = 60.0 / 2.0f32.sqrt();
        assert!(DOCK.sdf(140.0 + d, 20.0 + d).abs() < 1e-3);
    }

    #[test]
    fn an_oversized_radius_makes_a_pill() {
        let pill = Shape {
            radius: 1000.0,
            ..DOCK
        };
        assert!(pill.sdf(200.0, 0.0).abs() < 1e-4);
        assert!(pill.sdf(0.0, 80.0).abs() < 1e-4);
    }

    #[test]
    fn pixels_of_a_window_with_a_stage_frame() {
        // 400x160 glass in a 536x296 window (68 px frame).
        let (w, h) = (536, 296);
        assert!(DOCK.contains_pixel(268, 148, w, h));
        // Frame pixels do not belong to the glass.
        assert!(!DOCK.contains_pixel(0, 0, w, h));
        assert!(!DOCK.contains_pixel(60, 148, w, h));
        assert!(!DOCK.contains_pixel(268, 60, w, h));
        // First and last glass columns on the middle row.
        assert!(DOCK.contains_pixel(68, 148, w, h));
        assert!(DOCK.contains_pixel(467, 148, w, h));
        assert!(!DOCK.contains_pixel(66, 148, w, h));
        assert!(!DOCK.contains_pixel(469, 148, w, h));
        // The corner of the glass's bounding box is cut away.
        assert!(!DOCK.contains_pixel(68, 68, w, h));
    }
}
