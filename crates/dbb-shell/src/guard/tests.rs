use super::*;
use dbb_taskbar::supervise::unpack_point;

#[test]
fn a_reveal_request_names_the_monitor_or_the_primary() {
    assert_eq!(
        reveal_args(None),
        (1, 0),
        "wParam 1 is the old message: the primary taskbar"
    );
    let (w, l) = reveal_args(Some((2_560, 40)));
    assert_eq!(w, REVEAL_ON_POINT);
    assert_eq!(unpack_point(l), (2_560, 40));
}
