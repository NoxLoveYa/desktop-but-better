use super::*;

fn activation(hwnd: Hwnd) -> Activation {
    Activation {
        hwnd,
        foreground_to: hwnd,
        restore: false,
        grant: true,
        attach: true,
    }
}

#[test]
fn a_handle_that_belongs_to_no_process_takes_the_normal_path() {
    // No window has this handle: no process, so nothing is elevated and nothing is queued for the helper.
    assert_eq!(activate(&activation(0x7fff_fff0)), None);
    assert!(!minimize(0x7fff_fff0));
}

#[test]
fn a_window_of_our_own_process_takes_the_normal_path() {
    // Our own process is never above our own integrity level: the same path as before the helper existed.
    assert!(elevated_pid(0).is_none());
}
