use super::*;

#[test]
fn the_icon_mutes_the_app_and_a_second_click_unmutes() {
    let mut v = popover(0.4, false);
    let i = app_row(&v, "spotify");
    assert!(click(&mut v, Target::AppMute(i)).redraw);
    assert_eq!(calls(), ["app spotify@id-Speakers muted true"]);
    assert!(v.view.apps.as_ref().unwrap()[i].muted);
    assert!(
        v.mixer.iter().any(|r| r.key.group == "spotify" && r.muted),
        "both copies"
    );
    click(&mut v, Target::AppMute(i));
    assert_eq!(calls(), ["app spotify@id-Speakers muted false"]);
    assert!(!v.state.muted, "the master did not move");
}

#[test]
fn a_press_on_an_app_track_sets_that_app_and_a_drag_follows_it() {
    let mut v = popover(0.4, false);
    let i = app_row(&v, "discord");
    let (x, y) = at_app_track(&v, i, 50);
    assert!(press(&mut v, x, y).redraw);
    assert_eq!(calls(), ["app discord@id-Headset volume 0.50"]);
    assert_eq!(v.focus, Some(Target::AppTrack(i)));
    assert!(matches!(&v.dragging, Some(Drag::App(k)) if k.group == "discord"));
    v.event(Event::MouseMove {
        x: v.glass.right + 300,
        y: v.glass.bottom + 50,
    });
    assert_eq!(calls(), ["app discord@id-Headset volume 1.00"]);
    v.event(Event::MouseMove {
        x: v.glass.right + 301,
        y: v.glass.bottom + 50,
    });
    assert!(calls().is_empty(), "the same percent is not sent again");
    release(&mut v, x, y);
    assert!(v.dragging.is_none());
    assert_eq!(v.state.percent(), 40, "the master did not move");
    assert_eq!(v.view.apps.as_ref().unwrap()[i].percent(), 100);
}

#[test]
fn raising_a_muted_app_unmutes_it() {
    let mut v = popover(0.4, false);
    let i = app_row(&v, "spotify");
    click(&mut v, Target::AppMute(i));
    calls();
    let (x, y) = at_app_track(&v, i, 70);
    press(&mut v, x, y);
    assert_eq!(
        calls(),
        ["app spotify@id-Speakers volume 0.70"],
        "the same level carries the unmute"
    );
    assert!(!v.view.apps.as_ref().unwrap()[i].muted);
}

#[test]
fn the_wheel_steps_the_app_under_it_and_the_master_elsewhere() {
    let mut v = popover(0.4, false);
    let spotify = app_row(&v, "spotify");
    let row = v.layout.apps[spotify].row;
    let (x, y) = (v.glass.left + row.x + row.w / 2, v.glass.top + row.y + 4);
    assert!(v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert_eq!(calls(), ["app spotify@id-Speakers volume 0.72"]);
    v.event(Event::Wheel { x, y, delta: -240 });
    assert_eq!(calls(), ["app spotify@id-Speakers volume 0.68"]);
    // A precision wheel: nothing until the deltas add up to a notch.
    assert!(!v.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert!(v.event(Event::Wheel { x, y, delta: 60 }).redraw);
    assert_eq!(calls(), ["app spotify@id-Speakers volume 0.70"]);
    // Another row starts its own count.
    let discord = app_row(&v, "discord");
    let drow = v.layout.apps[discord].row;
    let (dx, dy) = (v.glass.left + drow.x + 20, v.glass.top + drow.y + 4);
    v.event(Event::Wheel { x, y, delta: 60 });
    v.event(Event::Wheel {
        x: dx,
        y: dy,
        delta: 60,
    });
    assert!(calls().is_empty(), "half a notch on each: neither moves");
    // The master: over the settings row and the header.
    let (mx, my) = at(&v, Target::Settings);
    assert!(
        v.event(Event::Wheel {
            x: mx,
            y: my,
            delta: 120
        })
        .redraw
    );
    assert_eq!(calls(), ["volume 0.42"]);
    assert_eq!(v.state.percent(), 42);
}

#[test]
fn the_wheel_does_not_move_a_row_that_ended() {
    let mut v = popover(0.4, false);
    let i = app_row(&v, "spotify");
    // The pointer is in the section when the app ends: the row stays, gone.
    hover(&mut v, Target::AppMute(i));
    mixer(vec![
        row("discord", "Headset", 0.9, true),
        row("system", "Speakers", 0.4, false),
    ]);
    v.external_changed();
    assert!(v.view.apps.as_ref().unwrap()[i].gone);
    let r = v.layout.apps[i].row;
    let (x, y) = (v.glass.left + r.x + 20, v.glass.top + r.y + 4);
    assert!(!v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert!(!click(&mut v, Target::AppMute(i)).redraw);
    let (tx, ty) = at_app_track(&v, i, 30);
    press(&mut v, tx, ty);
    assert!(calls().is_empty() && v.dragging.is_none());
}
