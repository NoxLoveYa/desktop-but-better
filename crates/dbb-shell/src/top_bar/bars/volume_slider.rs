//! The media item's volume slider in the bars: the volume watcher it needs, and what a drag or the wheel does to the
//! playing app's volume (docs/media-player.md 5.2a).

use dbb_config::Settings;

use super::TopBars;
use crate::bar::window::BarWindow;
use crate::media::volume::{self, Owner, Target};
use crate::media::{self, View};
use crate::top_bar::media_volume::{percent_of, stepped, volume_at};

/// Whether the bars need the volume watcher: the item and its slider are on, and a bar exists. (Whether the app has an
/// audio session is the watcher's answer; whether the slider has room is the layout's.)
pub(super) fn watcher_wanted(settings: &Settings, bars: bool) -> bool {
    settings.top_bar.media && settings.top_bar.media_volume && bars
}

impl TopBars {
    /// Points the volume watcher at the app behind the shown session while the slider is wanted, and stops it otherwise. It
    /// is told only when the target changed: a session that stays does nothing.
    pub(super) fn watch_volume(&mut self, settings: &Settings, view: Option<&View>) {
        let wanted = watcher_wanted(settings, !self.states.is_empty());
        let target = view.filter(|_| wanted).map(|v| {
            let source = media::source_of(&v.session.aumid);
            volume::target_of(&v.session.aumid, source.running.as_ref())
        });
        self.retarget_volume(target);
    }

    /// The last bar went away: nothing needs the watcher.
    pub(super) fn stop_volume_watch(&mut self) {
        self.retarget_volume(None);
    }

    fn retarget_volume(&mut self, target: Option<Target>) {
        if target == self.volume_target {
            return;
        }
        match &target {
            Some(t) => volume::start(Owner::Bar, t.clone()),
            None => volume::stop(Owner::Bar),
        }
        self.volume_target = target;
    }

    /// The knob goes to window x `x` of bar `device`: a press on the slider, or a drag.
    pub(super) fn slide_volume(
        &mut self,
        device: &str,
        x: i32,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) {
        let track = self
            .states
            .get(device)
            .and_then(|s| s.frame.as_ref())
            .and_then(|f| f.media)
            .and_then(|m| m.slider)
            .map(|s| s.track);
        if let Some(track) = track {
            self.set_media_volume(volume_at(x, track), bars, settings);
        }
    }

    /// The wheel turned over the slider: whole notches move the volume by `media_volume::WHEEL_STEP` each.
    pub(super) fn wheel_media_volume(
        &mut self,
        delta: i32,
        bars: &mut [BarWindow],
        settings: &Settings,
    ) {
        let notches = self.media_wheel.push(delta);
        let shown = self.status.media.as_ref().and_then(|m| m.volume);
        if let (true, Some(now)) = (notches != 0, shown) {
            let percent = stepped(now.percent, notches);
            self.set_media_volume(percent as f32 / 100.0, bars, settings);
        }
    }

    /// Sets the app's volume (0.0 to 1.0): the watcher keeps it at once, the bars draw it from there. Raising a muted app
    /// above 0 unmutes it, so the same percent is still a change then.
    fn set_media_volume(&mut self, level: f32, bars: &mut [BarWindow], settings: &Settings) {
        let Some(now) = self.status.media.as_ref().and_then(|m| m.volume) else {
            return;
        };
        let percent = percent_of(level);
        if percent == now.percent && (percent == 0 || !now.muted) {
            return;
        }
        volume::set_volume(percent as f32 / 100.0);
        if self.sync_media(settings) {
            self.refresh(bars, settings);
        }
    }
}
