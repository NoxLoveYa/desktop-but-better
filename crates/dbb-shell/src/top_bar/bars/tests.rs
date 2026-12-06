use super::*;

fn picture(name: &str, luma: f32) -> Sample {
    Sample::Picture {
        luma,
        path: format!(r"C:\x\native-wallpaper\{name}").into(),
        position: wallpaper::Position::Fill,
    }
}

#[test]
fn the_layer_wins_when_it_answers_and_names_only_the_file() {
    let mut given = None;
    let r = select(picture("black.bmp", 0.0), |f| {
        given = f.map(Path::to_path_buf);
        Some(0.13)
    });
    assert_eq!(
        r,
        Reading::Layer {
            luma: 0.13,
            file: Some("black.bmp".into())
        }
    );
    assert_eq!(r.luma(), Some(0.13));
    assert!(given.is_some_and(|p| p.ends_with("black.bmp")));
}

#[test]
fn the_file_stays_when_the_layer_has_no_answer() {
    let file = picture("sky.jpg", 0.62);
    let r = select(file.clone(), |f| {
        assert!(f.is_some_and(|p| p.ends_with("sky.jpg")));
        None
    });
    assert_eq!(r, Reading::File(file));
    assert_eq!(r.luma(), Some(0.62));
}

#[test]
fn a_wallpaper_without_a_file_can_still_take_the_layer() {
    // A solid colour or an unreadable file: the layer is asked without a path (it decides by the window tree).
    let r = select(Sample::Colour { luma: 0.0 }, |f| {
        assert!(f.is_none());
        Some(0.4)
    });
    assert_eq!(
        r,
        Reading::Layer {
            luma: 0.4,
            file: None
        }
    );
    let r = select(Sample::Unavailable("x".into()), |_| None);
    assert_eq!(r, Reading::File(Sample::Unavailable("x".into())));
    assert_eq!(r.luma(), None);
}

#[test]
fn the_click_table() {
    use Button::{Left, Right};
    assert_eq!(action(Left, Item::Logo), Some(Action::Start));
    assert_eq!(action(Right, Item::Logo), Some(Action::DbbMenu));
    assert_eq!(action(Left, Item::AppName), Some(Action::AppMenu));
    assert_eq!(action(Right, Item::AppName), None);
    assert_eq!(action(Left, Item::Clock), Some(Action::Calendar));
    assert_eq!(action(Right, Item::Clock), None);
    assert_eq!(action(Left, Item::Bell), Some(Action::Notifications));
    assert_eq!(action(Right, Item::Bell), None);
    assert_eq!(action(Left, Item::Volume), Some(Action::VolumePopover));
    assert_eq!(action(Right, Item::Volume), None);
    assert_eq!(action(Left, Item::Network), Some(Action::NetworkPopover));
    assert_eq!(action(Right, Item::Network), None);
    assert_eq!(action(Left, Item::Battery), Some(Action::BatteryPopover));
    assert_eq!(action(Right, Item::Battery), None);
    // The chevron shows or hides the icons; the popover with all of them is behind a right click and the "more" item.
    assert_eq!(action(Left, Item::Tray), Some(Action::TrayToggle));
    assert_eq!(action(Right, Item::Tray), Some(Action::TrayPopover));
    assert_eq!(action(Left, Item::TrayMore), Some(Action::TrayPopover));
    assert_eq!(action(Right, Item::TrayMore), None);
    // An icon's clicks are the app's: they are not in the table.
    assert_eq!(action(Left, Item::TrayIcon(0)), None);
    assert_eq!(action(Right, Item::TrayIcon(0)), None);
}

#[test]
fn the_chevrons_state_survives_until_the_file_is_read_back_and_a_file_edit_wins() {
    let mut seen = false;
    // Start: the file says collapsed.
    assert!(!follow_setting(false, &mut seen, false, false));
    // The chevron flipped it to expanded; an icon came in before the file was read back: the file still says collapsed.
    assert!(follow_setting(false, &mut seen, true, true), "not undone");
    // The write is read back.
    assert!(follow_setting(true, &mut seen, true, false));
    assert!(seen);
    // Another icon later: still expanded.
    assert!(follow_setting(true, &mut seen, true, false));
    // The user edits the file to collapsed: the file wins over the bar's state.
    assert!(!follow_setting(false, &mut seen, true, false));
    // The file says expanded at start (a saved state): the first read adopts it.
    let mut fresh = false;
    assert!(follow_setting(true, &mut fresh, false, false));
}

#[test]
fn an_echo_older_than_the_last_click_is_ignored_until_that_clicks_write_is_over() {
    // The file said expanded; two quick clicks: collapsed, then expanded again. The first write is read back while the
    // second is not written yet: the file says collapsed, the bar must stay expanded.
    let mut seen = true;
    assert!(
        follow_setting(false, &mut seen, true, true),
        "the older write's echo is not the bar's state"
    );
    assert!(seen, "and it is not remembered as seen");
    // The second write lands: the file says expanded again, the same as the bar.
    assert!(follow_setting(true, &mut seen, true, true));
    // With no write pending an edit of the file wins, as before.
    assert!(!follow_setting(false, &mut seen, true, false));
    // A click's own value read back while its write is not over (a watcher that fires between the rename and the
    // worker's last line) is adopted: it is the click's value.
    let mut seen = false;
    assert!(follow_setting(true, &mut seen, true, true));
    assert!(seen);
}

fn icon(uid: u32, tip: &str, picture: Option<u8>) -> IconView {
    IconView {
        key: IconKey::Id {
            hwnd: 0x100 + uid as isize,
            uid,
        },
        hwnd: 0x100 + uid as isize,
        uid,
        version: 4,
        callback_msg: 0x400 + uid,
        tip: tip.into(),
        show_tip: false,
        image: picture
            .map(|p| std::sync::Arc::new(crate::tray::model::Image::new(1, 1, vec![p, p, p, 255]))),
        pid: 4000 + uid,
    }
}

fn row(icons: Vec<IconView>) -> Option<TrayView> {
    Some(TrayView { icons })
}

#[test]
fn only_what_is_drawn_of_the_tray_row_is_in_the_draw_key() {
    let base = vec![
        icon(1, "one", Some(1)),
        icon(2, "two", Some(2)),
        icon(3, "three", Some(3)),
    ];
    // `open`: some bar shows the icons.
    let key = |v: &Option<TrayView>, drawn, open| draw_key(v.as_ref(), drawn, open);
    let a = row(base.clone());
    // Only the tip text changed (an app that updates it every second, a download's progress).
    let mut tips = base.clone();
    tips[0].tip = "one: 41%".into();
    tips[2].tip = "three: now".into();
    assert_eq!(
        key(&a, 3, true),
        key(&row(tips), 3, true),
        "a tip-only change draws nothing"
    );
    // A callback, a version, the tip flag are not drawn either.
    let mut other = base.clone();
    other[1].callback_msg += 1;
    other[1].version = 3;
    other[1].show_tip = true;
    assert_eq!(key(&a, 3, true), key(&row(other), 3, true));
    // A picture of a drawn icon, the order, the count and the expanded state are.
    let mut pic = base.clone();
    pic[1].image = icon(2, "two", Some(9)).image;
    assert_ne!(
        key(&a, 3, true),
        key(&row(pic.clone()), 3, true),
        "a picture of a drawn icon"
    );
    let mut order = base.clone();
    order.swap(0, 1);
    assert_ne!(key(&a, 3, true), key(&row(order), 3, true), "the order");
    assert_ne!(
        key(&a, 3, true),
        key(&row(base[..2].to_vec()), 3, true),
        "one icon fewer"
    );
    assert_ne!(
        key(&a, 3, true),
        key(&row(base.clone()), 3, false),
        "collapsed"
    );
    assert_ne!(key(&a, 3, true), key(&None, 3, true), "no row at all");
    // An icon that is not drawn (the bar is too narrow: it is in the popover) changes nothing visible; collapsed, none is.
    assert_eq!(
        key(&a, 2, true),
        key(
            &row({
                let mut hidden = pic.clone();
                hidden[1].image = base[1].image.clone();
                hidden[2].image = icon(3, "three", Some(7)).image;
                hidden
            }),
            2,
            true
        ),
        "the third icon is not drawn"
    );
    let mut quiet = base.clone();
    quiet[0].image = icon(1, "one", Some(8)).image;
    assert_eq!(
        key(&row(base), 3, false),
        key(&row(quiet), 3, false),
        "collapsed: no picture is drawn"
    );
}

#[test]
fn a_tip_only_change_takes_the_latest_list_and_draws_nothing_and_a_new_picture_draws() {
    let mut bars = TopBars::new();
    // One bar shows its icons.
    bars.states.insert("D1".into(), BarState::new(true));
    let base = vec![icon(1, "one", Some(1)), icon(2, "two", Some(2))];
    assert!(bars.take_tray(row(base.clone())), "the row appeared");
    assert!(!bars.take_tray(row(base.clone())), "the same list again");
    let mut tips = base.clone();
    tips[1].tip = "two: 90%".into();
    assert!(!bars.take_tray(row(tips)), "a tip-only change: no redraw");
    assert_eq!(
        bars.status.tray.as_ref().map(|t| t.icons[1].tip.as_str()),
        Some("two: 90%"),
        "but the gestures and tips see it"
    );
    let mut pic = base.clone();
    pic[0].image = icon(1, "one", Some(5)).image;
    assert!(bars.take_tray(row(pic)), "a new picture is drawn");
    // The only bar that showed the icons hides them: the key changed, and a list change after it draws no pictures.
    bars.states.get_mut("D1").unwrap().tray_shown = false;
    assert!(bars.take_tray(row(base.clone())), "the row closed");
    assert!(bars.take_tray(None), "the row is gone");
    assert!(!bars.take_tray(None));
}

#[test]
fn each_monitors_bar_has_its_own_tray_state_and_a_click_changes_only_that_one() {
    use dbb_config::TrayExpanded;
    const D1: &str = r"\\.\DISPLAY1";
    const D2: &str = r"\\.\DISPLAY2";
    // The file says: expanded on DISPLAY2 only. A bar made now starts with its monitor's value.
    let mut file = TrayExpanded::default();
    file.set(D2, true);
    let (mut one, mut two) = (BarState::new(file.get(D1)), BarState::new(file.get(D2)));
    assert!(!one.tray_shown && two.tray_shown);
    // A click on DISPLAY1's chevron: its bar flips, the other one does not.
    one.tray_shown = true;
    assert!(one.tray_shown && two.tray_shown);
    // The write lands (DISPLAY1 expanded as well); the file is read back: nothing differs from what the bars show.
    file.set(D1, true);
    assert!(follow_setting(
        file.get(D1),
        &mut one.tray_seen,
        one.tray_shown,
        false
    ));
    assert!(follow_setting(
        file.get(D2),
        &mut two.tray_seen,
        two.tray_shown,
        false
    ));
    assert!(one.tray_seen && two.tray_seen);
    // The user collapses DISPLAY2 in the file: only that bar follows.
    file.set(D2, false);
    assert!(follow_setting(
        file.get(D1),
        &mut one.tray_seen,
        one.tray_shown,
        false
    ));
    assert!(!follow_setting(
        file.get(D2),
        &mut two.tray_seen,
        two.tray_shown,
        false
    ));
    // The state of a monitor that has no bar yet is read from the file when its bar is made.
    assert!(
        BarState::new(file.get(D1)).tray_shown
            && !BarState::new(file.get("\\\\.\\DISPLAY3")).tray_shown
    );
}

#[test]
fn the_tray_slots_are_clear_of_the_fixed_ones_and_of_each_other() {
    let fixed_quads = [
        QUAD_LOGO,
        QUAD_BELL,
        QUAD_LOGO_SHADOW,
        QUAD_BELL_SHADOW,
        QUAD_VOLUME,
        QUAD_NETWORK,
        QUAD_BATTERY,
        QUAD_TRAY,
        QUAD_TRAY_SHADOW,
        QUAD_MORE_PLATE,
        QUAD_MORE,
        QUAD_MORE_SHADOW,
        QUAD_STRIP_LINE,
    ];
    let ranges = [
        (QUAD_TRAY_PLATE, QUAD_TRAY_PLATE + MAX_INLINE),
        (QUAD_TRAY_ICON, QUAD_TRAY_ICON + MAX_INLINE),
    ];
    for s in fixed_quads {
        assert!(ranges.iter().all(|(a, b)| s < *a || s >= *b), "quad {s}");
    }
    assert!(
        ranges[0].1 <= ranges[1].0,
        "the plates and the pictures do not overlap"
    );
    const {
        assert!(
            IMAGE_MORE != IMAGE_TRAY && IMAGE_TRAY_ICON > IMAGE_MORE,
            "the images of the icons come after the fixed ones"
        )
    };
    // The popover's pin button numbers its slots from 900: clear of ours too.
    const { assert!(QUAD_TRAY_ICON + MAX_INLINE < 900) };
}

#[test]
fn every_item_has_its_own_plate_and_the_slots_do_not_overlap() {
    // The plates take the quad slots 0.. in the order of ITEMS; the glyphs and their shadows come after them.
    let glyph_slots = [
        QUAD_LOGO,
        QUAD_BELL,
        QUAD_LOGO_SHADOW,
        QUAD_BELL_SHADOW,
        QUAD_VOLUME,
        QUAD_VOLUME_SHADOW,
        QUAD_NETWORK,
        QUAD_NETWORK_SHADOW,
        QUAD_BATTERY,
        QUAD_BATTERY_SHADOW,
        QUAD_TRAY,
        QUAD_TRAY_SHADOW,
        QUAD_STRIP_LINE,
    ];
    assert!(glyph_slots.iter().all(|s| *s >= ITEMS.len()));
    for (i, a) in glyph_slots.iter().enumerate() {
        assert!(glyph_slots[i + 1..].iter().all(|b| a != b));
    }
    assert!(
        ITEMS.contains(&Item::Volume)
            && ITEMS.contains(&Item::Network)
            && ITEMS.contains(&Item::Battery)
            && ITEMS.contains(&Item::Tray)
    );
    let images = [
        IMAGE_LOGO,
        IMAGE_BELL,
        IMAGE_VOLUME,
        IMAGE_NETWORK,
        IMAGE_BATTERY,
        IMAGE_TRAY,
    ];
    for (i, a) in images.iter().enumerate() {
        assert!(images[i + 1..].iter().all(|b| a != b));
    }
    let texts = [TEXT_NAME, TEXT_TITLE, TEXT_CLOCK, TEXT_BATTERY];
    for (i, a) in texts.iter().enumerate() {
        assert!(texts[i + 1..].iter().all(|b| a != b));
    }
}

#[test]
fn an_element_with_its_own_plate_takes_the_glass_scheme_and_the_others_keep_the_wallpaper() {
    // Light glass (scheme 1) over a dark wallpaper (light ink): the wallpaper asks for light text, the glass for dark.
    let glass = Look {
        scheme: 1.0,
        opacity: 0.7,
        ..Look::default()
    };
    let wallpaper = Some(Ink::Light);
    let none = ItemBackground::default();
    let clock = ItemBackground {
        clock: true,
        ..none
    };
    let at = |item, look: &Look, full, b: &ItemBackground, pct| {
        ink_of(item, look, wallpaper, full, b, pct)
    };
    for item in ITEMS {
        assert_eq!(
            at(item, &glass, false, &none, 70),
            Ink::Light,
            "{item:?}: no glass, the wallpaper decides"
        );
        assert_eq!(
            at(item, &glass, true, &none, 70),
            Ink::Dark,
            "{item:?}: the whole strip decides for everything"
        );
    }
    for item in ITEMS {
        let want = if item == Item::Clock {
            Ink::Dark
        } else {
            Ink::Light
        };
        assert_eq!(
            at(item, &glass, false, &clock, 70),
            want,
            "{item:?}: only the plated element follows the glass"
        );
    }
    // Every toggle maps to its own element.
    let b = ItemBackground {
        windows: true,
        app: true,
        tray: true,
        volume: true,
        network: true,
        battery: true,
        bell: true,
        clock: false,
    };
    for item in ITEMS {
        let want = if item == Item::Clock {
            Ink::Light
        } else {
            Ink::Dark
        };
        assert_eq!(at(item, &glass, false, &b, 70), want, "{item:?}");
    }
    // The same rule as the strip's: a faint glass leaves the text to the wallpaper, 0 % has no plate at all, the tint
    // (transparency off) is opaque, and high contrast follows its window colour.
    let faint = Look {
        opacity: 0.2,
        ..glass
    };
    assert_eq!(at(Item::Clock, &faint, false, &clock, 20), Ink::Light);
    assert_eq!(at(Item::Clock, &glass, false, &clock, 0), Ink::Light);
    assert_eq!(
        at(
            Item::Clock,
            &Look {
                opacity: 0.1,
                paint: Paint::Tint,
                ..glass
            },
            false,
            &clock,
            10
        ),
        Ink::Dark
    );
    let hc = Look {
        paint: Paint::HighContrast([1.0; 3]),
        scheme: 0.0,
        ..glass
    };
    assert_eq!(at(Item::Clock, &hc, false, &none, 70), Ink::Dark);
}

#[test]
fn the_status_items_start_hidden() {
    let s = Status::default();
    assert!(s.volume.is_none() && s.network.is_none() && s.battery.is_none() && s.tray.is_none());
    assert!(TopBars::new().status == s);
}

#[test]
fn the_messages_of_the_top_bar_are_recognised() {
    assert!(owns_message(WM_APP_CLOCK, 0) && owns_message(WM_APP_WALLPAPER, WALLPAPER_READ));
    assert!(
        owns_message(WM_TIMER, TIMER_CLOCK)
            && owns_message(WM_TIMER, TIMER_START)
            && owns_message(WM_TIMER, TIMER_WALLPAPER)
    );
    assert!(owns_message(WM_TIMER, TIMER_TRAY_DWELL));
    assert!(!owns_message(WM_TIMER, 1) && !owns_message(WM_TIMER, 2));
    assert!(!owns_message(msgs::WM_APP_SYSTEM, TIMER_CLOCK));
}

#[test]
fn the_ids_do_not_clash_with_the_skeleton_or_the_dock() {
    for taken in [
        msgs::WM_APP_ABN,
        msgs::WM_APP_APPBAR,
        msgs::WM_APP_MONITORS,
        msgs::WM_APP_FULLSCREEN,
        msgs::WM_APP_QUIT,
        msgs::WM_APP_SYSTEM,
        msgs::WM_APP_TASKBAR,
        msgs::WM_APP_RESTART,
    ] {
        assert!(taken != WM_APP_CLOCK && taken != WM_APP_WALLPAPER);
    }
    let own = [WM_APP_CLOCK, WM_APP_WALLPAPER];
    assert_ne!(own[0], own[1]);
    assert!(!crate::dock::wm::owns(WM_APP_CLOCK) && !crate::dock::wm::owns(WM_APP_WALLPAPER));
    for taken in [
        msgs::TIMER_RELAYOUT,
        msgs::TIMER_FULLSCREEN_RESTORE,
        crate::dock::wm::TIMER_STARTING,
    ] {
        assert!(![TIMER_CLOCK, TIMER_START, TIMER_WALLPAPER, TIMER_TRAY_DWELL].contains(&taken));
    }
}

#[test]
fn forgetting_a_bar_that_never_existed_is_harmless() {
    let mut t = TopBars::new();
    t.forget("\\\\.\\DISPLAY9");
    assert!(t.states.is_empty());
}
