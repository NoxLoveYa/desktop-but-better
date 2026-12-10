//! The callbacks of the microphone worker. Every one runs on a COM thread and does one thing: send a job and return
//! (never a COM call back into Core Audio from inside a callback).

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;

use windows::{
    core::{implement, Result, BOOL, GUID, PCWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            eCapture, eCommunications, eConsole, AudioSessionDisconnectReason, AudioSessionState,
            EDataFlow, ERole,
            Endpoints::{IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl},
            IAudioSessionControl, IAudioSessionEvents, IAudioSessionEvents_Impl,
            IAudioSessionNotification, IAudioSessionNotification_Impl, IMMNotificationClient,
            IMMNotificationClient_Impl, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
        },
    },
};

use super::{Job, EVENT_CONTEXT, WANT_LEVEL};

/// The list of devices changed, or a capture default moved. An id carries no flow, so a render device event also comes
/// here: it is sent on as [`Job::DeviceEvent`] and the worker (not this callback: no COM call from inside one) looks the
/// endpoint up and ignores the other flow's. A capture default or communications change is a full rescan: endpoints,
/// defaults, targets and sessions.
#[implement(IMMNotificationClient)]
pub(super) struct DeviceEvents {
    pub(super) jobs: Sender<Job>,
}

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan { devices: true });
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
        if flow != eCapture {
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
    // Property changes (a rename, the format) are frequent and change neither the targets nor the sessions.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// A capture session was created on an active capture endpoint (an app opened the microphone): scan again.
#[implement(IAudioSessionNotification)]
pub(super) struct Created {
    pub(super) jobs: Sender<Job>,
}

impl IAudioSessionNotification_Impl for Created_Impl {
    fn OnSessionCreated(&self, _: windows::core::Ref<IAudioSessionControl>) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan { devices: false });
        Ok(())
    }
}

/// The events of one capture session: it started or stopped capturing, or it ended.
#[implement(IAudioSessionEvents)]
pub(super) struct SessionEvents {
    pub(super) jobs: Sender<Job>,
    /// The key the worker watches this session under (`worker::Sessions`).
    pub(super) key: String,
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        let _ = self.jobs.send(Job::Changed);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        let _ = self.jobs.send(Job::Disconnected(self.key.clone()));
        Ok(())
    }
}

/// The mute flag of a target not seen yet (`LevelEvents::muted`); [`mute_code`] gives the other two values.
const MUTE_UNSEEN: u8 = 0;

/// The value `LevelEvents::muted` holds for a mute flag.
fn mute_code(muted: bool) -> u8 {
    1 + u8::from(muted)
}

/// Whether a notification of a target's level or mute asks the worker for a read. Not the echo of our own change (the
/// worker reads after applying it anyway); and, while nobody wants the level (`want_level`: the popover is closed), only
/// when the mute flag differs from the last one seen (`last`, a [`mute_code`] or [`MUTE_UNSEEN`]): an app's AGC moves
/// the level many times a second, and a full read for each would be work nobody sees.
fn needs_read(echo: bool, want_level: bool, last: u8, muted: bool) -> bool {
    !echo && (want_level || last != mute_code(muted))
}

/// The level and mute of a target capture endpoint. A change from outside (the Sound panel, hardware, an app's AGC)
/// asks for a read ([`needs_read`]).
#[implement(IAudioEndpointVolumeCallback)]
pub(super) struct LevelEvents {
    pub(super) jobs: Sender<Job>,
    /// The mute flag the last notification (ours or not) carried, as [`mute_code`]; [`MUTE_UNSEEN`] before the first.
    pub(super) muted: AtomicU8,
}

impl LevelEvents {
    pub(super) fn new(jobs: Sender<Job>) -> Self {
        Self {
            jobs,
            muted: AtomicU8::new(MUTE_UNSEEN),
        }
    }
}

impl IAudioEndpointVolumeCallback_Impl for LevelEvents_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Core Audio passes a valid notification for the duration of the call; null is not used.
        let Some(data) = (unsafe { data.as_ref() }) else {
            return Ok(());
        };
        let echo = data.guidEventContext == EVENT_CONTEXT;
        let muted = data.bMuted.as_bool();
        let last = self.muted.swap(mute_code(muted), Ordering::Relaxed);
        if needs_read(echo, WANT_LEVEL.load(Ordering::SeqCst), last, muted) {
            let _ = self.jobs.send(Job::Changed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
