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
            // The label's look: its size and gap change the room above the icons, so the dock lays out again.
            "dock.label_weight"
            | "dock.label_px"
            | "dock.label_shadow"
            | "dock.label_style"
            | "dock.label_offset_px" => a.layout = true,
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

/// The settings at start: the file, or the defaults when it is missing or broken. Warnings are logged.
pub fn load_initial() -> Settings {
    let Some(path) = dbb_config::settings_path() else {
        return Settings::default();
    };
    match dbb_config::load(&path) {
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
mod tests {
    use super::*;
    use dbb_config::{atomic_write, changed_keys, load};

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_bar_switch_changes_the_bar_set_and_then_the_layout() {
        for k in [
            "top_bar.enabled",
            "dock.enabled",
            "dock.monitor",
            "monitors",
        ] {
            let a = plan(&keys(&[k]));
            assert!(a.bars && a.layout && !a.look, "{k}");
        }
    }

    #[test]
    fn sizes_relayout_and_glass_keys_restyle() {
        for k in [
            "top_bar.scale",
            "dock.scale",
            "top_bar.height_px",
            "dock.height_px",
            "dock.icon_px",
            "dock.gap_px",
            "dock.padding_px",
            "dock.bottom_gap_px",
            "dock.space",
        ] {
            assert_eq!(
                plan(&keys(&[k])),
                Apply {
                    layout: true,
                    ..Apply::default()
                },
                "{k}"
            );
        }
        assert_eq!(
            plan(&keys(&["glass.scheme", "glass.opacity"])),
            Apply {
                look: true,
                ..Apply::default()
            }
        );
    }

    /// `glass.mode` is a `glass.*` key: switching it re-applies the look, and the app's look pass tells every bar whether
    /// refraction is wanted (`App::sync_refraction`), so a toggle in the menu or the settings window takes effect live.
    #[test]
    fn switching_the_glass_mode_is_a_live_look_change() {
        assert_eq!(
            plan(&keys(&["glass.mode"])),
            Apply {
                look: true,
                ..Apply::default()
            }
        );
        // And it is a key of the file: an edit of `glass.mode` becomes exactly that key.
        let old = Settings::default();
        let mut new = old.clone();
        new.glass.mode = dbb_config::GlassMode::Refraction;
        assert_eq!(changed_keys(&old, &new), keys(&["glass.mode"]));
    }

    #[test]
    fn the_top_bar_background_places_its_glass_and_both_keys_restyle() {
        assert_eq!(
            plan(&keys(&["top_bar.background"])),
            Apply {
                layout: true,
                look: true,
                ..Apply::default()
            }
        );
        assert_eq!(
            plan(&keys(&["top_bar.background_opacity"])),
            Apply {
                layout: true,
                look: true,
                ..Apply::default()
            }
        );
    }

    #[test]
    fn each_element_background_is_a_live_layout_change_and_no_look_change() {
        for k in [
            "windows", "app", "clock", "tray", "volume", "network", "battery", "bell",
        ] {
            let key = format!("top_bar.item_background.{k}");
            assert_eq!(
                plan(&keys(&[key.as_str()])),
                Apply {
                    layout: true,
                    ..Apply::default()
                },
                "{key}"
            );
        }
    }

    #[test]
    fn keys_nobody_reads_yet_and_an_empty_list_apply_nothing() {
        assert!(!plan(&keys(&["clock.format", "start_at_signin"])).any());
        assert!(!plan(&[]).any());
    }

    #[test]
    fn the_dock_content_keys_relayout_the_dock() {
        for k in [
            "dock.pinned",
            "dock.hover_effect",
            "dock.magnification",
            "dock.label",
            "dock.show_running",
            "dock.start_button",
            "dock.label_weight",
            "dock.label_px",
            "dock.label_shadow",
            "dock.label_style",
            "dock.label_offset_px",
        ] {
            assert_eq!(
                plan(&keys(&[k])),
                Apply {
                    layout: true,
                    ..Apply::default()
                },
                "{k}"
            );
        }
    }

    /// The round trip W4a-1 promised: a file edit becomes changed keys, and the keys become an `Apply`.
    #[test]
    fn a_settings_file_edit_becomes_an_apply() {
        let dir = std::env::temp_dir().join(format!("dbb-shell-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        atomic_write(
            &path,
            r#"{"dock": {"icon_px": 64}, "glass": {"scheme": "dark"}}"#,
        )
        .unwrap();
        let old = Settings::default();
        let new = load(&path).unwrap().settings;
        let a = plan(&changed_keys(&old, &new));
        assert_eq!(
            a,
            Apply {
                bars: false,
                layout: true,
                look: true
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
