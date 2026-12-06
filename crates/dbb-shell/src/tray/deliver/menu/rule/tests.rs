use super::*;

/// DISPLAY2 of the owner's setup: left of the primary monitor, a 28 px top bar in its work area.
const SECOND: Screen = Screen {
    id: 2,
    monitor: (-2560, 0, 0, 1440),
    work: (-2560, 28, 0, 1440),
};
const ANCHOR: (i32, i32) = (-281, 29);

fn seen(rect: Rect, monitor: isize) -> Seen {
    Seen {
        menu_like: true,
        rect,
        monitor,
        before: None,
        moved_size: None,
    }
}

#[test]
fn the_g_hub_menu_at_the_origin_goes_under_the_icon() {
    let verdict = decide(&seen((0, 0, 350, 253), 1), ANCHOR, &SECOND, 0);
    assert_eq!(verdict, Verdict::Move(-281 - 175, 29));
}

const POPUP: u32 = 0x8000_0000;
const CAPTION: u32 = 0x00C0_0000;
const OVERLAPPED: u32 = 0x00CF_0000;

#[test]
fn a_window_looks_like_a_menu_by_its_class_or_by_being_a_popup_without_a_caption() {
    // The classic menu window.
    assert!(looks_like_menu("#32768", 0, 0));
    // A popup with no caption.
    assert!(looks_like_menu("WinUIDesktopWin32WindowClass", POPUP, 0));
    assert!(
        looks_like_menu("Anything", POPUP | 0x0080_0000, 0),
        "a thin border only"
    );
    // G HUB's menu as read live: no popup, no caption, a topmost tool window.
    assert!(looks_like_menu(
        "WinUIDesktopWin32WindowClass",
        0x0403_0000,
        0x88
    ));
    // The app's own window: a caption, or neither a popup nor a topmost tool window.
    assert!(!looks_like_menu(
        "WinUIDesktopWin32WindowClass",
        OVERLAPPED,
        0x88
    ));
    assert!(!looks_like_menu("Anything", POPUP | CAPTION, 0));
    assert!(
        !looks_like_menu("Anything", 0x1000_0000, 0),
        "a child-less, non-popup style"
    );
    assert!(
        !looks_like_menu("Anything", 0x0403_0000, 0x80),
        "a tool window that is not topmost"
    );
}

#[test]
fn a_window_that_is_not_a_menu_is_never_moved() {
    let window = Seen {
        menu_like: false,
        ..seen((0, 0, 350, 253), 1)
    };
    assert_eq!(decide(&window, ANCHOR, &SECOND, 0), Verdict::Leave);
}

#[test]
fn a_menu_on_the_icons_monitor_is_left_alone() {
    let on_second = seen((-900, 29, -550, 282), 2);
    assert_eq!(decide(&on_second, ANCHOR, &SECOND, 0), Verdict::Leave);
}

#[test]
fn a_big_window_is_not_a_menu() {
    for rect in [(0, 0, 1280, 300), (0, 0, 300, 720), (0, 0, 1600, 900)] {
        assert_eq!(decide(&seen(rect, 1), ANCHOR, &SECOND, 0), Verdict::Leave);
    }
    // Just under half in both directions is still a menu.
    let almost = seen((0, 0, 1279, 719), 1);
    assert!(matches!(
        decide(&almost, ANCHOR, &SECOND, 0),
        Verdict::Move(..)
    ));
    assert_eq!(
        decide(&seen((0, 0, 0, 0), 1), ANCHOR, &SECOND, 0),
        Verdict::Leave,
        "an empty window"
    );
}

#[test]
fn a_window_that_was_visible_and_moved_is_the_apps_own() {
    let main = Seen {
        before: Some((100, 100, 400, 300)),
        ..seen((0, 0, 350, 253), 1)
    };
    assert_eq!(decide(&main, ANCHOR, &SECOND, 0), Verdict::Leave);
    // Visible at the click and still there: nothing new, and nothing to fix unless it is off the icon's monitor.
    let same = Seen {
        before: Some((0, 0, 350, 253)),
        ..seen((0, 0, 350, 253), 1)
    };
    assert!(matches!(
        decide(&same, ANCHOR, &SECOND, 0),
        Verdict::Move(..)
    ));
}

#[test]
fn at_most_three_moves_per_click() {
    let s = seen((0, 0, 350, 253), 1);
    for moves in 0..MAX_MOVES {
        assert!(matches!(
            decide(&s, ANCHOR, &SECOND, moves),
            Verdict::Move(..)
        ));
    }
    assert_eq!(decide(&s, ANCHOR, &SECOND, MAX_MOVES), Verdict::Leave);
}

#[test]
fn the_position_is_clamped_into_the_work_area() {
    let work = SECOND.work;
    // Right edge: the icon is near the end of the bar.
    assert_eq!(place((-20, 29), (350, 253), work), (-350, 29));
    // Left edge.
    assert_eq!(place((-2500, 29), (350, 253), work), (-2560, 29));
    // Above the work area (a bar that does not reserve room) and below it.
    assert_eq!(place((-1000, 5), (350, 253), work), (-1175, 28));
    assert_eq!(place((-1000, 1400), (350, 253), work), (-1175, 1440 - 253));
    // Too big for the area: left and top win.
    assert_eq!(place((-1000, 29), (3000, 2000), work), (-2560, 28));
}

#[test]
fn a_menu_that_changed_size_after_our_move_is_centred_again() {
    // We moved a 350 wide window; on this monitor it is 525 wide (another DPI).
    let grown = Seen {
        moved_size: Some((350, 253)),
        ..seen((-456, 29, 69, 408), 2)
    };
    assert_eq!(
        decide(&grown, ANCHOR, &SECOND, 1),
        Verdict::Move(-281 - 262, 29)
    );
    // Same size as when moved: the app's own later move on this monitor is left alone.
    let same = Seen {
        moved_size: Some((525, 379)),
        ..seen((-700, 90, -175, 469), 2)
    };
    assert_eq!(decide(&same, ANCHOR, &SECOND, 1), Verdict::Leave);
    // Already where it would go.
    let placed = Seen {
        moved_size: Some((350, 253)),
        ..seen((-456, 29, -106, 282), 2)
    };
    assert_eq!(decide(&placed, ANCHOR, &SECOND, 1), Verdict::Leave);
}
