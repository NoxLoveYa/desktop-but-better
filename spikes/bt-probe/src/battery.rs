//! `bt-probe battery` (docs/status-items-extra.md 5.3, checks B4, B5): for each connected paired device, the
//! undocumented battery property on every devnode of its container, then the cached GATT battery value.
//! Reads only; the GATT calls use the cache and send nothing over the air.

use std::time::Instant;

use windows::core::{GUID, HSTRING};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicUuids, GattCommunicationStatus, GattServiceUuids,
};
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Storage::Streams::DataReader;

use crate::devices::{self, Paired};
use crate::props;

/// The property key of docs 5.3 (1): the headset's HFP battery level, 0..100.
pub const BATTERY_KEY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

pub fn run() -> Result<(), String> {
    let t = Instant::now();
    let all = devices::find_paired(&[BATTERY_KEY])?;
    say!(
        "{} paired devices ({} ms)",
        all.len(),
        t.elapsed().as_millis()
    );
    for p in &all {
        say!("  paired: {}", p.describe());
    }
    let connected: Vec<&Paired> = all.iter().filter(|p| p.connected == Some(true)).collect();
    say!("{} connected", connected.len());
    for p in connected {
        say!(
            "== {:?} ({})",
            p.name,
            if p.is_le() { "LE" } else { "classic" }
        );
        match props::get(&p.info, BATTERY_KEY) {
            Some(v) => say!(
                "  battery property on the association endpoint itself: {}",
                props::fmt(&v)
            ),
            None => say!("  battery property on the association endpoint itself: absent"),
        }
        match p.container {
            Some(c) => property_on_container(&c),
            None => say!("  no container id: devnodes not searched"),
        }
        if p.is_le() {
            gatt_battery(&p.id);
        } else {
            say!("  GATT: skipped (classic device; BluetoothLEDevice needs an LE id)");
        }
    }
    Ok(())
}

/// Docs 5.3 (1): every devnode of the container, with the property when it has one.
fn property_on_container(container: &GUID) {
    let aqs = HSTRING::from(format!(
        "System.Devices.ContainerId:=\"{}\"",
        props::guid_text(container)
    ));
    let t = Instant::now();
    let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &aqs,
        &devices::hstrings(&[BATTERY_KEY]),
        DeviceInformationKind::Device,
    )
    .and_then(|op| op.join());
    let list = match found {
        Ok(l) => l,
        Err(e) => {
            say!("  container search failed: {e}");
            return;
        }
    };
    say!(
        "  {} devnodes in the container ({} ms):",
        list.Size().unwrap_or(0),
        t.elapsed().as_millis()
    );
    let mut hits = 0;
    for d in list {
        let value = props::get(&d, BATTERY_KEY);
        hits += usize::from(value.is_some());
        say!(
            "    devnode {:?} battery {} id {}",
            d.Name().unwrap_or_default().to_string(),
            value
                .map(|v| props::fmt(&v))
                .unwrap_or_else(|| "absent".into()),
            d.Id().unwrap_or_default()
        );
    }
    say!("  B4 (property): {hits} devnode(s) carry a value");
}

fn status_name(s: GattCommunicationStatus) -> &'static str {
    match s {
        GattCommunicationStatus::Success => "Success",
        GattCommunicationStatus::Unreachable => "Unreachable",
        GattCommunicationStatus::ProtocolError => "ProtocolError",
        GattCommunicationStatus::AccessDenied => "AccessDenied",
        _ => "?",
    }
}

/// Docs 5.3 (2): Battery Service, Battery Level characteristic, one cached read.
fn gatt_battery(id: &str) {
    let t = Instant::now();
    let device = match BluetoothLEDevice::FromIdAsync(&HSTRING::from(id)).and_then(|op| op.join()) {
        Ok(d) => d,
        Err(e) => {
            say!("  GATT: FromIdAsync failed: {e}");
            return;
        }
    };
    say!("  GATT: device opened in {} ms", t.elapsed().as_millis());
    read_level(&device);
    let _ = device.Close();
}

fn read_level(device: &BluetoothLEDevice) {
    let svc = GattServiceUuids::Battery()
        .and_then(|u| {
            device.GetGattServicesForUuidWithCacheModeAsync(u, BluetoothCacheMode::Cached)
        })
        .and_then(|op| op.join());
    let svc = match svc {
        Ok(s) => s,
        Err(e) => return say!("  GATT: service query failed: {e}"),
    };
    let n = svc.Services().and_then(|s| s.Size()).unwrap_or(0);
    say!(
        "  GATT: battery service query {} ({n} services)",
        svc.Status().map(status_name).unwrap_or("?")
    );
    for service in svc.Services().into_iter().flatten() {
        let ch = GattCharacteristicUuids::BatteryLevel()
            .and_then(|u| {
                service.GetCharacteristicsForUuidWithCacheModeAsync(u, BluetoothCacheMode::Cached)
            })
            .and_then(|op| op.join());
        let Ok(ch) = ch else {
            say!("  GATT: characteristic query failed");
            continue;
        };
        let count = ch.Characteristics().and_then(|c| c.Size()).unwrap_or(0);
        say!(
            "  GATT: characteristic query {} ({count} found)",
            ch.Status().map(status_name).unwrap_or("?")
        );
        for c in ch.Characteristics().into_iter().flatten() {
            read_one(&c);
        }
    }
    if n == 0 {
        say!("  B5: no Battery Service visible (HID-over-GATT devices may keep it for the system's driver)");
    }
}

fn read_one(c: &windows::Devices::Bluetooth::GenericAttributeProfile::GattCharacteristic) {
    let t = Instant::now();
    let read = c
        .ReadValueWithCacheModeAsync(BluetoothCacheMode::Cached)
        .and_then(|op| op.join());
    let r = match read {
        Ok(r) => r,
        Err(e) => return say!("  GATT: ReadValue failed: {e}"),
    };
    let status = r.Status().map(status_name).unwrap_or("?");
    let level = r
        .Value()
        .and_then(|b| DataReader::FromBuffer(&b))
        .and_then(|rd| rd.ReadByte());
    match level {
        Ok(b) => say!(
            "  GATT: cached read {status}: level {b} ({} ms) B5 ok",
            t.elapsed().as_millis()
        ),
        Err(e) => say!("  GATT: cached read {status}: no value ({e})"),
    }
}
