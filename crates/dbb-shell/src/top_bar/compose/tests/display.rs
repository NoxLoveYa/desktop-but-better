//! Tests of the display item: its place left of the speaker, and that it is the first status item a narrow bar gives up.

use super::*;

fn with_display() -> Inputs {
    Inputs {
        display: true,
        ..all_on()
    }
}

#[test]
fn the_display_item_sits_left_of_the_speaker() {
    let f = frame(&with_display());
    let (display, volume) = (
        f.area(Item::Display).unwrap(),
        f.area(Item::Volume).unwrap(),
    );
    // The speaker's box and padding: 18 + 2 * 7.
    assert_eq!(
        display,
        Rect {
            left: volume.left - 32,
            top: 2,
            right: volume.left,
            bottom: 35
        }
    );
    let glyph = f.display.expect("the glyph box");
    assert_eq!((glyph.width(), glyph.height()), (18, 18));
    assert_eq!((glyph.left, glyph.top), (display.left + 7, (37 - 18) / 2));
    let items: Vec<_> = f.areas.iter().map(|a| a.item).collect();
    assert_eq!(
        items,
        [
            Item::Logo,
            Item::AppName,
            Item::Clock,
            Item::Display,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell
        ]
    );
}

#[test]
fn the_display_item_moves_nothing_else() {
    let (with, without) = (frame(&with_display()), frame(&all_on()));
    for item in [
        Item::Clock,
        Item::Bell,
        Item::Battery,
        Item::Network,
        Item::Volume,
    ] {
        assert_eq!(with.area(item), without.area(item), "{item:?}");
    }
    assert!(without.display.is_none() && without.area(Item::Display).is_none());
}

#[test]
fn it_is_left_of_the_speaker_and_right_of_the_tray_row() {
    let f = frame(&Inputs {
        tray: row(2, true),
        ..with_display()
    });
    let (display, tray) = (f.area(Item::Display).unwrap(), f.area(Item::Tray).unwrap());
    assert!(tray.right <= display.left, "the tray row is left of it");
    assert_eq!(display.right, f.area(Item::Volume).unwrap().left);
}

#[test]
fn alone_it_sits_next_to_the_bell() {
    let f = frame(&Inputs {
        display: true,
        ..inputs()
    });
    assert_eq!(
        f.area(Item::Display).unwrap().right,
        f.area(Item::Bell).unwrap().left
    );
}

#[test]
fn on_a_narrow_bar_the_display_item_goes_before_the_speaker_and_the_tray_row_before_it() {
    let i = Inputs {
        title: Some("x".repeat(100)),
        tray: row(2, false),
        ..with_display()
    };
    let (mut saw_all, mut saw_partial, mut saw_display_alone_gone) = (false, false, false);
    for w in 100..=1400 {
        let f = frame(&Inputs {
            window_w: w,
            ..i.clone()
        });
        let group = [
            Item::Display,
            Item::Volume,
            Item::Network,
            Item::Battery,
            Item::Bell,
        ];
        let shown: Vec<bool> = group.iter().map(|g| f.area(*g).is_some()).collect();
        // Items drop from the clock outwards: what is shown is a run that ends at the bell, so the display item is the
        // first of the status items to go, then the speaker.
        for k in 0..4 {
            assert!(!shown[k] || shown[k + 1], "w {w}: {shown:?}");
        }
        // The tray row is further in than the display item: it is gone whenever the display item is.
        if f.area(Item::Tray).is_some() {
            assert!(shown[0], "w {w}: the tray row outlives the display item");
        }
        saw_all |= shown.iter().all(|s| *s);
        saw_partial |= shown.iter().any(|s| *s) && !shown.iter().all(|s| *s);
        saw_display_alone_gone |= !shown[0] && shown[1];
        for pair in f.areas.windows(2) {
            assert!(
                pair[0].rect.right <= pair[1].rect.left,
                "w {w}: plates overlap: {pair:?}"
            );
        }
        if let (Some(c), Some(d)) = (f.area(Item::Clock), f.area(Item::Display)) {
            assert!(d.left - c.right >= GROUP_GAP, "w {w}: too near the clock");
        }
    }
    assert!(saw_all && saw_partial && saw_display_alone_gone);
}

#[test]
fn a_bar_too_narrow_for_it_still_shows_the_speaker_and_the_rest() {
    // Some width holds the speaker, the network, the battery and the bell, but not the sun as well.
    let mut found = false;
    for w in 300..1400 {
        let f = frame(&Inputs {
            window_w: w,
            tray: None,
            ..with_display()
        });
        if f.area(Item::Display).is_none() && f.area(Item::Volume).is_some() {
            found = true;
            assert!(f.area(Item::Bell).is_some() && f.area(Item::Battery).is_some());
        }
    }
    assert!(found, "a width where only the display item is left out");
}
