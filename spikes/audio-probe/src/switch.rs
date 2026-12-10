//! `--switch <id>`: the one mode that changes the system. Needs the owner's OK for each run.
//!
//! It records the defaults of the target's flow, sets console and multimedia to the target, waits for
//! `OnDefaultDeviceChanged` (console), prints the time, then sets the old defaults back the same way.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::{
    core::{implement, Result, PCWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{
            eCapture, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator,
            IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
            DEVICE_STATE_ACTIVE,
        },
        System::Com::{CoCreateInstance, CLSCTX_ALL},
    },
};

use crate::{dump::default_id, policy, props::Facts};

const WAIT: Duration = Duration::from_millis(3000);

/// What `OnDefaultDeviceChanged` reported.
struct Change {
    flow: EDataFlow,
    role: ERole,
    id: String,
}

#[implement(IMMNotificationClient)]
struct Events {
    sender: Sender<Change>,
}

impl IMMNotificationClient_Impl for Events_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, id: &PCWSTR) -> Result<()> {
        // SAFETY: Core Audio passes a NUL-terminated string or null for the call's duration.
        let id = if id.is_null() {
            String::new()
        } else {
            unsafe { id.to_string() }.unwrap_or_default()
        };
        let _ = self.sender.send(Change { flow, role, id });
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub fn run(target: &str) -> i32 {
    // SAFETY: plain COM call on this MTA thread.
    let enumerator: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(e) => e,
            Err(e) => {
                eprintln!("MMDeviceEnumerator: {e}");
                return 1;
            }
        };
    let Some(flow) = flow_of(&enumerator, target) else {
        eprintln!("--switch: no ACTIVE endpoint with the id {target}");
        return 1;
    };
    let Ok(config) = policy::probe() else {
        eprintln!("--switch: IPolicyConfig is not available");
        return 1;
    };
    let old_console = default_id(&enumerator, flow, eConsole);
    let old_media = default_id(&enumerator, flow, eMultimedia);
    let Some(old_console) = old_console else {
        eprintln!("--switch: no console default to come back to");
        return 1;
    };
    if old_console == target {
        eprintln!("--switch: the target already is the console default; pick another endpoint");
        return 1;
    }
    let (sender, receiver) = channel();
    let client: IMMNotificationClient = Events { sender }.into();
    // SAFETY: unregistered below before the client drops.
    if let Err(e) = unsafe { enumerator.RegisterEndpointNotificationCallback(&client) } {
        eprintln!("RegisterEndpointNotificationCallback: {e}");
        return 1;
    }
    println!(
        "flow {}: console {old_console}, multimedia {old_media:?}",
        flow_name(flow)
    );
    println!("switching to {target}");
    let forward = set_and_time(&config, &receiver, flow, target, target);
    println!("switching back to {old_console}");
    let back = set_and_time(
        &config,
        &receiver,
        flow,
        &old_console,
        old_media.as_deref().unwrap_or(&old_console),
    );
    // SAFETY: unregisters the client registered above.
    let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) };
    println!(
        "final console default: {:?}",
        default_id(&enumerator, flow, eConsole)
    );
    i32::from(!(forward && back))
}

/// Sets console to `console_id` and multimedia to `media_id`; true when the console event came.
fn set_and_time(
    config: &policy::IPolicyConfig,
    events: &Receiver<Change>,
    flow: EDataFlow,
    console_id: &str,
    media_id: &str,
) -> bool {
    while events.try_recv().is_ok() {}
    let start = Instant::now();
    let hr_console = policy::set_default(config, console_id, eConsole);
    let hr_media = policy::set_default(config, media_id, eMultimedia);
    println!(
        "  SetDefaultEndpoint console {hr_console:?} multimedia {hr_media:?} ({} ms)",
        start.elapsed().as_millis()
    );
    let mut seen_console = None;
    let mut seen_media = None;
    while start.elapsed() < WAIT && (seen_console.is_none() || seen_media.is_none()) {
        let left = WAIT.saturating_sub(start.elapsed());
        let Ok(change) = events.recv_timeout(left) else {
            break;
        };
        let ms = start.elapsed().as_millis();
        println!(
            "  OnDefaultDeviceChanged flow {} role {} id {} at {ms} ms",
            flow_name(change.flow),
            role_name(change.role),
            change.id
        );
        if change.flow == flow && change.role == eConsole && change.id == console_id {
            seen_console = Some(ms);
        }
        if change.flow == flow && change.role == eMultimedia && change.id == media_id {
            seen_media = Some(ms);
        }
    }
    println!("  console event after {seen_console:?} ms, multimedia event after {seen_media:?} ms");
    seen_console.is_some()
}

/// The flow whose active endpoints include `id`.
fn flow_of(enumerator: &IMMDeviceEnumerator, id: &str) -> Option<EDataFlow> {
    [eRender, eCapture].into_iter().find(|&flow| {
        // SAFETY: plain COM calls.
        let Ok(list) = (unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }) else {
            return false;
        };
        let count = unsafe { list.GetCount() }.unwrap_or(0);
        (0..count)
            .any(|i| unsafe { list.Item(i) }.is_ok_and(|device| Facts::read(&device).id == id))
    })
}

fn flow_name(flow: EDataFlow) -> &'static str {
    if flow == eRender {
        "render"
    } else if flow == eCapture {
        "capture"
    } else {
        "?"
    }
}

fn role_name(role: ERole) -> &'static str {
    match role.0 {
        0 => "console",
        1 => "multimedia",
        2 => "communications",
        _ => "?",
    }
}
