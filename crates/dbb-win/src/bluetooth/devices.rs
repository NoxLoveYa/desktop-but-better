//! The paired devices (docs/status-items-extra.md 5.2): the AQS, the properties and the watcher whose handlers only send
//! jobs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use windows::{
    core::{IInspectable, Interface, GUID, HSTRING},
    Devices::Enumeration::{
        DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
    },
    Foundation::{IPropertyValue, PropertyType, TypedEventHandler},
};
use windows_collections::IIterable;

use super::model::Info;
use super::Job;

/// Protocol ids of classic Bluetooth and Bluetooth LE.
const CLASSIC: &str = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
const LE: &str = "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}";

/// Without this clause the query makes Windows run a Bluetooth inquiry scan (S2: a one-shot query took 30 s, with it
/// 16 ms), and a scan is what makes headset audio stutter. Windows' own selectors carry the same clause.
const NO_INQUIRY: &str =
    "System.Devices.Aep.Bluetooth.IssueInquiry:=System.StructuredQueryType.Boolean#False";

pub(super) const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
pub(super) const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const COD_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const COD_MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
const APPEARANCE: &str = "System.Devices.Aep.Bluetooth.Le.Appearance";

/// The properties the watcher delivers with each device.
pub(super) const PROPS: [&str; 6] = [
    IS_CONNECTED,
    CONTAINER,
    "System.Devices.Aep.DeviceAddress",
    COD_MAJOR,
    COD_MINOR,
    APPEARANCE,
];

/// The filter of the paired-device watcher: paired classic and LE devices, and no inquiry.
pub(super) fn aqs() -> String {
    format!(
        "(System.Devices.Aep.ProtocolId:=\"{CLASSIC}\" OR System.Devices.Aep.ProtocolId:=\"{LE}\") AND \
         System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True AND {NO_INQUIRY}"
    )
}

pub(super) fn hstrings(keys: &[&str]) -> IIterable<HSTRING> {
    IIterable::<HSTRING>::from(keys.iter().map(|k| HSTRING::from(*k)).collect::<Vec<_>>())
}

// --- property values ----------------------------------------------------------------------------------------------

/// Any integer property as `u32` (a negative one is `None`).
pub(super) fn as_u32(v: &IInspectable) -> Option<u32> {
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

/// A GUID the way AQS and the audio endpoints write it: lower case, in braces.
pub(super) fn guid_text(g: &GUID) -> String {
    format!("{{{g:?}}}").to_lowercase()
}

/// What a property lookup finds (an `IMapView<HSTRING, IInspectable>`'s `Lookup`).
type Lookup<'a> = &'a dyn Fn(&str) -> Option<IInspectable>;

fn info_of(id: String, name: Option<String>, get: Lookup) -> Info {
    Info {
        id,
        name,
        connected: get(IS_CONNECTED)
            .and_then(|v| v.cast::<IPropertyValue>().ok()?.GetBoolean().ok()),
        container: get(CONTAINER)
            .and_then(|v| v.cast::<IPropertyValue>().ok()?.GetGuid().ok())
            .map(|g| guid_text(&g)),
        major: get(COD_MAJOR).and_then(|v| as_u32(&v)),
        minor: get(COD_MINOR).and_then(|v| as_u32(&v)),
        appearance: get(APPEARANCE).and_then(|v| as_u32(&v)),
    }
}

fn from_device(d: &DeviceInformation) -> Info {
    let props = d.Properties().ok();
    let get = |key: &str| props.as_ref()?.Lookup(&HSTRING::from(key)).ok();
    info_of(
        d.Id().map(|s| s.to_string()).unwrap_or_default(),
        d.Name().ok().map(|s| s.to_string()),
        &get,
    )
}

fn from_update(u: &DeviceInformationUpdate) -> Info {
    let props = u.Properties().ok();
    let get = |key: &str| props.as_ref()?.Lookup(&HSTRING::from(key)).ok();
    info_of(
        u.Id().map(|s| s.to_string()).unwrap_or_default(),
        None,
        &get,
    )
}

// --- the watcher --------------------------------------------------------------------------------------------------

/// A running watcher. Its handlers send jobs and nothing else, and go quiet when it is dropped (events of a stopped
/// watcher may still be on their way).
pub(super) struct Watch {
    watcher: DeviceWatcher,
    live: Arc<AtomicBool>,
}

impl Watch {
    /// Starts the paired-device watcher: every handler only sends a job.
    pub(super) fn start(jobs: &Sender<Job>) -> windows::core::Result<Self> {
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &HSTRING::from(aqs()),
            &hstrings(&PROPS),
            DeviceInformationKind::AssociationEndpoint,
        )?;
        let live = Arc::new(AtomicBool::new(true));
        // A handler that finds the watcher dropped sends nothing; `Stopped` that nobody asked for is a lost service.
        let send = |live: &Arc<AtomicBool>, jobs: &Sender<Job>| {
            let (live, jobs) = (live.clone(), jobs.clone());
            move |job: Job| {
                if live.load(Ordering::Acquire) {
                    let _ = jobs.send(job);
                }
            }
        };
        let tell = send(&live, jobs);
        watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
            move |_, info| {
                if let Some(info) = info.as_ref() {
                    tell(Job::Added(from_device(info)));
                }
                Ok(())
            },
        ))?;
        let tell = send(&live, jobs);
        watcher.Updated(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
                if let Some(update) = update.as_ref() {
                    tell(Job::Updated(from_update(update)));
                }
                Ok(())
            }),
        )?;
        let tell = send(&live, jobs);
        watcher.Removed(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
                if let Some(update) = update.as_ref() {
                    tell(Job::Removed(
                        update.Id().map(|s| s.to_string()).unwrap_or_default(),
                    ));
                }
                Ok(())
            }),
        )?;
        let tell = send(&live, jobs);
        watcher.Stopped(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(
            move |_, _| {
                tell(Job::WatcherLost);
                Ok(())
            },
        ))?;
        watcher.Start()?;
        Ok(Self { watcher, live })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        // An error: the watcher was not started or stopped on its own already.
        let _ = self.watcher.Stop();
    }
}
