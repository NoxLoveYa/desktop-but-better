use super::*;
use dbb_win::power::Mode;
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<Status> = RefCell::new(Status::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// An injected state: a laptop at `percent` on the battery, with `mode`.
fn laptop(percent: u8, mode: Option<Mode>) -> Status {
    Status {
        present: true,
        percent: Some(percent),
        ac_online: Some(false),
        seconds_left: Some(11_520),
        mode,
        ..Status::default()
    }
}

fn system(state: Status) {
    SYSTEM.with(|s| *s.borrow_mut() = state);
    LOG.with(|l| l.borrow_mut().clear());
    ENABLED.with(|e| e.set(true));
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn read() -> Status {
    SYSTEM.with(|s| s.borrow().clone())
}

fn enabled() -> bool {
    ENABLED.with(|e| e.get())
}

fn open_settings(page: &'static str) {
    LOG.with(|l| l.borrow_mut().push(format!("open {page}")));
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

fn popover(state: Status) -> Battery {
    system(state);
    let anchor = Anchor::Below(Rect {
        left: 1640,
        top: 5,
        right: 1700,
        bottom: 32,
    });
    Battery::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            enabled,
            open_settings,
        },
        fixed_measure,
    )
}

fn screen(v: &Battery, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

fn click(v: &mut Battery, r: IRect) -> Reply {
    let (x, y) = screen(v, r);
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

mod input;
mod layout;
