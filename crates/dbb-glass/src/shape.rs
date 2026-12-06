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
mod tests;
