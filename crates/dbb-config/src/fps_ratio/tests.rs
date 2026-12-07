use super::*;

const D1: &str = r"\\.\DISPLAY1";
const D2: &str = r"\\.\DISPLAY2";

#[test]
fn the_default_is_no_limit() {
    let f = FpsRatio::default();
    assert_eq!(f.default, 1.0);
    assert!(f.monitors.is_empty());
    assert_eq!(f.get(D1), 1.0);
    assert_eq!(f.limit(D1, 279), None);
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
    assert_eq!(f.limit(D1, 280), Some(140.0));
    assert_eq!(f.limit(D2, 60), Some(45.0));
}

#[test]
fn an_entry_that_repeats_the_default_is_dropped() {
    let mut f = FpsRatio::default();
    f.set(D1, 0.5);
    assert_eq!(f.monitors.len(), 1);
    f.set(D1, 1.0);
    assert!(f.monitors.is_empty());
}

#[test]
fn set_clamps_to_the_range() {
    let mut f = FpsRatio::default();
    f.set(D1, 0.01);
    assert_eq!(f.get(D1), 0.25);
    f.set(D1, 7.0);
    assert!(f.monitors.is_empty(), "7 clamps to 1, which is the default");
    f.set(D1, f32::NAN);
    assert!(f.monitors.is_empty(), "NaN is the default");
}

#[test]
fn clamp_ratio_keeps_the_range_and_maps_nan_to_no_limit() {
    assert_eq!(clamp_ratio(0.0), 0.25);
    assert_eq!(clamp_ratio(0.6), 0.6);
    assert_eq!(clamp_ratio(2.0), 1.0);
    assert_eq!(clamp_ratio(f64::NAN), 1.0);
}

#[test]
fn target_fps_is_none_at_one_and_for_an_unknown_refresh_rate() {
    assert_eq!(target_fps(1.0, 279), None);
    assert_eq!(target_fps(0.5, 0), None, "a refresh rate that is not known");
    assert_eq!(target_fps(0.5, 279), Some(139.5));
    assert_eq!(target_fps(0.25, 60), Some(15.0));
}
