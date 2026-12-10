use super::*;
use dbb_win::audio::mixer::{MixerState, Row};
use dbb_win::audio::{Device, DeviceKind, SwitchStatus};
use dbb_win::text::TextStyle;
use std::cell::RefCell;

thread_local! {
    static SYSTEM: RefCell<State> = RefCell::new(State::default());
    static MIXER: RefCell<MixerState> = RefCell::new(MixerState::default());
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

/// The system's state: the devices as `(name, kind, default)`, switching possible.
fn system(volume: f32, muted: bool, devices: &[(&str, DeviceKind, bool)]) {
    SYSTEM.with(|s| {
        *s.borrow_mut() = State {
            available: true,
            volume,
            muted,
            devices: devices.iter().map(|(n, k, d)| device(n, *k, *d)).collect(),
            can_switch: true,
            switch: SwitchStatus::Idle,
        }
    });
    MIXER.with(|m| *m.borrow_mut() = MixerState::default());
    PREFS.with(|p| *p.borrow_mut() = Prefs::default());
    LOG.with(|l| l.borrow_mut().clear());
}

fn edit_system(f: impl FnOnce(&mut State)) {
    SYSTEM.with(|s| f(&mut s.borrow_mut()));
}

fn row(group: &str, on: &str, volume: f32, active: bool) -> Row {
    Row {
        key: RowKey {
            device_id: format!("id-{on}"),
            group: group.to_string(),
        },
        pid: 7,
        image: Some(format!(r"c:\apps\{group}.exe")),
        aumid: None,
        display_name: None,
        system: group == "system",
        active,
        volume,
        muted: false,
    }
}

fn mixer(rows: Vec<Row>) {
    MIXER.with(|m| *m.borrow_mut() = MixerState { rows });
}

fn key(group: &str, on: &str) -> RowKey {
    row(group, on, 0.0, false).key
}

fn calls() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn log(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}

fn read() -> State {
    SYSTEM.with(|s| s.borrow().clone())
}

fn hooks() -> Hooks {
    Hooks {
        read,
        set_volume: |v| log(format!("volume {v:.2}")),
        set_muted: |m| log(format!("muted {m}")),
        set_default: |id| log(format!("default {id}")),
        open_settings: || log("settings".into()),
        open_mixer: || log("mixer".into()),
        mixer_start: || log("mixer start".into()),
        mixer_stop: || log("mixer stop".into()),
        mixer_read: || MIXER.with(|m| m.borrow().clone()),
        set_app_volume: |k, v| log(format!("app {}@{} volume {v:.2}", k.group, k.device_id)),
        set_app_muted: |k, m| log(format!("app {}@{} muted {m}", k.group, k.device_id)),
        prefs: || PREFS.with(|p| p.borrow().clone()),
        save_hidden: |id, hide| log(format!("{} {id}", if hide { "hide" } else { "show" })),
        indirect: |s| Some(format!("resolved {s}")),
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

/// A popover on the current system and mixer.
fn open_at(work: Rect, dpi: u32) -> Volume {
    Volume::with(anchor(), work, dpi, hooks(), fixed_measure)
}

fn open() -> Volume {
    open_at(work(), 96)
}

const DEFAULTS: [(&str, DeviceKind, bool); 3] = [
    ("Speakers", DeviceKind::Speakers, true),
    ("Headset", DeviceKind::Headset, false),
    ("Monitor", DeviceKind::Display, false),
];

/// The usual popover: three outputs (the speakers are the default), Spotify and the system sounds on the speakers,
/// Discord on the headset.
fn popover(volume: f32, muted: bool) -> Volume {
    system(volume, muted, &DEFAULTS);
    usual_mixer();
    open()
}

fn usual_mixer() {
    mixer(vec![
        row("spotify", "Speakers", 0.7, true),
        row("discord", "Headset", 0.9, true),
        row("system", "Speakers", 0.4, false),
    ]);
}

/// Glass pixels of a box's middle, as screen pixels.
fn screen(v: &Volume, r: IRect) -> (i32, i32) {
    let [x, y] = r.centre();
    (v.glass.left + x as i32, v.glass.top + y as i32)
}

/// The middle of a target, as screen pixels.
fn at(v: &Volume, t: Target) -> (i32, i32) {
    let r = match t {
        Target::ListButton(i) => v.layout.list[i].button,
        Target::AppMute(i) => v.layout.apps[i].plate,
        other => v.layout.rect(other),
    };
    screen(v, r)
}

fn at_track(v: &Volume, percent: i32) -> (i32, i32) {
    let t = v.layout.track;
    (v.glass.left + t.x + t.w * percent / 100, v.glass.top + t.y)
}

fn at_app_track(v: &Volume, i: usize, percent: i32) -> (i32, i32) {
    let t = v.layout.apps[i].track;
    (v.glass.left + t.x + t.w * percent / 100, v.glass.top + t.y)
}

fn press(v: &mut Volume, x: i32, y: i32) -> Reply {
    v.event(Event::MouseDown {
        x,
        y,
        primary: true,
    })
}

fn release(v: &mut Volume, x: i32, y: i32) -> Reply {
    v.event(Event::MouseUp {
        x,
        y,
        primary: true,
    })
}

fn click(v: &mut Volume, t: Target) -> Reply {
    let (x, y) = at(v, t);
    press(v, x, y);
    release(v, x, y)
}

fn hover(v: &mut Volume, t: Target) {
    let (x, y) = at(v, t);
    v.event(Event::MouseMove { x, y });
}

fn tab_to(v: &mut Volume, t: Target) {
    for _ in 0..40 {
        if v.focus == Some(t) {
            return;
        }
        v.event(Event::Key(VK_TAB));
    }
    panic!("{t:?} is not on the ring {:?}", v.layout.ring());
}

fn listed_ids(v: &Volume) -> Vec<String> {
    v.view
        .list
        .iter()
        .filter_map(|r| r.entry.as_ref().map(|e| e.id.clone()))
        .collect()
}

fn app_names(v: &Volume) -> Vec<String> {
    v.view
        .apps
        .iter()
        .flatten()
        .map(|r| r.name.clone())
        .collect()
}

fn app_row(v: &Volume, group: &str) -> usize {
    v.view
        .apps
        .iter()
        .flatten()
        .position(|r| r.key.group == group)
        .unwrap()
}

mod app_input;
mod apps;
mod devices;
mod keys;
mod layout;
mod pointer;
mod reread;
mod switch;
