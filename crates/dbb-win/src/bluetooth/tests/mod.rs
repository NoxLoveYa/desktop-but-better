use super::model::Info;
use super::*;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod state;
mod worker;
mod worker_access;

/// The service is one per process: the tests that start or stop it run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A device as the watcher's `Added` reports it.
fn info(id: &str, name: &str, connected: bool) -> Info {
    Info {
        id: id.into(),
        name: Some(name.into()),
        connected: Some(connected),
        container: Some(format!("{{container-{id}}}")),
        major: Some(4),
        ..Info::default()
    }
}

#[test]
fn nothing_is_sent_while_the_service_does_not_run() {
    let _one = lock(&ONE_AT_A_TIME);
    stop();
    assert!(!set_radio(true));
    assert!(!popover_open());
    assert!(!popover_closed());
    assert!(!connect("a"));
    assert!(!disconnect("a"));
    assert!(!rebind());
    assert_eq!(state(), State::default());
    assert!(!running());
}

/// Starts the real service (read only: the radio is not switched, nothing is connected, the watcher's filter starts no
/// inquiry), waits for its first read and stops it.
#[test]
fn the_service_reads_the_system_and_stops_cleanly() {
    let _one = lock(&ONE_AT_A_TIME);
    let count = Arc::new(AtomicU32::new(0));
    let seen = count.clone();
    start(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    })
    .expect("the worker starts");
    assert!(running());
    assert!(start(|| {}).is_ok(), "a second start changes nothing");
    let begun = Instant::now();
    while count.load(Ordering::SeqCst) == 0 && begun.elapsed() < Duration::from_millis(5000) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = state();
    println!("bluetooth state: {s:?}");
    if !s.available {
        eprintln!("skipped: no Bluetooth radio on this machine");
        assert_eq!(s, State::default());
    } else {
        assert!(!s.detailed, "no popover yet");
        assert!(
            s.devices
                .iter()
                .all(|d| d.battery.is_none() && !d.audio && d.link == Link::Idle),
            "details only while the popover is open"
        );
        if s.radio != RadioState::On {
            assert!(s.devices.is_empty() && !s.any_connected());
        }
    }
    stop();
    assert!(!running());
    assert_eq!(state(), State::default());
}
