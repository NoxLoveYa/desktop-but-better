//! Per-app actions behind the dock icon menu and the top bar app menu (`docs/visual-design.md` 3), and the start-up sync
//! with the Windows taskbar pins (`docs/shell-design.md` 6.1, 6.4 and 9, W6b).
//!
//! Two layers. `plan` is pure: an `Action` plus the app (and, for "Hide others", the other apps) in, a list of `Step`s
//! out; it is unit-tested. `perform` runs the steps: calls into other processes are asynchronous (`PostMessageW`,
//! `ShowWindowAsync`), launches and Explorer run on a short-lived worker thread, and nothing waits on another app.
//! Only `Pin`/`Unpin` touch a file (`dock.pinned` through `dbb_config::update`, one small atomic write).
//!
//! `AppRef` and `WindowRef` are the minimal view of the W5 model this package needs. They are defined here because
//! `apps/mod.rs` did not exist when this was written; W14 builds them from `apps::Model` (a few field copies).
//!
//! Nothing calls this yet (W14 wires the menus, the first-start code of `app.rs` calls `import_pins_once`), hence the
//! module-wide `dead_code` allowance.
#![allow(dead_code)]

mod exec;
mod force_quit;
mod lnk;
mod pin_sync;
mod pins;
mod taskband;

use dbb_config::Pin;

pub use exec::{has_association, open_target, perform};
pub use pins::{find_pin, pin_from_app, process_env, reorder_app};

/// One window of an app, as the menus need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRef {
    /// `HWND` value.
    pub hwnd: isize,
    pub title: String,
    pub minimised: bool,
}

/// One running app (the dock icon or the top bar's front app).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppRef {
    pub aumid: Option<String>,
    /// Full path of the process image.
    pub image_path: Option<String>,
    /// Display name, used as `Pin::name`.
    pub name: Option<String>,
    /// Most recently active first: `windows[0]` is "the front window".
    pub windows: Vec<WindowRef>,
}

/// What a menu row asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Start the app again (6.1, W6b).
    NewWindow,
    /// Minimise every window of the app.
    Minimise,
    /// Minimise every window of every other app.
    HideOthers,
    /// `WM_CLOSE` to the front window.
    CloseWindow,
    /// `WM_CLOSE` to every window; never a kill.
    CloseAllWindows,
    /// Same steps as `CloseAllWindows` (the app decides whether it quits); the two rows have different labels.
    QuitApp,
    /// Terminate the processes that own the app's windows ("End task"); none for File Explorer (`force_quit.rs`).
    ForceQuit,
    /// Open the folder of the app's image and select it.
    ShowInExplorer,
    Pin,
    Unpin,
    /// A row of the dock menu's window list.
    ActivateWindow(isize),
}

/// How to start an app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// A file (exe, `.lnk`, document) with optional arguments; its folder is the working directory.
    Path { path: String, args: Option<String> },
    /// `shell:AppsFolder\<AUMID>`.
    AppsFolder(String),
}

/// One thing `perform` does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// `PostMessageW(hwnd, WM_CLOSE)`.
    Close(isize),
    /// Terminate the processes that own these windows, on a worker thread (the rule: `force_quit::kill_set`).
    ForceQuit(Vec<isize>),
    /// `ShowWindowAsync(hwnd, SW_MINIMIZE)`.
    Minimise(isize),
    /// `ShowWindowAsync(hwnd, SW_RESTORE)` when `restore`, then the raise of `apps::launch::activate` (the 6.1 rule for a click).
    Activate {
        hwnd: isize,
        restore: bool,
    },
    Launch(Launch),
    /// Open the folder of this file with it selected (`explorer.exe /select,`).
    Reveal(String),
    Pin(AppRef),
    Unpin(AppRef),
}

/// The start target of an app: its pin (path with arguments, else AUMID), else its AUMID, else its image path without
/// arguments [U: single-instance apps only activate their window].
pub fn launch_target(app: &AppRef, pins: &[Pin]) -> Option<Launch> {
    let from_pin = |p: &Pin| match (&p.path, &p.aumid) {
        (Some(path), _) => Some(Launch::Path {
            path: path.clone(),
            args: p.args.clone(),
        }),
        (None, Some(a)) => Some(Launch::AppsFolder(a.clone())),
        (None, None) => None,
    };
    if let Some(l) = find_pin(pins, app).and_then(from_pin) {
        return Some(l);
    }
    if let Some(a) = app.aumid.as_deref().filter(|a| !a.is_empty()) {
        return Some(Launch::AppsFolder(a.to_string()));
    }
    app.image_path
        .clone()
        .filter(|p| !p.is_empty())
        .map(|path| Launch::Path { path, args: None })
}

/// The path "Show in Explorer" selects: the image of the running app, else the pin's path.
fn reveal_target(app: &AppRef, pins: &[Pin]) -> Option<String> {
    app.image_path
        .clone()
        .filter(|p| !p.is_empty())
        .or_else(|| find_pin(pins, app).and_then(|p| p.path.clone()))
}

/// The steps for `action` on `app`. `others` are the other running apps (only "Hide others" reads them); `pins` is
/// `dock.pinned`. An action with nothing to do (no windows, no target) gives no steps.
pub fn plan(action: &Action, app: &AppRef, others: &[AppRef], pins: &[Pin]) -> Vec<Step> {
    let visible = |w: &&WindowRef| !w.minimised;
    match action {
        Action::NewWindow => launch_target(app, pins)
            .map(Step::Launch)
            .into_iter()
            .collect(),
        Action::Minimise => app
            .windows
            .iter()
            .filter(visible)
            .map(|w| Step::Minimise(w.hwnd))
            .collect(),
        Action::HideOthers => others
            .iter()
            .flat_map(|a| a.windows.iter().filter(visible))
            .map(|w| Step::Minimise(w.hwnd))
            .collect(),
        Action::CloseWindow => app
            .windows
            .first()
            .map(|w| Step::Close(w.hwnd))
            .into_iter()
            .collect(),
        Action::CloseAllWindows | Action::QuitApp => {
            app.windows.iter().map(|w| Step::Close(w.hwnd)).collect()
        }
        Action::ForceQuit
            if force_quit::is_explorer_app(app.aumid.as_deref(), app.image_path.as_deref()) =>
        {
            Vec::new()
        }
        Action::ForceQuit if app.windows.is_empty() => Vec::new(),
        Action::ForceQuit => vec![Step::ForceQuit(
            app.windows.iter().map(|w| w.hwnd).collect(),
        )],
        Action::ShowInExplorer => reveal_target(app, pins)
            .map(Step::Reveal)
            .into_iter()
            .collect(),
        Action::Pin => match find_pin(pins, app) {
            Some(_) => Vec::new(),
            None if pin_from_app(app).is_some() => vec![Step::Pin(app.clone())],
            None => Vec::new(),
        },
        Action::Unpin => find_pin(pins, app)
            .map(|_| Step::Unpin(app.clone()))
            .into_iter()
            .collect(),
        Action::ActivateWindow(hwnd) => {
            let restore = app
                .windows
                .iter()
                .find(|w| w.hwnd == *hwnd)
                .is_some_and(|w| w.minimised);
            vec![Step::Activate {
                hwnd: *hwnd,
                restore,
            }]
        }
    }
}

/// A row of the dock menu's window list: the window, its label, and whether it gets the check mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRow {
    pub hwnd: isize,
    pub label: String,
    pub active: bool,
}

/// The window list of the dock menu, in the app's order (most recent first). `foreground` is the foreground window;
/// the check goes on that window if it is one of the app's, else on none. An empty title shows the app name.
pub fn window_rows(app: &AppRef, foreground: isize) -> Vec<WindowRow> {
    app.windows
        .iter()
        .map(|w| WindowRow {
            hwnd: w.hwnd,
            label: if w.title.trim().is_empty() {
                app.name.clone().unwrap_or_default()
            } else {
                w.title.clone()
            },
            active: w.hwnd == foreground,
        })
        .collect()
}

/// Syncs `dock.pinned` with the Windows taskbar pins (`pin_sync.rs`): the real taskbar, the real settings file. Call at
/// every start, before the settings load (COM must be initialised: packaged apps are named by the apps folder). Logs
/// the outcome; returns it for the caller.
pub fn sync_pins() -> Option<pin_sync::Report> {
    let settings = dbb_config::settings_path()?;
    let windows = pin_sync::read_windows_pins(&process_env, &|aumid| {
        crate::top_bar::names::apps_folder_name(aumid)
    });
    match pin_sync::sync_file(&settings, windows.as_deref()) {
        Ok(Some(r)) => {
            log::info!(
                "pin sync: {} added, {} removed{}; dock pins before: {:?}; after: {:?}",
                r.sync.added,
                r.sync.removed,
                if r.sync.reordered {
                    ", put in Windows' order"
                } else {
                    ""
                },
                r.before,
                r.after
            );
            Some(r)
        }
        Ok(None) => {
            log::warn!("pin sync: the taskbar pins could not be read, dock.pinned is unchanged");
            None
        }
        Err(e) => {
            log::warn!("pin sync: {e}");
            None
        }
    }
}

/// Plans and performs in one go, with the real settings file. Returns the steps (for tests and logging).
pub fn run(action: &Action, app: &AppRef, others: &[AppRef], pins: &[Pin]) -> Vec<Step> {
    let steps = plan(action, app, others, pins);
    perform(&steps, dbb_config::settings_path().as_deref());
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(hwnd: isize, title: &str, minimised: bool) -> WindowRef {
        WindowRef {
            hwnd,
            title: title.into(),
            minimised,
        }
    }

    fn app(aumid: Option<&str>, path: Option<&str>, windows: Vec<WindowRef>) -> AppRef {
        AppRef {
            aumid: aumid.map(Into::into),
            image_path: path.map(Into::into),
            name: Some("Notes".into()),
            windows,
        }
    }

    fn notes() -> AppRef {
        app(
            None,
            Some(r"C:\n\notes.exe"),
            vec![
                win(3, "b.txt", false),
                win(2, "a.txt", true),
                win(1, "", false),
            ],
        )
    }

    #[test]
    fn minimise_takes_the_visible_windows_of_this_app() {
        assert_eq!(
            plan(&Action::Minimise, &notes(), &[], &[]),
            [Step::Minimise(3), Step::Minimise(1)]
        );
    }

    #[test]
    fn hide_others_takes_every_visible_window_of_the_other_apps_and_none_of_this_one() {
        let other = app(
            None,
            Some(r"C:\o.exe"),
            vec![win(10, "x", false), win(11, "y", true)],
        );
        let third = app(Some("T!A"), None, vec![win(20, "z", false)]);
        assert_eq!(
            plan(&Action::HideOthers, &notes(), &[other, third], &[]),
            [Step::Minimise(10), Step::Minimise(20)]
        );
        assert!(plan(&Action::HideOthers, &notes(), &[], &[]).is_empty());
    }

    #[test]
    fn close_window_is_the_front_window_and_close_all_is_every_window() {
        assert_eq!(
            plan(&Action::CloseWindow, &notes(), &[], &[]),
            [Step::Close(3)]
        );
        let all = [Step::Close(3), Step::Close(2), Step::Close(1)];
        assert_eq!(plan(&Action::CloseAllWindows, &notes(), &[], &[]), all);
        assert_eq!(plan(&Action::QuitApp, &notes(), &[], &[]), all);
        let none = app(None, Some("p"), Vec::new());
        assert!(plan(&Action::CloseWindow, &none, &[], &[]).is_empty());
        assert!(plan(&Action::QuitApp, &none, &[], &[]).is_empty());
    }

    #[test]
    fn force_quit_takes_every_window_of_a_running_app_but_never_explorer() {
        assert_eq!(
            plan(&Action::ForceQuit, &notes(), &[], &[]),
            [Step::ForceQuit(vec![3, 2, 1])]
        );
        assert!(plan(
            &Action::ForceQuit,
            &app(None, Some(r"C:\n\notes.exe"), Vec::new()),
            &[],
            &[]
        )
        .is_empty());
        let explorer = app(
            Some("Microsoft.Windows.Explorer"),
            Some(r"C:\Windows\explorer.exe"),
            vec![win(1, "C:\\", false)],
        );
        assert!(plan(&Action::ForceQuit, &explorer, &[], &[]).is_empty());
        let by_image = app(
            None,
            Some(r"C:\Windows\explorer.exe"),
            vec![win(1, "C:\\", false)],
        );
        assert!(plan(&Action::ForceQuit, &by_image, &[], &[]).is_empty());
    }

    #[test]
    fn new_window_prefers_the_pin_then_the_aumid_then_the_image() {
        let pinned = Pin {
            path: Some(r"C:\n\notes.exe".into()),
            args: Some("--new".into()),
            ..Pin::default()
        };
        assert_eq!(
            plan(&Action::NewWindow, &notes(), &[], &[pinned]),
            [Step::Launch(Launch::Path {
                path: r"C:\n\notes.exe".into(),
                args: Some("--new".into())
            })]
        );
        let uwp = app(
            Some("Pkg!App"),
            Some(r"C:\Program Files\WindowsApps\a.exe"),
            vec![win(1, "t", false)],
        );
        assert_eq!(
            plan(&Action::NewWindow, &uwp, &[], &[]),
            [Step::Launch(Launch::AppsFolder("Pkg!App".into()))]
        );
        assert_eq!(
            plan(&Action::NewWindow, &notes(), &[], &[]),
            [Step::Launch(Launch::Path {
                path: r"C:\n\notes.exe".into(),
                args: None
            })]
        );
        // A pin by AUMID only starts through the apps folder, whatever the window's image says.
        let aumid_pin = Pin {
            aumid: Some("Pkg!App".into()),
            ..Pin::default()
        };
        assert_eq!(
            plan(&Action::NewWindow, &uwp, &[], &[aumid_pin]),
            [Step::Launch(Launch::AppsFolder("Pkg!App".into()))]
        );
        assert!(plan(&Action::NewWindow, &app(None, None, Vec::new()), &[], &[]).is_empty());
    }

    #[test]
    fn show_in_explorer_needs_a_file() {
        assert_eq!(
            plan(&Action::ShowInExplorer, &notes(), &[], &[]),
            [Step::Reveal(r"C:\n\notes.exe".into())]
        );
        let uwp = app(Some("Pkg!App"), None, Vec::new());
        assert!(plan(&Action::ShowInExplorer, &uwp, &[], &[]).is_empty());
        let pin = Pin {
            aumid: Some("Pkg!App".into()),
            path: Some(r"C:\p\p.lnk".into()),
            ..Pin::default()
        };
        assert_eq!(
            plan(&Action::ShowInExplorer, &uwp, &[], &[pin]),
            [Step::Reveal(r"C:\p\p.lnk".into())]
        );
    }

    #[test]
    fn pin_and_unpin_depend_on_whether_the_app_is_pinned() {
        let a = notes();
        let pin = Pin {
            path: Some(r"c:\N\NOTES.exe".into()),
            ..Pin::default()
        };
        assert_eq!(plan(&Action::Pin, &a, &[], &[]), [Step::Pin(a.clone())]);
        assert!(plan(&Action::Pin, &a, &[], std::slice::from_ref(&pin)).is_empty());
        assert!(plan(&Action::Unpin, &a, &[], &[]).is_empty());
        assert_eq!(plan(&Action::Unpin, &a, &[], &[pin]), [Step::Unpin(a)]);
        // No identity, nothing to pin.
        assert!(plan(&Action::Pin, &app(None, None, Vec::new()), &[], &[]).is_empty());
    }

    #[test]
    fn activate_restores_only_a_minimised_window() {
        assert_eq!(
            plan(&Action::ActivateWindow(2), &notes(), &[], &[]),
            [Step::Activate {
                hwnd: 2,
                restore: true
            }]
        );
        assert_eq!(
            plan(&Action::ActivateWindow(3), &notes(), &[], &[]),
            [Step::Activate {
                hwnd: 3,
                restore: false
            }]
        );
    }

    #[test]
    fn window_list_checks_the_foreground_window_and_names_untitled_ones_after_the_app() {
        let rows = window_rows(&notes(), 3);
        assert_eq!(
            rows.iter().map(|r| r.active).collect::<Vec<_>>(),
            [true, false, false]
        );
        assert_eq!(
            rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
            ["b.txt", "a.txt", "Notes"]
        );
        assert!(window_rows(&notes(), 99).iter().all(|r| !r.active));
    }
}
