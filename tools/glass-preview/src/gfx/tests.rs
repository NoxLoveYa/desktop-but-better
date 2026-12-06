use super::*;

fn at(appearance: f32) -> Settings {
    let mut s = Settings::default();
    s.glass.appearance = appearance;
    s
}

#[test]
fn stage_covers_margin_plus_blur_reach() {
    // The rule, derived from the library: margin plus blur reach, never under the minimum.
    for appearance in [0.0, 0.5, 1.0] {
        let s = at(appearance);
        let r = s.effective_glass().resolve();
        assert_eq!(
            stage_px(&s),
            MIN_STAGE_PX.max(r.margin + r.blur_reach_px()),
            "appearance {appearance}"
        );
    }
    // Today's numbers at 400x160 (decimation 8 with region rounding): reach 7 / 11 / 133 px,
    // margin 18 -> 25 / 29 / 151 px beyond the glass; the first two sit under the minimum.
    assert_eq!(stage_px(&at(0.0)), MIN_STAGE_PX);
    assert_eq!(stage_px(&at(0.5)), MIN_STAGE_PX);
    assert_eq!(at(1.0).effective_glass().resolve().blur_reach_px(), 133);
    assert_eq!(stage_px(&at(1.0)), 151);
    // Whatever the slider says, the frame holds the draw margin and the blur reach.
    for step in 0..=100 {
        let s = at(step as f32 / 100.0);
        let r = s.effective_glass().resolve();
        assert!(stage_px(&s) >= r.margin + r.blur_reach_px(), "step {step}");
    }
}

#[test]
fn stage_follows_the_blur_switch_and_the_size() {
    let mut s = at(1.0);
    s.blur_enabled = false;
    assert_eq!(stage_px(&s), MIN_STAGE_PX);
    // A bigger glass blurs more at the same appearance, up to the kernel cap.
    let mut big = at(0.75);
    big.glass.size_px = [800.0, 320.0];
    assert!(stage_px(&big) > stage_px(&at(0.75)));
    // A big shadow margin alone can exceed the minimum.
    let mut shadow = at(0.0);
    shadow.glass.shadow_radius_rel = 0.3;
    assert_eq!(stage_px(&shadow), 52 + 7); // margin ceil(48 + 3.2), reach 7
}

#[test]
fn window_is_glass_plus_two_stages() {
    let s = at(1.0);
    let stage = stage_px(&s);
    assert_eq!(window_size(&s), [400 + 2 * stage, 160 + 2 * stage]);
    // Today's concrete size at appearance 1 (stage 151 px).
    assert_eq!(window_size(&s), [702, 462]);
}
