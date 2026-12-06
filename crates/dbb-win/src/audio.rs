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
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::PROPERTYKEY,
        Media::Audio::{
            eConsole, eRender, EDataFlow, ERole,
            Endpoints::{
                IAudioEndpointVolume, IAudioEndpointVolumeCallback,
                IAudioEndpointVolumeCallback_Impl,
            },
            IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
            MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            StructuredStorage::PropVariantToStringAlloc, CLSCTX_ALL, COINIT_MULTITHREADED,
            STGM_READ,
        },
    },
};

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

/// The default device's volume control with our callback registered on it.
struct Endpoint {
    id: String,
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Endpoint {
    fn release(self) {
        // SAFETY: unregisters the callback registered by `Core::bind`; a failure leaves nothing to undo.
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.callback) };
    }
}

struct Core {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    jobs: Sender<Job>,
    endpoint: Option<Endpoint>,
    /// The output devices (`is_default` is set when the state is made).
    devices: Vec<Device>,
}

impl Core {
    fn new(jobs: Sender<Job>) -> Result<Self> {
        // SAFETY: plain COM calls on this MTA thread; the client is unregistered by `Drop`.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let client: IMMNotificationClient = DeviceEvents { jobs: jobs.clone() }.into();
        // SAFETY: as above.
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
        Ok(Self {
            enumerator,
            client,
            jobs,
            endpoint: None,
            devices: Vec::new(),
        })
    }

    /// Follows the default output device: the callback moves to the new one when it changed.
    fn bind(&mut self) {
        // SAFETY: plain COM calls; every interface is owned by this thread's objects.
        let id = unsafe {
            self.enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|d| device_id(&d).map(|id| (d, id)))
        };
        match (&self.endpoint, id) {
            (Some(e), Some((_, id))) if e.id == id => {}
            (_, found) => {
                if let Some(old) = self.endpoint.take() {
                    old.release();
                }
                let Some((device, id)) = found else { return };
                // SAFETY: as above; the callback stays registered until `Endpoint::release`.
                let bound = unsafe {
                    device
                        .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                        .and_then(|volume| {
                            let callback: IAudioEndpointVolumeCallback = VolumeEvents {
                                jobs: self.jobs.clone(),
                            }
                            .into();
                            volume.RegisterControlChangeNotify(&callback)?;
                            Ok(Endpoint {
                                id,
                                volume,
                                callback,
                            })
                        })
                };
                match bound {
                    Ok(e) => self.endpoint = Some(e),
                    Err(e) => {
                        log::warn!("audio: the default output device has no volume control: {e}")
                    }
                }
            }
        }
    }

    fn list(&self) -> Vec<Device> {
        // SAFETY: plain COM calls.
        unsafe {
            let Ok(all) = self
                .enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            else {
                return Vec::new();
            };
            let count = all.GetCount().unwrap_or(0);
            (0..count)
                .filter_map(|i| all.Item(i).ok())
                .filter_map(|d| {
                    let id = device_id(&d)?;
                    let name = friendly_name(&d).unwrap_or_else(|| id.clone());
                    Some(Device {
                        id,
                        name,
                        is_default: false,
                    })
                })
                .collect()
        }
    }

    /// Runs `f` on the default device's volume control. A call that fails means the endpoint is stale (the device went
    /// away, the format changed): it is dropped, bound again and `f` tries once more. `None` when there is no endpoint
    /// or both tries failed (the endpoint is then dropped; the next device event or call binds again).
    fn with_endpoint<T>(&mut self, what: &str, f: impl Fn(&Endpoint) -> Result<T>) -> Option<T> {
        for _ in 0..2 {
            if self.endpoint.is_none() {
                self.bind();
            }
            let e = self.endpoint.as_ref()?;
            match f(e) {
                Ok(v) => return Some(v),
                Err(err) => {
                    log::warn!("audio: {what}: {err}");
                    if let Some(old) = self.endpoint.take() {
                        old.release();
                    }
                }
            }
        }
        None
    }

    /// Reads the state; `devices`: lists the devices again too and follows the default device (the only reasons for it
    /// to change are device events).
    fn read(&mut self, devices: bool) -> State {
        if devices {
            self.devices = self.list();
            self.bind();
        }
        // SAFETY: plain COM calls on the endpoint's interface.
        let levels = self.with_endpoint("reading the volume", |e| unsafe {
            Ok((
                e.volume.GetMasterVolumeLevelScalar()?,
                e.volume.GetMute()?.as_bool(),
            ))
        });
        let mut state = State {
            devices: self.devices.clone(),
            ..State::default()
        };
        if let Some((volume, muted)) = levels {
            state.available = true;
            state.volume = volume.clamp(0.0, 1.0);
            state.muted = muted;
        }
        if let Some(e) = &self.endpoint {
            for d in &mut state.devices {
                d.is_default = d.id == e.id;
            }
        }
        state
    }

    fn set_volume(&mut self, volume: f32) {
        // SAFETY: plain COM calls; the event context marks them as ours.
        let _ = self.with_endpoint("setting the volume", |e| unsafe {
            e.volume
                .SetMasterVolumeLevelScalar(volume, &EVENT_CONTEXT)?;
            if volume > 0.0 && e.volume.GetMute()?.as_bool() {
                e.volume.SetMute(false, &EVENT_CONTEXT)?;
            }
            Ok(())
        });
    }

    fn set_muted(&mut self, muted: bool) {
        // SAFETY: as in `set_volume`.
        let _ = self.with_endpoint("setting the mute", |e| unsafe {
            e.volume.SetMute(muted, &EVENT_CONTEXT)
        });
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Some(e) = self.endpoint.take() {
            e.release();
        }
        // SAFETY: unregisters the client registered by `Core::new`.
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}

/// A set-volume job with the ones queued right behind it taken in: the last value wins. Returns it and how many jobs
/// it stands for. The first job of another kind stays in `next`.
fn coalesce(queue: &Receiver<Job>, mut volume: f32, next: &mut Option<Job>) -> (f32, u32) {
    let mut jobs = 1;
    loop {
        match queue.try_recv() {
            Ok(Job::SetVolume(v)) => {
                volume = v;
                jobs += 1;
            }
            Ok(other) => {
                *next = Some(other);
                break;
            }
            Err(_) => break,
        }
    }
    (volume, jobs)
}

fn worker(queue: Receiver<Job>, jobs: Sender<Job>, generation: u64, notify: Box<dyn Fn() + Send>) {
    let current = || GENERATION.load(Ordering::SeqCst) == generation;
    // A newer worker has its own count: an old one must not touch it.
    let applied = |n: u32| {
        let mut shared = lock(&STATE);
        if current() {
            shared.applied(n);
        }
    };
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    match Core::new(jobs) {
        Ok(mut core) => {
            let mut published = State::default();
            let mut next = Some(Job::Refresh { devices: true });
            while current() {
                let job = match next.take() {
                    Some(j) => j,
                    // Blocks until a callback or the UI sends a job: no timer, no polling.
                    None => match queue.recv() {
                        Ok(j) => j,
                        Err(_) => break,
                    },
                };
                let mut level = None;
                let devices = match job {
                    Job::Stop => break,
                    Job::Refresh { devices } => devices,
                    Job::Level { volume, muted } => {
                        level = Some((volume.clamp(0.0, 1.0), muted));
                        false
                    }
                    Job::SetVolume(v) => {
                        let (v, n) = coalesce(&queue, v, &mut next);
                        core.set_volume(v);
                        applied(n);
                        false
                    }
                    Job::SetMuted(m) => {
                        core.set_muted(m);
                        applied(1);
                        false
                    }
                };
                let mut state = core.read(devices);
                if let (Some((volume, muted)), true) = (level, state.available) {
                    // The system's own report of the change: newer than a read that may have raced with it.
                    state.volume = volume;
                    state.muted = muted;
                }
                let changed = {
                    let mut shared = lock(&STATE);
                    // Checked under the lock: `stop` moves the generation on before it clears the state.
                    if !current() {
                        break;
                    }
                    shared.publish(state);
                    shared.state != published && {
                        published = shared.state.clone();
                        true
                    }
                };
                if changed {
                    notify();
                }
            }
        }
        Err(e) => log::warn!("audio: no Core Audio: {e}; the volume item stays hidden"),
    }
    if com {
        // SAFETY: balances the successful `CoInitializeEx`; every COM object of the worker is gone.
        unsafe { CoUninitialize() };
    }
}

// --- helpers ------------------------------------------------------------------------------------------------------

fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: `GetId` hands out a string allocated by COM, freed here.
    unsafe {
        let id = device.GetId().ok()?;
        let s = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as *const _));
        s
    }
}

fn friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: plain COM calls; the string from `PropVariantToStringAlloc` is freed here.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// The service is one per process: the tests that start or stop it run one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn the_percent_is_rounded_and_clamped() {
        let at = |volume: f32| {
            State {
                volume,
                ..State::default()
            }
            .percent()
        };
        assert_eq!(
            (at(0.0), at(0.004), at(0.005), at(0.426), at(1.0)),
            (0, 0, 1, 43, 100)
        );
        assert_eq!((at(-3.0), at(7.0)), (0, 100));
    }

    fn read_of(volume: f32, muted: bool, devices: &[&str]) -> State {
        State {
            available: true,
            volume,
            muted,
            devices: devices
                .iter()
                .map(|n| Device {
                    id: n.to_string(),
                    name: n.to_string(),
                    is_default: *n == "A",
                })
                .collect(),
        }
    }

    #[test]
    fn a_read_does_not_rewind_a_change_the_worker_has_not_applied_yet() {
        let mut s = Shared::default();
        s.publish(read_of(0.50, false, &["A"]));
        // Two wheel notches before the system answers.
        s.volume_set(0.52);
        s.volume_set(0.54);
        assert_eq!(s.pending, 2);
        // The echo of an older state arrives (a refresh read before the sets were applied).
        assert!(!s.publish(read_of(0.50, false, &["A"])));
        assert_eq!(s.state.volume, 0.54);
        // A device list change in the meantime is taken, the volume still is the UI's.
        assert!(s.publish(read_of(0.50, false, &["A", "B"])));
        assert_eq!((s.state.volume, s.state.devices.len()), (0.54, 2));
        // The worker applied the first job and reads the middle value: one job is still pending.
        s.applied(1);
        s.publish(read_of(0.52, false, &["A", "B"]));
        assert_eq!(s.state.volume, 0.54);
        s.applied(1);
        assert_eq!(s.pending, 0);
        // Nothing pending: the system's value is the state again (here, the same).
        assert!(!s.publish(read_of(0.54, false, &["A", "B"])));
        // A change from outside is taken.
        assert!(s.publish(read_of(0.30, true, &["A", "B"])));
        assert_eq!((s.state.volume, s.state.muted), (0.30, true));
    }

    #[test]
    fn a_pending_mute_and_the_unmute_of_a_raised_volume_stay_until_applied() {
        let mut s = Shared::default();
        s.publish(read_of(0.40, true, &["A"]));
        s.volume_set(0.45);
        assert!(!s.state.muted, "raising the volume unmutes");
        s.publish(read_of(0.40, true, &["A"]));
        assert_eq!((s.state.volume, s.state.muted), (0.45, false));
        s.applied(1);
        s.muted_set(true);
        s.publish(read_of(0.45, false, &["A"]));
        assert!(s.state.muted, "the mute is pending");
        s.applied(1);
        s.publish(read_of(0.45, true, &["A"]));
        assert!(s.state.muted);
        // More applied than sent (a restart in between) never goes below zero.
        s.applied(5);
        assert_eq!(s.pending, 0);
    }

    #[test]
    fn queued_volume_jobs_are_applied_as_the_last_one() {
        let (jobs, queue) = channel();
        for v in [0.2, 0.3, 0.4] {
            jobs.send(Job::SetVolume(v)).unwrap();
        }
        jobs.send(Job::SetMuted(true)).unwrap();
        jobs.send(Job::SetVolume(0.9)).unwrap();
        let mut next = None;
        assert_eq!(coalesce(&queue, 0.1, &mut next), (0.4, 4));
        assert!(
            matches!(next, Some(Job::SetMuted(true))),
            "the first job of another kind is kept, in order"
        );
        // The rest is still queued behind it.
        assert!(matches!(queue.try_recv(), Ok(Job::SetVolume(v)) if v == 0.9));
        let mut next = None;
        assert_eq!(coalesce(&queue, 0.5, &mut next), (0.5, 1));
        assert!(next.is_none());
    }

    #[test]
    fn nothing_is_sent_while_the_service_does_not_run() {
        let _one = lock(&ONE_AT_A_TIME);
        // Not started in this test: the shared state must not change.
        stop();
        set_volume(0.5);
        set_muted(true);
        set_volume(f32::NAN);
        assert_eq!(state(), State::default());
        assert!(!running());
    }

    /// Starts the real service (read only: nothing is set), waits for its first read and stops it. Works without audio
    /// hardware too: the state is then "not available".
    #[test]
    fn the_service_reads_the_default_device_and_stops_cleanly() {
        let _one = lock(&ONE_AT_A_TIME);
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        start(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        })
        .expect("the worker starts");
        assert!(running());
        assert!(start(|| {}).is_ok(), "a second start changes nothing");
        let begun = Instant::now();
        // A machine without a default output publishes nothing (the first read equals the empty state).
        while count.load(Ordering::SeqCst) == 0 && begun.elapsed() < Duration::from_millis(1500) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let s = state();
        if s.available {
            assert!((0.0..=1.0).contains(&s.volume));
            assert_eq!(
                s.devices.iter().filter(|d| d.is_default).count(),
                1,
                "{s:?}"
            );
        } else {
            assert_eq!(s.volume, 0.0);
        }
        stop();
        assert!(!running());
        assert_eq!(state(), State::default());
    }

    #[test]
    fn a_worker_that_ended_is_started_again() {
        let _one = lock(&ONE_AT_A_TIME);
        stop();
        start(|| {}).expect("the worker starts");
        // Make the running worker look finished: its end is what `start` looks for.
        let (finished, done) = channel::<()>();
        drop(finished);
        lock(&SERVICE).as_mut().unwrap().done = done;
        let before = GENERATION.load(Ordering::SeqCst);
        start(|| {}).expect("starts again");
        assert!(
            GENERATION.load(Ordering::SeqCst) > before,
            "a new worker, a new generation"
        );
        assert!(running());
        stop();
        assert!(!running());
    }
}
