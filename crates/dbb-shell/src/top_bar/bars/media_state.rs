//! The media item's state in the bars: what the shown session gives them to draw, its cover and the app's icon, the cover
//! size the worker is asked for, and the click that opens the popover or sends a command (docs/media-player.md 5).

use std::sync::Arc;

use dbb_config::Settings;
use windows::Win32::Foundation::HWND;

use super::TopBars;
use crate::apps::icons::{self, IconImage};
use crate::bar::window::BarWindow;
use crate::media::{self, volume, Command, Controls, View};
use crate::top_bar::compose::MEDIA_COVER_PX;
use crate::top_bar::media_row::MediaInputs;
use crate::top_bar::media_volume;
use crate::top_bar::tip;

/// The picture of a session's cover as the worker decoded it: premultiplied RGBA, a square. Two covers are the same when
/// their hash and size are.
#[derive(Clone, Debug)]
pub(super) struct CoverPic {
    pub(super) hash: u64,
    pub(super) size: u32,
    pub(super) rgba: Arc<[u8]>,
}

impl PartialEq for CoverPic {
    fn eq(&self, other: &Self) -> bool {
        (self.hash, self.size) == (other.hash, other.size)
    }
}

impl Eq for CoverPic {}

/// What the bars draw of the shown session, whatever the settings: they take what they show from it
/// ([`media_inputs`]). A change of any field draws the bars again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MediaDraw {
    /// The session's title, or the source app's name while it is empty.
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) playing: bool,
    /// Previous, play/pause and next can be clicked: the app enables them and the session is still there.
    pub(super) enabled: [bool; 3],
    /// The cover; `None`: the session has none (or has it not yet).
    pub(super) cover: Option<CoverPic>,
    /// The icon of the app behind the session, for a session without a cover; `None`: the app has none or it is not read yet.
    pub(super) icon: Option<Arc<IconImage>>,
    /// The app's own volume for the slider; `None`: `top_bar.media_volume` is off, or the app has no audio session (or it is
    /// not read yet).
    pub(super) volume: Option<media_volume::Draw>,
}

/// The buttons of a session that can be clicked: the previous and next controls it enables, and the one that takes the
/// middle button's click now (pause while it plays, play otherwise, or the app's toggle). None while the session has left.
pub(super) fn enabled_buttons(controls: Controls, playing: bool, live: bool) -> [bool; 3] {
    let play = controls.contains(Controls::TOGGLE)
        || controls.contains(if playing {
            Controls::PAUSE
        } else {
            Controls::PLAY
        });
    [
        live && controls.contains(Controls::PREVIOUS),
        live && play,
        live && controls.contains(Controls::NEXT),
    ]
}

/// What the bar item holds of `draw` with the settings applied; `None`: no item (`top_bar.media` is off or there is no session).
pub(super) fn media_inputs(settings: &Settings, draw: Option<&MediaDraw>) -> Option<MediaInputs> {
    let d = draw.filter(|_| settings.top_bar.media)?;
    let [prev, play, next] = d.enabled;
    Some(MediaInputs {
        title: d.title.clone(),
        artist: (settings.top_bar.media_artist && !d.artist.is_empty()).then(|| d.artist.clone()),
        cover: settings.top_bar.media_cover,
        playing: d.playing,
        prev,
        play,
        next,
        volume: settings.top_bar.media_volume && d.volume.is_some(),
    })
}

impl TopBars {
    /// What the item draws of `view`: the session's texts and buttons, its small cover and, without a cover, the app's
    /// icon (asked of the shared icon cache at the bar's cover size; it comes back through [`TopBars::on_icons`]).
    fn draw_of(
        &mut self,
        view: &View,
        icon_px: u32,
        want_icon: bool,
        want_volume: bool,
    ) -> MediaDraw {
        let s = &view.session;
        let source = media::source_of(&s.aumid);
        let cover = s.cover.as_ref().and_then(|c| {
            let img = c.small.as_ref()?;
            Some(CoverPic {
                hash: c.hash,
                size: img.size,
                rgba: img.rgba.clone(),
            })
        });
        let icon = match (&source.icon, cover.is_none() && want_icon) {
            (Some(target), true) => icons::shared().borrow_mut().get(target, icon_px),
            _ => None,
        };
        let playing = s.status == media::Status::Playing;
        MediaDraw {
            title: view.display_title(&source.name).to_string(),
            artist: s.artist.clone(),
            playing,
            enabled: enabled_buttons(s.controls, playing, view.live),
            cover,
            icon,
            volume: want_volume
                .then(|| media_volume::draw_of(volume::state()))
                .flatten(),
        }
    }

    /// The cover box the bars need, in physical pixels: the largest of the bars (`None`: no bar, or no cover shown). The
    /// media model is told when it changed (the worker decodes covers at that size). Returns the size an app icon is asked
    /// for: the same box, or a plain 32 px while there is none.
    fn sync_cover_px(&mut self, settings: &Settings) -> u32 {
        let wanted = (settings.top_bar.media && settings.top_bar.media_cover)
            .then(|| {
                self.states
                    .values()
                    .filter_map(|s| s.geometry)
                    .map(|g| crate::bar::scale(MEDIA_COVER_PX, g.dpi).max(1) as u32)
                    .max()
            })
            .flatten();
        if wanted != self.cover_px {
            self.cover_px = wanted;
            media::set_bar_cover_px(wanted);
        }
        wanted.unwrap_or(32)
    }

    /// Takes the shown session again; `true` when what the bars draw of it changed. Called before the bars are drawn.
    pub(super) fn sync_media(&mut self, settings: &Settings) -> bool {
        let icon_px = self.sync_cover_px(settings);
        let view = settings.top_bar.media.then(media::view).flatten();
        // The watcher first: the level the draw reads is the one of the app it is pointed at.
        self.watch_volume(settings, view.as_ref());
        let draw = view.map(|v| {
            self.draw_of(
                &v,
                icon_px,
                settings.top_bar.media_cover,
                settings.top_bar.media_volume,
            )
        });
        let changed = draw != self.status.media;
        self.status.media = draw;
        changed
    }

    /// The media model changed (a session, its title, state or cover, a resolved app name) or the setting did: the item is
    /// taken again, and the bars are drawn again only when what it draws differs from before.
    pub fn on_media(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        // A tip that is up goes when the session says something else than it did.
        if self.media_tip.changed(tip_line) {
            tip::hide(HWND(crate::msgs::app_hwnd() as *mut _));
        }
        if self.sync_media(settings) {
            self.refresh(bars, settings);
        }
    }

    /// The icon cache has results (the app pumped it): the icon of an app that has no cover to show is drawn when it is
    /// the shown one.
    pub fn on_icons(&mut self, bars: &mut [BarWindow], settings: &Settings) {
        self.on_media(bars, settings);
    }
}

/// How long the pointer rests on the item's cover or text before its tip shows (docs/media-player.md 5.3), the tray
/// icons' dwell. The tip shares the tray's dwell timer: the pointer is on one item at a time.
pub(super) const TIP_DWELL_MS: u32 = 400;

/// "Title — Artist · Album (App)": what the tip of the item says (docs/media-player.md 5.3). An empty artist or album is
/// left out with its separator, and so is the app when it is the title already (a track without a title shows the app's
/// name). Runs of white space (and line breaks) in the texts are one space.
pub(super) fn tip_text(title: &str, artist: &str, album: &str, app: &str) -> String {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (title, artist, album, app) = (
        one_line(title),
        one_line(artist),
        one_line(album),
        one_line(app),
    );
    let mut text = title.clone();
    if !artist.is_empty() {
        text.push_str(" — ");
        text.push_str(&artist);
    }
    if !album.is_empty() {
        text.push_str(" · ");
        text.push_str(&album);
    }
    if !app.is_empty() && !app.eq_ignore_ascii_case(&title) {
        text.push_str(" (");
        text.push_str(&app);
        text.push(')');
    }
    text
}

/// The tip of the shown session now; `None`: nothing is shown.
pub(super) fn tip_line() -> Option<String> {
    let view = media::view()?;
    let s = &view.session;
    let source = media::source_of(&s.aumid);
    Some(tip_text(
        view.display_title(&source.name),
        &s.artist,
        &s.album,
        &source.name,
    ))
}

/// What the dwell timer is asked to do after the pointer moved ([`TipPhase::hover`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TipTimer {
    Keep,
    /// Start it (again) for [`TIP_DWELL_MS`].
    Arm,
    /// Stop it and take the tip down.
    Stop,
}

/// Where the tip of the media item stands, per the bar (`device`) the pointer is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum TipPhase {
    #[default]
    Idle,
    /// The pointer is on the item and the dwell runs.
    Waiting(String),
    /// The tip is up on the bar `device`, with the text it was shown with (empty until [`TipPhase::show`]).
    Shown(String, String),
    /// A click or a change took the tip down while the pointer stayed: no new tip until it leaves and comes back.
    Spent(String),
}

impl TipPhase {
    fn device(&self) -> Option<&str> {
        match self {
            TipPhase::Idle => None,
            TipPhase::Waiting(d) | TipPhase::Shown(d, _) | TipPhase::Spent(d) => Some(d),
        }
    }

    /// The pointer is on the item of bar `device` (`on`), or on anything else (or nothing). The same item again (the bars
    /// were drawn under a pointer that did not move) changes nothing.
    pub(super) fn hover(&mut self, device: &str, on: bool) -> TipTimer {
        match (on, self.device()) {
            (true, Some(d)) if d == device => TipTimer::Keep,
            (true, _) => {
                *self = TipPhase::Waiting(device.to_string());
                TipTimer::Arm
            }
            (false, Some(_)) => {
                *self = TipPhase::Idle;
                TipTimer::Stop
            }
            (false, None) => TipTimer::Keep,
        }
    }

    /// The dwell timer fired: the bar whose tip shows now, if the pointer is still resting on the item.
    pub(super) fn dwell(&mut self) -> Option<String> {
        let TipPhase::Waiting(device) = self else {
            return None;
        };
        let device = std::mem::take(device);
        *self = TipPhase::Shown(device.clone(), String::new());
        Some(device)
    }

    /// Bar `device` went away or was made again under the pointer: what the tip was doing there is over. `true`: take it
    /// down and stop its dwell.
    pub(super) fn leave(&mut self, device: &str) -> bool {
        if self.device() != Some(device) {
            return false;
        }
        *self = TipPhase::Idle;
        true
    }

    /// The tip was shown with `text`.
    pub(super) fn show(&mut self, text: &str) {
        if let TipPhase::Shown(_, shown) = self {
            *shown = text.to_string();
        }
    }

    /// The item was clicked: the tip goes, or is not shown at all after the click. `true`: take it down.
    pub(super) fn click(&mut self) -> bool {
        match std::mem::take(self) {
            TipPhase::Waiting(d) | TipPhase::Shown(d, _) => {
                *self = TipPhase::Spent(d);
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }

    /// The media model changed: a tip that is up goes when its text is no longer `now()` (a pending one reads the text
    /// when it shows; `now` is read only for a tip that is up). A change that leaves the text alone (an icon that came,
    /// a position) keeps the tip. `true`: take it down.
    pub(super) fn changed(&mut self, now: impl FnOnce() -> Option<String>) -> bool {
        match std::mem::take(self) {
            TipPhase::Shown(d, text) if now().as_deref() != Some(text.as_str()) => {
                *self = TipPhase::Spent(d);
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }
}

/// What a click on the media item's buttons sends to the shown session.
pub(super) fn button_command(item: crate::top_bar::compose::Item) -> Option<Command> {
    use crate::top_bar::compose::Item;
    match item {
        Item::MediaPrev => Some(Command::Previous),
        Item::MediaPlay => Some(Command::PlayPause),
        Item::MediaNext => Some(Command::Next),
        _ => None,
    }
}
