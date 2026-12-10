use super::*;
use crate::bluetooth::MAX_ROWS;

fn widths() -> Widths {
    Widths {
        title: 60,
        name: 100,
        button: 80,
        action: 120,
    }
}

#[test]
fn the_layout_stacks_header_separator_rows_separator_and_settings() {
    let l = Layout::new(96, widths(), &[true, false, true], false);
    assert_eq!(l.w, MIN_W);
    assert_eq!(l.header.y, 6);
    let mut stack = vec![l.header, l.separators[0]];
    stack.extend(l.rows.iter().copied());
    stack.extend([l.separators[1], l.settings]);
    for pair in stack.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(stack.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!(l.h, l.settings.y + l.settings.h + 6);
    assert_eq!(l.h, 90 + 3 * DEVICE_H);
    assert!(l.status.is_none() && l.rows.iter().all(|r| r.h == DEVICE_H));
}

#[test]
fn with_no_device_the_status_line_stands_in_for_the_rows() {
    let l = Layout::new(96, Widths::default(), &[], true);
    let status = l.status.unwrap();
    assert_eq!(status.y, l.separators[0].y + l.separators[0].h);
    assert_eq!(l.separators[1].y, status.y + status.h);
    assert!(l.rows.is_empty() && l.buttons.is_empty());
    assert_eq!(l.h, 118);
    // The same rule when the popover itself is made from a PC without any paired device.
    let v = popover(state(RadioState::On, vec![]));
    assert_eq!(v.layout, l_for(&v));
    assert_eq!((v.layout.w, v.layout.h), (300, 118));
    let off = popover(state(RadioState::Off, vec![headset(false)]));
    assert!(off.layout.rows.is_empty() && off.layout.status.is_some());
}

fn l_for(v: &Bluetooth) -> Layout {
    layout_of(&v.state, &v.failed, v.dpi, v.measure)
}

#[test]
fn the_scale_grows_every_size_with_and_without_devices() {
    for devices in [vec![], vec![headset(true), mouse()]] {
        let on = |dpi| popover_at(state(RadioState::On, devices.clone()), dpi, hooks());
        let (one, two) = (on(96), on(192));
        assert_eq!(
            (two.layout.w, two.layout.h),
            (2 * one.layout.w, 2 * one.layout.h)
        );
        for (a, b) in [
            (one.layout.switch, two.layout.switch),
            (one.layout.pin, two.layout.pin),
            (one.layout.settings, two.layout.settings),
        ] {
            assert_eq!((2 * a.x, 2 * a.y, 2 * a.w, 2 * a.h), (b.x, b.y, b.w, b.h));
        }
    }
}

#[test]
fn a_long_name_widens_the_popover_up_to_the_maximum() {
    let wide = Layout::new(
        96,
        Widths {
            name: 200,
            ..widths()
        },
        &[true],
        false,
    );
    assert!(wide.w > MIN_W && wide.w < MAX_W, "{}", wide.w);
    let huge = Layout::new(
        96,
        Widths {
            name: 5000,
            ..widths()
        },
        &[true],
        false,
    );
    assert_eq!(huge.w, MAX_W);
    let huge2 = Layout::new(
        192,
        Widths {
            name: 9000,
            ..widths()
        },
        &[true],
        false,
    );
    assert_eq!(huge2.w, 2 * MAX_W);
}

#[test]
fn the_switch_sits_left_of_the_pin_button_in_the_first_row() {
    for (dpi, title) in [(96, 60), (96, 5000), (144, 80), (192, 60)] {
        let l = Layout::new(dpi, Widths { title, ..widths() }, &[], true);
        let (s, p, h) = (l.switch, l.pin, l.header);
        assert_eq!(p.x + p.w, h.x + h.w, "the pin is flush right");
        assert!(s.x + s.w <= p.x, "{s:?} left of {p:?}");
        for r in [s, p] {
            assert!(r.y >= h.y && r.y + r.h <= h.y + h.h, "{r:?} in {h:?}");
        }
        let (above, below) = (s.y - h.y, (h.y + h.h) - (s.y + s.h));
        assert!(
            (above - below).abs() <= 1,
            "centred: {above} above, {below} below"
        );
        let text_x = h.x + px(style::ROW_PAD_X, dpi);
        if l.w < px(MAX_W, dpi) {
            assert!(text_x + title <= s.x, "the title has room");
        }
    }
}

#[test]
fn a_button_ends_its_row_and_only_audio_rows_have_one() {
    let l = Layout::new(96, widths(), &[true, false], false);
    let b = l.buttons[0].unwrap();
    let r = l.rows[0];
    assert_eq!(b.x + b.w, r.x + r.w - px(style::ROW_PAD_X, 96));
    assert!(b.y >= r.y && b.y + b.h <= r.y + r.h);
    assert_eq!(b.w, widths().button);
    assert!(l.buttons[1].is_none());
}

#[test]
fn a_point_finds_its_control() {
    let l = Layout::new(96, widths(), &[true, false], false);
    let c = |r: IRect| (r.centre()[0] as i32, r.centre()[1] as i32);
    let clickable = |i: usize| i == 1;
    let (x, y) = c(l.settings);
    assert_eq!(l.target_at(x, y, true, clickable), Some(Target::Settings));
    let (x, y) = c(l.switch);
    assert_eq!(l.target_at(x, y, true, clickable), Some(Target::Switch));
    assert_eq!(l.target_at(x, y, false, clickable), None, "a dead switch");
    let (x, y) = c(l.buttons[0].unwrap());
    assert_eq!(l.target_at(x, y, true, clickable), Some(Target::Button(0)));
    let (x, y) = c(l.rows[1]);
    assert_eq!(l.target_at(x, y, true, clickable), Some(Target::Row(1)));
    assert_eq!(l.target_at(x, y, true, |_| false), None);
    // The audio row outside its button does nothing.
    let r = l.rows[0];
    assert_eq!(l.target_at(r.x + 2, r.y + 2, true, clickable), None);
    let (x, y) = c(l.pin);
    assert_eq!(l.target_at(x, y, true, |_| true), None);
    assert_eq!(l.target_at(0, 0, true, |_| true), None);
}

#[test]
fn the_tab_order_is_the_switch_the_buttons_then_settings_round() {
    let l = Layout::new(96, widths(), &[true, false, true], false);
    let order = l.order(true);
    assert_eq!(
        order,
        [
            Target::Switch,
            Target::Button(0),
            Target::Button(2),
            Target::Settings
        ]
    );
    assert_eq!(l.order(false)[0], Target::Button(0));
    assert_eq!(step_focus(&order, None, 1), Some(Target::Switch));
    assert_eq!(step_focus(&order, None, -1), Some(Target::Settings));
    assert_eq!(
        step_focus(&order, Some(Target::Settings), 1),
        Some(Target::Switch)
    );
    assert_eq!(
        step_focus(&order, Some(Target::Switch), -1),
        Some(Target::Settings)
    );
    assert_eq!(step_focus(&[], None, 1), None);
    assert_eq!(
        step_focus(&order, Some(Target::Row(1)), 1),
        Some(Target::Switch),
        "a focus that is not in the order starts again"
    );
}

#[test]
fn at_most_eight_rows_are_made_connected_first() {
    let many: Vec<Device> = (0..12)
        .map(|i| {
            device(
                &format!("d{i:02}"),
                &format!("Device {:02}", 11 - i),
                Kind::Other,
                i == 9,
            )
        })
        .collect();
    let v = popover(state(RadioState::On, many));
    assert_eq!(v.state.devices.len(), MAX_ROWS);
    assert_eq!(v.layout.rows.len(), MAX_ROWS);
    assert_eq!(v.state.devices[0].id, "d09", "the connected one is first");
    assert_eq!(v.layout.h, 90 + MAX_ROWS as i32 * DEVICE_H);
}
