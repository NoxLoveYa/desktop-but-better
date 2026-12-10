//! Tests of the microphone item: its place left of the speaker (which never moves for it), the in-use dot, and where it
//! goes on a narrow bar.

use super::*;

fn mic(dot: bool) -> Option<MicView> {
    Some(MicView {
        glyph: Glyph::Mic,
        dot,
    })
}

fn with_mic() -> Inputs {
    Inputs {
        microphone: mic(true),
        ..all_on()
    }
}

#[test]
fn the_microphone_sits_left_of_the_speaker_in_a_plate_of_the_same_size() {
    let f = frame(&with_mic());
    let (microphone, volume) = (
        f.area(Item::Microphone).unwrap(),
        f.area(Item::Volume).unwrap(),
    );
    // The speaker's box and padding: 18 + 2 * 7.
    assert_eq!(
        microphone,
        Rect {
            left: volume.left - 32,
            top: 2,
            right: volume.left,
            bottom: 35
        }
    );
    let boxes = f.microphone.expect("the boxes");
    assert_eq!(boxes.kind, Glyph::Mic);
    assert_eq!((boxes.glyph.width(), boxes.glyph.height()), (18, 18));
    assert_eq!(
        (boxes.glyph.left, boxes.glyph.top),
        (microphone.left + 7, (37 - 18) / 2)
    );
    let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
    assert_eq!(
        items,
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::Microphone,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell
        ]
    );
}

#[test]
fn the_speaker_and_everything_right_of_it_stay_where_they_are_when_the_microphone_comes() {
    let (with, without) = (frame(&with_mic()), frame(&all_on()));
    for item in [
        Item::Clock,
        Item::Bell,
        Item::Battery,
        Item::Network,
        Item::Volume,
    ] {
        assert_eq!(with.area(item), without.area(item), "{item:?}");
    }
    assert_eq!(with.volume, without.volume);
    assert!(without.microphone.is_none() && without.area(Item::Microphone).is_none());
}

#[test]
fn only_what_is_left_of_it_shifts_by_its_width() {
    let base = Inputs {
        tray: row(2, true),
        display: true,
        ..all_on()
    };
    let (with, without) = (
        frame(&Inputs {
            microphone: mic(false),
            ..base.clone()
        }),
        frame(&base),
    );
    for item in [Item::Display, Item::Tray] {
        let (a, b) = (with.area(item).unwrap(), without.area(item).unwrap());
        assert_eq!(a.left, b.left - 32, "{item:?}");
        assert_eq!(a.right, b.right - 32, "{item:?}");
    }
    assert_eq!(with.area(Item::Volume), without.area(Item::Volume));
}

#[test]
fn the_display_item_is_left_of_the_microphone_and_the_tray_row_left_of_both() {
    let f = frame(&Inputs {
        tray: row(2, true),
        display: true,
        ..with_mic()
    });
    let (display, microphone, tray) = (
        f.area(Item::Display).unwrap(),
        f.area(Item::Microphone).unwrap(),
        f.area(Item::Tray).unwrap(),
    );
    assert_eq!(display.right, microphone.left);
    assert_eq!(microphone.right, f.area(Item::Volume).unwrap().left);
    assert!(tray.right <= display.left);
}

#[test]
fn alone_it_sits_next_to_the_bell() {
    let f = frame(&Inputs {
        microphone: mic(false),
        ..inputs()
    });
    assert_eq!(
        f.area(Item::Microphone).unwrap().right,
        f.area(Item::Bell).unwrap().left
    );
}

#[test]
fn the_dot_is_six_wide_centred_two_in_from_the_glyphs_top_right_corner() {
    let boxes = frame(&with_mic()).microphone.unwrap();
    let dot = boxes.dot.expect("in use: a dot");
    assert_eq!((dot.width(), dot.height()), (6, 6));
    let centre = ((dot.left + dot.right) / 2, (dot.top + dot.bottom) / 2);
    assert_eq!(centre, (boxes.glyph.right - 2, boxes.glyph.top + 2));
    // It stays inside the plate and the strip.
    let plate = frame(&with_mic()).area(Item::Microphone).unwrap();
    assert!(dot.right <= plate.right && dot.top >= 0);
}

#[test]
fn the_dot_scales_with_the_dpi() {
    let f = frame(&Inputs {
        dpi: 192,
        strip_h: 74,
        ..with_mic()
    });
    let boxes = f.microphone.unwrap();
    let dot = boxes.dot.unwrap();
    assert_eq!((dot.width(), dot.height()), (12, 12));
    let centre = ((dot.left + dot.right) / 2, (dot.top + dot.bottom) / 2);
    assert_eq!(centre, (boxes.glyph.right - 4, boxes.glyph.top + 4));
}

#[test]
fn no_dot_while_nobody_captures_and_the_glyph_follows_the_view() {
    let f = frame(&Inputs {
        microphone: Some(MicView {
            glyph: Glyph::MicMuted,
            dot: false,
        }),
        ..all_on()
    });
    let boxes = f.microphone.unwrap();
    assert_eq!((boxes.kind, boxes.dot), (Glyph::MicMuted, None));
}

#[test]
fn on_a_narrow_bar_the_microphone_goes_after_the_display_item_and_the_tray_row_and_before_the_speaker(
) {
    let i = Inputs {
        title: Some("x".repeat(100)),
        tray: row(2, false),
        display: true,
        ..with_mic()
    };
    let (mut saw_all, mut saw_partial, mut saw_mic_alone_gone) = (false, false, false);
    for w in 100..=1400 {
        let f = frame(&Inputs {
            window_w: w,
            ..i.clone()
        });
        let group = [
            Item::Display,
            Item::Microphone,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell,
        ];
        let shown: Vec<bool> = group.iter().map(|g| f.area(*g).is_some()).collect();
        // Items drop from the clock outwards: what is shown is a run that ends at the bell.
        for k in 0..5 {
            assert!(!shown[k] || shown[k + 1], "w {w}: {shown:?}");
        }
        // The tray row is further in than the display item: it is gone whenever the display item is.
        if f.area(Item::Tray).is_some() {
            assert!(shown[0], "w {w}: the tray row outlives the display item");
        }
        saw_all |= shown.iter().all(|s| *s);
        saw_partial |= shown.iter().any(|s| *s) && !shown.iter().all(|s| *s);
        saw_mic_alone_gone |= !shown[1] && shown[2];
        for pair in f.areas.windows(2) {
            assert!(
                pair[0].rect.right <= pair[1].rect.left,
                "w {w}: plates overlap: {pair:?}"
            );
        }
        if let (Some(c), Some(m)) = (f.area(Item::Clock), f.area(Item::Microphone)) {
            assert!(m.left - c.right >= GROUP_GAP, "w {w}: too near the clock");
        }
        // A microphone that is left out takes its dot and glyph boxes with it.
        assert_eq!(f.microphone.is_some(), shown[1], "w {w}");
    }
    assert!(saw_all && saw_partial && saw_mic_alone_gone);
}

#[test]
fn a_bar_too_narrow_for_it_still_shows_the_speaker_and_the_rest() {
    let mut found = false;
    for w in 300..1400 {
        let f = frame(&Inputs {
            window_w: w,
            tray: None,
            ..with_mic()
        });
        if f.area(Item::Microphone).is_none() && f.area(Item::Volume).is_some() {
            found = true;
            assert!(f.area(Item::Bell).is_some() && f.area(Item::Battery).is_some());
        }
    }
    assert!(found, "a width where only the microphone is left out");
}

#[test]
fn a_click_on_the_item_is_a_hit_on_its_plate_only() {
    let f = frame(&with_mic());
    let plate = f.area(Item::Microphone).unwrap();
    assert_eq!(f.item_at(plate.left, 10), Some(Item::Microphone));
    assert_eq!(f.item_at(plate.right - 1, 10), Some(Item::Microphone));
    assert_eq!(f.item_at(plate.right, 10), Some(Item::Volume));
    assert_ne!(f.item_at(plate.left - 1, 10), Some(Item::Microphone));
}

/// The microphone next to the keyboard layout, Bluetooth and display items (the stats item and the tray row are tested
/// in `status`).
fn with_mic_and_status_items() -> Inputs {
    Inputs {
        display: true,
        bluetooth: Some(Glyph::Bluetooth),
        keyboard: Some("FR".into()),
        ..with_mic()
    }
}

#[test]
fn the_microphone_is_right_of_the_display_item_and_left_of_the_speaker_among_the_status_items() {
    let f = frame(&with_mic_and_status_items());
    let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
    assert_eq!(
        items,
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::Display,
            Item::Microphone,
            Item::Volume,
            Item::Bluetooth,
            Item::Network,
            Item::Battery,
            Item::Keyboard,
            Item::Bell
        ]
    );
    // The speaker and what is right of it do not move when the microphone comes; the display item shifts by its width.
    let without = frame(&Inputs {
        microphone: None,
        ..with_mic_and_status_items()
    });
    for item in [
        Item::Volume,
        Item::Bluetooth,
        Item::Network,
        Item::Battery,
        Item::Keyboard,
        Item::Bell,
    ] {
        assert_eq!(f.area(item), without.area(item), "{item:?}");
    }
}

#[test]
fn on_a_narrow_bar_the_display_item_goes_first_then_the_microphone_then_the_speaker() {
    let from_the_edge = [
        Item::Bell,
        Item::Keyboard,
        Item::Battery,
        Item::Network,
        Item::Bluetooth,
        Item::Volume,
        Item::Microphone,
        Item::Display,
    ];
    let mut counts = Vec::new();
    for w in 100..=1400 {
        let f = frame(&Inputs {
            window_w: w,
            title: Some("x".repeat(100)),
            ..with_mic_and_status_items()
        });
        let shown: Vec<bool> = from_the_edge.iter().map(|i| f.area(*i).is_some()).collect();
        for k in 1..shown.len() {
            assert!(!shown[k] || shown[k - 1], "w {w}: {shown:?}");
        }
        // With the clock on the bar, more items fit as the bar widens.
        if f.area(Item::Clock).is_some() {
            counts.push(shown.iter().filter(|s| **s).count());
        }
    }
    assert!(counts.windows(2).all(|c| c[1] >= c[0]), "{counts:?}");
    assert_eq!(counts.last(), Some(&from_the_edge.len()));
}
