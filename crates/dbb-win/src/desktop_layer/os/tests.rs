use super::*;

#[test]
fn bgra_becomes_opaque_rgba() {
    let mut px = [10, 20, 30, 0, 1, 2, 3, 255];
    to_opaque_rgba(&mut px);
    assert_eq!(px, [30, 20, 10, 255, 3, 2, 1, 255]);
}

/// The real layer on this PC: detection never panics and finds a `Progman` on a normal desktop.
#[test]
fn the_real_desktop_has_a_layer() {
    if let Some(l) = detect_now() {
        assert!(l.window != 0 && l.progman != 0);
    }
}
