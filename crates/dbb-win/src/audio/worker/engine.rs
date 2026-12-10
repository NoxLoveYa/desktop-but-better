//! The Core Audio objects of the worker: the enumerator with our notification client, the default endpoint with our
//! volume callback, the device list, and the switch of the default device.

use std::sync::mpsc::Sender;
use std::time::Instant;

use windows::{
    core::Result,
    Win32::{
        Media::Audio::{
            eCommunications, eConsole, eRender, ERole,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback},
            IMMDeviceEnumerator, IMMNotificationClient, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{CoCreateInstance, CLSCTX_ALL},
    },
};

use crate::audio::device::{belongs, describe, device_id, flow_of, DeviceFlow};
use crate::audio::lazy::Lazy;
use crate::audio::policy::PolicyConfig;
use crate::audio::roles::roles_to_set;
use crate::audio::service::is_service_error;
use crate::audio::switch::{Tracker, HR_GONE, HR_NO_POLICY};
use crate::audio::{Device, DeviceEvents, Job, State, VolumeEvents, EVENT_CONTEXT};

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

pub(super) struct Core {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    jobs: Sender<Job>,
    endpoint: Option<Endpoint>,
    /// The output devices (`is_default` and `is_comms` are set when the state is made).
    devices: Vec<Device>,
    /// The id of the communications default, as of the last device read.
    comms: Option<String>,
    /// `IPolicyConfig`: made at the first switch, not at the start (the kill switch is on).
    policy: Lazy<PolicyConfig>,
    tracker: Tracker,
    /// A call failed with an error that says the audio service is gone ([`Core::take_service_error`]).
    service_error: bool,
}

impl Core {
    /// `switching`: probe `IPolicyConfig` (the kill switch is on).
    pub(super) fn new(jobs: Sender<Job>, switching: bool) -> Result<Self> {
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
            comms: None,
            policy: Lazy::new(switching),
            tracker: Tracker::new(true),
            service_error: false,
        })
    }

    /// The kill switch changed: `IPolicyConfig` is let go, or looked for again at the next switch (forgetting earlier
    /// failures).
    pub(super) fn set_switching(&mut self, on: bool) {
        if self.policy.set(on) {
            self.tracker = Tracker::new(true);
        }
    }

    /// `true` once after a call failed with an error that says the audio service is gone.
    pub(super) fn take_service_error(&mut self) -> bool {
        std::mem::take(&mut self.service_error)
    }

    fn note(&mut self, e: &windows::core::Error) {
        self.service_error |= is_service_error(e.code().0);
    }

    /// The endpoint `id` of a device notification is an output one (or one this worker listed and that is gone now).
    pub(super) fn is_render(&self, id: &str) -> bool {
        let known = self.devices.iter().any(|d| d.id == id);
        belongs(flow_of(&self.enumerator, id), known, DeviceFlow::Render)
    }

    fn default_id(&self, role: ERole) -> Option<String> {
        // SAFETY: plain COM call.
        unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, role) }
            .ok()
            .and_then(|d| device_id(&d))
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
                        self.note(&e);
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
                .filter_map(|d| device_id(&d).map(|id| describe(&d, id, DeviceFlow::Render)))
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
                    self.note(&err);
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
    pub(super) fn read(&mut self, devices: bool) -> State {
        if devices {
            self.devices = self.list();
            self.bind();
            self.comms = self.default_id(eCommunications);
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
            can_switch: self.policy.offered() && self.tracker.can_switch(),
            switch: self.tracker.status().clone(),
            ..State::default()
        };
        if let Some((volume, muted)) = levels {
            state.available = true;
            state.volume = volume.clamp(0.0, 1.0);
            state.muted = muted;
        }
        let console = self.endpoint.as_ref().map(|e| e.id.as_str());
        for d in &mut state.devices {
            d.is_default = Some(d.id.as_str()) == console;
            d.is_comms = Some(d.id.as_str()) == self.comms.as_deref();
        }
        state
    }

    pub(super) fn set_volume(&mut self, volume: f32) {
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

    pub(super) fn set_muted(&mut self, muted: bool) {
        // SAFETY: as in `set_volume`.
        let _ = self.with_endpoint("setting the mute", |e| unsafe {
            e.volume.SetMute(muted, &EVENT_CONTEXT)
        });
    }

    /// Switches the default output to `id`. Only an id from a fresh enumeration is passed on. Nothing happens when
    /// switching is off or the device already is the console default. A pending switch ends in [`Core::default_changed`]
    /// or [`Core::expire`].
    pub(super) fn switch(&mut self, id: &str) {
        if !self.policy.offered() || !self.tracker.can_switch() {
            return;
        }
        if !self.list().iter().any(|d| d.id == id) {
            self.fail(id, HR_GONE);
            return;
        }
        let console = self.default_id(eConsole);
        if console.as_deref() == Some(id) {
            return;
        }
        let roles = roles_to_set(
            console.as_deref(),
            self.default_id(eCommunications).as_deref(),
        );
        let steps = roles.steps(|r| self.default_id(r));
        let Some(policy) = self.policy.get(PolicyConfig::probe) else {
            self.fail(id, HR_NO_POLICY);
            return;
        };
        match policy.set_default(id, &steps) {
            Ok(()) => self.tracker.begin(id, Instant::now()),
            Err(e) => {
                log::warn!("audio: switching the output failed: {e}");
                self.note(&e);
                self.fail(id, e.code().0);
            }
        }
    }

    fn fail(&mut self, id: &str, hr: i32) {
        if self.tracker.fail(id, hr) {
            log::warn!("audio: two switches of the output failed (last: {hr:#010x}); switching is off until restart");
        }
    }

    /// The console default is `id` now.
    pub(super) fn default_changed(&mut self, id: Option<&str>) {
        if let Some(id) = id {
            self.tracker.default_changed(id);
        }
    }

    /// How long to wait for a job while a switch is pending.
    pub(super) fn wait(&self, now: Instant) -> Option<std::time::Duration> {
        self.tracker.wait(now)
    }

    /// The pending switch ran out of time.
    pub(super) fn expire(&mut self, now: Instant) {
        if let Some(off) = self.tracker.expire(now) {
            log::warn!(
                "audio: no default device change after the switch{}",
                if off {
                    "; switching is off until restart"
                } else {
                    ""
                }
            );
        }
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
