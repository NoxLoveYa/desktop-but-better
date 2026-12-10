//! The state of a default-device switch (`docs/audio-items.md` 4.2): pending until `OnDefaultDeviceChanged` names the
//! device, failed on an error or after [`TIMEOUT`], and the switch given up for the run after two failures. Pure: the
//! worker feeds it events and the time. One tracker per worker; the render and the capture flow each have their own.

use std::time::{Duration, Instant};

use super::SwitchStatus;

/// How long the worker waits for the change event after `SetDefaultEndpoint` returned.
pub(super) const TIMEOUT: Duration = Duration::from_millis(1500);
/// `HRESULT_FROM_WIN32(ERROR_TIMEOUT)`: no change event came.
pub(super) const HR_TIMEOUT: i32 = 0x8007_05B4_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`: the device is not in the fresh enumeration (gone since the click).
pub(super) const HR_GONE: i32 = 0x8007_0490_u32 as i32;
/// `E_NOINTERFACE`: Windows has no `IPolicyConfig` (found out at the first switch).
pub(super) const HR_NO_POLICY: i32 = 0x8000_4002_u32 as i32;
/// Failures in one run after which switching is given up.
const MAX_FAILURES: u32 = 2;

pub(super) struct Tracker {
    status: SwitchStatus,
    failures: u32,
    can_switch: bool,
    deadline: Option<Instant>,
}

impl Tracker {
    pub(super) fn new(can_switch: bool) -> Self {
        Self {
            status: SwitchStatus::Idle,
            failures: 0,
            can_switch,
            deadline: None,
        }
    }

    pub(super) fn status(&self) -> &SwitchStatus {
        &self.status
    }

    pub(super) fn can_switch(&self) -> bool {
        self.can_switch
    }

    /// `SetDefaultEndpoint` returned `S_OK` for `id` at `now`: wait for the event.
    pub(super) fn begin(&mut self, id: &str, now: Instant) {
        self.status = SwitchStatus::Pending { id: id.to_string() };
        self.deadline = Some(now + TIMEOUT);
    }

    /// The switch to `id` failed with `hr`. The second failure of the run turns switching off; the result is `true`
    /// then (once), so the caller logs it.
    pub(super) fn fail(&mut self, id: &str, hr: i32) -> bool {
        self.status = SwitchStatus::Failed {
            id: id.to_string(),
            hr,
        };
        self.deadline = None;
        self.failures += 1;
        let off = self.can_switch && self.failures >= MAX_FAILURES;
        if off {
            self.can_switch = false;
        }
        off
    }

    /// The console default is `id` now. The pending switch to `id` is done; one to another device stays pending (the
    /// events of the other roles, or of an earlier switch). A shown failure goes: the system moved on. `true` when the
    /// status changed.
    pub(super) fn default_changed(&mut self, id: &str) -> bool {
        match &self.status {
            SwitchStatus::Pending { id: pending } if pending == id => {}
            SwitchStatus::Failed { .. } => {}
            _ => return false,
        }
        self.status = SwitchStatus::Idle;
        self.deadline = None;
        true
    }

    /// How long to wait for a message while a switch is pending (`None`: no timer, block on the channel).
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// The pending switch ran out of time at `now`: it failed with [`HR_TIMEOUT`]. `Some(turned_off)` when it did.
    pub(super) fn expire(&mut self, now: Instant) -> Option<bool> {
        let (SwitchStatus::Pending { id }, Some(deadline)) = (&self.status, self.deadline) else {
            return None;
        };
        if now < deadline {
            return None;
        }
        let id = id.clone();
        Some(self.fail(&id, HR_TIMEOUT))
    }
}

#[cfg(test)]
mod tests;
