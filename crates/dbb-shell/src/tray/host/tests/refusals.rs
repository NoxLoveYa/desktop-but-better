use windows::core::HRESULT;
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL};

use crate::tray::host::refusals::{is_uipi_refusal, Refusals, MAX_NAMED};

fn who(pid: u32) -> String {
    format!("pid {pid} (p{pid}.exe)")
}

#[test]
fn nothing_refused_says_nothing() {
    let r = Refusals::default();
    assert!(r.is_empty());
    assert_eq!(r.describe(who), "");
}

#[test]
fn the_line_counts_windows_and_names_each_program_once() {
    let mut r = Refusals::default();
    r.note(5);
    r.note(6);
    r.note(5);
    assert_eq!(r.windows(), 3);
    assert_eq!(r.pids(), [5, 6]);
    assert_eq!(
        r.describe(who),
        "3 refused by UIPI (pid 5 (p5.exe), pid 6 (p6.exe))"
    );
}

#[test]
fn at_most_eight_programs_are_named_and_the_count_keeps_every_window() {
    let mut r = Refusals::default();
    for pid in 0..20u32 {
        r.note(100 + pid);
    }
    assert_eq!(r.windows(), 20);
    assert_eq!(r.pids().len(), MAX_NAMED);
    assert_eq!(r.pids().first(), Some(&100));
    let text = r.describe(who);
    assert!(text.starts_with("20 refused by UIPI (pid 100 (p100.exe), "));
    assert!(text.ends_with(", …)"), "{text}");
    assert!(!text.contains("pid 108"), "the ninth is not named: {text}");
}

#[test]
fn only_access_denied_is_a_uipi_refusal() {
    assert!(is_uipi_refusal(E_ACCESSDENIED));
    assert!(
        is_uipi_refusal(HRESULT::from_win32(5)),
        "ERROR_ACCESS_DENIED as the windows crate reports it"
    );
    assert!(!is_uipi_refusal(E_FAIL));
    assert!(
        !is_uipi_refusal(HRESULT::from_win32(1400)),
        "ERROR_INVALID_WINDOW_HANDLE: the window went away"
    );
}
