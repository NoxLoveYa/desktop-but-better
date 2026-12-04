//! Light/dark scheme of the veil.
//!
//! `Auto` follows the backdrop under the glass: the mean luma is measured on the CPU when
//! the backdrop changes (never per frame), a hysteresis keeps a noisy luma from flipping the
//! scheme, and the flip is a short cross-fade of the `scheme` float. `Light` and `Dark` pin
//! it. The state machine here has no clock of its own: callers pass `Instant`s, and a
//! fade is only "running" until its last frame has been drawn, so nothing keeps ticking.
//!
//! The pieces: [`mean_luma`] measures the backdrop under a [`Shape`], [`SchemeState`] turns
//! measurements and the user's [`SchemeMode`] into the `scheme` value to put in
//! `GlassParams::scheme`, and [`glyph_level`] gives the matching colour for text drawn on the
//! glass.
//!
//! ```
//! use std::time::{Duration, Instant};
//! use dbb_glass::{scheme::FADE, SchemeMode, SchemeState};
//!
//! let t0 = Instant::now();
//! let mut scheme = SchemeState::new(1.0);
//!
//! // Auto has nothing to follow until a luma is measured.
//! assert!(!scheme.retarget(SchemeMode::Auto, t0));
//! scheme.measure(0.2); // a dark backdrop
//! assert!(scheme.retarget(SchemeMode::Auto, t0)); // the first choice is taken at once
//! assert_eq!(scheme.value(), 0.0);
//!
//! // Hysteresis: 0.5 lies between 0.45 and 0.55, so the scheme does not flip.
//! scheme.measure(0.5);
//! assert!(!scheme.retarget(SchemeMode::Auto, t0));
//!
//! // A clearly light backdrop starts a cross-fade, halfway after half of FADE.
//! scheme.measure(0.8);
//! assert!(scheme.retarget(SchemeMode::Auto, t0));
//! assert!(scheme.animating());
//! scheme.advance(t0 + Duration::from_millis(125));
//! assert!((scheme.value() - 0.5).abs() < 1e-6);
//! scheme.advance(t0 + FADE);
//! assert_eq!(scheme.value(), 1.0);
//! assert!(!scheme.animating());
//! ```

use std::time::{Duration, Instant};

use crate::shape::Shape;

/// Where the veil's light/dark scheme comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemeMode {
    /// Follows the mean luma of the backdrop under the glass (hysteresis, cross-fade).
    Auto,
    /// Pinned to the light scheme (`scheme` 1).
    Light,
    /// Pinned to the dark scheme (`scheme` 0).
    Dark,
}

impl SchemeMode {
    /// Every mode, in the order a UI lists them.
    pub const ALL: [SchemeMode; 3] = [SchemeMode::Auto, SchemeMode::Light, SchemeMode::Dark];

    /// The name used in `settings.json` and in the panel.
    pub fn name(self) -> &'static str {
        match self {
            SchemeMode::Auto => "auto",
            SchemeMode::Light => "light",
            SchemeMode::Dark => "dark",
        }
    }

    /// The mode with this `name`, if any.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// Glyph colour on the light scheme (L 26 of 255, "near black, L <= 30") and on the dark one
/// (L 240, "near white, L >= 235"); `docs/liquid-glass-look.md`, "Content on glass".
const GLYPH_ON_LIGHT: f32 = 26.0 / 255.0;
const GLYPH_ON_DARK: f32 = 240.0 / 255.0;

/// Solid grey of the label's glyphs for a scheme value (1 light, 0 dark); the two scheme
/// colours, blended while the scheme cross-fades. Not a blended effect: the glyphs stay a
/// flat colour.
pub fn glyph_level(scheme: f32) -> f32 {
    let s = scheme.clamp(0.0, 1.0);
    GLYPH_ON_DARK + (GLYPH_ON_LIGHT - GLYPH_ON_DARK) * s
}

/// Auto goes dark when the luma falls below this (and was light).
pub const DARK_BELOW: f32 = 0.45;
/// Auto goes light when the luma rises above this (and was dark).
pub const LIGHT_ABOVE: f32 = 0.55;
/// Cross-fade time of a scheme flip.
pub const FADE: Duration = Duration::from_millis(250);

/// Most pixels the luma measurement looks at; a big glass is sampled on a grid.
const MAX_SAMPLES: f32 = 16384.0;

/// Mean Rec. 709 luma (0..1, display values) of the backdrop pixels under the glass shape.
/// `bgra` is the window-sized capture, the glass is centred in it. `None` when the shape
/// covers no pixel.
pub fn mean_luma(bgra: &[u8], size: [u32; 2], shape: Shape) -> Option<f32> {
    let [w, h] = size;
    if bgra.len() < (w as usize) * (h as usize) * 4 || w == 0 || h == 0 {
        return None;
    }
    let area = (shape.half_w * 2.0) * (shape.half_h * 2.0);
    let step = (area / MAX_SAMPLES).sqrt().ceil().max(1.0) as i32;
    let (cx, cy) = ((w / 2) as i32, (h / 2) as i32);
    let (rx, ry) = (shape.half_w.ceil() as i32, shape.half_h.ceil() as i32);
    let (mut sum, mut n) = (0.0f64, 0u32);
    let mut y = (cy - ry).max(0);
    while y < (cy + ry).min(h as i32) {
        let mut x = (cx - rx).max(0);
        while x < (cx + rx).min(w as i32) {
            if shape.contains_pixel(x, y, w, h) {
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                let (b, g, r) = (
                    f64::from(bgra[i]),
                    f64::from(bgra[i + 1]),
                    f64::from(bgra[i + 2]),
                );
                sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
                n += 1;
            }
            x += step;
        }
        y += step;
    }
    (n > 0).then(|| (sum / f64::from(n) / 255.0) as f32)
}

/// Auto decision with hysteresis. `previous` is the last decision (`true` = light); the
/// first measurement has no history and splits at 0.5.
pub fn decide(previous: Option<bool>, luma: f32) -> bool {
    match previous {
        None => luma >= 0.5,
        Some(true) => luma >= DARK_BELOW,
        Some(false) => luma > LIGHT_ABOVE,
    }
}

struct Fade {
    from: f32,
    to: f32,
    start: Instant,
}

/// The scheme value being drawn, the auto decision behind it and the cross-fade between
/// two values.
pub struct SchemeState {
    luma: Option<f32>,
    /// The auto decision; `None` until a luma was measured.
    light: Option<bool>,
    /// The scheme as drawn right now, 0 dark .. 1 light.
    value: f32,
    /// Where `value` is heading; `None` until something chose a scheme.
    target: Option<f32>,
    fade: Option<Fade>,
}

impl SchemeState {
    /// A state drawing `value` (1 light, 0 dark) with nothing measured yet.
    pub fn new(value: f32) -> Self {
        Self {
            luma: None,
            light: None,
            value,
            target: None,
            fade: None,
        }
    }

    /// The scheme to draw now.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// The last measured backdrop luma.
    pub fn luma(&self) -> Option<f32> {
        self.luma
    }

    /// What auto currently decides (`true` = light), once a luma is known.
    pub fn auto_light(&self) -> Option<bool> {
        self.light
    }

    /// A fade is in progress: the caller owes it more frames until `advance` says it is done.
    pub fn animating(&self) -> bool {
        self.fade.is_some()
    }

    /// Records a new backdrop luma and updates the auto decision.
    pub fn measure(&mut self, luma: f32) {
        self.luma = Some(luma);
        self.light = Some(decide(self.light, luma));
    }

    /// The scheme value `mode` asks for: 1 light, 0 dark; `None` for auto until a backdrop
    /// luma has been measured. The one mapping from mode to value (the self-test uses it too).
    pub fn wanted(&self, mode: SchemeMode) -> Option<f32> {
        match mode {
            SchemeMode::Light => Some(1.0),
            SchemeMode::Dark => Some(0.0),
            SchemeMode::Auto => self.light.map(|l| if l { 1.0 } else { 0.0 }),
        }
    }

    /// Points the scheme at what `mode` asks for. The very first target is taken at once
    /// (nothing to cross-fade from); later changes start a fade from the current value.
    /// Returns true when `value` or the fade changed, so the caller redraws.
    pub fn retarget(&mut self, mode: SchemeMode, now: Instant) -> bool {
        let Some(want) = self.wanted(mode) else {
            return false;
        };
        if self.target == Some(want) {
            return false;
        }
        let first = self.target.is_none();
        self.target = Some(want);
        if first {
            self.value = want;
            self.fade = None;
        } else {
            self.fade = Some(Fade {
                from: self.value,
                to: want,
                start: now,
            });
        }
        true
    }

    /// Moves `value` to where the fade is at `now`; the fade ends with its last step.
    /// Returns true when `value` changed.
    pub fn advance(&mut self, now: Instant) -> bool {
        let Some(fade) = &self.fade else {
            return false;
        };
        let t = (now.saturating_duration_since(fade.start).as_secs_f32() / FADE.as_secs_f32())
            .clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let next = fade.from + (fade.to - fade.from) * eased;
        let done = t >= 1.0;
        let changed = (next - self.value).abs() > 1e-6;
        self.value = if done { fade.to } else { next };
        if done {
            self.fade = None;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLASS: Shape = Shape {
        half_w: 20.0,
        half_h: 10.0,
        radius: 10.0,
    };

    fn flat(w: u32, h: u32, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat((w * h) as usize)
    }

    #[test]
    fn mean_luma_of_flat_greys() {
        let (w, h) = (80, 60);
        let l = mean_luma(&flat(w, h, [255, 255, 255, 255]), [w, h], GLASS).unwrap();
        assert!((l - 1.0).abs() < 1e-4, "{l}");
        let l = mean_luma(&flat(w, h, [0, 0, 0, 255]), [w, h], GLASS).unwrap();
        assert!(l.abs() < 1e-6);
        let l = mean_luma(&flat(w, h, [128, 128, 128, 255]), [w, h], GLASS).unwrap();
        assert!((l - 128.0 / 255.0).abs() < 1e-3, "{l}");
    }

    #[test]
    fn mean_luma_weights_the_channels_and_only_looks_under_the_glass() {
        let (w, h) = (80u32, 60u32);
        // Pure green (BGRA order) is 0.7152.
        let l = mean_luma(&flat(w, h, [0, 255, 0, 255]), [w, h], GLASS).unwrap();
        assert!((l - 0.7152).abs() < 1e-3, "{l}");
        // White frame around a black glass: only the glass counts.
        let mut img = flat(w, h, [255, 255, 255, 255]);
        for y in 0..h {
            for x in 0..w {
                if GLASS.contains_pixel(x as i32, y as i32, w, h) {
                    let i = ((y * w + x) * 4) as usize;
                    img[i..i + 3].fill(0);
                }
            }
        }
        let l = mean_luma(&img, [w, h], GLASS).unwrap();
        assert!(l < 0.02, "{l}");
    }

    #[test]
    fn mean_luma_rejects_bad_input() {
        assert!(mean_luma(&[0; 8], [80, 60], GLASS).is_none());
        let empty = Shape {
            half_w: 0.0,
            half_h: 0.0,
            radius: 0.0,
        };
        assert!(mean_luma(&flat(80, 60, [9; 4]), [80, 60], empty).is_none());
    }

    #[test]
    fn a_big_glass_is_sampled_on_a_grid_but_gives_the_same_mean() {
        let big = Shape {
            half_w: 600.0,
            half_h: 400.0,
            radius: 100.0,
        };
        let (w, h) = (1300, 900);
        let l = mean_luma(&flat(w, h, [100, 100, 100, 255]), [w, h], big).unwrap();
        assert!((l - 100.0 / 255.0).abs() < 1e-3, "{l}");
    }

    #[test]
    fn glyph_colours_follow_the_scheme_rule() {
        // Light scheme: near black, L <= 30. Dark scheme: near white, L >= 235 (of 255).
        assert!(glyph_level(1.0) * 255.0 <= 30.0);
        assert!(glyph_level(0.0) * 255.0 >= 235.0);
        let mid = glyph_level(0.5);
        assert!(mid > glyph_level(1.0) && mid < glyph_level(0.0));
        assert_eq!(glyph_level(2.0), glyph_level(1.0));
        assert_eq!(glyph_level(-1.0), glyph_level(0.0));
    }

    #[test]
    fn hysteresis_holds_between_the_thresholds() {
        assert!(decide(None, 0.5));
        assert!(!decide(None, 0.49));
        // Light stays light down to 0.45, dark stays dark up to 0.55.
        assert!(decide(Some(true), 0.46));
        assert!(!decide(Some(true), 0.44));
        assert!(!decide(Some(false), 0.54));
        assert!(decide(Some(false), 0.56));
        // A luma wobbling around 0.5 never flips it.
        let mut light = decide(None, 0.6);
        for l in [0.52, 0.48, 0.51, 0.47, 0.53, 0.49] {
            light = decide(Some(light), l);
            assert!(light);
        }
    }

    #[test]
    fn first_target_is_taken_at_once() {
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        // Auto without a measurement decides nothing.
        assert!(!s.retarget(SchemeMode::Auto, t0));
        s.measure(0.1);
        assert!(s.retarget(SchemeMode::Auto, t0));
        assert_eq!(s.value(), 0.0);
        assert!(!s.animating());
    }

    #[test]
    fn a_flip_cross_fades_then_stops() {
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        s.measure(0.9);
        s.retarget(SchemeMode::Auto, t0);
        assert_eq!(s.value(), 1.0);
        s.measure(0.1);
        assert!(s.retarget(SchemeMode::Auto, t0));
        assert!(s.animating());
        assert_eq!(s.value(), 1.0);
        assert!(s.advance(t0 + FADE / 2));
        assert!((s.value() - 0.5).abs() < 1e-3, "{}", s.value());
        assert!(s.animating());
        assert!(s.advance(t0 + FADE));
        assert_eq!(s.value(), 0.0);
        assert!(!s.animating());
        // Idle again: nothing to advance.
        assert!(!s.advance(t0 + FADE * 2));
        // The same target again starts nothing.
        assert!(!s.retarget(SchemeMode::Auto, t0 + FADE * 2));
    }

    #[test]
    fn a_fade_ends_even_when_no_frame_was_drawn_in_between() {
        // Frames that could not be drawn (resize in flight, no backdrop) still call `advance`
        // at their start; one late call must finish the fade, not leave it running.
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        s.measure(0.9);
        s.retarget(SchemeMode::Auto, t0);
        s.measure(0.1);
        s.retarget(SchemeMode::Auto, t0);
        assert!(s.animating());
        // A call before the start time (clock jitter) changes nothing and ends nothing.
        assert!(!s.advance(t0 - Duration::from_millis(5)));
        assert!(s.animating() && s.value() == 1.0);
        // The first real call comes far past the end: value is the target, the fade is over.
        assert!(s.advance(t0 + FADE * 10));
        assert_eq!(s.value(), 0.0);
        assert!(!s.animating());
        assert!(!s.advance(t0 + FADE * 11));
    }

    #[test]
    fn wanted_is_the_one_mapping_from_mode_to_value() {
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        assert_eq!(s.wanted(SchemeMode::Light), Some(1.0));
        assert_eq!(s.wanted(SchemeMode::Dark), Some(0.0));
        // Auto has nothing to say before a luma is measured.
        assert_eq!(s.wanted(SchemeMode::Auto), None);
        s.measure(0.9);
        assert_eq!(s.wanted(SchemeMode::Auto), Some(1.0));
        s.measure(0.1);
        assert_eq!(s.wanted(SchemeMode::Auto), Some(0.0));
        // `retarget` follows it.
        assert!(s.retarget(SchemeMode::Auto, t0));
        assert_eq!(s.value(), 0.0);
    }

    #[test]
    fn a_fade_can_be_turned_around_midway() {
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        s.retarget(SchemeMode::Light, t0);
        s.retarget(SchemeMode::Dark, t0);
        s.advance(t0 + FADE / 2);
        let mid = s.value();
        s.retarget(SchemeMode::Light, t0 + FADE / 2);
        // The new fade starts from where the old one was.
        assert!(s.advance(t0 + FADE / 2 + FADE / 4));
        assert!(s.value() > mid && s.value() < 1.0);
    }

    #[test]
    fn pinned_modes_ignore_the_measurement() {
        let t0 = Instant::now();
        let mut s = SchemeState::new(1.0);
        s.measure(0.05);
        assert!(s.retarget(SchemeMode::Light, t0));
        assert_eq!(s.value(), 1.0);
        s.measure(0.95);
        assert!(s.retarget(SchemeMode::Dark, t0));
        assert!(s.animating());
        s.advance(t0 + FADE);
        assert_eq!(s.value(), 0.0);
        // Back to auto: follows the stored decision (light, from 0.95).
        assert!(s.retarget(SchemeMode::Auto, t0 + FADE));
        s.advance(t0 + FADE * 3);
        assert_eq!(s.value(), 1.0);
    }
}
