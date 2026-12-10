//! The settings watch (docs/shell-design.md 7.1): a change-notification handle on the settings folder sits in the
//! UI's wait set; a signal re-reads the file and applies the difference. No polling.

use std::os::windows::ffi::OsStrExt;

use dbb_config::Settings;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::{
            FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        },
    },
};

/// What a set of changed keys asks the UI to redo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Apply {
    /// Which bars exist (a bar was switched on or off, or the dock's monitor rule changed).
    pub bars: bool,
    /// Sizes and reservations (heights, icon size, gaps, `dock.space`).
    pub layout: bool,
    /// The glass look (`glass.*`).
    pub look: bool,
}

impl Apply {
    #[cfg(test)]
    fn any(&self) -> bool {
        self.bars || self.layout || self.look
    }
}

/// What a set of changed keys asks of the live state that is not a layout or a look (docs/settings-presets.md 1.2, the
/// "hook" column): `plan` has nothing for these keys, `App::apply_settings` runs the hooks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hooks {
    /// `accent.*`: the accent colour and the highlights are resolved again and the users draw again.
    pub accent: bool,
    /// `motion.*`: the dock and the tray rows take the animations switch and the speed.
    pub motion: bool,
    /// `dock.bounce`: the docks take it for the next app that starts.
    pub bounce: bool,
    /// `dock.hover_previews`: the docks take it; off, an open hover preview closes.
    pub hover_previews: bool,
    /// `dock.reveal_zone_px`: only the band of the reveal trigger changes height; nothing is laid out.
    pub reveal_zone: bool,
    /// `switcher.*`: the Alt+Tab hook is wanted or not, and stays over fullscreen apps or not.
    pub switcher: bool,
    /// `apps.admin_windows`: the admin helper is started and connected, or dropped (`docs/window-switching.md` 2.8).
    pub admin_windows: bool,
    /// `launcher.*` (and `dock.pinned`, which the launcher's pins copy while `launcher.pinned` is absent): the launcher's
    /// workers, history and pins follow, and the Win key machine and the Start click are switched.
    pub launcher: bool,
    /// `dock.jump_lists` and `dock.jump_list_items`: the icon menu's jump list worker takes them (`dock::menus`).
    pub jump_options: bool,
    /// `hot_corners.*`: the corner windows are made, moved or destroyed (`corners::Corners::apply`).
    pub hot_corners: bool,
}

/// The [`Hooks`] for `keys` (dotted keys of `dbb_config::changed_keys`).
pub fn hooks(keys: &[String]) -> Hooks {
    Hooks {
        accent: keys.iter().any(|k| k.starts_with("accent.")),
        motion: keys.iter().any(|k| k.starts_with("motion.")),
        bounce: keys.iter().any(|k| k == "dock.bounce"),
        hover_previews: keys.iter().any(|k| k == "dock.hover_previews"),
        reveal_zone: keys.iter().any(|k| k == "dock.reveal_zone_px"),
        switcher: keys.iter().any(|k| k.starts_with("switcher.")),
        admin_windows: keys.iter().any(|k| k == "apps.admin_windows"),
        launcher: keys
            .iter()
            .any(|k| k.starts_with("launcher.") || k == "dock.pinned"),
        jump_options: keys
            .iter()
            .any(|k| k == "dock.jump_lists" || k == "dock.jump_list_items"),
        hot_corners: keys.iter().any(|k| k.starts_with("hot_corners.")),
    }
}

/// Keys of `dbb_config::changed_keys` (dotted, `dock.icon_px`) to what to redo. Keys that nothing in the skeleton
/// reads (clock, pins, hover effect, labels) change nothing yet; W6 to W7 add theirs here.
pub fn plan(keys: &[String]) -> Apply {
    let mut a = Apply::default();
    for k in keys {
        match k.as_str() {
            "top_bar.enabled" | "dock.enabled" | "dock.monitor" | "monitors" => a.bars = true,
            "top_bar.scale" | "dock.scale" | "top_bar.height_px" | "dock.height_px"
            | "dock.icon_px" | "dock.gap_px" | "dock.padding_px" | "dock.bottom_gap_px"
            | "dock.space" => a.layout = true,
            // The dock's content (W7a): items, hover effect, labels. The dock rebuilds in the layout pass.
            "dock.pinned" | "dock.hover_effect" | "dock.magnification" | "dock.label"
            | "dock.show_running" | "dock.start_button" => a.layout = true,
            // The trailing group (docs/dock-extras.md 2.1): the stacks, the Recycle Bin and how many items a stack shows.
            "dock.stacks" | "dock.recycle_bin" | "dock.stack_items" => a.layout = true,
            // The label's look: its size and gap change the room above the icons, so the dock lays out again.
            "dock.label_weight"
            | "dock.label_px"
            | "dock.label_shadow"
            | "dock.label_style"
            | "dock.label_offset_px" => a.layout = true,
            // The dock's look (docs/settings-presets.md 1.2): the corner radius and the magnify spread change the
            // metrics and the window's width, the indicator's style and colour what the layout pass draws.
            "dock.corner_radius"
            | "dock.indicator_style"
            | "dock.indicator_color"
            | "dock.magnify_spread" => a.layout = true,
            // The glass strip behind the top bar: the piece appears or goes in the layout pass, its opacity is part of the
            // top bar's look.
            // Crossing 0 % adds or removes the piece, so the opacity needs the layout pass too.
            "top_bar.background" | "top_bar.background_opacity" => {
                a.layout = true;
                a.look = true
            }
            // The plates behind single elements are glass pieces too: they appear or go in the layout pass. They change
            // no look (the opacity is the strip's, above), so the bars' look is not applied again.
            _ if k.starts_with("top_bar.item_background.") => a.layout = true,
            // What the media item shows beside the title (the artist, the cover): the bars lay out again; `top_bar.media`
            // itself starts or stops the media service (`App::sync_media`).
            "top_bar.media_artist" | "top_bar.media_cover" | "top_bar.media_volume" => {
                a.layout = true
            }
            _ if k.starts_with("glass.") => a.look = true,
            _ => {}
        }
    }
    // A change of the bar set is laid out after the bars exist.
    a.layout |= a.bars;
    a
}

/// The folder handle. Dropping it closes the notification.
pub struct SettingsWatch {
    handle: HANDLE,
}

impl SettingsWatch {
    /// Watches the settings folder (created when missing, so the first file written there wakes us) for file
    /// creation, rename and writes. `None` when the folder or the notification is unavailable: settings then load once
    /// and never change.
    pub fn new() -> Option<Self> {
        let dir = dbb_config::settings_dir()?;
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::warn!("settings folder {}: {e}; no settings watch", dir.display());
            return None;
        }
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated and outlives the call.
        let handle = unsafe {
            FindFirstChangeNotificationW(
                PCWSTR(wide.as_ptr()),
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        };
        match handle {
            Ok(h) => Some(Self { handle: h }),
            Err(e) => {
                log::warn!(
                    "FindFirstChangeNotificationW({}): {e}; no settings watch",
                    dir.display()
                );
                None
            }
        }
    }

    /// For the wait set.
    pub fn handle(&self) -> HANDLE {
        self.handle
    }

    /// The handle signalled: re-arm it, re-read the file and return the keys that changed (empty: another file in the
    /// folder, or nothing differs). A bad file keeps `current` and is logged.
    pub fn on_signal(&self, current: &mut Settings) -> Vec<String> {
        // SAFETY: the handle is ours and valid while `self` lives.
        if let Err(e) = unsafe { FindNextChangeNotification(self.handle) } {
            log::warn!("FindNextChangeNotification: {e}");
        }
        reload(current)
    }
}

/// `dbb_config::reload` of the settings file with its warnings and errors logged.
pub fn reload(current: &mut Settings) -> Vec<String> {
    let Some(path) = dbb_config::settings_path() else {
        return Vec::new();
    };
    match dbb_config::reload(&path, current) {
        Ok(keys) => {
            if !keys.is_empty() {
                log::info!("settings changed: {}", keys.join(", "));
            }
            keys
        }
        Err(e) => {
            log::warn!("settings not applied: {e}");
            Vec::new()
        }
    }
}

/// The settings at start: the file; the release defaults when it is missing (the first start writes them to it); the
/// code defaults when it is broken. Warnings are logged.
pub fn load_initial() -> Settings {
    let Some(path) = dbb_config::settings_path() else {
        return Settings::default();
    };
    match dbb_config::load_or_seed(&path) {
        Ok(p) => {
            for w in &p.warnings {
                log::warn!("settings: {w}");
            }
            p.settings
        }
        Err(e) => {
            log::warn!("settings not read, using the defaults: {e}");
            Settings::default()
        }
    }
}

impl Drop for SettingsWatch {
    fn drop(&mut self) {
        // SAFETY: created by `FindFirstChangeNotificationW` and not used again.
        unsafe {
            if FindCloseChangeNotification(self.handle).is_err() {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(test)]
mod tests;
