//! What the worker knows: the paired devices as the watcher reported them, the batteries, the connect attempts and the
//! radio. All pure: the worker's loop feeds it and publishes [`Model::view`].

use std::time::{Duration, Instant};

use super::state::{clean_name, is_le, kind_of, order, Access, Device, Link, RadioState, State};

/// The time limits of the connect attempts and of the rebinding.
#[derive(Clone, Copy, Debug)]
pub(super) struct Timing {
    /// How long a connect or disconnect may take before the row says it failed.
    pub connect: Duration,
    /// How long the failure stays on the row.
    pub failed: Duration,
    /// The least time between two binds of the radio and its watchers.
    pub rebind_gap: Duration,
}

impl Timing {
    pub(super) const DEFAULT: Self = Self {
        connect: Duration::from_secs(10),
        failed: Duration::from_secs(4),
        rebind_gap: Duration::from_secs(5),
    };
}

/// What a watcher event says about a device: an `Added` carries every field, an `Updated` only those that changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Info {
    pub id: String,
    pub name: Option<String>,
    pub connected: Option<bool>,
    /// The container id as text (lower case, in braces).
    pub container: Option<String>,
    pub major: Option<u32>,
    pub minor: Option<u32>,
    pub appearance: Option<u32>,
}

/// What the worker needs to know about a device to read its battery, find its audio endpoints or connect it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Probe {
    pub id: String,
    pub container: Option<String>,
    pub le: bool,
    pub connected: bool,
}

/// What reading a device's details found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Detail {
    pub id: String,
    pub audio: bool,
    /// The cached GATT battery level (connected LE devices only).
    pub gatt: Option<u8>,
}

struct Entry {
    id: String,
    name: String,
    connected: bool,
    container: Option<String>,
    major: Option<u32>,
    minor: Option<u32>,
    appearance: Option<u32>,
    /// From the device property of the headset's hands-free node.
    battery_prop: Option<u8>,
    battery_gatt: Option<u8>,
    audio: bool,
}

impl Entry {
    fn new(id: String) -> Self {
        Self {
            id,
            name: String::new(),
            connected: false,
            container: None,
            major: None,
            minor: None,
            appearance: None,
            battery_prop: None,
            battery_gatt: None,
            audio: false,
        }
    }

    /// Takes over what `info` says (the fields it lacks stay).
    fn merge(&mut self, info: Info) {
        if let Some(name) = info.name {
            self.name = clean_name(&name);
        }
        self.connected = info.connected.unwrap_or(self.connected);
        self.container = info.container.or(self.container.take());
        self.major = info.major.or(self.major);
        self.minor = info.minor.or(self.minor);
        self.appearance = info.appearance.or(self.appearance);
    }

    fn probe(&self) -> Probe {
        Probe {
            id: self.id.clone(),
            container: self.container.clone(),
            le: is_le(&self.id),
            connected: self.connected,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Asked, waiting for the connection to flip.
    Asked,
    /// Refused, or no change before the deadline.
    Failed,
}

struct Attempt {
    id: String,
    /// The connection state asked for.
    want: bool,
    phase: Phase,
    until: Instant,
}

#[derive(Default)]
pub(super) struct Model {
    pub(super) available: bool,
    pub(super) radio: RadioState,
    pub(super) access: Access,
    /// The popover is open.
    pub(super) detailed: bool,
    set_failed: u32,
    entries: Vec<Entry>,
    attempts: Vec<Attempt>,
}

impl Model {
    /// The radio's state. Anything but on empties the list: the watcher stops, and every device counts as not
    /// connected.
    pub(super) fn set_radio(&mut self, radio: RadioState) {
        self.radio = radio;
        if radio != RadioState::On {
            self.entries.clear();
            self.attempts.clear();
        }
    }

    /// No adapter: everything goes.
    pub(super) fn set_missing(&mut self) {
        self.available = false;
        self.access = Access::Unknown;
        self.set_radio(RadioState::Unknown);
    }

    pub(super) fn failed_switch(&mut self) {
        self.set_failed = self.set_failed.wrapping_add(1);
    }

    /// The watcher starts again: it reports every device anew.
    pub(super) fn forget_devices(&mut self) {
        self.entries.clear();
        self.attempts.clear();
    }

    // --- watcher events: ignored while the radio is not on (late events of a watcher that was stopped) -------------

    pub(super) fn added(&mut self, info: Info) {
        if self.radio != RadioState::On {
            return;
        }
        let id = info.id.clone();
        match self.entries.iter_mut().find(|e| e.id == id) {
            Some(entry) => entry.merge(info),
            None => {
                let mut entry = Entry::new(id);
                entry.merge(info);
                self.entries.push(entry);
            }
        }
    }

    /// An update of a device that is not known is dropped: only `Added` makes a device.
    pub(super) fn updated(&mut self, info: Info) {
        if self.radio != RadioState::On {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == info.id) {
            entry.merge(info);
        }
    }

    pub(super) fn removed(&mut self, id: &str) {
        self.entries.retain(|e| e.id != id);
        self.attempts.retain(|a| a.id != id);
    }

    // --- the popover ---------------------------------------------------------------------------------------------

    /// The popover closed: what only it needs is dropped.
    pub(super) fn close(&mut self) {
        self.detailed = false;
        self.attempts.clear();
        for entry in &mut self.entries {
            entry.battery_prop = None;
            entry.battery_gatt = None;
            entry.audio = false;
        }
    }

    /// The devices whose details are read, as a key: the list changes when a device comes, goes or flips its
    /// connection.
    pub(super) fn probes(&self) -> Vec<Probe> {
        self.entries.iter().map(Entry::probe).collect()
    }

    pub(super) fn set_details(&mut self, details: Vec<Detail>) {
        for entry in &mut self.entries {
            let detail = details.iter().find(|d| d.id == entry.id);
            entry.audio = detail.is_some_and(|d| d.audio);
            entry.battery_gatt = detail.and_then(|d| d.gatt);
        }
    }

    pub(super) fn set_battery(&mut self, id: &str, level: Option<u8>) {
        if !self.detailed {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.battery_prop = level;
        }
    }

    // --- connect and disconnect ----------------------------------------------------------------------------------

    /// The device to connect (`want`) or disconnect, when that is possible now: the popover is open, it has an audio
    /// endpoint, is in the other state and nothing is asked of it yet.
    pub(super) fn target(&self, id: &str, want: bool) -> Option<Probe> {
        if !self.detailed || self.attempts.iter().any(|a| a.id == id) {
            return None;
        }
        let entry = self.entries.iter().find(|e| e.id == id)?;
        (entry.audio && entry.connected != want).then(|| entry.probe())
    }

    /// The system took the request (`taken`) or refused it.
    pub(super) fn begin(
        &mut self,
        id: &str,
        want: bool,
        taken: bool,
        now: Instant,
        timing: Timing,
    ) {
        self.attempts.retain(|a| a.id != id);
        let (phase, span) = if taken {
            (Phase::Asked, timing.connect)
        } else {
            (Phase::Failed, timing.failed)
        };
        self.attempts.push(Attempt {
            id: id.to_string(),
            want,
            phase,
            until: now + span,
        });
    }

    /// Ends the attempts that came true (or whose device is gone), and moves those past their deadline on: asked
    /// becomes failed, failed becomes nothing.
    pub(super) fn settle(&mut self, now: Instant, timing: Timing) {
        let entries = &self.entries;
        self.attempts.retain_mut(|a| {
            let Some(entry) = entries.iter().find(|e| e.id == a.id) else {
                return false;
            };
            match a.phase {
                Phase::Asked if entry.connected == a.want => false,
                Phase::Asked if a.until <= now => {
                    a.phase = Phase::Failed;
                    a.until = now + timing.failed;
                    true
                }
                Phase::Asked => true,
                Phase::Failed => a.until > now,
            }
        });
    }

    /// When the next attempt needs a look (a deadline); `None` when none runs.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.attempts.iter().map(|a| a.until).min()
    }

    // --- the view ------------------------------------------------------------------------------------------------

    pub(super) fn view(&self) -> State {
        if !self.available {
            return State::default();
        }
        let detailed = self.detailed;
        let mut devices: Vec<Device> = self
            .entries
            .iter()
            .map(|e| Device {
                id: e.id.clone(),
                name: e.name.clone(),
                kind: kind_of(e.major, e.minor, e.appearance),
                connected: e.connected,
                battery: detailed
                    .then(|| e.battery_prop.or(e.battery_gatt))
                    .flatten(),
                audio: detailed && e.audio,
                link: self.link_of(&e.id),
            })
            .collect();
        order(&mut devices);
        State {
            available: true,
            radio: self.radio,
            access: self.access,
            detailed,
            set_failed: self.set_failed,
            devices,
        }
    }

    fn link_of(&self, id: &str) -> Link {
        match self.attempts.iter().find(|a| a.id == id) {
            Some(a) if a.phase == Phase::Failed => Link::Failed,
            Some(a) if a.want => Link::Connecting,
            Some(_) => Link::Disconnecting,
            None => Link::Idle,
        }
    }
}
