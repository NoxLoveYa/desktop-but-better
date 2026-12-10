use super::*;
use crate::popover::volume::devices::RowKind;
use dbb_win::audio::mic::MicUser;
use dbb_win::audio::{DeviceKind, SwitchStatus};
use dbb_win::text::TextStyle;
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<MicState> = RefCell::new(MicState::default());
    static PREFS: RefCell<Prefs> = RefCell::new(Prefs::default());
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn device(name: &str, kind: DeviceKind, is_default: bool) -> Device {
    Device {
        id: format!("id-{name}"),
        name: name.to_string(),
        desc: name.to_string(),
        kind,
        is_default,
        ..Device::default()
    }
}

/// The service's state: the devices as `(name, kind, default)`, switching possible, nobody capturing.
fn system(volume: f32, muted: bool, devices: &[(&str, DeviceKind, bool)]) {
    SYSTEM.with(|s| {
        *s.borrow_mut() = MicState {
            available: true,
            muted,
            volume,
            devices: devices.iter().map(|(n, k, d)| device(n, *k, *d)).collect(),
            users: Vec::new(),
            can_switch: true,
            switch: SwitchStatus::Idle,
        }
    });
    PREFS.with(|p| *p.borrow_mut() = Prefs::default());
    LOG.with(|l| l.borrow_mut().clear());
}

fn edit_system(f: impl FnOnce(&mut MicState)) {
    SYSTEM.with(|s| f(&mut s.borrow_mut()));
}

/// An app on the headset: `ignored` apps come last (the service sorts them so).
fn user(group: &str, ignored: bool) -> MicUser {
    MicUser {
        device_id: "id-Headset".into(),
        group: group.into(),
        pid: 7,
        image: Some(format!(r"c:\apps\{group}.exe")),
        aumid: None,
        ignored,
    }
}

fn users(list: Vec<MicUser>) {
    edit_system(|s| s.users = list);
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn log(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}

fn read() -> MicState {
    SYSTEM.with(|s| s.borrow().clone())
}

fn hooks() -> Hooks {
    Hooks {
        read,
        set_volume: |v| log(format!("volume {v:.2}")),
        set_muted: |m| log(format!("muted {m}")),
        set_default: |id| log(format!("default {id}")),
        want_level: |w| log(format!("level {w}")),
        open_sound: || log("sound".into()),
        open_privacy: || log("privacy".into()),
        prefs: || PREFS.with(|p| p.borrow().clone()),
        save_hidden: |id, hide| log(format!("{} {id}", if hide { "hide" } else { "show" })),
        save_ignore: |image, ignore| {
            log(format!(
                "{} {image}",
                if ignore { "ignore" } else { "restore" }
            ))
        },
        name_of: |u| format!("App {}", u.group),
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

fn anchor() -> Anchor {
    Anchor::Below(Rect {
        left: 1700,
        top: 5,
        right: 1730,
        bottom: 32,
    })
}

/// A popover on the current state.
fn open_at(work: Rect, dpi: u32) -> Microphone {
    Microphone::with(anchor(), work, dpi, hooks(), fixed_measure)
}

fn open() -> Microphone {
    open_at(work(), 96)
}

const DEFAULTS: [(&str, DeviceKind, bool); 3] = [
    ("Headset", DeviceKind::Headset, true),
    ("Webcam", DeviceKind::Microphone, false),
    ("Broadcast", DeviceKind::Virtual, false),
];

/// The usual popover: three inputs (the headset is the default), Discord and OBS capturing.
fn popover(volume: f32, muted: bool) -> Microphone {
    system(volume, muted, &DEFAULTS);
    users(vec![user("discord", false), user("obs", false)]);
    open()
}

/// Glass pixels of a box's middle, as screen pixels.
fn screen(m: &Microphone, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (m.glass.left + x as i32, m.glass.top + y as i32)
}

/// The middle of a target, as screen pixels.
fn at(m: &Microphone, t: Target) -> (i32, i32) {
    let r = match t {
        Target::ListButton(i) => m.layout.list[i].button,
        Target::UserButton(i) => m.layout.users[i].button,
        other => m.layout.rect(other),
    };
    screen(m, r)
}

fn at_track(m: &Microphone, percent: i32) -> (i32, i32) {
    let t = m.layout.track;
    (m.glass.left + t.x + t.w * percent / 100, m.glass.top + t.y)
}

fn press(m: &mut Microphone, x: i32, y: i32) -> Reply {
    m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    })
}

fn release(m: &mut Microphone, x: i32, y: i32) -> Reply {
    m.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

fn click(m: &mut Microphone, t: Target) -> Reply {
    let (x, y) = at(m, t);
    press(m, x, y);
    release(m, x, y)
}

fn hover(m: &mut Microphone, t: Target) {
    let (x, y) = at(m, t);
    m.event(Event::MouseMove { x, y });
}

fn tab_to(m: &mut Microphone, t: Target) {
    for _ in 0..40 {
        if m.focus == Some(t) {
            return;
        }
        m.event(Event::Key(VK_TAB));
    }
    panic!("{t:?} is not on the ring {:?}", m.layout.ring());
}

fn listed_ids(m: &Microphone) -> Vec<String> {
    m.view
        .list
        .iter()
        .filter_map(|r| r.entry.as_ref().map(|e| e.id.clone()))
        .collect()
}

fn user_groups(m: &Microphone) -> Vec<String> {
    m.view.users.iter().map(|u| u.group.clone()).collect()
}

mod keys;
mod layout;
mod pointer;
mod reread;
mod rows;
