use super::*;

use dbb_win::tray::payload::synth::{build, Spec};
use dbb_win::tray::payload::{NIF_MESSAGE, NIF_STATE, NIF_TIP, NIM_DELETE, NIM_SETVERSION};
use dbb_win::tray::table::NIS_HIDDEN;
use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};

#[cfg(panic = "unwind")]
use crate::tray::host::messages::WM_APP_TEST_PANIC;

#[test]
fn a_process_is_alive_until_it_ends_and_a_signalled_handle_is_an_ended_one() {
    use std::os::windows::io::AsRawHandle;
    assert!(process_alive(std::process::id()));
    let mut child = std::process::Command::new("cmd")
        .args(["/c", "ping -n 30 127.0.0.1 > nul"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("cmd");
    let pid = child.id();
    let handle = HANDLE(child.as_raw_handle());
    assert!(process_alive(pid) && !process_has_ended(handle), "it runs");
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(process_has_ended(handle), "its handle is signalled");
    assert!(
        !process_alive(pid),
        "and nobody can open it any more, or it is signalled"
    );
}

/// The real window code on a message-only window of a private class: another thread sends synthetic `Shell_NotifyIcon`
/// calls, the model follows, the stop leaves nothing. Explorer is never asked and nobody is told (`isolated_class`).
#[test]
fn an_isolated_host_window_takes_calls_from_another_thread_into_the_model_and_ends_cleanly() {
    let _one = one_host();
    let mut host = spawn(1, isolated("model")).expect("a thread");
    let ours = window_of(&host);
    // SAFETY: a plain query of a window we made.
    assert!(unsafe { IsWindow(Some(ours)) }.as_bool());
    let base = base_spec(ours);
    the_calls_are_held(ours, &base);
    calls_not_understood_change_nothing(ours, &base);
    a_delete_and_an_add_leave_the_icon_held(ours, &base);

    // The stop: the window is gone, the class is free again, the model is empty.
    host.close();
    assert!(host.wait(Duration::from_secs(5)), "the thread ended");
    // SAFETY: a plain query.
    assert!(!unsafe { IsWindow(Some(ours)) }.as_bool());
    assert_eq!(
        crate::tray::visible_count(),
        0,
        "the icons go with the window"
    );
    let mut again = spawn(2, isolated("model")).expect("a thread");
    window_of(&again);
    again.close();
    assert!(
        again.wait(Duration::from_secs(5)),
        "the class was unregistered: a second host could be made"
    );
}

/// The call names our own window, so its process is this one (it is waited on and ends with the test).
fn base_spec(ours: HWND) -> Spec {
    // SAFETY: a stock icon handle needs no cleanup.
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }
        .expect("a stock icon")
        .0 as isize;
    Spec {
        hwnd: raw(ours),
        uid: 1,
        hicon: icon,
        tip: "isolated".to_owned(),
        ..Spec::default()
    }
}

fn the_calls_are_held(ours: HWND, base: &Spec) {
    let send = |dw: usize, bytes: &[u8]| send_copydata(ours, dw, bytes);
    assert_eq!(crate::tray::visible_count(), 0);
    assert_eq!(
        send(DW_DATA_TRAY, &build(base)),
        1,
        "an add is held (explorer is not asked, the answer is ours)"
    );
    let icons = crate::tray::snapshot();
    assert_eq!(icons.len(), 1);
    assert_eq!(
        (icons[0].uid, icons[0].tip.as_str(), icons[0].version),
        (1, "isolated", 0)
    );
    assert!(
        icons[0]
            .image
            .as_ref()
            .is_some_and(|i| i.w > 0 && i.rgba.len() as u32 == i.w * i.h * 4),
        "the picture was read while the call waited"
    );
    assert_eq!(icons[0].pid, std::process::id());

    assert_eq!(
        send(
            DW_DATA_TRAY,
            &build(&Spec {
                message: NIM_SETVERSION,
                version_or_timeout: 4,
                ..base.clone()
            })
        ),
        1
    );
    assert_eq!(crate::tray::snapshot()[0].version, 4);
    let tip = Spec {
        message: dbb_win::tray::payload::NIM_MODIFY,
        flags: NIF_TIP,
        tip: "new tip".to_owned(),
        ..base.clone()
    };
    assert_eq!(send(DW_DATA_TRAY, &build(&tip)), 1);
    assert_eq!(crate::tray::snapshot()[0].tip, "new tip");
    let hide = Spec {
        message: dbb_win::tray::payload::NIM_MODIFY,
        flags: NIF_STATE | NIF_MESSAGE,
        state: NIS_HIDDEN,
        state_mask: NIS_HIDDEN,
        ..base.clone()
    };
    assert_eq!(send(DW_DATA_TRAY, &build(&hide)), 1);
    assert_eq!(
        crate::tray::visible_count(),
        0,
        "hidden by the app: kept, not listed"
    );
}

fn calls_not_understood_change_nothing(ours: HWND, base: &Spec) {
    let send = |dw: usize, bytes: &[u8]| send_copydata(ours, dw, bytes);
    // Calls that are not understood change nothing and are answered FALSE; none of them stops the window.
    let mut bad = build(base);
    bad.truncate(100);
    assert_eq!(send(DW_DATA_TRAY, &bad), 0, "truncated");
    assert_eq!(send(DW_DATA_TRAY, &[]), 0, "empty");
    assert_eq!(
        send(0, &[1, 2, 3, 4, 5, 6, 7, 8]),
        0,
        "an app bar message is not ours to hold"
    );
    assert_eq!(
        send(
            DW_DATA_TRAY,
            &build(&Spec {
                message: NIM_DELETE,
                uid: 99,
                ..base.clone()
            })
        ),
        0,
        "an icon we do not know"
    );
}

fn a_delete_and_an_add_leave_the_icon_held(ours: HWND, base: &Spec) {
    let send = |dw: usize, bytes: &[u8]| send_copydata(ours, dw, bytes);
    assert_eq!(
        send(
            DW_DATA_TRAY,
            &build(&Spec {
                message: NIM_DELETE,
                ..base.clone()
            })
        ),
        1
    );
    assert_eq!(crate::tray::snapshot().len(), 0);
    assert_eq!(send(DW_DATA_TRAY, &build(base)), 1);
    assert_eq!(crate::tray::visible_count(), 1);
}

#[test]
fn a_stop_asked_for_while_the_thread_is_starting_ends_it_and_leaves_no_orphan_window() {
    let _one = one_host();
    for round in 0..30 {
        let mut host = spawn(round, isolated("early")).expect("a thread");
        host.close();
        assert!(
            host.wait(Duration::from_secs(5)),
            "round {round}: the thread ended"
        );
        assert_ne!(host.hwnd(), 0, "the window existed once");
        // SAFETY: a plain query.
        assert!(
            !unsafe { IsWindow(Some(hwnd_of(host.hwnd()))) }.as_bool(),
            "round {round}: no window is left"
        );
    }
}

#[test]
fn a_session_ends_the_host_only_after_the_systems_question_and_a_cancelled_end_takes_the_question_back(
) {
    let mut asked = false;
    assert!(
        !end_session(&mut asked, true),
        "a bare WM_ENDSESSION(1) from another program"
    );
    asked = true;
    assert!(
        !end_session(&mut asked, false),
        "the session end was cancelled"
    );
    assert!(!asked, "...and so was the question");
    assert!(
        !end_session(&mut asked, true),
        "a later bare WM_ENDSESSION(1) is still nobody's end of session"
    );
    asked = true;
    assert!(end_session(&mut asked, true), "asked, then ended");
    assert!(!asked);
}

// The tests that panic need `panic = "unwind"`: the release profile aborts (`Cargo.toml`), where a panic in the host
// ends the process and the guard is the recovery (docs/shell-design.md 6.5). `cargo test` always unwinds.
#[cfg(panic = "unwind")]
#[test]
fn a_panic_in_a_callback_is_caught_answered_and_does_not_unwind_into_the_system() {
    assert_eq!(guarded("test", 7, || 3), 3);
    // (no host runs here: `HOST_TID` is 0 or another test's, which is not touched while this runs)
    let _one = one_host();
    assert_eq!(
        guarded("test", 7, || -> i32 { panic!("inside a callback") }),
        7
    );
}

#[cfg(panic = "unwind")]
#[test]
fn a_panic_in_the_window_procedure_ends_the_host_cleanly_and_the_class_is_free_again() {
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let _one = one_host();
    let mut host = spawn(7, isolated("panic")).expect("a thread");
    let ours = window_of(&host);
    // SAFETY: a plain send to a window of another thread; the procedure answers 0 for the panic.
    let r = unsafe { SendMessageW(ours, WM_APP_TEST_PANIC, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(r.0, 0);
    assert!(
        host.wait(Duration::from_secs(5)),
        "the thread ended on its own: the loop got a WM_QUIT"
    );
    // SAFETY: a plain query.
    assert!(
        !unsafe { IsWindow(Some(ours)) }.as_bool(),
        "the window was destroyed on the way out"
    );
    let mut again = spawn(8, isolated("panic")).expect("a thread");
    window_of(&again);
    again.close();
    assert!(
        again.wait(Duration::from_secs(5)),
        "the class was unregistered"
    );
}

#[test]
fn a_host_window_is_the_class_of_the_taskbar_and_the_forward_policy_is_the_spikes() {
    assert_eq!(CLASS, "Shell_TrayWnd");
    assert!(
        policy::should_forward(policy::WM_COPYDATA) && policy::should_forward(policy::WM_COMMAND)
    );
    assert!(
        !policy::should_forward(0xC000),
        "TaskbarCreated itself never loops back to explorer"
    );
}

/// `Shell_NotifyIconGetRect`: the host answers for an icon whose place the bars published, with the two replies shell32 reads
/// (op 2 the position, op 1 the size), and leaves an unknown icon to explorer (an isolated host has none: 0).
#[test]
fn a_getrect_call_is_answered_from_the_published_places() {
    use crate::bar::Rect;
    use crate::tray::rects::{self, Slot};
    use dbb_win::tray::rect::{build_request, DW_DATA_GETRECT};
    use dbb_win::tray::table::IconKey;

    let _one = one_host();
    let mut host = spawn(1, isolated("getrect")).expect("a thread");
    let ours = window_of(&host);
    let slot = Slot {
        key: IconKey::Id {
            hwnd: 0x5000,
            uid: 9,
        },
        hwnd: 0x5000,
        uid: 9,
        rect: Some(Rect {
            left: -2460,
            top: 0,
            right: -2420,
            bottom: 48,
        }),
    };
    rects::publish("host-test", vec![slot], None);
    let ask = |op: u32, hwnd: u32| {
        send_copydata(ours, DW_DATA_GETRECT, &build_request(op, hwnd, 9, [0; 16]))
    };
    assert_eq!(
        ask(2, 0x5000),
        -2460i32 as u16 as isize,
        "left -2460, top 0"
    );
    assert_eq!(ask(1, 0x5000), (48isize << 16) | 40, "width 40, height 48");
    assert_eq!(
        ask(2, 0x5001),
        0,
        "an unknown icon goes to explorer: none here"
    );
    assert_eq!(
        send_copydata(ours, DW_DATA_GETRECT, &[1, 2, 3]),
        0,
        "not our layout"
    );
    rects::forget("host-test");
    host.close();
    assert!(host.wait(Duration::from_secs(5)), "the thread ended");
}
