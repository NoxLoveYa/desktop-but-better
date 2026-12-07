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

unsafe extern "system" fn default_proc(
    h: HWND,
    msg: u32,
    wp: ::windows::Win32::Foundation::WPARAM,
    lp: ::windows::Win32::Foundation::LPARAM,
) -> ::windows::Win32::Foundation::LRESULT {
    // SAFETY: default handling of a message of a window of this test.
    unsafe { ::windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, msg, wp, lp) }
}

/// The tray host thread is blocked (it waits for the observer to start) and owns a `Shell_TrayWnd` window, as in production.
/// Explorer's lookup from another thread of the process must not wait for it: reading that window's title would send
/// `WM_GETTEXT` across threads and wait until the owner pumps messages.
#[test]
fn the_lookup_does_not_wait_for_a_taskbar_class_window_of_a_blocked_thread_of_ours() {
    use ::windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, PeekMessageW, RegisterClassExW, UnregisterClassW, MSG,
        PM_NOREMOVE, WNDCLASSEXW, WS_POPUP,
    };
    use std::sync::mpsc;
    use std::time::Duration;

    let class = wide(PRIMARY_CLASS);
    // SAFETY: no arguments.
    let inst = unsafe { ::windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.unwrap();
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(default_proc),
        hInstance: inst.into(),
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // SAFETY: `wc` and the class name outlive the calls; the window is destroyed and its class removed below.
    let ours = unsafe {
        assert_ne!(RegisterClassExW(&wc), 0);
        CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst.into()),
            None,
        )
    }
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || tx.send(explorer_primary_taskbar()).unwrap());
    // This thread does not pump: the worker is answered in time only when it never sends to our window.
    let answered = rx.recv_timeout(Duration::from_millis(1500));
    // One look at the queue dispatches a sent message that waits (it frees a worker that blocked, so the join below ends).
    let mut msg = MSG::default();
    // SAFETY: `msg` outlives the call.
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    worker.join().unwrap();
    // SAFETY: made above by this thread.
    unsafe {
        let _ = DestroyWindow(ours);
        let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(inst.into()));
    }
    let found = answered.expect("the lookup waited for the window of a thread that does not pump");
    assert_ne!(found, Some(raw(ours)), "our window is never explorer's");
}
