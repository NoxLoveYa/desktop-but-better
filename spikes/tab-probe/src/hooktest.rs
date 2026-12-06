//! `hooktest <exe|all> <secs>`: proof that the sweep's WinEvent hook thread delivers. Hooks the processes of `exe` (or
//! every process with `all`, pid 0) with the same code `sweep` uses, sends no input, and counts what arrives.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::sweep::{self, Key, Sweep};
use crate::watch::stop_winevents;
use crate::win::pids_named;

const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const OBJID_CURSOR: i32 = -9;

pub fn run(exe: &str, secs: u64) -> Result<(), String> {
    let pids = if exe == "all" {
        vec![0]
    } else {
        pids_named(exe)
    };
    if pids.is_empty() {
        return Err(format!("{exe}: no process"));
    }
    let log = Sweep::new(0, None);
    println!(
        "hooking {} process(es) of {exe} for {secs} s, no input",
        pids.len()
    );
    let hook = sweep::start_winevents(log.clone(), pids);
    std::thread::sleep(Duration::from_secs(secs));
    stop_winevents(hook);
    let evs = log.evs.lock().unwrap();
    let mut by_event: BTreeMap<u32, usize> = BTreeMap::new();
    let mut cursor = 0;
    for e in evs.iter() {
        if let Key::Win { event, obj, .. } = e.key {
            *by_event.entry(event).or_default() += 1;
            cursor += (event == EVENT_OBJECT_LOCATIONCHANGE && obj == OBJID_CURSOR) as usize;
        }
    }
    let mut top: Vec<_> = by_event.into_iter().collect();
    top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    top.truncate(8);
    let top: Vec<String> = top.iter().map(|(e, n)| format!("0x{e:04X}={n}")).collect();
    println!(
        "WinEvents received: {} (LOCATIONCHANGE of OBJID_CURSOR: {cursor}); top event ids: {}",
        evs.len(),
        top.join(" ")
    );
    Ok(())
}
