use super::*;

#[test]
fn the_primary_monitor_has_a_device_name() {
    let device = device_at(0, 0).expect("a monitor");
    assert!(device.starts_with(r"\\.\"), "{device}");
}

#[test]
fn a_point_on_no_monitor_has_no_device() {
    assert_eq!(device_at(-2_000_000, -2_000_000), None);
}

#[test]
fn the_anchor_point_is_inside_the_anchor() {
    let r = Rect {
        left: 100,
        top: 1000,
        right: 156,
        bottom: 1056,
    };
    assert_eq!(anchor_point(Anchor::Above(r)), (128, 1028));
    assert_eq!(anchor_point(Anchor::Below(r)), (128, 1028));
    assert_eq!(anchor_point(Anchor::BelowCentred(r)), (128, 1028));
    assert_eq!(anchor_point(Anchor::Point { x: 7, y: 9 }), (7, 9));
}

#[test]
fn the_primary_monitor_has_a_work_area_and_a_scale() {
    let (work, dpi) = work_area_at(0, 0).expect("a monitor");
    assert!(work.width() > 0 && work.height() > 0 && dpi >= 96);
}
