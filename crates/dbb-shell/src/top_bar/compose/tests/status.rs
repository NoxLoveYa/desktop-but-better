//! Tests of the keyboard, Bluetooth and stats items: their place in the right group, the order a narrow bar gives them up in,
//! their plates, and that the stats item keeps its width while its values change (`docs/status-items-extra.md` 3.1, 6.4).

use dbb_config::ItemBackground;

use super::*;

fn seg(label: &str, value: &str, widest: &str) -> StatSegment {
    StatSegment {
        label: label.into(),
        value: value.into(),
        widest: widest.into(),
        graph: None,
    }
}

/// CPU, GPU and the temperature (the default values) showing `values`.
fn stats_of(values: [&str; 3]) -> StatsInputs {
    StatsInputs {
        segments: vec![
            seg("CPU", values[0], "100%"),
            seg("GPU", values[1], "100%"),
            seg("", values[2], "100°"),
        ],
    }
}

/// Everything the right group can hold, the tray row collapsed.
fn everything() -> Inputs {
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
fn the_stats_item_is_innermost_of_the_status_items_and_wraps_its_segments() {
    let f = frame(&everything());
    let (stats, display) = (f.area(Item::Stats).unwrap(), f.area(Item::Display).unwrap());
    assert_eq!(stats.right, display.left);
    // CPU and GPU: a 21 px label, 3 px, a 28 px cell. The temperature: its cell alone. Two gaps of 8, a padding of 7 each side.
    assert_eq!(stats.width(), 52 + 52 + 28 + 2 * 8 + 2 * 7);
    let placed = f.stats.as_ref().unwrap();
    let texts: Vec<&str> = placed.texts.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["CPU", "12%", "GPU", "40%", "62°"]);
    // Labels are dimmed, values are not.
    let opacities: Vec<f32> = placed.texts.iter().map(|l| l.opacity).collect();
    let dim = crate::top_bar::style::TITLE_OPACITY;
    assert_eq!(opacities, [dim, 1.0, dim, 1.0, 1.0]);
    // Left to right inside the plate, the first label a padding in.
    assert_eq!(
        placed.texts[0].origin[0],
        (stats.left + 7 - TEXT_PAD) as f32
    );
    for w in placed.texts.windows(2) {
        assert!(w[0].origin[0] < w[1].origin[0]);
    }
    assert!(placed.sparks.is_empty());
}

#[test]
fn the_stats_item_does_not_change_its_width_when_the_values_change() {
    let narrow = frame(&Inputs {
        stats: Some(stats_of(["5%", "7%", "9°"])),
        ..everything()
    });
    let wide = frame(&Inputs {
        stats: Some(stats_of(["100%", "100%", "100°"])),
        ..everything()
    });
    let dashes = frame(&Inputs {
        stats: Some(stats_of(["–", "–", "–"])),
        ..everything()
    });
    for other in [&wide, &dashes] {
        // The plate and everything around it stay where they are.
        assert_eq!(narrow.areas, other.areas);
        assert_eq!(narrow.area(Item::Stats), other.area(Item::Stats));
    }
    // The labels do not move either; the values are right-aligned in their cells: a shorter text starts further right.
    let (a, b) = (narrow.stats.unwrap(), wide.stats.unwrap());
    let ink_end = |l: &Label| l.origin[0] as i32 + TEXT_PAD + 7 * l.text.chars().count() as i32;
    for ((x, y), is_value) in a
        .texts
        .iter()
        .zip(&b.texts)
        .zip([false, true, false, true, true])
    {
        if is_value {
            assert_eq!(ink_end(x), ink_end(y), "{:?} / {:?}", x.text, y.text);
            assert!(x.origin[0] > y.origin[0]);
        } else {
            assert_eq!(x.origin, y.origin);
        }
    }
}

#[test]
fn another_set_of_values_changes_the_width() {
    // The width follows the kinds: one value fewer is a narrower item (the user switched it off).
    let two = frame(&Inputs {
        stats: Some(StatsInputs {
            segments: stats_of(["12%", "40%", "62°"]).segments[..2].to_vec(),
        }),
        ..everything()
    });
    let three = frame(&everything());
    assert!(two.area(Item::Stats).unwrap().width() < three.area(Item::Stats).unwrap().width());
    assert_eq!(
        two.area(Item::Stats).unwrap().right,
        three.area(Item::Stats).unwrap().right
    );
    // No segment, no item.
    let none = frame(&Inputs {
        stats: Some(StatsInputs { segments: vec![] }),
        ..everything()
    });
    assert!(none.stats.is_none() && none.area(Item::Stats).is_none());
}

#[test]
fn a_graph_segment_is_a_row_of_bars_in_a_cell_of_its_own_width() {
    let graph = |bars: [u8; SPARK_BARS]| StatSegment {
        graph: Some(bars),
        ..seg("CPU", "12%", "100%")
    };
    let item = |bars| Inputs {
        stats: Some(StatsInputs {
            segments: vec![graph(bars), seg("", "62°", "100°")],
        }),
        ..everything()
    };
    let (low, high) = (
        frame(&item([5; SPARK_BARS])),
        frame(&item([95; SPARK_BARS])),
    );
    assert_eq!(low.area(Item::Stats), high.area(Item::Stats));
    let placed = low.stats.as_ref().unwrap();
    // Label 21 + 3, ten bars of 2 and nine gaps of 1 (29), a gap of 8, the temperature's cell 28, the paddings.
    assert_eq!(
        low.area(Item::Stats).unwrap().width(),
        21 + 3 + 29 + 8 + 28 + 2 * 7
    );
    let spark = placed.sparks[0];
    assert_eq!((spark.rect.width(), spark.bar_w, spark.gap), (29, 2, 1));
    assert_eq!(spark.rect.height(), 14);
    assert_eq!(spark.rect.top, (37 - 14) / 2);
    // The graph's text is not drawn: the label and the temperature are.
    let texts: Vec<&str> = placed.texts.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["CPU", "62°"]);
    assert_eq!(
        high.stats.as_ref().unwrap().sparks[0].bars,
        [95; SPARK_BARS]
    );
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
    // The Fake text does not scale: the paddings (2 x 14), the gaps between segments (2 x 16) and between a label and its value
    // (2 x 6) do; the two labels (21 each) and the three cells (28 each) stay.
    assert_eq!(
        two.area(Item::Stats).unwrap().width(),
        2 * 14 + 2 * 16 + 2 * 6 + 2 * 21 + 3 * 28
    );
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

fn only(item: &str) -> ItemBackground {
    let mut b = ItemBackground::default();
    match item {
        "keyboard" => b.keyboard = true,
        "bluetooth" => b.bluetooth = true,
        "stats" => b.stats = true,
        other => panic!("{other}"),
    }
    b
}

#[test]
fn each_of_the_three_toggles_gives_a_plate_behind_its_item_only() {
    let f = frame(&everything());
    for (name, item) in [
        ("keyboard", Item::Keyboard),
        ("bluetooth", Item::Bluetooth),
        ("stats", Item::Stats),
    ] {
        let b = only(name);
        assert!(has_plate(&b, item), "{name}");
        assert!(b.any(), "{name}");
        let p = plates(&f, &b, 37, 96);
        assert_eq!(p.len(), 1, "{name}");
        assert_eq!(p[0].0, item, "{name}");
        let area = f.area(item).unwrap();
        assert_eq!(
            p[0].1.rect,
            Rect {
                left: area.left + 3,
                right: area.right - 3,
                ..area
            },
            "{name}"
        );
        assert_eq!(p[0].1.radius, area.height() / 2, "{name}");
    }
    // And none of the others' toggles reaches them.
    for item in [Item::Keyboard, Item::Bluetooth, Item::Stats] {
        assert!(!has_plate(&ItemBackground::default(), item));
    }
    let all = ItemBackground {
        keyboard: true,
        bluetooth: true,
        stats: true,
        ..ItemBackground::default()
    };
    let order: Vec<Item> = plates(&f, &all, 37, 96)
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    assert_eq!(order, [Item::Stats, Item::Bluetooth, Item::Keyboard]);
}

#[test]
fn a_plate_is_made_only_for_an_item_that_fit() {
    let all = ItemBackground {
        keyboard: true,
        bluetooth: true,
        stats: true,
        ..ItemBackground::default()
    };
    let narrow = frame(&Inputs {
        window_w: 420,
        tray: None,
        title: None,
        ..everything()
    });
    assert!(narrow.area(Item::Stats).is_none() && narrow.area(Item::Keyboard).is_some());
    let on_bar: Vec<Item> = plates(&narrow, &all, 37, 96)
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    assert!(!on_bar.contains(&Item::Stats));
    assert!(on_bar.contains(&Item::Keyboard));
}

#[test]
fn the_pointer_finds_each_of_the_three_items() {
    let f = frame(&everything());
    for item in [Item::Keyboard, Item::Bluetooth, Item::Stats] {
        let r = f.area(item).unwrap();
        assert_eq!(f.item_at((r.left + r.right) / 2, 18), Some(item));
    }
}
