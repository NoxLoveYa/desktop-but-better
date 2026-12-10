use super::*;

#[test]
fn percent_to_raw_on_odd_ranges() {
    assert_eq!(to_raw(0, 0), 0);
    assert_eq!(to_raw(100, 0), 0);
    assert_eq!(to_raw(50, 50), 25);
    assert_eq!(to_raw(100, 50), 50);
    assert_eq!(to_raw(33, 50), 17);
    assert_eq!(to_raw(0, 100), 0);
    assert_eq!(to_raw(37, 100), 37);
    assert_eq!(to_raw(100, 255), 255);
    assert_eq!(to_raw(50, 255), 128);
    assert_eq!(to_raw(1, 255), 3);
    // Above 100 is 100.
    assert_eq!(to_raw(200, 255), 255);
}

#[test]
fn raw_to_percent_on_odd_ranges() {
    assert_eq!(to_percent(0, 0), None);
    assert_eq!(to_percent(5, 0), None);
    assert_eq!(to_percent(25, 50), Some(50));
    assert_eq!(to_percent(50, 50), Some(100));
    assert_eq!(to_percent(0, 100), Some(0));
    assert_eq!(to_percent(63, 100), Some(63));
    assert_eq!(to_percent(128, 255), Some(50));
    assert_eq!(to_percent(255, 255), Some(100));
    assert_eq!(to_percent(1, 255), Some(0));
    assert_eq!(to_percent(2, 255), Some(1));
}

#[test]
fn a_current_above_max_is_clamped() {
    assert_eq!(to_percent(120, 100), Some(100));
    assert_eq!(to_percent(300, 255), Some(100));
    assert_eq!(to_percent(u32::MAX, 50), Some(100));
    assert_eq!(to_raw(100, u32::MAX), u32::MAX);
}

#[test]
fn percent_survives_the_round_trip_when_the_range_is_fine_enough() {
    for max in [100, 255, 1000] {
        for percent in 0..=100u8 {
            assert_eq!(
                to_percent(to_raw(percent, max), max),
                Some(percent),
                "max {max}"
            );
        }
    }
}

#[test]
fn a_failed_command_is_retried_once() {
    let mut h = Health::default();
    assert_eq!(h.write_failed(), WriteFailed::Retry);
    assert_eq!(h.write_failed(), WriteFailed::Continue);
    // The third failure in a row ends it, retried or not.
    assert_eq!(h.write_failed(), WriteFailed::NotResponding);
}

#[test]
fn a_success_clears_the_count() {
    let mut h = Health::default();
    assert_eq!(h.write_failed(), WriteFailed::Retry);
    assert_eq!(h.write_failed(), WriteFailed::Continue);
    h.write_ok();
    assert_eq!(h.write_failed(), WriteFailed::Retry);
    assert_eq!(h.write_failed(), WriteFailed::Continue);
    assert_eq!(h.write_failed(), WriteFailed::NotResponding);
}

#[test]
fn reset_starts_a_new_open() {
    let mut h = Health::default();
    for _ in 0..3 {
        h.write_failed();
    }
    h.reset();
    assert_eq!(h.write_failed(), WriteFailed::Retry);
}
