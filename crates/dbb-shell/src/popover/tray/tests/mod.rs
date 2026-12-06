use super::layout::columns;
use super::*;
use crate::tray::model::Image;
use dbb_win::text::TextStyle;
use dbb_win::tray::table::{
    NIN_KEYSELECT, NIN_SELECT, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_RBUTTONDOWN, WM_RBUTTONUP,
};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

thread_local! {
    static ICONS: RefCell<Vec<IconView>> = const { RefCell::new(Vec::new()) };
    static SENT: RefCell<Vec<Delivery>> = const { RefCell::new(Vec::new()) };
    static ENABLED: Cell<bool> = const { Cell::new(true) };
    static CLOCK: Cell<u32> = const { Cell::new(10_000) };
}

fn view(uid: u32, version: u32, show_tip: bool) -> IconView {
    IconView {
        key: IconKey::Id {
            hwnd: 0x100 + uid as isize,
            uid,
        },
        hwnd: 0x100 + uid as isize,
        uid,
        version,
        callback_msg: 0x0400 + uid,
        tip: format!("App {uid}\nsecond line"),
        show_tip,
        image: Some(Arc::new(Image::new(1, 1, vec![uid as u8, 0, 0, 255]))),
        pid: 4000 + uid,
    }
}

fn system(icons: Vec<IconView>) {
    ICONS.with(|i| *i.borrow_mut() = icons);
    SENT.with(|s| s.borrow_mut().clear());
    ENABLED.with(|e| e.set(true));
    CLOCK.with(|c| c.set(10_000));
}

fn sent() -> Vec<Delivery> {
    SENT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

fn hooks() -> Hooks {
    Hooks {
        read: || ICONS.with(|i| i.borrow().clone()),
        deliver: |d| SENT.with(|s| s.borrow_mut().push(d.clone())),
        enabled: || ENABLED.with(|e| e.get()),
        now_ms: || CLOCK.with(|c| c.get()),
        double_click_ms: || 500,
    }
}

/// Half an em per character, no GDI.
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: -1920,
        top: 37,
        right: 0,
        bottom: 1080 - 85,
    }
}

fn popover(icons: Vec<IconView>) -> Tray {
    system(icons);
    let anchor = Anchor::BelowCentred(Rect {
        left: -400,
        top: 5,
        right: -370,
        bottom: 32,
    });
    Tray::with(anchor, work(), 96, hooks(), fixed_measure)
}

fn at(t: &Tray, i: usize) -> (i32, i32) {
    t.anchor_of(i)
}

/// A click as the host sees it: the reply, and when it closes the popover, the close (which posts the callbacks).
fn click(t: &mut Tray, i: usize, primary: bool) -> Reply {
    let (x, y) = at(t, i);
    t.event(Event::MouseDown { x, y, primary });
    let r = t.event(Event::MouseUp { x, y, primary });
    if r.close {
        t.closed(CloseReason::Content);
    }
    r
}

/// A key as the host sees it, like [`click`].
fn key(t: &mut Tray, vk: u32) -> Reply {
    let r = t.event(Event::Key(vk));
    if r.close {
        t.closed(CloseReason::Content);
    }
    r
}

fn three() -> Vec<IconView> {
    vec![view(1, 0, false), view(2, 4, false), view(3, 4, true)]
}

mod click;
mod hover;
mod keys;
mod layout;
mod reread;
