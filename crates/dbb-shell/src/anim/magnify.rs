//! The magnification curve (docs/visual-design.md 1): the scale of an icon as a function of the distance of
//! the cursor from the icon's centre. The icon under the cursor grows most, neighbours less with distance,
//! none past the radius of influence. Pure; the dock layout (W7a) turns the scales into sizes and
//! positions.
//!
//! The distance is measured to the icon's **rest** centre (its place with every scale at 1), not to its
//! magnified centre: that keeps the profile from feeding back into itself, and it is symmetric around the
//! cursor.

/// The setting's default (`dock.magnification`, max scale) and its range.
pub const DEFAULT_MAGNIFICATION: f32 = 1.6;
pub const MIN_MAGNIFICATION: f32 = 1.1;
pub const MAX_MAGNIFICATION: f32 = 2.0;
/// Radius of influence in icon pitches (icon plus gap): icons farther than this from the cursor stay at
/// scale 1 [U: tune].
pub const INFLUENCE_PITCHES: f32 = 2.5;

/// What the curve needs, in the dock's units (physical pixels, any unit that is the same for all three).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Magnify {
    /// The scale at distance 0, clamped to [`MIN_MAGNIFICATION`]..=[`MAX_MAGNIFICATION`].
    pub max_scale: f32,
    /// The distance beyond which the scale is 1.
    pub radius: f32,
}

impl Magnify {
    /// `max_scale` from the setting; `pitch`: the distance between two neighbouring icon centres at rest.
    pub fn new(max_scale: f32, pitch: f32) -> Self {
        let max_scale = if max_scale.is_finite() {
            max_scale.clamp(MIN_MAGNIFICATION, MAX_MAGNIFICATION)
        } else {
            DEFAULT_MAGNIFICATION
        };
        let pitch = if pitch.is_finite() {
            pitch.max(1.0)
        } else {
            1.0
        };
        Self {
            max_scale,
            radius: pitch * INFLUENCE_PITCHES,
        }
    }

    /// The scale of an icon whose rest centre is `distance` from the cursor (the sign does not matter):
    /// `max_scale` at 0, falling along a cosine bell (smooth at both ends, no kink at the edge) to 1 at
    /// `radius` and beyond. Monotonic in the distance.
    pub fn scale(&self, distance: f32) -> f32 {
        // `min` ignores a NaN: a distance that is not a number gives the rest scale.
        let u = (distance.abs() / self.radius).min(1.0);
        1.0 + (self.max_scale - 1.0) * 0.5 * (1.0 + (std::f32::consts::PI * u).cos())
    }

    /// The scales of all icons for a cursor at `cursor`, into `out` (no allocation): `out[i]` for the icon
    /// with rest centre `centres[i]`. Both slices must have the same length.
    pub fn fill(&self, cursor: f32, centres: &[f32], out: &mut [f32]) {
        debug_assert_eq!(centres.len(), out.len());
        for (scale, centre) in out.iter_mut().zip(centres) {
            *scale = self.scale(cursor - centre);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PITCH: f32 = 56.0;

    fn curve() -> Magnify {
        Magnify::new(DEFAULT_MAGNIFICATION, PITCH)
    }

    #[test]
    fn the_icon_under_the_cursor_grows_most_by_the_setting() {
        let m = curve();
        assert!((m.scale(0.0) - 1.6).abs() < 1e-6);
        assert!(m.scale(0.0) > m.scale(1.0));
        assert!(m.scale(PITCH) > 1.0 && m.scale(PITCH) < m.scale(0.0));
    }

    #[test]
    fn the_profile_is_symmetric() {
        let m = curve();
        for i in 0..=300 {
            let d = i as f32;
            assert_eq!(m.scale(d), m.scale(-d));
        }
        // Around a cursor between two icons that are symmetric about it.
        let centres = [100.0, 200.0, 300.0, 400.0];
        let mut out = [0.0; 4];
        m.fill(250.0, &centres, &mut out);
        assert!((out[1] - out[2]).abs() < 1e-6);
        assert!((out[0] - out[3]).abs() < 1e-6);
        assert!(out[1] > out[0]);
    }

    #[test]
    fn the_scale_falls_with_the_distance_and_ends_at_1() {
        let m = curve();
        let mut last = f32::MAX;
        for i in 0..=400 {
            let s = m.scale(i as f32);
            assert!(s <= last + 1e-6, "monotonic at {i}");
            assert!((1.0..=1.6 + 1e-6).contains(&s));
            last = s;
        }
        assert_eq!(m.scale(m.radius), 1.0);
        assert_eq!(m.scale(m.radius * 3.0), 1.0);
        assert_eq!(m.scale(f32::INFINITY), 1.0);
    }

    #[test]
    fn the_amount_follows_the_setting_inside_its_range() {
        assert!((Magnify::new(1.3, PITCH).scale(0.0) - 1.3).abs() < 1e-6);
        assert!((Magnify::new(2.0, PITCH).scale(0.0) - 2.0).abs() < 1e-6);
        // Out of range, or not a number: clamped, never below the lowest.
        assert!((Magnify::new(9.5, PITCH).scale(0.0) - 2.0).abs() < 1e-6);
        assert!((Magnify::new(0.2, PITCH).scale(0.0) - 1.1).abs() < 1e-6);
        assert!((Magnify::new(f32::NAN, PITCH).scale(0.0) - 1.6).abs() < 1e-6);
    }

    #[test]
    fn the_cursor_between_two_icons_picks_the_nearer() {
        let m = curve();
        let centres = [0.0, PITCH, 2.0 * PITCH];
        let mut out = [0.0; 3];
        m.fill(PITCH * 0.9, &centres, &mut out);
        assert!(out[1] > out[0] && out[1] > out[2]);
        // The cursor is 0.9 pitch from the first icon and 1.1 from the third.
        assert!(out[0] > out[2]);
    }
}
