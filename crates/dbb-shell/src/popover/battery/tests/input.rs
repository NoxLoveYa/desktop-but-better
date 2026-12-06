use super::*;

#[test]
fn it_opens_under_its_anchor_and_shows_the_state() {
    let mut v = popover(laptop(83, Some(Mode::Balanced)));
    assert_eq!(v.max_levels(), 1);
    let plans = v.plan();
    assert_eq!((plans.len(), plans[0].glass), (1, v.glass));
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h)
    );
    assert!(
        v.glass.right <= work().right,
        "pulled in from the right edge: {:?}",
        v.glass
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(
        (title(&v.state), detail(&v.state)),
        (
            "83%".to_string(),
            "On battery · 3 h 12 min left".to_string()
        )
    );
    assert_eq!(v.state.mode.map(mode_label), Some("Balanced"));
}

#[test]
fn the_settings_row_opens_the_power_page_and_closes() {
    let mut v = popover(laptop(83, Some(Mode::Balanced)));
    let row = v.layout.settings;
    let r = click(&mut v, row);
    assert!(r.close);
    assert_eq!(calls(), ["open ms-settings:powersleep"]);
    assert_eq!(POWER_SETTINGS, "ms-settings:powersleep");
}

#[test]
fn a_press_alone_or_a_release_elsewhere_or_the_secondary_button_does_not_click() {
    let mut v = popover(laptop(83, Some(Mode::Balanced)));
    let (x, y) = screen(&v, v.layout.settings);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(calls().is_empty(), "the click is the release");
    assert!(
        !v.event(Event::MouseUp {
            x: v.glass.left,
            y: v.glass.top,
            primary: true
        })
        .close,
        "released elsewhere"
    );
    v.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    assert!(
        !v.event(Event::MouseUp {
            x,
            y,
            primary: false
        })
        .close
    );
    // A release that did not follow a press on the row does nothing either.
    assert!(
        !v.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
    assert!(calls().is_empty());
}

#[test]
fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
    let mut v = popover(laptop(83, None));
    let (x, y) = screen(&v, v.layout.settings);
    v.event(Event::MouseMove { x, y });
    assert!(
        v.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert!(v.pressed);
    let r = v.event(Event::MouseUp {
        x: v.glass.left + 1,
        y: v.glass.top + 1,
        primary: true,
    });
    assert!(r.redraw && !r.close);
    assert!(!v.pressed && calls().is_empty());
    assert!(
        !v.event(Event::MouseDown {
            x,
            y,
            primary: false
        })
        .redraw,
        "a secondary button draws nothing"
    );
}

#[test]
fn a_press_never_stays_drawn_after_any_button_up_or_a_lost_capture() {
    let mut v = popover(laptop(83, None));
    let (x, y) = screen(&v, v.layout.settings);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let r = v.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(
        r.redraw && !r.close && !v.pressed,
        "the other button's release clears the plate"
    );
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(v.event(Event::CaptureLost).redraw);
    assert!(!v.pressed && calls().is_empty());
    assert!(!v.event(Event::CaptureLost).redraw);
}

#[test]
fn it_is_centred_under_a_centred_anchor() {
    system(laptop(83, None));
    let item = Rect {
        left: 900,
        top: 5,
        right: 960,
        bottom: 32,
    };
    let v = Battery::with(
        Anchor::BelowCentred(item),
        work(),
        96,
        Hooks {
            read,
            enabled,
            open_settings,
        },
        fixed_measure,
    );
    assert_eq!(v.glass.left + v.glass.right, item.left + item.right);
}

#[test]
fn the_shown_rows_are_not_clickable() {
    let mut v = popover(laptop(83, Some(Mode::Balanced)));
    for row in [v.layout.connection, v.layout.mode.unwrap(), v.layout.saver] {
        let r = click(&mut v, row);
        assert!(!r.close && !r.redraw, "{row:?}");
    }
    assert!(calls().is_empty(), "the power mode cannot be set from here");
}

#[test]
fn the_keys_focus_the_settings_row_press_it_and_escape_closes() {
    let mut v = popover(laptop(83, None));
    assert!(
        !v.event(Event::Key(VK_RETURN)).close,
        "nothing has the focus"
    );
    assert!(v.event(Event::Key(VK_TAB)).redraw);
    assert!(v.focus);
    assert!(!v.event(Event::Key(VK_DOWN)).redraw, "already focused");
    assert!(v.event(Event::Key(VK_RETURN)).close);
    assert_eq!(calls(), ["open ms-settings:powersleep"]);
    v.event(Event::Key(VK_UP));
    assert!(v.event(Event::Key(VK_SPACE)).close);
    assert!(v.event(Event::Key(VK_ESCAPE)).close);
    let r = v.event(Event::Key(0x41));
    assert!(!r.close && !r.redraw);
}

#[test]
fn hover_marks_the_settings_row_and_leaving_clears_it() {
    let mut v = popover(laptop(83, None));
    let (x, y) = screen(&v, v.layout.settings);
    assert!(v.event(Event::MouseMove { x, y }).redraw);
    assert!(v.hover);
    assert!(
        !v.event(Event::MouseMove { x, y }).redraw,
        "the same place again"
    );
    assert!(
        v.event(Event::MouseMove {
            x: v.glass.left + 1,
            y: v.glass.top + 1
        })
        .redraw
    );
    assert!(!v.hover);
}

#[test]
fn a_change_outside_is_read_and_drawn() {
    let mut v = popover(laptop(83, Some(Mode::Balanced)));
    assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
    system(Status {
        energy_saver: true,
        charging: true,
        ac_online: Some(true),
        ..laptop(84, Some(Mode::Balanced))
    });
    let size = (v.layout.w, v.layout.h);
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(
        (v.state.percent, v.state.charging, v.state.energy_saver),
        (Some(84), true, true)
    );
    assert_eq!(
        (v.layout.w, v.layout.h),
        size,
        "the same rows: the same size"
    );
    assert_eq!(detail(&v.state), "Charging");
}

#[test]
fn the_mode_row_appears_when_the_system_tells_the_mode() {
    let mut v = popover(laptop(83, None));
    let before = v.layout.h;
    assert!(v.layout.mode.is_none());
    system(laptop(83, Some(Mode::HighPerformance)));
    assert!(v.external_changed().redraw);
    assert!(v.layout.mode.is_some());
    assert_eq!(v.layout.h, before + style::ROW_H);
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h),
        "placed again at the new size"
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
}

#[test]
fn the_energy_saver_toggling_does_not_change_the_size() {
    let mut v = popover(laptop(83, Some(Mode::Balanced)));
    let size = (v.layout.w, v.layout.h);
    system(Status {
        energy_saver: true,
        ..laptop(83, Some(Mode::Balanced))
    });
    let r = v.external_changed();
    assert!(r.redraw);
    assert_eq!((v.layout.w, v.layout.h), size);
}

#[test]
fn turning_the_item_off_closes_the_popover() {
    let mut v = popover(laptop(83, None));
    assert!(!v.external_changed().close);
    ENABLED.with(|e| e.set(false));
    assert!(
        v.external_changed().close,
        "the battery is there, the setting is off"
    );
}

#[test]
fn a_battery_that_goes_away_closes_the_popover() {
    let mut v = popover(laptop(83, None));
    system(Status::default());
    assert!(v.external_changed().close);
    // A level the system does not know any more hides the bar item too.
    let mut v = popover(laptop(83, None));
    system(Status {
        percent: None,
        ..laptop(83, None)
    });
    assert!(v.external_changed().close);
}
