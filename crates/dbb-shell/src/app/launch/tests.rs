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
