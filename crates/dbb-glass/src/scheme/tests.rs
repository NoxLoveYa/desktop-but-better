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
