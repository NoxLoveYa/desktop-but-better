//! The read-only dump: endpoints of both flows in all states, roles, sessions of the active ones, the policy probe.

use windows::Win32::{
    Media::Audio::{
        eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole,
        IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATEMASK_ALL,
        DEVICE_STATE_ACTIVE,
    },
    System::Com::{CoCreateInstance, CLSCTX_ALL},
};

use crate::{policy, props, sessions};

pub fn run() -> i32 {
    // SAFETY: plain COM call on this MTA thread.
    let enumerator: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(e) => e,
            Err(e) => {
                eprintln!("MMDeviceEnumerator: {e}");
                return 1;
            }
        };
    for (flow, name) in [(eRender, "RENDER"), (eCapture, "CAPTURE")] {
        flow_dump(&enumerator, flow, name);
    }
    println!();
    policy::probe_report();
    0
}

/// The id of the default endpoint of `flow` for `role`.
pub fn default_id(
    enumerator: &IMMDeviceEnumerator,
    flow: EDataFlow,
    role: ERole,
) -> Option<String> {
    // SAFETY: plain COM call.
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }.ok()?;
    Some(props::Facts::read(&device).id).filter(|s| !s.is_empty())
}

fn flow_dump(enumerator: &IMMDeviceEnumerator, flow: EDataFlow, name: &str) {
    let defaults = [
        ("console", default_id(enumerator, flow, eConsole)),
        ("multimedia", default_id(enumerator, flow, eMultimedia)),
        (
            "communications",
            default_id(enumerator, flow, eCommunications),
        ),
    ];
    // SAFETY: plain COM call.
    let list =
        match unsafe { enumerator.EnumAudioEndpoints(flow, DEVICE_STATE(DEVICE_STATEMASK_ALL)) } {
            Ok(l) => l,
            Err(e) => {
                println!("== {name}: EnumAudioEndpoints failed: {e}");
                return;
            }
        };
    // SAFETY: plain COM call.
    let count = unsafe { list.GetCount() }.unwrap_or(0);
    println!("== {name}: {count} endpoints (all states)");
    let mut sessions_total = 0;
    for i in 0..count {
        // SAFETY: plain COM call.
        let Ok(device) = (unsafe { list.Item(i) }) else {
            println!("  [{i}] Item failed");
            continue;
        };
        let facts = props::Facts::read(&device);
        let roles: Vec<&str> = defaults
            .iter()
            .filter(|(_, id)| id.as_deref() == Some(facts.id.as_str()))
            .map(|(role, _)| *role)
            .collect();
        println!("  [{i}] {}", facts.id);
        println!("      state       {}", props::state_name(facts.state));
        println!("      friendly    {:?}", facts.friendly);
        println!("      DeviceDesc  {:?}", facts.desc);
        println!("      interface   {:?}", facts.interface);
        println!(
            "      formfactor  {}",
            props::form_factor_name(facts.form_factor)
        );
        println!("      enumerator  {:?}", facts.enumerator);
        println!(
            "      roles       {}",
            if roles.is_empty() {
                "-".to_string()
            } else {
                roles.join(",")
            }
        );
        if facts.state == DEVICE_STATE_ACTIVE {
            println!("      sessions:");
            match sessions::dump(&device) {
                Ok(n) => {
                    println!("      ({n} sessions)");
                    sessions_total += n;
                }
                Err(e) => println!("      {e}"),
            }
        }
    }
    println!("== {name}: {sessions_total} sessions on active endpoints");
}
