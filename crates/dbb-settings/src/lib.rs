//! The settings window of desktop-but-better (docs/visual-design.md 5): the pure parts plus, on Windows, the window.
//!
//! The pure parts are the pages, the row table that ties every control to a key of `settings.json`, the working copy
//! with its queue of edits, the pinned-apps list operations and the model of the Presets page. No window, no GPU, no
//! `windows` crate: they are tested on any OS. The window (winit, egui, wgpu) is Windows only; the binaries are thin
//! and call [`app::run`] with their [`Flavor`].

pub mod model;
pub mod page;
pub mod pins;
pub mod presets;
pub mod rows;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod gfx;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod logger;
#[cfg(windows)]
mod os;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod shadow_win;
#[cfg(windows)]
mod single;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod wallpaper;
#[cfg(windows)]
mod watch;

/// Which settings app is running. The two can be open side by side, so each has its own window class (how a second
/// launch finds the first), single-instance mutex and log file. `Classic` keeps the names `dbb-settings.exe` has always
/// had (docs/settings-glass.md 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Classic,
    Glass,
}

impl Flavor {
    /// The window class.
    pub fn class_name(self) -> &'static str {
        match self {
            Flavor::Classic => "DesktopButBetter.Settings",
            Flavor::Glass => "DesktopButBetter.SettingsGlass",
        }
    }

    /// The name of the single-instance mutex.
    pub fn mutex(self) -> &'static str {
        match self {
            Flavor::Classic => "Local\\desktop-but-better.settings",
            Flavor::Glass => "Local\\desktop-but-better.settings-glass",
        }
    }

    /// The name of the exe without `.exe`; also the log file's stem (`<name>.log`).
    pub fn log_name(self) -> &'static str {
        match self {
            Flavor::Classic => "dbb-settings",
            Flavor::Glass => "dbb-settings-glass",
        }
    }

    /// The other app: the one "Open the other settings window" starts.
    pub fn other(self) -> Flavor {
        match self {
            Flavor::Classic => Flavor::Glass,
            Flavor::Glass => Flavor::Classic,
        }
    }

    /// The file name of the exe (`dbb-settings.exe`).
    pub fn exe_name(self) -> String {
        format!("{}.exe", self.log_name())
    }
}

#[cfg(test)]
mod tests {
    use super::Flavor;

    #[test]
    fn the_other_flavor_and_the_exe_names() {
        assert_eq!(Flavor::Classic.other(), Flavor::Glass);
        assert_eq!(Flavor::Glass.other(), Flavor::Classic);
        assert_eq!(Flavor::Classic.exe_name(), "dbb-settings.exe");
        assert_eq!(Flavor::Glass.exe_name(), "dbb-settings-glass.exe");
    }
}
