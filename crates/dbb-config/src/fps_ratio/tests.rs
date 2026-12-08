use super::*;

const D1: &str = r"\\.\DISPLAY1";
const D2: &str = r"\\.\DISPLAY2";

#[test]
fn the_default_is_half() {
    let f = FpsRatio::default();
    assert_eq!(f.default, 0.5);
    assert!(f.monitors.is_empty());
    assert_eq!(f.get(D1), 0.5);
    assert_eq!(target_fps(f.get(D1), 279), Some(139.5));
    assert_eq!(
        target_fps(f.get(D1), 60),
        Some(60.0),
        "60 Hz: one frame per refresh"
    );
}

#[test]
fn a_monitor_takes_its_own_entry_and_falls_back_to_the_star() {
    let mut f = FpsRatio {
        default: 0.75,
        ..FpsRatio::default()
    };
    f.set(D1, 0.5);
    assert_eq!(f.get(D1), 0.5);
    assert_eq!(f.get(D2), 0.75, "no entry: the default");
    assert_eq!(target_fps(f.get(D1), 280), Some(140.0));
    assert_eq!(target_fps(f.get(D2), 120), Some(90.0));
}

#[test]
fn an_entry_that_repeats_the_default_is_dropped() {
    let mut f = FpsRatio::default();
    f.set(D1, 0.75);
    assert_eq!(f.monitors.len(), 1);
    f.set(D1, 0.5);
    assert!(f.monitors.is_empty());
}

#[test]
fn set_clamps_to_the_range() {
    let mut f = FpsRatio::default();
    f.set(D1, 0.01);
    assert_eq!(f.get(D1), 0.25);
    f.set(D1, 7.0);
    assert_eq!(f.get(D1), 1.0, "7 clamps to 1, one frame per refresh");
    f.set(D1, f32::NAN);
    assert!(f.monitors.is_empty(), "NaN is the default");
}

#[test]
fn clamp_ratio_keeps_the_range_and_maps_nan_to_no_limit() {
    assert_eq!(clamp_ratio(0.0), 0.25);
    assert_eq!(clamp_ratio(0.6), 0.6);
    assert_eq!(clamp_ratio(2.0), 1.0);
    assert_eq!(clamp_ratio(f64::NAN), 0.5);
}

#[test]
fn target_fps_at_one_is_the_refresh_rate_and_none_for_a_refresh_rate_of_zero() {
    assert_eq!(target_fps(1.0, 279), Some(279.0), "one frame per refresh");
    assert_eq!(
        target_fps(7.0, 144),
        Some(144.0),
        "never above the refresh rate"
    );
    assert_eq!(target_fps(0.5, 0), None, "a monitor that is gone");
    assert_eq!(target_fps(0.5, 279), Some(139.5));
    assert_eq!(
        target_fps(0.25, 60),
        Some(60.0),
        "the floor is the refresh rate"
    );
}

#[test]
fn the_limit_never_goes_below_60_fps() {
    assert_eq!(target_fps(0.25, 144), Some(60.0), "36 raised to the floor");
    assert_eq!(target_fps(0.5, 120), Some(60.0));
    assert_eq!(target_fps(0.5, 75), Some(60.0));
    assert_eq!(target_fps(0.9, 65), Some(60.0), "58.5 raised to the floor");
    assert_eq!(
        target_fps(0.5, 59),
        Some(59.0),
        "the floor is above the refresh rate: one frame per refresh"
    );
    assert_eq!(target_fps(0.25, 279), Some(69.75));
}

#[test]
fn the_effective_ratio_is_the_target_over_the_refresh_rate() {
    assert_eq!(effective_ratio(0.5, 279), 0.5);
    assert_eq!(
        effective_ratio(0.5, 60),
        1.0,
        "60 Hz: one frame per refresh"
    );
    assert_eq!(effective_ratio(0.5, 0), 1.0, "a monitor that is gone");
    assert_eq!(effective_ratio(1.0, 279), 1.0);
    assert_eq!(effective_ratio(0.25, 144), 60.0 / 144.0);
}

#[test]
fn an_unknown_refresh_rate_is_assumed_to_be_60() {
    assert_eq!(refresh_or_assumed(0), 60);
    assert_eq!(refresh_or_assumed(ASSUMED_REFRESH_HZ), 60);
    assert_eq!(refresh_or_assumed(144), 144);
    assert_eq!(
        target_fps(0.5, refresh_or_assumed(0)),
        Some(60.0),
        "60 Hz, one frame per refresh"
    );
}
