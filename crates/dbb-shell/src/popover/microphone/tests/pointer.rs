//! The mouse: the mute button, the level slider, the ignore and restore buttons, the list of inputs and the links.

use super::*;

#[test]
fn the_popover_shows_the_service_state_and_asks_for_the_level_while_it_is_open() {
    let mut m = popover(0.8, false);
    assert_eq!(m.state.percent(), 80);
    assert_eq!(user_groups(&m), ["discord", "obs"]);
    assert!(
        calls().is_empty(),
        "a popover that is only made asks for nothing"
    );
    m.opened();
    assert_eq!(calls(), ["level true"]);
    m.visibility(false);
    m.visibility(true);
    assert_eq!(calls(), ["level false", "level true"]);
    m.closed(CloseReason::Dismissed);
    assert_eq!(calls(), ["level false"]);
    m.closed(CloseReason::Dismissed);
    assert!(calls().is_empty(), "once");
}

#[test]
fn a_click_on_the_mute_button_mutes_and_a_second_unmutes() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Mute);
    assert_eq!(calls(), ["muted true"]);
    assert!(m.state.muted);
    click(&mut m, Target::Mute);
    assert_eq!(calls(), ["muted false"]);
}

#[test]
fn the_slider_sets_the_level_when_pressed_and_while_dragged() {
    let mut m = popover(0.8, false);
    let (x, y) = at_track(&m, 50);
    press(&mut m, x, y);
    assert_eq!(calls(), ["volume 0.50"]);
    assert!(m.dragging);
    let (x, y) = at_track(&m, 20);
    m.event(Event::MouseMove { x, y });
    assert_eq!(calls(), ["volume 0.20"]);
    // Beyond the ends is 0 and 100 %.
    m.event(Event::MouseMove {
        x: m.glass.left - 50,
        y,
    });
    assert_eq!(calls(), ["volume 0.00"]);
    release(&mut m, x, y);
    assert!(!m.dragging);
    // The same level again asks for nothing.
    let (x, y) = at_track(&m, 0);
    press(&mut m, x, y);
    assert!(calls().is_empty());
}

#[test]
fn the_level_does_not_unmute_but_the_mute_button_still_does() {
    let mut m = popover(0.8, true);
    let (x, y) = at_track(&m, 30);
    press(&mut m, x, y);
    release(&mut m, x, y);
    assert_eq!(calls(), ["volume 0.30"]);
    assert!(m.state.muted, "the mute is the button's");
}

#[test]
fn the_wheel_steps_the_level_two_percent_a_notch() {
    let mut m = popover(0.8, false);
    let (x, y) = at(&m, Target::Mute);
    m.event(Event::Wheel { x, y, delta: 120 });
    assert_eq!(calls(), ["volume 0.82"]);
    m.event(Event::Wheel { x, y, delta: -240 });
    assert_eq!(calls(), ["volume 0.78"]);
    // A precision wheel's small steps add up to a notch.
    m.event(Event::Wheel { x, y, delta: -60 });
    assert!(calls().is_empty());
    m.event(Event::Wheel { x, y, delta: -60 });
    assert_eq!(calls(), ["volume 0.76"]);
}

#[test]
fn a_click_on_an_ignore_button_puts_the_app_on_the_list_and_a_restore_takes_it_off() {
    system(0.8, false, &DEFAULTS);
    users(vec![user("discord", false), user("nvcontainer", true)]);
    let mut m = open();
    click(&mut m, Target::UserButton(0));
    assert_eq!(calls(), [r"ignore c:\apps\discord.exe"]);
    click(&mut m, Target::UserButton(1));
    assert_eq!(calls(), [r"restore c:\apps\nvcontainer.exe"]);
}

#[test]
fn a_click_on_the_row_of_an_app_does_nothing() {
    let mut m = popover(0.8, false);
    let r = m.layout.users[0].row;
    // The row's left quarter, away from the button.
    let (x, y) = (m.glass.left + r.x + r.w / 4, m.glass.top + r.y + r.h / 2);
    assert_eq!(m.target_at(x, y), Some(Target::User(0)));
    press(&mut m, x, y);
    release(&mut m, x, y);
    assert!(calls().is_empty());
}

#[test]
fn an_ignored_app_is_dimmed_last_and_offers_the_restore_button() {
    system(0.8, false, &DEFAULTS);
    users(vec![user("discord", false), user("nvcontainer", true)]);
    let m = open();
    let rows = &m.view.users;
    assert_eq!((rows[0].ignored, rows[1].ignored), (false, true));
    assert_eq!(rows[1].tag(), Some("(ignored)"));
    assert_eq!(rows[0].tag(), None);
}

#[test]
fn the_links_open_their_pages_and_close_the_popover() {
    let mut m = popover(0.8, false);
    let r = click(&mut m, Target::Sound);
    assert!(r.close);
    assert_eq!(calls(), ["sound"]);
    let r = click(&mut m, Target::Privacy);
    assert!(r.close);
    assert_eq!(calls(), ["privacy"]);
}

fn row_of(m: &Microphone, id: &str) -> usize {
    m.view
        .list
        .iter()
        .position(|r| r.entry.as_ref().is_some_and(|e| e.id == id))
        .unwrap()
}

#[test]
fn the_current_input_opens_and_folds_the_list_and_a_click_on_an_input_switches_to_it() {
    let mut m = popover(0.8, false);
    assert!(listed_ids(&m).is_empty(), "made folded");
    click(&mut m, Target::Current);
    assert!(m.view.expanded);
    assert_eq!(listed_ids(&m).len(), 2);
    assert_eq!(m.view.current.as_ref().unwrap().id, "id-Headset");
    let row = row_of(&m, "id-Webcam");
    click(&mut m, Target::List(row));
    assert_eq!(calls(), ["default id-Webcam"]);
    // The clicked input is the current one at once and the list folds.
    assert_eq!(m.view.current.as_ref().unwrap().id, "id-Webcam");
    assert!(!m.view.expanded);
}

#[test]
fn a_switch_that_failed_puts_the_old_input_back_with_a_message() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    let row = row_of(&m, "id-Webcam");
    click(&mut m, Target::List(row));
    calls();
    edit_system(|s| {
        s.switch = SwitchStatus::Failed {
            id: "id-Webcam".into(),
            hr: -1,
        }
    });
    let r = m.external_changed();
    assert!(r.redraw);
    assert_eq!(m.view.current.as_ref().unwrap().id, "id-Headset");
    let at_message = m
        .view
        .list
        .iter()
        .position(|r| r.kind == RowKind::Message)
        .expect("the message row");
    assert!(m.view.list[at_message]
        .text
        .starts_with("Couldn't switch to Webcam"));
    // The message opens Sound settings.
    let r = click(&mut m, Target::List(at_message));
    assert!(r.close);
    assert_eq!(calls(), ["sound"]);
}

#[test]
fn without_the_switch_the_inputs_are_a_read_only_note() {
    system(0.8, false, &DEFAULTS);
    edit_system(|s| s.can_switch = false);
    let mut m = open();
    click(&mut m, Target::Current);
    assert_eq!(m.view.list[0].kind, RowKind::Note);
    assert!(!m.actionable(Target::List(0)));
    let device_row = m
        .view
        .list
        .iter()
        .position(|r| r.kind == RowKind::Device)
        .unwrap();
    click(&mut m, Target::List(device_row));
    assert!(calls().is_empty(), "no switch is asked for");
}

#[test]
fn the_hide_button_hides_an_input_and_the_hidden_row_shows_it_again() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    let row = row_of(&m, "id-Broadcast");
    click(&mut m, Target::ListButton(row));
    assert_eq!(calls(), ["hide id-Broadcast"]);
    assert!(!listed_ids(&m).contains(&"id-Broadcast".to_string()));
    let toggle = m
        .view
        .list
        .iter()
        .position(|r| r.kind == RowKind::HiddenToggle)
        .expect("Hidden (1)");
    assert_eq!(m.view.list[toggle].text, "Hidden (1)");
    click(&mut m, Target::List(toggle));
    let shown = m
        .view
        .list
        .iter()
        .position(|r| r.kind == RowKind::HiddenDevice)
        .unwrap();
    click(&mut m, Target::ListButton(shown));
    assert_eq!(calls(), ["show id-Broadcast"]);
    assert!(listed_ids(&m).contains(&"id-Broadcast".to_string()));
}

#[test]
fn a_press_that_leaves_its_control_is_no_click() {
    let mut m = popover(0.8, false);
    let (x, y) = at(&m, Target::Mute);
    press(&mut m, x, y);
    let (ox, oy) = at(&m, Target::Sound);
    release(&mut m, ox, oy);
    assert!(calls().is_empty());
    // A lost capture ends a drag.
    let (x, y) = at_track(&m, 40);
    press(&mut m, x, y);
    assert!(m.dragging);
    calls();
    m.event(Event::CaptureLost);
    assert!(!m.dragging && m.pressed.is_none());
}

#[test]
fn only_the_pointed_control_has_a_plate_and_the_slider_has_none() {
    let mut m = popover(0.8, false);
    hover(&mut m, Target::User(1));
    assert_eq!(m.plated(), Some(Target::User(1)));
    hover(&mut m, Target::Mute);
    assert_eq!(m.plated(), Some(Target::Mute));
    hover(&mut m, Target::Track);
    assert_eq!(m.plated(), None, "the slider has no plate");
}
