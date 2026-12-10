use windows::Win32::Foundation::LPARAM;

use super::*;

fn monitor(left: i32, right: i32) -> MonitorDesc {
    MonitorDesc {
        device: format!("\\\\.\\DISPLAY{left}"),
        handle: 1,
        rect: Rect {
            left,
            top: 0,
            right,
            bottom: 1080,
        },
        dpi: 96,
        refresh_hz: 60,
        primary: left == 0,
    }
}

#[test]
fn a_click_point_gives_the_rectangle_of_its_monitor() {
    let monitors = [monitor(0, 1920), monitor(1920, 3840)];
    assert_eq!(monitor_rect_at(&monitors, 960, 540), Some(monitors[0].rect));
    assert_eq!(
        monitor_rect_at(&monitors, 2880, 540),
        Some(monitors[1].rect),
        "the right one's centre"
    );
    assert_eq!(
        monitor_rect_at(&monitors, 1920, 0),
        Some(monitors[1].rect),
        "the shared edge belongs to the monitor on its right"
    );
    assert_eq!(
        monitor_rect_at(&monitors, -1, 0),
        None,
        "outside every monitor"
    );
    assert_eq!(
        monitor_rect_at(&[], 0, 0),
        None,
        "before the first enumeration"
    );
}

#[test]
fn the_timer_never_fires_before_the_deadline() {
    let now = Instant::now();
    assert_eq!(timer_ms(now + Duration::from_millis(2_000), now), 2_001);
    assert_eq!(
        timer_ms(now + Duration::from_micros(2_500), now),
        3,
        "a part of a millisecond rounds up"
    );
    assert_eq!(timer_ms(now, now), 1, "due now: the shortest timer");
    assert_eq!(
        timer_ms(now, now + Duration::from_secs(5)),
        1,
        "a deadline in the past is due"
    );
    assert_eq!(
        timer_ms(now + Duration::from_secs(u64::from(u32::MAX)), now),
        u32::MAX,
        "a far deadline stays a valid timer"
    );
}

use dbb_launcher::winkey::Trigger;

fn open_cmd(seq: u32) -> Cmd {
    Cmd::Open {
        seq,
        trigger: Trigger::WinKey,
    }
}

#[test]
fn an_open_toggles_the_panel_and_flushes_the_keys_when_it_closed_it() {
    assert_eq!(
        plan_command(open_cmd(4), false, true, false),
        Step::Toggle {
            seq: 4,
            flush: false
        },
        "a closed panel opens and takes the keys itself"
    );
    assert_eq!(
        plan_command(open_cmd(4), false, true, true),
        Step::Toggle {
            seq: 4,
            flush: true
        },
        "an open panel closes: the keys the hook held still go back"
    );
}

#[test]
fn an_open_with_the_launcher_off_or_the_ui_quitting_only_gives_the_keys_back() {
    for open in [false, true] {
        assert_eq!(
            plan_command(open_cmd(7), false, false, open),
            Step::Flush(7),
            "the launcher is off (open: {open})"
        );
        assert_eq!(
            plan_command(open_cmd(7), true, true, open),
            Step::Flush(7),
            "the UI is quitting (open: {open})"
        );
        assert_eq!(plan_command(open_cmd(7), true, false, open), Step::Flush(7));
    }
}

#[test]
fn a_close_closes_an_open_panel_and_is_nothing_for_a_closed_one() {
    let close = Cmd::Close { seq: 4 };
    assert_eq!(plan_command(close, false, true, true), Step::Close);
    assert_eq!(plan_command(close, false, true, false), Step::Idle);
    assert_eq!(
        plan_command(close, false, false, true),
        Step::Close,
        "a panel that is open closes, whatever the setting says now"
    );
}

#[test]
fn a_start_click_opens_the_panel_falls_back_when_off_and_is_dropped_when_quitting() {
    assert_eq!(plan_click(false, true), Click::Panel);
    assert_eq!(plan_click(false, false), Click::WindowsStart);
    assert_eq!(plan_click(true, true), Click::Ignore);
    assert_eq!(plan_click(true, false), Click::Ignore);
}

fn refused() -> AppRequest {
    use crate::launcher::power::{Refusal, RefusalKind};
    AppRequest::PowerRefused(Refusal {
        action: dbb_launcher::intent::Power::Restart,
        kind: RefusalKind::OthersSignedIn,
        text: "Someone else is still signed in to this PC.".into(),
    })
}

#[test]
fn a_refused_power_action_reopens_the_panel_only_while_the_launcher_is_on() {
    assert_eq!(
        plan_request(&refused(), false, true, no_input),
        Reaction::Reopen
    );
    assert_eq!(
        plan_request(&refused(), false, false, no_input),
        Reaction::Ignore
    );
    assert_eq!(
        plan_request(&refused(), true, true, no_input),
        Reaction::Ignore,
        "the UI is quitting"
    );
}

#[test]
fn windows_start_is_asked_for_unless_the_ui_is_quitting() {
    let start = AppRequest::WindowsStart;
    assert_eq!(
        plan_request(&start, false, true, no_input),
        Reaction::WindowsStart
    );
    assert_eq!(
        plan_request(&start, false, false, no_input),
        Reaction::WindowsStart
    );
    assert_eq!(plan_request(&start, true, true, no_input), Reaction::Ignore);
}

fn no_input(_: u32) -> bool {
    false
}

fn input(_: u32) -> bool {
    true
}

fn run_failed(tick: u32) -> AppRequest {
    AppRequest::RunFailed {
        line: "nosuchthing".into(),
        note: "Windows cannot find 'nosuchthing'.".into(),
        tick,
    }
}

#[test]
fn a_failed_run_reopens_the_panel_only_when_the_user_gave_no_input_since_the_enter() {
    assert_eq!(
        plan_request(&run_failed(5_000), false, true, no_input),
        Reaction::ReopenRun
    );
    assert_eq!(
        plan_request(&run_failed(5_000), false, true, input),
        Reaction::LogRun,
        "the user went on: one log line, nothing on screen"
    );
}

#[test]
fn a_failed_run_shows_nothing_while_the_launcher_is_off_or_the_ui_is_quitting() {
    for (quitting, enabled) in [(false, false), (true, true), (true, false)] {
        assert_eq!(
            plan_request(&run_failed(1), quitting, enabled, no_input),
            Reaction::Ignore,
            "quitting {quitting}, enabled {enabled}"
        );
    }
}

fn setting(name: &str) -> (Vec<u16>, LPARAM) {
    let units: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let lp = LPARAM(units.as_ptr() as isize);
    (units, lp)
}

#[test]
fn a_setting_change_is_named_by_its_string_and_only_by_all_of_it() {
    use super::super::setting_is;
    let (_keep, lp) = setting("Environment");
    assert!(setting_is(lp, "Environment"));
    assert!(!setting_is(lp, "intl"));
    let (_keep, lp) = setting("intl");
    assert!(setting_is(lp, "intl"));
    assert!(!setting_is(lp, "Environment"));
    let (_keep, lp) = setting("intlx");
    assert!(
        !setting_is(lp, "intl"),
        "a longer string is another setting"
    );
    let (_keep, lp) = setting("Env");
    assert!(!setting_is(lp, "Environment"), "a shorter one too");
    assert!(!setting_is(LPARAM(0), "Environment"), "no string");
}

#[test]
fn the_panel_that_followed_the_cursor_is_on_the_monitor_it_went_to() {
    let monitors = [monitor(0, 1920), monitor(1920, 3840)];
    let (a, b) = (Some(monitors[0].rect), Some(monitors[1].rect));
    // Opened on the first, moved to the second: the footer's Windows Start and a refused restart go there.
    assert_eq!(monitor_after_move(&monitors, a, Some((2880, 540))), b);
    // And back.
    assert_eq!(monitor_after_move(&monitors, b, Some((960, 540))), a);
    // It did not move: where it opened.
    assert_eq!(monitor_after_move(&monitors, a, None), a);
    assert_eq!(monitor_after_move(&monitors, None, None), None);
    // A move to a point no listed monitor holds (the list is stale) leaves it where it was.
    assert_eq!(monitor_after_move(&monitors, a, Some((9000, 0))), a);
}
