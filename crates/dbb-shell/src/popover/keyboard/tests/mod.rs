use std::cell::{Cell, RefCell};

use dbb_win::keyboard::Kind;
use windows::core::GUID;

use super::*;

pub(super) const FR: Hkl = 0x040C_040C;
pub(super) const US: Hkl = 0x0409_0409;
pub(super) const DE: Hkl = 0x0407_0407;
/// The window the user came from when the popover is made, and the one in front later.
pub(super) const CAME_FROM: isize = 7;
pub(super) const IN_FRONT: isize = 9;

thread_local! {
    static SYSTEM: RefCell<State> = RefCell::new(State::default());
    /// The layout every window has.
    static LAYOUT: Cell<Option<Hkl>> = const { Cell::new(None) };
    static FRONT: Cell<isize> = const { Cell::new(CAME_FROM) };
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn entry(hkl: Hkl, code: &str, name: &str) -> Entry {
    Entry {
        kind: Kind::Layout,
        langid: (hkl & 0xFFFF) as u16,
        hkl,
        clsid: GUID::zeroed(),
        profile: GUID::zeroed(),
        code: code.into(),
        language: format!("{code} language"),
        name: name.into(),
    }
}

pub(super) fn state(entries: Vec<Entry>) -> State {
    State {
        entries,
        tsf: true,
        per_window: false,
    }
}

/// French, English and German.
pub(super) fn three() -> State {
    state(vec![
        entry(FR, "FR", "French"),
        entry(US, "EN", "US"),
        entry(DE, "DE", "German"),
    ])
}

/// `n` input methods `L0`, `L1`, ... with a language each.
pub(super) fn many(n: usize) -> State {
    state(
        (0..n)
            .map(|i| entry(0x1000 + i, &format!("L{i}"), "layout"))
            .collect(),
    )
}

/// The system as the popover reads it: the list, the layout of every window, the window in front.
pub(super) fn system(state: State, layout: Option<Hkl>, front: isize) {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    LAYOUT.set(layout);
    FRONT.set(front);
    LOG.with(|l| l.borrow_mut().clear());
}

pub(super) fn set_front(window: isize) {
    FRONT.set(window);
}

pub(super) fn set_state(state: State, layout: Option<Hkl>) {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    LAYOUT.set(layout);
}

pub(super) fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn read() -> State {
    SYSTEM.with(|s| s.borrow().clone())
}

fn layout_at(_: isize) -> Option<Hkl> {
    LAYOUT.get()
}

fn front() -> isize {
    FRONT.get()
}

fn pick(target: isize, entry: &Entry, per_window: bool) {
    LOG.with(|l| {
        l.borrow_mut()
            .push(format!("pick {target} {} {per_window}", entry.code))
    });
}

fn open_settings(page: &'static str) {
    LOG.with(|l| l.borrow_mut().push(format!("open {page}")));
}

fn refresh() {
    LOG.with(|l| l.borrow_mut().push("refresh".into()));
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

pub(super) fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

pub(super) fn anchor() -> Anchor {
    Anchor::Below(Rect {
        left: 1660,
        top: 5,
        right: 1692,
        bottom: 32,
    })
}

/// A popover over the system `state` whose front app has the layout `layout`; the window the user came from is
/// [`CAME_FROM`].
pub(super) fn popover(state: State, layout: Option<Hkl>) -> Keyboard {
    system(state, layout, CAME_FROM);
    Keyboard::with(
        anchor(),
        work(),
        96,
        Hooks {
            read,
            layout_of: layout_at,
            front,
            pick,
            open_settings,
            refresh,
        },
        fixed_measure,
    )
}

/// The screen point at the centre of the glass box `r`.
pub(super) fn screen(v: &Keyboard, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

pub(super) fn click(v: &mut impl Content, at: (i32, i32)) -> Reply {
    let (x, y) = at;
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

#[test]
fn the_app_is_told_the_popover_is_open_from_opened_to_closed() {
    // `on_keyboard` wakes the popup only while this holds.
    let mut v = popover(three(), Some(FR));
    assert!(!crate::keyboard::popover_open());
    v.opened();
    assert!(crate::keyboard::popover_open());
    v.closed(CloseReason::Dismissed);
    assert!(!crate::keyboard::popover_open());
}

mod keys;
mod layout;
