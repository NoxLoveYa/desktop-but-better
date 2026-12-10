use super::*;
use dbb_win::text::Weight;

mod background;
mod cuts;
mod display;
mod measure;
mod media;
mod microphone;
mod slider;
mod stats_item;
mod status;
mod tray;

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
        display: false,
        microphone: None,
        network: None,
        bluetooth: None,
        keyboard: None,
        stats: None,
        battery: None,
        tray: None,
        media: None,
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
