//! The callbacks of the mixer worker. Every one runs on a COM thread and does one thing: send a job and return (never a
//! COM call back into Core Audio from inside a callback, and never an unregister: that deadlocks).

use std::sync::mpsc::Sender;

use windows::{
    core::{implement, Result, BOOL, GUID, PCWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            AudioSessionDisconnectReason, AudioSessionState, EDataFlow, ERole,
            IAudioSessionControl, IAudioSessionEvents, IAudioSessionEvents_Impl,
            IAudioSessionNotification, IAudioSessionNotification_Impl, IMMNotificationClient,
            IMMNotificationClient_Impl, DEVICE_STATE,
        },
    },
};

use super::{Job, EVENT_CONTEXT};

/// `true` when the notification carries the id of our own change (its echo is not news).
fn ours(context: *const GUID) -> bool {
    // SAFETY: Core Audio passes a valid pointer or null for the duration of the call.
    unsafe { context.as_ref() }.is_some_and(|c| *c == EVENT_CONTEXT)
}

/// A device was added, removed or changed state, or a default moved: sync the set of endpoints.
#[implement(IMMNotificationClient)]
pub(super) struct DeviceEvents {
    pub(super) jobs: Sender<Job>,
}

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Devices);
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
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.changed()
    }
    // Property changes (a rename, the format) are frequent and change no row.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// A session was created on an endpoint (an app starts its audio): scan that endpoint again.
#[implement(IAudioSessionNotification)]
pub(super) struct Created {
    pub(super) jobs: Sender<Job>,
    pub(super) device_id: String,
}

impl IAudioSessionNotification_Impl for Created_Impl {
    fn OnSessionCreated(&self, _: windows::core::Ref<IAudioSessionControl>) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan(self.device_id.clone()));
        Ok(())
    }
}

/// The events of one session: its volume and mute (also from the Windows mixer and other programs), its state, its names
/// and its end.
#[implement(IAudioSessionEvents)]
pub(super) struct SessionEvents {
    pub(super) jobs: Sender<Job>,
    pub(super) device_id: String,
}

impl SessionEvents {
    fn changed(&self) -> Result<()> {
        let _ = self.jobs.send(Job::Changed);
        Ok(())
    }
}

impl IAudioSessionEvents_Impl for SessionEvents_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, context: *const GUID) -> Result<()> {
        if ours(context) {
            return Ok(());
        }
        self.changed()
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, context: *const GUID) -> Result<()> {
        if ours(context) {
            return Ok(());
        }
        self.changed()
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, context: *const GUID) -> Result<()> {
        if ours(context) {
            return Ok(());
        }
        self.changed()
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.changed()
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        let _ = self.jobs.send(Job::Rescan(self.device_id.clone()));
        Ok(())
    }
}
