//! The pure part of the WMI brightness: the nearest `Level[]` entry, the pairing of an instance with a display, the
//! WMI object path and the state a panel row reads (with the echo filter). No COM here, so every rule is unit tested.

use std::collections::VecDeque;

use super::super::{Brightness, Display};

/// A write failed this many times in a row: the row shows "No answer" (`docs/display-item.md` 9).
pub(super) const MAX_WRITE_FAILURES: u8 = 3;

/// How many sent values wait for their echo at most (a drag sends a few in a row).
const MAX_PENDING_ECHOES: usize = 8;

/// The entry of `levels` nearest to `percent` (`WmiSetBrightness` accepts only those); the lower one on a tie. `percent`
/// itself (clamped to 100) when the list is empty.
pub(super) fn nearest_level(levels: &[u8], percent: u8) -> u8 {
    let percent = percent.min(100);
    levels
        .iter()
        .copied()
        .min_by_key(|&l| (l.abs_diff(percent), l))
        .unwrap_or(percent)
}

/// A WMI `InstanceName` (`DISPLAY\BOE0812\4&2a1b&0&UID8388688_0`) and a `monitorDevicePath`
/// (`\\?\DISPLAY#BOE0812#4&2a1b&0&UID8388688#{e6f07b5f-...}`) name the same monitor: same parts, `\` for `#`, without
/// the `_0` suffix, case-insensitive.
pub(super) fn instance_matches(instance: &str, device_path: &str) -> bool {
    let instance = instance.to_ascii_lowercase().replace('\\', "#");
    let instance = strip_instance_suffix(&instance);
    let path = device_path.to_ascii_lowercase();
    let path = path.strip_prefix("\\\\?\\").unwrap_or(&path);
    let path = match path.rfind("#{") {
        Some(at) if path.ends_with('}') => &path[..at],
        _ => path,
    };
    !instance.is_empty() && instance == path
}

/// `..._0` → `...`: the instance's trailing `_<digits>`.
fn strip_instance_suffix(name: &str) -> &str {
    match name.rfind('_') {
        Some(at) if at + 1 < name.len() && name[at + 1..].bytes().all(|b| b.is_ascii_digit()) => {
            &name[..at]
        }
        _ => name,
    }
}

/// The pairs `(instance index, display index)`. One instance and one internal display pair without looking at names;
/// otherwise each instance takes the display whose device path matches (`docs/display-item.md` 4.1).
pub(super) fn pair(instances: &[&str], displays: &[Display]) -> Vec<(usize, usize)> {
    let mut internal = displays.iter().enumerate().filter(|(_, d)| d.internal);
    if let (&[_], Some((display, _)), None) = (instances, internal.next(), internal.next()) {
        return vec![(0, display)];
    }
    instances
        .iter()
        .enumerate()
        .filter_map(|(i, name)| {
            let display = displays
                .iter()
                .position(|d| instance_matches(name, &d.path))?;
            Some((i, display))
        })
        .collect()
}

/// The WMI object path of the method class for one instance: `WmiMonitorBrightnessMethods.InstanceName="..."`, with
/// `\` and `"` escaped.
pub(super) fn object_path(class: &str, instance: &str) -> String {
    let mut out = format!("{class}.InstanceName=\"");
    for c in instance.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// What the panel row reads, and the rules that change it. `percent` is what the panel is at (0 to 100).
#[derive(Debug)]
pub(super) struct State {
    pub(super) brightness: Brightness,
    levels: Vec<u8>,
    /// The values we sent that their event has not come back for, oldest first.
    pending: VecDeque<u8>,
    failures: u8,
}

impl State {
    pub(super) fn new(cached: Option<u8>) -> Self {
        Self {
            brightness: Brightness::Checking { cached },
            levels: Vec::new(),
            pending: VecDeque::new(),
            failures: 0,
        }
    }

    /// A read answered.
    pub(super) fn read_done(&mut self, current: u8, levels: Vec<u8>) {
        self.levels = levels;
        self.brightness = Brightness::Level {
            percent: current.min(100),
        };
    }

    /// The value to send for the wanted percent.
    pub(super) fn snap(&self, percent: u8) -> u8 {
        nearest_level(&self.levels, percent)
    }

    /// A write of `value` succeeded: its event will follow.
    pub(super) fn sent(&mut self, value: u8) {
        self.sent_superseded(value);
        if self.brightness != Brightness::NotResponding {
            self.brightness = Brightness::Level { percent: value };
        }
    }

    /// A write of `value` succeeded while a newer value waits to be sent: its echo is expected, but the row does not
    /// show it (the newer value is the one the user sees).
    pub(super) fn sent_superseded(&mut self, value: u8) {
        if self.pending.len() == MAX_PENDING_ECHOES {
            self.pending.pop_front();
        }
        self.pending.push_back(value);
        self.failures = 0;
    }

    /// A write failed; `true` once it failed too often (the row turns to `NotResponding`).
    pub(super) fn write_failed(&mut self) -> bool {
        self.failures = self.failures.saturating_add(1);
        if self.failures >= MAX_WRITE_FAILURES {
            self.brightness = Brightness::NotResponding;
        }
        self.brightness == Brightness::NotResponding
    }

    /// A brightness event arrived; `true` when the row changed (the UI should look). The event of a value we sent is
    /// our own echo: it, and every older sent value (an echo that never came), is dropped. Any other event is a
    /// change from elsewhere and forgets what waited.
    pub(super) fn event(&mut self, value: u8) -> bool {
        if let Some(at) = self.pending.iter().position(|&p| p == value) {
            self.pending.drain(..=at);
            return false;
        }
        self.pending.clear();
        let new = Brightness::Level {
            percent: value.min(100),
        };
        if self.brightness == new || self.brightness == Brightness::NotResponding {
            return false;
        }
        self.brightness = new;
        true
    }
}
