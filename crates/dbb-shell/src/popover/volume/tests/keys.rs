use super::super::devices::RowKind;
use super::*;

fn tap(v: &mut Volume, vk: u32) -> Reply {
    v.event(Event::Key(vk))
}

fn char_key(v: &mut Volume, c: char) -> Reply {
    v.event(Event::Char(c))
}

fn app_index(v: &Volume, group: &str) -> usize {
    v.view
        .apps
        .iter()
        .flatten()
        .position(|r| r.key.group == group)
        .unwrap()
}

#[test]
fn the_keys_set_the_volume_and_escape_closes() {
    let mut v = popover(0.4, false);
    assert!(tap(&mut v, VK_RIGHT).redraw);
    assert_eq!(calls(), ["volume 0.42"]);
    tap(&mut v, VK_PRIOR);
    assert_eq!(calls(), ["volume 0.52"]);
    tap(&mut v, VK_END);
    assert_eq!(calls(), ["volume 1.00"]);
    assert!(!tap(&mut v, VK_END).redraw, "already at 100");
    assert!(calls().is_empty());
    tap(&mut v, VK_HOME);
    assert_eq!(calls(), ["volume 0.00"]);
    tap(&mut v, VK_UP);
    assert_eq!(
        calls(),
        ["volume 0.02"],
        "up and down move the master while no list has the focus"
    );
    assert!(tap(&mut v, VK_ESCAPE).close);
    let r = tap(&mut v, 0x41);
    assert!(!r.close && !r.redraw);
}

#[test]
fn the_wheel_over_the_popover_moves_the_slider_by_notches() {
    let mut v = popover(0.4, false);
    let (x, y) = at(&v, Target::Settings);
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
    tap(&mut v, VK_END);
    calls();
    assert!(!v.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert!(calls().is_empty());
}

#[test]
fn m_mutes_and_tab_walks_the_ring_before_enter_presses_one() {
    let mut v = popover(0.4, false);
    char_key(&mut v, 'm');
    assert_eq!(calls(), ["muted true"]);
    char_key(&mut v, 'M');
    assert_eq!(calls(), ["muted false"]);
    // Nothing has the focus: Enter does nothing.
    assert!(!tap(&mut v, VK_RETURN).close);
    assert!(calls().is_empty());
    let mut walked = Vec::new();
    for _ in 0..v.layout.ring().len() {
        tap(&mut v, VK_TAB);
        walked.push(v.focus.unwrap());
    }
    assert_eq!(walked, v.layout.ring());
    assert_eq!(
        walked[..3],
        [Target::Track, Target::Mute, Target::Current],
        "slider, mute, the current output"
    );
    assert_eq!(walked.last(), Some(&Target::Settings));
    tap(&mut v, VK_TAB);
    assert_eq!(v.focus, Some(Target::Track), "round");
    tap(&mut v, VK_TAB);
    tap(&mut v, VK_SPACE);
    assert_eq!(calls(), ["muted true"]);
    tab_to(&mut v, Target::Mixer);
    assert!(tap(&mut v, VK_RETURN).close);
    assert_eq!(calls(), ["mixer"]);
    tab_to(&mut v, Target::Settings);
    assert!(tap(&mut v, VK_RETURN).close);
    assert_eq!(calls(), ["settings"]);
}

#[test]
fn enter_opens_the_list_down_moves_in_it_and_enter_switches() {
    let mut v = popover(0.4, false);
    tab_to(&mut v, Target::Current);
    assert!(tap(&mut v, VK_RETURN).redraw);
    assert!(v.view.expanded);
    tap(&mut v, VK_DOWN);
    assert_eq!(v.focus, Some(Target::List(0)));
    tap(&mut v, VK_DOWN);
    assert_eq!(v.focus, Some(Target::List(1)));
    assert!(!tap(&mut v, VK_DOWN).redraw, "the end of the list");
    tap(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::List(0)));
    assert!(calls().is_empty(), "moving the focus changes no volume");
    tap(&mut v, VK_RETURN);
    assert_eq!(calls(), ["default id-Headset"]);
    assert!(!v.view.expanded);
    assert_eq!(
        v.focus,
        Some(Target::Current),
        "the row it was on is gone: the focus goes to the current output"
    );
}

#[test]
fn the_left_and_right_keys_leave_the_volume_alone_while_a_row_has_the_focus() {
    let mut v = popover(0.4, false);
    tab_to(&mut v, Target::Settings);
    assert!(!tap(&mut v, VK_RIGHT).redraw);
    assert!(!tap(&mut v, VK_HOME).redraw);
    assert!(calls().is_empty());
    tab_to(&mut v, Target::Track);
    tap(&mut v, VK_RIGHT);
    assert_eq!(calls(), ["volume 0.42"]);
}

#[test]
fn the_slider_keys_act_on_the_focused_app_and_up_down_move_between_apps() {
    let mut v = popover(0.4, false);
    let spotify = app_index(&v, "spotify");
    tab_to(&mut v, Target::AppTrack(spotify));
    tap(&mut v, VK_RIGHT);
    assert_eq!(calls(), ["app spotify@id-Speakers volume 0.72"]);
    tap(&mut v, VK_NEXT);
    assert_eq!(calls(), ["app spotify@id-Speakers volume 0.62"]);
    tap(&mut v, VK_HOME);
    assert_eq!(calls(), ["app spotify@id-Speakers volume 0.00"]);
    tap(&mut v, VK_END);
    assert_eq!(calls(), ["app spotify@id-Speakers volume 1.00"]);
    assert_eq!(v.state.percent(), 40, "the master did not move");
    tap(&mut v, VK_DOWN);
    assert_eq!(v.focus, Some(Target::AppTrack(spotify + 1)));
    assert!(calls().is_empty(), "down moved the focus, not the level");
    tap(&mut v, VK_UP);
    assert_eq!(v.focus, Some(Target::AppTrack(spotify)));
    // Enter on a slider does nothing.
    assert!(!tap(&mut v, VK_RETURN).redraw);
}

#[test]
fn m_mutes_the_focused_app_else_the_master() {
    let mut v = popover(0.4, false);
    let discord = app_index(&v, "discord");
    tab_to(&mut v, Target::AppTrack(discord));
    char_key(&mut v, 'm');
    assert_eq!(calls(), ["app discord@id-Headset muted true"]);
    char_key(&mut v, 'M');
    assert_eq!(calls(), ["app discord@id-Headset muted false"]);
    assert!(!v.state.muted);
    tab_to(&mut v, Target::Track);
    char_key(&mut v, 'm');
    assert_eq!(calls(), ["muted true"]);
}

#[test]
fn h_hides_the_focused_output_and_shows_a_hidden_one_again() {
    let mut v = popover(0.4, false);
    char_key(&mut v, 'h');
    assert!(calls().is_empty(), "nothing focused");
    tab_to(&mut v, Target::Current);
    tap(&mut v, VK_RETURN);
    tab_to(&mut v, Target::List(1));
    assert_eq!(
        v.view.list[1].entry.as_ref().map(|e| e.id.as_str()),
        Some("id-Monitor")
    );
    assert!(char_key(&mut v, 'H').redraw);
    assert_eq!(calls(), ["hide id-Monitor"]);
    assert_eq!(listed_ids(&v), ["id-Headset"]);
    // The row the focus was on is now the "Hidden (1)" row: H does nothing there.
    assert_eq!(v.view.list[1].kind, RowKind::HiddenToggle);
    assert!(!char_key(&mut v, 'h').redraw);
    tap(&mut v, VK_RETURN);
    assert!(v.reveal);
    tap(&mut v, VK_DOWN);
    assert!(v.view.list[2].entry.is_some());
    char_key(&mut v, 'h');
    assert_eq!(calls(), ["show id-Monitor"]);
    // The master's own focus: H hides nothing.
    tab_to(&mut v, Target::Track);
    assert!(!char_key(&mut v, 'h').redraw);
}

#[test]
fn enter_on_the_failure_row_and_on_more_opens_the_sound_settings() {
    let mut v = popover(0.4, false);
    v.failed = Some("id-Headset".into());
    v.rebuild();
    tab_to(&mut v, Target::List(0));
    assert!(tap(&mut v, VK_RETURN).close);
    assert_eq!(calls(), ["settings"]);
}

#[test]
fn the_dimmed_note_is_not_on_the_ring_and_a_read_only_row_does_not_answer_enter() {
    system(0.4, false, &DEFAULTS);
    edit_system(|s| s.can_switch = false);
    let mut v = open();
    click(&mut v, Target::Current);
    assert_eq!(v.view.list[0].kind, RowKind::Note);
    assert!(!v.layout.ring().contains(&Target::List(0)));
    tab_to(&mut v, Target::List(1));
    assert!(!tap(&mut v, VK_RETURN).redraw);
    assert!(calls().is_empty());
}
