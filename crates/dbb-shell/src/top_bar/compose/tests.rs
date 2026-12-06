use super::*;
use dbb_win::text::Weight;

/// 7 px per character, an ellipsis is one character, images are 4 px wider and 21 tall.
struct Fake;

impl Measure for Fake {
    fn image(&self, text: &str, style: TextStyle) -> Option<[i32; 2]> {
        let n = text.chars().count() as i32;
        if n == 0 {
            return None;
        }
        let mut ink = 7 * n;
        if let Some(m) = style.max_width {
            let budget = m as i32 - 2 * TEXT_PAD;
            if ink > budget {
                if budget < 7 {
                    return None;
                }
                ink = budget / 7 * 7;
            }
        }
        Some([ink + 2 * TEXT_PAD, 21])
    }
}

fn inputs() -> Inputs {
    Inputs {
        window_w: 1920,
        strip_h: 37,
        dpi: 96,
        name: Some("Finder".into()),
        title: Some("Documents".into()),
        clock: "Fri 4 Dec 21:42".into(),
        bell: true,
        volume: None,
        network: None,
        battery: None,
        tray: None,
    }
}

/// The tray row with `icons` icons, collapsed or expanded.
fn row(icons: usize, expanded: bool) -> Option<TrayRow> {
    Some(TrayRow { expanded, icons })
}

fn battery_item(text: &str) -> Option<battery::Item> {
    Some(battery::Item {
        glyph: Glyph::Battery4,
        text: text.into(),
    })
}

fn frame(i: &Inputs) -> Frame {
    compose(i, &Fake)
}

#[test]
fn the_left_group_runs_logo_name_title_from_the_edge() {
    let f = frame(&inputs());
    // Logo: plate 8..8+18+14 = 8..40, glyph 18 wide centred in it.
    assert_eq!(
        f.area(Item::Logo).unwrap(),
        Rect {
            left: 8,
            top: 2,
            right: 40,
            bottom: 35
        }
    );
    assert_eq!(
        f.logo,
        Rect {
            left: 15,
            top: 9,
            right: 33,
            bottom: 27
        }
    );
    // Name ink starts a padding after the plate; its own plate wraps it with the same padding.
    let (n, t) = (f.name.as_ref().unwrap(), f.title.as_ref().unwrap());
    assert_eq!(n.origin[0], 40.0 + 7.0 - 2.0);
    assert_eq!(
        f.area(Item::AppName).unwrap(),
        Rect {
            left: 40,
            top: 2,
            right: 40 + 14 + 42,
            bottom: 35
        }
    );
    // The title follows the name by two paddings of ink, and carries the title opacity.
    assert_eq!(t.origin[0], 40.0 + 7.0 + 42.0 + 14.0 - 2.0);
    assert_eq!(t.opacity, super::super::style::TITLE_OPACITY);
    assert!(t.style.max_width.is_none(), "a title that fits is not cut");
    // Text is centred vertically in the strip: (37 - 21) / 2.
    assert_eq!(n.origin[1], 8.0);
}

/// Ink end of a label whose text is cut to its style's width.
fn ink_end(l: &Label) -> i32 {
    l.origin[0] as i32 + Fake.image(&l.text, l.style).unwrap()[0] - TEXT_PAD
}

fn all_on() -> Inputs {
    Inputs {
        volume: Some(Glyph::Speaker2),
        network: Some(Glyph::Wifi3),
        battery: battery_item("83%"),
        ..inputs()
    }
}

#[test]
fn the_clock_is_centred_on_the_bar_and_the_bell_is_at_the_far_edge() {
    let f = frame(&inputs());
    let (bell_plate, clock_plate) = (f.area(Item::Bell).unwrap(), f.area(Item::Clock).unwrap());
    // Bell: 16 + 2 * 7 wide, its right edge 8 from the window's.
    assert_eq!(
        bell_plate,
        Rect {
            left: 1920 - 8 - 30,
            top: 2,
            right: 1920 - 8,
            bottom: 35
        }
    );
    let bell = f.bell.unwrap();
    assert_eq!((bell.width(), bell.height()), (16, 16));
    assert_eq!(bell.left, bell_plate.left + 7);
    // Clock: 15 chars * 7 + 14 wide, centred: (1920 - 119) / 2.
    assert_eq!(
        clock_plate,
        Rect {
            left: 900,
            top: 2,
            right: 1019,
            bottom: 35
        }
    );
    assert_eq!(
        f.clock.unwrap().origin[0],
        (clock_plate.left + 7 - 2) as f32
    );
    // An odd window width rounds the plate down.
    let odd = frame(&Inputs {
        window_w: 1921,
        ..inputs()
    });
    assert_eq!(odd.area(Item::Clock).unwrap().left, 901);
}

#[test]
fn the_clock_stays_centred_whatever_is_on_the_right() {
    for (window_w, dpi) in [(1920, 96), (1366, 96), (2560, 144), (3840, 192)] {
        for mask in 0..16u8 {
            let i = Inputs {
                window_w,
                dpi,
                strip_h: scale(37, dpi),
                bell: mask & 1 != 0,
                volume: (mask & 2 != 0).then_some(Glyph::Speaker1),
                network: (mask & 4 != 0).then_some(Glyph::Wifi2),
                battery: if mask & 8 != 0 {
                    battery_item("5%")
                } else {
                    None
                },
                ..inputs()
            };
            let f = frame(&i);
            let c = f.area(Item::Clock).expect("room for the clock");
            assert!(
                (c.left + c.right - window_w).abs() <= 1,
                "{window_w}@{dpi} mask {mask}: {c:?}"
            );
            for item in [Item::Bell, Item::Volume, Item::Network, Item::Battery] {
                let wanted = match item {
                    Item::Bell => i.bell,
                    Item::Volume => i.volume.is_some(),
                    Item::Network => i.network.is_some(),
                    _ => i.battery.is_some(),
                };
                let a = f.area(item);
                assert_eq!(
                    a.is_some(),
                    wanted,
                    "{window_w}@{dpi} mask {mask}: {item:?}"
                );
                if let Some(a) = a {
                    assert!(
                        a.left >= c.right + scale(GROUP_GAP, dpi),
                        "{item:?} is right of the clock"
                    );
                }
            }
            for w in f.areas.windows(2) {
                assert!(w[0].rect.right <= w[1].rect.left, "plates overlap: {w:?}");
            }
        }
    }
}

#[test]
fn the_status_items_and_the_bell_run_volume_network_battery_bell() {
    let f = frame(&all_on());
    let (bell, battery, network, volume) = (
        f.area(Item::Bell).unwrap(),
        f.area(Item::Battery).unwrap(),
        f.area(Item::Network).unwrap(),
        f.area(Item::Volume).unwrap(),
    );
    // The bell at the far edge, then the battery (20 + 2 + 21 + 2 * 7), the network (18 + 14) and the speaker.
    assert_eq!(bell.right, 1920 - 8);
    assert_eq!(
        battery,
        Rect {
            left: bell.left - 57,
            top: 2,
            right: bell.left,
            bottom: 35
        }
    );
    assert_eq!(
        network,
        Rect {
            left: battery.left - 32,
            top: 2,
            right: battery.left,
            bottom: 35
        }
    );
    assert_eq!(
        volume,
        Rect {
            left: network.left - 32,
            top: 2,
            right: network.left,
            bottom: 35
        }
    );
    let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
    assert_eq!(
        items,
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell
        ]
    );
    let (glyph_box, glyph) = f.volume.unwrap();
    assert_eq!(glyph, Glyph::Speaker2);
    assert_eq!((glyph_box.width(), glyph_box.height()), (18, 18));
    assert_eq!(glyph_box.left, volume.left + 7);
    let (glyph_box, glyph) = f.network.unwrap();
    assert_eq!(
        (glyph, glyph_box.width(), glyph_box.left),
        (Glyph::Wifi3, 18, network.left + 7)
    );
    // The status items move neither the clock nor the bell.
    let without = frame(&inputs());
    assert_eq!(f.area(Item::Clock), without.area(Item::Clock));
    assert_eq!(f.area(Item::Bell), without.area(Item::Bell));
    assert!(
        without.volume.is_none()
            && without.network.is_none()
            && without.area(Item::Volume).is_none()
    );
    // Each alone sits next to the bell.
    let alone = frame(&Inputs {
        network: Some(Glyph::Ethernet),
        ..inputs()
    });
    assert_eq!(
        alone.area(Item::Network).unwrap().right,
        alone.area(Item::Bell).unwrap().left
    );
}

#[test]
fn the_title_is_cut_before_the_clock_not_before_the_status_items() {
    let long = "x".repeat(1000);
    let f = frame(&Inputs {
        title: Some(long),
        ..all_on()
    });
    let title = f.title.as_ref().expect("a title with room is shown");
    assert!(title.style.max_width.is_some());
    assert!(ink_end(title) + PAD_X + GROUP_GAP <= f.area(Item::Clock).unwrap().left);
    // The right group is not what it stays clear of: the text may not reach it either way.
    assert!(ink_end(title) < f.area(Item::Volume).unwrap().left);
}

#[test]
fn the_battery_item_wraps_the_glyph_and_the_text() {
    let f = frame(&all_on());
    let battery = f.area(Item::Battery).unwrap();
    let (glyph_box, glyph) = f.battery.unwrap();
    assert_eq!(glyph, Glyph::Battery4);
    assert_eq!((glyph_box.width(), glyph_box.height()), (20, 20));
    assert_eq!(
        (glyph_box.left, glyph_box.top),
        (battery.left + 7, (37 - 20) / 2)
    );
    // The percentage follows the glyph box by the gap; text is centred vertically like the clock's.
    let text = f.battery_text.as_ref().unwrap();
    assert_eq!(text.text, "83%");
    assert_eq!(
        text.origin,
        [(glyph_box.right + BATTERY_GAP - TEXT_PAD) as f32, 8.0]
    );
    assert_eq!(text.opacity, 1.0);
    // The ink of the text ends one padding before the plate's end.
    assert_eq!(text.origin[0] as i32 + TEXT_PAD + 21 + PAD_X, battery.right);
    // The battery item moves neither the clock nor the bell.
    let without = frame(&Inputs {
        volume: Some(Glyph::Speaker2),
        network: Some(Glyph::Wifi3),
        ..inputs()
    });
    assert_eq!(f.area(Item::Clock), without.area(Item::Clock));
    assert_eq!(f.area(Item::Bell), without.area(Item::Bell));
    assert!(
        without.battery.is_none()
            && without.battery_text.is_none()
            && without.area(Item::Battery).is_none()
    );
}

#[test]
fn the_battery_item_alone_takes_the_far_edge_and_a_wider_text_widens_its_plate() {
    let f = frame(&Inputs {
        battery: battery_item("100%"),
        bell: false,
        clock: String::new(),
        ..inputs()
    });
    assert!(f.clock.is_none());
    let plate = f.area(Item::Battery).unwrap();
    assert_eq!(plate.right, 1920 - 8);
    assert_eq!(plate.width(), 20 + 2 + 28 + 14, "four characters");
    // 100 % is wider than 9 %: the item grows to the left only.
    let nine = frame(&Inputs {
        battery: battery_item("9%"),
        bell: false,
        clock: String::new(),
        ..inputs()
    });
    assert_eq!(nine.area(Item::Battery).unwrap().width(), 20 + 2 + 14 + 14);
    assert_eq!(nine.area(Item::Battery).unwrap().right, plate.right);
}

#[test]
fn a_text_that_cannot_be_measured_leaves_the_glyph_alone_in_its_plate() {
    struct NoText;
    impl Measure for NoText {
        fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
            None
        }
    }
    let f = compose(
        &Inputs {
            battery: battery_item("83%"),
            ..inputs()
        },
        &NoText,
    );
    assert!(f.battery_text.is_none());
    let plate = f.area(Item::Battery).expect("the glyph stays");
    assert_eq!(plate.width(), 20 + 14);
    assert_eq!(f.battery.unwrap().0.left, plate.left + 7);
}

#[test]
fn the_battery_item_scales_with_the_monitor() {
    let one = frame(&Inputs {
        battery: battery_item("83%"),
        ..inputs()
    });
    let two = frame(&Inputs {
        dpi: 192,
        strip_h: scale(37, 192),
        window_w: 3840,
        battery: battery_item("83%"),
        ..inputs()
    });
    assert_eq!(
        two.battery.unwrap().0.width(),
        2 * one.battery.unwrap().0.width()
    );
    // The Fake text does not scale: only the glyph, the gap and the paddings double.
    assert_eq!(
        two.area(Item::Battery).unwrap().width(),
        2 * (20 + 2 + 14) + 21
    );
}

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

#[test]
fn the_network_item_alone_takes_the_far_edge() {
    let f = frame(&Inputs {
        network: Some(Glyph::NetworkOff),
        bell: false,
        clock: String::new(),
        ..inputs()
    });
    assert!(f.clock.is_none());
    assert_eq!(f.area(Item::Network).unwrap().right, 1920 - 8);
}

#[test]
fn the_volume_item_alone_takes_the_far_edge() {
    let f = frame(&Inputs {
        volume: Some(Glyph::Speaker0),
        bell: false,
        clock: String::new(),
        ..inputs()
    });
    assert!(f.clock.is_none());
    assert_eq!(f.area(Item::Volume).unwrap().right, 1920 - 8);
}

#[test]
fn without_the_bell_the_clock_stays_in_the_middle_and_the_status_items_take_the_far_edge() {
    let f = frame(&Inputs {
        bell: false,
        ..all_on()
    });
    assert!(f.bell.is_none() && f.area(Item::Bell).is_none());
    assert_eq!(f.area(Item::Clock), frame(&inputs()).area(Item::Clock));
    assert_eq!(f.area(Item::Battery).unwrap().right, 1920 - 8);
}

#[test]
fn a_long_title_is_cut_before_the_clock() {
    let long = "x".repeat(1000);
    for (window_w, dpi) in [
        (1920, 96),
        (1366, 96),
        (2560, 144),
        (1280, 120),
        (3840, 192),
    ] {
        let f = frame(&Inputs {
            window_w,
            dpi,
            title: Some(long.clone()),
            strip_h: scale(37, dpi),
            ..inputs()
        });
        let clock = f.area(Item::Clock).unwrap();
        let title = f.title.expect("a title with room is shown");
        assert!(
            title.style.max_width.is_some(),
            "the title is cut by an ellipsis"
        );
        assert_eq!(
            title.text, long,
            "the text is untouched; the rasteriser cuts it"
        );
        // The label reaches the group gap before the clock's plate and no further.
        let ink_end = ink_end(&title);
        assert!(
            ink_end + scale(PAD_X, dpi) + scale(GROUP_GAP, dpi) <= clock.left,
            "{window_w}@{dpi}: {ink_end} vs {clock:?}"
        );
    }
}

#[test]
fn a_title_that_would_be_a_stub_is_dropped_and_the_name_stays() {
    let i = Inputs {
        window_w: 600,
        title: Some("x".repeat(100)),
        ..all_on()
    };
    let mut saw_cut = false;
    let mut saw_dropped = false;
    for w in (200..=1200).step_by(2) {
        let f = frame(&Inputs {
            window_w: w,
            ..i.clone()
        });
        if let (Some(_), Some(t)) = (&f.name, &f.title) {
            saw_cut |= t.style.max_width.is_some();
        }
        saw_dropped |= f.name.is_some() && f.title.is_none();
        if let (Some(n), Some(c)) = (f.area(Item::AppName), f.area(Item::Clock)) {
            assert!(
                n.right + GROUP_GAP <= c.left,
                "w {w}: the name reaches the clock"
            );
        }
    }
    assert!(saw_cut && saw_dropped);
}

#[test]
fn on_a_narrow_bar_the_right_group_gives_up_items_but_never_touches_the_clock() {
    let i = Inputs {
        title: Some("x".repeat(100)),
        ..all_on()
    };
    let (mut saw_all, mut saw_partial, mut saw_no_clock) = (false, false, false);
    for w in 100..=1400 {
        let f = frame(&Inputs {
            window_w: w,
            ..i.clone()
        });
        let group = [Item::Volume, Item::Network, Item::Battery, Item::Bell];
        let shown: Vec<bool> = group.iter().map(|g| f.area(*g).is_some()).collect();
        // Items drop from the clock outwards: what is shown is a run that ends at the bell.
        for k in 0..3 {
            assert!(!shown[k] || shown[k + 1], "w {w}: {shown:?}");
        }
        saw_all |= shown.iter().all(|s| *s);
        saw_partial |= shown.iter().any(|s| *s) && !shown.iter().all(|s| *s);
        for w2 in f.areas.windows(2) {
            assert!(
                w2[0].rect.right <= w2[1].rect.left,
                "w {w}: plates overlap: {w2:?}"
            );
        }
        match f.area(Item::Clock) {
            Some(c) => {
                assert!(
                    (c.left + c.right - w).abs() <= 1,
                    "w {w}: the clock is centred"
                );
                for a in f.areas.iter().filter(|a| a.item != Item::Clock) {
                    let apart = if a.rect.right <= c.left {
                        c.left - a.rect.right
                    } else {
                        a.rect.left - c.right
                    };
                    assert!(
                        apart >= GROUP_GAP,
                        "w {w}: {:?} is {apart} px from the clock",
                        a.item
                    );
                }
                for l in [&f.name, &f.title].into_iter().flatten() {
                    assert!(
                        ink_end(l) + PAD_X + GROUP_GAP <= c.left,
                        "w {w}: the left text reaches the clock"
                    );
                }
            }
            None => saw_no_clock = true,
        }
    }
    assert!(saw_all && saw_partial && saw_no_clock);
}

#[test]
fn a_long_name_is_cut_and_takes_no_title() {
    let f = frame(&Inputs {
        window_w: 560,
        name: Some("N".repeat(60)),
        ..inputs()
    });
    assert!(f.title.is_none());
    let n = f.name.as_ref().expect("the cut name is shown");
    assert!(n.style.max_width.is_some());
    assert!(f.area(Item::AppName).unwrap().right + GROUP_GAP <= f.area(Item::Clock).unwrap().left);
}

#[test]
fn a_very_narrow_bar_keeps_the_logo() {
    let f = frame(&Inputs {
        window_w: 120,
        ..inputs()
    });
    assert!(f.area(Item::Logo).is_some() && f.name.is_none() && f.title.is_none());
    // The clock would touch the logo: it is left out, the bell stays.
    assert!(f.clock.is_none() && f.area(Item::Clock).is_none() && f.area(Item::Bell).is_some());
}

#[test]
fn no_front_app_shows_the_logo_alone_on_the_left() {
    let f = frame(&Inputs {
        name: None,
        title: Some("ignored".into()),
        ..inputs()
    });
    assert!(f.name.is_none() && f.title.is_none());
    assert_eq!(
        f.areas.iter().map(|a| a.item).collect::<Vec<_>>(),
        [Item::Logo, Item::Clock, Item::Bell]
    );
}

#[test]
fn no_title_leaves_the_name_alone() {
    let f = frame(&Inputs {
        title: None,
        ..inputs()
    });
    assert!(f.title.is_none() && f.name.is_some());
}

#[test]
fn the_areas_are_in_the_strip_in_order_and_apart() {
    let f = frame(&inputs());
    let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
    assert_eq!(items, [Item::Logo, Item::AppName, Item::Clock, Item::Bell]);
    for a in &f.areas {
        assert!(
            a.rect.top > 0 && a.rect.bottom < 37 && a.rect.left >= 0 && a.rect.right <= 1920,
            "{a:?}"
        );
    }
    for w in f.areas.windows(2) {
        assert!(w[0].rect.right <= w[1].rect.left, "plates overlap: {w:?}");
    }
}

#[test]
fn a_point_finds_its_item_and_the_gap_finds_none() {
    let f = frame(&inputs());
    let centre = |item: Item| {
        let r = f.area(item).unwrap();
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    };
    let with_tray = frame(&Inputs {
        tray: row(1, false),
        ..inputs()
    });
    let t = with_tray.area(Item::Tray).unwrap();
    assert_eq!(
        with_tray.item_at((t.left + t.right) / 2, 20),
        Some(Item::Tray)
    );
    for item in [Item::Logo, Item::AppName, Item::Clock, Item::Bell] {
        let (x, y) = centre(item);
        assert_eq!(f.item_at(x, y), Some(item));
    }
    let name = f.area(Item::AppName).unwrap();
    // The title is not clickable.
    assert_eq!(f.item_at(name.right + 30, 20), None);
    assert_eq!(f.item_at(name.left, 0), None, "above the plate");
    assert_eq!(f.item_at(-1, 20), None);
}

#[test]
fn the_layout_scales_with_the_monitor() {
    let one = frame(&inputs());
    let two = frame(&Inputs {
        dpi: 192,
        strip_h: scale(37, 192),
        window_w: 3840,
        ..inputs()
    });
    // Fake text does not scale: the logo and bell plates double.
    assert_eq!(
        two.area(Item::Logo).unwrap().width(),
        2 * one.area(Item::Logo).unwrap().width()
    );
    assert_eq!(two.bell.unwrap().width(), 32);
    assert_eq!(two.logo.width(), 36);
}

#[test]
fn the_texts_are_tidied_and_a_repeated_title_is_left_out() {
    assert_eq!(
        left_text(Some(" Finder "), Some("Docs\r\n- Work\t"), true),
        (Some("Finder".into()), Some("Docs - Work".into()))
    );
    assert_eq!(
        left_text(Some("Notepad"), Some("notepad"), true),
        (Some("Notepad".into()), None)
    );
    assert_eq!(
        left_text(Some("Finder"), Some("Docs"), false),
        (Some("Finder".into()), None)
    );
    assert_eq!(
        left_text(Some("Finder"), Some("  "), true),
        (Some("Finder".into()), None)
    );
    assert_eq!(
        left_text(Some(" "), Some("Docs"), true),
        (None, None),
        "no name, no title"
    );
    assert_eq!(left_text(None, Some("Docs"), true), (None, None));
}

#[test]
fn the_text_never_scales_below_the_floor_and_keeps_its_weights() {
    // top_bar.scale 0.25 .. 0.75 on a 100 % monitor.
    for dpi in [24, 48, 72] {
        let st = styles(dpi);
        assert_eq!([st.name.px, st.text.px], [12, 12], "dpi {dpi}");
    }
    let full = styles(96);
    assert_eq!([full.name.px, full.text.px], [13, 13]);
    let big = styles(192);
    assert_eq!([big.name.px, big.text.px], [26, 26]);
    let st = styles(96);
    assert_eq!(
        [st.name.weight, st.text.weight],
        [Weight::Semibold, Weight::Regular]
    );
}

#[test]
fn the_strip_grows_to_hold_text_that_cannot_shrink() {
    // Fake images are 21 tall: 17 of ink. At 100 %: 17 + 2 * 3 = 23, under the 37 of the setting.
    assert_eq!(min_strip_h(96, &Fake), 23);
    // At 50 % the setting gives 19 but the text still needs 17 + 2 * 2.
    assert_eq!(min_strip_h(48, &Fake), 17 + 4);
    assert!(min_strip_h(48, &Fake) > scale(37, 48) - 1);
    // Nothing measurable: only the insets.
    struct Nothing;
    impl Measure for Nothing {
        fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
            None
        }
    }
    assert_eq!(min_strip_h(96, &Nothing), 6);
}

#[test]
fn the_background_strip_is_the_whole_window_edge_to_edge_and_square() {
    let p = background(true, 1920, 37).expect("a piece while the background is on");
    assert_eq!(
        p.rect,
        Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 37
        }
    );
    assert_eq!(p.radius, 0);
    assert!(
        background(false, 1920, 37).is_none(),
        "no piece while it is off: no glass, no source"
    );
    for (w, h) in [(2560, 28), (1920, 37), (3840, 56)] {
        let p = background(true, w, h).unwrap();
        assert_eq!(
            (
                p.rect.left,
                p.rect.top,
                p.rect.width(),
                p.rect.height(),
                p.radius
            ),
            (0, 0, w, h, 0)
        );
    }
}

#[test]
fn the_strip_has_one_hairline_along_its_bottom_edge_only() {
    assert_eq!(
        strip_line(1920, 37),
        Rect {
            left: 0,
            top: 36,
            right: 1920,
            bottom: 37
        }
    );
    // One physical pixel at every scale: a 200 % bar (56 px) has the same hairline.
    assert_eq!(
        strip_line(2560, 56),
        Rect {
            left: 0,
            top: 55,
            right: 2560,
            bottom: 56
        }
    );
    for strip_h in [1, 24, 37, 111] {
        let l = strip_line(1920, strip_h);
        assert!(
            l.bottom == strip_h && l.left == 0 && l.right == 1920 && l.height() == 1,
            "strip {strip_h}: {l:?}"
        );
    }
    assert_eq!(strip_line(1920, 0).height(), 0, "no bar, no line");
}

fn only(item: &str) -> ItemBackground {
    let mut b = ItemBackground::default();
    match item {
        "windows" => b.windows = true,
        "app" => b.app = true,
        "clock" => b.clock = true,
        "tray" => b.tray = true,
        "volume" => b.volume = true,
        "network" => b.network = true,
        "battery" => b.battery = true,
        "bell" => b.bell = true,
        other => panic!("{other}"),
    }
    b
}

fn every_element() -> Inputs {
    Inputs {
        tray: row(3, true),
        ..all_on()
    }
}

#[test]
fn each_element_toggle_gives_a_plate_behind_that_element_only() {
    let f = frame(&every_element());
    assert!(
        plates(&f, &ItemBackground::default(), 37, 96).is_empty(),
        "all off: no plates, no glass"
    );
    for (name, item) in [
        ("windows", Item::Logo),
        ("app", Item::AppName),
        ("clock", Item::Clock),
        ("tray", Item::Tray),
        ("volume", Item::Volume),
        ("network", Item::Network),
        ("battery", Item::Battery),
        ("bell", Item::Bell),
    ] {
        let b = only(name);
        assert!(has_plate(&b, item), "{name}");
        let p = plates(&f, &b, 37, 96);
        assert_eq!(p.len(), 1, "{name}");
        assert_eq!(p[0].0, item, "{name}");
        // The hover plate's rectangle (2 px in from the strip's top and bottom), drawn in by 3 px on each side, as a pill.
        let area = f.area(item).unwrap();
        let want = if item == Item::AppName {
            f.app_island.unwrap()
        } else {
            area
        };
        assert_eq!(
            p[0].1.rect,
            Rect {
                left: want.left + 3,
                right: want.right - 3,
                ..want
            },
            "{name}"
        );
        assert_eq!(p[0].1.radius, want.height() / 2, "{name}");
        assert_eq!((p[0].1.rect.top, p[0].1.rect.bottom), (2, 35), "{name}");
    }
    let all = ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    assert_eq!(plates(&f, &all, 37, 96).len(), 8);
}

#[test]
fn the_app_plate_wraps_the_name_and_the_title_and_the_click_area_stays_the_names() {
    let f = frame(&inputs());
    let name = f.area(Item::AppName).unwrap();
    let island = f.app_island.unwrap();
    let title = f.title.as_ref().unwrap();
    // "Documents": 9 chars * 7 px of ink, one padding (7) after it.
    assert_eq!(
        island,
        Rect {
            right: title.origin[0] as i32 + TEXT_PAD + 9 * 7 + 7,
            ..name
        }
    );
    assert!(island.right > name.right);
    // A cut title ends the island at the cut ink, not at the full text.
    let long = frame(&Inputs {
        title: Some("A very long window title that cannot fit before the clock at all".into()),
        window_w: 700,
        ..inputs()
    });
    let (cut, island) = (long.title.as_ref().unwrap(), long.app_island.unwrap());
    assert!(
        island.right <= long.area(Item::Clock).unwrap().left,
        "the island stays left of the clock: {island:?}"
    );
    assert_eq!(island.right, ink_end(cut) + 7);
    // Without a title the island is the name's own plate; without a name there is none.
    let bare = frame(&Inputs {
        title: None,
        ..inputs()
    });
    assert_eq!(bare.app_island, bare.area(Item::AppName));
    let none = frame(&Inputs {
        name: None,
        title: None,
        ..inputs()
    });
    assert!(none.app_island.is_none() && plates(&none, &only("app"), 37, 96).is_empty());
}

#[test]
fn a_plate_exists_only_for_an_element_that_is_on_the_bar() {
    let all = ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    // Items that are switched off or absent have an area to switch on and no plate.
    let sparse = frame(&Inputs {
        bell: false,
        ..inputs()
    });
    let items: Vec<Item> = plates(&sparse, &all, 37, 96)
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    assert_eq!(items, [Item::Logo, Item::AppName, Item::Clock]);
    // A narrow bar drops the right group from the clock inwards: no plate for what was dropped.
    let narrow = frame(&Inputs {
        window_w: 440,
        ..every_element()
    });
    let on_bar: Vec<Item> = narrow
        .areas
        .iter()
        .map(|a| a.item)
        .filter(|i| !matches!(i, Item::TrayIcon(_) | Item::TrayMore))
        .collect();
    let plated: Vec<Item> = plates(&narrow, &all, 37, 96)
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    assert_eq!(plated, on_bar);
    assert!(
        !plated.contains(&Item::Tray)
            && !plated.contains(&Item::Volume)
            && plated.contains(&Item::Network),
        "{plated:?}"
    );
    // Plates stay inside the window.
    for (_, p) in plates(&narrow, &all, 37, 96) {
        assert!(p.rect.left >= 0 && p.rect.right <= 440 && p.rect.width() > 0);
    }
    // No clock (the logo would crowd it): no clock plate either.
    let tiny = frame(&Inputs {
        window_w: 150,
        ..every_element()
    });
    assert!(tiny.area(Item::Clock).is_none());
    assert!(!plates(&tiny, &all, 37, 96)
        .iter()
        .any(|(i, _)| *i == Item::Clock));
}

#[test]
fn the_tray_plate_is_behind_the_chevron_only_not_the_inline_icons() {
    let all = ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    let f = frame(&Inputs {
        tray: row(20, true),
        window_w: 700,
        ..all_on()
    });
    assert!(
        f.tray_more.is_some() && !f.tray_icons.is_empty(),
        "icons and the more item are on the bar"
    );
    let items: Vec<Item> = plates(&f, &all, 37, 96)
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    assert!(items.contains(&Item::Tray));
    assert!(
        items
            .iter()
            .all(|i| !matches!(i, Item::TrayIcon(_) | Item::TrayMore)),
        "{items:?}"
    );
}

#[test]
fn plates_keep_the_room_the_overlay_needs_at_every_scale() {
    let all = ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    for dpi in [24, 48, 72, 96, 144, 192, 288] {
        let strip_h = scale(37, dpi).max(24);
        let f = compose(
            &Inputs {
                dpi,
                strip_h,
                window_w: 2560,
                ..every_element()
            },
            &Fake,
        );
        for (item, p) in plates(&f, &all, strip_h, dpi) {
            assert!(
                p.rect.top >= 2 && strip_h - p.rect.bottom >= 2,
                "dpi {dpi} {item:?}: {p:?}"
            );
            assert!(
                p.rect.height() > 0 && p.radius == p.rect.height() / 2,
                "dpi {dpi} {item:?}: {p:?}"
            );
        }
    }
}

#[test]
fn plates_never_touch_each_other_and_the_hover_rectangles_stay_as_they_are() {
    let all = ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    for dpi in [72, 96, 120, 144, 192, 288] {
        let strip_h = scale(37, dpi);
        for window_w in [900, 1920, 2560] {
            let f = compose(
                &Inputs {
                    dpi,
                    strip_h,
                    window_w,
                    ..every_element()
                },
                &Fake,
            );
            let before = f.areas.clone();
            let p = plates(&f, &all, strip_h, dpi);
            assert!(p.len() >= 5, "{dpi}@{window_w}: {} plates", p.len());
            // The plates are in the order of the bar: a gap of two insets (at least 2 px) between neighbours.
            for w in p.windows(2) {
                let gap = w[1].1.rect.left - w[0].1.rect.right;
                assert!(
                    gap >= 2,
                    "{dpi}@{window_w}: {:?} and {:?} are {gap} px apart",
                    w[0],
                    w[1]
                );
            }
            for (item, piece) in &p {
                let hover = f.area(*item).unwrap();
                let hover = if *item == Item::AppName {
                    f.app_island.unwrap()
                } else {
                    hover
                };
                assert!(
                    piece.rect.left > hover.left && piece.rect.right < hover.right,
                    "{dpi} {item:?}: inside its hover rectangle"
                );
                assert!(
                    piece.rect.width() > hover.width() / 2,
                    "{dpi} {item:?}: still a pill and not a dot"
                );
            }
            assert_eq!(f.areas, before, "the hover rectangles do not move");
        }
    }
    // Abutting hover plates (the right group) and the logo with the app: 6 px apart at 100 %.
    let f = frame(&every_element());
    let p = plates(&f, &all, 37, 96);
    assert_eq!(
        f.area(Item::Volume).unwrap().right,
        f.area(Item::Network).unwrap().left,
        "the hover plates touch"
    );
    let (volume, network) = (
        p.iter().find(|(i, _)| *i == Item::Volume).unwrap().1.rect,
        p.iter().find(|(i, _)| *i == Item::Network).unwrap().1.rect,
    );
    assert_eq!(network.left - volume.right, 6);
}

#[test]
fn the_reserve_is_as_tall_as_a_plate_and_never_below_the_overlay_room() {
    let all = ItemBackground {
        windows: true,
        app: true,
        clock: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
    };
    for dpi in [24, 48, 72, 96, 144, 192, 288] {
        let strip_h = scale(37, dpi).max(24);
        let r = plate_reserve(strip_h, dpi);
        let f = compose(
            &Inputs {
                dpi,
                strip_h,
                window_w: 2560,
                ..every_element()
            },
            &Fake,
        );
        for (item, p) in plates(&f, &all, strip_h, dpi) {
            assert_eq!(
                p.rect.height(),
                r.rect.height(),
                "dpi {dpi} {item:?}: every plate has the reserve's height"
            );
        }
        assert!(
            r.rect.top >= PLATE_GLASS_ROOM
                && strip_h - r.rect.bottom >= PLATE_GLASS_ROOM
                && r.rect.width() >= r.rect.height(),
            "dpi {dpi}: {r:?}"
        );
        assert_eq!(r.radius, r.rect.height() / 2);
    }
    assert_eq!(
        plate_reserve(37, 96).rect,
        Rect {
            left: 0,
            top: 2,
            right: 4 * 33,
            bottom: 35
        }
    );
}

/// A face whose `1` is 3 px narrower than the other digits (7 px), the colon 4 px, other characters 7 px.
struct Proportional;

impl Measure for Proportional {
    fn image(&self, text: &str, _: TextStyle) -> Option<[i32; 2]> {
        let ink: i32 = text
            .chars()
            .map(|c| match c {
                '1' => 4,
                ':' => 4,
                _ => 7,
            })
            .sum();
        (!text.is_empty()).then_some([ink + 2 * TEXT_PAD, 21])
    }
}

#[test]
fn the_clock_plate_does_not_move_or_resize_as_the_time_changes() {
    let at = |clock: &str| {
        compose(
            &Inputs {
                clock: clock.into(),
                ..inputs()
            },
            &Proportional,
        )
    };
    let (narrow, wide) = (at("11:11"), at("20:08"));
    let (a, b) = (
        narrow.area(Item::Clock).unwrap(),
        wide.area(Item::Clock).unwrap(),
    );
    assert_eq!(
        a, b,
        "the same click area for the narrowest and the widest time"
    );
    // Reserved: 4 digits of 7 px and a colon of 4 px, plus the padding on both sides; centred on the bar.
    assert_eq!(a.width(), 4 * 7 + 4 + 14);
    assert_eq!(a.left, (1920 - a.width()) / 2);
    // The text starts at the plate's left padding whatever it says.
    let (x_narrow, x_wide) = (
        narrow.clock.unwrap().origin[0],
        wide.clock.unwrap().origin[0],
    );
    assert_eq!(x_narrow, x_wide);
    assert_eq!(x_wide, (a.left + 7 - 2) as f32);
}

#[test]
fn zero_percent_opacity_has_no_background_piece() {
    for (on, pct, shown) in [
        (false, 70, false),
        (false, 0, false),
        (true, 0, false),
        (true, 1, true),
        (true, 100, true),
    ] {
        assert_eq!(background_shown(on, pct), shown, "on {on}, {pct} %");
        let piece = background(background_shown(on, pct), 1920, 37);
        assert_eq!(piece.is_some(), shown, "on {on}, {pct} %");
    }
}

#[test]
fn a_failed_measure_leaves_the_text_out_not_the_logo() {
    struct Nothing;
    impl Measure for Nothing {
        fn image(&self, _: &str, _: TextStyle) -> Option<[i32; 2]> {
            None
        }
    }
    let f = compose(&inputs(), &Nothing);
    assert!(f.name.is_none() && f.clock.is_none());
    assert!(f.bell.is_some() && f.area(Item::Logo).is_some());
}
