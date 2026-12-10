//! The popover follows the service: new apps, a changed level or mute, an input that goes, the item that goes off.

use super::*;

#[test]
fn a_new_app_makes_a_row_and_the_popover_taller() {
    let mut m = popover(0.8, false);
    let before = m.layout.h;
    users(vec![
        user("discord", false),
        user("obs", false),
        user("zoom", false),
    ]);
    let r = m.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(user_groups(&m), ["discord", "obs", "zoom"]);
    assert_eq!(m.layout.h - before, px(style::ROW_H, 96));
    assert_eq!(m.layout.users.len(), 3);
}

#[test]
fn the_last_app_leaving_shows_the_line_that_says_none() {
    let mut m = popover(0.8, false);
    users(Vec::new());
    m.external_changed();
    assert!(m.view.users.is_empty());
    assert!(m.layout.empty.is_some());
}

#[test]
fn an_app_that_is_ignored_goes_last_and_dimmed_after_the_services_answer() {
    let mut m = popover(0.8, false);
    users(vec![user("obs", false), user("discord", true)]);
    let r = m.external_changed();
    assert!(r.redraw);
    assert_eq!(user_groups(&m), ["obs", "discord"]);
    assert!(m.view.users[1].ignored);
}

#[test]
fn the_focus_stays_with_its_app_when_the_rows_move() {
    let mut m = popover(0.8, false);
    tab_to(&mut m, Target::User(0));
    assert_eq!(m.focused_user().as_deref(), Some("discord"));
    // Discord is ignored: it moves to the end, and the focus goes with it.
    users(vec![user("obs", false), user("discord", true)]);
    m.external_changed();
    assert_eq!(m.focus, Some(Target::User(1)));
    // It leaves for good: the focus goes (there is no row to hold it).
    users(vec![user("obs", false)]);
    m.external_changed();
    assert_eq!(m.focus, None);
}

#[test]
fn a_change_of_level_or_mute_from_outside_is_shown() {
    let mut m = popover(0.8, false);
    edit_system(|s| {
        s.volume = 0.3;
        s.muted = true;
    });
    let r = m.external_changed();
    assert!(r.redraw);
    assert_eq!((m.state.percent(), m.state.muted), (30, true));
    // The same state again changes nothing.
    assert!(!m.external_changed().redraw);
}

#[test]
fn the_level_is_left_alone_while_the_slider_is_held() {
    let mut m = popover(0.8, false);
    let (x, y) = at_track(&m, 40);
    press(&mut m, x, y);
    edit_system(|s| s.volume = 0.9);
    assert!(!m.external_changed().redraw);
    assert_eq!(m.state.percent(), 40);
    release(&mut m, x, y);
    assert!(m.external_changed().redraw);
    assert_eq!(m.state.percent(), 90);
}

#[test]
fn the_popover_closes_when_no_input_is_left() {
    let mut m = popover(0.8, false);
    edit_system(|s| *s = MicState::default());
    assert!(m.external_changed().close);
}

#[test]
fn an_input_that_is_unplugged_leaves_the_list_and_the_focus_moves_to_the_current_row() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    let row = m
        .view
        .list
        .iter()
        .position(|r| r.entry.as_ref().is_some_and(|e| e.id == "id-Broadcast"))
        .unwrap();
    tab_to(&mut m, Target::List(row));
    edit_system(|s| s.devices.retain(|d| d.id != "id-Broadcast"));
    m.external_changed();
    assert_eq!(listed_ids(&m), ["id-Webcam"]);
    assert_eq!(m.focus, Some(Target::Current));
}

#[test]
fn the_default_input_changing_from_outside_changes_the_current_row() {
    let mut m = popover(0.8, false);
    edit_system(|s| {
        for d in &mut s.devices {
            d.is_default = d.id == "id-Webcam";
        }
    });
    assert!(m.external_changed().redraw);
    assert_eq!(m.view.current.as_ref().unwrap().id, "id-Webcam");
}
