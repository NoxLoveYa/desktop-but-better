//! What the Sound popover reads and does outside itself: the audio services, the settings and the pages it opens. The
//! tests replace all of it ([`Hooks`] holds plain functions).

use dbb_win::audio::{
    self,
    mixer::{self, MixerState, RowKey},
    State,
};

/// What the popover opens: the Sound page and, for per-app levels and per-app output devices, the page of Windows' own
/// mixer (`docs/audio-items.md` 4.4).
pub const SOUND_SETTINGS: &str = "ms-settings:sound";
pub const VOLUME_MIXER: &str = "ms-settings:apps-volume";

/// The settings the popover reads when it opens (`top_bar.volume_apps`, `top_bar.volume_switch`,
/// `top_bar.volume_hidden`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub apps: bool,
    pub switch: bool,
    pub hidden: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            apps: true,
            switch: true,
            hidden: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Hooks {
    pub read: fn() -> State,
    pub set_volume: fn(f32),
    pub set_muted: fn(bool),
    pub set_default: fn(&str),
    pub open_settings: fn(),
    pub open_mixer: fn(),
    pub mixer_start: fn(),
    pub mixer_stop: fn(),
    pub mixer_read: fn() -> MixerState,
    pub set_app_volume: fn(&RowKey, f32),
    pub set_app_muted: fn(&RowKey, bool),
    pub prefs: fn() -> Prefs,
    /// Hides (`true`) or shows again (`false`) an output in `top_bar.volume_hidden`.
    pub save_hidden: fn(&str, bool),
    /// The text of a resource string (`@dll,-n`) a session named itself with. The string came from any process, so only
    /// a package reference or a `System32` file is loaded (`settings_pages::resolve_untrusted`); `None` falls back to
    /// the program's file name.
    pub indirect: fn(&str) -> Option<String>,
}

impl Hooks {
    pub fn live() -> Self {
        Self {
            read: audio::state,
            set_volume: audio::set_volume,
            set_muted: audio::set_muted,
            set_default: audio::set_default,
            open_settings: || crate::actions::open_target(SOUND_SETTINGS),
            open_mixer: || crate::actions::open_target(VOLUME_MIXER),
            mixer_start,
            mixer_stop: mixer::stop,
            mixer_read: mixer::state,
            set_app_volume: mixer::set_volume,
            set_app_muted: mixer::set_muted,
            prefs: read_prefs,
            save_hidden,
            indirect: dbb_win::settings_pages::resolve_untrusted,
        }
    }
}

/// The app's audio message wakes the popover for the mixer too (`on_audio` tells the open popups).
fn mixer_start() {
    if let Err(e) = mixer::start(crate::msgs::post_audio) {
        log::warn!("volume popover: {e}");
    }
}

fn read_prefs() -> Prefs {
    let Some(path) = dbb_config::settings_path() else {
        return Prefs::default();
    };
    match dbb_config::load(&path) {
        Ok(p) => Prefs {
            apps: p.settings.top_bar.volume_apps,
            switch: p.settings.top_bar.volume_switch,
            hidden: p.settings.top_bar.volume_hidden,
        },
        Err(e) => {
            log::warn!("volume popover: settings not read, using the defaults: {e}");
            Prefs::default()
        }
    }
}

/// One small atomic write of the one id: the file is read again first, so a list edited elsewhere keeps its other ids.
fn save_hidden(id: &str, hide: bool) {
    let Some(path) = dbb_config::settings_path() else {
        return;
    };
    let change = |s: &mut dbb_config::Settings| {
        let list = &mut s.top_bar.volume_hidden;
        list.retain(|x| x != id);
        if hide {
            list.push(id.to_string());
        }
    };
    if let Err(e) = dbb_config::update(&path, change) {
        log::warn!("volume popover: cannot write top_bar.volume_hidden: {e}");
    }
}
