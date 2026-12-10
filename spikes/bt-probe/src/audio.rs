//! `bt-probe connect|disconnect <name>` (docs/status-items-extra.md 5.4, check B6): the Bluetooth audio driver's
//! KS property set. Walks the paired device's audio endpoints to their KS filters and sends
//! `KSPROPERTY_ONESHOT_RECONNECT` (0) or `KSPROPERTY_ONESHOT_DISCONNECT` (1). Prints every step's result.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{IInspectable, Interface, PCWSTR};
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_ContainerId;
use windows::Win32::Media::Audio::{
    eAll, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IPart, MMDeviceEnumerator, DEVICE_STATE,
    DEVICE_STATEMASK_ALL,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSPROPSETID_BtAudio, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0,
    KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

use crate::devices::{self, Paired};
use crate::props;

struct Endpoint {
    device: IMMDevice,
    id: String,
    name: String,
    state: u32,
}

fn pwstr_text(p: windows::core::PWSTR) -> String {
    // SAFETY: a string allocated by COM, freed here after the copy.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn prop_text(device: &IMMDevice, key: &windows::Win32::Foundation::PROPERTYKEY) -> Option<String> {
    // SAFETY: plain COM calls; the string from `PropVariantToStringAlloc` is freed in `pwstr_text`.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        Some(pwstr_text(text))
    }
}

/// Docs 5.4 steps 1 and 2: every endpoint (any state) whose container id equals the device's.
fn endpoints_of(en: &IMMDeviceEnumerator, container: &str) -> Result<Vec<Endpoint>, String> {
    // SAFETY: plain COM calls on an initialised thread.
    let list = unsafe { en.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATEMASK_ALL)) }
        .map_err(|e| format!("EnumAudioEndpoints: {e}"))?;
    let n = unsafe { list.GetCount() }.map_err(|e| e.to_string())?;
    say!("step 1: EnumAudioEndpoints(eAll, STATEMASK_ALL): {n} endpoints");
    let mut out = Vec::new();
    for i in 0..n {
        let Ok(device) = (unsafe { list.Item(i) }) else {
            continue;
        };
        let theirs = prop_text(&device, &PKEY_Device_ContainerId)
            .unwrap_or_default()
            .to_lowercase();
        if theirs != container {
            continue;
        }
        let id = unsafe { device.GetId() }
            .map(pwstr_text)
            .unwrap_or_default();
        let name = prop_text(
            &device,
            &windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        )
        .unwrap_or_default();
        let state = unsafe { device.GetState() }.map(|s| s.0).unwrap_or(0);
        say!("step 2: matching endpoint {name:?} state {state:#x} (4 = unplugged, 1 = active) id {id}");
        out.push(Endpoint {
            device,
            id,
            name,
            state,
        });
    }
    Ok(out)
}

/// Docs 5.4 step 3: the KS filter's device id behind an endpoint.
fn filter_id(ep: &Endpoint) -> Result<String, String> {
    // SAFETY: plain COM calls on an initialised thread.
    unsafe {
        let topo: IDeviceTopology = ep
            .device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate(IDeviceTopology): {e}"))?;
        let connector = topo
            .GetConnector(0)
            .map_err(|e| format!("GetConnector(0): {e}"))?;
        let other = connector
            .GetConnectedTo()
            .map_err(|e| format!("GetConnectedTo: {e}"))?;
        let part: IPart = other.cast().map_err(|e| format!("cast IPart: {e}"))?;
        let filter = part
            .GetTopologyObject()
            .map_err(|e| format!("GetTopologyObject: {e}"))?;
        filter
            .GetDeviceId()
            .map(pwstr_text)
            .map_err(|e| format!("GetDeviceId: {e}"))
    }
}

/// Docs 5.4 step 4: `KsProperty` with `KSPROPERTY_TYPE_GET` on the filter.
fn ks_call(en: &IMMDeviceEnumerator, filter: &str, id: i32) -> Result<(), String> {
    let wide: Vec<u16> = filter.encode_utf16().chain(Some(0)).collect();
    let prop = KSIDENTIFIER {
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
        let dev = en
            .GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("GetDevice(filter): {e}"))?;
        let ks: IKsControl = dev
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate(IKsControl): {e}"))?;
        ks.KsProperty(
            &prop,
            size_of::<KSIDENTIFIER>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
        )
        .map_err(|e| format!("KsProperty: {e}"))
    }
}

/// Watches `ConnectionStatusChanged` of the device for up to `secs`; returns whether the wanted state came.
fn wait_for(p: &Paired, want_connected: bool, secs: u64) -> bool {
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let on_change = move |status: windows::core::Result<BluetoothConnectionStatus>| {
        let connected = status.map(|s| s == BluetoothConnectionStatus::Connected);
        say!("ConnectionStatusChanged -> connected {connected:?}");
        if connected == Ok(want_connected) {
            flag.store(true, Ordering::Relaxed);
        }
    };
    let id = windows::core::HSTRING::from(p.id.as_str());
    let _keep: Box<dyn std::any::Any> = if p.is_le() {
        let Ok(d) = BluetoothLEDevice::FromIdAsync(&id).and_then(|op| op.join()) else {
            say!("step 5: cannot open the LE device to watch it");
            return false;
        };
        let h = TypedEventHandler::<BluetoothLEDevice, IInspectable>::new(move |d, _| {
            on_change(
                d.as_ref()
                    .ok_or(windows::core::Error::empty())?
                    .ConnectionStatus(),
            );
            Ok(())
        });
        let _ = d.ConnectionStatusChanged(&h);
        Box::new(d)
    } else {
        let Ok(d) = BluetoothDevice::FromIdAsync(&id).and_then(|op| op.join()) else {
            say!("step 5: cannot open the classic device to watch it");
            return false;
        };
        let h = TypedEventHandler::<BluetoothDevice, IInspectable>::new(move |d, _| {
            on_change(
                d.as_ref()
                    .ok_or(windows::core::Error::empty())?
                    .ConnectionStatus(),
            );
            Ok(())
        });
        let _ = d.ConnectionStatusChanged(&h);
        Box::new(d)
    };
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) && !done.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }
    say!(
        "step 5: waited {} ms for the event; wanted state seen: {}",
        t.elapsed().as_millis(),
        done.load(Ordering::Relaxed)
    );
    done.load(Ordering::Relaxed)
}

pub fn run(name: &str, connect: bool) -> Result<(), String> {
    let verb = if connect { "connect" } else { "disconnect" };
    let device = devices::find_by_name(name)?;
    say!("{verb}: {}", device.describe());
    let container = device
        .container
        .map(|g| props::guid_text(&g))
        .ok_or("device has no container id")?;
    // SAFETY: plain COM creation on an initialised thread.
    let en: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator): {e}"))?;
    let endpoints = endpoints_of(&en, &container)?;
    if endpoints.is_empty() {
        return Err("no audio endpoint with this container id: not an audio device, or its endpoints are gone".into());
    }
    let mut filters: Vec<String> = Vec::new();
    for ep in &endpoints {
        match filter_id(ep) {
            Ok(f) => {
                say!("step 3: endpoint {:?} -> KS filter {f}", ep.name);
                if !filters.contains(&f) {
                    filters.push(f);
                }
            }
            Err(e) => say!(
                "step 3: endpoint {:?} (state {:#x}, id {}) has no filter: {e}",
                ep.name,
                ep.state,
                ep.id
            ),
        }
    }
    let ks_id = if connect {
        KSPROPERTY_ONESHOT_RECONNECT.0
    } else {
        KSPROPERTY_ONESHOT_DISCONNECT.0
    };
    for f in &filters {
        let t = Instant::now();
        match ks_call(&en, f, ks_id) {
            Ok(()) => say!(
                "step 4: KsProperty({verb}) on {f}: S_OK in {} ms",
                t.elapsed().as_millis()
            ),
            Err(e) => say!("step 4: KsProperty({verb}) on {f}: FAILED {e} (B6)"),
        }
    }
    wait_for(&device, connect, 10);
    let after = devices::find_by_name(name)?;
    say!("after: IsConnected {:?}", after.connected);
    Ok(())
}
