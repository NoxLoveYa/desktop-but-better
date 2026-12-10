//! The radio (docs/status-items-extra.md 5.1): the default adapter's radio and its state changes, the permission to
//! switch it, and the watcher for radios that come and go (a USB dongle, Device Manager).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use windows::{
    core::IInspectable,
    Devices::Bluetooth::BluetoothAdapter,
    Devices::Enumeration::{DeviceInformation, DeviceInformationUpdate, DeviceWatcher},
    Devices::Radios::{Radio, RadioAccessStatus, RadioState as SystemState},
    Foundation::TypedEventHandler,
};

use super::state::{Access, RadioState};
use super::Job;

/// The radio state of the system as ours.
pub(super) fn state_of(state: SystemState) -> RadioState {
    match state {
        SystemState::On => RadioState::On,
        SystemState::Off => RadioState::Off,
        SystemState::Disabled => RadioState::Disabled,
        _ => RadioState::Unknown,
    }
}

/// The permission as ours.
pub(super) fn access_of(status: RadioAccessStatus) -> Access {
    match status {
        RadioAccessStatus::Allowed => Access::Allowed,
        RadioAccessStatus::DeniedByUser | RadioAccessStatus::DeniedBySystem => Access::Denied,
        _ => Access::Unknown,
    }
}

/// The default adapter's radio with its `StateChanged` subscription (a handler that sends [`Job::Refresh`]).
pub(super) struct RadioLink {
    radio: Radio,
    token: i64,
}

impl RadioLink {
    /// `Err`: no adapter or no radio (the item is hidden).
    pub(super) fn bind(jobs: &Sender<Job>) -> windows::core::Result<Self> {
        let adapter = BluetoothAdapter::GetDefaultAsync()?.join()?;
        let radio = adapter.GetRadioAsync()?.join()?;
        let jobs = jobs.clone();
        let token = radio.StateChanged(&TypedEventHandler::<Radio, IInspectable>::new(
            move |_, _| {
                let _ = jobs.send(Job::Refresh);
                Ok(())
            },
        ))?;
        Ok(Self { radio, token })
    }

    pub(super) fn state(&self) -> RadioState {
        self.radio.State().map_or(RadioState::Unknown, state_of)
    }

    /// Switches the radio. `false`: refused or failed (one `debug` line says why).
    pub(super) fn set(&self, on: bool) -> bool {
        let want = if on {
            SystemState::On
        } else {
            SystemState::Off
        };
        match self.radio.SetStateAsync(want).and_then(|op| op.join()) {
            Ok(RadioAccessStatus::Allowed) => true,
            Ok(status) => {
                log::debug!(
                    "bluetooth: switching the radio was refused: {:?}",
                    access_of(status)
                );
                false
            }
            Err(e) => {
                log::debug!("bluetooth: switching the radio failed: {e}");
                false
            }
        }
    }
}

impl Drop for RadioLink {
    fn drop(&mut self) {
        let _ = self.radio.RemoveStateChanged(self.token);
    }
}

/// The permission to switch the radio: asked once per worker start.
pub(super) fn request_access() -> Access {
    match Radio::RequestAccessAsync().and_then(|op| op.join()) {
        Ok(status) => access_of(status),
        Err(e) => {
            log::debug!("bluetooth: radio access request failed: {e}");
            Access::Unknown
        }
    }
}

/// Watches the radio devices: a radio that arrives or leaves wakes the worker ([`Job::Rebind`]), also when there is no
/// radio now. The radios that exist at the start are not news.
pub(super) struct Arrivals {
    watcher: DeviceWatcher,
    live: Arc<AtomicBool>,
}

impl Arrivals {
    pub(super) fn start(jobs: &Sender<Job>) -> windows::core::Result<Self> {
        let watcher = DeviceInformation::CreateWatcherAqsFilter(&Radio::GetDeviceSelector()?)?;
        let live = Arc::new(AtomicBool::new(true));
        let enumerated = Arc::new(AtomicBool::new(false));
        let tell = {
            let (live, jobs) = (live.clone(), jobs.clone());
            move || {
                if live.load(Ordering::Acquire) {
                    let _ = jobs.send(Job::Rebind);
                }
            }
        };
        let (tell_added, tell_removed) = (tell.clone(), tell);
        let done = enumerated.clone();
        watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
            move |_, _| {
                if enumerated.load(Ordering::Acquire) {
                    tell_added();
                }
                Ok(())
            },
        ))?;
        watcher.Removed(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, _| {
                tell_removed();
                Ok(())
            }),
        )?;
        // A radio's properties changing is no arrival or departure; the handler is there because a watcher is meant to
        // have its Added, Updated and Removed handlers.
        watcher.Updated(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, _| Ok(())),
        )?;
        watcher.EnumerationCompleted(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(
            move |_, _| {
                done.store(true, Ordering::Release);
                Ok(())
            },
        ))?;
        watcher.Start()?;
        Ok(Self { watcher, live })
    }
}

impl Drop for Arrivals {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        let _ = self.watcher.Stop();
    }
}
