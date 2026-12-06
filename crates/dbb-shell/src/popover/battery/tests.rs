use super::*;
use dbb_win::power::Mode;
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<Status> = RefCell::new(Status::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// An injected state: a laptop at `percent` on the battery, with `mode`.
fn laptop(percent: u8, mode: Option<Mode>) -> Status {
    Status {
        present: true,
        percent: Some(percent),
        ac_online: Some(false),
        seconds_left: Some(11_520),
        mode,
        ..Status::default()
    }
}

fn system(state: Status) {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    LOG.with(|l| l.borrow_mut().clear());
    ENABLED.with(|e| e.set(true));
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn read() -> Status {
    SYSTEM.with(|s| s.borrow().clone())
}

fn enabled() -> bool {
    ENABLED.with(|e| e.get())
}

fn open_settings(page: &'static str) {
    LOG.with(|l| l.borrow_mut().push(format!("open {page}")));
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

fn popover(state: Status) -> Battery {
    system(state);
    let anchor = Anchor::Below(Rect {
        left: 1640,
        top: 5,
        right: 1700,
        bottom: 32,
    });
    Battery::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            enabled,
            open_settings,
        },
        fixed_measure,
    )
}

fn screen(v: &Battery, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

fn click(v: &mut Battery, r: IRect) -> Reply {
    let (x, y) = screen(v, r);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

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
                px(super::super::PIN_BTN, dpi)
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
    let mut p = super::super::pin::Pin::new(v, false);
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
