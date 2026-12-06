//! Tests of the background strip and the glass plates behind the elements.

use dbb_config::ItemBackground;

use super::*;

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
        ..ItemBackground::default()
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
        ..ItemBackground::default()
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
        ..ItemBackground::default()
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
        ..ItemBackground::default()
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
        ..ItemBackground::default()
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
        ..ItemBackground::default()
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
