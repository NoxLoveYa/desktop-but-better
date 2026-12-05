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
//! answers adds up) and ask the worker to apply it.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};

use windows::{
    core::{implement, Result, PCWSTR},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::PROPERTYKEY,
        Media::Audio::{
            eConsole, eRender,
            Endpoints::{
                IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
            },
            IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
            MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE,
            EDataFlow, ERole,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            StructuredStorage::PropVariantToStringAlloc, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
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
    /// Read the state again; `devices`: and the device list.
    Refresh { devices: bool },
    SetVolume(f32),
    SetMuted(bool),
    Stop,
}

struct Service {
    jobs: Sender<Job>,
    /// The worker sends one `()` when it is done (its COM objects released).
    done: Receiver<()>,
}

/// How long [`stop`] waits for the worker: a hung audio service must not hold the UI thread.
const STOP_WAIT_MS: u64 = 500;

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);
static STATE: Mutex<State> =
    Mutex::new(State { available: false, volume: 0.0, muted: false, devices: Vec::new() });

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state as the worker last read it (with the changes of [`set_volume`] and [`set_muted`] applied).
pub fn state() -> State {
    lock(&STATE).clone()
}

/// Starts the worker (nothing happens when it runs already). `notify` is called from the worker thread each time
/// [`state`] changed: keep it short (a posted message).
pub fn start(notify: impl Fn() + Send + 'static) -> std::result::Result<(), String> {
    let mut service = lock(&SERVICE);
    if service.is_some() {
        return Ok(());
    }
    let (jobs, queue) = channel();
    let (finished, done) = channel();
    let events = jobs.clone();
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            worker(queue, events, Box::new(notify));
            let _ = finished.send(());
        })
        .map_err(|e| format!("audio worker: {e}"))?;
    *service = Some(Service { jobs, done });
    Ok(())
}

/// Stops the worker and forgets the state. Waits up to half a second for the worker to release its COM objects (it
/// leaves on its own later when Core Audio hangs). Harmless when it does not run.
pub fn stop() {
    let service = lock(&SERVICE).take();
    if let Some(service) = service {
        let _ = service.jobs.send(Job::Stop);
        let _ = service.done.recv_timeout(std::time::Duration::from_millis(STOP_WAIT_MS));
    }
    *lock(&STATE) = State::default();
}

/// `true` when the worker runs.
pub fn running() -> bool {
    lock(&SERVICE).is_some()
}

fn send(job: Job) -> bool {
    lock(&SERVICE).as_ref().is_some_and(|s| s.jobs.send(job).is_ok())
}

/// Sets the master volume of the default output device (0.0 to 1.0). Raising it above 0 also unmutes, as the Windows
/// volume control does. No effect while the worker does not run.
pub fn set_volume(volume: f32) {
    if !volume.is_finite() {
        return;
    }
    let volume = volume.clamp(0.0, 1.0);
    if send(Job::SetVolume(volume)) {
        let mut s = lock(&STATE);
        s.volume = volume;
        if volume > 0.0 {
            s.muted = false;
        }
    }
}

/// Mutes or unmutes the default output device. No effect while the worker does not run.
pub fn set_muted(muted: bool) {
    if send(Job::SetMuted(muted)) {
        lock(&STATE).muted = muted;
    }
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
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender {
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
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let _ = self.jobs.send(Job::Refresh { devices: false });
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
        Ok(Self { enumerator, client, jobs, endpoint: None, devices: Vec::new() })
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
                    device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).and_then(|volume| {
                        let callback: IAudioEndpointVolumeCallback =
                            VolumeEvents { jobs: self.jobs.clone() }.into();
                        volume.RegisterControlChangeNotify(&callback)?;
                        Ok(Endpoint { id, volume, callback })
                    })
                };
                match bound {
                    Ok(e) => self.endpoint = Some(e),
                    Err(e) => log::warn!("audio: the default output device has no volume control: {e}"),
                }
            }
        }
    }

    fn list(&self) -> Vec<Device> {
        // SAFETY: plain COM calls.
        unsafe {
            let Ok(all) = self.enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return Vec::new();
            };
            let count = all.GetCount().unwrap_or(0);
            (0..count)
                .filter_map(|i| all.Item(i).ok())
                .filter_map(|d| {
                    let id = device_id(&d)?;
                    let name = friendly_name(&d).unwrap_or_else(|| id.clone());
                    Some(Device { id, name, is_default: false })
                })
                .collect()
        }
    }

    /// Reads the state; `devices`: lists the devices again too.
    fn read(&mut self, devices: bool) -> State {
        if devices {
            self.devices = self.list();
        }
        self.bind();
        let mut state = State { devices: self.devices.clone(), ..State::default() };
        if let Some(e) = &self.endpoint {
            // SAFETY: plain COM calls on the endpoint's interface.
            let read = unsafe { e.volume.GetMasterVolumeLevelScalar().and_then(|v| Ok((v, e.volume.GetMute()?))) };
            match read {
                Ok((volume, muted)) => {
                    state.available = true;
                    state.volume = volume.clamp(0.0, 1.0);
                    state.muted = muted.as_bool();
                }
                Err(e) => log::warn!("audio: reading the volume: {e}"),
            }
            for d in &mut state.devices {
                d.is_default = d.id == e.id;
            }
        }
        state
    }

    fn set_volume(&mut self, volume: f32) {
        let Some(e) = &self.endpoint else { return };
        // SAFETY: plain COM calls; a null event context is allowed (our own callback gets the echo, harmlessly).
        let done = unsafe {
            e.volume.SetMasterVolumeLevelScalar(volume, std::ptr::null()).and_then(|()| {
                if volume > 0.0 && e.volume.GetMute()?.as_bool() {
                    e.volume.SetMute(false, std::ptr::null())?;
                }
                Ok(())
            })
        };
        if let Err(err) = done {
            log::warn!("audio: setting the volume: {err}");
        }
    }

    fn set_muted(&mut self, muted: bool) {
        let Some(e) = &self.endpoint else { return };
        // SAFETY: as in `set_volume`.
        if let Err(err) = unsafe { e.volume.SetMute(muted, std::ptr::null()) } {
            log::warn!("audio: setting the mute: {err}");
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Some(e) = self.endpoint.take() {
            e.release();
        }
        // SAFETY: unregisters the client registered by `Core::new`.
        let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.client) };
    }
}

fn worker(queue: Receiver<Job>, jobs: Sender<Job>, notify: Box<dyn Fn() + Send>) {
    // SAFETY: balanced by the `CoUninitialize` below.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    match Core::new(jobs) {
        Ok(mut core) => {
            let mut published = State::default();
            let mut job = Job::Refresh { devices: true };
            loop {
                let devices = match job {
                    Job::Stop => break,
                    Job::Refresh { devices } => devices,
                    Job::SetVolume(v) => {
                        core.set_volume(v);
                        false
                    }
                    Job::SetMuted(m) => {
                        core.set_muted(m);
                        false
                    }
                };
                let state = core.read(devices);
                if state != published {
                    *lock(&STATE) = state.clone();
                    published = state;
                    notify();
                }
                // Blocks until a callback or the UI sends a job: no timer, no polling.
                job = match queue.recv() {
                    Ok(j) => j,
                    Err(_) => break,
                };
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
        let at = |volume: f32| State { volume, ..State::default() }.percent();
        assert_eq!((at(0.0), at(0.004), at(0.005), at(0.426), at(1.0)), (0, 0, 1, 43, 100));
        assert_eq!((at(-3.0), at(7.0)), (0, 100));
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
            assert_eq!(s.devices.iter().filter(|d| d.is_default).count(), 1, "{s:?}");
        } else {
            assert_eq!(s.volume, 0.0);
        }
        stop();
        assert!(!running());
        assert_eq!(state(), State::default());
    }
}
