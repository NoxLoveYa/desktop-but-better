//! `bt-probe pairs [--spec]`: one-shot `FindAllAsync` with several AQS forms, to see which one lists the paired
//! devices and how long each takes (read only). `--spec` adds the literal AQS of docs 5.2, which makes Windows
//! run a Bluetooth inquiry scan (30 s on the first PC tried; audio may stutter), so it is opt-in.

use std::time::Instant;

use windows::core::HSTRING;
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};

use crate::devices::{self, Paired};

fn try_filter(label: &str, aqs: &HSTRING, kind: DeviceInformationKind) {
    let t = Instant::now();
    let r = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        aqs,
        &devices::hstrings(&devices::PROPS),
        kind,
    )
    .and_then(|op| op.join());
    match r {
        Ok(list) => {
            say!(
                "{label}: {} found in {} ms",
                list.Size().unwrap_or(0),
                t.elapsed().as_millis()
            );
            for i in list {
                say!("    {}", Paired::from_info(&i).describe());
            }
        }
        Err(e) => say!("{label}: error {e} after {} ms", t.elapsed().as_millis()),
    }
}

fn selector(classic: bool) -> Result<HSTRING, String> {
    if classic {
        BluetoothDevice::GetDeviceSelectorFromPairingState(true)
    } else {
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
    }
    .map_err(|e| e.to_string())
}

pub fn run(with_spec: bool) -> Result<(), String> {
    let kind = DeviceInformationKind::AssociationEndpoint;
    say!("probe AQS: {}", devices::aqs());
    try_filter(
        "probe AQS (paired, no inquiry), AssociationEndpoint",
        &devices::aqs(),
        kind,
    );
    // Windows' own selectors (they carry `IssueInquiry:=False`), as AEP queries and joined with OR.
    let (classic, le) = (selector(true)?, selector(false)?);
    say!("API selector classic: {classic}");
    say!("API selector LE: {le}");
    let joined = HSTRING::from(format!("({classic}) OR ({le})"));
    try_filter(
        "API selectors joined with OR, AssociationEndpoint",
        &joined,
        kind,
    );
    try_filter(
        "API selector classic, DeviceInterface",
        &classic,
        DeviceInformationKind::DeviceInterface,
    );
    try_filter(
        "API selector LE, DeviceInterface",
        &le,
        DeviceInformationKind::DeviceInterface,
    );
    if with_spec {
        say!("--spec: the literal AQS of docs 5.2 follows; it can start an inquiry scan");
        try_filter("spec AQS, AssociationEndpoint", &devices::aqs_spec(), kind);
    }
    Ok(())
}
