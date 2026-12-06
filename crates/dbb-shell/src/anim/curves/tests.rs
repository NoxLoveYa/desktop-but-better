use super::*;

#[test]
fn curves_hit_their_ends_and_stay_inside() {
    for curve in [Curve::Linear, Curve::EaseOut] {
        assert_eq!(curve.at(0.0), 0.0);
        assert_eq!(curve.at(1.0), 1.0);
        assert_eq!(curve.at(-3.0), 0.0);
        assert_eq!(curve.at(7.0), 1.0);
        assert_eq!(curve.at(f32::NAN), 0.0);
    }
}

#[test]
fn curves_are_monotonic() {
    for curve in [Curve::Linear, Curve::EaseOut] {
        let mut last = -1.0;
        for i in 0..=1000 {
            let v = curve.at(i as f32 / 1000.0);
            assert!(v >= last, "{curve:?} at {i}");
            last = v;
        }
    }
}

#[test]
fn ease_out_is_fast_first() {
    // Past the linear line in the first half, so the motion arrives early and settles slowly.
    assert!(ease_out(0.25) > 0.25);
    assert!(ease_out(0.5) > 0.8);
    assert!(ease_out(0.9) - ease_out(0.8) < ease_out(0.2) - ease_out(0.1));
}

#[test]
fn a_hop_starts_and_ends_on_the_ground_and_peaks_in_the_middle() {
    assert_eq!(hop_height(0.0), 0.0);
    assert_eq!(hop_height(1.0), 0.0);
    assert_eq!(hop_height(0.5), 1.0);
    assert!((hop_height(0.25) - hop_height(0.75)).abs() < 1e-6);
    let mut last = 0.0;
    for i in 0..=500 {
        let h = hop_height(i as f32 / 1000.0);
        assert!(h >= last);
        last = h;
    }
}

#[test]
fn the_bounce_makes_its_hops_then_rests() {
    let hop = BOUNCE_HOP.as_secs_f32();
    // Two hops of 0.8 s: peaks at 0.4 s and 1.2 s, on the ground at 0.8 s, done at 1.6 s.
    let (h, done) = bounce_height(0.4, Some(BOUNCE_HOPS));
    assert!((h - 1.0).abs() < 1e-5 && !done);
    let (h, done) = bounce_height(hop, Some(BOUNCE_HOPS));
    assert!(h < 1e-5 && !done);
    let (h, done) = bounce_height(1.5 * hop, Some(BOUNCE_HOPS));
    assert!((h - 1.0).abs() < 1e-5 && !done);
    assert_eq!(bounce_height(2.0 * hop, Some(BOUNCE_HOPS)), (0.0, true));
    assert_eq!(bounce_height(100.0, Some(BOUNCE_HOPS)), (0.0, true));
}

#[test]
fn a_bounce_without_a_count_never_finishes() {
    for secs in [0.0, 1.6, 3.2, 10.0, 1000.0] {
        let (h, done) = bounce_height(secs, None);
        assert!(!done);
        assert!((0.0..=1.0).contains(&h));
    }
    // It repeats: the same height one cycle later.
    let cycle = BOUNCE_HOP.as_secs_f32() * BOUNCE_HOPS as f32;
    assert!((bounce_height(0.3, None).0 - bounce_height(0.3 + cycle, None).0).abs() < 1e-3);
}

fn run(spring: &mut Spring, seconds: f32, dt: f32) -> Vec<f32> {
    let mut values = vec![spring.value];
    let steps = (seconds / dt) as usize;
    for _ in 0..steps {
        spring.step(dt);
        values.push(spring.value);
    }
    values
}

#[test]
fn a_spring_arrives_at_its_target_and_settles() {
    let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, SPRING_DAMPING_RATIO);
    run(&mut s, 1.0, 1.0 / 60.0);
    assert!(s.is_settled());
    assert_eq!(s.value, 1.6);
    assert_eq!(s.velocity, 0.0);
}

#[test]
fn a_critically_damped_spring_never_overshoots() {
    let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, 1.0);
    let values = run(&mut s, 1.0, 1.0 / 240.0);
    assert!(values.windows(2).all(|w| w[1] >= w[0] - 1e-6), "monotonic");
    assert!(values.iter().all(|v| *v <= 1.6 + 1e-6));
}

#[test]
fn an_underdamped_spring_overshoots_a_little() {
    let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, 0.4);
    let peak = run(&mut s, 1.0, 1.0 / 240.0)
        .into_iter()
        .fold(0.0f32, f32::max);
    assert!(peak > 1.6);
    // The default stays close to the target.
    let mut s = Spring::new(1.0, 1.6, SPRING_STIFFNESS, SPRING_DAMPING_RATIO);
    let peak = run(&mut s, 1.0, 1.0 / 240.0)
        .into_iter()
        .fold(0.0f32, f32::max);
    assert!(peak < 1.6 + 0.6 * 0.05, "{peak}");
}

#[test]
fn the_step_size_does_not_change_the_result() {
    for zeta in [0.5, 0.85, 1.0] {
        let mut a = Spring::new(0.0, 1.0, 400.0, zeta);
        let mut b = a;
        a.step(0.050);
        b.step(0.025);
        b.step(0.025);
        assert!((a.value - b.value).abs() < 1e-4, "{zeta}");
        assert!((a.velocity - b.velocity).abs() < 1e-3, "{zeta}");
    }
}

#[test]
fn a_retargeted_spring_keeps_its_velocity() {
    let mut s = Spring::new(0.0, 1.0, SPRING_STIFFNESS, 1.0);
    s.step(0.03);
    let (value, velocity) = (s.value, s.velocity);
    assert!(velocity > 0.0);
    s.target = 0.0;
    assert_eq!((s.value, s.velocity), (value, velocity));
    s.step(0.001);
    // It does not reverse at once: the speed carries it a little further.
    assert!(s.value > value);
}

#[test]
fn a_bad_step_changes_nothing() {
    let mut s = Spring::new(0.0, 1.0, SPRING_STIFFNESS, 1.0);
    let before = s;
    for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        s.step(dt);
        assert_eq!(s, before);
    }
}
