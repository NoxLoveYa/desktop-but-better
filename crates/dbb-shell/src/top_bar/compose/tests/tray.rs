//! Tests of the tray row in the bar: the chevron, the icons and the "more" item.

use super::*;

#[test]
fn the_tray_chevron_is_the_innermost_item_left_of_the_speaker() {
    let f = frame(&Inputs {
        tray: row(3, false),
        ..all_on()
    });
    let (tray, volume) = (f.area(Item::Tray).unwrap(), f.area(Item::Volume).unwrap());
    assert_eq!(
        tray,
        Rect {
            left: volume.left - 30,
            top: 2,
            right: volume.left,
            bottom: 35
        },
        "16 + 2 * 7 wide, touching the speaker's plate"
    );
    let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
    assert_eq!(
        items,
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::Tray,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell
        ]
    );
    let glyph_box = f.tray.unwrap();
    assert_eq!(
        (
            glyph_box.width(),
            glyph_box.height(),
            glyph_box.left,
            glyph_box.top
        ),
        (16, 16, tray.left + 7, (37 - 16) / 2)
    );
    // The chevron moves neither the clock, nor the bell, nor the other status items.
    let without = frame(&all_on());
    assert!(without.tray.is_none() && without.area(Item::Tray).is_none());
    for item in [
        Item::Clock,
        Item::Bell,
        Item::Volume,
        Item::Network,
        Item::Battery,
    ] {
        assert_eq!(f.area(item), without.area(item), "{item:?}");
    }
    // Alone, it takes the far edge.
    let alone = frame(&Inputs {
        tray: row(3, false),
        bell: false,
        clock: String::new(),
        ..inputs()
    });
    assert_eq!(alone.area(Item::Tray).unwrap().right, 1920 - 8);
    // It scales with the monitor.
    let big = frame(&Inputs {
        tray: row(3, false),
        dpi: 192,
        strip_h: scale(37, 192),
        window_w: 3840,
        ..inputs()
    });
    assert_eq!(big.tray.unwrap().width(), 32);
}

#[test]
fn collapsed_the_row_is_the_chevron_alone_pointing_left_and_expanded_it_points_right_with_the_icons_before_it(
) {
    let collapsed = frame(&Inputs {
        tray: row(3, false),
        ..all_on()
    });
    assert!(
        !collapsed.tray_open,
        "collapsed: the chevron says \"show\", it points left"
    );
    assert!(collapsed.tray_icons.is_empty() && collapsed.tray_more.is_none());
    assert!(collapsed
        .areas
        .iter()
        .all(|a| !matches!(a.item, Item::TrayIcon(_) | Item::TrayMore)));

    let open = frame(&Inputs {
        tray: row(3, true),
        ..all_on()
    });
    assert!(
        open.tray_open,
        "expanded: the chevron says \"hide\", it points right"
    );
    assert_eq!(open.tray_icons.len(), 3);
    assert!(open.tray_more.is_none());
    let items: Vec<_> = open.areas.iter().map(|a| a.item).collect();
    assert_eq!(
        items,
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::TrayIcon(0),
            Item::TrayIcon(1),
            Item::TrayIcon(2),
            Item::Tray,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell
        ]
    );
    // Each icon has the status items' glyph size (18) in a plate of 18 + 2 * 7, and the plates touch: icons in order, the
    // chevron, the speaker.
    let (volume, chevron) = (
        open.area(Item::Volume).unwrap(),
        open.area(Item::Tray).unwrap(),
    );
    assert_eq!(
        chevron.right, volume.left,
        "the chevron touches the speaker's plate"
    );
    let mut at = open.area(Item::TrayIcon(0)).unwrap().left;
    for n in 0..3u16 {
        let plate = open.area(Item::TrayIcon(n)).unwrap();
        assert_eq!((plate.left, plate.width()), (at, 32), "icon {n}");
        let pic = open.tray_icons[n as usize];
        assert_eq!(
            (pic.width(), pic.height(), pic.left, pic.top),
            (18, 18, plate.left + 7, (37 - 18) / 2),
            "icon {n}"
        );
        at = plate.right;
    }
    assert_eq!(
        at, chevron.left,
        "the last icon touches the chevron's plate"
    );
    // The row moves nothing else: the clock and the other items are where they were.
    for item in [
        Item::Clock,
        Item::Bell,
        Item::Volume,
        Item::Network,
        Item::Battery,
    ] {
        assert_eq!(open.area(item), collapsed.area(item), "{item:?}");
    }
    // Without a tray row there is no chevron either.
    let none = frame(&all_on());
    assert!(none.tray.is_none() && none.tray_icons.is_empty() && !none.tray_open);
}

#[test]
fn the_chevron_stays_put_when_the_row_opens_and_closes() {
    for icons in [1, 3, 8] {
        let collapsed = frame(&Inputs {
            tray: row(icons, false),
            ..all_on()
        });
        let open = frame(&Inputs {
            tray: row(icons, true),
            ..all_on()
        });
        assert_eq!(
            collapsed.area(Item::Tray),
            open.area(Item::Tray),
            "{icons} icons: the plate"
        );
        assert_eq!(collapsed.tray, open.tray, "{icons} icons: the glyph");
        // Whatever is on the pointer's side of the chevron is where it was.
        for item in [Item::Volume, Item::Network, Item::Battery, Item::Bell] {
            assert_eq!(
                collapsed.area(item),
                open.area(item),
                "{icons} icons: {item:?}"
            );
        }
        // The icons are all to the chevron's left.
        let chevron = open.area(Item::Tray).unwrap();
        assert!(open.tray_icons.iter().all(|r| r.right <= chevron.left));
    }
    // Too narrow for every icon: the chevron still does not move.
    for w in 300..=1400 {
        let collapsed = frame(&Inputs {
            tray: row(8, false),
            window_w: w,
            ..all_on()
        });
        let open = frame(&Inputs {
            tray: row(8, true),
            window_w: w,
            ..all_on()
        });
        assert_eq!(collapsed.area(Item::Tray), open.area(Item::Tray), "w {w}");
    }
}

#[test]
fn the_icons_scale_with_the_monitor() {
    let one = frame(&Inputs {
        tray: row(2, true),
        ..inputs()
    });
    let two = frame(&Inputs {
        tray: row(2, true),
        dpi: 192,
        strip_h: scale(37, 192),
        window_w: 3840,
        ..inputs()
    });
    assert_eq!(two.tray_icons[0].width(), 2 * one.tray_icons[0].width());
    assert_eq!(
        two.area(Item::TrayIcon(1)).unwrap().width(),
        2 * one.area(Item::TrayIcon(1)).unwrap().width()
    );
}

#[test]
fn a_row_that_does_not_fit_shows_the_first_icons_then_the_more_item_and_never_reaches_the_clock() {
    let i = Inputs {
        tray: row(8, true),
        ..all_on()
    };
    let (mut saw_more, mut saw_all, mut saw_partial) = (false, false, false);
    for w in 300..=1400 {
        let f = frame(&Inputs {
            window_w: w,
            ..i.clone()
        });
        let icons = f.tray_icons.len();
        saw_all |= icons == 8 && f.tray_more.is_none();
        saw_more |= f.tray_more.is_some();
        saw_partial |= f.tray_more.is_some() && icons > 0;
        // The icons are the first ones, in order, each with its plate.
        for n in 0..icons {
            assert!(
                f.area(Item::TrayIcon(n as u16)).is_some(),
                "w {w}: icon {n}"
            );
        }
        assert!(
            f.area(Item::TrayIcon(icons as u16)).is_none(),
            "w {w}: only the shown ones have a plate"
        );
        if let Some(more) = f.area(Item::TrayMore) {
            // The more item follows the icons and touches the chevron, which is next to the speaker.
            let chevron = f.area(Item::Tray).unwrap();
            assert_eq!(more.right, chevron.left, "w {w}");
            if icons > 0 {
                assert_eq!(
                    f.area(Item::TrayIcon(icons as u16 - 1)).unwrap().right,
                    more.left,
                    "w {w}"
                );
            }
            assert_eq!(more.width(), 30, "w {w}");
        }
        if let (Some(c), Some(_)) = (f.area(Item::Clock), f.area(Item::Tray)) {
            let row_left = f
                .areas
                .iter()
                .filter(|a| matches!(a.item, Item::Tray | Item::TrayIcon(_) | Item::TrayMore))
                .map(|a| a.rect.left)
                .min()
                .unwrap();
            assert!(
                row_left >= c.right + GROUP_GAP,
                "w {w}: the row reaches the clock"
            );
        }
        // The row and the items after it never overlap.
        for pair in f.areas.windows(2) {
            assert!(pair[0].rect.right <= pair[1].rect.left, "w {w}: {pair:?}");
        }
    }
    assert!(saw_all && saw_more && saw_partial);
}

#[test]
fn the_title_is_cut_first_when_there_is_no_clock_and_the_row_takes_the_room() {
    // With a clock the row lives between the clock and the speaker, so the left text keeps its room; without one (a narrow
    // bar) the row takes room from the left text, which is cut before anything of the row.
    let narrow = |tray| Inputs {
        window_w: 800,
        clock: String::new(),
        title: Some("x".repeat(100)),
        tray,
        ..all_on()
    };
    let without = frame(&narrow(None));
    let with = frame(&narrow(row(4, true)));
    let width = |f: &Frame| {
        f.title
            .as_ref()
            .and_then(|t| t.style.max_width)
            .unwrap_or(u32::MAX)
    };
    assert!(
        width(&with) < width(&without),
        "the title gives up what the icons took: {} / {}",
        width(&with),
        width(&without)
    );
    assert_eq!(with.tray_icons.len(), 4, "every icon is still there");
}

#[test]
fn a_click_finds_an_icon_and_the_chevron_and_the_gaps_find_nothing() {
    let f = frame(&Inputs {
        tray: row(2, true),
        ..all_on()
    });
    for item in [Item::Tray, Item::TrayIcon(0), Item::TrayIcon(1)] {
        let a = f.area(item).unwrap();
        assert_eq!(f.item_at((a.left + a.right) / 2, 20), Some(item));
    }
    let chevron = f.area(Item::Tray).unwrap();
    assert_eq!(
        f.item_at(chevron.left - 1, 20),
        Some(Item::TrayIcon(1)),
        "the last icon's plate ends where the chevron's begins"
    );
    assert_eq!(f.item_at(chevron.left, 1), None, "above the plates");
}

#[test]
fn the_tray_chevron_is_the_first_item_a_narrow_bar_gives_up() {
    let i = Inputs {
        tray: row(3, false),
        title: Some("x".repeat(100)),
        ..all_on()
    };
    let (mut saw_all, mut saw_partial) = (false, false);
    for w in 100..=1400 {
        let f = frame(&Inputs {
            window_w: w,
            ..i.clone()
        });
        let group = [
            Item::Tray,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell,
        ];
        let shown: Vec<bool> = group.iter().map(|g| f.area(*g).is_some()).collect();
        for k in 0..group.len() - 1 {
            assert!(!shown[k] || shown[k + 1], "w {w}: {shown:?}");
        }
        saw_all |= shown.iter().all(|s| *s);
        saw_partial |= shown[0] != shown[4];
        if let Some(c) = f.area(Item::Clock) {
            assert!(
                (c.left + c.right - w).abs() <= 1,
                "w {w}: the clock stays centred"
            );
            if let Some(t) = f.area(Item::Tray) {
                assert!(
                    t.left >= c.right + GROUP_GAP,
                    "w {w}: the chevron reaches the clock"
                );
            }
        }
    }
    assert!(saw_all && saw_partial);
}
