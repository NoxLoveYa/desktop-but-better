//! Reading device properties: WinRT hands them out as `IInspectable` holding an `IPropertyValue`.

use windows::core::{IInspectable, Interface, GUID, HSTRING};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::{IPropertyValue, PropertyType};

/// The text of a property value, or its type name when it is one this spike does not decode.
pub fn fmt(v: &IInspectable) -> String {
    let Ok(pv) = v.cast::<IPropertyValue>() else {
        return "<not a property value>".into();
    };
    let Ok(t) = pv.Type() else {
        return "<no type>".into();
    };
    let text = match t {
        PropertyType::UInt8 => pv.GetUInt8().map(|x| format!("{x} (u8)")),
        PropertyType::Int16 => pv.GetInt16().map(|x| format!("{x} (i16)")),
        PropertyType::UInt16 => pv.GetUInt16().map(|x| format!("{x} (u16)")),
        PropertyType::Int32 => pv.GetInt32().map(|x| format!("{x} (i32)")),
        PropertyType::UInt32 => pv.GetUInt32().map(|x| format!("{x} (u32)")),
        PropertyType::Int64 => pv.GetInt64().map(|x| format!("{x} (i64)")),
        PropertyType::UInt64 => pv.GetUInt64().map(|x| format!("{x:#x} (u64)")),
        PropertyType::Boolean => pv.GetBoolean().map(|x| x.to_string()),
        PropertyType::String => pv.GetString().map(|x| format!("{x:?}")),
        PropertyType::Guid => pv.GetGuid().map(|x| guid_text(&x)),
        other => return format!("<type {}>", other.0),
    };
    text.unwrap_or_else(|e| format!("<{e}>"))
}

/// Any integer property as `u32`.
pub fn as_u32(v: &IInspectable) -> Option<u32> {
    let pv = v.cast::<IPropertyValue>().ok()?;
    match pv.Type().ok()? {
        PropertyType::UInt8 => pv.GetUInt8().ok().map(u32::from),
        PropertyType::UInt16 => pv.GetUInt16().ok().map(u32::from),
        PropertyType::UInt32 => pv.GetUInt32().ok(),
        PropertyType::Int16 => pv.GetInt16().ok().and_then(|x| u32::try_from(x).ok()),
        PropertyType::Int32 => pv.GetInt32().ok().and_then(|x| u32::try_from(x).ok()),
        PropertyType::UInt64 => pv.GetUInt64().ok().and_then(|x| u32::try_from(x).ok()),
        PropertyType::Int64 => pv.GetInt64().ok().and_then(|x| u32::try_from(x).ok()),
        _ => None,
    }
}

pub fn as_bool(v: &IInspectable) -> Option<bool> {
    v.cast::<IPropertyValue>().ok()?.GetBoolean().ok()
}

pub fn as_guid(v: &IInspectable) -> Option<GUID> {
    v.cast::<IPropertyValue>().ok()?.GetGuid().ok()
}

/// A GUID the way AQS and the shell write it: lower case, in braces.
pub fn guid_text(g: &GUID) -> String {
    format!("{{{g:?}}}").to_lowercase()
}

/// One property of a device, `None` when the key is absent or empty.
pub fn get(info: &DeviceInformation, key: &str) -> Option<IInspectable> {
    info.Properties().ok()?.Lookup(&HSTRING::from(key)).ok()
}
