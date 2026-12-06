use super::*;

#[test]
fn the_defaults_are_the_product_behaviour() {
    let o = MirrorOptions::default();
    assert!(o.shadows && o.occlusion_cull && o.window_filter.is_none());
    assert!(o.anim.enabled && o.pixel_gate && !o.skip_own_process);
    assert_eq!(o.pixel_recheck, Duration::from_millis(100));
}

#[test]
fn the_recheck_interval_is_in_frame_timestamp_units() {
    let mut o = MirrorOptions::default();
    assert_eq!(o.pixel_recheck_100ns(), 1_000_000, "100 ms in 100 ns units");
    o.pixel_recheck = Duration::ZERO;
    assert_eq!(o.pixel_recheck_100ns(), 0);
    o.pixel_recheck = Duration::MAX;
    assert_eq!(o.pixel_recheck_100ns(), i64::MAX, "never overflows");
}
