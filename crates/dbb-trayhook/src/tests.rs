use super::*;
use windows::Win32::UI::WindowsAndMessaging::WM_NULL;

fn call(code: i32, cwp: Option<&CWPSTRUCT>) -> LRESULT {
    let lparam = LPARAM(cwp.map_or(0, |c| c as *const CWPSTRUCT as isize));
    // SAFETY: `lparam` is null or the address of a live `CWPSTRUCT`, as the system passes it.
    unsafe { dbb_tray_hook(code, WPARAM(0), lparam) }
}

fn copydata_to(window: HWND, data: &COPYDATASTRUCT) -> CWPSTRUCT {
    CWPSTRUCT {
        lParam: LPARAM(data as *const COPYDATASTRUCT as isize),
        wParam: WPARAM(0),
        message: WM_COPYDATA,
        hwnd: window,
    }
}

#[test]
fn the_observer_class_is_ascii_and_ends_with_one_nul() {
    assert_eq!(OBSERVER_CLASS_W.len(), OBSERVER_CLASS.len() + 1);
    assert_eq!(OBSERVER_CLASS_W.last(), Some(&0));
    let text = OBSERVER_CLASS_W
        .iter()
        .take_while(|u| **u != 0)
        .map(|u| u8::try_from(*u).unwrap() as char)
        .collect::<String>();
    assert_eq!(text, OBSERVER_CLASS);
}

#[test]
fn the_hook_always_hands_on_and_never_faults_on_what_it_does_not_report() {
    // Nothing is hooked here, so `CallNextHookEx` answers 0 whatever the call is: what matters is that every path returns.
    assert_eq!(
        call(-1, None).0,
        0,
        "a negative code is passed on untouched"
    );
    assert_eq!(call(0, None).0, 0, "a null CWPSTRUCT is refused");
    let other = CWPSTRUCT {
        lParam: LPARAM(0),
        wParam: WPARAM(0),
        message: WM_NULL,
        hwnd: HWND::default(),
    };
    assert_eq!(call(0, Some(&other)).0, 0, "another message");
    let none = CWPSTRUCT {
        lParam: LPARAM(0),
        ..copydata_to(HWND::default(), &COPYDATASTRUCT::default())
    };
    assert_eq!(
        call(0, Some(&none)).0,
        0,
        "a WM_COPYDATA without its struct"
    );
}

#[test]
fn a_copydata_that_is_not_a_tray_call_is_not_reported_and_not_looked_up() {
    let bytes = [0u8; 8];
    for (dw, size, data) in [
        (0usize, 8u32, bytes.as_ptr()),
        (2, 8, bytes.as_ptr()),
        (1, 0, bytes.as_ptr()),
        (1, 8, core::ptr::null()),
        (1, filter::MAX_PAYLOAD + 1, bytes.as_ptr()),
        // A tray call to a window that has no class (not a window at all): the class check stops it.
        (1, 8, bytes.as_ptr()),
    ] {
        let cds = COPYDATASTRUCT {
            dwData: dw,
            cbData: size,
            lpData: data as *mut c_void,
        };
        let cwp = copydata_to(HWND::default(), &cds);
        assert_eq!(call(0, Some(&cwp)).0, 0, "dwData {dw} size {size}");
    }
    assert_eq!(
        OBSERVER.load(Ordering::Relaxed),
        0,
        "no observer was looked up for any of them"
    );
}
