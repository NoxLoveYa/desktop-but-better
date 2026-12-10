//! What a picked row does: the menu's context, the settings edits and the outcomes.

use dbb_config::{DockSpace, GlassMode, HoverEffect, Pin, Scheme, Settings, Stack, StackSort};
use std::cell::Cell;
use std::path::{Path, PathBuf};

use crate::actions::{self, Action, AppRef, Step};
use crate::apps::launch::{allow_foreground, launch, Target};
use crate::dock::jump::{self, OpenSpec};
use crate::msgs;
use crate::popover;

use super::jump::JumpCtx;
use super::open::DBB_ANCHOR;
use super::{special, AppCmd, Cmd, Page, PRESETS, SCHEMES};

// --- picks -------------------------------------------------------------------------------------------------------------

/// The app a menu's rows act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppCtx {
    pub app: AppRef,
    /// The other running apps ("Hide others").
    pub others: Vec<AppRef>,
    /// The top bar's front window: "Minimise" and "Close window" act on it alone. `None` in the dock menu.
    pub window: Option<isize>,
    /// The jump list rows of the dock icon menu (empty in every other menu).
    pub jump: JumpCtx,
}

/// What the open menu is about; kept from [`build`] until the pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ctx {
    Dbb,
    DockEmpty,
    App(AppCtx),
    Dock(AppCtx),
    /// The menu of a stack, named by the entry it was opened for (not by its index: the list may change while the menu is
    /// open, and a pick must never reach another stack).
    Stack(Stack),
    Bin,
    /// The menu of one item of a stack's popover: its path.
    StackItem(PathBuf),
}

/// A change of `settings.json` a row asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Appearance(f32),
    Scheme(Scheme),
    HoverEffect(HoverEffect),
    GlassMode(GlassMode),
    DockSpace(DockSpace),
    StartButton(bool),
    RecycleBin(bool),
    /// The `sort` of the `dock.stacks` entry that has this target (nothing when it is gone).
    StackSort(Stack, StackSort),
    /// Takes the `dock.stacks` entry that has this target out of the list (nothing when it is gone).
    RemoveStack(Stack),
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
    /// Windows' Settings app: `ms-settings:` through the shell.
    WindowsSettings,
    /// `taskmgr.exe` through the shell (its manifest asks for elevation; Windows shows the prompt).
    TaskManager,
    /// A jump list row: open the item (with the app that owns the list when it is one of the type's handlers).
    JumpOpen {
        spec: OpenSpec,
        owner_exe: Option<String>,
    },
    /// "Show in folder" of a jump list row.
    JumpLocation {
        parsing_name: String,
    },
    /// "Remove from this list": `dbb-jump` removes the item from the lists of `app_id`.
    JumpRemove {
        app_id: String,
        parsing_name: String,
    },
    /// Open the folder of the stack in Explorer.
    OpenStack(Stack),
    /// Open the Recycle Bin in Explorer.
    OpenBin,
    /// Empty the Recycle Bin (Windows asks for the confirmation).
    EmptyBin,
    /// The folder picker, then a new stack.
    AddFolder,
    /// The item menu of a stack's popover: open the file with its default verb.
    ItemOpen(PathBuf),
    /// "Open with…": Windows' own dialog.
    ItemOpenWith(PathBuf),
    /// Show the item in an Explorer window with it selected.
    ItemShow(PathBuf),
    /// Put the item on the clipboard as Explorer's "Copy" does.
    ItemCopy(PathBuf),
    /// Move the item to the Recycle Bin. The bin lives in the dock, so [`perform`] leaves it to the app
    /// (`App::on_menu_pick`).
    ItemTrash(PathBuf),
    None,
}

/// What the shell opens for [`Outcome::OpenBin`].
const BIN_FOLDER: &str = "shell:RecycleBinFolder";

/// What the shell opens for [`Outcome::WindowsSettings`].
const WINDOWS_SETTINGS_URI: &str = "ms-settings:";
/// What the shell opens for [`Outcome::TaskManager`], in the system folder ([`system_file`]): never a bare name, which
/// the shell would also look up in the current folder (a planted `taskmgr.exe` there would get the UAC prompt).
const TASK_MANAGER_EXE: &str = "taskmgr.exe";

/// `name` in the system folder (`GetSystemDirectoryW`, never an environment variable); `None` when it cannot be read.
fn system_file(name: &str) -> Option<String> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is a live local buffer the call writes at most its length into.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    (n > 0 && n < buf.len()).then(|| {
        Path::new(&String::from_utf16_lossy(&buf[..n]))
            .join(name)
            .to_string_lossy()
            .into_owned()
    })
}

/// The effect of the row `id` of the menu `ctx` opened for, with the settings as they are now.
pub fn resolve(id: u32, ctx: &Ctx, settings: &Settings) -> Outcome {
    let Some(cmd) = Cmd::from_id(id) else {
        return Outcome::None;
    };
    if let Some(outcome) = special::resolve(cmd, ctx, settings) {
        return outcome;
    }
    let pins = &settings.dock.pinned;
    match (cmd, ctx) {
        (Cmd::OpenSettings(p), _) => Outcome::OpenSettings(p),
        (Cmd::About, Ctx::Dbb) => Outcome::About,
        (Cmd::Restart, Ctx::Dbb) => Outcome::Restart,
        (Cmd::Quit, Ctx::Dbb) => Outcome::Quit,
        (Cmd::RevealTaskbar, Ctx::Dbb) => Outcome::RevealTaskbar,
        (Cmd::WindowsSettings, Ctx::Dbb) => Outcome::WindowsSettings,
        (Cmd::TaskManager, Ctx::Dbb) => Outcome::TaskManager,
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
    match edit {
        Edit::Appearance(v) => settings.glass.appearance = *v,
        Edit::Scheme(s) => settings.glass.scheme = *s,
        Edit::HoverEffect(h) => settings.dock.hover_effect = *h,
        Edit::GlassMode(m) => settings.glass.mode = *m,
        Edit::DockSpace(s) => settings.dock.space = *s,
        Edit::StartButton(on) => settings.dock.start_button = *on,
        Edit::RecycleBin(on) => settings.dock.recycle_bin = *on,
        Edit::StackSort(target, sort) => {
            if let Some(stack) = settings
                .dock
                .stacks
                .iter_mut()
                .find(|s| special::same_stack(s, target))
            {
                stack.sort = *sort;
            }
        }
        Edit::RemoveStack(target) => {
            // The first match only: two equal stacks are two icons, and the menu was opened on one of them.
            let stacks = &mut settings.dock.stacks;
            if let Some(at) = stacks.iter().position(|s| special::same_stack(s, target)) {
                stacks.remove(at);
            }
        }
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
        Outcome::WindowsSettings => launch_windows(WINDOWS_SETTINGS_URI),
        Outcome::TaskManager => match system_file(TASK_MANAGER_EXE) {
            Some(path) => launch_windows(path),
            None => log::warn!("menu: cannot open {TASK_MANAGER_EXE}: no system folder"),
        },
        Outcome::JumpOpen { spec, owner_exe } => {
            allow_foreground();
            jump::open::spawn(spec, owner_exe);
        }
        Outcome::JumpLocation { parsing_name } => {
            allow_foreground();
            jump::open::spawn_reveal(parsing_name);
        }
        Outcome::JumpRemove {
            app_id,
            parsing_name,
        } => crate::dock::menus::remove_jump_item(app_id, parsing_name),
        Outcome::OpenStack(stack) => special::open_stack(&stack),
        Outcome::OpenBin => launch_windows(BIN_FOLDER),
        Outcome::AddFolder => special::add_folder(),
        Outcome::ItemOpen(path) => open_path(&path),
        Outcome::ItemOpenWith(path) => special::open_with(path),
        Outcome::ItemShow(path) => {
            allow_foreground();
            jump::open::spawn_reveal(path.to_string_lossy().into_owned());
        }
        Outcome::ItemCopy(path) => special::copy_item(&path),
        // The bin is the dock's (its worker deletes and empties, then queries): `App::on_menu_pick` takes these two
        // before it gets here.
        Outcome::EmptyBin | Outcome::ItemTrash(_) | Outcome::None => {}
    }
}

/// Opens `path` with its default verb through the shell, on the launch thread of the dock (a folder opens in Explorer).
pub fn open_path(path: &Path) {
    launch_windows(path.to_string_lossy().into_owned());
}

/// Opens `what` through the shell on the launch thread of the dock (never the UI thread), as the dock does for an app:
/// the foreground is allowed first (the pick is the user's input), so the window comes to the front. A failure is one
/// `warn` line.
pub(super) fn launch_windows(what: impl Into<String>) {
    let what: String = what.into();
    allow_foreground();
    launch(Target::from_path(what), move |result| {
        if let Err(e) = result {
            log::warn!("menu: cannot open an item: {e}");
        }
    });
}

/// `dbb-settings.exe` in the folder of `current` (the running `dbb-shell.exe`).
pub fn settings_exe(current: &Path) -> PathBuf {
    current.with_file_name("dbb-settings.exe")
}

/// Starts `dbb-settings.exe --page <page>` (a second start brings the open window forward and changes its page).
pub fn launch_settings(page: Page) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = match std::env::current_exe() {
        Ok(c) => settings_exe(&c),
        Err(e) => {
            log::warn!("settings: cannot find our own exe: {e}");
            return;
        }
    };
    match std::process::Command::new(&exe)
        .args(["--page", page.arg()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(_) => log::debug!("settings: started {} --page {}", exe.display(), page.arg()),
        Err(e) => log::warn!("settings: cannot start {}: {e}", exe.display()),
    }
}
