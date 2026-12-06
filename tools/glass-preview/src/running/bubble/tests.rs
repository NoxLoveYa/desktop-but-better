use super::*;
use dbb_glass::SchemeState;

use crate::settings;

#[test]
fn a_running_fade_always_owes_a_follow_up() {
    // Idle: nothing, whatever happened.
    assert_eq!(fade_follow_up(false, true), FadeFollowUp::Nothing);
    assert_eq!(fade_follow_up(false, false), FadeFollowUp::Nothing);
    // Fading and a frame was drawn: the next frame is requested.
    assert_eq!(fade_follow_up(true, true), FadeFollowUp::RedrawNow);
    // Fading and the frame was skipped (no backdrop, resize in flight): a deadline, so the
    // fade is not stuck, and not an immediate redraw, so it does not spin.
    assert_eq!(fade_follow_up(true, false), FadeFollowUp::RedrawSoon);
}

#[test]
fn a_fade_that_is_never_drawn_still_ends_through_the_follow_up_loop() {
    // The loop of `render_bubble` with every frame skipped: advance, then ask what is owed.
    let t0 = Instant::now();
    let mut s = SchemeState::new(1.0);
    s.measure(0.9);
    s.retarget(settings::SchemeMode::Auto, t0);
    s.measure(0.1);
    s.retarget(settings::SchemeMode::Auto, t0);
    let mut now = t0;
    let mut attempts = 0;
    loop {
        s.advance(now);
        match fade_follow_up(s.animating(), false) {
            FadeFollowUp::Nothing => break,
            FadeFollowUp::RedrawSoon => now += FADE_RETRY,
            FadeFollowUp::RedrawNow => unreachable!("nothing was drawn"),
        }
        attempts += 1;
        assert!(attempts < 100, "the fade never ended");
    }
    assert_eq!(s.value(), 0.0);
    // 250 ms at 16 ms per retry: about 16 attempts, bounded, not a spin.
    assert!((14..=18).contains(&attempts), "{attempts}");
}
