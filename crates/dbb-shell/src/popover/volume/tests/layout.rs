use super::*;

#[test]
fn the_layout_stacks_the_sections_inside_the_padding() {
    let l = Layout::new(
        96,
        Widths {
            percent: 30,
            device: 100,
            action: 90,
        },
        2,
    );
    assert_eq!(l.w, MIN_W);
    assert_eq!(l.band.y, 6);
    // Under the slider row: separator, header, two devices, separator, settings.
    let rows = [
        l.separators[0],
        l.header,
        l.devices[0],
        l.devices[1],
        l.separators[1],
        l.settings,
    ];
    assert_eq!(rows[0].y, 6 + SLIDER_ROW_H);
    for pair in rows.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(rows.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!(l.h, l.settings.y + l.settings.h + 6);
    assert_eq!(l.devices[0].h, style::ROW_H);
}

#[test]
fn the_slider_row_runs_mute_then_track_then_percent_without_overlap() {
    let l = Layout::new(
        96,
        Widths {
            percent: 30,
            device: 100,
            action: 90,
        },
        1,
    );
    assert!(l.mute.x + l.mute.w < l.band.x);
    assert!(l.band.x + l.band.w < l.percent.x);
    assert_eq!(
        l.percent.x + l.percent.w + super::super::super::PIN_GAP,
        l.pin.x,
        "the level, then the pin button"
    );
    // The thumb overhangs the track by half its width on each side, inside the band.
    assert_eq!(l.track.x, l.band.x + THUMB / 2);
    assert_eq!(l.track.x + l.track.w, l.band.x + l.band.w - THUMB / 2);
    assert!(l.track.w >= TRACK_MIN_W - THUMB);
    assert_eq!(
        l.mute.y + l.mute.h / 2,
        l.band.y + l.band.h / 2,
        "centred on the row"
    );
}

#[test]
fn the_pin_button_ends_the_slider_row_and_is_apart_from_every_control() {
    for (dpi, widths, rows) in [
        (
            96,
            Widths {
                percent: 30,
                device: 100,
                action: 90,
            },
            2,
        ),
        (
            96,
            Widths {
                percent: 30,
                device: 5000,
                action: 90,
            },
            1,
        ),
        (
            96,
            Widths {
                percent: 60,
                device: 10,
                action: 10,
            },
            0,
        ),
        (
            144,
            Widths {
                percent: 45,
                device: 100,
                action: 90,
            },
            3,
        ),
    ] {
        let l = Layout::new(dpi, widths, rows);
        let pin = l.pin;
        assert_eq!(
            (pin.x + pin.w, pin.w),
            (
                l.w - px(style::PAD, dpi),
                px(super::super::super::PIN_BTN, dpi)
            ),
            "flush right in the slider row"
        );
        assert!(
            pin.y >= l.band.y && pin.y + pin.h <= l.band.y + l.band.h,
            "{pin:?} in the slider row {:?}",
            l.band
        );
        assert!(
            l.percent.x + l.percent.w < pin.x && l.band.x + l.band.w < l.percent.x,
            "mute, track, level, pin in a row"
        );
        // No control answers on the button: its hit test is the wrapper's alone.
        let [x, y] = pin.centre();
        assert_eq!(l.target_at(x as i32, y as i32), None);
        assert!(l.track.w > 0);
    }
}

#[test]
fn a_click_on_the_pin_pins_and_the_wheel_and_the_slider_still_work_while_pinned() {
    let v = popover(0.5, false);
    let (pin_at, mute_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.mute));
    let mut p = super::super::super::pin::Pin::new(v, false);
    p.event(Event::MouseDown {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    p.event(Event::MouseUp {
        x: pin_at.0,
        y: pin_at.1,
        primary: true,
    });
    assert_eq!(p.take_pin_request(), Some(true));
    assert!(calls().is_empty(), "the pin is no mute button");
    // Pinned: the wheel over the popover moves the level by notches.
    let r = p.event(Event::Wheel {
        x: pin_at.0,
        y: pin_at.1,
        delta: 120,
    });
    assert!(r.redraw && !r.close);
    assert_eq!(calls(), ["volume 0.52"]);
    // The mute button still toggles: the click is the popover's.
    p.event(Event::MouseDown {
        x: mute_at.0,
        y: mute_at.1,
        primary: true,
    });
    assert!(
        p.event(Event::MouseUp {
            x: mute_at.0,
            y: mute_at.1,
            primary: true
        })
        .redraw
    );
    assert_eq!(calls(), ["muted true"]);
    assert_eq!(p.take_pin_request(), None);
}

#[test]
fn a_long_device_name_widens_the_popover_up_to_the_maximum() {
    let wide = Layout::new(
        96,
        Widths {
            percent: 30,
            device: 300,
            action: 90,
        },
        1,
    );
    assert_eq!(
        wide.w,
        2 * (6 + style::ROW_PAD_X) + style::ICON + style::ICON_GAP + 300
    );
    let huge = Layout::new(
        96,
        Widths {
            percent: 30,
            device: 5000,
            action: 90,
        },
        1,
    );
    assert_eq!(huge.w, MAX_W);
    assert_eq!(
        Layout::new(
            192,
            Widths {
                percent: 60,
                device: 10_000,
                action: 180
            },
            1
        )
        .w,
        2 * MAX_W
    );
    assert!(huge.track.w > 0);
}

#[test]
fn the_scale_grows_every_size() {
    let one = Layout::new(
        96,
        Widths {
            percent: 30,
            device: 100,
            action: 90,
        },
        2,
    );
    let two = Layout::new(
        192,
        Widths {
            percent: 60,
            device: 200,
            action: 180,
        },
        2,
    );
    assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
}

#[test]
fn without_a_device_one_row_says_so() {
    let l = Layout::new(96, Widths::default(), 0);
    assert_eq!(l.devices.len(), 1);
}

#[test]
fn a_point_finds_its_control() {
    let l = Layout::new(
        96,
        Widths {
            percent: 30,
            device: 100,
            action: 90,
        },
        2,
    );
    let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
    let (x, y) = c(l.mute);
    assert_eq!(l.target_at(x, y), Some(Target::Mute));
    let (x, y) = c(l.band);
    assert_eq!(l.target_at(x, y), Some(Target::Track));
    let (x, y) = c(l.settings);
    assert_eq!(l.target_at(x, y), Some(Target::Settings));
    // A device row is a target that lights up (the default cannot be switched from here: it has no action).
    let (x, y) = c(l.devices[1]);
    assert_eq!(l.target_at(x, y), Some(Target::Device(1)));
    assert_eq!(l.rect(Target::Device(1)), l.devices[1]);
    assert_eq!(l.target_at(0, 0), None);
    // The header and the separators are not.
    let (x, y) = c(l.header);
    assert_eq!(l.target_at(x, y), None);
    let (x, y) = c(l.separators[0]);
    assert_eq!(l.target_at(x, y), None);
}

#[test]
fn the_slider_maps_pixels_to_whole_percent_and_clamps() {
    // A track from 100, 200 px wide.
    assert_eq!(volume_at(100, 100, 200), 0.0);
    assert_eq!(volume_at(200, 100, 200), 0.5);
    assert_eq!(volume_at(300, 100, 200), 1.0);
    assert_eq!(volume_at(-50, 100, 200), 0.0);
    assert_eq!(volume_at(9999, 100, 200), 1.0);
    assert_eq!(
        volume_at(101, 100, 200),
        0.01,
        "half a percent rounds to the nearest"
    );
    assert_eq!(volume_at(150, 100, 0), 0.0, "a track without width");
    assert_eq!(thumb_x(0, 100, 200), 100.0);
    assert_eq!(thumb_x(50, 100, 200), 200.0);
    assert_eq!(thumb_x(100, 100, 200), 300.0);
    assert_eq!(thumb_x(250, 100, 200), 300.0, "never past the end");
}

#[test]
fn the_keys_move_the_slider() {
    assert_eq!(
        (key_target(VK_RIGHT, 50), key_target(VK_UP, 50)),
        (Some(52), Some(52))
    );
    assert_eq!(
        (key_target(VK_LEFT, 50), key_target(VK_DOWN, 50)),
        (Some(48), Some(48))
    );
    assert_eq!(
        (key_target(VK_PRIOR, 50), key_target(VK_NEXT, 50)),
        (Some(60), Some(40))
    );
    assert_eq!(
        (key_target(VK_HOME, 50), key_target(VK_END, 50)),
        (Some(0), Some(100))
    );
    assert_eq!(
        (
            key_target(VK_UP, 99),
            key_target(VK_DOWN, 1),
            key_target(VK_NEXT, 4),
            key_target(VK_PRIOR, 95)
        ),
        (Some(100), Some(0), Some(0), Some(100))
    );
    assert_eq!(key_target(0x41, 50), None);
}
