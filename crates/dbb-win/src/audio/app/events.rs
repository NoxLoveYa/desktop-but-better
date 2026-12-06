//! The callbacks of the per-app volume worker. Every one runs on a COM thread and does one thing: send a job and return
//! (never a COM call back into Core Audio from inside a callback).

use std::sync::mpsc::Sender;

use windows::{
    core::{implement, Result, BOOL, GUID, PCWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            eConsole, eRender, AudioSessionDisconnectReason, AudioSessionState, EDataFlow, ERole,
            Endpoints::{IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl},
            IAudioSessionControl, IAudioSessionEvents, IAudioSessionEvents_Impl,
            IAudioSessionNotification, IAudioSessionNotification_Impl, IMMNotificationClient,
            IMMNotificationClient_Impl, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
        },
    },
};

use super::{Job, EVENT_CONTEXT};

/// `true` when the notification carries the id of our own change (its echo is not news).
fn ours(context: *const GUID) -> bool {
    // SAFETY: Core Audio passes a valid pointer or null for the duration of the call.
    unsafe { context.as_ref() }.is_some_and(|c| *c == EVENT_CONTEXT)
}

/// The default output device or the list of devices changed: bind again and scan again.
#[implement(IMMNotificationClient)]
pub(super) struct DeviceEvents {
    pub(super) jobs: Sender<Job>,
}

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan { device: true });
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
        if flow == eRender && role == eConsole {
            self.changed()?;
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// A session was created on the default device (a browser starts its audio): scan again.
#[implement(IAudioSessionNotification)]
pub(super) struct Created {
    pub(super) jobs: Sender<Job>,
}

impl IAudioSessionNotification_Impl for Created_Impl {
    fn OnSessionCreated(&self, _: windows::core::Ref<IAudioSessionControl>) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan { device: false });
        Ok(())
    }
}

/// The events of one watched session: its volume and mute (`OnSimpleVolumeChanged`, also from the Windows mixer and other
/// programs) and its end.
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
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, context: *const GUID) -> Result<()> {
        if !ours(context) {
            let _ = self.jobs.send(Job::Changed);
        }
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan { device: false });
        Ok(())
    }
}

/// The master volume and mute of the default device (the "System" level).
#[implement(IAudioEndpointVolumeCallback)]
pub(super) struct MasterEvents {
    pub(super) jobs: Sender<Job>,
}

impl IAudioEndpointVolumeCallback_Impl for MasterEvents_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Core Audio passes a valid notification for the duration of the call; null is not used.
        let echo = unsafe { data.as_ref() }.is_some_and(|d| d.guidEventContext == EVENT_CONTEXT);
        if !echo {
            let _ = self.jobs.send(Job::Changed);
        }
        Ok(())
    }
}
