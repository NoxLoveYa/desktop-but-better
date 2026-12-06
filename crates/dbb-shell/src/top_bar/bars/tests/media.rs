//! Tests of the media item in the bars: its clicks, what it takes from the settings, and when it is hidden.

use dbb_config::Settings;

use super::media_state::{button_command, enabled_buttons, media_inputs, CoverPic, MediaDraw};
use super::*;
use crate::media::{Command, Controls};

fn draw() -> MediaDraw {
    MediaDraw {
        title: "Song".into(),
        artist: "Band".into(),
        playing: true,
        enabled: [true, true, true],
        cover: None,
        icon: None,
    }
}

#[test]
fn a_click_on_the_cover_or_text_opens_the_popover_with_either_button() {
    for button in [Button::Left, Button::Right] {
        assert_eq!(action(button, Item::MediaInfo), Some(Action::MediaPopover));
        assert_eq!(button_command(Item::MediaInfo), None);
    }
}

#[test]
fn the_buttons_send_their_command_on_a_left_click_and_nothing_on_a_right_one() {
    let table = [
        (Item::MediaPrev, Action::MediaPrevious, Command::Previous),
        (Item::MediaPlay, Action::MediaPlayPause, Command::PlayPause),
        (Item::MediaNext, Action::MediaNext, Command::Next),
    ];
    for (item, a, command) in table {
        assert_eq!(action(Button::Left, item), Some(a), "{item:?}");
        assert_eq!(button_command(item), Some(command), "{item:?}");
        assert_eq!(action(Button::Right, item), None, "{item:?}");
    }
    // A command is only for the three buttons: no other item sends one.
    for item in [Item::Clock, Item::Tray, Item::Volume, Item::TrayIcon(0)] {
        assert_eq!(button_command(item), None, "{item:?}");
    }
}

#[test]
fn there_is_no_item_without_a_session_or_with_the_setting_off() {
    let settings = Settings::default();
    assert!(settings.top_bar.media, "on by default");
    assert!(media_inputs(&settings, None).is_none());
    assert!(media_inputs(&settings, Some(&draw())).is_some());
    let mut off = Settings::default();
    off.top_bar.media = false;
    assert!(media_inputs(&off, Some(&draw())).is_none());
}

#[test]
fn the_artist_and_the_cover_follow_their_settings() {
    let mut s = Settings::default();
    let m = media_inputs(&s, Some(&draw())).unwrap();
    assert_eq!(
        (m.title.as_str(), m.artist.as_deref()),
        ("Song", Some("Band"))
    );
    assert!(m.cover && m.playing && m.prev && m.play && m.next);
    s.top_bar.media_artist = false;
    s.top_bar.media_cover = false;
    let m = media_inputs(&s, Some(&draw())).unwrap();
    assert_eq!(m.artist, None);
    assert!(!m.cover);
    // A session without an artist has none to show, whatever the setting.
    let m = media_inputs(
        &Settings::default(),
        Some(&MediaDraw {
            artist: String::new(),
            ..draw()
        }),
    )
    .unwrap();
    assert_eq!(m.artist, None);
}

#[test]
fn the_buttons_follow_the_controls_the_app_enables() {
    let all = Controls::PLAY | Controls::PAUSE | Controls::PREVIOUS | Controls::NEXT;
    assert_eq!(enabled_buttons(all, true, true), [true, true, true]);
    // Without previous and next the middle button stays.
    assert_eq!(
        enabled_buttons(Controls::PAUSE, true, true),
        [false, true, false]
    );
    // The middle button needs the call it would make: pause while playing, play while not.
    assert_eq!(
        enabled_buttons(Controls::PLAY, true, true),
        [false, false, false]
    );
    assert_eq!(
        enabled_buttons(Controls::PLAY, false, true),
        [false, true, false]
    );
    assert_eq!(
        enabled_buttons(Controls::TOGGLE, false, true),
        [false, true, false]
    );
    assert_eq!(enabled_buttons(Controls::NONE, true, true), [false; 3]);
    // A session that has left (the grace) takes no command.
    assert_eq!(enabled_buttons(all, true, false), [false; 3]);
}

#[test]
fn the_bars_are_drawn_again_only_when_what_the_item_draws_changed() {
    let mut a = draw();
    assert!(a == draw());
    a.playing = false;
    assert!(a != draw(), "the middle button changes");
    // A cover is the same picture when its hash and size are, whatever the pixels' allocation.
    let cover = |hash, size| CoverPic {
        hash,
        size,
        rgba: vec![0; (size * size * 4) as usize].into(),
    };
    assert_eq!(cover(7, 2), cover(7, 2));
    assert_ne!(cover(7, 2), cover(8, 2));
    assert_ne!(cover(7, 2), cover(7, 3));
}

#[test]
fn a_bar_without_a_session_starts_with_no_item_and_asks_for_no_cover() {
    let mut t = TopBars::new();
    assert!(t.status.media.is_none());
    // No bar and no session: nothing changed, and nothing was asked of the media model.
    assert!(!t.sync_media(&Settings::default()));
    assert!(t.status.media.is_none() && t.cover_px.is_none());
}

#[test]
fn the_icon_messages_belong_to_the_top_bar() {
    assert!(owns_message(WM_APP_MEDIA_ICON, 0));
    for other in [
        WM_APP_CLOCK,
        WM_APP_WALLPAPER,
        WM_APP_TRAY_FRAME,
        crate::top_bar::names::WM_APP_NAMES,
        msgs::WM_APP_MEDIA,
    ] {
        assert_ne!(other, WM_APP_MEDIA_ICON);
    }
    assert!(!crate::dock::wm::owns(WM_APP_MEDIA_ICON));
}
