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
fn a_launcher_start_carries_the_monitor_centre_or_none() {
    for p in [(0, 0), (2_560, 40), (-1_920, 1_000)] {
        assert_eq!(
            decode_launcher_start(1, dbb_taskbar::supervise::pack_point(p)),
            Some(p)
        );
    }
    assert_eq!(decode_launcher_start(0, 0), None, "the cursor's monitor");
    // No app window exists in a test: nothing is posted.
    assert!(!post_launcher_start(None));
    assert!(!post_launcher_start(Some(dbb_win::backdrop::Rect {
        left: 0,
        top: 0,
        right: 100,
        bottom: 50
    })));
}

#[test]
fn the_launcher_messages_are_listed_and_the_popup_frame_message_is_not_one_of_the_app_window() {
    let id = |name: &str| {
        APP_MESSAGES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|&(_, v)| v)
    };
    assert_eq!(id("switcher::WM_APP_LAUNCHER"), Some(WM_APP + 0x82));
    assert_eq!(id("launcher::WM_APP_LAUNCHER_DATA"), Some(WM_APP + 0x83));
    assert_eq!(id("WM_APP_LAUNCHER_START"), Some(WM_APP + 0x17));
    assert_eq!(id("WM_APP_STICKY_KEYS"), Some(WM_APP + 0x18));
    // The popup input windows' `WM_FRAME` (`popup::frame`) is their own: it must not equal an id the app window handles.
    assert!(APP_MESSAGES.iter().all(|&(_, v)| v != WM_APP + 0x50));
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
        WM_APP_LAUNCHER_START,
        WM_APP_STICKY_KEYS,
        WM_APP_DISPLAY,
        WM_APP_MIC,
        WM_APP_KEYBOARD,
        WM_APP_BLUETOOTH,
        WM_APP_STATS,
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

#[test]
fn every_message_id_of_the_app_window_is_its_own() {
    let mut seen: Vec<(u32, &str)> = Vec::new();
    for &(name, id) in APP_MESSAGES.iter().chain(dock_extras::APP_MESSAGES) {
        assert!(id > WM_APP, "{name} is not a WM_APP + n message");
        if let Some((_, other)) = seen.iter().find(|(v, _)| *v == id) {
            panic!("{name} and {other} are both WM_APP + {:#x}", id - WM_APP);
        }
        seen.push((id, name));
    }
}

#[test]
fn every_timer_id_of_the_app_window_is_its_own() {
    let mut seen: Vec<(usize, &str)> = Vec::new();
    for &(name, id) in APP_TIMERS.iter().chain(dock_extras::APP_TIMERS) {
        if let Some((_, other)) = seen.iter().find(|(v, _)| *v == id) {
            panic!("{name} and {other} are both timer {id:#x}");
        }
        seen.push((id, name));
    }
}

#[test]
fn the_dock_extras_ids_are_the_reserved_block_and_the_timers_of_the_spec() {
    // docs/dock-extras.md 2.4: `WM_APP + 0x84..=0x8F` is reserved; the timers are 18, 16 and 17 (15 is the display's
    // revert timer).
    let block = (WM_APP + 0x84)..=(WM_APP + 0x8F);
    assert_eq!(dock_extras::APP_MESSAGES.len(), 8);
    for &(name, id) in dock_extras::APP_MESSAGES {
        assert!(block.contains(&id), "{name} is outside the reserved block");
        assert!(
            name.contains("::"),
            "{name}: the msgs-block test skips paths"
        );
    }
    assert_eq!(dock_extras::WM_APP_JUMP, WM_APP + 0x84);
    assert_eq!(dock_extras::WM_APP_DRAG_OUT, WM_APP + 0x8A);
    assert_eq!(dock_extras::WM_APP_BIN_KEY, WM_APP + 0x8B);
    assert_eq!(
        dock_extras::APP_TIMERS
            .iter()
            .map(|t| t.1)
            .collect::<Vec<_>>(),
        [18, 16, 17]
    );
    // No id of the other blocks falls inside it.
    assert!(APP_MESSAGES.iter().all(|(_, id)| !block.contains(id)));
}

#[test]
fn the_msgs_block_stays_below_the_menu_message() {
    let top = APP_MESSAGES
        .iter()
        .filter(|(n, _)| n.starts_with("WM_APP_") && !n.contains("::"))
        .map(|&(_, id)| id)
        .max()
        .unwrap();
    assert!(
        top < crate::menu::WM_APP_MENU,
        "the msgs block reached the menu's message: move the menu's"
    );
}

#[test]
fn a_display_change_is_told_to_the_monitors_handler_once() {
    assert!(!take_display_change());
    post_display_change();
    assert!(take_display_change());
    assert!(!take_display_change(), "once");
}
