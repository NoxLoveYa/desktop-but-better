//! Core Audio for the top bar's volume item (`docs/visual-design.md` 4): the default output device's volume and mute,
//! the list of output devices, and the calls that change volume and mute. Documented APIs only (`IMMDeviceEnumerator`,
//! `IAudioEndpointVolume`); the default device cannot be switched from here (that needs the undocumented
//! `IPolicyConfig`), so the list is read-only.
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

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Mutex, MutexGuard};

use windows::{
    core::{implement, Result, GUID, PCWSTR},
    Win32::Foundation::PROPERTYKEY,
    Win32::Media::Audio::{
        eConsole, eRender, EDataFlow, ERole,
        Endpoints::{IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl},
        IMMNotificationClient, IMMNotificationClient_Impl, AUDIO_VOLUME_NOTIFICATION_DATA,
        DEVICE_STATE,
    },
};

pub mod app;
mod worker;

use worker::worker;

/// One output (render) device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The endpoint id string (stable per device).
    pub id: String,
    /// The friendly name ("Speakers (Realtek Audio)").
    pub name: String,
    /// The default output device (the one [`State::volume`] belongs to).
    pub is_default: bool,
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
    /// The system reported this volume and mute for the default device (a change by hardware keys or another program).
    Level {
        volume: f32,
        muted: bool,
    },
    SetVolume(f32),
    SetMuted(bool),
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
    },
    pending: 0,
});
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

// --- the worker ---------------------------------------------------------------------------------------------------

/// The device events: every one asks the worker for a new read.
#[implement(IMMNotificationClient)]
struct DeviceEvents {
    jobs: Sender<Job>,
}

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh { devices: true });
        Ok(())
    }
}

impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.changed()
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.changed()
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.changed()
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        // The bars follow the console role; the same change comes again for the multimedia and communications roles.
        if flow == eRender && role == eConsole {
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
