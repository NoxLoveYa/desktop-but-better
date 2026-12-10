//! Prints the Bluetooth state (`dbb_win::bluetooth`): the radio and the paired devices, then one line per change, and
//! nothing while nothing changes. Read only: it never switches the radio, never connects or disconnects a device, and
//! the device watcher's filter starts no inquiry scan. Creates no window and sends no input.
//!
//! `cargo run -p dbb-win --example bt-dump -- [--seconds N] [--popover]`
//!
//! `--seconds`: how long to run (default 20, `0` = until Ctrl+C). `--popover`: opens the popover's reads, as the
//! popover does: the batteries and which devices have audio endpoints (all of them read only).

#![cfg(windows)]

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use dbb_win::bluetooth::{self, State};

fn describe(state: &State) -> String {
    let mut out = format!(
        "available={} radio={:?} access={:?} popover={} any_connected={} set_failed={} devices={}",
        state.available,
        state.radio,
        state.access,
        state.detailed,
        state.any_connected(),
        state.set_failed,
        state.devices.len()
    );
    for d in &state.devices {
        out.push_str(&format!(
            "\n    {:?} kind={:?} connected={} battery={:?} audio={} link={:?} id={}",
            d.name, d.kind, d.connected, d.battery, d.audio, d.link, d.id
        ));
    }
    out
}

fn seconds_arg() -> u64 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == "--seconds")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(20)
}

fn main() {
    let seconds = seconds_arg();
    let popover = std::env::args().any(|a| a == "--popover");
    let (wake, woken) = channel();
    bluetooth::start(move || {
        let _ = wake.send(());
    })
    .expect("the worker starts");
    let began = Instant::now();
    let end = (seconds > 0).then(|| began + Duration::from_secs(seconds));
    println!(
        "bt-dump: running {}",
        if seconds == 0 {
            "until Ctrl+C".into()
        } else {
            format!("{seconds} s")
        }
    );
    if popover {
        bluetooth::popover_open();
    }
    let mut wakes = 0u32;
    let mut last: Option<State> = None;
    loop {
        let wait = end.map_or(Duration::from_secs(3600), |e| {
            e.saturating_duration_since(Instant::now())
        });
        match woken.recv_timeout(wait) {
            Ok(()) => {
                wakes += 1;
                let now = bluetooth::state();
                println!("+{:6.2}s {}", began.elapsed().as_secs_f32(), describe(&now));
                last = Some(now);
            }
            Err(RecvTimeoutError::Timeout) if end.is_some() => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if last.is_none() {
        // The worker told nobody: the state it published is the empty one (no Bluetooth adapter), or it never read.
        println!(
            "woke the UI 0 times; state: {}",
            describe(&bluetooth::state())
        );
    }
    if popover {
        bluetooth::popover_closed();
    }
    bluetooth::stop();
    println!(
        "bt-dump: done, woke the UI {wakes} times in {:.1} s",
        began.elapsed().as_secs_f32()
    );
}
