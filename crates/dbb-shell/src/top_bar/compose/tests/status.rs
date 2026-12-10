//! Tests of the keyboard, Bluetooth and stats items: their place in the right group and the order a narrow bar gives them up in
//! (`docs/status-items-extra.md` 3.1, 6.4). The stats item's own layout is in `stats_item`.

use super::stats_item::stats_of;
use super::*;

/// Everything the right group can hold, the tray row collapsed.
pub(super) fn everything() -> Inputs {
    Inputs {
        display: true,
        bluetooth: Some(Glyph::Bluetooth),
        keyboard: Some("FR".into()),
        stats: Some(stats_of(["12%", "40%", "62°"])),
        tray: row(2, false),
        ..all_on()
    }
}

fn items(f: &Frame) -> Vec<Item> {
    f.areas.iter().map(|a| a.item).collect()
}

#[test]
fn the_right_group_runs_in_the_order_of_the_spec() {
    // D1: `chevron, stats, volume, Bluetooth, network, battery, keyboard, bell`, with the display item next to the speaker, left
    // of it, as it was before the three items came.
    let f = frame(&everything());
    assert_eq!(
        items(&f),
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::Tray,
            Item::Stats,
            Item::Display,
            Item::Volume,
            Item::Bluetooth,
            Item::Network,
            Item::Battery,
            Item::Keyboard,
            Item::Bell
        ]
    );
    // The plates touch: each item's left edge is the right edge of the one before it.
    let right_group: Vec<&Area> = f.areas.iter().skip(3).collect();
    for pair in right_group.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.item != Item::Tray {
            assert_eq!(a.rect.right, b.rect.left, "{:?} and {:?}", a.item, b.item);
        }
    }
    assert_eq!(f.area(Item::Bell).unwrap().right, 1920 - 8);
}

#[test]
fn the_keyboard_item_is_its_text_in_a_plate_between_the_battery_and_the_bell() {
    let f = frame(&everything());
    let (keyboard, bell, battery) = (
        f.area(Item::Keyboard).unwrap(),
        f.area(Item::Bell).unwrap(),
        f.area(Item::Battery).unwrap(),
    );
    // "FR": two characters of 7 px and a padding of 7 on both sides.
    assert_eq!(keyboard.width(), 2 * 7 + 2 * 7);
    assert_eq!((keyboard.right, battery.right), (bell.left, keyboard.left));
    let text = f.keyboard_text.as_ref().unwrap();
    assert_eq!(text.text, "FR");
    assert_eq!(text.origin, [(keyboard.left + 7 - TEXT_PAD) as f32, 8.0]);
    assert_eq!(text.opacity, 1.0);
}

#[test]
fn a_longer_layout_text_widens_the_keyboard_plate_towards_the_clock_only() {
    let short = frame(&everything());
    let long = frame(&Inputs {
        keyboard: Some("EN-US".into()),
        ..everything()
    });
    let (a, b) = (
        short.area(Item::Keyboard).unwrap(),
        long.area(Item::Keyboard).unwrap(),
    );
    assert_eq!(b.right, a.right, "the bell side stays");
    assert_eq!(b.width() - a.width(), 3 * 7);
    assert_eq!(long.area(Item::Bell), short.area(Item::Bell));
    // Everything left of it moves by the difference: the items nearer the edge never move.
    assert_eq!(
        short.area(Item::Battery).unwrap().left - long.area(Item::Battery).unwrap().left,
        3 * 7
    );
}

#[test]
fn without_a_text_there_is_no_keyboard_item() {
    let f = frame(&Inputs {
        keyboard: None,
        ..everything()
    });
    assert!(f.keyboard_text.is_none() && f.area(Item::Keyboard).is_none());
    // The battery then sits next to the bell.
    assert_eq!(
        f.area(Item::Battery).unwrap().right,
        f.area(Item::Bell).unwrap().left
    );
}

#[test]
fn the_bluetooth_item_is_a_glyph_in_a_plate_left_of_the_network_item() {
    for glyph in [
        Glyph::Bluetooth,
        Glyph::BluetoothOff,
        Glyph::BluetoothConnected,
    ] {
        let f = frame(&Inputs {
            bluetooth: Some(glyph),
            ..everything()
        });
        let (plate, network) = (
            f.area(Item::Bluetooth).unwrap(),
            f.area(Item::Network).unwrap(),
        );
        assert_eq!(plate.right, network.left);
        assert_eq!(plate.width(), 18 + 2 * 7);
        let (rect, shown) = f.bluetooth.unwrap();
        assert_eq!(shown, glyph);
        assert_eq!((rect.width(), rect.height()), (18, 18));
        assert_eq!((rect.left, rect.top), (plate.left + 7, (37 - 18) / 2));
    }
    let none = frame(&Inputs {
        bluetooth: None,
        ..everything()
    });
    assert!(none.bluetooth.is_none() && none.area(Item::Bluetooth).is_none());
}

#[test]
fn the_three_items_scale_with_the_monitor() {
    let one = frame(&everything());
    let two = frame(&Inputs {
        dpi: 192,
        strip_h: scale(37, 192),
        window_w: 3840,
        ..everything()
    });
    assert_eq!(
        two.area(Item::Bluetooth).unwrap().width(),
        2 * one.area(Item::Bluetooth).unwrap().width()
    );
    // The Fake text does not scale: the paddings (2 x 14), the glyphs, the gaps and the divider (their widths at 100 % are in
    // the sum, as in the test above) do; the three cells (28 each) stay.
    assert_eq!(
        two.area(Item::Stats).unwrap().width(),
        2 * 14 + 2 * ((16 + 2) + (8 + 16 + 2) + (5 + 1 + 1 + 12 + 1)) + 3 * 28
    );
    let (divider, glyph) = (two.stats.unwrap().divider.unwrap(), 2 * 16);
    assert_eq!(divider.width(), 2);
    assert!(divider.height() > 0 && divider.height() < glyph);
}

/// The right group's items from the bell inwards, the order a narrow bar keeps them in.
const FROM_THE_EDGE: [Item; 9] = [
    Item::Bell,
    Item::Keyboard,
    Item::Battery,
    Item::Network,
    Item::Bluetooth,
    Item::Volume,
    Item::Display,
    Item::Stats,
    Item::Tray,
];

#[test]
fn on_a_narrow_bar_the_items_go_in_the_order_of_the_spec() {
    // First given up first: the tray row's chevron, stats, display, volume, Bluetooth, network, battery, keyboard, bell.
    let mut counts = Vec::new();
    for w in 100..=2400 {
        let f = frame(&Inputs {
            window_w: w,
            title: Some("x".repeat(100)),
            ..everything()
        });
        let shown: Vec<bool> = FROM_THE_EDGE.iter().map(|i| f.area(*i).is_some()).collect();
        // What is shown is a run that starts at the bell: an item is on the bar only when every item nearer the edge is.
        for k in 1..shown.len() {
            assert!(!shown[k] || shown[k - 1], "w {w}: {shown:?}");
        }
        for pair in f.areas.windows(2) {
            assert!(pair[0].rect.right <= pair[1].rect.left, "w {w}: {pair:?}");
        }
        // Where the clock is, nothing of the group comes nearer to it than the gap.
        let Some(clock) = f.area(Item::Clock) else {
            continue;
        };
        let innermost = FROM_THE_EDGE
            .iter()
            .filter_map(|i| f.area(*i))
            .map(|r| r.left)
            .min();
        if let Some(left) = innermost {
            assert!(left - clock.right >= GROUP_GAP, "w {w}: too near the clock");
        }
        counts.push(shown.iter().filter(|s| **s).count());
    }
    // With the clock on the bar, more items fit as the bar widens, one at a time, up to all nine.
    assert!(counts.windows(2).all(|c| c[1] >= c[0]), "{counts:?}");
    assert_eq!(counts.last(), Some(&FROM_THE_EDGE.len()));
    for n in counts[0]..=FROM_THE_EDGE.len() {
        assert!(
            counts.contains(&n),
            "a width that holds {n} items: {counts:?}"
        );
    }
}

#[test]
fn the_stats_are_the_first_status_item_to_go_and_the_bell_the_last() {
    // The widest item is given up before the sun and the speaker; at some width only it is missing.
    let mut found = false;
    for w in 300..2400 {
        let f = frame(&Inputs {
            window_w: w,
            tray: None,
            ..everything()
        });
        if f.area(Item::Stats).is_none() && f.area(Item::Display).is_some() {
            found = true;
            for kept in [
                Item::Display,
                Item::Volume,
                Item::Bluetooth,
                Item::Network,
                Item::Battery,
                Item::Keyboard,
                Item::Bell,
            ] {
                assert!(f.area(kept).is_some(), "w {w}: {kept:?}");
            }
        }
    }
    assert!(found, "a width where only the stats item is left out");
    // The bell outlives every other status item.
    let tight = frame(&Inputs {
        window_w: 330,
        title: None,
        ..everything()
    });
    assert!(tight.area(Item::Bell).is_some());
}

#[test]
fn the_pointer_finds_each_of_the_three_items() {
    let f = frame(&everything());
    for item in [Item::Keyboard, Item::Bluetooth, Item::Stats] {
        let r = f.area(item).unwrap();
        assert_eq!(f.item_at((r.left + r.right) / 2, 18), Some(item));
    }
}
