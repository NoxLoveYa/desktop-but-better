//! Property reads of an endpoint (`IMMDevice`), as plain strings and numbers.

use windows::{
    core::GUID,
    Win32::{
        Devices::FunctionDiscovery::{
            PKEY_DeviceInterface_FriendlyName, PKEY_Device_DeviceDesc, PKEY_Device_EnumeratorName,
            PKEY_Device_FriendlyName,
        },
        Foundation::PROPERTYKEY,
        Media::Audio::{IMMDevice, DEVICE_STATE},
        System::Com::{
            CoTaskMemFree,
            StructuredStorage::{PropVariantToStringAlloc, PropVariantToUInt32},
            STGM_READ,
        },
        UI::Shell::PropertiesSystem::IPropertyStore,
    },
};

/// `PKEY_AudioEndpoint_FormFactor` (mmdeviceapi.h): `{1da5d803-d492-4edd-8c23-e0c0ffee7f0e}, 0`. The `windows` crate
/// has no constant for it.
const PKEY_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};

/// What the popover needs to know of one endpoint.
pub struct Facts {
    pub id: String,
    pub state: DEVICE_STATE,
    pub friendly: Option<String>,
    pub desc: Option<String>,
    pub interface: Option<String>,
    pub enumerator: Option<String>,
    /// `EndpointFormFactor`, `None` when the property is missing.
    pub form_factor: Option<u32>,
}

impl Facts {
    pub fn read(device: &IMMDevice) -> Self {
        // SAFETY: plain COM calls; the string from `GetId` is freed here.
        let (id, state, store) = unsafe {
            let id = device.GetId().ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            });
            (
                id.unwrap_or_default(),
                device.GetState().unwrap_or_default(),
                device.OpenPropertyStore(STGM_READ).ok(),
            )
        };
        let text = |key: &PROPERTYKEY| store.as_ref().and_then(|s| string(s, key));
        Self {
            id,
            state,
            friendly: text(&PKEY_Device_FriendlyName),
            desc: text(&PKEY_Device_DeviceDesc),
            interface: text(&PKEY_DeviceInterface_FriendlyName),
            enumerator: text(&PKEY_Device_EnumeratorName),
            form_factor: store.as_ref().and_then(|s| number(s, &PKEY_FORM_FACTOR)),
        }
    }
}

fn string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: the string from `PropVariantToStringAlloc` is freed here.
    unsafe {
        let value = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

fn number(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    // SAFETY: plain calls on a value we own.
    unsafe {
        let value = store.GetValue(key).ok()?;
        PropVariantToUInt32(&value).ok()
    }
}

/// The `EndpointFormFactor` names (mmdeviceapi.h).
pub fn form_factor_name(value: Option<u32>) -> String {
    match value {
        None => "(missing)".to_string(),
        Some(0) => "RemoteNetworkDevice(0)".to_string(),
        Some(1) => "Speakers(1)".to_string(),
        Some(2) => "LineLevel(2)".to_string(),
        Some(3) => "Headphones(3)".to_string(),
        Some(4) => "Microphone(4)".to_string(),
        Some(5) => "Headset(5)".to_string(),
        Some(6) => "Handset(6)".to_string(),
        Some(7) => "UnknownDigitalPassthrough(7)".to_string(),
        Some(8) => "SPDIF(8)".to_string(),
        Some(9) => "DigitalAudioDisplayDevice(9)".to_string(),
        Some(10) => "UnknownFormFactor(10)".to_string(),
        Some(n) => format!("?({n})"),
    }
}

/// The `DEVICE_STATE_*` flags as one word.
pub fn state_name(state: DEVICE_STATE) -> &'static str {
    match state.0 {
        1 => "ACTIVE",
        2 => "DISABLED",
        4 => "NOTPRESENT",
        8 => "UNPLUGGED",
        _ => "?",
    }
}
