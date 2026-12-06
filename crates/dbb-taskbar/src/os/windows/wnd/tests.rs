use super::*;

#[test]
fn a_foreign_taskbar_class_window_in_front_does_not_hide_explorers() {
    // pid 7 is ours (in front in z-order), 0 a dead window, 42 explorer's.
    assert_eq!(pick_explorer_pid([7, 0, 42], |p| p == 42), Some(42));
    assert_eq!(pick_explorer_pid([42, 7], |p| p == 42), Some(42));
    assert_eq!(pick_explorer_pid([7, 8], |p| p == 42), None);
    assert_eq!(pick_explorer_pid([], |_| true), None);
    // A dead window (pid 0) is never explorer, whatever the image check says.
    assert_eq!(pick_explorer_pid([0], |_| true), None);
}

#[test]
fn the_explorer_owned_taskbar_is_picked_by_pid_not_by_z_order() {
    assert_eq!(pick_owned([(0x10, 7), (0x20, 42)], 42), Some(0x20));
    assert_eq!(pick_owned([(0x10, 42), (0x20, 42)], 42), Some(0x10));
    assert_eq!(pick_owned([(0x10, 7)], 42), None);
    assert_eq!(pick_owned([], 42), None);
}

#[test]
fn with_no_shell_window_the_first_taskbar_whose_image_is_explorer_is_picked_never_the_one_in_front_of_it(
) {
    // 0x10 is our tray host's window in front (pid 7), 0x20 a dead one (0), 0x30 explorer's (pid 42).
    let windows = vec![(0x10, 7), (0x20, 0), (0x30, 42)];
    // The shell window is gone (explorer restarting): by image.
    assert_eq!(pick_primary(windows.clone(), None, |p| p == 42), Some(0x30));
    // The shell window is there: by its process, whatever the image check says.
    assert_eq!(
        pick_primary(windows.clone(), Some(42), |_| false),
        Some(0x30)
    );
    assert_eq!(
        pick_primary(windows.clone(), Some(7), |_| false),
        Some(0x10)
    );
    // No explorer window at all (it is starting): nothing, not the foreign one.
    assert_eq!(pick_primary(windows, None, |p| p == 99), None);
    assert_eq!(pick_primary(vec![], None, |_| true), None);
}
