//! What the popover needs to know of an endpoint (`docs/audio-items.md` 3.1, 7.1): the id, the names, the kind from
//! the form factor and the enumerator, and the two default roles. The two functions that decide something
//! ([`kind_of`], [`label_of`]) are pure; [`describe`] reads the properties from the system.

use windows::core::{Interface, PCWSTR};
use windows::Win32::{
    Devices::FunctionDiscovery::{
        PKEY_DeviceInterface_FriendlyName, PKEY_Device_DeviceDesc, PKEY_Device_EnumeratorName,
        PKEY_Device_FriendlyName,
    },
    Foundation::PROPERTYKEY,
    Media::Audio::{
        eCapture, eRender, IMMDevice, IMMDeviceEnumerator, IMMEndpoint,
        PKEY_AudioEndpoint_FormFactor,
    },
    System::Com::{
        CoTaskMemFree,
        StructuredStorage::{PropVariantToStringAlloc, PropVariantToUInt32},
        STGM_READ,
    },
    UI::Shell::PropertiesSystem::IPropertyStore,
};

use super::Device;

/// What kind of endpoint a device is, for its glyph and for the sort order of the list (the variants are in that order).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeviceKind {
    Headset,
    Microphone,
    Headphones,
    Speakers,
    Display,
    Digital,
    Remote,
    Virtual,
    #[default]
    Unknown,
}

/// The side of an endpoint: the form factor means something else on each (`docs/audio-items.md` 12.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceFlow {
    Render,
    Capture,
}

/// The kind from the flow, `PKEY_AudioEndpoint_FormFactor` (`EndpointFormFactor`) and `PKEY_Device_EnumeratorName`.
/// A device enumerated by `ROOT` (a virtual cable, a streaming driver) or `SWD` (software devices such as the Sonic
/// Studio virtual mixer, one sample measured: do not extend without another measurement) is `Virtual` whatever its form
/// factor says. A missing value and `UnknownFormFactor` (10) are `Unknown`.
///
/// - Render: Speakers and LineLevel are `Speakers`; the other factors have their own variant; Microphone (4) is
///   `Unknown`.
/// - Capture: Microphone (4) is `Microphone`; Headset and Handset are `Headset`; LineLevel (a "Line In") and the
///   factors that only make sense on a render side (Speakers, Headphones, Display) are `Unknown`.
pub fn kind_of(flow: DeviceFlow, form_factor: Option<u32>, enumerator: Option<&str>) -> DeviceKind {
    if enumerator.is_some_and(|e| {
        let e = e.trim();
        e.eq_ignore_ascii_case("ROOT") || e.eq_ignore_ascii_case("SWD")
    }) {
        return DeviceKind::Virtual;
    }
    match (flow, form_factor) {
        (_, Some(5 | 6)) => DeviceKind::Headset,
        (_, Some(7 | 8)) => DeviceKind::Digital,
        (_, Some(0)) => DeviceKind::Remote,
        (DeviceFlow::Capture, Some(4)) => DeviceKind::Microphone,
        (DeviceFlow::Render, Some(3)) => DeviceKind::Headphones,
        (DeviceFlow::Render, Some(1 | 2)) => DeviceKind::Speakers,
        (DeviceFlow::Render, Some(9)) => DeviceKind::Display,
        _ => DeviceKind::Unknown,
    }
}

/// A friendly name "Speakers (Realtek(R) Audio)" split at its last " (" into the part before and the part inside the
/// closing bracket. `None` when it does not end with `)` or has no such pair.
fn split_friendly(friendly: &str) -> Option<(&str, &str)> {
    let rest = friendly.trim().strip_suffix(')')?;
    let at = rest.rfind(" (")?;
    let (before, inside) = (rest[..at].trim(), rest[at + 2..].trim());
    (!before.is_empty() && !inside.is_empty()).then_some((before, inside))
}

fn text(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// The two texts of a device row: the main text (`desc`, "Headphones" or the name the user gave) and the dimmed one
/// (`adapter`, "Arctis Nova 7"). A missing part is taken from the friendly name split at its last " (" pair; a friendly
/// name that does not split is the main text whole, with no dimmed text.
pub fn label_of(
    desc: Option<&str>,
    adapter: Option<&str>,
    friendly: &str,
) -> (String, Option<String>) {
    let split = split_friendly(friendly);
    let main = text(desc)
        .or(split.map(|(before, _)| before))
        .unwrap_or_else(|| friendly.trim());
    let dimmed = text(adapter).or(split.map(|(_, inside)| inside));
    (main.to_string(), dimmed.map(str::to_string))
}

/// The properties of an endpoint that [`describe`] reads.
#[derive(Debug, Default)]
struct Props {
    friendly: Option<String>,
    desc: Option<String>,
    adapter: Option<String>,
    form_factor: Option<u32>,
    enumerator: Option<String>,
}

fn string_of(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: plain COM calls; the string from `PropVariantToStringAlloc` is freed here.
    unsafe {
        let value = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let s = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

fn props_of(device: &IMMDevice) -> Props {
    // SAFETY: plain COM calls.
    let Some(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }).ok() else {
        return Props::default();
    };
    // SAFETY: as above.
    let form_factor = unsafe { store.GetValue(&PKEY_AudioEndpoint_FormFactor) }
        .ok()
        .and_then(|v| unsafe { PropVariantToUInt32(&v) }.ok());
    Props {
        friendly: string_of(&store, &PKEY_Device_FriendlyName),
        desc: string_of(&store, &PKEY_Device_DeviceDesc),
        adapter: string_of(&store, &PKEY_DeviceInterface_FriendlyName),
        form_factor,
        enumerator: string_of(&store, &PKEY_Device_EnumeratorName),
    }
}

/// The endpoint id string (`IMMDevice::GetId`).
pub(super) fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: `GetId` hands out a string allocated by COM, freed here.
    unsafe {
        let id = device.GetId().ok()?;
        let s = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as *const _));
        s
    }
}

/// The data flow of the endpoint `id` (`IMMEndpoint::GetDataFlow`); `None` when the enumerator has no such endpoint
/// (a removed one) or it answers nothing. Not for a notification callback: call it from the worker.
pub(super) fn flow_of(enumerator: &IMMDeviceEnumerator, id: &str) -> Option<DeviceFlow> {
    let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is a NUL-terminated string that outlives the call; plain COM calls.
    let flow = unsafe {
        let device = enumerator.GetDevice(PCWSTR(wide.as_ptr())).ok()?;
        device.cast::<IMMEndpoint>().ok()?.GetDataFlow().ok()?
    };
    if flow == eRender {
        Some(DeviceFlow::Render)
    } else if flow == eCapture {
        Some(DeviceFlow::Capture)
    } else {
        None
    }
}

/// Whether a device notification for an endpoint belongs to a worker of the side `want`. The notification's id carries
/// no flow, so a render event reaches the capture worker and the other way round. `flow`: what [`flow_of`] found. When
/// it found nothing (the endpoint is gone), the event is ours only when the worker listed that endpoint (`known`).
pub(super) fn belongs(flow: Option<DeviceFlow>, known: bool, want: DeviceFlow) -> bool {
    flow.map_or(known, |f| f == want)
}

/// The device with its names and kind. `is_default` and `is_comms` are false: the caller sets them from the roles.
pub(super) fn describe(device: &IMMDevice, id: String, flow: DeviceFlow) -> Device {
    let props = props_of(device);
    let name = props.friendly.clone().unwrap_or_else(|| id.clone());
    let (desc, adapter) = label_of(props.desc.as_deref(), props.adapter.as_deref(), &name);
    Device {
        id,
        kind: kind_of(flow, props.form_factor, props.enumerator.as_deref()),
        name,
        desc,
        adapter,
        is_default: false,
        is_comms: false,
    }
}

#[cfg(test)]
mod tests;
