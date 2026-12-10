//! The Core Audio objects of the microphone worker: the enumerator with our notification client, the capture sessions,
//! the target endpoints with our level callback, and the switch of the default capture device.

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::{
    core::Result,
    Win32::{
        Media::Audio::{
            eCapture, eCommunications, eConsole, ERole,
            Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback},
            IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, MMDeviceEnumerator,
            DEVICE_STATE_ACTIVE,
        },
        System::Com::{CoCreateInstance, CLSCTX_ALL},
    },
};

use super::sessions::{device_by_id, Sessions};
use crate::audio::device::{belongs, describe, device_id, flow_of, DeviceFlow};
use crate::audio::lazy::Lazy;
use crate::audio::mic::events::{DeviceEvents, LevelEvents};
use crate::audio::mic::users::{mute_targets, muted_of, toggle_of, users_of};
use crate::audio::mic::{Job, MicState, EVENT_CONTEXT};
use crate::audio::policy::PolicyConfig;
use crate::audio::roles::roles_to_set;
use crate::audio::service::is_service_error;
use crate::audio::switch::{Tracker, HR_GONE, HR_NO_POLICY};
use crate::audio::Device;

/// A capture endpoint whose mute a click reaches, with our level callback registered on it.
struct Target {
    id: String,
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Target {
    fn release(self) {
        // SAFETY: unregisters the callback registered by `Core::open_target`; a failure leaves nothing to undo.
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.callback) };
    }
}

/// What one target reports.
struct Level {
    id: String,
    volume: f32,
    muted: bool,
}

pub(super) struct Core {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    jobs: Sender<Job>,
    sessions: Sessions,
    /// The active capture devices (`is_default` and `is_comms` are set when the state is made).
    devices: Vec<Device>,
    /// The console and communications defaults, as of the last bind of the targets.
    console: Option<String>,
    comms: Option<String>,
    /// The mute targets, console first (`mute_targets`).
    targets: Vec<Target>,
    /// `IPolicyConfig`: made at the first switch, not at the start (the kill switch is on).
    policy: Lazy<PolicyConfig>,
    tracker: Tracker,
    /// A call failed with an error that says the audio service is gone ([`Core::take_service_error`]).
    service_error: bool,
}

impl Core {
    /// `switching`: the kill switch is on (`IPolicyConfig` is made at the first switch).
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
            sessions: Sessions::new(jobs.clone()),
            jobs,
            devices: Vec::new(),
            console: None,
            comms: None,
            targets: Vec::new(),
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

    fn default_id(&self, role: ERole) -> Option<String> {
        // SAFETY: plain COM call.
        unsafe { self.enumerator.GetDefaultAudioEndpoint(eCapture, role) }
            .ok()
            .and_then(|d| device_id(&d))
    }

    /// The endpoint `id` of a device notification is a capture one (or one this worker listed and that is gone now).
    pub(super) fn is_capture(&self, id: &str) -> bool {
        let known = self.devices.iter().any(|d| d.id == id);
        belongs(flow_of(&self.enumerator, id), known, DeviceFlow::Capture)
    }

    /// The active capture endpoints with their descriptions.
    fn endpoints(&self) -> Vec<(IMMDevice, Device)> {
        // SAFETY: plain COM calls.
        unsafe {
            let Ok(all) = self
                .enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            else {
                return Vec::new();
            };
            let count = all.GetCount().unwrap_or(0);
            (0..count)
                .filter_map(|i| all.Item(i).ok())
                .filter_map(|d| {
                    let id = device_id(&d)?;
                    let device = describe(&d, id, DeviceFlow::Capture);
                    Some((d, device))
                })
                .collect()
        }
    }

    /// Scans again. `devices`: follow the capture endpoints and the defaults first. The sessions are compared with the
    /// ones watched either way (a session came, went, or the endpoints changed): only the difference is touched.
    pub(super) fn rescan(&mut self, devices: bool) {
        if devices {
            let found = self.endpoints();
            let ids: Vec<_> = found
                .iter()
                .map(|(d, c)| (d.clone(), c.id.clone()))
                .collect();
            self.sessions.follow(&ids);
            self.devices = found.into_iter().map(|(_, c)| c).collect();
            self.bind_targets();
        }
        self.sessions.sync();
    }

    /// The session `key` disconnected: its watch is dropped now (the object is dead, and a new session may come with the
    /// same key), then the sessions are listed again.
    pub(super) fn session_disconnected(&mut self, key: &str) {
        self.sessions.forget(key);
        self.sessions.sync();
    }

    fn open_target(&self, id: &str) -> Option<Target> {
        let device = device_by_id(&self.enumerator, id)?;
        // SAFETY: plain COM calls; the callback stays registered until `Target::release`.
        let opened = unsafe {
            device
                .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                .and_then(|volume| {
                    let callback: IAudioEndpointVolumeCallback =
                        LevelEvents::new(self.jobs.clone()).into();
                    volume.RegisterControlChangeNotify(&callback)?;
                    Ok(Target {
                        id: id.to_string(),
                        volume,
                        callback,
                    })
                })
        };
        opened
            .inspect_err(|e| log::warn!("audio mic: {id} has no volume control: {e}"))
            .ok()
    }

    /// Follows the console and communications defaults: the targets (and their callbacks) move to the new ones.
    fn bind_targets(&mut self) {
        let console = self.default_id(eConsole);
        let comms = self.default_id(eCommunications);
        let mut old = std::mem::take(&mut self.targets);
        for id in mute_targets(console.as_deref(), comms.as_deref()) {
            let kept = old
                .iter()
                .position(|t| t.id == id)
                .map(|i| old.swap_remove(i));
            self.targets.extend(kept.or_else(|| self.open_target(&id)));
        }
        old.into_iter().for_each(Target::release);
        self.console = console;
        self.comms = comms;
    }

    fn release_targets(&mut self) {
        self.targets.drain(..).for_each(Target::release);
    }

    /// Runs `f` on the targets. A call that fails means a target is stale (the device went away, the format changed): they
    /// are dropped, bound again and `f` tries once more. `None` when both tries failed.
    fn with_targets<T>(&mut self, what: &str, f: impl Fn(&[Target]) -> Result<T>) -> Option<T> {
        for _ in 0..2 {
            if self.targets.is_empty() {
                self.bind_targets();
            }
            match f(&self.targets) {
                Ok(v) => return Some(v),
                Err(e) => {
                    log::warn!("audio mic: {what}: {e}");
                    self.note(&e);
                    self.release_targets();
                }
            }
        }
        None
    }

    fn levels(&mut self) -> Option<Vec<Level>> {
        // SAFETY: plain COM calls on interfaces this thread owns.
        self.with_targets("reading the level", |targets| unsafe {
            targets
                .iter()
                .map(|t| {
                    Ok(Level {
                        id: t.id.clone(),
                        volume: t.volume.GetMasterVolumeLevelScalar()?,
                        muted: t.volume.GetMute()?.as_bool(),
                    })
                })
                .collect()
        })
    }

    /// Reads the state: the devices as of the last scan, the level and mute now, the sessions now.
    pub(super) fn read(&mut self, ignore: &[String]) -> MicState {
        let levels = self.levels().unwrap_or_default();
        let mutes: Vec<bool> = levels.iter().map(|l| l.muted).collect();
        let volume = levels
            .iter()
            .find(|l| Some(&l.id) == self.console.as_ref())
            .map_or(0.0, |l| l.volume.clamp(0.0, 1.0));
        let mut failed = None;
        let sessions = self.sessions.read(&mut failed);
        if let Some(e) = failed {
            self.note(&e);
        }
        let mut devices = self.devices.clone();
        for d in &mut devices {
            d.is_default = Some(&d.id) == self.console.as_ref();
            d.is_comms = Some(&d.id) == self.comms.as_ref();
        }
        MicState {
            available: !devices.is_empty(),
            muted: muted_of(&mutes),
            volume,
            devices,
            users: users_of(&sessions, ignore),
            can_switch: self.policy.offered() && self.tracker.can_switch(),
            switch: self.tracker.status().clone(),
        }
    }

    /// Sets the mute of every target. All are tried; the first error is the result.
    pub(super) fn set_muted(&mut self, muted: bool) {
        // SAFETY: plain COM calls; the event context marks them as ours.
        let _ = self.with_targets("setting the mute", |targets| unsafe {
            let mut first = None;
            for t in targets {
                if let Err(e) = t.volume.SetMute(muted, &EVENT_CONTEXT) {
                    first.get_or_insert(e);
                }
            }
            first.map_or(Ok(()), Err)
        });
    }

    /// Mutes every target unless all are muted, then unmutes them.
    pub(super) fn toggle_muted(&mut self) {
        let mutes: Vec<bool> = self
            .levels()
            .unwrap_or_default()
            .iter()
            .map(|l| l.muted)
            .collect();
        self.set_muted(toggle_of(&mutes));
    }

    /// Sets the level of the console default only.
    pub(super) fn set_volume(&mut self, volume: f32) {
        let console = self.console.clone();
        // SAFETY: as in `set_muted`.
        let _ = self.with_targets("setting the level", |targets| unsafe {
            match targets.iter().find(|t| Some(&t.id) == console.as_ref()) {
                Some(t) => t.volume.SetMasterVolumeLevelScalar(volume, &EVENT_CONTEXT),
                None => Ok(()),
            }
        });
    }

    /// Switches the default capture device to `id`. Only an id from a fresh enumeration is passed on. Nothing happens
    /// when switching is off or the device already is the console default. A pending switch ends in
    /// [`Core::default_changed`] or [`Core::expire`].
    pub(super) fn switch(&mut self, id: &str) {
        if !self.policy.offered() || !self.tracker.can_switch() {
            return;
        }
        if !self.endpoints().iter().any(|(_, d)| d.id == id) {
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
                log::warn!("audio mic: switching the input failed: {e}");
                self.note(&e);
                self.fail(id, e.code().0);
            }
        }
    }

    fn fail(&mut self, id: &str, hr: i32) {
        if self.tracker.fail(id, hr) {
            log::warn!("audio mic: two switches of the input failed (last: {hr:#010x}); switching is off until restart");
        }
    }

    /// The console capture default is `id` now.
    pub(super) fn default_changed(&mut self, id: Option<&str>) {
        if let Some(id) = id {
            self.tracker.default_changed(id);
        }
    }

    /// How long to wait for a job while a switch is pending.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.tracker.wait(now)
    }

    /// The pending switch ran out of time.
    pub(super) fn expire(&mut self, now: Instant) {
        if let Some(off) = self.tracker.expire(now) {
            log::warn!(
                "audio mic: no default device change after the switch{}",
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
        self.sessions.release();
        self.release_targets();
        // SAFETY: unregisters the client registered by `Core::new`.
        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.client)
        };
    }
}
