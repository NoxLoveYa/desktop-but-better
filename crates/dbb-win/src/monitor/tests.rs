use super::*;

#[test]
fn the_primary_monitor_has_a_size_and_a_refresh_rate() {
    let m = monitor_at(0, 0).expect("a monitor");
    assert!(m.w > 0 && m.h > 0);
    assert!(m.refresh_hz > 0, "{m:?}");
}
