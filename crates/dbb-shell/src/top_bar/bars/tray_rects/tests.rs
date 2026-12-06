use super::*;
use dbb_win::tray::table::IconKey;

fn view(hwnd: isize, uid: u32) -> IconView {
    IconView {
        key: IconKey::Id { hwnd, uid },
        hwnd,
        uid,
        version: 4,
        callback_msg: 0x401,
        tip: String::new(),
        show_tip: false,
        image: None,
        pid: 1,
    }
}

fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn slots_are_the_plates_moved_to_the_screen_and_the_icons_the_row_leaves_out_have_none() {
    let icons = [view(0x10, 1), view(0x20, 2), view(0x30, 3)];
    let area = |i: Item| match i {
        Item::TrayIcon(0) => Some(r(100, 0, 140, 48)),
        Item::TrayIcon(1) => Some(r(140, 0, 180, 48)),
        Item::Tray => Some(r(200, 0, 240, 48)),
        _ => None,
    };
    // A bar on the monitor left of the primary: its window starts at x -2560.
    let (slots, chevron) = screen_slots((-2560, 0), &icons, area);
    assert_eq!(
        slots.iter().map(|s| s.rect).collect::<Vec<_>>(),
        [
            Some(r(-2460, 0, -2420, 48)),
            Some(r(-2420, 0, -2380, 48)),
            None
        ]
    );
    assert_eq!(chevron, Some(r(-2360, 0, -2320, 48)));
    assert_eq!(
        slots.iter().map(|s| (s.hwnd, s.uid)).collect::<Vec<_>>(),
        [(0x10, 1), (0x20, 2), (0x30, 3)]
    );
}

#[test]
fn a_bar_below_the_top_of_its_monitor_and_without_a_chevron_is_placed_too() {
    let icons = [view(0x10, 1)];
    let (slots, chevron) = screen_slots((0, 30), &icons, |i| {
        matches!(i, Item::TrayIcon(0)).then(|| r(10, 0, 50, 40))
    });
    assert_eq!(slots[0].rect, Some(r(10, 30, 50, 70)));
    assert_eq!(chevron, None);
}

#[test]
fn the_bars_place_is_its_strip_on_its_monitor_not_the_whole_window() {
    // The window of the bar on the monitor above the primary; 37 px of strip, the rest of the window is glass film.
    let g = Geometry {
        window: r(0, -1440, 2560, -1360),
        monitor: r(0, -1440, 2560, 0),
        strip_h: 37,
        dpi: 96,
    };
    assert_eq!(
        place_of(&g),
        Place {
            strip: r(0, -1440, 2560, -1403),
            monitor: r(0, -1440, 2560, 0),
        }
    );
}
