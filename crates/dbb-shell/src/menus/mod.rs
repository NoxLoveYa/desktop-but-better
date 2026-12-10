//! The four menus of `docs/visual-design.md` 3 as models, and what a picked row does (docs/shell-design.md 9, W14).
//!
//! ```text
//! dbb menu         right click on the monogram       About, Windows Settings, Task Manager, Appearance…, Settings…,
//!                                                    Show Windows taskbar, Restart dbb, Quit dbb
//! app menu         click on the app name             header, New window, Minimise, Hide others, Close window, Quit app,
//!                                                    Force quit
//! dock icon menu   right click on a dock icon        jump list sections, windows, New window, Pin/Unpin, Show in
//!                                                    Explorer, Close all, Quit, Force quit (the last groups: only for a
//!                                                    running app that is not Explorer)
//! empty-dock menu  right click between the icons     Magnification, Refraction, Appearance >, Light/dark >,
//!                                                    Hide automatically, Start button, Recycle Bin, Add folder to
//!                                                    dock…, Dock settings…
//! stack menu       right click on a stack            Open <name>, Sort by >, Remove from dock
//! bin menu         right click on the Recycle Bin    Open, Empty Recycle Bin (disabled when the bin is empty)
//! item menu        right click on a stack's item     Open, Open with…, Show in Explorer, Copy, Move to Recycle Bin
//! ```
//!
//! # Flow
//!
//! The dock and the top bar only **ask**: `dock::menus::request` and `top_bar::menus::open_*` call [`submit`], which keeps
//! the [`Pending`] request and posts [`WM_APP_MENU_OPEN`] to the app window (they run inside a handler that has `App`
//! borrowed, and the glass host, look and window model live in `App`). The app's turn of the loop calls [`build`], gets
//! the model and a [`Ctx`](pick::Ctx) (the app the rows act on), keeps the context and opens the menu with `menu::open`. When a row
//! is picked, `menu::WM_APP_MENU` arrives with its id: [`resolve`] turns it into an [`Outcome`](pick::Outcome) and [`perform`] does it.
//!
//! Everything but [`build`] (which reads the window model and asks the OS who the app is), [`perform`] and
//! [`launch_settings`](pick::launch_settings) is pure and unit-tested. Rows of later milestones are left out, not greyed (W14); so is "Show
//! Windows taskbar" when there is no guard to ask (`--standalone`).

mod jump;
mod open;
mod pick;
mod special;

pub use jump::jump_request;
pub use open::{build, dbb_anchor_point, set_active, submit, take_active, take_pending, Pending};
pub use pick::{open_path, perform, resolve, Outcome};
pub use special::{bin_menu, item_menu, stack_menu};

use dbb_config::{DockSpace, GlassMode, HoverEffect, Pin, Scheme, Settings};
use dbb_win::glyph::Glyph;
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::actions::{self, Action, AppRef};
use crate::dock::jump::JumpList;
use crate::menu::{MenuModel, Row};

/// Posted to the app window by [`submit`]: a menu was asked for; the handler calls [`take_pending`] and [`build`]. Clear
/// of `msgs` (1 to 0x16), `menu::WM_APP_MENU` (+0x28), the dock (+0x40 to +0x49) and the top bars (+0x60 to +0x64).
pub const WM_APP_MENU_OPEN: u32 = WM_APP + 0x70;

/// Window rows a dock icon menu lists at most.
const MAX_WINDOW_ROWS: usize = 20;
/// Characters of a window title in a row (longer titles end in an ellipsis).
const MAX_TITLE_CHARS: usize = 48;

/// The values of `glass.appearance` the menus offer (clear to frosted) and their labels.
pub const PRESETS: [(f32, &str); 5] = [
    (0.0, "Clear"),
    (0.25, "Light frost"),
    (0.5, "Medium frost"),
    (0.75, "Heavy frost"),
    (1.0, "Frosted"),
];
/// A preset is checked when the setting is this close to it.
const PRESET_TOLERANCE: f32 = 0.01;
/// `glass.scheme`: Light/dark rows.
const SCHEMES: [(Scheme, &str); 3] = [
    (Scheme::Auto, "Auto"),
    (Scheme::Light, "Light"),
    (Scheme::Dark, "Dark"),
];

// --- commands ----------------------------------------------------------------------------------------------------------

/// A page of `dbb-settings.exe` (`--page <arg>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Appearance,
    Dock,
    About,
}

impl Page {
    const ALL: [Page; 4] = [Page::General, Page::Appearance, Page::Dock, Page::About];

    /// The value `--page` takes.
    pub fn arg(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Appearance => "appearance",
            Page::Dock => "dock",
            Page::About => "about",
        }
    }
}

/// A row of the app and dock icon menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppCmd {
    NewWindow,
    Minimise,
    HideOthers,
    CloseWindow,
    CloseAll,
    QuitApp,
    ForceQuit,
    ShowInExplorer,
    Pin,
    Unpin,
}

impl AppCmd {
    const ALL: [AppCmd; 10] = [
        AppCmd::NewWindow,
        AppCmd::Minimise,
        AppCmd::HideOthers,
        AppCmd::CloseWindow,
        AppCmd::CloseAll,
        AppCmd::QuitApp,
        AppCmd::ForceQuit,
        AppCmd::ShowInExplorer,
        AppCmd::Pin,
        AppCmd::Unpin,
    ];

    fn action(self) -> Action {
        match self {
            AppCmd::NewWindow => Action::NewWindow,
            AppCmd::Minimise => Action::Minimise,
            AppCmd::HideOthers => Action::HideOthers,
            AppCmd::CloseWindow => Action::CloseWindow,
            AppCmd::CloseAll => Action::CloseAllWindows,
            AppCmd::QuitApp => Action::QuitApp,
            AppCmd::ForceQuit => Action::ForceQuit,
            AppCmd::ShowInExplorer => Action::ShowInExplorer,
            AppCmd::Pin => Action::Pin,
            AppCmd::Unpin => Action::Unpin,
        }
    }
}

/// What a row means; [`Cmd::id`] is the `id` of the row and [`Cmd::from_id`] its inverse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmd {
    OpenSettings(Page),
    /// `PRESETS[i]`.
    Preset(usize),
    /// `SCHEMES[i]`.
    Scheme(usize),
    Magnification,
    /// `glass.mode`: option B <-> refraction.
    Refraction,
    /// `dock.space`: `autohide` <-> `reserve`.
    HideAutomatically,
    /// `dock.start_button`: the Start button first in the dock, on <-> off.
    StartButton,
    Restart,
    Quit,
    /// The About popover (not the settings window's About page).
    About,
    /// Ask the guard to show explorer's taskbar for a moment (3.6); only with a guard.
    RevealTaskbar,
    /// Windows' Settings app (`ms-settings:`), not dbb's own settings window.
    WindowsSettings,
    /// `taskmgr.exe`.
    TaskManager,
    App(AppCmd),
    /// The `i`-th row of the window list.
    Window(usize),
    /// The `i`-th row of the jump list sections (all sections in menu order): opens the item.
    Jump(usize),
    /// "Open" in the context level of jump row `i`.
    JumpOpen(usize),
    /// "Remove from this list" of jump row `i` (also what Delete picks on it).
    JumpRemove(usize),
    /// "Show in folder" of jump row `i`.
    JumpLocation(usize),
    /// A stack menu: open its folder.
    StackOpen,
    /// A stack menu: `SORTS[i]`.
    StackSort(usize),
    StackRemove,
    /// The bin menu: open it, empty it.
    BinOpen,
    BinEmpty,
    /// `dock.recycle_bin`, the empty dock's row.
    RecycleBin,
    /// The empty dock's "Add folder to dock…".
    AddFolder,
    /// The item menu of a stack's popover: open, open with, show in Explorer, copy, move to the Recycle Bin.
    ItemOpen,
    ItemOpenWith,
    ItemShow,
    ItemCopy,
    ItemTrash,
}

const ID_SETTINGS: u32 = 0x100;
const ID_PRESET: u32 = 0x110;
const ID_SCHEME: u32 = 0x120;
const ID_MAGNIFICATION: u32 = 0x130;
const ID_RESTART: u32 = 0x131;
const ID_QUIT: u32 = 0x132;
const ID_ABOUT: u32 = 0x133;
const ID_REVEAL: u32 = 0x134;
const ID_REFRACTION: u32 = 0x135;
const ID_HIDE_AUTO: u32 = 0x136;
const ID_START_BUTTON: u32 = 0x137;
const ID_WINDOWS_SETTINGS: u32 = 0x138;
const ID_TASK_MANAGER: u32 = 0x139;
const ID_STACK_OPEN: u32 = 0x13A;
const ID_STACK_REMOVE: u32 = 0x13B;
const ID_BIN_OPEN: u32 = 0x13C;
const ID_BIN_EMPTY: u32 = 0x13D;
const ID_RECYCLE_BIN: u32 = 0x13E;
const ID_ADD_FOLDER: u32 = 0x13F;
const ID_APP: u32 = 0x140;
const ID_STACK_SORT: u32 = 0x150;
const ID_ITEM_OPEN: u32 = 0x160;
const ID_ITEM_OPEN_WITH: u32 = 0x161;
const ID_ITEM_SHOW: u32 = 0x162;
const ID_ITEM_COPY: u32 = 0x163;
const ID_ITEM_TRASH: u32 = 0x164;
const ID_WINDOW: u32 = 0x200;
/// The jump rows: [`jump::MAX_JUMP_ROWS`] ids from each base.
const ID_JUMP: u32 = 0x300;
const ID_JUMP_REMOVE: u32 = 0x400;
const ID_JUMP_LOCATION: u32 = 0x500;
const ID_JUMP_OPEN: u32 = 0x600;

impl Cmd {
    fn id(self) -> u32 {
        match self {
            Cmd::OpenSettings(p) => {
                ID_SETTINGS + Page::ALL.iter().position(|x| *x == p).unwrap_or(0) as u32
            }
            Cmd::Preset(i) => ID_PRESET + i as u32,
            Cmd::Scheme(i) => ID_SCHEME + i as u32,
            Cmd::Magnification => ID_MAGNIFICATION,
            Cmd::Refraction => ID_REFRACTION,
            Cmd::HideAutomatically => ID_HIDE_AUTO,
            Cmd::StartButton => ID_START_BUTTON,
            Cmd::Restart => ID_RESTART,
            Cmd::Quit => ID_QUIT,
            Cmd::About => ID_ABOUT,
            Cmd::RevealTaskbar => ID_REVEAL,
            Cmd::WindowsSettings => ID_WINDOWS_SETTINGS,
            Cmd::TaskManager => ID_TASK_MANAGER,
            Cmd::App(c) => ID_APP + AppCmd::ALL.iter().position(|x| *x == c).unwrap_or(0) as u32,
            Cmd::Window(i) => ID_WINDOW + i as u32,
            Cmd::Jump(i) => ID_JUMP + i as u32,
            Cmd::JumpOpen(i) => ID_JUMP_OPEN + i as u32,
            Cmd::JumpRemove(i) => ID_JUMP_REMOVE + i as u32,
            Cmd::JumpLocation(i) => ID_JUMP_LOCATION + i as u32,
            Cmd::StackOpen => ID_STACK_OPEN,
            Cmd::StackSort(i) => ID_STACK_SORT + i as u32,
            Cmd::StackRemove => ID_STACK_REMOVE,
            Cmd::BinOpen => ID_BIN_OPEN,
            Cmd::BinEmpty => ID_BIN_EMPTY,
            Cmd::RecycleBin => ID_RECYCLE_BIN,
            Cmd::AddFolder => ID_ADD_FOLDER,
            Cmd::ItemOpen => ID_ITEM_OPEN,
            Cmd::ItemOpenWith => ID_ITEM_OPEN_WITH,
            Cmd::ItemShow => ID_ITEM_SHOW,
            Cmd::ItemCopy => ID_ITEM_COPY,
            Cmd::ItemTrash => ID_ITEM_TRASH,
        }
    }

    fn from_id(id: u32) -> Option<Cmd> {
        let at = |base: u32, len: usize| {
            id.checked_sub(base)
                .map(|i| i as usize)
                .filter(|i| *i < len)
        };
        if let Some(i) = at(ID_SETTINGS, Page::ALL.len()) {
            Some(Cmd::OpenSettings(Page::ALL[i]))
        } else if let Some(i) = at(ID_PRESET, PRESETS.len()) {
            Some(Cmd::Preset(i))
        } else if let Some(i) = at(ID_SCHEME, SCHEMES.len()) {
            Some(Cmd::Scheme(i))
        } else if let Some(i) = at(ID_APP, AppCmd::ALL.len()) {
            Some(Cmd::App(AppCmd::ALL[i]))
        } else if let Some(i) = at(ID_WINDOW, MAX_WINDOW_ROWS) {
            Some(Cmd::Window(i))
        } else if let Some(i) = at(ID_STACK_SORT, special::SORTS.len()) {
            Some(Cmd::StackSort(i))
        } else if let Some(i) = at(ID_JUMP, jump::MAX_JUMP_ROWS) {
            Some(Cmd::Jump(i))
        } else if let Some(i) = at(ID_JUMP_REMOVE, jump::MAX_JUMP_ROWS) {
            Some(Cmd::JumpRemove(i))
        } else if let Some(i) = at(ID_JUMP_LOCATION, jump::MAX_JUMP_ROWS) {
            Some(Cmd::JumpLocation(i))
        } else if let Some(i) = at(ID_JUMP_OPEN, jump::MAX_JUMP_ROWS) {
            Some(Cmd::JumpOpen(i))
        } else {
            match id {
                ID_MAGNIFICATION => Some(Cmd::Magnification),
                ID_REFRACTION => Some(Cmd::Refraction),
                ID_HIDE_AUTO => Some(Cmd::HideAutomatically),
                ID_START_BUTTON => Some(Cmd::StartButton),
                ID_RESTART => Some(Cmd::Restart),
                ID_QUIT => Some(Cmd::Quit),
                ID_ABOUT => Some(Cmd::About),
                ID_REVEAL => Some(Cmd::RevealTaskbar),
                ID_WINDOWS_SETTINGS => Some(Cmd::WindowsSettings),
                ID_TASK_MANAGER => Some(Cmd::TaskManager),
                ID_STACK_OPEN => Some(Cmd::StackOpen),
                ID_STACK_REMOVE => Some(Cmd::StackRemove),
                ID_BIN_OPEN => Some(Cmd::BinOpen),
                ID_BIN_EMPTY => Some(Cmd::BinEmpty),
                ID_RECYCLE_BIN => Some(Cmd::RecycleBin),
                ID_ADD_FOLDER => Some(Cmd::AddFolder),
                ID_ITEM_OPEN => Some(Cmd::ItemOpen),
                ID_ITEM_OPEN_WITH => Some(Cmd::ItemOpenWith),
                ID_ITEM_SHOW => Some(Cmd::ItemShow),
                ID_ITEM_COPY => Some(Cmd::ItemCopy),
                ID_ITEM_TRASH => Some(Cmd::ItemTrash),
                _ => None,
            }
        }
    }
}

fn row(cmd: Cmd, label: impl Into<String>) -> Row {
    Row::item(cmd.id(), label)
}

/// `groups` joined with a separator between the ones that have rows.
fn grouped(groups: Vec<Vec<Row>>) -> MenuModel {
    let mut rows = Vec::new();
    for g in groups.into_iter().filter(|g| !g.is_empty()) {
        if !rows.is_empty() {
            rows.push(Row::Separator);
        }
        rows.extend(g);
    }
    MenuModel::new(rows)
}

/// One line, at most `max` characters, an ellipsis at the cut.
fn clip(s: &str, max: usize) -> String {
    let one: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.trim();
    if one.chars().count() <= max {
        return one.to_string();
    }
    let mut cut: String = one.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

// --- the models --------------------------------------------------------------------------------------------------------

/// The dbb menu (right click on the monogram).
pub fn dbb_menu() -> MenuModel {
    grouped(vec![
        vec![row(Cmd::About, "About").with_glyph(Glyph::Info)],
        vec![
            row(Cmd::WindowsSettings, "Windows Settings").with_glyph(Glyph::Windows),
            row(Cmd::TaskManager, "Task Manager").with_glyph(Glyph::Window),
        ],
        vec![
            row(Cmd::OpenSettings(Page::Appearance), "Appearance…").with_glyph(Glyph::Sun),
            row(Cmd::OpenSettings(Page::General), "Settings…").with_glyph(Glyph::Gear),
            row(Cmd::RevealTaskbar, "Show Windows taskbar").with_glyph(Glyph::Window),
        ],
        vec![
            row(Cmd::Restart, "Restart dbb").with_glyph(Glyph::Restart),
            row(Cmd::Quit, "Quit dbb").with_glyph(Glyph::Quit),
        ],
    ])
}

/// The top bar's app menu for `app` (the front app). `others`: the other running apps ("Hide others").
pub fn app_menu(app: &AppRef, others: &[AppRef], pins: &[Pin]) -> MenuModel {
    let can = |a: Action, others: &[AppRef]| !actions::plan(&a, app, others, pins).is_empty();
    let name = app
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "App".into());
    let mut new_window = row(Cmd::App(AppCmd::NewWindow), "New window")
        .with_glyph(Glyph::Plus)
        .with_shortcut("Ctrl+N");
    if !can(Action::NewWindow, &[]) {
        new_window = new_window.disabled();
    }
    let mut hide_others = row(Cmd::App(AppCmd::HideOthers), "Hide others");
    if !can(Action::HideOthers, others) {
        hide_others = hide_others.disabled();
    }
    let mut close = vec![
        row(Cmd::App(AppCmd::CloseWindow), "Close window")
            .with_glyph(Glyph::Close)
            .with_shortcut("Alt+F4"),
        row(Cmd::App(AppCmd::QuitApp), "Quit app").with_glyph(Glyph::Quit),
    ];
    if can(Action::ForceQuit, &[]) {
        close.push(row(Cmd::App(AppCmd::ForceQuit), "Force quit").with_glyph(Glyph::ForceQuit));
    }
    grouped(vec![
        vec![Row::header(clip(&name, MAX_TITLE_CHARS))],
        vec![new_window],
        vec![
            row(Cmd::App(AppCmd::Minimise), "Minimise")
                .with_glyph(Glyph::Minimise)
                .with_shortcut("Win+↓"),
            hide_others,
        ],
        close,
    ])
}

/// The dock icon menu for `app`: the sections of its jump list (`jump`, empty when it has none) above the groups of the
/// app itself. `foreground`: the system's foreground window (the one that gets the check mark).
pub fn dock_icon_menu(app: &AppRef, foreground: isize, pins: &[Pin], jump: &JumpList) -> MenuModel {
    let can = |a: Action| !actions::plan(&a, app, &[], pins).is_empty();
    let windows: Vec<Row> = actions::window_rows(app, foreground)
        .into_iter()
        .take(MAX_WINDOW_ROWS)
        .enumerate()
        .map(|(i, w)| {
            row(Cmd::Window(i), clip(&w.label, MAX_TITLE_CHARS))
                .with_glyph(Glyph::Window)
                .checked(w.active)
        })
        .collect();
    let mut app_rows = Vec::new();
    if can(Action::NewWindow) {
        app_rows.push(row(Cmd::App(AppCmd::NewWindow), "New window").with_glyph(Glyph::Plus));
    }
    if can(Action::Unpin) {
        app_rows.push(row(Cmd::App(AppCmd::Unpin), "Unpin from dock").with_glyph(Glyph::Unpin));
    } else if can(Action::Pin) {
        app_rows.push(row(Cmd::App(AppCmd::Pin), "Pin to dock").with_glyph(Glyph::Pin));
    }
    if can(Action::ShowInExplorer) {
        app_rows.push(
            row(Cmd::App(AppCmd::ShowInExplorer), "Show in Explorer").with_glyph(Glyph::Folder),
        );
    }
    let mut close = Vec::new();
    if !app.windows.is_empty() {
        close.push(row(Cmd::App(AppCmd::CloseAll), "Close all windows").with_glyph(Glyph::Close));
        close.push(row(Cmd::App(AppCmd::QuitApp), "Quit").with_glyph(Glyph::Quit));
        if can(Action::ForceQuit) {
            close.push(row(Cmd::App(AppCmd::ForceQuit), "Force quit").with_glyph(Glyph::ForceQuit));
        }
    }
    let mut groups = jump::groups(jump);
    groups.extend([windows, app_rows, close]);
    grouped(groups)
}

/// The menu of the empty dock: the dock's own settings.
pub fn dock_empty_menu(settings: &Settings) -> MenuModel {
    let appearance: Vec<Row> = PRESETS
        .iter()
        .enumerate()
        .map(|(i, (v, label))| {
            row(Cmd::Preset(i), *label)
                .checked((settings.glass.appearance - v).abs() < PRESET_TOLERANCE)
        })
        .collect();
    let scheme: Vec<Row> = SCHEMES
        .iter()
        .enumerate()
        .map(|(i, (s, label))| {
            let r = row(Cmd::Scheme(i), *label).checked(settings.glass.scheme == *s);
            match s {
                Scheme::Light => r.with_glyph(Glyph::Sun),
                Scheme::Dark => r.with_glyph(Glyph::Moon),
                Scheme::Auto => r,
            }
        })
        .collect();
    grouped(vec![
        vec![
            row(Cmd::Magnification, "Magnification")
                .checked(settings.dock.hover_effect == HoverEffect::Magnify),
            row(Cmd::Refraction, "Refraction")
                .checked(settings.glass.mode == GlassMode::Refraction),
            Row::submenu("Appearance", appearance),
            Row::submenu("Light/dark", scheme),
            row(Cmd::HideAutomatically, "Hide automatically")
                .checked(settings.dock.space == DockSpace::Autohide),
            row(Cmd::StartButton, "Start button").checked(settings.dock.start_button),
            row(Cmd::RecycleBin, "Recycle Bin").checked(settings.dock.recycle_bin),
            row(Cmd::AddFolder, "Add folder to dock…").with_glyph(Glyph::Folder),
        ],
        vec![row(Cmd::OpenSettings(Page::Dock), "Dock settings…").with_glyph(Glyph::Gear)],
    ])
}

#[cfg(test)]
mod tests;
