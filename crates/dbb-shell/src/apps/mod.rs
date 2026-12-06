//! The running-apps model (docs/shell-design.md 6.2, package W5) and the contract types the dock, the top bar and the
//! app actions build on.
//!
//! - [`model::Model`] is pure: [`model::Event`]s in, a sorted list of [`AppInfo`] and the front app per monitor out.
//! - [`hook::Tracker`] owns the OS side on the UI thread: the shell hook window, the WinEvent hooks, the start-up scan.
//!   It turns what the system reports into model events and posts one message to a window of the caller's choice
//!   when there is something to process (no polling; the only timer is the caller's one-shot for
//!   [`hook::Tracker::next_timeout_ms`]).
//! - [`identity`] says which app a window belongs to (AUMID, else image path) and reads the facts of a window.
//!
//! Wiring (done by the package that owns `app.rs`): `Tracker::start(app_hwnd, WM_APP_APPS)`, on that message call
//! `Tracker::process()` and redraw what the returned [`Delta`] names; on `TaskbarCreated` call
//! `Tracker::on_taskbar_created()`; after a launch call `Tracker::launched(id)`; arm a one-shot timer with
//! `Tracker::next_timeout_ms()` after every call and run `Tracker::on_deadline()` when it fires.

// Nothing outside this module consumes the model until the dock and the top bar are wired (W7a, W7b).
#![allow(dead_code)]

pub mod hook;
pub mod icons;
pub mod identity;
pub mod launch;
pub mod model;
pub mod pending;

#[allow(unused_imports)]
pub use hook::Tracker;
#[allow(unused_imports)]
pub use model::{Candidate, Event, Facts, Model};

/// A top-level window (`HWND` as an integer).
pub type Hwnd = isize;
/// Milliseconds on a monotonic clock the caller supplies (the model never reads a clock).
pub type Ms = u64;

/// How long the dock icon of a launched app may bounce before the model gives up waiting for its first window
/// (docs/shell-design.md 6.1, [U: tune]).
pub const STARTING_MS: Ms = 10_000;

/// The AppUserModelID of File Explorer's taskbar pin (the case Windows writes it in).
pub const EXPLORER_AUMID: &str = "Microsoft.Windows.Explorer";

/// Which app a window belongs to. Windows of one app are grouped under one id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AppId {
    /// The window's AppUserModelID, lower-cased.
    Aumid(String),
    /// The process image path, lower-cased.
    Path(String),
    /// Neither could be read (a protected process): the window still shows, grouped by its process.
    Process(u32),
}

impl AppId {
    /// From an AUMID; `None` when it is empty.
    pub fn from_aumid(aumid: &str) -> Option<AppId> {
        let a = aumid.trim();
        (!a.is_empty()).then(|| AppId::Aumid(a.to_lowercase()))
    }

    /// From an image path; `None` when it is empty. `/` counts as `\`, case is ignored. A Squirrel versioned folder
    /// (`...\Discord\app-1.0.9271\Discord.exe`) counts as the stub in its parent (`...\Discord\Discord.exe`), which
    /// is what a pin and the Start menu point at: the window and the pin are one app.
    pub fn from_path(path: &str) -> Option<AppId> {
        let p = path.trim();
        (!p.is_empty()).then(|| {
            AppId::Path(without_squirrel_version(
                &p.replace('/', "\\").to_lowercase(),
            ))
        })
    }

    /// File Explorer, as its taskbar pin names it (`Microsoft.Windows.Explorer`, which the pin import writes). Its
    /// folder windows (class `CabinetWClass`, process `explorer.exe`) report no AUMID of their own, so the identity
    /// layer gives them this one (`identity::resolve`) and a pin by AUMID or by `explorer.exe` finds them.
    pub fn explorer() -> AppId {
        AppId::Aumid(EXPLORER_AUMID.to_lowercase())
    }

    /// Whether `path` is the image of the Windows shell, `explorer.exe` in any folder (either slash, any case).
    pub fn is_explorer_image(path: &str) -> bool {
        path.trim()
            .rsplit(['\\', '/'])
            .next()
            .is_some_and(|f| f.eq_ignore_ascii_case("explorer.exe"))
    }

    /// A stable text form (`aumid:...`, `path:...`, `pid:...`).
    pub fn key(&self) -> String {
        match self {
            AppId::Aumid(a) => format!("aumid:{a}"),
            AppId::Path(p) => format!("path:{p}"),
            AppId::Process(pid) => format!("pid:{pid}"),
        }
    }

    /// The inverse of [`AppId::key`]; the value is normalised again.
    pub fn parse_key(key: &str) -> Option<AppId> {
        if let Some(a) = key.strip_prefix("aumid:") {
            AppId::from_aumid(a)
        } else if let Some(p) = key.strip_prefix("path:") {
            AppId::from_path(p)
        } else {
            key.strip_prefix("pid:")?.parse().ok().map(AppId::Process)
        }
    }
}

/// Drops the `app-<version>` folder that directly holds the image (lower-case `\` path in, same out).
fn without_squirrel_version(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('\\').collect();
    if parts.len() >= 3 {
        let dir = parts[parts.len() - 2];
        let version = dir.strip_prefix("app-").unwrap_or("");
        if !version.is_empty()
            && version.starts_with(|c: char| c.is_ascii_digit())
            && version.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            parts.remove(parts.len() - 2);
        }
    }
    parts.join("\\")
}

/// One window of an app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub hwnd: Hwnd,
    pub title: String,
    /// Device name of the monitor the window is on (`\\.\DISPLAY1`, as `monitors::MonitorDesc::device`); empty when
    /// unknown.
    pub monitor: String,
    pub minimized: bool,
    /// Flashing (`HSHELL_FLASH`) and not activated since.
    pub attention: bool,
    /// The system's foreground window.
    pub foreground: bool,
}

/// A running (or starting) app, as the dock shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub id: AppId,
    /// Most recently active first: `windows[0]` is the window a click activates. Empty while the app only
    /// `starting`.
    pub windows: Vec<WindowInfo>,
    /// One of its windows is the foreground window.
    pub foreground: bool,
    /// One of its windows flashes.
    pub attention: bool,
    /// Launched by us and no window yet: the dock icon bounces.
    pub starting: bool,
}

impl AppInfo {
    /// Has at least one window.
    pub fn is_running(&self) -> bool {
        !self.windows.is_empty()
    }
}

/// The front app of one monitor: the most recently active, not minimised window on it (top bar, 6.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Front {
    pub app: AppId,
    pub hwnd: Hwnd,
    pub title: String,
}

/// What an event changed, so each consumer redraws only when it must.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    /// The dock's view changed: apps appeared or went, window counts, foreground, attention, starting.
    pub dock: bool,
    /// The front app or its title changed on some monitor.
    pub front: bool,
}

impl Delta {
    pub fn any(self) -> bool {
        self.dock || self.front
    }

    pub fn merge(&mut self, other: Delta) {
        self.dock |= other.dock;
        self.front |= other.front;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_normalised() {
        assert_eq!(
            AppId::from_aumid("  Microsoft.Windows.Explorer "),
            Some(AppId::Aumid("microsoft.windows.explorer".into()))
        );
        assert_eq!(AppId::from_aumid("  "), None);
        assert_eq!(
            AppId::from_path("C:/Program Files/App.EXE"),
            Some(AppId::Path("c:\\program files\\app.exe".into()))
        );
        assert_eq!(AppId::from_path(""), None);
    }

    #[test]
    fn a_squirrel_version_folder_is_the_same_app_as_its_stub() {
        let window =
            AppId::from_path(r"C:\Users\Me\AppData\Local\Discord\app-1.0.9271\Discord.exe");
        let pin = AppId::from_path(r"C:\Users\Me\AppData\Local\Discord\Discord.exe");
        assert_eq!(window, pin);
        // Only a version folder directly above the image counts.
        for p in [
            r"c:\a\app-x\b.exe",
            r"c:\a\app-\b.exe",
            r"c:\a\app-1.0\sub\b.exe",
            r"app-1.0\b.exe",
            r"c:\a\myapp-1.0\b.exe",
        ] {
            assert_eq!(AppId::from_path(p), Some(AppId::Path(p.to_string())), "{p}");
        }
    }

    #[test]
    fn explorer_has_one_id_and_its_image_is_recognised_in_any_spelling() {
        assert_eq!(
            AppId::explorer(),
            AppId::from_aumid("Microsoft.Windows.Explorer").unwrap()
        );
        for p in [
            r"C:\Windows\explorer.exe",
            "c:/windows/Explorer.EXE",
            r"\\?\C:\Windows\EXPLORER.EXE",
            "explorer.exe",
            " C:\\Windows\\explorer.exe ",
        ] {
            assert!(AppId::is_explorer_image(p), "{p}");
        }
        for p in [
            "",
            r"C:\Windows\notexplorer.exe",
            r"C:\x\explorer.exe.bak",
            r"C:\explorer.exe\other.exe",
            r"C:\Windows\explorer",
        ] {
            assert!(!AppId::is_explorer_image(p), "{p}");
        }
    }

    #[test]
    fn keys_round_trip() {
        for id in [
            AppId::Aumid("a.b!c".into()),
            AppId::Path("c:\\x\\y.exe".into()),
            AppId::Process(42),
        ] {
            assert_eq!(AppId::parse_key(&id.key()), Some(id));
        }
        assert_eq!(AppId::parse_key("nonsense"), None);
        assert_eq!(AppId::parse_key("pid:x"), None);
        assert_eq!(AppId::parse_key("aumid:"), None);
    }

    #[test]
    fn deltas_merge() {
        let mut d = Delta::default();
        assert!(!d.any());
        d.merge(Delta {
            dock: true,
            front: false,
        });
        d.merge(Delta {
            dock: false,
            front: true,
        });
        assert_eq!(
            d,
            Delta {
                dock: true,
                front: true
            }
        );
    }
}
