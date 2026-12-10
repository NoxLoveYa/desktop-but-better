use super::worker::coalesce;
use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The service is one per process: the tests that start or stop it run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[test]
fn the_percent_is_rounded_and_clamped() {
    let at = |volume: f32| {
        State {
            volume,
            ..State::default()
        }
        .percent()
    };
    assert_eq!(
        (at(0.0), at(0.004), at(0.005), at(0.426), at(1.0)),
        (0, 0, 1, 43, 100)
    );
    assert_eq!((at(-3.0), at(7.0)), (0, 100));
}

fn read_of(volume: f32, muted: bool, devices: &[&str]) -> State {
    State {
        available: true,
        volume,
        muted,
        devices: devices
            .iter()
            .map(|n| Device {
                id: n.to_string(),
                name: n.to_string(),
                is_default: *n == "A",
                ..Device::default()
            })
            .collect(),
        ..State::default()
    }
}

fn switching(mut s: State, switch: SwitchStatus, can_switch: bool) -> State {
    s.switch = switch;
    s.can_switch = can_switch;
    s
}

#[test]
fn a_read_keeps_the_ui_level_while_sets_are_pending_and_takes_the_switch_fields() {
    let mut s = Shared::default();
    s.publish(read_of(0.50, false, &["A", "B"]));
    s.volume_set(0.60);
    s.muted_set(true);
    let mut read = switching(
        read_of(0.50, false, &["A", "B"]),
        SwitchStatus::Pending { id: "B".into() },
        true,
    );
    read.devices[1].is_comms = true;
    read.devices[1].kind = DeviceKind::Headset;
    read.devices[1].adapter = Some("Arctis".into());
    assert!(s.publish(read));
    assert_eq!((s.state.volume, s.state.muted), (0.60, true), "held");
    assert_eq!(s.state.switch, SwitchStatus::Pending { id: "B".into() });
    assert!(s.state.can_switch);
    assert_eq!(
        (s.state.devices[1].is_comms, s.state.devices[1].kind),
        (true, DeviceKind::Headset)
    );
    // The switch ends while the sets are still pending: the outcome is taken, the level is still the UI's.
    assert!(s.publish(switching(
        read_of(0.50, false, &["A", "B"]),
        SwitchStatus::Failed {
            id: "B".into(),
            hr: -1
        },
        false
    )));
    assert_eq!(
        s.state.switch,
        SwitchStatus::Failed {
            id: "B".into(),
            hr: -1
        }
    );
    assert!(!s.state.can_switch);
    assert_eq!((s.state.volume, s.state.muted), (0.60, true));
    // Only a change of the switch fields is a change.
    assert!(!s.publish(switching(
        read_of(0.50, false, &["A", "B"]),
        SwitchStatus::Failed {
            id: "B".into(),
            hr: -1
        },
        false
    )));
}

#[test]
fn a_read_does_not_rewind_a_change_the_worker_has_not_applied_yet() {
    let mut s = Shared::default();
    s.publish(read_of(0.50, false, &["A"]));
    // Two wheel notches before the system answers.
    s.volume_set(0.52);
    s.volume_set(0.54);
    assert_eq!(s.pending, 2);
    // The echo of an older state arrives (a refresh read before the sets were applied).
    assert!(!s.publish(read_of(0.50, false, &["A"])));
    assert_eq!(s.state.volume, 0.54);
    // A device list change in the meantime is taken, the volume still is the UI's.
    assert!(s.publish(read_of(0.50, false, &["A", "B"])));
    assert_eq!((s.state.volume, s.state.devices.len()), (0.54, 2));
    // The worker applied the first job and reads the middle value: one job is still pending.
    s.applied(1);
    s.publish(read_of(0.52, false, &["A", "B"]));
    assert_eq!(s.state.volume, 0.54);
    s.applied(1);
    assert_eq!(s.pending, 0);
    // Nothing pending: the system's value is the state again (here, the same).
    assert!(!s.publish(read_of(0.54, false, &["A", "B"])));
    // A change from outside is taken.
    assert!(s.publish(read_of(0.30, true, &["A", "B"])));
    assert_eq!((s.state.volume, s.state.muted), (0.30, true));
}

#[test]
fn a_pending_mute_and_the_unmute_of_a_raised_volume_stay_until_applied() {
    let mut s = Shared::default();
    s.publish(read_of(0.40, true, &["A"]));
    s.volume_set(0.45);
    assert!(!s.state.muted, "raising the volume unmutes");
    s.publish(read_of(0.40, true, &["A"]));
    assert_eq!((s.state.volume, s.state.muted), (0.45, false));
    s.applied(1);
    s.muted_set(true);
    s.publish(read_of(0.45, false, &["A"]));
    assert!(s.state.muted, "the mute is pending");
    s.applied(1);
    s.publish(read_of(0.45, true, &["A"]));
    assert!(s.state.muted);
    // More applied than sent (a restart in between) never goes below zero.
    s.applied(5);
    assert_eq!(s.pending, 0);
}

#[test]
fn queued_volume_jobs_are_applied_as_the_last_one() {
    let (jobs, queue) = channel();
    for v in [0.2, 0.3, 0.4] {
        jobs.send(Job::SetVolume(v)).unwrap();
    }
    jobs.send(Job::SetMuted(true)).unwrap();
    jobs.send(Job::SetVolume(0.9)).unwrap();
    let mut next = None;
    assert_eq!(coalesce(&queue, 0.1, &mut next), (0.4, 4));
    assert!(
        matches!(next, Some(Job::SetMuted(true))),
        "the first job of another kind is kept, in order"
    );
    // The rest is still queued behind it.
    assert!(matches!(queue.try_recv(), Ok(Job::SetVolume(v)) if v == 0.9));
    let mut next = None;
    assert_eq!(coalesce(&queue, 0.5, &mut next), (0.5, 1));
    assert!(next.is_none());
}

#[test]
fn nothing_is_sent_while_the_service_does_not_run() {
    let _one = lock(&ONE_AT_A_TIME);
    // Not started in this test: the shared state must not change.
    stop();
    set_volume(0.5);
    set_muted(true);
    set_volume(f32::NAN);
    set_default("id");
    set_switch_enabled(true);
    assert_eq!(state(), State::default());
    assert!(!running());
}

/// Starts the real service (read only: nothing is set), waits for its first read and stops it. Works without audio
/// hardware too: the state is then "not available".
#[test]
fn the_service_reads_the_default_device_and_stops_cleanly() {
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
    // A machine without a default output publishes nothing (the first read equals the empty state).
    while count.load(Ordering::SeqCst) == 0 && begun.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = state();
    if s.available {
        assert!((0.0..=1.0).contains(&s.volume));
        assert!(
            s.devices
                .iter()
                .all(|d| !d.desc.is_empty() && !d.name.is_empty()),
            "{s:?}"
        );
        assert_eq!(s.switch, SwitchStatus::Idle);
        assert_eq!(
            s.devices.iter().filter(|d| d.is_default).count(),
            1,
            "{s:?}"
        );
    } else {
        assert_eq!(s.volume, 0.0);
    }
    stop();
    assert!(!running());
    assert_eq!(state(), State::default());
}

#[test]
fn a_worker_that_ended_is_started_again() {
    let _one = lock(&ONE_AT_A_TIME);
    stop();
    start(|| {}).expect("the worker starts");
    // Make the running worker look finished: its end is what `start` looks for.
    let (finished, done) = channel::<()>();
    drop(finished);
    lock(&SERVICE).as_mut().unwrap().done = done;
    let before = GENERATION.load(Ordering::SeqCst);
    start(|| {}).expect("starts again");
    assert!(
        GENERATION.load(Ordering::SeqCst) > before,
        "a new worker, a new generation"
    );
    assert!(running());
    stop();
    assert!(!running());
}
