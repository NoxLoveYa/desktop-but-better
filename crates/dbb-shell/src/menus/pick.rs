//! What a picked row does: the menu's context, the settings edits and the outcomes.

use dbb_config::{DockSpace, GlassMode, HoverEffect, Pin, Scheme, Settings, SettingsApp};
use std::cell::Cell;
use std::path::{Path, PathBuf};

use crate::actions::{self, Action, AppRef, Step};
use crate::msgs;
use crate::popover;

use super::open::DBB_ANCHOR;
use super::{AppCmd, Cmd, Page, PRESETS, SCHEMES};

// --- picks -------------------------------------------------------------------------------------------------------------

/// The app a menu's rows act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppCtx {
    pub app: AppRef,
    /// The other running apps ("Hide others").
    pub others: Vec<AppRef>,
    /// The top bar's front window: "Minimise" and "Close window" act on it alone. `None` in the dock menu.
    pub window: Option<isize>,
}

/// What the open menu is about; kept from [`build`] until the pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ctx {
    Dbb,
    DockEmpty,
    App(AppCtx),
    Dock(AppCtx),
}

/// A change of `settings.json` a row asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Appearance(f32),
    Scheme(Scheme),
    HoverEffect(HoverEffect),
    GlassMode(GlassMode),
    DockSpace(DockSpace),
    StartButton(bool),
}

/// What a picked row does.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Steps(Vec<Step>),
    Edit(Edit),
    OpenSettings(Page),
    /// The About popover, under the monogram the dbb menu was opened from.
    About,
    /// Exit code 3: the guard starts a new UI.
    Restart,
    /// Quit all through the guard link.
    Quit,
    /// `DBB_REVEAL_TASKBAR` through the guard link.
    RevealTaskbar,
    None,
}

/// The effect of the row `id` of the menu `ctx` opened for, with the settings as they are now.
pub fn resolve(id: u32, ctx: &Ctx, settings: &Settings) -> Outcome {
    let Some(cmd) = Cmd::from_id(id) else {
        return Outcome::None;
    };
    let pins = &settings.dock.pinned;
    match (cmd, ctx) {
        (Cmd::OpenSettings(p), _) => Outcome::OpenSettings(p),
        (Cmd::About, Ctx::Dbb) => Outcome::About,
        (Cmd::Restart, Ctx::Dbb) => Outcome::Restart,
        (Cmd::Quit, Ctx::Dbb) => Outcome::Quit,
        (Cmd::RevealTaskbar, Ctx::Dbb) => Outcome::RevealTaskbar,
        (Cmd::Preset(i), _) => Outcome::Edit(Edit::Appearance(PRESETS[i].0)),
        (Cmd::Scheme(i), _) => Outcome::Edit(Edit::Scheme(SCHEMES[i].0)),
        (Cmd::Magnification, _) => {
            let on = settings.dock.hover_effect == HoverEffect::Magnify;
            Outcome::Edit(Edit::HoverEffect(if on {
                HoverEffect::None
            } else {
                HoverEffect::Magnify
            }))
        }
        (Cmd::Refraction, _) => {
            let on = settings.glass.mode == GlassMode::Refraction;
            Outcome::Edit(Edit::GlassMode(if on {
                GlassMode::Dwm
            } else {
                GlassMode::Refraction
            }))
        }
        // On: autohide. Off: back to the strip (also from `overlay`, which the settings window sets: the row is "Hide
        // automatically", checked only for autohide).
        (Cmd::HideAutomatically, Ctx::DockEmpty) => {
            let on = settings.dock.space == DockSpace::Autohide;
            Outcome::Edit(Edit::DockSpace(if on {
                DockSpace::Reserve
            } else {
                DockSpace::Autohide
            }))
        }
        (Cmd::StartButton, Ctx::DockEmpty) => {
            Outcome::Edit(Edit::StartButton(!settings.dock.start_button))
        }
        (Cmd::App(c), Ctx::App(a) | Ctx::Dock(a)) => Outcome::Steps(app_steps(c, a, pins)),
        (Cmd::Window(i), Ctx::Dock(a)) => match a.app.windows.get(i) {
            Some(w) => Outcome::Steps(actions::plan(
                &Action::ActivateWindow(w.hwnd),
                &a.app,
                &[],
                pins,
            )),
            None => Outcome::None,
        },
        _ => Outcome::None,
    }
}

fn app_steps(cmd: AppCmd, a: &AppCtx, pins: &[Pin]) -> Vec<Step> {
    match (cmd, a.window) {
        (AppCmd::Minimise, Some(w)) => vec![Step::Minimise(w)],
        (AppCmd::CloseWindow, Some(w)) => vec![Step::Close(w)],
        _ => actions::plan(&cmd.action(), &a.app, &a.others, pins),
    }
}

/// `edit` applied to `settings`.
pub fn apply_edit(edit: &Edit, settings: &mut Settings) {
    match *edit {
        Edit::Appearance(v) => settings.glass.appearance = v,
        Edit::Scheme(s) => settings.glass.scheme = s,
        Edit::HoverEffect(h) => settings.dock.hover_effect = h,
        Edit::GlassMode(m) => settings.glass.mode = m,
        Edit::DockSpace(s) => settings.dock.space = s,
        Edit::StartButton(on) => settings.dock.start_button = on,
    }
}

/// Does what `outcome` says. Settings go through `dbb_config::update` (one small atomic write; the settings watch
/// applies it like any other edit); steps through `actions::perform`.
pub fn perform(outcome: Outcome) {
    match outcome {
        Outcome::Steps(steps) => actions::perform(&steps, dbb_config::settings_path().as_deref()),
        Outcome::Edit(edit) => match dbb_config::settings_path() {
            Some(path) => {
                if let Err(e) = dbb_config::update(&path, |s| apply_edit(&edit, s)) {
                    log::warn!("menu: cannot write the settings: {e}");
                }
            }
            None => log::warn!("menu: no settings file (LOCALAPPDATA is not set)"),
        },
        Outcome::OpenSettings(page) => launch_settings(page),
        Outcome::About => match DBB_ANCHOR.with(Cell::get) {
            Some(anchor) => popover::submit(popover::Request::About { anchor }),
            None => {
                log::warn!("menu: About without a dbb menu anchor");
                crate::popup::return_handover(); // no popover follows: the foreground goes back to the user's window
            }
        },
        Outcome::Restart => msgs::post_restart(),
        Outcome::Quit => msgs::post_quit(),
        Outcome::RevealTaskbar => msgs::post_reveal(),
        Outcome::None => {}
    }
}

/// The exe of the settings app `app` (`dbb-settings.exe` or `dbb-settings-glass.exe`) in the folder of `current` (the
/// running `dbb-shell.exe`).
pub fn settings_exe(current: &Path, app: SettingsApp) -> PathBuf {
    current.with_file_name(match app {
        SettingsApp::Classic => "dbb-settings.exe",
        SettingsApp::Glass => "dbb-settings-glass.exe",
    })
}

/// The exe to start for `app`, and whether it is the classic one instead of the glass one that was asked for (the glass
/// exe is missing: an older install, or a build without it). `exists` tells whether a file is there.
pub fn choose_settings_exe(
    current: &Path,
    app: SettingsApp,
    exists: impl Fn(&Path) -> bool,
) -> (PathBuf, bool) {
    let wanted = settings_exe(current, app);
    if app == SettingsApp::Glass && !exists(&wanted) {
        return (settings_exe(current, SettingsApp::Classic), true);
    }
    (wanted, false)
}

/// `settings_app` as it is in the file now. A missing or unreadable file means classic.
fn settings_app() -> SettingsApp {
    dbb_config::settings_path()
        .and_then(|p| dbb_config::load(&p).ok())
        .map_or_else(SettingsApp::default, |p| p.settings.settings_app)
}

/// Starts the settings app the `settings_app` key names, with `--page <page>` (a second start brings the open window
/// forward and changes its page). The classic app starts when the glass exe is missing.
pub fn launch_settings(page: Page) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let (exe, fell_back) = match std::env::current_exe() {
        Ok(c) => choose_settings_exe(&c, settings_app(), |p| p.is_file()),
        Err(e) => {
            log::warn!("settings: cannot find our own exe: {e}");
            return;
        }
    };
    if fell_back {
        log::warn!(
            "settings: dbb-settings-glass.exe is missing; starting the classic settings window"
        );
    }
    match std::process::Command::new(&exe)
        .args(["--page", page.arg()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(_) => log::debug!("settings: started {} --page {}", exe.display(), page.arg()),
        Err(e) => log::warn!("settings: cannot start {}: {e}", exe.display()),
    }
}
