use super::layout::{thumb_size, thumb_x};
use super::*;
use dbb_win::audio::Device;
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<State> = RefCell::new(State::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn device(name: &str, is_default: bool) -> Device {
    Device {
        id: format!("id-{name}"),
        name: name.to_string(),
        is_default,
        ..Device::default()
    }
}

fn system(volume: f32, muted: bool, devices: &[(&str, bool)]) {
    SYSTEM.with(|s| {
        *s.borrow_mut() = State {
            available: true,
            volume,
            muted,
            devices: devices.iter().map(|(n, d)| device(n, *d)).collect(),
            ..State::default()
        }
    });
    LOG.with(|l| l.borrow_mut().clear());
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn read() -> State {
    SYSTEM.with(|s| s.borrow().clone())
}

fn set_volume(v: f32) {
    LOG.with(|l| l.borrow_mut().push(format!("volume {:.2}", v)));
}

fn set_muted(m: bool) {
    LOG.with(|l| l.borrow_mut().push(format!("muted {m}")));
}

fn open_settings() {
    LOG.with(|l| l.borrow_mut().push("settings".into()));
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

fn popover(volume: f32, muted: bool) -> Volume {
    system(volume, muted, &[("Speakers", true), ("Headphones", false)]);
    let anchor = Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    });
    Volume::with(
        anchor,
        work(),
        96,
        Hooks {
            read,
            set_volume,
            set_muted,
            open_settings,
        },
        fixed_measure,
    )
}

/// Glass pixels of a box's middle, as screen pixels.
fn screen(v: &Volume, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

fn at_track(v: &Volume, percent: i32) -> (i32, i32) {
    let t = v.layout.track;
    (v.glass.left + t.x + t.w * percent / 100, v.glass.top + t.y)
}

fn click(v: &mut Volume, r: IRect) -> Reply {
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

mod keys;
mod layout;
mod pointer;
mod reread;
