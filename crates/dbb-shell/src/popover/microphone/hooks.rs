//! What the microphone popover reads and does outside itself: the microphone service, the settings and the pages it opens.
//! The tests replace all of it ([`Hooks`] holds plain functions).

use dbb_win::audio::mic::{self, MicState, MicUser};

/// The pages the popover opens: the Sound page, and the privacy page of the microphone.
pub const SOUND_SETTINGS: &str = "ms-settings:sound";
pub const PRIVACY_SETTINGS: &str = "ms-settings:privacy-microphone";

/// The settings the popover reads when it opens (`top_bar.volume_switch`, `top_bar.microphone_hidden`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub switch: bool,
    pub hidden: Vec<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            switch: true,
            hidden: Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Hooks {
    pub read: fn() -> MicState,
    pub set_volume: fn(f32),
    pub set_muted: fn(bool),
    pub set_default: fn(&str),
    /// The popover is open (`true`): the service publishes the level; closed: it does not.
    pub want_level: fn(bool),
    pub open_sound: fn(),
    pub open_privacy: fn(),
    pub prefs: fn() -> Prefs,
    /// Hides (`true`) or shows again (`false`) an input in `top_bar.microphone_hidden`.
    pub save_hidden: fn(&str, bool),
    /// Puts an image name on `top_bar.microphone_ignore` (`true`) or takes it off (`false`).
    pub save_ignore: fn(&str, bool),
    /// The name of an app that captures.
    pub name_of: fn(&MicUser) -> String,
}

impl Hooks {
    pub fn live() -> Self {
        Self {
            read: mic::state,
            set_volume: mic::set_volume,
            set_muted: mic::set_muted,
            set_default: mic::set_default,
            want_level: mic::want_level,
            open_sound: || crate::actions::open_target(SOUND_SETTINGS),
            open_privacy: || crate::actions::open_target(PRIVACY_SETTINGS),
            prefs: read_prefs,
            save_hidden,
            save_ignore,
            name_of: crate::microphone::user_name,
        }
    }
}

fn read_prefs() -> Prefs {
    let Some(path) = dbb_config::settings_path() else {
        return Prefs::default();
    };
    match dbb_config::load(&path) {
        Ok(p) => Prefs {
            switch: p.settings.top_bar.volume_switch,
            hidden: p.settings.top_bar.microphone_hidden,
        },
        Err(e) => {
            log::warn!("microphone popover: settings not read, using the defaults: {e}");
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
        let list = &mut s.top_bar.microphone_hidden;
        list.retain(|x| x != id);
        if hide {
            list.push(id.to_string());
        }
    };
    if let Err(e) = dbb_config::update(&path, change) {
        log::warn!("microphone popover: cannot write top_bar.microphone_hidden: {e}");
    }
}

/// Adds the image name to `top_bar.microphone_ignore` (or takes it off): one small atomic write, the file read again first
/// so a list edited elsewhere keeps its other names. The service takes the written list at once, so the dot follows
/// without waiting for the settings watch.
fn save_ignore(image: &str, ignore: bool) {
    let Some(path) = dbb_config::settings_path() else {
        return;
    };
    let mut written = None;
    let change = |s: &mut dbb_config::Settings| {
        let list = crate::microphone::ignore_with(&s.top_bar.microphone_ignore, image, ignore);
        s.top_bar.microphone_ignore = list.clone();
        written = Some(list);
    };
    match dbb_config::update(&path, change) {
        Ok(_) => {
            if let Some(list) = written {
                mic::set_ignore(list);
            }
        }
        Err(e) => log::warn!("microphone popover: cannot write top_bar.microphone_ignore: {e}"),
    }
}
