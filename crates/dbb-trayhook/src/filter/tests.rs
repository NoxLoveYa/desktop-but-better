use super::*;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn only_a_tray_call_with_data_of_a_sane_size_is_reported() {
    assert!(wants_copydata(1, 1, true));
    assert!(wants_copydata(1, 952, true), "a NOTIFYICONDATA-sized call");
    assert!(wants_copydata(1, MAX_PAYLOAD, true), "the bound itself");
    assert!(!wants_copydata(1, MAX_PAYLOAD + 1, true), "over the bound");
    assert!(!wants_copydata(1, u32::MAX, true));
    assert!(!wants_copydata(1, 0, true), "nothing to read");
    assert!(!wants_copydata(1, 952, false), "no data pointer");
    for dw in [0, 2, 3, usize::MAX] {
        assert!(
            !wants_copydata(dw, 952, true),
            "dwData {dw}: an app bar call or another payload"
        );
    }
}

#[test]
fn the_bound_is_the_one_the_parser_enforces() {
    assert_eq!(
        MAX_PAYLOAD as usize,
        dbb_win::tray::payload::MAX_PAYLOAD,
        "the hook must never report what dbb would refuse, nor refuse what it parses"
    );
}

#[test]
fn only_explorers_primary_taskbar_class_matches() {
    let mut buf = [0u16; CLASS_BUF];
    let class = units(TRAY_CLASS);
    buf[..class.len()].copy_from_slice(&class);
    assert!(is_tray_class(&buf, class.len() as i32));
    assert!(
        !is_tray_class(&buf, class.len() as i32 - 1),
        "a prefix is another class"
    );
    assert!(
        !is_tray_class(&buf, class.len() as i32 + 1),
        "a count that includes the NUL is not the class"
    );
    assert!(!is_tray_class(&buf, 0), "GetClassNameW failed");
    assert!(!is_tray_class(&buf, -1));
    assert!(!is_tray_class(&buf, i32::MAX), "a count beyond the buffer");
    assert!(!is_tray_class(&units("Shell_SecondaryTrayWnd"), 22));
    assert!(!is_tray_class(&units("shell_traywnd"), 13), "case counts");
    assert!(!is_tray_class(&[], 0));
}

#[test]
fn the_class_buffer_holds_the_class_and_more() {
    assert!(CLASS_BUF > TRAY_CLASS.len());
}
