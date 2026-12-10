use std::sync::mpsc::channel;
use std::time::Duration;

use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};

use super::worker::Bus;
use super::*;

#[test]
fn nothing_is_known_of_a_monitor_without_a_worker() {
    // A handle no test starts a worker for.
    let monitor = 0x7fff_0001;
    assert_eq!(state(monitor), None);
    assert!(!write(monitor, 50));
    stop(monitor);
}

/// The `HMONITOR`s of the desktop.
fn monitors() -> Vec<isize> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Vec<isize>` of `monitors`, alive for the call.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
        list.push(m.0 as isize);
        BOOL(1)
    }
    let mut all: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes into `all`, which outlives the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(add),
            LPARAM(&mut all as *mut Vec<isize> as isize),
        )
    };
    all
}

/// Reads VCP 0x10 of this PC's monitors, first with the calls themselves and then through a real worker. Never
/// writes. Run once: `cargo test -p dbb-win --lib display::ddc::tests::machine -- --ignored --nocapture`.
#[test]
#[ignore = "talks to the monitors of this PC (reads only)"]
fn machine_reads_vcp_0x10() {
    let all = monitors();
    println!("{} HMONITOR(s)", all.len());
    for handle in &all {
        let mut bus = system::Physical::new(*handle);
        let t = Instant::now();
        let count = bus.open();
        println!(
            "HMONITOR {handle:#x}: {count} physical monitor(s), open took {:?}",
            t.elapsed()
        );
        for index in 0..count {
            let t = Instant::now();
            let found = bus.read(index);
            let took = t.elapsed();
            match found {
                Some((current, max)) => println!(
                    "  #{index}: current {current}, max {max} -> {:?} %, read took {took:?}",
                    health::to_percent(current, max)
                ),
                None => println!("  #{index}: the read failed, took {took:?}"),
            }
        }
    }
    // The worker as the UI will use it: one read per HMONITOR, the state after its notification.
    for handle in &all {
        let (tx, rx) = channel::<()>();
        // A `Sender` is not `Sync`: behind a mutex.
        let tx = Mutex::new(tx);
        let own: Notify = Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        });
        let t = Instant::now();
        read(*handle, &own).unwrap();
        let answered = rx.recv_timeout(Duration::from_secs(10)).is_ok();
        println!(
            "worker {handle:#x}: {:?} (notified: {answered}) after {:?}",
            state(*handle),
            t.elapsed()
        );
    }
    stop_all();
    assert!(all.iter().all(|h| state(*h).is_none()));
}
