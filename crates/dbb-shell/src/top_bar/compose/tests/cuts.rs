//! Tests of the left texts cut before the clock, and of the text sizes.

use super::*;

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
