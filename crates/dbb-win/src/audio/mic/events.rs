//! The callbacks of the microphone worker. Every one runs on a COM thread and does one thing: send a job and return
//! (never a COM call back into Core Audio from inside a callback).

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

use super::{Job, EVENT_CONTEXT};

/// The list of devices changed (an id carries no flow, so a render device event also comes here: the worker's sync
/// finds nothing new and does no work), or a capture default moved.
#[implement(IMMNotificationClient)]
pub(super) struct DeviceEvents {
    pub(super) jobs: Sender<Job>,
}

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan { devices: true });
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
        let _ = self.jobs.send(Job::Rescan { devices: false });
        Ok(())
    }
}

/// The level and mute of a target capture endpoint. A change from outside (the Sound panel, hardware, an app's AGC)
/// asks for a read; the echo of our own change does not (the worker reads after applying it anyway).
#[implement(IAudioEndpointVolumeCallback)]
pub(super) struct LevelEvents {
    pub(super) jobs: Sender<Job>,
}

impl IAudioEndpointVolumeCallback_Impl for LevelEvents_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Core Audio passes a valid notification for the duration of the call; null is not used.
        let echo = unsafe { data.as_ref() }.is_some_and(|d| d.guidEventContext == EVENT_CONTEXT);
        if !echo {
            let _ = self.jobs.send(Job::Changed);
        }
        Ok(())
    }
}
