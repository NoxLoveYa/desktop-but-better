//! The requests for a menu, the pending and active state, and building a menu from the window model.

use dbb_config::Settings;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::actions::{AppRef, WindowRef};
use crate::apps::launch::Target;
use crate::apps::{identity, AppId, AppInfo, Hwnd, Model, EXPLORER_AUMID};
use crate::dock::jump::worker::Answer;
use crate::menu::{MenuModel, Row};
use crate::msgs;
use crate::popup::Anchor;
use crate::top_bar::menus::AppTarget;

use super::jump::JumpCtx;
use super::pick::{AppCtx, Ctx};
use super::{
    app_menu, bin_menu, dbb_menu, dock_empty_menu, dock_icon_menu, item_menu, stack_menu, Cmd,
    WM_APP_MENU_OPEN,
};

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
        /// The app's jump list answer, when `dock.jump_lists` is on and the answer came within its budget
        /// (`dock::menus` waits for it before it submits the request); `None`: the menu has no jump sections.
        jump: Option<Answer>,
    },
    DockEmpty {
        anchor: Anchor,
    },
    /// The menu of stack `index` of `dock.stacks`; `name` is the label of its dock item.
    Stack {
        anchor: Anchor,
        index: usize,
        name: String,
    },
    /// The menu of the Recycle Bin; `items` is the count of its last query.
    Bin {
        anchor: Anchor,
        items: i64,
    },
    /// The menu of one item of a stack's popover (right click, the menu key): the item's path.
    StackItem {
        anchor: Anchor,
        path: PathBuf,
    },
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    static ACTIVE: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    /// Where the last dbb menu was asked for: the About popover opens there when its row is picked.
    pub(super) static DBB_ANCHOR: Cell<Option<Anchor>> = const { Cell::new(None) };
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
                    jump: JumpCtx::default(),
                }),
                anchor,
            })
        }
        Pending::DockIcon {
            anchor,
            app,
            name,
            target,
            jump,
        } => {
            let icon = Icon { app, name, target };
            Some(dock_icon_opened(anchor, icon, jump, settings, model))
        }
        Pending::Stack {
            anchor,
            index,
            name,
        } => {
            let stack = settings.dock.stacks.get(index)?;
            Some(Opened {
                model: stack_menu(&name, stack.sort),
                ctx: Ctx::Stack(stack.clone()),
                anchor,
            })
        }
        Pending::Bin { anchor, items } => Some(Opened {
            model: bin_menu(items),
            ctx: Ctx::Bin,
            anchor,
        }),
        Pending::StackItem { anchor, path } => Some(Opened {
            model: item_menu(),
            ctx: Ctx::StackItem(path),
            anchor,
        }),
    }
}

/// What the dock knew of the icon it asked the menu for.
struct Icon {
    app: Option<AppInfo>,
    name: String,
    target: Option<Target>,
}

/// The dock icon menu: the jump list `jump` (when `dock.jump_lists` is on) above the app's own groups.
fn dock_icon_opened(
    anchor: Anchor,
    icon: Icon,
    jump: Option<Answer>,
    settings: &Settings,
    model: Option<&Model>,
) -> Opened {
    let Icon { app, name, target } = icon;
    // The window model's view of the app is fresher than what the dock kept when it asked.
    let info = app
        .as_ref()
        .and_then(|a| model.and_then(|m| m.app(&a.id)).or_else(|| Some(a.clone())));
    let foreground = info
        .as_ref()
        .and_then(|a| a.windows.iter().find(|w| w.foreground))
        .map_or(0, |w| w.hwnd);
    let app = app_ref(info.as_ref(), &name, target.as_ref(), None);
    let jump = jump.filter(|_| settings.dock.jump_lists);
    let list = jump.as_ref().map(|a| a.list.clone()).unwrap_or_default();
    let menu = dock_icon_menu(&app, foreground, &settings.dock.pinned, &list);
    let jump = JumpCtx::new(jump.as_ref(), app.image_path.clone());
    Opened {
        model: menu,
        ctx: Ctx::Dock(AppCtx {
            app,
            others: Vec::new(),
            window: None,
            jump,
        }),
        anchor,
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
pub(super) fn window_refs(info: &AppInfo, first: Option<Hwnd>) -> Vec<WindowRef> {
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
pub(super) fn identity_of(
    aumid: Option<String>,
    path: Option<String>,
) -> (Option<String>, Option<String>) {
    let aumid = aumid.filter(|a| !a.is_empty());
    let path = path.filter(|p| !p.is_empty());
    match &aumid {
        Some(a) if a.contains('!') => (aumid, None),
        _ => (aumid, path),
    }
}

/// The app as the actions see it: the windows of `info`, who it is (read from its first window when it has one, else
/// from the dock item's `target`), the name of the dock label or the bar.
pub(super) fn app_ref(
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
