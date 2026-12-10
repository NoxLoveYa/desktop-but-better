//! The paired Bluetooth devices (docs/status-items-extra.md 5.2): the AQS, its properties and the kind table.

use windows::core::{GUID, HSTRING};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows_collections::IIterable;

use crate::props;

/// Protocol ids of classic Bluetooth and Bluetooth LE.
pub const CLASSIC: &str = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
pub const LE: &str = "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}";

/// The paired filter of docs 5.2, literally. On this PC it makes Windows run a Bluetooth inquiry scan: a
/// one-shot `FindAllAsync` with it took 30 s and found nothing. Only `watch --spec` and `pairs --spec` use it.
pub fn aqs_spec() -> HSTRING {
    HSTRING::from(format!(
        "(System.Devices.Aep.ProtocolId:=\"{CLASSIC}\" OR System.Devices.Aep.ProtocolId:=\"{LE}\") AND \
         System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True"
    ))
}

/// The filter the probe uses by default: docs 5.2 plus `IssueInquiry:=False`, the clause Windows' own
/// `GetDeviceSelectorFromPairingState` selectors carry to list known devices without scanning.
pub fn aqs() -> HSTRING {
    HSTRING::from(format!("{} AND {NO_INQUIRY}", aqs_spec()))
}

pub const NO_INQUIRY: &str =
    "System.Devices.Aep.Bluetooth.IssueInquiry:=System.StructuredQueryType.Boolean#False";

pub const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
pub const CONTAINER: &str = "System.Devices.Aep.ContainerId";
pub const COD_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
pub const COD_MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
pub const APPEARANCE: &str = "System.Devices.Aep.Bluetooth.Le.Appearance";
pub const PROTOCOL: &str = "System.Devices.Aep.ProtocolId";

/// The properties of docs 5.2 (plus the protocol id, to tell classic from LE in the output).
pub const PROPS: [&str; 7] = [
    IS_CONNECTED,
    CONTAINER,
    "System.Devices.Aep.DeviceAddress",
    COD_MAJOR,
    COD_MINOR,
    APPEARANCE,
    PROTOCOL,
];

pub fn hstrings(keys: &[&str]) -> IIterable<HSTRING> {
    IIterable::<HSTRING>::from(keys.iter().map(|k| HSTRING::from(*k)).collect::<Vec<_>>())
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    Headphones,
    Keyboard,
    Mouse,
    Gamepad,
    Phone,
    Other,
}

/// The table of docs 5.2. `cod_minor` is taken as the raw Class-of-Device bits 2..7 (the table's "bits 6..7").
pub fn kind_of(cod_major: Option<u32>, cod_minor: Option<u32>, appearance: Option<u32>) -> Kind {
    match cod_major {
        Some(4) => return Kind::Headphones,
        Some(2) => return Kind::Phone,
        Some(5) => {
            let m = cod_minor.unwrap_or(0);
            return match ((m >> 6) & 3, (m >> 2) & 0xF) {
                (1, _) => Kind::Keyboard,
                (2, _) => Kind::Mouse,
                (_, 1 | 2) => Kind::Gamepad,
                _ => Kind::Other,
            };
        }
        _ => {}
    }
    match appearance {
        Some(0x03C1) => Kind::Keyboard,
        Some(0x03C2) => Kind::Mouse,
        Some(0x03C3 | 0x03C4) => Kind::Gamepad,
        Some(a) if a >> 6 == 0x25 => Kind::Headphones,
        _ => Kind::Other,
    }
}

pub struct Paired {
    pub id: String,
    pub name: String,
    pub connected: Option<bool>,
    pub container: Option<GUID>,
    pub protocol: String,
    pub major: Option<u32>,
    pub minor: Option<u32>,
    pub appearance: Option<u32>,
    pub info: DeviceInformation,
}

impl Paired {
    pub fn from_info(info: &DeviceInformation) -> Paired {
        let get = |k| props::get(info, k);
        Paired {
            id: info.Id().map(|s| s.to_string()).unwrap_or_default(),
            name: info.Name().map(|s| s.to_string()).unwrap_or_default(),
            connected: get(IS_CONNECTED).and_then(|v| props::as_bool(&v)),
            container: get(CONTAINER).and_then(|v| props::as_guid(&v)),
            protocol: get(PROTOCOL)
                .and_then(|v| props::as_guid(&v))
                .map(|g| props::guid_text(&g))
                .unwrap_or_default(),
            major: get(COD_MAJOR).and_then(|v| props::as_u32(&v)),
            minor: get(COD_MINOR).and_then(|v| props::as_u32(&v)),
            appearance: get(APPEARANCE).and_then(|v| props::as_u32(&v)),
            info: info.clone(),
        }
    }

    pub fn is_le(&self) -> bool {
        self.protocol == LE
    }

    /// One line: name, link, kind from the table (and from the minor field shifted, in case Windows gives it
    /// without the two low bits), raw values.
    pub fn describe(&self) -> String {
        let shifted = self.minor.map(|m| m << 2);
        format!(
            "{:?} {} connected {:?} cod major {:?} minor {:?} appearance {:?} kind {:?} (minor shifted <<2: {:?}) container {} id {}",
            self.name,
            if self.is_le() { "LE" } else if self.protocol == CLASSIC { "classic" } else { "protocol?" },
            self.connected,
            self.major,
            self.minor,
            self.appearance.map(|a| format!("{a:#06x}")),
            kind_of(self.major, self.minor, self.appearance),
            kind_of(self.major, shifted, self.appearance),
            self.container.map(|g| props::guid_text(&g)).unwrap_or_else(|| "-".into()),
            self.id,
        )
    }
}

/// Every paired device now (a one-shot `FindAllAsync`; `extra` adds properties to the standard set).
pub fn find_paired(extra: &[&str]) -> Result<Vec<Paired>, String> {
    let keys: Vec<&str> = PROPS.iter().chain(extra).copied().collect();
    let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &aqs(),
        &hstrings(&keys),
        DeviceInformationKind::AssociationEndpoint,
    )
    .and_then(|op| op.join())
    .map_err(|e| format!("FindAllAsync: {e}"))?;
    Ok(all.into_iter().map(|i| Paired::from_info(&i)).collect())
}

/// The first paired device whose name contains `name` (case-insensitive).
pub fn find_by_name(name: &str) -> Result<Paired, String> {
    let wanted = name.to_lowercase();
    let all = find_paired(&[])?;
    let names: Vec<String> = all.iter().map(|p| p.name.clone()).collect();
    all.into_iter()
        .find(|p| p.name.to_lowercase().contains(&wanted))
        .ok_or_else(|| format!("no paired device named like {name:?}; paired: {names:?}"))
}

#[cfg(test)]
mod tests;
