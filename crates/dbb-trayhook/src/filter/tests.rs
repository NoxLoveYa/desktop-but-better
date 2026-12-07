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

#[test]
fn any_class_name_is_matched_whole() {
    let name = "DesktopButBetter.TrayObserver";
    let mut buf = [0u16; CLASS_BUF];
    let class = units(name);
    buf[..class.len()].copy_from_slice(&class);
    assert!(class_is(&buf, class.len() as i32, name));
    assert!(!class_is(&buf, class.len() as i32, TRAY_CLASS));
    assert!(!class_is(&buf, class.len() as i32 - 1, name));
    assert!(!class_is(&buf, 0, name));
}

#[test]
fn after_a_failed_send_the_hook_sits_out_five_seconds_and_then_sends_again() {
    let failed_at = 1_000_000;
    let until = pause_until(failed_at);
    assert_eq!(until, failed_at + BREAKER_MS);
    assert!(paused(failed_at, until), "the failing call's own tick");
    assert!(paused(failed_at + 1, until));
    assert!(paused(until - 1, until), "the last paused millisecond");
    assert!(!paused(until, until), "the deadline itself is over");
    assert!(!paused(until + 60_000, until));
    assert!(!paused(0, 0), "never failed: never paused");
    assert!(!paused(1, 0));
    assert_eq!(
        pause_until(u64::MAX - 1),
        u64::MAX,
        "a tick counter at its end saturates, no overflow"
    );
}

#[test]
fn the_breaker_holds_only_for_the_window_whose_send_failed() {
    let until = pause_until(1000);
    assert!(breaker_open(1000, until, 0x44, 0x44));
    assert!(!breaker_open(1000, until, 0x44, 0x48), "another window");
    assert!(!breaker_open(until, until, 0x44, 0x44), "past the pause");
    assert!(!breaker_open(5, 0, 0, 0x44), "never failed");
}

#[test]
fn a_report_carries_its_tick_and_explorers_answer_and_is_late_after_the_hooks_wait() {
    for (tick, answered) in [(0u64, true), (1, false), (123_456, true), (u64::MAX, false)] {
        let word = pack_report(tick, answered);
        assert_eq!(unpack_report(word), (tick as u32, answered));
    }
    let now = 5_000_000_000u64; // past the 32-bit tick (49.7 days of uptime)
    assert_eq!(report_age(now, now as u32), 0);
    assert_eq!(report_age(now, (now - 7) as u32), 7);
    let wrapped = u64::from(u32::MAX) - 3;
    assert_eq!(
        report_age(wrapped + 10, wrapped as u32),
        10,
        "across the wrap"
    );
    assert!(!is_late(0));
    assert!(!is_late(crate::SEND_TIMEOUT_MS), "the timeout itself");
    assert!(is_late(crate::SEND_TIMEOUT_MS + 1));
    assert!(is_late(report_age(now, (now + 5) as u32)), "a tick ahead");
}

#[test]
fn a_window_of_a_lower_integrity_level_than_explorers_is_not_the_observer() {
    const MEDIUM: u32 = 0x2000;
    const HIGH: u32 = 0x3000;
    const LOW: u32 = 0x1000;
    assert!(rid_trusted(MEDIUM, MEDIUM), "same level: dbb's normal case");
    assert!(rid_trusted(HIGH, MEDIUM));
    assert!(!rid_trusted(LOW, MEDIUM), "a sandboxed squatter");
    assert!(!rid_trusted(0, MEDIUM));
    assert!(rid_trusted(MEDIUM, LOW));
}
