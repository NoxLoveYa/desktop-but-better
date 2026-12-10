//! Tests of the media item's volume slider in the bars: what turns it on, who needs the watcher, and when the pointer
//! can reach it.

use dbb_config::Settings;

use super::media_state::{media_inputs, MediaDraw};
use super::volume_slider::watcher_wanted;
use super::*;
use crate::top_bar::media_row::MediaInputs;
use crate::top_bar::media_volume::Draw;
use crate::top_bar::tray_row::TrayRow;

fn draw(volume: Option<Draw>) -> MediaDraw {
    MediaDraw {
        title: "Song".into(),
        artist: "Band".into(),
        playing: true,
        enabled: [true, true, true],
        cover: None,
        icon: None,
        volume,
    }
}

const LOUD: Draw = Draw {
    percent: 60,
    muted: false,
};

#[test]
fn the_slider_needs_a_session_with_a_level_and_the_setting() {
    let s = Settings::default();
    assert!(s.top_bar.media_volume, "on by default");
    // No session: no item, so no slider.
    assert!(media_inputs(&s, None).is_none());
    // A session with an audio level of its own: the slider is wanted.
    assert!(media_inputs(&s, Some(&draw(Some(LOUD)))).unwrap().volume);
    // An app without an audio session (an Arc tab, say) or one not read yet: the item without a slider.
    let m = media_inputs(&s, Some(&draw(None))).unwrap();
    assert!(!m.volume);
    // The setting off: no slider, the item stays.
    let mut off = Settings::default();
    off.top_bar.media_volume = false;
    let m = media_inputs(&off, Some(&draw(Some(LOUD)))).unwrap();
    assert!(!m.volume);
    // The item off: nothing.
    off.top_bar.media = false;
    assert!(media_inputs(&off, Some(&draw(Some(LOUD)))).is_none());
}

#[test]
fn a_new_level_draws_the_bars_again() {
    assert_ne!(draw(Some(LOUD)), draw(None));
    assert_ne!(
        draw(Some(LOUD)),
        draw(Some(Draw {
            percent: 61,
            ..LOUD
        }))
    );
    assert_ne!(
        draw(Some(LOUD)),
        draw(Some(Draw {
            muted: true,
            ..LOUD
        }))
    );
    assert_eq!(draw(Some(LOUD)), draw(Some(LOUD)));
}

#[test]
fn the_watcher_runs_only_with_the_item_the_setting_and_a_bar() {
    let on = Settings::default();
    assert!(watcher_wanted(&on, true));
    assert!(!watcher_wanted(&on, false), "no bar");
    let mut s = Settings::default();
    s.top_bar.media_volume = false;
    assert!(!watcher_wanted(&s, true), "no slider");
    let mut s = Settings::default();
    s.top_bar.media = false;
    assert!(!watcher_wanted(&s, true), "no item");
}

#[test]
fn a_bar_without_a_session_asks_nothing_of_the_watcher() {
    let mut t = TopBars::new();
    t.sync_media(&Settings::default());
    assert!(t.volume_target.is_none());
    t.stop_volume_watch();
    assert!(t.volume_target.is_none());
}

#[test]
fn turning_the_item_off_releases_the_bars_hold_on_the_watcher() {
    use crate::media::volume::Target;
    let mut t = TopBars::new();
    t.volume_target = Some(Target {
        aumid: "App.exe".into(),
        image: None,
        pid: None,
    });
    // `App::sync_media` takes the item again after the setting changed, with or without a change of the media model.
    let mut off = Settings::default();
    off.top_bar.media = false;
    t.sync_media(&off);
    assert!(t.volume_target.is_none(), "the Bar owner is released");
}

struct Fake;

impl Measure for Fake {
    fn image(&self, text: &str, _: dbb_win::text::TextStyle) -> Option<[i32; 2]> {
        Some([text.chars().count() as i32 * 7 + 4, 16])
    }
}

/// The frame of a bar of 1900 px with the media item and its slider and an open row of `n` icons, and the layout the motion
/// takes from it.
fn frame_of(n: u32) -> (Frame, Option<crate::top_bar::tray_motion::Layout>) {
    let icons: Vec<IconView> = (1..=n)
        .map(|i| IconView {
            key: IconKey::Id {
                hwnd: 0x100 + i as isize,
                uid: i,
            },
            hwnd: 0x100 + i as isize,
            uid: i,
            version: 4,
            callback_msg: 0,
            tip: String::new(),
            show_tip: false,
            image: None,
            pid: 0,
        })
        .collect();
    let frame = crate::top_bar::compose::compose(
        &Inputs {
            window_w: 1900,
            strip_h: 37,
            dpi: 96,
            name: None,
            title: None,
            clock: "12:00".into(),
            bell: true,
            volume: None,
            display: false,
            microphone: None,
            network: None,
            bluetooth: None,
            keyboard: None,
            stats: None,
            battery: None,
            tray: Some(TrayRow {
                expanded: true,
                icons: n as usize,
            }),
            media: Some(MediaInputs {
                title: "Song".into(),
                artist: None,
                cover: true,
                playing: true,
                prev: true,
                play: true,
                next: true,
                volume: true,
            }),
        },
        &Fake,
    );
    let layout = crate::top_bar::tray_motion::layout_of(&frame, &icons);
    (frame, layout)
}

#[test]
fn the_slider_and_the_media_item_are_out_of_reach_while_the_row_moves() {
    let mut st = BarState::new(true);
    st.motion.attach(TrayClock::dark(), true);
    let (two, layout) = frame_of(2);
    st.motion.retarget(layout, true);
    st.frame = Some(two);
    let centre = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let at = |st: &BarState, item: Item| centre(st.frame.as_ref().unwrap().area(item).unwrap());
    // At rest the slider takes the pointer, with the buttons.
    let slider = at(&st, Item::MediaVolume);
    assert!(st.frame.as_ref().unwrap().media.unwrap().slider.is_some());
    assert_eq!(st.item_at(slider.0, slider.1), Some(Item::MediaVolume));
    // An icon comes: the row moves, and the slider and the buttons that slide with it are out of reach; the chevron is not.
    let (three, layout) = frame_of(3);
    st.motion.retarget(layout, true);
    st.frame = Some(three);
    assert!(st.motion.running());
    for item in [Item::MediaVolume, Item::MediaNext, Item::MediaInfo] {
        let p = at(&st, item);
        assert_eq!(st.item_at(p.0, p.1), None, "{item:?}");
    }
    let chevron = at(&st, Item::Tray);
    assert_eq!(st.item_at(chevron.0, chevron.1), Some(Item::Tray));
    // The run is over: the pointer is looked up again and finds the slider.
    assert!(st.motion.set_enabled(false));
    let p = at(&st, Item::MediaVolume);
    assert_eq!(st.item_at(p.0, p.1), Some(Item::MediaVolume));
}
