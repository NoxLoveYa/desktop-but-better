//! Tests of the WMI brightness: the pure rules, and two machine tests (`#[ignore]`, run by hand).

use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use super::{
    com, lock,
    logic::{instance_matches, nearest_level, object_path, pair, State, MAX_WRITE_FAILURES},
    sink::{OnEvent, Subscription},
    Panel, Shared,
};
use crate::display::{Brightness, Display, Hdr, Notify, TargetId};

fn display(id: u32, path: &str, internal: bool) -> Display {
    Display {
        target: TargetId {
            adapter: (0, 1),
            id,
        },
        device: format!("\\\\.\\DISPLAY{id}"),
        monitor: 0,
        name: String::new(),
        path: path.to_string(),
        internal,
        primary: false,
        hdr: Hdr::Unsupported,
    }
}

const PANEL_INSTANCE: &str = "DISPLAY\\BOE0812\\4&2a1b3c&0&UID8388688_0";
const PANEL_PATH: &str =
    "\\\\?\\DISPLAY#BOE0812#4&2a1b3c&0&UID8388688#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
const EXTERNAL_PATH: &str =
    "\\\\?\\DISPLAY#DEL4123#5&1c2d&0&UID4352#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";

// ---- nearest Level[] ----

#[test]
fn nearest_level_takes_the_closest_entry() {
    let levels = [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
    assert_eq!(nearest_level(&levels, 0), 0);
    assert_eq!(nearest_level(&levels, 33), 30);
    assert_eq!(nearest_level(&levels, 37), 40);
    assert_eq!(nearest_level(&levels, 100), 100);
}

#[test]
fn nearest_level_tie_goes_down() {
    assert_eq!(nearest_level(&[0, 10, 20], 15), 10);
    assert_eq!(nearest_level(&[20, 10, 0], 5), 0);
}

#[test]
fn nearest_level_with_few_or_no_entries() {
    assert_eq!(nearest_level(&[], 42), 42);
    assert_eq!(nearest_level(&[], 250), 100);
    assert_eq!(nearest_level(&[25], 90), 25);
    assert_eq!(nearest_level(&[0, 100], 250), 100);
}

// ---- instance name <-> device path ----

#[test]
fn instance_name_matches_its_device_path() {
    assert!(instance_matches(PANEL_INSTANCE, PANEL_PATH));
    assert!(instance_matches(
        &PANEL_INSTANCE.to_lowercase(),
        &PANEL_PATH.to_uppercase()
    ));
    assert!(instance_matches(
        "DISPLAY\\BOE0812\\4&2a1b3c&0&UID8388688",
        PANEL_PATH
    ));
}

#[test]
fn instance_name_does_not_match_another_monitor() {
    assert!(!instance_matches(PANEL_INSTANCE, EXTERNAL_PATH));
    assert!(!instance_matches(
        "DISPLAY\\BOE0812\\4&2a1b3c&0&UID8388688_0",
        "\\\\?\\DISPLAY#BOE0812#4&2a1b3c&0&UID1#{x}"
    ));
    assert!(!instance_matches("", ""));
    assert!(!instance_matches(PANEL_INSTANCE, ""));
}

#[test]
fn the_suffix_is_only_stripped_when_it_is_digits() {
    assert!(instance_matches(
        "DISPLAY\\AB\\1_x",
        "\\\\?\\DISPLAY#AB#1_x#{g}"
    ));
    assert!(instance_matches(
        "DISPLAY\\AB\\1_12",
        "\\\\?\\DISPLAY#AB#1#{g}"
    ));
}

// ---- pairing ----

#[test]
fn one_instance_and_one_internal_display_pair_without_names() {
    let displays = [
        display(1, EXTERNAL_PATH, false),
        display(2, "\\\\?\\DISPLAY#OTHER#x#{g}", true),
    ];
    assert_eq!(pair(&[PANEL_INSTANCE], &displays), vec![(0, 1)]);
}

#[test]
fn two_internal_displays_fall_back_to_names() {
    let displays = [
        display(1, "\\\\?\\DISPLAY#AAA#1#{g}", true),
        display(2, PANEL_PATH, true),
    ];
    assert_eq!(pair(&[PANEL_INSTANCE], &displays), vec![(0, 1)]);
}

#[test]
fn several_instances_pair_by_name() {
    let displays = [
        display(1, EXTERNAL_PATH, false),
        display(2, PANEL_PATH, true),
    ];
    let other = "DISPLAY\\DEL4123\\5&1c2d&0&UID4352_0";
    assert_eq!(
        pair(&[PANEL_INSTANCE, other], &displays),
        vec![(0, 1), (1, 0)]
    );
}

#[test]
fn no_internal_display_and_no_name_match_gives_no_pair() {
    let displays = [display(1, EXTERNAL_PATH, false)];
    assert!(pair(&[PANEL_INSTANCE], &displays).is_empty());
    assert!(pair(&[], &displays).is_empty());
    assert!(pair(&[PANEL_INSTANCE], &[]).is_empty());
}

// ---- object path ----

#[test]
fn object_path_escapes_backslashes_and_quotes() {
    assert_eq!(
        object_path("WmiMonitorBrightnessMethods", PANEL_INSTANCE),
        "WmiMonitorBrightnessMethods.InstanceName=\"DISPLAY\\\\BOE0812\\\\4&2a1b3c&0&UID8388688_0\""
    );
    assert_eq!(object_path("C", "a\"b"), "C.InstanceName=\"a\\\"b\"");
}

// ---- state, echo ----

fn state_at(percent: u8) -> State {
    let mut state = State::new(None);
    state.read_done(percent, vec![0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
    state
}

#[test]
fn a_state_starts_checking_with_the_cached_value() {
    assert_eq!(
        State::new(Some(40)).brightness,
        Brightness::Checking { cached: Some(40) }
    );
    assert_eq!(state_at(70).brightness, Brightness::Level { percent: 70 });
}

#[test]
fn our_own_echo_is_ignored() {
    let mut state = state_at(50);
    state.sent(30);
    assert_eq!(state.brightness, Brightness::Level { percent: 30 });
    assert!(!state.event(30));
    assert_eq!(state.brightness, Brightness::Level { percent: 30 });
}

#[test]
fn the_echo_of_every_value_of_a_drag_is_ignored() {
    let mut state = state_at(50);
    for v in [40, 30, 20] {
        state.sent(v);
    }
    assert!(!state.event(40));
    assert!(!state.event(30));
    assert!(!state.event(20));
    assert_eq!(state.brightness, Brightness::Level { percent: 20 });
}

#[test]
fn a_newer_echo_drops_the_older_ones_that_never_came() {
    let mut state = state_at(50);
    state.sent(40);
    state.sent(30);
    assert!(!state.event(30));
    // the first echo never came, and later it is no longer ours: it is a change from elsewhere
    assert!(state.event(40));
    assert_eq!(state.brightness, Brightness::Level { percent: 40 });
}

#[test]
fn an_event_from_elsewhere_is_taken_and_forgets_what_waited() {
    let mut state = state_at(50);
    state.sent(30);
    assert!(state.event(80));
    assert_eq!(state.brightness, Brightness::Level { percent: 80 });
    // 30 is not waited for any more: the same value from the keys is a real change
    assert!(state.event(30));
    assert_eq!(state.brightness, Brightness::Level { percent: 30 });
}

#[test]
fn an_event_with_the_shown_value_changes_nothing() {
    let mut state = state_at(50);
    assert!(!state.event(50));
}

#[test]
fn pending_echoes_are_capped() {
    let mut state = state_at(50);
    for v in 0..20u8 {
        state.sent(v);
    }
    // the oldest were forgotten: an event with one of them is from elsewhere
    assert!(state.event(0));
}

#[test]
fn writes_are_snapped_to_a_level() {
    let state = state_at(50);
    assert_eq!(state.snap(33), 30);
    assert_eq!(State::new(None).snap(33), 33);
}

#[test]
fn the_third_failed_write_in_a_row_means_no_answer() {
    let mut state = state_at(50);
    for _ in 1..MAX_WRITE_FAILURES {
        assert!(!state.write_failed());
    }
    assert!(state.write_failed());
    assert_eq!(state.brightness, Brightness::NotResponding);
    // after that nothing changes the row
    assert!(!state.event(10));
    state.sent(10);
    assert_eq!(state.brightness, Brightness::NotResponding);
}

#[test]
fn a_good_write_resets_the_failure_count() {
    let mut state = state_at(50);
    for _ in 1..MAX_WRITE_FAILURES {
        state.write_failed();
    }
    state.sent(40);
    for _ in 1..MAX_WRITE_FAILURES {
        assert!(!state.write_failed());
    }
}

// ---- mailbox ----

#[test]
fn the_mailbox_keeps_the_last_value_and_asks_for_one_job() {
    let shared = Shared::new();
    assert!(shared.offer(10));
    assert!(!shared.offer(20));
    assert!(!shared.offer(250));
    assert_eq!(shared.take(), Some(100));
    assert_eq!(shared.take(), None);
    assert!(shared.offer(5));
}

#[test]
fn a_retry_never_replaces_a_newer_value() {
    let shared = Shared::new();
    shared.put_back(10);
    assert_eq!(shared.take(), Some(10));
    shared.offer(30);
    shared.put_back(10);
    assert_eq!(shared.take(), Some(30));
}

#[test]
fn unsupported_clears_the_mailbox() {
    let shared = Shared::new();
    shared.offer(30);
    shared.set_unsupported();
    assert_eq!(shared.brightness(), Brightness::Unsupported);
    assert_eq!(shared.take(), None);
}

/// A shared state whose panel answered at `percent`.
fn shared_at(percent: u8) -> Arc<Shared> {
    let shared = Shared::new();
    lock(&shared.state).read_done(percent, vec![0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
    shared
}

#[test]
fn a_write_that_is_the_newest_is_the_level_the_row_shows() {
    let shared = shared_at(50);
    shared.wrote(30);
    assert_eq!(shared.brightness(), Brightness::Level { percent: 30 });
}

#[test]
fn a_write_with_a_newer_value_waiting_leaves_the_row_alone() {
    let shared = shared_at(50);
    // The drag is ahead: 40 waits in the mailbox while 30 goes out.
    assert!(shared.offer(40));
    shared.wrote(30);
    assert_eq!(
        shared.brightness(),
        Brightness::Level { percent: 50 },
        "the row does not go back to 30"
    );
    // The newer one goes out and is the row.
    assert_eq!(shared.take(), Some(40));
    shared.wrote(40);
    assert_eq!(shared.brightness(), Brightness::Level { percent: 40 });
}

#[test]
fn the_echo_of_a_superseded_write_is_still_ours() {
    let shared = shared_at(50);
    shared.offer(40);
    shared.wrote(30);
    // Its event arrives: our own echo, not a change from elsewhere.
    assert!(!lock(&shared.state).event(30));
}

#[test]
fn a_superseded_write_still_resets_the_failure_count() {
    let mut state = state_at(50);
    for _ in 1..MAX_WRITE_FAILURES {
        state.write_failed();
    }
    state.sent_superseded(40);
    for _ in 1..MAX_WRITE_FAILURES {
        assert!(!state.write_failed());
    }
    assert_eq!(state.brightness, Brightness::Level { percent: 50 });
}

#[test]
fn clearing_the_mailbox_lets_the_next_offer_ask_for_a_job_again() {
    // A `Job::Write` that found no panel left the value behind: `offer` said `false` for ever.
    let shared = Shared::new();
    assert!(shared.offer(30));
    assert!(!shared.offer(40), "stuck: a write is believed to be queued");
    shared.clear_mailbox();
    assert!(shared.offer(50));
}

#[test]
fn a_panel_that_opens_starts_checking_with_the_last_level_and_an_empty_mailbox() {
    let shared = shared_at(70);
    shared.offer(30);
    shared.begin();
    assert_eq!(
        shared.brightness(),
        Brightness::Checking { cached: Some(70) }
    );
    assert!(shared.offer(20), "no value from the old panel waits");
    // Not responding or unsupported leaves no cache.
    lock(&shared.state).brightness = Brightness::NotResponding;
    shared.begin();
    assert_eq!(shared.brightness(), Brightness::Checking { cached: None });
}

// ---- machine tests (`cargo test -p dbb-win display::wmi -- --ignored --nocapture`) ----

/// Joins the multithreaded apartment for the length of a test.
struct Apartment;

impl Apartment {
    fn join() -> Self {
        // SAFETY: a plain call; balanced by `Drop`.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .expect("CoInitializeEx");
        Self
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: balances the `CoInitializeEx` of `join`.
        unsafe { CoUninitialize() };
    }
}

/// A desktop has no `WmiMonitorBrightness` instance: `Panel::open` is `Ok(None)` and the row is `Unsupported`. Reads
/// only; nothing is written.
#[test]
#[ignore = "machine test: reads WMI"]
fn a_desktop_has_no_panel() {
    let _apartment = Apartment::join();
    let started = Instant::now();
    let services = com::connect("ROOT\\WMI").expect("connect");
    let connected = started.elapsed();
    let found = com::instances(&services).expect("instances");
    println!(
        "wmi: connect {connected:?}, WmiMonitorBrightness instances: {} ({:?} in all)",
        found.len(),
        started.elapsed()
    );
    for i in &found {
        println!(
            "wmi: instance {} at {} of {:?}",
            i.name, i.current, i.levels
        );
    }
    let shared = Shared::new();
    let notify: Notify = Arc::new(|| {});
    let started = Instant::now();
    let panel = Panel::open(&shared, &notify, &[]).expect("open");
    println!(
        "wmi: Panel::open with no display -> {} in {:?}",
        if panel.is_some() { "Some" } else { "None" },
        started.elapsed()
    );
    assert!(panel.is_none());
    assert_eq!(shared.brightness(), Brightness::Unsupported);
}

/// The sink machinery on an event that can be made on any machine: a process creation, seen through an intrinsic
/// `__InstanceCreationEvent` (WMI polls for it inside the service, `WITHIN 1`). Proves `Indicate`, the stub and the cancel.
#[test]
#[ignore = "machine test: starts a short-lived cmd.exe"]
fn the_sink_receives_an_event_and_cancels() {
    let _apartment = Apartment::join();
    let services = com::connect("ROOT\\CIMV2").expect("connect");
    let (tx, rx) = mpsc::channel();
    let on_event: OnEvent = Arc::new(move |_| {
        let _ = tx.send(());
    });
    let query =
        "SELECT * FROM __InstanceCreationEvent WITHIN 1 WHERE TargetInstance ISA 'Win32_Process'";
    let subscription = Subscription::start(&services, query, on_event).expect("start");
    let started = Instant::now();
    std::process::Command::new("cmd")
        .args(["/c", "exit"])
        .status()
        .expect("cmd");
    let got = rx.recv_timeout(Duration::from_secs(10));
    println!("wmi: sink event after {:?}: {got:?}", started.elapsed());
    subscription.cancel();
    assert!(got.is_ok(), "no event reached the sink");
}
