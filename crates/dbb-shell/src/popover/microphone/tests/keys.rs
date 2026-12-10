//! The keys: the focus ring, the slider keys, `M`, `H` and `I`.

use super::*;
use crate::popover::{VK_END, VK_HOME, VK_LEFT, VK_RIGHT};

fn key(m: &mut Microphone, vk: u32) -> Reply {
    m.event(Event::Key(vk))
}

fn ch(m: &mut Microphone, c: char) -> Reply {
    m.event(Event::Char(c))
}

#[test]
fn tab_walks_the_ring_in_order_and_round() {
    let mut m = popover(0.8, false);
    let ring = m.layout.ring();
    let mut seen = Vec::new();
    for _ in 0..ring.len() {
        key(&mut m, VK_TAB);
        seen.push(m.focus.unwrap());
    }
    assert_eq!(seen, ring);
    key(&mut m, VK_TAB);
    assert_eq!(m.focus, Some(Target::Track), "round");
}

#[test]
fn m_toggles_the_mute_wherever_the_focus_is() {
    let mut m = popover(0.8, false);
    tab_to(&mut m, Target::User(0));
    ch(&mut m, 'm');
    assert_eq!(calls(), ["muted true"]);
    ch(&mut m, 'M');
    assert_eq!(calls(), ["muted false"]);
}

#[test]
fn i_ignores_the_focused_app_and_restores_an_ignored_one() {
    system(0.8, false, &DEFAULTS);
    users(vec![user("discord", false), user("nvcontainer", true)]);
    let mut m = open();
    ch(&mut m, 'i');
    assert!(calls().is_empty(), "no app has the focus");
    tab_to(&mut m, Target::User(0));
    ch(&mut m, 'i');
    assert_eq!(calls(), [r"ignore c:\apps\discord.exe"]);
    tab_to(&mut m, Target::User(1));
    ch(&mut m, 'I');
    assert_eq!(calls(), [r"restore c:\apps\nvcontainer.exe"]);
}

#[test]
fn enter_and_space_on_an_app_do_what_its_button_does() {
    let mut m = popover(0.8, false);
    tab_to(&mut m, Target::User(1));
    key(&mut m, VK_RETURN);
    assert_eq!(calls(), [r"ignore c:\apps\obs.exe"]);
    key(&mut m, VK_SPACE);
    assert_eq!(calls(), [r"ignore c:\apps\obs.exe"]);
}

#[test]
fn enter_on_the_other_controls_presses_them() {
    let mut m = popover(0.8, false);
    tab_to(&mut m, Target::Mute);
    key(&mut m, VK_RETURN);
    assert_eq!(calls(), ["muted true"]);
    tab_to(&mut m, Target::Current);
    key(&mut m, VK_RETURN);
    assert!(m.view.expanded);
    tab_to(&mut m, Target::Sound);
    let r = key(&mut m, VK_RETURN);
    assert!(r.close);
    assert_eq!(calls(), ["sound"]);
}

#[test]
fn enter_on_an_app_without_an_image_name_does_nothing() {
    system(0.8, false, &DEFAULTS);
    users(vec![MicUser {
        image: None,
        ..user("pid-only", false)
    }]);
    let mut m = open();
    tab_to(&mut m, Target::User(0));
    key(&mut m, VK_RETURN);
    ch(&mut m, 'i');
    assert!(calls().is_empty());
}

#[test]
fn up_and_down_move_within_the_inputs_and_within_the_apps() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    tab_to(&mut m, Target::Current);
    key(&mut m, VK_DOWN);
    assert_eq!(m.focus, Some(Target::List(0)));
    key(&mut m, VK_DOWN);
    key(&mut m, VK_DOWN);
    assert_eq!(m.focus, Some(Target::List(1)), "the end of the group stays");
    key(&mut m, VK_UP);
    key(&mut m, VK_UP);
    key(&mut m, VK_UP);
    assert_eq!(m.focus, Some(Target::Current));
    tab_to(&mut m, Target::User(0));
    key(&mut m, VK_DOWN);
    assert_eq!(m.focus, Some(Target::User(1)));
    key(&mut m, VK_DOWN);
    assert_eq!(m.focus, Some(Target::User(1)));
    key(&mut m, VK_UP);
    assert_eq!(m.focus, Some(Target::User(0)));
}

#[test]
fn h_hides_the_focused_input_and_does_nothing_elsewhere() {
    let mut m = popover(0.8, false);
    click(&mut m, Target::Current);
    ch(&mut m, 'h');
    assert!(calls().is_empty());
    let row = m
        .view
        .list
        .iter()
        .position(|r| r.entry.as_ref().is_some_and(|e| e.id == "id-Webcam"))
        .unwrap();
    tab_to(&mut m, Target::List(row));
    ch(&mut m, 'H');
    assert_eq!(calls(), ["hide id-Webcam"]);
}

#[test]
fn the_slider_keys_set_the_level_with_the_slider_or_the_mute_focused() {
    let mut m = popover(0.5, false);
    key(&mut m, VK_RIGHT);
    assert_eq!(calls(), ["volume 0.52"]);
    tab_to(&mut m, Target::Track);
    key(&mut m, VK_LEFT);
    assert_eq!(calls(), ["volume 0.50"]);
    key(&mut m, VK_END);
    assert_eq!(calls(), ["volume 1.00"]);
    key(&mut m, VK_HOME);
    assert_eq!(calls(), ["volume 0.00"]);
    // With another control focused the level is left alone.
    tab_to(&mut m, Target::Sound);
    key(&mut m, VK_RIGHT);
    assert!(calls().is_empty());
}

#[test]
fn escape_closes() {
    let mut m = popover(0.8, false);
    assert!(key(&mut m, VK_ESCAPE).close);
}
