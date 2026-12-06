use super::*;

#[test]
fn the_layout_stacks_connection_header_rows_and_settings() {
    let l = Layout::new(
        96,
        Widths {
            connection: 100,
            network: 100,
            action: 90,
        },
        3,
        true,
    );
    assert_eq!(l.w, MIN_W);
    assert_eq!(l.connection.y, 6);
    let header = l.header.unwrap();
    let mut stack = vec![l.connection, l.separators[0], header];
    stack.extend(l.rows.iter().copied());
    stack.extend([l.separators[1], l.settings]);
    for pair in stack.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(stack.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!((l.rows.len(), l.separators.len()), (3, 2));
    assert_eq!(l.h, l.settings.y + l.settings.h + 6);
    assert_eq!(l.connection.h, CONN_H);
}

#[test]
fn without_a_wifi_adapter_there_is_no_wifi_section() {
    let l = Layout::new(
        96,
        Widths {
            connection: 100,
            network: 100,
            action: 90,
        },
        5,
        false,
    );
    assert!(l.header.is_none() && l.rows.is_empty());
    assert_eq!(l.separators.len(), 1);
    assert_eq!(l.settings.y, l.separators[0].y + l.separators[0].h);
    let with = Layout::new(96, Widths::default(), 0, true);
    assert_eq!(
        with.rows.len(),
        1,
        "a Wi-Fi section always has a row: the placeholder"
    );
    assert!(with.h > l.h);
}

#[test]
fn a_long_name_widens_the_popover_up_to_the_maximum() {
    let wide = Layout::new(
        96,
        Widths {
            connection: 100,
            network: 220,
            action: 90,
        },
        1,
        true,
    );
    assert!(wide.w > MIN_W && wide.w < MAX_W, "{}", wide.w);
    let huge = Layout::new(
        96,
        Widths {
            connection: 5000,
            network: 5000,
            action: 90,
        },
        1,
        true,
    );
    assert_eq!(huge.w, MAX_W);
    assert_eq!(
        Layout::new(
            192,
            Widths {
                connection: 10_000,
                network: 10_000,
                action: 180
            },
            1,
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
            network: 100,
            action: 90,
        },
        2,
        true,
    );
    let two = Layout::new(
        192,
        Widths {
            connection: 200,
            network: 200,
            action: 180,
        },
        2,
        true,
    );
    assert_eq!((two.w, two.h), (2 * one.w, 2 * one.h));
}

#[test]
fn a_point_finds_its_control_and_the_connected_row_is_none() {
    let l = Layout::new(
        96,
        Widths {
            connection: 100,
            network: 100,
            action: 90,
        },
        3,
        true,
    );
    let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
    let all = |_: usize| true;
    let (x, y) = c(l.settings);
    assert_eq!(l.target_at(x, y, all), Some(Target::Settings));
    let (x, y) = c(l.rows[1]);
    assert_eq!(l.target_at(x, y, all), Some(Target::Network(1)));
    assert_eq!(l.target_at(x, y, |i| i != 1), None, "not pressable");
    let (x, y) = c(l.connection);
    assert_eq!(l.target_at(x, y, all), None);
    assert_eq!(l.target_at(0, 0, all), None);
}

#[test]
fn the_pin_button_ends_the_connection_block_and_leaves_its_text_room() {
    for (dpi, connection, wifi) in [
        (96, 100, true),
        (96, 5000, true),
        (144, 120, false),
        (192, 100, true),
    ] {
        let l = Layout::new(
            dpi,
            Widths {
                connection,
                network: 100,
                action: 90,
            },
            3,
            wifi,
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
        let text_x =
            l.connection.x + px(style::ROW_PAD_X, dpi) + px(CONN_ICON, dpi) + px(CONN_GAP, dpi);
        if l.w < px(MAX_W, dpi) {
            assert!(
                text_x + connection <= pin.x,
                "{text_x} + {connection} reaches {pin:?}"
            );
        }
        // No network row or the settings row answers on the button.
        let [x, y] = pin.centre();
        assert_eq!(l.target_at(x as i32, y as i32, |_| true), None);
    }
}

#[test]
fn a_click_on_the_pin_pins_and_a_pinned_popover_still_connects_and_follows_the_list() {
    let v = popover(wifi_state(three()));
    let (pin_at, cafe_at) = (screen(&v, v.layout.pin), screen(&v, v.layout.rows[1]));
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
    assert!(calls().is_empty(), "the pin connects to nothing");
    p.event(Event::MouseDown {
        x: cafe_at.0,
        y: cafe_at.1,
        primary: true,
    });
    assert!(
        !p.event(Event::MouseUp {
            x: cafe_at.0,
            y: cafe_at.1,
            primary: true
        })
        .close
    );
    assert_eq!(calls(), ["connect Cafe-profile"]);
    // The list changing while it is pinned redraws it; the service going away closes it.
    system(wifi_state(vec![net("Home", 90, true, true, true)]));
    assert!(p.external_changed().redraw);
    system(State::default());
    assert!(p.external_changed().close);
}

#[test]
fn the_tab_order_is_the_pressable_networks_then_settings_round() {
    let networks = three();
    let order = order(&networks);
    assert_eq!(
        order,
        [Target::Network(1), Target::Network(2), Target::Settings],
        "the connected network is skipped"
    );
    assert_eq!(step_focus(&order, None, 1), Some(Target::Network(1)));
    assert_eq!(step_focus(&order, None, -1), Some(Target::Settings));
    assert_eq!(
        step_focus(&order, Some(Target::Settings), 1),
        Some(Target::Network(1)),
        "round"
    );
    assert_eq!(
        step_focus(&order, Some(Target::Network(1)), -1),
        Some(Target::Settings),
        "round"
    );
    assert_eq!(
        step_focus(&order, Some(Target::Network(2)), 1),
        Some(Target::Settings)
    );
    assert_eq!(step_focus(&[], None, 1), None);
    // A focus that is not in the order starts again.
    assert_eq!(
        step_focus(&order, Some(Target::Network(0)), 1),
        Some(Target::Network(1))
    );
}
