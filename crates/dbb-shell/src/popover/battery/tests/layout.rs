use super::*;

#[test]
fn the_layout_stacks_level_mode_saver_and_settings() {
    let l = Layout::new(
        96,
        Widths {
            connection: 100,
            label: 80,
            value: 60,
            action: 90,
        },
        true,
    );
    assert_eq!(l.w, MIN_W);
    assert_eq!(l.connection.y, 6);
    let stack = [
        l.connection,
        l.separators[0],
        l.mode.unwrap(),
        l.saver,
        l.separators[1],
        l.settings,
    ];
    for pair in stack.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(stack.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!(l.h, l.settings.y + l.settings.h + 6);
    assert_eq!((l.connection.h, l.saver.h), (CONN_H, style::ROW_H));
}

#[test]
fn without_a_known_power_mode_there_is_no_mode_row() {
    let with = Layout::new(96, Widths::default(), true);
    let without = Layout::new(96, Widths::default(), false);
    assert!(without.mode.is_none());
    assert_eq!(with.h, without.h + style::ROW_H);
    assert_eq!(
        without.saver.y,
        without.separators[0].y + without.separators[0].h
    );
}

#[test]
fn a_long_text_widens_the_popover_up_to_the_maximum() {
    let wide = Layout::new(
        96,
        Widths {
            connection: 100,
            label: 120,
            value: 160,
            action: 90,
        },
        true,
    );
    assert!(wide.w > MIN_W && wide.w < MAX_W, "{}", wide.w);
    assert_eq!(
        wide.w,
        2 * (6 + style::ROW_PAD_X) + 120 + style::HINT_GAP + 160
    );
    let huge = Layout::new(
        96,
        Widths {
            connection: 5000,
            label: 5000,
            value: 5000,
            action: 5000,
        },
        true,
    );
    assert_eq!(huge.w, MAX_W);
    assert_eq!(
        Layout::new(
            192,
            Widths {
                connection: 10_000,
                label: 0,
                value: 0,
                action: 0
            },
            true
        )
        .w,
        2 * MAX_W
    );
}

#[test]
fn the_scale_grows_every_size() {
    let one = Layout::new(
        96,
        Widths {
            connection: 100,
            label: 80,
            value: 60,
            action: 90,
        },
        true,
    );
    let two = Layout::new(
        192,
        Widths {
            connection: 200,
            label: 160,
            value: 120,
            action: 180,
        },
        true,
    );
    assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
}

#[test]
fn only_the_settings_row_is_a_control() {
    let l = Layout::new(96, Widths::default(), true);
    let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
    let (x, y) = c(l.settings);
    assert!(l.on_settings(x, y));
    for r in [l.connection, l.mode.unwrap(), l.saver] {
        let (x, y) = c(r);
        assert!(!l.on_settings(x, y), "{r:?} is shown only");
    }
    assert!(!l.on_settings(0, 0));
}

#[test]
fn the_pin_button_ends_the_level_block_and_leaves_its_text_room() {
    for (dpi, connection) in [(96, 100), (96, 5000), (144, 120), (192, 100)] {
        let l = Layout::new(
            dpi,
            Widths {
                connection,
                label: 80,
                value: 60,
                action: 90,
            },
            true,
        );
        let pin = l.pin;
        assert_eq!(
            (pin.x + pin.w, pin.w),
            (
                l.connection.x + l.connection.w,
                px(super::super::super::PIN_BTN, dpi)
            ),
            "flush right"
        );
        assert!(pin.y >= l.connection.y && pin.y + pin.h <= l.connection.y + l.connection.h);
        // The text starts after the icon and is `connection` wide while the popover is not at its maximum.
        let text_x =
            l.connection.x + px(style::ROW_PAD_X, dpi) + px(CONN_ICON, dpi) + px(CONN_GAP, dpi);
        if l.w < px(MAX_W, dpi) {
            assert!(
                text_x + connection <= pin.x,
                "{text_x} + {connection} reaches {pin:?}"
            );
        }
        let [x, y] = pin.centre();
        assert!(!l.on_settings(x as i32, y as i32));
    }
}

#[test]
fn a_click_on_the_pin_pins_and_a_pinned_popover_stays_open_when_the_settings_row_opens_the_page() {
    let v = popover(laptop(83, Some(Mode::Balanced)));
    let (pin_at, row_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.settings));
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
    assert!(calls().is_empty());
    p.event(Event::MouseDown {
        x: row_at.0,
        y: row_at.1,
        primary: true,
    });
    let r = p.event(Event::MouseUp {
        x: row_at.0,
        y: row_at.1,
        primary: true,
    });
    assert_eq!(calls(), ["open ms-settings:powersleep"]);
    assert!(!r.close, "pinned: the page opens and the popover stays");
    // The battery going away still closes it.
    system(Status::default());
    assert!(p.external_changed().close);
}
