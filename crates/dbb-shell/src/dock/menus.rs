//! The dock's menus (docs/visual-design.md 3, W14): right click on an icon, right click on the empty dock.
//!
//! The dock only raises the **request**; `crate::menus` builds the menu (the app actions of `actions::` for an icon, the
//! dock settings for the empty dock, the stack and bin menus) on the app's next turn of the loop and opens it with
//! `menu::open`.
//!
//! An icon's right click also asks `dbb-jump` for the app's jump list (`jump`): the menu waits for the answer until 150 ms
//! after the click, then opens with or without it.

mod jump;

use std::cell::RefCell;

use dbb_win::backdrop::Rect;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP},
};

pub use jump::remove_item as remove_jump_item;
#[allow(unused_imports)] // first caller: X9
pub use jump::{set_options as set_jump_options, Options as JumpOptions};

use super::start_gate::{self, Act, Gate, Queue};
use crate::apps::focus::Entitlement;
use crate::apps::launch::{self, Target};
use crate::apps::{AppInfo, Hwnd};
use crate::menus::{self, Pending};
use crate::msgs::{self, dock_extras::TIMER_JUMP_BUDGET};
use crate::popup;

/// Where the menu opens: screen pixels, the top centre of the icon (or the cursor on the empty dock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub x: i32,
    pub y: i32,
}

/// A menu the dock wants opened.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// An icon: the app it stands for (windows, foreground, ...) when it is running, whether it is pinned, its label,
    /// and what it points at (the pin, or the app's image) for an app that is not running.
    Item {
        app: Option<AppInfo>,
        pinned: bool,
        name: String,
        target: Option<Target>,
        anchor: Anchor,
    },
    /// The empty part of the dock.
    Empty { anchor: Anchor },
    /// The stack item `dock.stacks[index]`; `name` is its label.
    #[allow(dead_code)] // first caller: DK2
    Stack {
        index: usize,
        name: String,
        anchor: Anchor,
    },
    /// The Recycle Bin item; `items` is the count of its last query (the menu's "Empty Recycle Bin" needs a current one).
    #[allow(dead_code)] // first caller: DK2
    Bin { items: i64, anchor: Anchor },
}

/// Where the glass menu goes: above the icon, centred on its top edge; at the cursor on the empty dock.
fn popup_anchor(request: &Request) -> popup::Anchor {
    match request {
        Request::Item { anchor, .. }
        | Request::Stack { anchor, .. }
        | Request::Bin { anchor, .. } => popup::Anchor::Above(Rect {
            left: anchor.x,
            top: anchor.y,
            right: anchor.x + 1,
            bottom: anchor.y + 1,
        }),
        Request::Empty { anchor } => popup::Anchor::Point {
            x: anchor.x,
            y: anchor.y,
        },
    }
}

/// What waits for the Start menu to leave the foreground: a dock menu, or the activation of a dock click (an open Start
/// holds the foreground, and the raise it would make is refused while it does).
#[derive(Clone, Debug)]
enum Held {
    Menu {
        pending: Box<Pending>,
        /// The jump list ticket of an icon menu (`jump::ask`).
        ticket: Option<u64>,
    },
    Activate {
        hwnd: Hwnd,
        /// The click that entitles the activation, kept from the click itself: the foreground event that releases it is not
        /// the user's input.
        click: Entitlement,
    },
}

/// Posted to the app window when a held activation was queued: the handler calls [`run_queued`]. Clear of the dock's block
/// (+0x40 to +0x49), the menu request (+0x70) and the popovers (+0x72, +0x73).
pub const WM_APP_DOCK_ACTIVATE: u32 = WM_APP + 0x71;

thread_local! {
    /// The request that waits for the Start menu to leave the foreground (`start_gate`). UI thread only.
    static GATE: RefCell<Gate<Held>> = RefCell::new(Gate::default());
    /// The activation a released hold left for the next turn of the loop. UI thread only.
    static LATER: RefCell<Queue<(Hwnd, Entitlement)>> = RefCell::new(Queue::default());
}

/// A left click on a dock icon activates `hwnd` (`apps::launch::activate_entitled`). With an **open** Start in front it
/// would be refused, so Start is closed first and the activation runs when it has left the foreground, as for a menu
/// ([`request`]: the same gate, the same 300 ms timer). A closed (cloaked) Start does not wait: the raise unlocks the
/// foreground and goes on. Call it inside the click's handler.
pub fn activate(hwnd: Hwnd, monitor: Rect) {
    let click = Entitlement::click_now();
    hold(Held::Activate { hwnd, click }, monitor);
}

/// Raises `request`: the menu opens on the app's next turn of the loop (`crate::menus`). When Start is the foreground
/// window it would hide the menu (it is drawn above every topmost window), so Start is closed first and the menu opens
/// when it has left the foreground (`on_foreground`), or after `start_gate::WAIT_MS` at the latest (`on_timer`).
/// `monitor`: the dock's monitor, whose taskbar window gets the close post.
pub fn request(request: Request, monitor: Rect) {
    let anchor = popup_anchor(&request);
    log::debug!("dock menu requested: {request:?}");
    jump::cancel(); // a menu still waiting for its jump list is replaced by this one
    kill_timer(TIMER_JUMP_BUDGET);
    let (pending, ticket) = match request {
        Request::Item {
            app, name, target, ..
        } => {
            let ticket = jump::ask(app.as_ref(), &name, target.as_ref());
            let pending = Pending::DockIcon {
                anchor,
                app,
                name,
                target,
                jump: None,
            };
            (pending, ticket)
        }
        Request::Empty { .. } => (Pending::DockEmpty { anchor }, None),
        Request::Stack { index, name, .. } => (
            Pending::Stack {
                anchor,
                index,
                name,
            },
            None,
        ),
        Request::Bin { items, .. } => (Pending::Bin { anchor, items }, None),
    };
    let pending = Box::new(pending);
    hold(Held::Menu { pending, ticket }, monitor);
}

/// The gate of `held`: it goes at once, or waits for an open Start to be closed.
fn hold(held: Held, monitor: Rect) {
    let start_front = crate::top_bar::start_is_front();
    match GATE.with(|g| g.borrow_mut().request(held, start_front)) {
        Act::Open(h) => {
            kill_timer(msgs::TIMER_MENU_START);
            release(h);
        }
        Act::CloseAndWait => {
            log::debug!("dock request: Start is open: closing it first");
            if crate::top_bar::close_start(Some(monitor)) {
                set_timer(msgs::TIMER_MENU_START, start_gate::WAIT_MS);
            } else {
                // No taskbar window to post to: it goes now, behind Start as it did before.
                log::debug!("dock request: Start could not be closed: going on anyway");
                on_timer();
            }
        }
        Act::Wait => {}
    }
}

/// Does what was held: the menu opens (an icon menu waits for its jump list first, 150 ms after the click at most), the
/// window is activated.
fn release(held: Held) {
    match held {
        Held::Menu { pending, ticket } => match jump::release(*pending, ticket) {
            Ok(p) => menus::submit(p),
            Err(ms) => set_timer(TIMER_JUMP_BUDGET, ms),
        },
        Held::Activate { hwnd, click } => {
            launch::activate_entitled(launch::Source::DockClick, hwnd, click)
        }
    }
}

/// The foreground changed (`WM_APP_FOREGROUND`): a request that waited for Start goes once Start left the foreground. A
/// menu is only submitted (it opens on the app's next turn of the loop); a held activation is queued the same way
/// ([`WM_APP_DOCK_ACTIVATE`]), so no raise runs inside the foreground handler that released it.
pub fn on_foreground(start_front: bool) {
    if let Some(h) = GATE.with(|g| g.borrow_mut().foreground(start_front)) {
        kill_timer(msgs::TIMER_MENU_START);
        match h {
            Held::Activate { hwnd, click } => queue_activation(hwnd, click),
            menu => release(menu),
        }
    }
}

/// Keeps the activation for the app's next turn of the loop and wakes the app window. Without a window to post to (it is
/// gone, or a test) it runs at once.
fn queue_activation(hwnd: Hwnd, click: Entitlement) {
    LATER.with(|q| q.borrow_mut().put((hwnd, click)));
    let app = msgs::app_hwnd();
    // SAFETY: a plain call; a window that is gone makes it fail, which is handled below.
    let posted = app != 0
        && unsafe {
            PostMessageW(
                Some(HWND(app as *mut _)),
                WM_APP_DOCK_ACTIVATE,
                WPARAM(0),
                LPARAM(0),
            )
        }
        .is_ok();
    if !posted {
        run_queued();
    }
}

/// `WM_APP_DOCK_ACTIVATE`: the queued activation of a dock click that waited for Start runs.
pub fn run_queued() {
    if let Some((hwnd, click)) = LATER.with(|q| q.borrow_mut().take()) {
        launch::activate_entitled(launch::Source::DockClick, hwnd, click);
    }
}

/// The wait for Start ran out (`msgs::TIMER_MENU_START`): the waiting request goes anyway.
pub fn on_timer() {
    kill_timer(msgs::TIMER_MENU_START);
    if let Some(h) = GATE.with(|g| g.borrow_mut().timeout()) {
        log::debug!("dock request: Start did not leave the foreground in time: going on anyway");
        release(h);
    }
}

/// `WM_APP_JUMP` (the ticket is in `wParam`): `dbb-jump` answered. The menu that waits for exactly this ticket opens with
/// the list; an answer for any other ticket only filled the worker's cache.
#[allow(dead_code)] // first caller: X9
pub fn on_jump(ticket: u64) {
    if let Some(pending) = jump::on_answer(ticket) {
        kill_timer(TIMER_JUMP_BUDGET);
        menus::submit(pending);
    }
}

/// `TIMER_JUMP_BUDGET`: 150 ms after the click the menu stops waiting and opens without its jump list (an answer that
/// comes later fills the cache only).
#[allow(dead_code)] // first caller: X9
pub fn on_jump_timer() {
    kill_timer(TIMER_JUMP_BUDGET); // a one-shot
    match jump::on_timer() {
        jump::Budget::Idle => {}
        jump::Budget::Rearm(ms) => set_timer(TIMER_JUMP_BUDGET, ms),
        jump::Budget::Open(pending) => {
            log::debug!("dock menu: the jump list was not ready in time: opening without it");
            menus::submit(pending);
        }
    }
}

fn set_timer(id: usize, ms: u32) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; setting it again restarts it.
        unsafe { SetTimer(Some(HWND(app as *mut _)), id, ms, None) };
    }
}

fn kill_timer(id: usize) {
    let app = msgs::app_hwnd();
    if app != 0 {
        // SAFETY: our own window and timer id; killing a timer that is not set is an error value.
        let _ = unsafe { KillTimer(Some(HWND(app as *mut _)), id) };
    }
}

#[cfg(test)]
mod tests;
