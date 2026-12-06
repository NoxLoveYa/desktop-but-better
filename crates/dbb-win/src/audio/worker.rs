//! The worker thread: the default endpoint with our volume callback (`Core`), the loop that applies jobs, and the
//! device reads.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender};

use windows::{
    core::Result,
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            eConsole, eRender,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback},
            IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, MMDeviceEnumerator,
            DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            StructuredStorage::PropVariantToStringAlloc, CLSCTX_ALL, COINIT_MULTITHREADED,
            STGM_READ,
        },
    },
};

use super::{
    lock, Device, DeviceEvents, Job, State, VolumeEvents, EVENT_CONTEXT, GENERATION, STATE,
};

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
pub(super) fn coalesce(
    queue: &Receiver<Job>,
    mut volume: f32,
    next: &mut Option<Job>,
) -> (f32, u32) {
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

pub(super) fn worker(
    queue: Receiver<Job>,
    jobs: Sender<Job>,
    generation: u64,
    notify: Box<dyn Fn() + Send>,
) {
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

pub(super) fn device_id(device: &IMMDevice) -> Option<String> {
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
