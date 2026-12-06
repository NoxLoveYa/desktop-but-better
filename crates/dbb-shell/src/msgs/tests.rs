use super::*;

#[test]
fn an_appbar_notification_round_trips() {
    for (code, value) in [(0, 0), (2, 1), (2, 0), (1, 1)] {
        let packed = (code as usize) | ((value as usize & 0xFF) << 8);
        assert_eq!(decode_appbar(packed), (code, value));
    }
}

#[test]
fn a_post_that_fails_clears_the_one_in_flight_flag() {
    // No app window exists in a test: nothing can be posted.
    assert_eq!(app_hwnd(), 0);
    let flag = AtomicBool::new(false);
    post_once(&flag, WM_APP_MONITORS);
    assert!(
        !flag.load(Ordering::Acquire),
        "a later post is not blocked by a message that was never sent"
    );
    // A flag that is already set stays set and posts nothing.
    flag.store(true, Ordering::Release);
    post_once(&flag, WM_APP_MONITORS);
    assert!(flag.load(Ordering::Acquire));
    assert!(!post_wake());
}

#[test]
fn a_source_that_delivers_many_frames_queues_one_backdrop_message() {
    // No app window exists in a test: the post fails and clears the flag; with the flag set nothing is posted.
    post_backdrop();
    assert!(!BACKDROP_PENDING.load(Ordering::Acquire));
    BACKDROP_PENDING.store(true, Ordering::Release);
    post_backdrop();
    assert!(
        BACKDROP_PENDING.load(Ordering::Acquire),
        "a queued message is not posted again"
    );
    take_backdrop();
    assert!(
        !BACKDROP_PENDING.load(Ordering::Acquire),
        "the handler clears it first"
    );
}

#[test]
fn a_reveal_request_carries_the_monitor_point_or_none() {
    for p in [(0, 0), (2_560, 40), (-1_920, 1_000)] {
        assert_eq!(
            decode_reveal(1, dbb_taskbar::supervise::pack_point(p)),
            Some(p)
        );
    }
    assert_eq!(
        decode_reveal(0, 0),
        None,
        "no cursor position: the primary monitor"
    );
    assert_eq!(decode_reveal(0, 123), None);
}

#[test]
fn the_reveal_point_is_the_menu_anchor_else_the_cursor() {
    assert_eq!(
        reveal_point(Some((10, 20)), || panic!("the cursor is not read")),
        Some((10, 20))
    );
    assert_eq!(reveal_point(None, || Some((5, 6))), Some((5, 6)));
    assert_eq!(reveal_point(None, || None), None);
}

#[test]
fn the_app_messages_are_distinct() {
    let all = [
        WM_APP_ABN,
        WM_APP_APPBAR,
        WM_APP_MONITORS,
        WM_APP_FULLSCREEN,
        WM_APP_QUIT,
        WM_APP_SYSTEM,
        WM_APP_TASKBAR,
        WM_APP_RESTART,
        WM_APP_CURSOR,
        WM_APP_WAKE,
        WM_APP_REVEAL,
        WM_APP_BOOT,
        WM_APP_BACKDROP,
        WM_APP_RETRY_REFRACTION,
        WM_APP_AUDIO,
        WM_APP_NETWORK,
        WM_APP_BATTERY,
        WM_APP_FOREGROUND,
        WM_APP_TRAY,
        WM_APP_TRAY_HOST,
        WM_APP_EXPLORER_ANSWERED,
        WM_APP_MEDIA,
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(all[i + 1..].iter().all(|b| a != b));
    }
}

#[test]
fn a_media_post_that_fails_clears_the_one_in_flight_flag() {
    // No app window exists in a test: the post fails and clears the flag; with the flag set nothing is posted.
    post_media();
    assert!(!MEDIA_PENDING.load(Ordering::Acquire));
    MEDIA_PENDING.store(true, Ordering::Release);
    post_media();
    assert!(MEDIA_PENDING.load(Ordering::Acquire));
    take_media();
    assert!(!MEDIA_PENDING.load(Ordering::Acquire));
}
