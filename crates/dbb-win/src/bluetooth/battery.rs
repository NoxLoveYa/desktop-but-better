//! A device's battery (docs/status-items-extra.md 5.3, owner decision D5). Read only while the popover is open.
//!
//! 1. The headset's hands-free battery report: the device property `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` (a byte,
//!    0..100) on a devnode of the device's container. This key is not in the SDK headers; it is what Windows' own
//!    Settings shows. Read only, nothing is written.
//! 2. The GATT Battery Service of an LE device, cached: it sends nothing over the air.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use windows::{
    core::{IInspectable, HSTRING},
    Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristicUuids, GattDeviceService, GattServiceUuids,
    },
    Devices::Bluetooth::{BluetoothCacheMode, BluetoothLEDevice},
    Devices::Enumeration::{
        DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
    },
    Foundation::TypedEventHandler,
    Storage::Streams::DataReader,
};

use super::devices::{as_u32, hstrings};
use super::state::battery_of;
use super::Job;

/// The property key of the headset's battery level.
const KEY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

/// The filter for the devnodes of one container.
pub(super) fn container_aqs(container: &str) -> String {
    format!("System.Devices.ContainerId:=\"{container}\"")
}

/// The battery level in a property map's lookup, `None` when absent or out of range.
fn level_in(get: impl Fn(&str) -> Option<IInspectable>) -> Option<u8> {
    get(KEY).and_then(|v| as_u32(&v)).and_then(battery_of)
}

/// Watches the devnodes of one device's container for the battery property: `Added` brings the first value, `Updated`
/// a new level. Dropped when the popover closes.
pub(super) struct BatteryWatch {
    watcher: DeviceWatcher,
    live: Arc<AtomicBool>,
}

impl BatteryWatch {
    pub(super) fn start(
        id: &str,
        container: &str,
        jobs: &Sender<Job>,
    ) -> windows::core::Result<Self> {
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &HSTRING::from(container_aqs(container)),
            &hstrings(&[KEY]),
            DeviceInformationKind::Device,
        )?;
        let live = Arc::new(AtomicBool::new(true));
        let send = |live: &Arc<AtomicBool>| {
            let (live, jobs, id) = (live.clone(), jobs.clone(), id.to_string());
            move |level: u8| {
                if live.load(Ordering::Acquire) {
                    let _ = jobs.send(Job::Battery {
                        id: id.clone(),
                        level: Some(level),
                    });
                }
            }
        };
        let tell = send(&live);
        watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
            move |_, info| {
                let props = info.as_ref().and_then(|i| i.Properties().ok());
                let get = |key: &str| props.as_ref()?.Lookup(&HSTRING::from(key)).ok();
                if let Some(level) = level_in(get) {
                    tell(level);
                }
                Ok(())
            },
        ))?;
        let tell = send(&live);
        watcher.Updated(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
                let props = update.as_ref().and_then(|u| u.Properties().ok());
                let get = |key: &str| props.as_ref()?.Lookup(&HSTRING::from(key)).ok();
                if let Some(level) = level_in(get) {
                    tell(level);
                }
                Ok(())
            }),
        )?;
        // Registered although nothing is done with it: a watcher is meant to have its three handlers, and a devnode of the
        // container that leaves has no level to report.
        watcher.Removed(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, _| Ok(())),
        )?;
        watcher.Start()?;
        Ok(Self { watcher, live })
    }
}

impl Drop for BatteryWatch {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        let _ = self.watcher.Stop();
    }
}

/// The cached GATT battery level of a connected LE device. `None`: no Battery Service is visible (a HID-over-GATT
/// device may keep it for the system's driver), nothing cached, or a value out of range.
pub(super) fn gatt_level(id: &str) -> Option<u8> {
    let device = BluetoothLEDevice::FromIdAsync(&HSTRING::from(id))
        .and_then(|op| op.join())
        .ok()?;
    let level = read_level(&device);
    let _ = device.Close();
    level
}

fn read_level(device: &BluetoothLEDevice) -> Option<u8> {
    let services = device
        .GetGattServicesForUuidWithCacheModeAsync(
            GattServiceUuids::Battery().ok()?,
            BluetoothCacheMode::Cached,
        )
        .and_then(|op| op.join())
        .ok()?;
    let mut found = None;
    for service in services.Services().ok()? {
        found = found.or_else(|| service_level(&service));
        // A service holds the device's GATT session open until it is closed.
        let _ = service.Close();
    }
    found
}

/// The battery level one Battery Service has cached.
fn service_level(service: &GattDeviceService) -> Option<u8> {
    let found = service
        .GetCharacteristicsForUuidWithCacheModeAsync(
            GattCharacteristicUuids::BatteryLevel().ok()?,
            BluetoothCacheMode::Cached,
        )
        .and_then(|op| op.join())
        .ok();
    for characteristic in found
        .and_then(|c| c.Characteristics().ok())
        .into_iter()
        .flatten()
    {
        let read = characteristic
            .ReadValueWithCacheModeAsync(BluetoothCacheMode::Cached)
            .and_then(|op| op.join())
            .ok()?;
        let byte = DataReader::FromBuffer(&read.Value().ok()?)
            .and_then(|reader| reader.ReadByte())
            .ok()?;
        if let Some(level) = battery_of(u32::from(byte)) {
            return Some(level);
        }
    }
    None
}
