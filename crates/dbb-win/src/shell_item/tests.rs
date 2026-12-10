//! The parts of the shell calls that need no shell: the messages the menu forwarder leaves alone, the wide path.

use super::*;
use windows::Win32::UI::WindowsAndMessaging::{WM_COMMAND, WM_SYSCOMMAND};

#[test]
fn with_no_menu_showing_no_message_is_taken() {
    for msg in [
        WM_INITMENUPOPUP,
        WM_DRAWITEM,
        WM_MEASUREITEM,
        WM_COMMAND,
        WM_SYSCOMMAND,
    ] {
        assert!(menu_message(msg, 0, 0).is_none(), "{msg:#x}");
    }
}

#[test]
fn a_path_is_passed_to_the_shell_nul_terminated() {
    let w = wide(Path::new(r"C:\a b\c.txt"));
    assert_eq!(w.last(), Some(&0));
    assert_eq!(w.iter().filter(|u| **u == 0).count(), 1);
    assert_eq!(String::from_utf16_lossy(&w[..w.len() - 1]), r"C:\a b\c.txt");
}

#[test]
fn flushing_the_clipboard_with_nothing_of_ours_on_it_is_harmless() {
    flush_clipboard();
}
