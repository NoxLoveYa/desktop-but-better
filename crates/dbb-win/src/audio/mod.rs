//! Core Audio for the top bar's volume item (`docs/visual-design.md` 4): the default output device's volume and mute,
//! the list of output devices, and the calls that change volume, mute and the default device. Documented APIs
//! (`IMMDeviceEnumerator`, `IAudioEndpointVolume`), except the switch of the default device, which has no documented
//! call: it goes through the undocumented `IPolicyConfig` (`policy`), probed once, with an effect check and a kill
//! switch (`docs/audio-items.md` 4). Without that interface the device list is read-only (`State::can_switch`).
//!
//! # No polling
//!
//! One worker thread (MTA) owns every COM object and blocks on a channel. Two kinds of callback wake it, both on COM
//! threads that only send a job: `IMMNotificationClient` (default device changed, device added, removed or changed
//! state) and `IAudioEndpointVolumeCallback` (volume or mute of the default device changed, also by hardware keys and by
//! other programs). The worker reads the new state, keeps it for [`state`] and calls the `notify` function given to
//! [`start`] (the shell posts a message to its window there) when the state differs from the last one it published.
//! Nothing runs while the volume does not change.
//!
//! [`set_volume`] and [`set_muted`] update the shared state at once (so a wheel that turns twice before the system
//! answers adds up) and ask the worker to apply it. Until the worker has applied every such job (`Shared::pending`),
//! what it reads from the system must not overwrite the volume and mute the UI set: the read can be older than the
//! set. Jobs that set the volume and are queued together are applied as one (the last value). Our own calls carry
//! [`EVENT_CONTEXT`], so the echo of them is not taken as a change from outside.
//!
//! [`stop`] does not wait for the worker: each worker has a generation and publishes only while it is the current one,
//! so a slow old worker cannot write into the state of a newer one. A worker that could not start (no Core Audio) is
//! started again by the next [`start`].
//!
//! # Switching the default device
//!
//! [`set_default`] asks the worker to make a device the default output (`Job::SetDefault`). The worker re-reads the
//! enumeration, calls `IPolicyConfig::SetDefaultEndpoint` for the roles of `roles::roles_to_set`, and waits for the
//! change event with a timeout that exists only while the switch is pending (`switch::Tracker`). The outcome is
//! [`State::switch`]; two failures turn [`State::can_switch`] off for the run.
//!
//! # The audio service
//!
//! The worker holds a `service::Watch`: when `Audiosrv` stops or runs again it gets `Job::Rebuild`, drops all its Core
//! Audio objects (publishing "not available") and builds them again.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard};

use windows::{
    core::{implement, Result, GUID, PCWSTR},
    Win32::Foundation::PROPERTYKEY,
    Win32::Media::Audio::{
        eCommunications, eConsole, eRender, EDataFlow, ERole,
        Endpoints::{IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl},
        IMMNotificationClient, IMMNotificationClient_Impl, AUDIO_VOLUME_NOTIFICATION_DATA,
        DEVICE_STATE,
    },
};

pub mod app;
mod device;
mod lazy;
pub mod mic;
pub mod mixer;
mod policy;
mod process;
mod roles;
mod service;
mod switch;
mod worker;

pub use device::{kind_of, label_of, DeviceFlow, DeviceKind};
pub use roles::{roles_to_set, Roles};

use worker::worker;

/// One output (render) device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    /// The endpoint id string (stable per device).
    pub id: String,
    /// The friendly name ("Speakers (Realtek Audio)").
    pub name: String,
    /// `PKEY_Device_DeviceDesc` ("Headphones", "LG ULTRAGEAR"); the user can rename it. The main text of a row.
    pub desc: String,
    /// `PKEY_DeviceInterface_FriendlyName` ("Arctis Nova 7", "Realtek(R) Audio"): the dimmed text of a row.
    pub adapter: Option<String>,
    pub kind: DeviceKind,
    /// The default output device (the one [`State::volume`] belongs to): the console role.
    pub is_default: bool,
    /// The default communications device.
    pub is_comms: bool,
}

/// How a switch of the default device stands (`set_default`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SwitchStatus {
    #[default]
    Idle,
    /// `SetDefaultEndpoint` was called for this device; the change event has not come yet.
    Pending { id: String },
    /// The switch to this device failed (`hr`: the error, or the timeout's) and the default did not move.
    Failed { id: String, hr: i32 },
}

/// What the top bar and the popover show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// There is a default output device to control. `false`: no audio hardware, or the service is not running.
    pub available: bool,
    /// Master volume of the default device, 0.0 to 1.0.
    pub volume: f32,
    pub muted: bool,
    /// The active output devices, in the system's order.
    pub devices: Vec<Device>,
    /// The default device can be switched: `IPolicyConfig` is there, the kill switch is on, and fewer than two
    /// switches failed in this run.
    pub can_switch: bool,
    pub switch: SwitchStatus,
}

impl State {
    /// The volume in whole percent.
    pub fn percent(&self) -> u32 {
        (self.volume.clamp(0.0, 1.0) * 100.0).round() as u32
    }
}

enum Job {
    /// Read the state again; `devices`: and the device list (and follow the default device).
    Refresh {
        devices: bool,
    },
    /// An endpoint (of either flow) was added, removed or changed state: read the device list again when it is an
    /// output one.
    DeviceEvent(String),
    /// The system reported this volume and mute for the default device (a change by hardware keys or another program).
    Level {
        volume: f32,
        muted: bool,
    },
    SetVolume(f32),
    SetMuted(bool),
    /// Make this device the default output ([`set_default`]).
    SetDefault {
        id: String,
    },
    /// The kill switch changed ([`set_switch_enabled`]).
    Switching(bool),
    /// The console default changed (`None`: there is none now): the pending switch is done when it is to this device.
    DefaultChanged(Option<String>),
    /// The pending switch has waited long enough (the worker's own timeout).
    Expire,
    /// The audio service stopped or runs again: drop every Core Audio object and build them again.
    Rebuild,
    Stop,
}

struct Service {
    jobs: Sender<Job>,
    /// The worker sends one `()` when it is done (its COM objects released); a disconnected channel means the same.
    done: Receiver<()>,
}

/// The id of our own volume and mute changes: `OnNotify` events with it are the echo of what we set.
const EVENT_CONTEXT: GUID = GUID::from_u128(0x6f1c_9a52_3b7e_4d0a_8c25_d0b5_e7a1_4c93);

/// The state the UI sees, and how many set jobs the worker has not applied yet.
#[derive(Default)]
struct Shared {
    state: State,
    /// [`set_volume`] and [`set_muted`] jobs sent and not yet applied by the worker. While it is above 0 the volume
    /// and mute in `state` are the UI's: a read of the system may be older than them.
    pending: u32,
}

impl Shared {
    /// What the worker read. Volume and mute stay as they are while a set job is pending; the rest is the system's.
    /// `true` when `state` changed.
    fn publish(&mut self, read: State) -> bool {
        let mut next = read;
        if self.pending > 0 {
            next.volume = self.state.volume;
            next.muted = self.state.muted;
        }
        let changed = next != self.state;
        self.state = next;
        changed
    }

    fn volume_set(&mut self, volume: f32) {
        self.pending += 1;
        self.state.volume = volume;
        if volume > 0.0 {
            self.state.muted = false;
        }
    }

    fn muted_set(&mut self, muted: bool) {
        self.pending += 1;
        self.state.muted = muted;
    }

    /// The worker applied `n` set jobs.
    fn applied(&mut self, n: u32) {
        self.pending = self.pending.saturating_sub(n);
    }
}

/// Lock order: `SERVICE`, then `STATE`.
static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static STATE: Mutex<Shared> = Mutex::new(Shared {
    state: State {
        available: false,
        volume: 0.0,
        muted: false,
        devices: Vec::new(),
        can_switch: false,
        switch: SwitchStatus::Idle,
    },
    pending: 0,
});
/// `top_bar.volume_switch`: the next worker probes `IPolicyConfig` only while it is on ([`set_switch_enabled`]).
static SWITCH_ENABLED: AtomicBool = AtomicBool::new(true);
/// Which worker is the current one: [`start`] and [`stop`] move it on; a worker publishes only while its own is current.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state as the worker last read it (with the changes of [`set_volume`] and [`set_muted`] applied).
pub fn state() -> State {
    lock(&STATE).state.clone()
}

/// Starts the worker (nothing happens when it runs already; one that ended, because Core Audio was not there, is
/// started again). `notify` is called from the worker thread each time [`state`] changed: keep it short (a posted
/// message).
pub fn start(notify: impl Fn() + Send + 'static) -> std::result::Result<(), String> {
    let mut service = lock(&SERVICE);
    if let Some(s) = service.as_ref() {
        if matches!(s.done.try_recv(), Err(TryRecvError::Empty)) {
            return Ok(());
        }
        // The worker is gone (or about to be): make sure of it, then replace it.
        let _ = s.jobs.send(Job::Stop);
        *service = None;
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    *lock(&STATE) = Shared::default();
    let (jobs, queue) = channel();
    let (finished, done) = channel();
    let events = jobs.clone();
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            worker(queue, events, generation, Box::new(notify));
            let _ = finished.send(());
        })
        .map_err(|e| format!("audio worker: {e}"))?;
    *service = Some(Service { jobs, done });
    Ok(())
}

/// Stops the worker and forgets the state. Does not wait: the worker releases its COM objects on its own, and what it
/// does after this call is not published (its generation is over). Harmless when it does not run.
pub fn stop() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let service = lock(&SERVICE).take();
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
    }
    *lock(&STATE) = Shared::default();
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

/// Sends a set job and, when the worker took it, counts it as pending and applies `change` to the shared state, both
/// before the worker can see either.
fn submit(job: Job, change: impl FnOnce(&mut Shared)) {
    let service = lock(&SERVICE);
    let Some(s) = service.as_ref() else { return };
    let mut shared = lock(&STATE);
    if s.jobs.send(job).is_ok() {
        change(&mut shared);
    }
}

/// Sets the master volume of the default output device (0.0 to 1.0). Raising it above 0 also unmutes, as the Windows
/// volume control does. No effect while the worker does not run.
pub fn set_volume(volume: f32) {
    if !volume.is_finite() {
        return;
    }
    let volume = volume.clamp(0.0, 1.0);
    submit(Job::SetVolume(volume), |s| s.volume_set(volume));
}

/// Mutes or unmutes the default output device. No effect while the worker does not run.
pub fn set_muted(muted: bool) {
    submit(Job::SetMuted(muted), |s| s.muted_set(muted));
}

/// Makes the output device `id` (an id from [`State::devices`]) the default. Console and multimedia move; communications
/// moves only when it was on the same device as console before (`roles_to_set`). The outcome shows in [`State::switch`].
/// No effect while the worker does not run or [`State::can_switch`] is false.
pub fn set_default(id: &str) {
    submit(Job::SetDefault { id: id.to_string() }, |_| {});
}

/// The kill switch `top_bar.volume_switch`. Off: the worker drops the `IPolicyConfig` object and `State::can_switch` is
/// false. On: it probes the interface again (and forgets earlier failures). Also read by the next [`start`], so call it
/// before it with the setting's value.
pub fn set_switch_enabled(enabled: bool) {
    SWITCH_ENABLED.store(enabled, Ordering::SeqCst);
    submit(Job::Switching(enabled), |_| {});
}

// --- the worker ---------------------------------------------------------------------------------------------------

/// The device events: each asks the worker for a new read. An id carries no flow, so a capture device event also comes
/// here: it is sent on as [`Job::DeviceEvent`] and the worker (not this callback: no COM call from inside one) looks the
/// endpoint up and ignores the other flow's.
#[implement(IMMNotificationClient)]
struct DeviceEvents {
    jobs: Sender<Job>,
}

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh { devices: true });
        Ok(())
    }

    /// An endpoint was added, removed or changed state. An id that cannot be read is taken as ours.
    fn device(&self, id: &PCWSTR) -> Result<()> {
        // SAFETY: Core Audio passes a NUL-terminated string.
        match unsafe { id.to_string().ok() } {
            Some(id) => {
                let _ = self.jobs.send(Job::DeviceEvent(id));
                Ok(())
            }
            None => self.changed(),
        }
    }
}

impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.device(id)
    }
    fn OnDeviceAdded(&self, id: &PCWSTR) -> Result<()> {
        self.device(id)
    }
    fn OnDeviceRemoved(&self, id: &PCWSTR) -> Result<()> {
        self.device(id)
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, id: &PCWSTR) -> Result<()> {
        // The bars follow the console role; the same change comes again for the multimedia and communications roles.
        // Only the communications role changes a flag of the list (`Device::is_comms`) besides.
        if flow != eRender {
            return Ok(());
        }
        if role == eConsole {
            // SAFETY: Core Audio passes a NUL-terminated string, or null when no device is the default now.
            let id = (!id.is_null())
                .then(|| unsafe { id.to_string().ok() })
                .flatten();
            let _ = self.jobs.send(Job::DefaultChanged(id));
        } else if role == eCommunications {
            self.changed()?;
        }
        Ok(())
    }
    // Property changes (a rename, the format) are frequent and change neither the volume nor the list.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// The volume and mute events of the default device.
#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents {
    jobs: Sender<Job>,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Core Audio passes a valid notification for the duration of the call; a null pointer is not used.
        let job = match unsafe { data.as_ref() } {
            // The echo of our own change: the worker reads after applying it anyway.
            Some(d) if d.guidEventContext == EVENT_CONTEXT => return Ok(()),
            Some(d) => Job::Level {
                volume: d.fMasterVolume,
                muted: d.bMuted.as_bool(),
            },
            None => Job::Refresh { devices: false },
        };
        let _ = self.jobs.send(job);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
