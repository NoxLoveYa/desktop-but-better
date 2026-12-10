//! `radios` and `radio on|off` (docs/status-items-extra.md 5.1, check B1).

use std::time::Instant;

use windows::Devices::Bluetooth::BluetoothAdapter;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};

pub fn state_name(s: RadioState) -> &'static str {
    match s {
        RadioState::On => "On",
        RadioState::Off => "Off",
        RadioState::Disabled => "Disabled",
        RadioState::Unknown => "Unknown",
        _ => "?",
    }
}

pub fn access_name(s: RadioAccessStatus) -> &'static str {
    match s {
        RadioAccessStatus::Allowed => "Allowed",
        RadioAccessStatus::DeniedByUser => "DeniedByUser",
        RadioAccessStatus::DeniedBySystem => "DeniedBySystem",
        RadioAccessStatus::Unspecified => "Unspecified",
        _ => "?",
    }
}

fn kind_name(k: RadioKind) -> &'static str {
    match k {
        RadioKind::Bluetooth => "Bluetooth",
        RadioKind::WiFi => "WiFi",
        RadioKind::MobileBroadband => "MobileBroadband",
        RadioKind::FM => "FM",
        _ => "Other",
    }
}

/// The default adapter's radio (docs 5.1: `BluetoothAdapter::GetDefaultAsync` then `GetRadioAsync`).
pub fn default_radio() -> Result<Radio, String> {
    let adapter = BluetoothAdapter::GetDefaultAsync()
        .and_then(|op| op.join())
        .map_err(|e| format!("BluetoothAdapter::GetDefaultAsync: {e}"))?;
    adapter
        .GetRadioAsync()
        .and_then(|op| op.join())
        .map_err(|e| format!("GetRadioAsync: {e}"))
}

fn print_adapter() {
    let t = Instant::now();
    let adapter = match BluetoothAdapter::GetDefaultAsync().and_then(|op| op.join()) {
        Ok(a) => a,
        Err(e) => {
            say!(
                "BluetoothAdapter::GetDefaultAsync: {e} (no adapter: the bar item would be hidden)"
            );
            return;
        }
    };
    say!(
        "default adapter in {} ms: id {:?} address {:#014x} classic {:?} LE {:?} central role {:?} peripheral role {:?}",
        t.elapsed().as_millis(),
        adapter.DeviceId().map(|s| s.to_string()).unwrap_or_default(),
        adapter.BluetoothAddress().unwrap_or(0),
        adapter.IsClassicSupported(),
        adapter.IsLowEnergySupported(),
        adapter.IsCentralRoleSupported(),
        adapter.IsPeripheralRoleSupported(),
    );
}

fn print_radios() {
    let t = Instant::now();
    match Radio::GetRadiosAsync().and_then(|op| op.join()) {
        Ok(list) => {
            say!(
                "Radio::GetRadiosAsync: {} radios in {} ms",
                list.Size().unwrap_or(0),
                t.elapsed().as_millis()
            );
            for r in list {
                say!(
                    "  {:?} kind {} state {}",
                    r.Name().map(|s| s.to_string()).unwrap_or_default(),
                    r.Kind().map(kind_name).unwrap_or("?"),
                    r.State().map(state_name).unwrap_or("?"),
                );
            }
        }
        Err(e) => say!("Radio::GetRadiosAsync: {e}"),
    }
}

pub fn run_list() -> Result<(), String> {
    print_adapter();
    print_radios();
    match default_radio() {
        Ok(r) => say!(
            "adapter.GetRadioAsync: {:?} kind {} state {}",
            r.Name().map(|s| s.to_string()).unwrap_or_default(),
            r.Kind().map(kind_name).unwrap_or("?"),
            r.State().map(state_name).unwrap_or("?"),
        ),
        Err(e) => say!("{e}"),
    }
    say!(
        "Radio::GetDeviceSelector: {}",
        Radio::GetDeviceSelector()
            .map(|s| s.to_string())
            .unwrap_or_default()
    );
    let t = Instant::now();
    match Radio::RequestAccessAsync().and_then(|op| op.join()) {
        Ok(s) => say!(
            "Radio::RequestAccessAsync: {} in {} ms (B1: expected Allowed)",
            access_name(s),
            t.elapsed().as_millis()
        ),
        Err(e) => say!("Radio::RequestAccessAsync: {e}"),
    }
    Ok(())
}

pub fn run_set(on: bool) -> Result<(), String> {
    let radio = default_radio()?;
    let before = radio.State().map(state_name).unwrap_or("?");
    let access = Radio::RequestAccessAsync()
        .and_then(|op| op.join())
        .map_err(|e| format!("RequestAccessAsync: {e}"))?;
    say!("access {}; state before {before}", access_name(access));
    let want = if on { RadioState::On } else { RadioState::Off };
    let t = Instant::now();
    let status = radio
        .SetStateAsync(want)
        .and_then(|op| op.join())
        .map_err(|e| format!("SetStateAsync: {e}"))?;
    say!(
        "SetStateAsync({}) -> {} in {} ms; state now {}",
        state_name(want),
        access_name(status),
        t.elapsed().as_millis(),
        radio.State().map(state_name).unwrap_or("?"),
    );
    Ok(())
}
