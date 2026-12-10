use super::*;
use dbb_win::bluetooth::{Access, Device, Kind, Link, RadioState};
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<State> = RefCell::new(State::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn device(id: &str, name: &str, kind: Kind, connected: bool) -> Device {
    Device {
        id: id.into(),
        name: name.into(),
        kind,
        connected,
        battery: None,
        audio: false,
        link: Link::Idle,
    }
}

/// A headset with an audio endpoint.
pub(super) fn headset(connected: bool) -> Device {
    Device {
        audio: true,
        ..device("hs", "Headset", Kind::Headphones, connected)
    }
}

pub(super) fn mouse() -> Device {
    device("mouse", "Mouse", Kind::Mouse, true)
}

pub(super) fn state(radio: RadioState, devices: Vec<Device>) -> State {
    State {
        available: true,
        radio,
        access: Access::Allowed,
        devices,
        ..State::default()
    }
}

fn system(state: State) {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    LOG.with(|l| l.borrow_mut().clear());
}

pub(super) fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn log(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}

fn read() -> State {
    SYSTEM.with(|s| s.borrow().clone())
}

fn set_radio(on: bool) -> bool {
    log(format!("radio {}", if on { "on" } else { "off" }));
    true
}

fn set_radio_refused(_: bool) -> bool {
    false
}

fn connect(id: &str) -> bool {
    log(format!("connect {id}"));
    true
}

fn connect_refused(_: &str) -> bool {
    false
}

fn disconnect(id: &str) -> bool {
    log(format!("disconnect {id}"));
    true
}

fn open_settings(page: &str) {
    log(format!("open {page}"));
}

fn open() {
    log("open popover".into());
}

fn close() {
    log("close popover".into());
}

pub(super) fn hooks() -> Hooks {
    Hooks {
        read,
        set_radio,
        connect,
        disconnect,
        open_settings,
        open,
        close,
    }
}

/// Half an em per character: no GDI (measuring on parallel test threads is not stable).
fn fixed_measure(s: &str, style: &TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

pub(super) fn popover_at(state: State, dpi: u32, hooks: Hooks) -> Bluetooth {
    system(state);
    let anchor = Anchor::Below(Rect {
        left: 1560,
        top: 5,
        right: 1592,
        bottom: 32,
    });
    Bluetooth::with(anchor, work(), dpi, hooks, fixed_measure)
}

pub(super) fn popover(state: State) -> Bluetooth {
    popover_at(state, 96, hooks())
}

pub(super) fn with_refused_radio(state: State) -> Bluetooth {
    popover_at(
        state,
        96,
        Hooks {
            set_radio: set_radio_refused,
            ..hooks()
        },
    )
}

pub(super) fn with_refused_connect(state: State) -> Bluetooth {
    popover_at(
        state,
        96,
        Hooks {
            connect: connect_refused,
            ..hooks()
        },
    )
}

/// The system's state changes and the popover is told.
pub(super) fn publish(v: &mut Bluetooth, state: State) -> Reply {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    v.external_changed()
}

pub(super) fn screen(v: &Bluetooth, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

pub(super) fn click(v: &mut Bluetooth, at: impl FnOnce(&Layout) -> IRect) -> Reply {
    let (x, y) = screen(v, at(&v.layout));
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

mod keys;
mod layout;
mod rows;
