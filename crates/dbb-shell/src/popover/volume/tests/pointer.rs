use super::super::devices::RowKind;
use super::*;
use crate::popover::pin::Pin;

fn list_row(v: &Volume, id: &str) -> usize {
    v.view
        .list
        .iter()
        .position(|r| r.entry.as_ref().is_some_and(|e| e.id == id))
        .unwrap_or_else(|| panic!("{id} is not in {:?}", listed_ids(v)))
}

fn list_kind(v: &Volume, kind: RowKind) -> usize {
    v.view.list.iter().position(|r| r.kind == kind).unwrap()
}

fn expanded() -> Volume {
    let mut v = popover(0.4, false);
    click(&mut v, Target::Current);
    assert!(v.view.expanded);
    calls();
    v
}

#[test]
fn it_opens_folded_under_its_anchor_and_shows_the_state() {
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
    assert!(
        !v.view.expanded && v.view.list.is_empty(),
        "always folded at the start"
    );
    assert_eq!(
        v.view.current.as_ref().map(|e| e.id.as_str()),
        Some("id-Speakers")
    );
    assert_eq!(app_names(&v), ["Spotify", "Discord", "System sounds"]);
    assert!(calls().is_empty(), "opening changes nothing");
}

#[test]
fn a_press_on_the_track_sets_the_volume_and_a_drag_follows() {
    let mut v = popover(0.4, false);
    let (x, y) = at_track(&v, 75);
    let r = press(&mut v, x, y);
    assert!(r.redraw && !r.close);
    assert_eq!(calls(), ["volume 0.75"]);
    assert_eq!(v.focus, Some(Target::Track));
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
    release(&mut v, x, y);
    assert!(v.dragging.is_none());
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
    assert!(calls().is_empty() && v.dragging.is_none());
}

#[test]
fn raising_the_volume_of_a_muted_device_unmutes_it_in_the_popover_too() {
    let mut v = popover(0.4, true);
    let (x, y) = at_track(&v, 40);
    assert!(press(&mut v, x, y).redraw);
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
    let (x, y) = at(&v, Target::Mute);
    press(&mut v, x, y);
    assert!(calls().is_empty(), "the click is the release");
    assert!(release(&mut v, x, y).redraw);
    assert_eq!(calls(), ["muted true"]);
    assert!(v.state.muted);
    click(&mut v, Target::Mute);
    assert_eq!(calls(), ["muted false"]);
    // Pressed on the button, released elsewhere: no click.
    press(&mut v, x, y);
    let (gx, gy) = (v.glass.left, v.glass.top);
    release(&mut v, gx, gy);
    assert!(calls().is_empty());
}

#[test]
fn the_links_open_their_pages_and_close() {
    let mut v = popover(0.4, false);
    assert!(click(&mut v, Target::Settings).close);
    assert_eq!(calls(), ["settings"]);
    assert_eq!(hooks::SOUND_SETTINGS, "ms-settings:sound");
    assert!(click(&mut v, Target::Mixer).close);
    assert_eq!(calls(), ["mixer"]);
    assert_eq!(hooks::VOLUME_MIXER, "ms-settings:apps-volume");
}

#[test]
fn a_press_never_stays_drawn_after_any_button_up_and_a_lost_capture_ends_a_drag() {
    let mut v = popover(0.4, false);
    let (x, y) = at(&v, Target::Settings);
    press(&mut v, x, y);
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
    press(&mut v, tx, ty);
    assert!(v.dragging.is_some());
    calls();
    assert!(v.event(Event::CaptureLost).redraw);
    assert!(v.dragging.is_none() && v.pressed.is_none());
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
fn hover_marks_a_control_and_leaving_clears_it() {
    let mut v = popover(0.4, false);
    let (x, y) = at(&v, Target::Mute);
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
fn it_is_centred_under_a_centred_anchor() {
    system(0.4, false, &DEFAULTS);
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
        hooks(),
        fixed_measure,
    );
    assert_eq!(v.glass.left + v.glass.right, item.left + item.right);
}

#[test]
fn a_click_on_the_pin_pins_and_the_wheel_and_the_slider_still_work_while_pinned() {
    let v = popover(0.5, false);
    let (pin_at, mute_at) = (screen(&v, v.layout.pin), at(&v, Target::Mute));
    let mut p = Pin::new(v, false);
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
fn the_current_row_opens_and_folds_the_list_of_the_other_outputs() {
    let mut v = popover(0.4, false);
    let before = v.layout.h;
    assert!(click(&mut v, Target::Current).redraw);
    assert!(v.view.expanded);
    assert_eq!(
        listed_ids(&v),
        ["id-Headset", "id-Monitor"],
        "headset first, the display after"
    );
    assert_eq!(v.layout.h, before + 2 * style::ROW_H);
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h),
        "placed again at the new size"
    );
    assert!(click(&mut v, Target::Current).redraw);
    assert!(v.view.list.is_empty());
    assert_eq!(v.layout.h, before);
    assert!(calls().is_empty(), "opening a list changes nothing");
}

#[test]
fn a_click_on_an_output_switches_at_once_and_folds_the_list() {
    let mut v = expanded();
    let row = list_row(&v, "id-Headset");
    let r = click(&mut v, Target::List(row));
    assert!(r.redraw && !r.close, "the popover stays");
    assert_eq!(calls(), ["default id-Headset"]);
    assert_eq!(
        v.view.current.as_ref().map(|e| e.id.as_str()),
        Some("id-Headset"),
        "shown at once"
    );
    assert!(!v.view.expanded);
    assert!(v.optimistic.is_some());
    // Discord is on the headset now: no tag, and the speakers' apps are tagged.
    let tags: Vec<_> = v
        .view
        .apps
        .iter()
        .flatten()
        .map(|r| r.on.as_deref())
        .collect();
    assert_eq!(tags.iter().filter(|t| t.is_some()).count(), 1);
    let spotify = &v.view.apps.as_ref().unwrap()[app_row(&v, "spotify")];
    assert_eq!(spotify.on.as_deref(), Some("on Speakers"));
}

#[test]
fn a_click_on_the_system_default_asks_for_nothing() {
    let mut v = expanded();
    // The state moved to the headset behind the list's back; the list still offers the speakers.
    edit_system(|s| {
        s.devices[0].is_default = false;
        s.devices[1].is_default = true;
    });
    v.state.devices[0].is_default = false;
    v.state.devices[1].is_default = true;
    let row = list_row(&v, "id-Headset");
    click(&mut v, Target::List(row));
    assert!(
        calls().is_empty(),
        "the default already: no call to wait for"
    );
    assert!(v.optimistic.is_none());
}

#[test]
fn a_read_only_list_has_no_click_no_plate_and_still_hides() {
    system(0.4, false, &DEFAULTS);
    edit_system(|s| s.can_switch = false);
    let mut v = open();
    click(&mut v, Target::Current);
    assert_eq!(v.view.list[0].kind, RowKind::Note);
    let row = list_row(&v, "id-Headset");
    hover(&mut v, Target::List(row));
    assert_eq!(
        v.hover,
        Some(Target::List(row)),
        "the pointer is on the row: its button shows"
    );
    assert_eq!(v.plated(), None, "no plate");
    let r = click(&mut v, Target::List(row));
    assert!(!r.close);
    assert!(calls().is_empty());
    assert!(v.optimistic.is_none());
    // The kill switch of the settings does the same with the interface there.
    system(0.4, false, &DEFAULTS);
    PREFS.with(|p| p.borrow_mut().switch = false);
    let mut v = open();
    click(&mut v, Target::Current);
    let row = list_row(&v, "id-Headset");
    click(&mut v, Target::List(row));
    assert!(calls().is_empty());
    // Hiding is ours: it works.
    click(&mut v, Target::ListButton(row));
    assert_eq!(calls(), ["hide id-Headset"]);
}

#[test]
fn the_hide_button_hides_and_hidden_n_shows_the_hidden_ones_to_bring_back() {
    let mut v = expanded();
    let row = list_row(&v, "id-Monitor");
    click(&mut v, Target::ListButton(row));
    assert_eq!(calls(), ["hide id-Monitor"]);
    assert_eq!(listed_ids(&v), ["id-Headset"]);
    assert_eq!(v.prefs.hidden, ["id-Monitor"]);
    let toggle = list_kind(&v, RowKind::HiddenToggle);
    assert_eq!(v.view.list[toggle].text, "Hidden (1)");
    click(&mut v, Target::List(toggle));
    assert!(v.reveal);
    assert_eq!(listed_ids(&v), ["id-Headset", "id-Monitor"]);
    let shown = list_row(&v, "id-Monitor");
    assert_eq!(v.view.list[shown].kind, RowKind::HiddenDevice);
    click(&mut v, Target::ListButton(shown));
    assert_eq!(calls(), ["show id-Monitor"]);
    assert!(v.prefs.hidden.is_empty());
    assert!(!v.reveal, "nothing hidden any more: nothing to show");
    assert!(list_kind_none(&v, RowKind::HiddenToggle));
}

fn list_kind_none(v: &Volume, kind: RowKind) -> bool {
    v.view.list.iter().all(|r| r.kind != kind)
}

#[test]
fn hiding_the_last_other_output_leaves_a_list_with_only_the_hidden_row() {
    system(0.4, false, &DEFAULTS[..2]);
    let mut v = open();
    click(&mut v, Target::Current);
    let row = list_row(&v, "id-Headset");
    click(&mut v, Target::ListButton(row));
    assert_eq!(v.view.list.len(), 1);
    assert_eq!(v.view.list[0].kind, RowKind::HiddenToggle);
    assert!(v.view.expanded && v.layout.expandable);
}

#[test]
fn the_current_row_of_a_lone_output_opens_nothing() {
    system(0.4, false, &DEFAULTS[..1]);
    let mut v = open();
    assert!(!v.layout.expandable && !v.view.expandable);
    let (x, y) = screen(&v, v.layout.current);
    assert_eq!(v.target_at(x, y), None);
    assert!(!click(&mut v, Target::Current).redraw);
}

#[test]
fn the_failure_row_and_more_open_the_sound_settings() {
    let mut v = popover(0.4, false);
    v.failed = Some("id-Headset".into());
    v.rebuild();
    let m = list_kind(&v, RowKind::Message);
    assert!(click(&mut v, Target::List(m)).close);
    assert_eq!(calls(), ["settings"]);
}
