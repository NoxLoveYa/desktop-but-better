use super::*;
use crate::popover::{
    VK_DOWN, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB,
    VK_UP,
};

const VK_S: u32 = 0x53;

fn chars(m: &mut Media, c: char) -> Reply {
    m.event(Event::Char(c))
}

#[test]
fn space_plays_or_pauses_and_escape_closes() {
    let mut m = opened(96);
    assert!(key(&mut m, VK_SPACE).redraw);
    assert_eq!(acts(), [command(Command::PlayPause)]);
    assert!(key(&mut m, VK_ESCAPE).close);
    assert!(!key(&mut m, 0x41).redraw, "other keys are ignored");
    assert!(!key(&mut m, VK_S).close);
}

#[test]
fn the_arrows_seek_five_seconds_and_home_goes_to_the_start() {
    let mut m = opened(96);
    key(&mut m, VK_RIGHT);
    assert_eq!(acts(), [command(Command::Seek(65 * SEC))]);
    // The requested position is the base of the next step until the player answers.
    key(&mut m, VK_RIGHT);
    assert_eq!(acts(), [command(Command::Seek(70 * SEC))]);
    key(&mut m, VK_LEFT);
    assert_eq!(acts(), [command(Command::Seek(65 * SEC))]);
    key(&mut m, VK_HOME);
    assert_eq!(acts(), [command(Command::Seek(0))]);
    key(&mut m, VK_LEFT);
    assert_eq!(acts(), [command(Command::Seek(0))], "not below the start");
    // Playing: the position moves with the clock.
    set_clock(1000, BASE + 10 * SEC);
    let mut m = opened(96);
    key(&mut m, VK_RIGHT);
    assert_eq!(acts(), [command(Command::Seek(75 * SEC))]);
}

#[test]
fn the_seek_keys_need_a_seekable_player() {
    let mut s = session(1, Status::Playing);
    s.controls = Controls::PLAY | Controls::PAUSE | Controls::PREVIOUS | Controls::NEXT;
    show(snap(s, vec![]));
    let mut m = popover(96);
    for vk in [VK_LEFT, VK_RIGHT, VK_HOME] {
        assert!(!key(&mut m, vk).redraw);
    }
    assert!(acts().is_empty());
    // The other keys still work.
    key(&mut m, VK_PRIOR);
    assert_eq!(acts(), [command(Command::Previous)]);
}

#[test]
fn page_up_and_down_skip_tracks() {
    let mut m = opened(96);
    key(&mut m, VK_PRIOR);
    key(&mut m, VK_NEXT);
    assert_eq!(acts(), [command(Command::Previous), command(Command::Next)]);
    let mut s = session(1, Status::Playing);
    s.controls = Controls::PAUSE;
    show(snap(s, vec![]));
    let mut m = opened(96);
    assert!(!key(&mut m, VK_PRIOR).redraw && !key(&mut m, VK_NEXT).redraw);
    assert!(acts().is_empty());
}

#[test]
fn s_and_r_toggle_shuffle_and_cycle_repeat() {
    let mut m = opened(96);
    chars(&mut m, 's');
    assert_eq!(acts(), [command(Command::Shuffle(true))]);
    chars(&mut m, 'R');
    assert_eq!(acts(), [command(Command::Repeat(Repeat::List))]);
    let mut s = session(1, Status::Playing);
    (s.shuffle, s.repeat) = (Some(true), Some(Repeat::Track));
    show(snap(s, vec![]));
    m.external_changed();
    chars(&mut m, 'S');
    chars(&mut m, 'r');
    assert_eq!(
        acts(),
        [
            command(Command::Shuffle(false)),
            command(Command::Repeat(Repeat::None))
        ],
        "off again, and track repeat wraps to none"
    );
    assert!(!chars(&mut m, 'x').redraw);
}

#[test]
fn shuffle_and_repeat_are_absent_when_the_app_does_not_enable_them() {
    let mut s = session(1, Status::Playing);
    s.controls = Controls::PLAY | Controls::PAUSE | Controls::TOGGLE | Controls::NEXT;
    show(snap(s, vec![]));
    let mut m = popover(96);
    assert!(!m.present(Target::Shuffle) && !m.present(Target::Repeat));
    assert!(m.present(Target::Play));
    assert!(!chars(&mut m, 's').redraw && !chars(&mut m, 'r').redraw);
    for r in [m.layout.shuffle, m.layout.repeat] {
        click(&mut m, r);
    }
    assert!(acts().is_empty(), "no hit where they would be");
    // Tab skips them (and previous, which is disabled): play, next, open.
    let mut order = Vec::new();
    for _ in 0..3 {
        key(&mut m, VK_TAB);
        order.extend(m.focus);
    }
    assert_eq!(order, [Target::Play, Target::Next, Target::Open]);
}

#[test]
fn tab_walks_the_controls_and_shift_tab_walks_back() {
    show(snap(
        session(1, Status::Playing),
        vec![session(2, Status::Paused), session(3, Status::Paused)],
    ));
    let mut m = popover(96);
    let mut order = Vec::new();
    for _ in 0..11 {
        key(&mut m, VK_TAB);
        order.extend(m.focus);
    }
    assert_eq!(
        order,
        [
            Target::Seek,
            Target::Shuffle,
            Target::Previous,
            Target::Play,
            Target::Next,
            Target::Repeat,
            Target::Row(0),
            Target::Row(1),
            Target::Open,
            Target::Seek,
            Target::Shuffle,
        ],
        "and round"
    );
    set_shift(true);
    key(&mut m, VK_TAB);
    assert_eq!(m.focus, Some(Target::Seek));
    key(&mut m, VK_TAB);
    assert_eq!(
        m.focus,
        Some(Target::Open),
        "backwards from the first wraps"
    );
    set_shift(false);
}

#[test]
fn enter_and_space_press_the_focused_control() {
    let mut m = opened(96);
    assert!(
        !key(&mut m, VK_RETURN).redraw,
        "nothing focused: Enter does nothing"
    );
    for _ in 0..4 {
        key(&mut m, VK_TAB); // seek, shuffle, previous, play
    }
    key(&mut m, VK_TAB); // next
    key(&mut m, VK_RETURN);
    assert_eq!(acts(), [command(Command::Next)]);
    key(&mut m, VK_TAB); // repeat
    key(&mut m, VK_SPACE);
    assert_eq!(acts(), [command(Command::Repeat(Repeat::List))]);
    // On the seek bar Space still plays or pauses.
    m.focus = Some(Target::Seek);
    key(&mut m, VK_SPACE);
    assert_eq!(acts(), [command(Command::PlayPause)]);
    m.focus = Some(Target::Open);
    assert!(key(&mut m, VK_RETURN).close);
    assert!(matches!(acts().as_slice(), [Act::Open { .. }]));
}

#[test]
fn up_and_down_walk_the_other_players_and_enter_picks() {
    show(snap(
        session(1, Status::Playing),
        vec![session(2, Status::Paused), session(3, Status::Paused)],
    ));
    let mut m = popover(96);
    assert!(key(&mut m, VK_DOWN).redraw);
    assert_eq!(m.focus, Some(Target::Row(0)));
    key(&mut m, VK_DOWN);
    assert_eq!(m.focus, Some(Target::Row(1)));
    assert!(!key(&mut m, VK_DOWN).redraw, "no wrap");
    key(&mut m, VK_UP);
    assert_eq!(m.focus, Some(Target::Row(0)));
    key(&mut m, VK_UP);
    assert_eq!(m.focus, Some(Target::Row(0)));
    key(&mut m, VK_DOWN);
    let r = key(&mut m, VK_RETURN);
    assert!(!r.close, "picking keeps the popover open");
    assert_eq!(acts(), [Act::Pick(3)]);
    // Without other players Up and Down do nothing.
    show(snap(session(1, Status::Playing), vec![]));
    let mut m = popover(96);
    assert!(!key(&mut m, VK_DOWN).redraw && !key(&mut m, VK_UP).redraw);
}

#[test]
fn the_plate_of_the_focused_control_is_the_hover_plate() {
    let mut m = opened(96);
    key(&mut m, VK_TAB);
    key(&mut m, VK_TAB);
    assert_eq!(m.focus, Some(Target::Shuffle));
    assert_eq!(m.hover, None);
}
