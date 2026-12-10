//! `bt-probe watch [minutes]`: the paired-device AEP watcher of docs/status-items-extra.md 5.2. Prints every
//! raw event and an event count per minute (checks B2, B3). Run it with a headset playing music and listen
//! for stutter when it starts.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{IInspectable, HSTRING};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
};
use windows::Devices::Radios::Radio;
use windows::Foundation::TypedEventHandler;

use crate::devices::{self, Paired};
use crate::{props, radios};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ev {
    Added,
    Updated,
    Removed,
    EnumerationCompleted,
    Stopped,
}

/// Every raw event: milliseconds since the start, kind, and whether `EnumerationCompleted` had come.
struct Tally {
    start: Instant,
    enumerated: AtomicBool,
    events: Mutex<Vec<(u128, Ev, bool)>>,
}

impl Tally {
    fn record(&self, ev: Ev) {
        let after = self.enumerated.load(Ordering::Relaxed);
        if ev == Ev::EnumerationCompleted {
            self.enumerated.store(true, Ordering::Relaxed);
        }
        let t = self.start.elapsed().as_millis();
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((t, ev, after));
    }

    /// (all events, events after `EnumerationCompleted`) with a time in `[from_ms, to_ms)`.
    fn count(&self, from_ms: u128, to_ms: u128) -> (usize, usize) {
        let ev = self.events.lock().unwrap_or_else(|e| e.into_inner());
        let window = ev.iter().filter(|(t, _, _)| (from_ms..to_ms).contains(t));
        (
            window.clone().count(),
            window.filter(|(_, _, after)| *after).count(),
        )
    }
}

fn changed(update: &DeviceInformationUpdate) -> String {
    let Ok(map) = update.Properties() else {
        return "no properties".into();
    };
    let items: Vec<String> = map
        .into_iter()
        .map(|kv| {
            let key = kv.Key().map(|k| k.to_string()).unwrap_or_default();
            let value = kv
                .Value()
                .map(|v| props::fmt(&v))
                .unwrap_or_else(|_| "<none>".into());
            format!("{} = {value}", key.rsplit('.').next().unwrap_or(&key))
        })
        .collect();
    items.join(", ")
}

fn build_watcher(tally: &Arc<Tally>, aqs: &HSTRING) -> Result<DeviceWatcher, String> {
    let keys = devices::hstrings(&devices::PROPS);
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        aqs,
        &keys,
        DeviceInformationKind::AssociationEndpoint,
    )
    .map_err(|e| format!("CreateWatcher: {e}"))?;
    let t = tally.clone();
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
        move |_, info| {
            t.record(Ev::Added);
            if let Some(i) = info.as_ref() {
                say!("Added: {}", Paired::from_info(i).describe());
            }
            Ok(())
        },
    ))
    .map_err(|e| e.to_string())?;
    let t = tally.clone();
    w.Updated(
        &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, up| {
            t.record(Ev::Updated);
            if let Some(u) = up.as_ref() {
                say!(
                    "Updated: id {} changed: {}",
                    u.Id().unwrap_or_default(),
                    changed(u)
                );
            }
            Ok(())
        }),
    )
    .map_err(|e| e.to_string())?;
    let t = tally.clone();
    w.Removed(
        &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, up| {
            t.record(Ev::Removed);
            if let Some(u) = up.as_ref() {
                say!("Removed: id {}", u.Id().unwrap_or_default());
            }
            Ok(())
        }),
    )
    .map_err(|e| e.to_string())?;
    let t = tally.clone();
    w.EnumerationCompleted(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(
        move |_, _| {
            t.record(Ev::EnumerationCompleted);
            say!(
                "EnumerationCompleted ({} ms after start)",
                t.start.elapsed().as_millis()
            );
            Ok(())
        },
    ))
    .map_err(|e| e.to_string())?;
    let t = tally.clone();
    w.Stopped(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(
        move |_, _| {
            t.record(Ev::Stopped);
            say!("Stopped");
            Ok(())
        },
    ))
    .map_err(|e| e.to_string())?;
    Ok(w)
}

/// Radio state changes are printed too (B1); returns the radio so its subscription stays alive.
fn watch_radio() -> Option<Radio> {
    let radio = radios::default_radio().ok()?;
    say!(
        "radio now: {}",
        radio.State().map(radios::state_name).unwrap_or("?")
    );
    let handler = TypedEventHandler::<Radio, IInspectable>::new(|r, _| {
        if let Some(r) = r.as_ref() {
            say!(
                "Radio.StateChanged: {}",
                r.State().map(radios::state_name).unwrap_or("?")
            );
        }
        Ok(())
    });
    radio.StateChanged(&handler).ok()?;
    Some(radio)
}

fn process_cpu_ms() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the four FILETIMEs outlive the call.
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.is_err() {
        return 0;
    }
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    (ticks(k) + ticks(u)) / 10_000
}

pub fn run(minutes: u64, spec: bool) -> Result<(), String> {
    say!("selector classic: {}", selector(true));
    say!("selector LE:      {}", selector(false));
    let aqs = if spec {
        devices::aqs_spec()
    } else {
        devices::aqs()
    };
    say!(
        "AQS used ({}): {aqs}",
        if spec {
            "literal docs 5.2, may start an inquiry"
        } else {
            "paired, no inquiry"
        }
    );
    let _radio = watch_radio();
    let tally = Arc::new(Tally {
        start: Instant::now(),
        enumerated: AtomicBool::new(false),
        events: Mutex::new(Vec::new()),
    });
    let watcher = build_watcher(&tally, &aqs)?;
    let cpu0 = process_cpu_ms();
    say!("starting the watcher for {minutes} min: listen for stutter in audio NOW");
    watcher.Start().map_err(|e| format!("Start: {e}"))?;
    for minute in 0..minutes {
        std::thread::sleep(Duration::from_secs(60));
        let (from, to) = (u128::from(minute) * 60_000, u128::from(minute + 1) * 60_000);
        let (all, after) = tally.count(from, to);
        say!(
            "minute {}: {all} raw events ({after} after EnumerationCompleted)",
            minute + 1
        );
    }
    let _ = watcher.Stop();
    std::thread::sleep(Duration::from_millis(500));
    let (all, after) = tally.count(0, u128::MAX);
    say!(
        "total {all} raw events, {after} after EnumerationCompleted, over {minutes} min; process CPU {} ms",
        process_cpu_ms().saturating_sub(cpu0)
    );
    let (idle_all, _) = tally.count(60_000, u128::MAX);
    say!(
        "B2 idle check: {idle_all} events after the first minute = {:.2} per minute (target: fewer than 1)",
        idle_all as f64 / minutes.saturating_sub(1).max(1) as f64
    );
    Ok(())
}

fn selector(classic: bool) -> String {
    use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
    let s = if classic {
        BluetoothDevice::GetDeviceSelectorFromPairingState(true)
    } else {
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
    };
    s.map(|s| s.to_string())
        .unwrap_or_else(|e| format!("<{e}>"))
}
