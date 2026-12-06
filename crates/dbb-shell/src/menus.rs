//! The four menus of `docs/visual-design.md` 3 as models, and what a picked row does (docs/shell-design.md 9, W14).
//!
//! ```text
//! dbb menu         right click on the monogram       About, Appearance…, Settings…, Show Windows taskbar, Restart dbb, Quit dbb
//! app menu         click on the app name             header, New window, Minimise, Hide others, Close window, Quit app,
//!                                                    Force quit
//! dock icon menu   right click on a dock icon        windows, New window, Pin/Unpin, Show in Explorer, Close all, Quit,
//!                                                    Force quit (both menus: only for a running app that is not Explorer)
//! empty-dock menu  right click between the icons     Magnification, Refraction, Appearance >, Light/dark >,
//!                                                    Hide automatically, Start button, Dock settings…
//! ```
//!
//! # Flow
//!
//! The dock and the top bar only **ask**: `dock::menus::request` and `top_bar::menus::open_*` call [`submit`], which keeps
//! the [`Pending`] request and posts [`WM_APP_MENU_OPEN`] to the app window (they run inside a handler that has `App`
//! borrowed, and the glass host, look and window model live in `App`). The app's turn of the loop calls [`build`], gets
//! the model and a [`Ctx`] (the app the rows act on), keeps the context and opens the menu with `menu::open`. When a row
//! is picked, `menu::WM_APP_MENU` arrives with its id: [`resolve`] turns it into an [`Outcome`] and [`perform`] does it.
//!
//! Everything but [`build`] (which reads the window model and asks the OS who the app is), [`perform`] and
//! [`launch_settings`] is pure and unit-tested. Rows of later milestones are left out, not greyed (W14); so is "Show
//! Windows taskbar" when there is no guard to ask (`--standalone`).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use dbb_config::{DockSpace, GlassMode, HoverEffect, Pin, Scheme, Settings};
use dbb_win::glyph::Glyph;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

use crate::actions::{self, Action, AppRef, Step, WindowRef};
use crate::apps::launch::Target;
use crate::apps::{identity, AppId, AppInfo, Hwnd, Model, EXPLORER_AUMID};
use crate::menu::{MenuModel, Row};
use crate::msgs;
use crate::popover;
use crate::popup::Anchor;
use crate::top_bar::menus::AppTarget;

/// Posted to the app window by [`submit`]: a menu was asked for; the handler calls [`take_pending`] and [`build`]. Clear
/// of `msgs` (1 to 8), `menu::WM_APP_MENU` (+40), the dock (+0x40 to +0x46) and the clock (+0x60).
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
    App(AppCmd),
    /// The `i`-th row of the window list.
    Window(usize),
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
const ID_APP: u32 = 0x140;
const ID_WINDOW: u32 = 0x200;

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
            Cmd::App(c) => ID_APP + AppCmd::ALL.iter().position(|x| *x == c).unwrap_or(0) as u32,
            Cmd::Window(i) => ID_WINDOW + i as u32,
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

/// The dock icon menu for `app`. `foreground`: the system's foreground window (the one that gets the check mark).
pub fn dock_icon_menu(app: &AppRef, foreground: isize, pins: &[Pin]) -> MenuModel {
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
    grouped(vec![windows, app_rows, close])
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
        ],
        vec![row(Cmd::OpenSettings(Page::Dock), "Dock settings…").with_glyph(Glyph::Gear)],
    ])
}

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

// --- requests ----------------------------------------------------------------------------------------------------------

/// A menu somebody asked for, until the app's turn of the loop builds it.
#[derive(Clone, Debug)]
pub enum Pending {
    Dbb {
        anchor: Anchor,
    },
    App {
        anchor: Anchor,
        target: AppTarget,
    },
    DockIcon {
        anchor: Anchor,
        app: Option<AppInfo>,
        name: String,
        target: Option<Target>,
    },
    DockEmpty {
        anchor: Anchor,
    },
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    static ACTIVE: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    /// Where the last dbb menu was asked for: the About popover opens there when its row is picked.
    static DBB_ANCHOR: Cell<Option<Anchor>> = const { Cell::new(None) };
}

/// Keeps `pending` (the latest request wins) and wakes the app window. UI thread only.
pub fn submit(pending: Pending) {
    if let Pending::Dbb { anchor } = &pending {
        DBB_ANCHOR.with(|a| a.set(Some(*anchor)));
    }
    PENDING.with(|p| *p.borrow_mut() = Some(pending));
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: a plain call; a window that is gone makes it fail, which is fine.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(app as *mut _)),
                WM_APP_MENU_OPEN,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

/// The centre of the anchor the last dbb menu was asked for at (the bar item it opened from); UI thread only.
pub fn dbb_anchor_point() -> Option<(i32, i32)> {
    DBB_ANCHOR
        .with(Cell::get)
        .map(crate::popup::screen::anchor_point)
}

pub fn take_pending() -> Option<Pending> {
    PENDING.with(|p| p.borrow_mut().take())
}

/// Remembers what the menu that just opened is about (`None`: no menu is waiting for a pick).
pub fn set_active(ctx: Option<Ctx>) {
    ACTIVE.with(|a| *a.borrow_mut() = ctx);
}

pub fn take_active() -> Option<Ctx> {
    ACTIVE.with(|a| a.borrow_mut().take())
}

/// A menu ready to open.
pub struct Opened {
    pub model: MenuModel,
    pub ctx: Ctx,
    pub anchor: Anchor,
}

impl Opened {
    /// The id of the row whose pick opens another popup at once (About, in the dbb menu): the foreground goes from the
    /// menu to the popover without a stop at the user's window (`menu::open`).
    pub fn hands_over(&self) -> Option<u32> {
        matches!(self.ctx, Ctx::Dbb).then(|| Cmd::About.id())
    }
}

/// The menu for `pending`, from the settings and the window model (`None` when there is no tracker: the dock then
/// shows pinned apps only and still gets its menu). `None` when the app of an app menu is gone. `guarded`: a guard runs
/// (not `--standalone`); without one "Show Windows taskbar" has nobody to ask, so the row is left out.
pub fn build(
    pending: Pending,
    settings: &Settings,
    model: Option<&Model>,
    guarded: bool,
) -> Option<Opened> {
    let pins = &settings.dock.pinned;
    match pending {
        Pending::Dbb { anchor } => {
            let mut menu = dbb_menu();
            if !guarded {
                menu.rows.retain(
                    |r| !matches!(r, Row::Item { id, .. } if *id == Cmd::RevealTaskbar.id()),
                );
            }
            Some(Opened {
                model: menu,
                ctx: Ctx::Dbb,
                anchor,
            })
        }
        Pending::DockEmpty { anchor } => Some(Opened {
            model: dock_empty_menu(settings),
            ctx: Ctx::DockEmpty,
            anchor,
        }),
        Pending::App { anchor, target } => {
            let info = model?.app(&target.app)?;
            let app = app_ref(Some(&info), &target.name, None, Some(target.window));
            let others = other_apps(model, Some(&target.app));
            let menu = app_menu(&app, &others, pins);
            Some(Opened {
                model: menu,
                ctx: Ctx::App(AppCtx {
                    app,
                    others,
                    window: Some(target.window),
                }),
                anchor,
            })
        }
        Pending::DockIcon {
            anchor,
            app,
            name,
            target,
        } => {
            // The window model's view of the app is fresher than what the dock kept when it asked.
            let info = app
                .as_ref()
                .and_then(|a| model.and_then(|m| m.app(&a.id)).or_else(|| Some(a.clone())));
            let foreground = info
                .as_ref()
                .and_then(|a| a.windows.iter().find(|w| w.foreground))
                .map_or(0, |w| w.hwnd);
            let app = app_ref(info.as_ref(), &name, target.as_ref(), None);
            let menu = dock_icon_menu(&app, foreground, pins);
            Some(Opened {
                model: menu,
                ctx: Ctx::Dock(AppCtx {
                    app,
                    others: Vec::new(),
                    window: None,
                }),
                anchor,
            })
        }
    }
}

/// Every running app but `skip`, as far as "Hide others" needs it: its windows.
fn other_apps(model: Option<&Model>, skip: Option<&AppId>) -> Vec<AppRef> {
    model
        .map(|m| m.apps())
        .unwrap_or_default()
        .iter()
        .filter(|a| Some(&a.id) != skip && a.is_running())
        .map(|a| AppRef {
            aumid: None,
            image_path: None,
            name: None,
            windows: window_refs(a, None),
        })
        .collect()
}

/// The windows of `info` for the actions, most recent first; `first` (when it is one of them) goes to the front.
fn window_refs(info: &AppInfo, first: Option<Hwnd>) -> Vec<WindowRef> {
    let mut windows: Vec<WindowRef> = info
        .windows
        .iter()
        .map(|w| WindowRef {
            hwnd: w.hwnd,
            title: w.title.clone(),
            minimised: w.minimized,
        })
        .collect();
    if let Some(i) = first.and_then(|f| windows.iter().position(|w| w.hwnd == f)) {
        let w = windows.remove(i);
        windows.insert(0, w);
    }
    windows
}

/// The identity the actions work from: a packaged app (`Package!App`) starts and pins through its AUMID only, and its
/// windows belong to `ApplicationFrameHost.exe`, which is no image to show in Explorer.
fn identity_of(aumid: Option<String>, path: Option<String>) -> (Option<String>, Option<String>) {
    let aumid = aumid.filter(|a| !a.is_empty());
    let path = path.filter(|p| !p.is_empty());
    match &aumid {
        Some(a) if a.contains('!') => (aumid, None),
        _ => (aumid, path),
    }
}

/// The app as the actions see it: the windows of `info`, who it is (read from its first window when it has one, else
/// from the dock item's `target`), the name of the dock label or the bar.
fn app_ref(
    info: Option<&AppInfo>,
    name: &str,
    target: Option<&Target>,
    first: Option<Hwnd>,
) -> AppRef {
    let window = first.or_else(|| info.and_then(|a| a.windows.first()).map(|w| w.hwnd));
    let (mut aumid, mut path) = (None, None);
    if let Some(h) = window {
        let h = HWND(h as *mut _);
        aumid = identity::window_aumid(h);
        path = identity::image_path(identity::process_id(h));
    }
    if aumid.is_none() && path.is_none() {
        // A window that is gone, or nothing running: the pin, else what the id says (lower case, but good enough).
        aumid = target.and_then(|t| t.aumid.clone());
        path = target.and_then(|t| t.path.clone());
        match info.map(|a| &a.id) {
            Some(AppId::Aumid(a)) if aumid.is_none() => aumid = Some(a.clone()),
            Some(AppId::Path(p)) if path.is_none() => path = Some(p.clone()),
            _ => {}
        }
    }
    // File Explorer's folder windows have no AUMID of their own: the model knows them as `AppId::explorer()`, and that
    // is what its pin (and the pin it would make) carries, so "Pin" and "Unpin" find each other.
    if aumid.as_deref().is_none_or(str::is_empty) && info.is_some_and(|a| a.id == AppId::explorer())
    {
        aumid = Some(EXPLORER_AUMID.to_string());
    }
    let (aumid, image_path) = identity_of(aumid, path);
    AppRef {
        aumid,
        image_path,
        name: Some(name.to_string()).filter(|n| !n.is_empty()),
        windows: info.map(|a| window_refs(a, first)).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests;
