use super::*;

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
