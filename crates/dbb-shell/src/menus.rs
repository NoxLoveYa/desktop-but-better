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
mod tests {
    use super::*;

    fn win(hwnd: isize, title: &str, minimised: bool) -> WindowRef {
        WindowRef {
            hwnd,
            title: title.into(),
            minimised,
        }
    }

    fn notes(windows: Vec<WindowRef>) -> AppRef {
        AppRef {
            aumid: None,
            image_path: Some(r"C:\n\notes.exe".into()),
            name: Some("Notes".into()),
            windows,
        }
    }

    fn labels(m: &MenuModel) -> Vec<String> {
        m.rows
            .iter()
            .map(|r| match r {
                Row::Item { label, .. } => label.clone(),
                Row::Header(h) => format!("# {h}"),
                Row::Separator => "-".into(),
            })
            .collect()
    }

    fn item<'a>(m: &'a MenuModel, label: &str) -> &'a Row {
        m.rows
            .iter()
            .find(|r| matches!(r, Row::Item { label: l, .. } if l == label))
            .unwrap_or_else(|| panic!("no row {label}"))
    }

    fn id_of(m: &MenuModel, label: &str) -> u32 {
        match item(m, label) {
            Row::Item { id, .. } => *id,
            _ => unreachable!(),
        }
    }

    fn is_checked(m: &MenuModel, label: &str) -> bool {
        matches!(item(m, label), Row::Item { check: true, .. })
    }

    fn is_enabled(m: &MenuModel, label: &str) -> bool {
        matches!(item(m, label), Row::Item { enabled: true, .. })
    }

    fn sub<'a>(m: &'a MenuModel, label: &str) -> &'a MenuModel {
        match item(m, label) {
            Row::Item {
                submenu: Some(s), ..
            } => s,
            _ => panic!("{label} has no submenu"),
        }
    }

    /// Every id a menu reports (rows that open a submenu report none), submenus included.
    fn ids(m: &MenuModel) -> Vec<u32> {
        let mut out = Vec::new();
        for r in &m.rows {
            if let Row::Item { id, submenu, .. } = r {
                match submenu {
                    Some(s) => out.extend(ids(s)),
                    None => out.push(*id),
                }
            }
        }
        out
    }

    fn pin() -> Pin {
        Pin {
            path: Some(r"c:\n\NOTES.exe".into()),
            ..Pin::default()
        }
    }

    fn settings_with_pin() -> Settings {
        let mut s = Settings::default();
        s.dock.pinned.push(pin());
        s
    }

    #[test]
    fn ids_round_trip_and_stay_apart() {
        let mut all = vec![
            Cmd::Magnification,
            Cmd::Refraction,
            Cmd::HideAutomatically,
            Cmd::StartButton,
            Cmd::Restart,
            Cmd::Quit,
            Cmd::About,
            Cmd::RevealTaskbar,
        ];
        all.extend(Page::ALL.map(Cmd::OpenSettings));
        all.extend((0..PRESETS.len()).map(Cmd::Preset));
        all.extend((0..SCHEMES.len()).map(Cmd::Scheme));
        all.extend(AppCmd::ALL.map(Cmd::App));
        all.extend((0..MAX_WINDOW_ROWS).map(Cmd::Window));
        let mut seen = Vec::new();
        for c in all {
            assert_eq!(Cmd::from_id(c.id()), Some(c), "{c:?}");
            assert!(!seen.contains(&c.id()), "{c:?} shares an id");
            seen.push(c.id());
        }
        assert_eq!(Cmd::from_id(0), None);
        assert_eq!(Cmd::from_id(ID_WINDOW + MAX_WINDOW_ROWS as u32), None);
        assert_eq!(Cmd::from_id(ID_PRESET + PRESETS.len() as u32), None);
    }

    #[test]
    fn every_id_of_every_menu_is_a_known_command_and_unique() {
        let app = notes(vec![win(3, "b", false), win(2, "a", true)]);
        let pins = vec![pin()];
        let menus = [
            dbb_menu(),
            app_menu(
                &app,
                std::slice::from_ref(&notes(vec![win(9, "x", false)])),
                &pins,
            ),
            dock_icon_menu(&app, 3, &pins),
            dock_icon_menu(&app, 3, &[]),
            dock_empty_menu(&Settings::default()),
        ];
        for m in &menus {
            let mut seen = ids(m);
            assert!(seen.iter().all(|i| Cmd::from_id(*i).is_some()), "{seen:?}");
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), ids(m).len(), "ids repeat in {:?}", labels(m));
        }
    }

    #[test]
    fn the_dbb_menu_has_the_rows_of_the_plan_and_none_of_later_milestones() {
        let m = dbb_menu();
        assert_eq!(
            labels(&m),
            [
                "About",
                "-",
                "Appearance…",
                "Settings…",
                "Show Windows taskbar",
                "-",
                "Restart dbb",
                "Quit dbb"
            ]
        );
        assert!(
            matches!(
                item(&m, "About"),
                Row::Item {
                    submenu: None,
                    enabled: true,
                    ..
                }
            ),
            "a plain row: the popover has the details"
        );
    }

    fn built_dbb_menu(guarded: bool) -> MenuModel {
        let anchor = Anchor::Below(crate::bar::Rect {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        });
        build(Pending::Dbb { anchor }, &Settings::default(), None, guarded)
            .expect("the dbb menu always builds")
            .model
    }

    #[test]
    fn show_windows_taskbar_is_in_the_menu_with_a_guard_and_gone_without_one() {
        let with = built_dbb_menu(true);
        assert_eq!(labels(&with), labels(&dbb_menu()));
        assert!(labels(&with).contains(&"Show Windows taskbar".to_string()));
        // Standalone: no row, and no stray separator where it was (it shares the Settings group).
        let without = built_dbb_menu(false);
        assert_eq!(
            labels(&without),
            [
                "About",
                "-",
                "Appearance…",
                "Settings…",
                "-",
                "Restart dbb",
                "Quit dbb"
            ]
        );
    }

    #[test]
    fn only_the_dbb_menus_about_row_hands_the_foreground_to_the_next_popup() {
        let anchor = Anchor::Below(crate::bar::Rect {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        });
        let dbb = build(Pending::Dbb { anchor }, &Settings::default(), None, true)
            .expect("the dbb menu always builds");
        assert_eq!(dbb.hands_over(), Some(id_of(&dbb.model, "About")));
        let empty = build(
            Pending::DockEmpty { anchor },
            &Settings::default(),
            None,
            true,
        )
        .expect("the dock menu always builds");
        assert_eq!(empty.hands_over(), None);
    }

    #[test]
    fn picking_show_windows_taskbar_asks_the_guard_and_only_in_the_dbb_menu() {
        let m = dbb_menu();
        let s = Settings::default();
        assert_eq!(
            resolve(id_of(&m, "Show Windows taskbar"), &Ctx::Dbb, &s),
            Outcome::RevealTaskbar
        );
        assert_eq!(
            resolve(Cmd::RevealTaskbar.id(), &Ctx::DockEmpty, &s),
            Outcome::None
        );
    }

    #[test]
    fn dbb_menu_picks() {
        let m = dbb_menu();
        let s = Settings::default();
        let pick = |label: &str| resolve(id_of(&m, label), &Ctx::Dbb, &s);
        assert_eq!(pick("Settings…"), Outcome::OpenSettings(Page::General));
        assert_eq!(pick("Appearance…"), Outcome::OpenSettings(Page::Appearance));
        assert_eq!(pick("Restart dbb"), Outcome::Restart);
        assert_eq!(pick("Quit dbb"), Outcome::Quit);
        assert_eq!(
            pick("About"),
            Outcome::About,
            "the popover, not the settings window's About page"
        );
        // About, Restart and Quit mean nothing in another menu.
        assert_eq!(resolve(Cmd::Quit.id(), &Ctx::DockEmpty, &s), Outcome::None);
        assert_eq!(resolve(Cmd::About.id(), &Ctx::DockEmpty, &s), Outcome::None);
    }

    #[test]
    fn picking_about_asks_for_the_popover_under_the_monogram_the_menu_came_from() {
        let item = crate::bar::Rect {
            left: 8,
            top: 4,
            right: 40,
            bottom: 30,
        };
        let anchor = Anchor::Below(item);
        // The request that opens the dbb menu keeps its anchor; the pick later uses it (no app window in a test: nothing is posted).
        submit(Pending::Dbb { anchor });
        assert!(matches!(take_pending(), Some(Pending::Dbb { .. })));
        perform(Outcome::About);
        assert_eq!(
            popover::take_pending(),
            Some(popover::Request::About { anchor })
        );
        assert_eq!(popover::take_pending(), None);
    }

    #[test]
    fn the_app_menu_has_its_rows_with_their_shortcuts() {
        let app = notes(vec![win(3, "b", false)]);
        let other = notes(vec![win(9, "x", false)]);
        let m = app_menu(&app, &[other], &[]);
        assert_eq!(
            labels(&m),
            [
                "# Notes",
                "-",
                "New window",
                "-",
                "Minimise",
                "Hide others",
                "-",
                "Close window",
                "Quit app",
                "Force quit"
            ]
        );
        let shortcut = |l: &str| match item(&m, l) {
            Row::Item { shortcut, .. } => shortcut.clone(),
            _ => None,
        };
        assert_eq!(shortcut("New window").as_deref(), Some("Ctrl+N"));
        assert_eq!(shortcut("Minimise").as_deref(), Some("Win+↓"));
        assert_eq!(shortcut("Close window").as_deref(), Some("Alt+F4"));
        assert_eq!(shortcut("Quit app"), None);
        assert!(is_enabled(&m, "Hide others"));
    }

    #[test]
    fn the_app_menu_greys_rows_that_cannot_act() {
        // No other app with a visible window: nothing to hide. No image or AUMID: no way to start it again.
        let nameless = AppRef {
            aumid: None,
            image_path: None,
            name: None,
            windows: vec![win(3, "b", false)],
        };
        let hidden = notes(vec![win(9, "x", true)]);
        let m = app_menu(&nameless, &[hidden], &[]);
        assert!(!is_enabled(&m, "Hide others"));
        assert!(!is_enabled(&m, "New window"));
        assert_eq!(labels(&m)[0], "# App");
    }

    #[test]
    fn minimise_and_close_window_act_on_the_front_window_only() {
        let app = notes(vec![win(3, "b", false), win(2, "a", false)]);
        let others = vec![notes(vec![win(9, "x", false), win(8, "y", true)])];
        let ctx = Ctx::App(AppCtx {
            app: app.clone(),
            others,
            window: Some(2),
        });
        let m = app_menu(&app, &[], &[]);
        let s = Settings::default();
        let pick = |l: &str| resolve(id_of(&m, l), &ctx, &s);
        assert_eq!(pick("Minimise"), Outcome::Steps(vec![Step::Minimise(2)]));
        assert_eq!(pick("Close window"), Outcome::Steps(vec![Step::Close(2)]));
        assert_eq!(
            pick("Quit app"),
            Outcome::Steps(vec![Step::Close(3), Step::Close(2)])
        );
        assert_eq!(pick("Hide others"), Outcome::Steps(vec![Step::Minimise(9)]));
        assert_eq!(
            pick("New window"),
            Outcome::Steps(vec![Step::Launch(actions::Launch::Path {
                path: r"C:\n\notes.exe".into(),
                args: None
            })])
        );
    }

    #[test]
    fn a_running_unpinned_app_with_two_windows() {
        let app = notes(vec![win(3, "b.txt", false), win(2, "a.txt", true)]);
        let m = dock_icon_menu(&app, 3, &[]);
        assert_eq!(
            labels(&m),
            [
                "b.txt",
                "a.txt",
                "-",
                "New window",
                "Pin to dock",
                "Show in Explorer",
                "-",
                "Close all windows",
                "Quit",
                "Force quit"
            ]
        );
        assert!(is_checked(&m, "b.txt"));
        assert!(!is_checked(&m, "a.txt"));
    }

    #[test]
    fn a_pinned_app_offers_unpin_not_pin() {
        let app = notes(vec![win(3, "b.txt", false)]);
        let m = dock_icon_menu(&app, 0, &[pin()]);
        let l = labels(&m);
        assert!(
            l.contains(&"Unpin from dock".to_string()) && !l.contains(&"Pin to dock".to_string()),
            "{l:?}"
        );
        assert!(
            !is_checked(&m, "b.txt"),
            "no check when the foreground is another app"
        );
    }

    #[test]
    fn a_pinned_app_that_is_not_running_has_no_window_list_and_cannot_be_closed() {
        let app = notes(Vec::new());
        let m = dock_icon_menu(&app, 0, &[pin()]);
        assert_eq!(
            labels(&m),
            ["New window", "Unpin from dock", "Show in Explorer"]
        );
    }

    #[test]
    fn an_app_with_nothing_to_start_or_pin_still_lists_and_closes_its_windows() {
        let anon = AppRef {
            aumid: None,
            image_path: None,
            name: Some("Tool".into()),
            windows: vec![win(3, "", false)],
        };
        let m = dock_icon_menu(&anon, 3, &[]);
        assert_eq!(
            labels(&m),
            ["Tool", "-", "Close all windows", "Quit", "Force quit"],
            "an untitled window shows the app name"
        );
    }

    #[test]
    fn force_quit_is_hidden_for_explorer_and_for_an_app_that_is_not_running() {
        let explorer = AppRef {
            aumid: Some(EXPLORER_AUMID.into()),
            image_path: Some(r"C:\Windows\explorer.exe".into()),
            name: Some("Finder".into()),
            windows: vec![win(3, r"C:\", false)],
        };
        let dock = labels(&dock_icon_menu(&explorer, 3, &[]));
        assert_eq!(dock.last().map(String::as_str), Some("Quit"), "{dock:?}");
        assert!(!labels(&app_menu(&explorer, &[], &[])).contains(&"Force quit".to_string()));
        assert!(!labels(&dock_icon_menu(&notes(Vec::new()), 0, &[pin()]))
            .contains(&"Force quit".to_string()));
    }

    #[test]
    fn a_uwp_app_is_pinned_by_aumid_and_has_no_image_to_show() {
        let (aumid, path) = identity_of(
            Some("Pkg_x!App".into()),
            Some(r"C:\Windows\System32\ApplicationFrameHost.exe".into()),
        );
        assert_eq!((aumid.as_deref(), path), (Some("Pkg_x!App"), None));
        let (aumid, path) = identity_of(Some("Vendor.App".into()), Some(r"C:\a.exe".into()));
        assert_eq!(
            (aumid.as_deref(), path.as_deref()),
            (Some("Vendor.App"), Some(r"C:\a.exe"))
        );
        assert_eq!(identity_of(Some(String::new()), None), (None, None));
        let uwp = AppRef {
            aumid,
            image_path: None,
            name: Some("X".into()),
            windows: vec![win(1, "t", false)],
        };
        assert!(!labels(&dock_icon_menu(&uwp, 1, &[])).contains(&"Show in Explorer".to_string()));
    }

    #[test]
    fn dock_icon_picks() {
        let app = notes(vec![win(3, "b.txt", false), win(2, "a.txt", true)]);
        let ctx = Ctx::Dock(AppCtx {
            app: app.clone(),
            others: Vec::new(),
            window: None,
        });
        let s = Settings::default();
        let m = dock_icon_menu(&app, 3, &s.dock.pinned);
        let pick = |l: &str| resolve(id_of(&m, l), &ctx, &s);
        assert_eq!(
            pick("b.txt"),
            Outcome::Steps(vec![Step::Activate {
                hwnd: 3,
                restore: false
            }])
        );
        assert_eq!(
            pick("a.txt"),
            Outcome::Steps(vec![Step::Activate {
                hwnd: 2,
                restore: true
            }])
        );
        assert_eq!(
            pick("Close all windows"),
            Outcome::Steps(vec![Step::Close(3), Step::Close(2)])
        );
        assert_eq!(
            pick("Quit"),
            Outcome::Steps(vec![Step::Close(3), Step::Close(2)])
        );
        assert_eq!(
            pick("Force quit"),
            Outcome::Steps(vec![Step::ForceQuit(vec![3, 2])])
        );
        assert_eq!(
            pick("Show in Explorer"),
            Outcome::Steps(vec![Step::Reveal(r"C:\n\notes.exe".into())])
        );
        assert_eq!(
            pick("Pin to dock"),
            Outcome::Steps(vec![Step::Pin(app.clone())])
        );
        // With the pin in the settings, the same app unpins.
        let pinned = settings_with_pin();
        let m = dock_icon_menu(&app, 3, &pinned.dock.pinned);
        assert_eq!(
            resolve(id_of(&m, "Unpin from dock"), &ctx, &pinned),
            Outcome::Steps(vec![Step::Unpin(app)])
        );
        // A window row past the end (the list changed) does nothing.
        assert_eq!(resolve(Cmd::Window(5).id(), &ctx, &s), Outcome::None);
    }

    #[test]
    fn long_window_lists_and_titles_are_cut() {
        let windows: Vec<WindowRef> = (0..30)
            .map(|i| win(i + 1, &"t".repeat(100), false))
            .collect();
        let m = dock_icon_menu(&notes(windows), 0, &[]);
        let rows = labels(&m);
        assert_eq!(
            rows.iter().take_while(|l| *l != "-").count(),
            MAX_WINDOW_ROWS
        );
        assert_eq!(rows[0].chars().count(), MAX_TITLE_CHARS);
        assert!(rows[0].ends_with('…'));
        assert_eq!(clip("a\nb\t c ", 10), "a b  c");
        assert_eq!(clip("abc", 3), "abc");
    }

    #[test]
    fn the_empty_dock_menu_shows_the_current_settings() {
        let mut s = Settings::default();
        s.glass.appearance = 0.5;
        s.glass.scheme = Scheme::Dark;
        s.dock.hover_effect = HoverEffect::Magnify;
        let m = dock_empty_menu(&s);
        assert_eq!(
            labels(&m),
            [
                "Magnification",
                "Refraction",
                "Appearance",
                "Light/dark",
                "Hide automatically",
                "Start button",
                "-",
                "Dock settings…"
            ]
        );
        assert!(is_checked(&m, "Magnification"));
        assert!(!is_checked(&m, "Start button"), "off by default");
        s.dock.start_button = true;
        assert!(is_checked(&dock_empty_menu(&s), "Start button"));
        s.dock.start_button = false;
        assert!(!is_checked(&m, "Refraction"), "option B is the default");
        assert!(
            !is_checked(&m, "Hide automatically"),
            "the strip is reserved by default"
        );
        s.dock.space = DockSpace::Autohide;
        assert!(is_checked(&dock_empty_menu(&s), "Hide automatically"));
        s.dock.space = DockSpace::Overlay;
        assert!(
            !is_checked(&dock_empty_menu(&s), "Hide automatically"),
            "overlay is not auto-hide"
        );
        s.dock.space = DockSpace::Reserve;
        s.glass.mode = GlassMode::Refraction;
        assert!(is_checked(&dock_empty_menu(&s), "Refraction"));
        s.glass.mode = GlassMode::Dwm;
        let appearance = sub(&m, "Appearance");
        assert_eq!(
            labels(appearance),
            [
                "Clear",
                "Light frost",
                "Medium frost",
                "Heavy frost",
                "Frosted"
            ]
        );
        assert_eq!(PRESETS.map(|(v, _)| v), [0.0, 0.25, 0.5, 0.75, 1.0]);
        let checked: Vec<_> = labels(appearance)
            .into_iter()
            .filter(|l| is_checked(appearance, l))
            .collect();
        assert_eq!(checked, ["Medium frost"]);
        let scheme = sub(&m, "Light/dark");
        assert_eq!(labels(scheme), ["Auto", "Light", "Dark"]);
        assert!(
            is_checked(scheme, "Dark")
                && !is_checked(scheme, "Auto")
                && !is_checked(scheme, "Light")
        );
        // A value between the presets (set in the settings window) checks none.
        s.glass.appearance = 0.4;
        s.dock.hover_effect = HoverEffect::None;
        let m = dock_empty_menu(&s);
        assert!(!is_checked(&m, "Magnification"));
        assert!(labels(sub(&m, "Appearance"))
            .iter()
            .all(|l| !is_checked(sub(&m, "Appearance"), l)));
    }

    #[test]
    fn the_empty_dock_menu_picks_become_settings_edits() {
        let mut s = Settings::default();
        let m = dock_empty_menu(&s);
        let pick = |s: &Settings, m: &MenuModel, sub_label: Option<&str>, l: &str| {
            let menu = sub_label.map_or(m, |n| sub(m, n));
            resolve(id_of(menu, l), &Ctx::DockEmpty, s)
        };
        assert_eq!(
            pick(&s, &m, Some("Appearance"), "Heavy frost"),
            Outcome::Edit(Edit::Appearance(0.75))
        );
        assert_eq!(
            pick(&s, &m, Some("Light/dark"), "Light"),
            Outcome::Edit(Edit::Scheme(Scheme::Light))
        );
        assert_eq!(
            pick(&s, &m, None, "Dock settings…"),
            Outcome::OpenSettings(Page::Dock)
        );
        // Magnification toggles magnify <-> none.
        s.dock.hover_effect = HoverEffect::Magnify;
        assert_eq!(
            pick(&s, &m, None, "Magnification"),
            Outcome::Edit(Edit::HoverEffect(HoverEffect::None))
        );
        s.dock.hover_effect = HoverEffect::Lift;
        assert_eq!(
            pick(&s, &m, None, "Magnification"),
            Outcome::Edit(Edit::HoverEffect(HoverEffect::Magnify))
        );
        // Refraction toggles dwm <-> refraction.
        assert_eq!(
            pick(&s, &m, None, "Refraction"),
            Outcome::Edit(Edit::GlassMode(GlassMode::Refraction))
        );
        s.glass.mode = GlassMode::Refraction;
        assert_eq!(
            pick(&s, &m, None, "Refraction"),
            Outcome::Edit(Edit::GlassMode(GlassMode::Dwm))
        );
    }

    #[test]
    fn hide_automatically_toggles_autohide_and_reserve_and_writes_only_dock_space() {
        let mut s = Settings::default();
        let m = dock_empty_menu(&s);
        let pick = |s: &Settings| resolve(id_of(&m, "Hide automatically"), &Ctx::DockEmpty, s);
        assert_eq!(
            pick(&s),
            Outcome::Edit(Edit::DockSpace(DockSpace::Autohide))
        );
        s.dock.space = DockSpace::Autohide;
        assert_eq!(pick(&s), Outcome::Edit(Edit::DockSpace(DockSpace::Reserve)));
        s.dock.space = DockSpace::Overlay;
        assert_eq!(
            pick(&s),
            Outcome::Edit(Edit::DockSpace(DockSpace::Autohide)),
            "from overlay the row turns it on"
        );
        // Only the dock's own menu has the row.
        assert_eq!(
            resolve(Cmd::HideAutomatically.id(), &Ctx::Dbb, &s),
            Outcome::None
        );
        let mut s = Settings::default();
        let before = s.clone();
        apply_edit(&Edit::DockSpace(DockSpace::Autohide), &mut s);
        assert_eq!(s.dock.space, DockSpace::Autohide);
        apply_edit(&Edit::DockSpace(DockSpace::Reserve), &mut s);
        assert_eq!(s, before);
    }

    #[test]
    fn the_start_button_row_toggles_dock_start_button_and_writes_only_that() {
        let mut s = Settings::default();
        let m = dock_empty_menu(&s);
        let pick = |s: &Settings| resolve(id_of(&m, "Start button"), &Ctx::DockEmpty, s);
        assert_eq!(pick(&s), Outcome::Edit(Edit::StartButton(true)));
        s.dock.start_button = true;
        assert_eq!(pick(&s), Outcome::Edit(Edit::StartButton(false)));
        // Only the dock's own menu has the row.
        assert_eq!(resolve(Cmd::StartButton.id(), &Ctx::Dbb, &s), Outcome::None);
        let mut t = Settings::default();
        let before = t.clone();
        apply_edit(&Edit::StartButton(true), &mut t);
        assert!(t.dock.start_button);
        assert_eq!(dbb_config::changed_keys(&before, &t), ["dock.start_button"]);
        apply_edit(&Edit::StartButton(false), &mut t);
        assert_eq!(t, before);
    }

    #[test]
    fn the_refraction_row_writes_glass_mode_and_nothing_else() {
        let mut s = Settings::default();
        let before = s.clone();
        apply_edit(&Edit::GlassMode(GlassMode::Refraction), &mut s);
        assert_eq!(s.glass.mode, GlassMode::Refraction);
        apply_edit(&Edit::GlassMode(GlassMode::Dwm), &mut s);
        assert_eq!(s, before, "toggling back leaves the settings as they were");
    }

    #[test]
    fn edits_change_only_their_key() {
        let mut s = Settings::default();
        let before = s.clone();
        apply_edit(&Edit::Appearance(0.25), &mut s);
        apply_edit(&Edit::Scheme(Scheme::Light), &mut s);
        apply_edit(&Edit::HoverEffect(HoverEffect::None), &mut s);
        assert_eq!(
            (s.glass.appearance, s.glass.scheme, s.dock.hover_effect),
            (0.25, Scheme::Light, HoverEffect::None)
        );
        s.glass.appearance = before.glass.appearance;
        s.glass.scheme = before.glass.scheme;
        s.dock.hover_effect = before.dock.hover_effect;
        assert_eq!(s, before);
    }

    #[test]
    fn the_settings_exe_sits_next_to_the_shell() {
        assert_eq!(
            settings_exe(Path::new(r"C:\dbb\dbb-shell.exe")),
            PathBuf::from(r"C:\dbb\dbb-settings.exe")
        );
        assert_eq!(Page::Dock.arg(), "dock");
    }

    #[test]
    fn app_refs_put_the_asked_window_first_and_keep_minimised_state() {
        let info = AppInfo {
            id: AppId::Path(r"c:\n\notes.exe".into()),
            windows: vec![
                crate::apps::WindowInfo {
                    hwnd: 3,
                    title: "b".into(),
                    monitor: String::new(),
                    minimized: false,
                    attention: false,
                    foreground: true,
                },
                crate::apps::WindowInfo {
                    hwnd: 2,
                    title: "a".into(),
                    monitor: String::new(),
                    minimized: true,
                    attention: false,
                    foreground: false,
                },
            ],
            foreground: true,
            attention: false,
            starting: false,
        };
        let w = window_refs(&info, Some(2));
        assert_eq!(w, vec![win(2, "a", true), win(3, "b", false)]);
        assert_eq!(
            window_refs(&info, Some(99)),
            vec![win(3, "b", false), win(2, "a", true)]
        );
        assert_eq!(window_refs(&info, None)[0].hwnd, 3);
    }
}
