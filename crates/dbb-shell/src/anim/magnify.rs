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
/// scale 1 [U: tune]. The default of `dock.magnify_spread` and its range.
pub const INFLUENCE_PITCHES: f32 = 2.5;
pub const MIN_SPREAD: f32 = 1.5;
pub const MAX_SPREAD: f32 = 4.0;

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
    #[cfg(test)]
    pub fn new(max_scale: f32, pitch: f32) -> Self {
        Self::with_spread(max_scale, pitch, INFLUENCE_PITCHES)
    }

    /// [`Magnify::new`] with the radius of influence `spread` pitches (`dock.magnify_spread`), clamped to
    /// [`MIN_SPREAD`]..=[`MAX_SPREAD`].
    pub fn with_spread(max_scale: f32, pitch: f32, spread: f32) -> Self {
        let spread = if spread.is_finite() {
            spread.clamp(MIN_SPREAD, MAX_SPREAD)
        } else {
            INFLUENCE_PITCHES
        };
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
            radius: pitch * spread,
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
    #[cfg(test)]
    pub fn fill(&self, cursor: f32, centres: &[f32], out: &mut [f32]) {
        debug_assert_eq!(centres.len(), out.len());
        for (scale, centre) in out.iter_mut().zip(centres) {
            *scale = self.scale(cursor - centre);
        }
    }
}

#[cfg(test)]
mod tests;
