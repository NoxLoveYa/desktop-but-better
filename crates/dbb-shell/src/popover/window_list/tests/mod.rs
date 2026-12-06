//! The window list as a `popup::Content`: the system calls are recorded instead of made.

mod events;
mod follow;

use std::cell::{Cell, RefCell};

use super::*;
use crate::apps::{AppId, AppInfo, WindowInfo};
use crate::popover::{VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP};

/// What the list did to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Activate(Hwnd),
    Minimize(Hwnd),
    Close(Hwnd),
}

thread_local! {
    static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    /// The windows `Hooks::minimized` says are minimised.
    static MINIMIZED: RefCell<Vec<Hwnd>> = const { RefCell::new(Vec::new()) };
    static SHIFT: Cell<bool> = const { Cell::new(false) };
}

fn calls() -> Vec<Call> {
    CALLS.with(|c| c.borrow().clone())
}

fn record(c: Call) {
    CALLS.with(|calls| calls.borrow_mut().push(c));
}

fn hooks() -> Hooks {
    Hooks {
        activate: |h| record(Call::Activate(h)),
        minimize: |h| record(Call::Minimize(h)),
        close: |h| record(Call::Close(h)),
        minimized: |h| MINIMIZED.with(|m| m.borrow().contains(&h)),
        title: |h| format!("new {h}"),
        shift: || SHIFT.get(),
    }
}

const WORK: Rect = Rect {
    left: 0,
    top: 0,
    right: 1920,
    bottom: 1040,
};

fn anchor() -> Anchor {
    Anchor::Above(Rect {
        left: 960,
        top: 1000,
        right: 961,
        bottom: 1001,
    })
}

fn snapshot(hwnds: &[Hwnd], front: Option<Hwnd>) -> Snapshot {
    let windows: Vec<_> = hwnds
        .iter()
        .map(|&hwnd| crate::apps::click::LiveWindow {
            hwnd,
            minimized: false,
        })
        .collect();
    Snapshot::with_titles(
        "App",
        AppId::Path("c:\\a.exe".into()),
        None,
        &windows,
        front,
        |h| format!("window {h}"),
    )
}

/// A list of the windows `1..=n` at 96 dpi on a 1920 x 1040 work area, `front` in front.
fn list(n: isize, front: Option<Hwnd>) -> WindowList {
    let hwnds: Vec<Hwnd> = (1..=n).collect();
    WindowList::with(anchor(), WORK, 96, snapshot(&hwnds, front), hooks())
}

/// The app as the model has it with these windows.
fn app(hwnds: &[Hwnd]) -> AppInfo {
    AppInfo {
        id: AppId::Path("c:\\a.exe".into()),
        windows: hwnds
            .iter()
            .map(|&hwnd| WindowInfo {
                hwnd,
                title: String::new(),
                monitor: String::new(),
                minimized: false,
                attention: false,
                foreground: false,
                opened: 0,
            })
            .collect(),
        foreground: false,
        attention: false,
        starting: false,
    }
}

/// A screen point inside card `i`'s body (not on its close glyph), and one on its close glyph.
fn on_card(l: &WindowList, i: usize) -> (i32, i32) {
    let r = l.layout.rects(i).expect("a visible card");
    (
        l.glass.left + r.thumb_box.x + r.thumb_box.w / 2,
        l.glass.top + r.thumb_box.y + r.thumb_box.h / 2,
    )
}

fn on_close(l: &WindowList, i: usize) -> (i32, i32) {
    let [x, y] = l.layout.rects(i).expect("a visible card").close.centre();
    (l.glass.left + x as i32, l.glass.top + y as i32)
}

/// Where a mouse event lands: a screen point, the body of a card, or the close glyph of a card.
trait Spot {
    fn at(&self, l: &WindowList) -> (i32, i32);
}

impl Spot for (i32, i32) {
    fn at(&self, _: &WindowList) -> (i32, i32) {
        *self
    }
}

/// The body of card `.0`.
#[derive(Clone, Copy)]
struct Body(usize);
/// The close glyph of card `.0`.
#[derive(Clone, Copy)]
struct Glyph(usize);

impl Spot for Body {
    fn at(&self, l: &WindowList) -> (i32, i32) {
        on_card(l, self.0)
    }
}

impl Spot for Glyph {
    fn at(&self, l: &WindowList) -> (i32, i32) {
        on_close(l, self.0)
    }
}

fn down(l: &mut WindowList, at: impl Spot) -> Reply {
    let (x, y) = at.at(l);
    l.event(Event::MouseDown {
        x,
        y,
        primary: true,
    })
}

fn up(l: &mut WindowList, at: impl Spot) -> Reply {
    let (x, y) = at.at(l);
    l.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

/// A left click at `at`.
fn click(l: &mut WindowList, at: impl Spot + Copy) -> Reply {
    down(l, at);
    up(l, at)
}

fn selected_hwnd(l: &WindowList) -> Option<Hwnd> {
    l.list.selected_hwnd()
}

#[test]
fn the_list_is_a_row_of_cards_above_the_icon_inside_the_work_area() {
    let l = list(3, Some(2));
    assert_eq!(l.layout.count, 3);
    assert!(!l.layout.list_mode);
    assert_eq!(l.layout.rows, 1);
    let g = l.glass;
    assert!(g.left >= WORK.left && g.right <= WORK.right && g.top >= WORK.top);
    assert!(g.bottom < 1000, "above the icon's top edge");
    assert_eq!(
        (g.width(), g.height()),
        (l.layout.panel.w, l.layout.panel.h)
    );
    assert_eq!(
        selected_hwnd(&l),
        Some(2),
        "the window in front is selected"
    );
}

#[test]
fn it_plans_one_glass_window_with_the_popovers_radius() {
    let mut l = list(2, None);
    let plans = l.plan();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].glass, l.glass);
    assert_eq!(l.max_levels(), 1);
    assert!(l.wants_middle());
    assert!(l.refracts(), "it follows the user's glass mode");
}

#[test]
fn many_windows_become_a_list_that_scrolls_by_rows() {
    let mut l = list(30, None);
    assert!(l.layout.list_mode);
    assert_eq!(l.layout.visible_rows, crate::window_cards::LIST_MAX_ROWS);
    let at = on_card(&l, 0);
    let r = l.event(Event::Wheel {
        x: at.0,
        y: at.1,
        delta: -120,
    });
    assert!(r.redraw);
    assert_eq!(
        l.layout.first_row, 1,
        "the wheel away from the user goes up, towards the user down"
    );
    let r = l.event(Event::Wheel {
        x: at.0,
        y: at.1,
        delta: 120,
    });
    assert!(r.redraw);
    assert_eq!(l.layout.first_row, 0);
    assert!(
        !l.event(Event::Wheel {
            x: at.0,
            y: at.1,
            delta: 120
        })
        .redraw,
        "already at the top"
    );
}
