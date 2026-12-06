use super::*;
use dbb_win::audio::Device;
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<State> = RefCell::new(State::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn device(name: &str, is_default: bool) -> Device {
    Device {
        id: format!("id-{name}"),
        name: name.to_string(),
        is_default,
    }
}

fn system(volume: f32, muted: bool, devices: &[(&str, bool)]) {
    SYSTEM.with(|s| {
        *s.borrow_mut() = State {
            available: true,
            volume,
            muted,
            devices: devices.iter().map(|(n, d)| device(n, *d)).collect(),
        }
    });
    LOG.with(|l| l.borrow_mut().clear());
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn read() -> State {
    SYSTEM.with(|s| s.borrow().clone())
}

fn set_volume(v: f32) {
    LOG.with(|l| l.borrow_mut().push(format!("volume {:.2}", v)));
}

fn set_muted(m: bool) {
    LOG.with(|l| l.borrow_mut().push(format!("muted {m}")));
}

fn open_settings() {
    LOG.with(|l| l.borrow_mut().push("settings".into()));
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

fn popover(volume: f32, muted: bool) -> Volume {
    system(volume, muted, &[("Speakers", true), ("Headphones", false)]);
    let anchor = Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    });
    Volume::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            set_volume,
            set_muted,
            open_settings,
        },
        fixed_measure,
    )
}

/// Glass pixels of a box's middle, as screen pixels.
fn screen(v: &Volume, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

fn at_track(v: &Volume, percent: i32) -> (i32, i32) {
    let t = v.layout.track;
    (v.glass.left + t.x + t.w * percent / 100, v.glass.top + t.y)
}

fn click(v: &mut Volume, r: IRect) -> Reply {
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
        l.percent.x + l.percent.w + super::super::PIN_GAP,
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
            (l.w - px(style::PAD, dpi), px(super::super::PIN_BTN, dpi)),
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

#[test]
fn it_opens_under_its_anchor_and_shows_the_state() {
    let mut v = popover(0.4, false);
    assert_eq!(v.state.percent(), 40);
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
}

#[test]
fn a_press_on_the_track_sets_the_volume_and_a_drag_follows() {
    let mut v = popover(0.4, false);
    let (x, y) = at_track(&v, 75);
    let r = v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(r.redraw && !r.close);
    assert_eq!(calls(), ["volume 0.75"]);
    // The drag goes on outside the glass, left of the track: 0 %.
    let r = v.event(Event::MouseMove {
        x: v.glass.left - 300,
        y: v.glass.bottom + 50,
    });
    assert!(r.redraw);
    assert_eq!(calls(), ["volume 0.00"]);
    // Same place: the same percent is not sent again.
    v.event(Event::MouseMove {
        x: v.glass.left - 301,
        y: v.glass.bottom + 50,
    });
    assert!(calls().is_empty());
    v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(!v.dragging);
    // A move after the release does not set anything.
    v.event(Event::MouseMove { x, y });
    assert!(calls().is_empty());
    assert_eq!(v.state.percent(), 0);
}

#[test]
fn a_secondary_button_does_nothing_on_the_slider() {
    let mut v = popover(0.4, false);
    let (x, y) = at_track(&v, 75);
    v.event(Event::MouseDown {
        x,
        y,
        primary: false,
    });
    v.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(calls().is_empty() && !v.dragging);
}

#[test]
fn raising_the_volume_of_a_muted_device_unmutes_it_in_the_popover_too() {
    let mut v = popover(0.4, true);
    let (x, y) = at_track(&v, 40);
    assert!(
        v.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!(
        calls(),
        ["volume 0.40"],
        "the same percent still goes out: it carries the unmute"
    );
    assert!(!v.state.muted);
}

#[test]
fn the_mute_button_toggles_on_a_click_and_not_on_a_press_alone() {
    let mut v = popover(0.4, false);
    let mute = v.layout.mute;
    let (x, y) = screen(&v, mute);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(calls().is_empty(), "the click is the release");
    assert!(
        v.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .redraw
    );
    assert_eq!(calls(), ["muted true"]);
    assert!(v.state.muted);
    click(&mut v, mute);
    assert_eq!(calls(), ["muted false"]);
    // Pressed on the button, released elsewhere: no click.
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    v.event(Event::MouseUp {
        x: v.glass.left,
        y: v.glass.top,
        primary: true,
    });
    assert!(calls().is_empty());
}

#[test]
fn the_settings_row_opens_the_sound_page_and_closes() {
    let mut v = popover(0.4, false);
    let row = v.layout.settings;
    let r = click(&mut v, row);
    assert!(r.close);
    assert_eq!(calls(), ["settings"]);
    assert_eq!(SOUND_SETTINGS, "ms-settings:sound");
}

#[test]
fn a_press_on_a_device_row_keeps_the_hover_plate_and_does_nothing() {
    let mut v = popover(0.4, false);
    let row = v.layout.devices[1];
    let (x, y) = screen(&v, row);
    assert!(v.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(v.hover, Some(Target::Device(1)));
    assert!(
        !v.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw,
        "no pressed colour on a row that does nothing"
    );
    assert_eq!(v.pressed, None);
    let r = v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(!r.redraw && !r.close);
    assert!(calls().is_empty());
    assert_eq!((v.state.percent(), v.state.muted), (40, false));
}

#[test]
fn a_press_never_stays_drawn_after_any_button_up_and_a_lost_capture_ends_a_drag() {
    let mut v = popover(0.4, false);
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
    assert!(r.redraw && !r.close);
    assert_eq!(
        v.pressed, None,
        "the other button's release clears the plate"
    );
    // A drag on the slider: the capture goes, the button-up never comes.
    let (tx, ty) = at_track(&v, 75);
    v.event(Event::MouseDown {
        x: tx,
        y: ty,
        primary: true,
    });
    assert!(v.dragging);
    calls();
    assert!(v.event(Event::CaptureLost).redraw);
    assert!(!v.dragging && v.pressed.is_none());
    v.event(Event::MouseMove {
        x: v.glass.left - 300,
        y: v.glass.bottom + 50,
    });
    assert!(
        calls().is_empty(),
        "the thumb no longer follows the pointer"
    );
    assert!(!v.event(Event::CaptureLost).redraw);
}

#[test]
fn the_placeholder_row_without_a_device_does_not_light_up() {
    system(0.4, false, &[("Speakers", true)]);
    let anchor = Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    });
    let mut v = Volume::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            set_volume,
            set_muted,
            open_settings,
        },
        fixed_measure,
    );
    // One device, one row: a second row does not exist. With no device at all the one row is the placeholder.
    v.state.devices.clear();
    let (x, y) = screen(&v, v.layout.devices[0]);
    assert_eq!(v.target_at(x, y), None);
    assert!(!v.event(Event::MouseMove { x, y }).redraw);
}

#[test]
fn the_thumb_grows_a_quarter_under_the_pointer() {
    assert_eq!(thumb_size(16, false), 16);
    assert_eq!(thumb_size(16, true), 20);
    assert_eq!(thumb_size(24, true), 30);
    assert!(thumb_size(1, true) >= 1);
}

#[test]
fn a_pressed_button_asks_for_the_pressed_plate_and_a_release_elsewhere_clears_it() {
    let mut v = popover(0.4, false);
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
    assert_eq!(v.pressed, Some(Target::Settings));
    let r = v.event(Event::MouseUp {
        x: v.glass.left + 1,
        y: v.glass.top + 1,
        primary: true,
    });
    assert!(r.redraw && !r.close);
    assert_eq!(v.pressed, None);
    assert!(calls().is_empty());
}

#[test]
fn it_is_centred_under_a_centred_anchor() {
    system(0.4, false, &[("Speakers", true)]);
    let item = Rect {
        left: 900,
        top: 5,
        right: 932,
        bottom: 32,
    };
    let v = Volume::with(
        Anchor::BelowCentred(item),
        work(),
        96,
        Hooks {
            read,
            set_volume,
            set_muted,
            open_settings,
        },
        fixed_measure,
    );
    assert_eq!(v.glass.left + v.glass.right, item.left + item.right);
}

#[test]
fn the_keys_set_the_volume_and_escape_closes() {
    let mut v = popover(0.4, false);
    assert!(v.event(Event::Key(VK_RIGHT)).redraw);
    assert_eq!(calls(), ["volume 0.42"]);
    v.event(Event::Key(VK_PRIOR));
    assert_eq!(calls(), ["volume 0.52"]);
    v.event(Event::Key(VK_END));
    assert_eq!(calls(), ["volume 1.00"]);
    assert!(!v.event(Event::Key(VK_END)).redraw, "already at 100");
    assert!(calls().is_empty());
    v.event(Event::Key(VK_HOME));
    assert_eq!(calls(), ["volume 0.00"]);
    assert!(v.event(Event::Key(VK_ESCAPE)).close);
    let r = v.event(Event::Key(0x41));
    assert!(!r.close && !r.redraw);
}

#[test]
fn the_wheel_over_the_popover_moves_the_slider_by_notches() {
    let mut v = popover(0.4, false);
    let (x, y) = screen(&v, v.layout.settings);
    assert!(v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert_eq!(calls(), ["volume 0.42"]);
    v.event(Event::Wheel { x, y, delta: -240 });
    assert_eq!(calls(), ["volume 0.38"]);
    // A precision wheel: nothing until the deltas add up to a notch.
    assert!(!v.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert!(calls().is_empty());
    assert!(v.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert_eq!(calls(), ["volume 0.40"]);
    // At the end nothing more is sent.
    v.event(Event::Key(VK_END));
    calls();
    assert!(!v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert!(calls().is_empty());
}

#[test]
fn m_mutes_and_tab_walks_the_controls_before_enter_presses_one() {
    let mut v = popover(0.4, false);
    v.event(Event::Char('m'));
    assert_eq!(calls(), ["muted true"]);
    v.event(Event::Char('M'));
    assert_eq!(calls(), ["muted false"]);
    // Nothing has the focus: Enter does nothing.
    assert!(!v.event(Event::Key(VK_RETURN)).close);
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Track));
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Mute));
    v.event(Event::Key(VK_SPACE));
    assert_eq!(calls(), ["muted true"]);
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Settings));
    assert!(v.event(Event::Key(VK_RETURN)).close);
    assert_eq!(calls(), ["settings"]);
    v.event(Event::Key(VK_TAB));
    assert_eq!(v.focus, Some(Target::Track), "round");
}

#[test]
fn hover_marks_a_control_and_leaving_clears_it() {
    let mut v = popover(0.4, false);
    let (x, y) = screen(&v, v.layout.mute);
    assert!(v.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(v.hover, Some(Target::Mute));
    assert!(
        !v.event(Event::MouseMove { x, y }).redraw,
        "the same control again"
    );
    assert!(
        v.event(Event::MouseMove {
            x: v.glass.left + 1,
            y: v.glass.top + 1
        })
        .redraw
    );
    assert_eq!(v.hover, None);
}

#[test]
fn a_change_outside_is_read_and_drawn() {
    let mut v = popover(0.4, false);
    assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
    system(0.8, true, &[("Speakers", true), ("Headphones", false)]);
    let size = (v.layout.w, v.layout.h);
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!((v.state.percent(), v.state.muted), (80, true));
    assert_eq!(
        (v.layout.w, v.layout.h),
        size,
        "the same devices: the same size"
    );
}

#[test]
fn a_drag_ignores_the_echo_of_its_own_changes() {
    let mut v = popover(0.4, false);
    let (x, y) = at_track(&v, 75);
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    system(0.2, false, &[("Speakers", true)]);
    assert_eq!(v.external_changed(), Reply::IDLE);
    assert_eq!(v.state.percent(), 75);
}

#[test]
fn a_device_that_comes_or_goes_changes_the_size() {
    let mut v = popover(0.4, false);
    let before = v.layout.h;
    system(
        0.4,
        false,
        &[
            ("Speakers", true),
            ("Headphones", false),
            ("A much longer USB headset name", false),
        ],
    );
    let r = v.external_changed();
    assert!(r.redraw);
    assert_eq!(v.layout.devices.len(), 3);
    assert_eq!(v.layout.h, before + style::ROW_H);
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h),
        "placed again at the new size"
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
}

#[test]
fn the_last_output_device_going_away_closes_the_popover() {
    let mut v = popover(0.4, false);
    SYSTEM.with(|s| *s.borrow_mut() = State::default());
    assert!(v.external_changed().close);
}

#[test]
fn only_the_first_devices_are_shown() {
    let names: Vec<String> = (0..12).map(|i| format!("Device {i}")).collect();
    let devices: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), false)).collect();
    system(0.4, false, &devices);
    let anchor = Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    });
    let v = Volume::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            set_volume,
            set_muted,
            open_settings,
        },
        fixed_measure,
    );
    assert_eq!(v.state.devices.len(), MAX_DEVICES);
    assert_eq!(v.layout.devices.len(), MAX_DEVICES);
}
