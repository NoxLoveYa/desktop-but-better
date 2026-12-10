//! Connect and disconnect for Bluetooth audio devices (docs/status-items-extra.md 5.4), through the Bluetooth audio
//! driver's KS property set `KSPROPSETID_BtAudio` (`KSPROPERTY_ONESHOT_RECONNECT` and `KSPROPERTY_ONESHOT_DISCONNECT`,
//! documented for Bluetooth audio drivers; Windows' own Sound settings use it). The audio endpoints of a paired device
//! share its container id; each endpoint leads through its device topology to the KS filter that takes the request.

use windows::{
    core::{Interface, PCWSTR, PWSTR},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_ContainerId,
        Foundation::PROPERTYKEY,
        Media::{
            Audio::{
                eAll, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IPart, MMDeviceEnumerator,
                DEVICE_STATE, DEVICE_STATEMASK_ALL,
            },
            KernelStreaming::{
                IKsControl, KSPROPSETID_BtAudio, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0,
                KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET,
            },
        },
        System::Com::{
            CoCreateInstance, CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc,
            CLSCTX_ALL, STGM_READ,
        },
    },
};

/// A string COM allocated, copied and freed.
fn take_text(p: PWSTR) -> String {
    // SAFETY: a string allocated by COM (`GetId`, `PropVariantToStringAlloc`), freed here after the copy.
    unsafe {
        let text = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        text
    }
}

fn text_of(device: &IMMDevice, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: plain COM calls; the string is freed by `take_text`.
    unsafe {
        let value = device
            .OpenPropertyStore(STGM_READ)
            .ok()?
            .GetValue(key)
            .ok()?;
        PropVariantToStringAlloc(&value).ok().map(take_text)
    }
}

/// Every audio endpoint, in any state (a disconnected headset's endpoints are unplugged), with its container id as
/// text (lower case, in braces).
fn endpoints() -> Result<(IMMDeviceEnumerator, Vec<(String, IMMDevice)>), String> {
    // SAFETY: plain COM calls on a thread in the multithreaded apartment.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let list = enumerator
            .EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL))
            .map_err(|e| format!("EnumAudioEndpoints: {e}"))?;
        let count = list.GetCount().map_err(|e| e.to_string())?;
        let out = (0..count)
            .filter_map(|i| list.Item(i).ok())
            .filter_map(|device| {
                let container = text_of(&device, &PKEY_Device_ContainerId)?;
                Some((container.to_lowercase(), device))
            })
            .collect();
        Ok((enumerator, out))
    }
}

/// For each container id: whether an audio endpoint belongs to it (the device is an audio device). One enumeration.
pub(super) fn has_endpoints(containers: &[Option<&str>]) -> Vec<bool> {
    let Ok((_, all)) = endpoints() else {
        return vec![false; containers.len()];
    };
    containers
        .iter()
        .map(|c| c.is_some_and(|c| all.iter().any(|(theirs, _)| theirs == c)))
        .collect()
}

/// The KS filter's device id behind an endpoint.
fn filter_id(endpoint: &IMMDevice) -> Result<String, String> {
    // SAFETY: plain COM calls; every interface is owned by this scope.
    unsafe {
        let topology: IDeviceTopology = endpoint
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IDeviceTopology: {e}"))?;
        let part: IPart = topology
            .GetConnector(0)
            .and_then(|c| c.GetConnectedTo())
            .and_then(|other| other.cast())
            .map_err(|e| format!("connector: {e}"))?;
        part.GetTopologyObject()
            .and_then(|filter| filter.GetDeviceId())
            .map(take_text)
            .map_err(|e| format!("filter id: {e}"))
    }
}

/// `KsProperty` of the Bluetooth audio set on one filter.
fn ks_call(enumerator: &IMMDeviceEnumerator, filter: &str, id: i32) -> Result<(), String> {
    let wide: Vec<u16> = filter.encode_utf16().chain(Some(0)).collect();
    let property = KSIDENTIFIER {
        Anonymous: KSIDENTIFIER_0 {
            Anonymous: KSIDENTIFIER_0_0 {
                Set: KSPROPSETID_BtAudio,
                Id: id as u32,
                Flags: KSPROPERTY_TYPE_GET,
            },
        },
    };
    let mut returned = 0u32;
    // SAFETY: `wide` is NUL terminated; the property and `returned` outlive the call; no data buffer is passed.
    unsafe {
        let device = enumerator
            .GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("filter device: {e}"))?;
        let control: IKsControl = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IKsControl: {e}"))?;
        control
            .KsProperty(
                &property,
                size_of::<KSIDENTIFIER>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
            )
            .map_err(|e| format!("KsProperty: {e}"))
    }
}

/// Asks the audio driver of the device with `container` to connect (or disconnect) it. `Ok` when at least one filter
/// took the request; the result is the watcher's `IsConnected` flipping, not this call.
pub(super) fn switch(container: &str, connect: bool) -> Result<(), String> {
    let (enumerator, all) = endpoints()?;
    let mut filters: Vec<String> = Vec::new();
    for (theirs, endpoint) in &all {
        if theirs != container {
            continue;
        }
        if let Ok(filter) = filter_id(endpoint) {
            if !filters.contains(&filter) {
                filters.push(filter);
            }
        }
    }
    if filters.is_empty() {
        return Err("no audio filter for the device".into());
    }
    let id = if connect {
        KSPROPERTY_ONESHOT_RECONNECT.0
    } else {
        KSPROPERTY_ONESHOT_DISCONNECT.0
    };
    // A2DP and HFP often have a filter each: all get the request.
    let results: Vec<Result<(), String>> = filters
        .iter()
        .map(|filter| ks_call(&enumerator, filter, id))
        .collect();
    if results.iter().any(Result::is_ok) {
        return Ok(());
    }
    results.into_iter().next().unwrap_or(Ok(()))
}
