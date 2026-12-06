use super::super::volume::{key_target, level_text, percent_of, thumb_x, volume_at};
use super::*;
use crate::media::volume::Target as VolumeTarget;
use crate::popover::{
    VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

/// An open popover with the app's volume at `volume`.
fn with_volume(volume: f32, muted: bool) -> Media {
    show(with_level(
        snap(session(1, Status::Playing), vec![]),
        level(volume, muted),
    ));
    opened(96)
}

/// Screen position of `percent` on the slider's track, at the row's height.
fn on_track(m: &Media, percent: i32) -> (i32, i32) {
    let t = m.layout.vtrack;
    let [_, cy] = m.layout.slider.centre();
    at(m, t.x + t.w * percent / 100, cy as i32)
}

fn set_volumes() -> Vec<f32> {
    acts()
        .into_iter()
        .filter_map(|a| match a {
            Act::SetVolume(v) => Some(v),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pointer_column_maps_to_whole_percent_and_the_ends_hold() {
    assert_eq!(volume_at(100, 100, 200), 0.0);
    assert_eq!(volume_at(300, 100, 200), 1.0);
    assert_eq!(volume_at(200, 100, 200), 0.5);
    assert_eq!(volume_at(0, 100, 200), 0.0, "left of the track");
    assert_eq!(volume_at(999, 100, 200), 1.0, "right of the track");
    assert_eq!(volume_at(133, 100, 300), 0.11, "whole percent");
    assert_eq!(volume_at(150, 100, 0), 0.0, "a track without width");
    assert_eq!(thumb_x(0, 100, 200), 100.0);
    assert_eq!(thumb_x(50, 100, 200), 200.0);
    assert_eq!(thumb_x(300, 100, 200), 300.0, "clamped");
}

#[test]
fn the_slider_keys_step_two_and_ten_percent_and_jump_to_the_ends() {
    assert_eq!(key_target(VK_RIGHT, 50), Some(52));
    assert_eq!(key_target(VK_UP, 50), Some(52));
    assert_eq!(key_target(VK_LEFT, 50), Some(48));
    assert_eq!(key_target(VK_PRIOR, 50), Some(60), "Page Up");
    assert_eq!(key_target(VK_NEXT, 50), Some(40), "Page Down");
    assert_eq!(key_target(VK_HOME, 50), Some(0));
    assert_eq!(key_target(VK_END, 50), Some(100));
    assert_eq!(key_target(VK_RIGHT, 99), Some(100));
    assert_eq!(key_target(VK_LEFT, 1), Some(0));
    assert_eq!(key_target(0x41, 50), None);
}

#[test]
fn the_level_says_system_when_it_is_the_output_devices() {
    let app = level(0.43, false);
    assert_eq!((percent_of(&app), level_text(&app).as_str()), (43, "43%"));
    let system = Level {
        scope: Scope::System,
        ..app
    };
    assert_eq!(level_text(&system), "System 43%");
}

#[test]
fn the_volume_row_is_there_only_with_a_level() {
    show(snap(session(1, Status::Playing), vec![]));
    let mut m = popover(96);
    let bare = m.glass.height();
    assert_eq!(m.layout.slider.h + m.layout.mute.h, 0);
    assert!(!m.present(Target::Mute) && !m.present(Target::Volume));
    assert_eq!(
        m.layout.target_at(150, 476),
        None,
        "the separator, not a slider"
    );
    show(with_level(
        snap(session(1, Status::Playing), vec![]),
        level(0.5, false),
    ));
    assert!(m.external_changed().redraw);
    assert_eq!(m.glass.height() - bare, 36, "the row and its gap");
    assert!(m.present(Target::Mute) && m.present(Target::Volume));
    assert!(m.enabled(Target::Mute) && m.enabled(Target::Volume));
    show(snap(session(1, Status::Playing), vec![]));
    m.external_changed();
    assert_eq!(m.glass.height(), bare, "the level went: the row goes");
}

#[test]
fn a_press_on_the_slider_sets_the_volume_and_the_drag_follows_it() {
    let mut m = with_volume(0.5, false);
    let (x, y) = on_track(&m, 75);
    let r = press(&mut m, x, y);
    assert!(r.redraw);
    assert!(m.vdrag, "the slider is held");
    assert_eq!(m.focus, Some(Target::Volume));
    assert_eq!(set_volumes(), [0.75]);
    // The drag goes on, also outside the glass (the popup has the capture): left of the track is 0 %.
    let (x, y) = on_track(&m, 25);
    assert!(m.event(Event::MouseMove { x, y }).redraw);
    m.event(Event::MouseMove {
        x: m.glass.left - 300,
        y,
    });
    let r = release(&mut m, x, y);
    assert!(r.redraw && !r.close);
    assert!(!m.vdrag);
    assert_eq!(set_volumes(), [0.25, 0.0]);
    assert_eq!(
        m.level().map(|l| l.volume),
        Some(0.0),
        "drawn at once, not after the worker's answer"
    );
    // No click on release: nothing else was asked (no command, no mute).
    assert!(acts().is_empty());
}

#[test]
fn a_lost_capture_lets_the_slider_go() {
    let mut m = with_volume(0.5, false);
    let (x, y) = on_track(&m, 10);
    press(&mut m, x, y);
    assert!(m.vdrag);
    assert!(m.event(Event::CaptureLost).redraw);
    assert!(!m.vdrag);
}

#[test]
fn raising_the_volume_unmutes_and_the_same_value_asks_for_nothing() {
    let mut m = with_volume(0.0, true);
    let (x, y) = on_track(&m, 50);
    press(&mut m, x, y);
    release(&mut m, x, y);
    assert_eq!(set_volumes(), [0.5]);
    assert_eq!(m.level().map(|l| l.muted), Some(false));
    press(&mut m, x, y);
    release(&mut m, x, y);
    assert!(set_volumes().is_empty(), "the same value is not sent again");
}

#[test]
fn the_wheel_over_the_row_steps_two_percent_and_elsewhere_does_nothing() {
    let mut m = with_volume(0.5, false);
    let (x, y) = on_track(&m, 50);
    assert!(m.event(Event::Wheel { x, y, delta: 120 }).redraw);
    assert_eq!(set_volumes(), [0.52]);
    m.event(Event::Wheel { x, y, delta: -240 });
    assert_eq!(set_volumes(), [0.48]);
    // Over the speaker and the level too: it is the row.
    let (sx, sy) = centre(&m, m.layout.mute);
    m.event(Event::Wheel {
        x: sx,
        y: sy,
        delta: 120,
    });
    assert_eq!(set_volumes(), [0.5]);
    // A precision wheel adds up to a notch.
    m.event(Event::Wheel { x, y, delta: 60 });
    assert!(set_volumes().is_empty(), "half a notch");
    m.event(Event::Wheel { x, y, delta: 60 });
    assert_eq!(set_volumes(), [0.52]);
    // Over the cover: nothing.
    let (cx, cy) = centre(&m, m.layout.cover);
    assert!(
        !m.event(Event::Wheel {
            x: cx,
            y: cy,
            delta: 120
        })
        .redraw
    );
    assert!(acts().is_empty());
}

#[test]
fn the_wheel_stops_at_the_ends() {
    let mut m = with_volume(0.99, false);
    let (x, y) = on_track(&m, 50);
    m.event(Event::Wheel { x, y, delta: 120 });
    assert_eq!(set_volumes(), [1.0]);
    assert!(
        !m.event(Event::Wheel { x, y, delta: 120 }).redraw,
        "already at 100 %"
    );
    assert!(set_volumes().is_empty());
}

#[test]
fn the_speaker_mutes_and_unmutes() {
    let mut m = with_volume(0.5, false);
    let mute = m.layout.mute;
    click(&mut m, mute);
    assert_eq!(acts(), [Act::SetMuted(true)]);
    assert_eq!(m.level().map(|l| l.muted), Some(true));
    click(&mut m, mute);
    assert_eq!(acts(), [Act::SetMuted(false)]);
    m.event(Event::Char('m'));
    assert_eq!(acts(), [Act::SetMuted(true)]);
}

#[test]
fn a_focused_slider_takes_the_arrow_and_page_keys_instead_of_the_seek_and_the_tracks() {
    let mut m = with_volume(0.5, false);
    m.focus = Some(Target::Volume);
    key(&mut m, VK_RIGHT);
    key(&mut m, VK_LEFT);
    key(&mut m, VK_LEFT);
    key(&mut m, VK_NEXT);
    key(&mut m, VK_HOME);
    key(&mut m, VK_END);
    assert_eq!(set_volumes(), [0.52, 0.5, 0.48, 0.38, 0.0, 1.0]);
    assert!(acts().is_empty(), "no seek, no previous track");
    // Space still plays and pauses, as it does with the seek bar focused.
    key(&mut m, VK_SPACE);
    assert_eq!(acts(), [command(Command::PlayPause)]);
}

#[test]
fn tab_reaches_the_speaker_then_the_slider_and_skips_them_without_a_level() {
    let mut m = with_volume(0.5, false);
    m.focus = Some(Target::Repeat);
    key(&mut m, VK_TAB);
    assert_eq!(m.focus, Some(Target::Mute));
    key(&mut m, VK_TAB);
    assert_eq!(m.focus, Some(Target::Volume));
    show(snap(session(1, Status::Playing), vec![]));
    m.external_changed();
    assert_eq!(m.focus, None, "the focus leaves a row that is gone");
}

fn watched() -> Vec<VolumeTarget> {
    acts()
        .into_iter()
        .filter_map(|a| match a {
            Act::Volume(Some(t)) => Some(t),
            _ => None,
        })
        .collect()
}

#[test]
fn the_watcher_follows_the_running_app_of_the_same_session() {
    show(with_level(
        snap(session(1, Status::Playing), vec![]),
        level(0.5, false),
    ));
    let mut m = opened(96);
    acts();
    // The same session, but the window model now knows the app's process: the target changed, so it is watched again.
    let mut s = with_level(snap(session(1, Status::Playing), vec![]), level(0.5, false));
    s.source.running = Some(crate::apps::AppId::Process(77));
    show(s.clone());
    m.external_changed();
    let t = watched();
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].aumid.as_str(), t[0].pid), ("App1.exe", Some(77)));
    // Only the level moved: the target is the same, the watcher is left alone.
    s.volume = Some(level(0.2, false));
    show(s.clone());
    m.external_changed();
    assert!(watched().is_empty());
    // The app went away: back to the session's AUMID alone.
    s.source.running = None;
    show(s);
    m.external_changed();
    let t = watched();
    assert_eq!((t.len(), t[0].pid), (1, None));
}

#[test]
fn the_volume_is_watched_only_while_the_popover_is_on_screen() {
    show(with_level(
        snap(session(1, Status::Playing), vec![]),
        level(0.5, false),
    ));
    let mut m = popover(96);
    // Built, not opened: nothing asked of the audio system, also when the state changes.
    show(with_level(
        snap(
            session(1, Status::Playing),
            vec![session(2, Status::Paused)],
        ),
        level(0.6, false),
    ));
    m.external_changed();
    assert!(acts().is_empty(), "closed: no registration");
    m.opened();
    let target = snap_target(&m);
    assert!(acts().contains(&Act::Volume(Some(target.clone()))));
    // A pinned popover under a fullscreen app: off the screen, nothing registered.
    m.visibility(false);
    assert!(acts().contains(&Act::Volume(None)));
    m.visibility(true);
    assert!(acts().contains(&Act::Volume(Some(target))));
    // Another session shown: the watcher follows it.
    let mut other = session(2, Status::Playing);
    other.aumid = "Other.exe".into();
    show(with_level(snap(other, vec![]), level(0.4, false)));
    m.external_changed();
    let watched = acts()
        .into_iter()
        .filter_map(|a| match a {
            Act::Volume(Some(t)) => Some(t.aumid),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(watched, ["Other.exe"]);
    m.closed(CloseReason::Dismissed);
    assert!(acts().contains(&Act::Volume(None)), "closed: it is let go");
}
