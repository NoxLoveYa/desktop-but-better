use super::*;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The service is one per process: the tests that start or stop it run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn wifi(ssid: &str, quality: u32) -> WifiNetwork {
    WifiNetwork {
        ssid: ssid.into(),
        quality,
        secured: true,
        connected: false,
        profile: None,
        interface: GUID::zeroed(),
    }
}

fn candidate(connectivity: Connectivity, kind: Kind, physical: bool, name: &str) -> Candidate {
    Candidate {
        connectivity,
        kind,
        physical,
        name: name.into(),
    }
}

#[test]
fn the_quality_maps_to_bars_in_thirds_with_a_dot_for_a_weak_signal() {
    let at = |q| bars(q);
    assert_eq!(
        (
            at(0),
            at(19),
            at(20),
            at(44),
            at(45),
            at(69),
            at(70),
            at(100)
        ),
        (0, 0, 1, 1, 2, 2, 3, 3)
    );
    assert_eq!(bars(1000), 3, "a value over 100 is still the top");
}

#[test]
fn the_flags_say_internet_local_or_none() {
    assert_eq!(connectivity_of(0), Connectivity::None);
    assert_eq!(connectivity_of(64), Connectivity::Internet);
    assert_eq!(connectivity_of(1024), Connectivity::Internet);
    assert_eq!(connectivity_of(64 | 32), Connectivity::Internet);
    assert_eq!(connectivity_of(32), Connectivity::Local);
    assert_eq!(
        connectivity_of(16 | 256),
        Connectivity::Local,
        "subnet only"
    );
    assert_eq!(connectivity_of(1), Connectivity::Local, "no traffic");
    assert!(
        Connectivity::None < Connectivity::Local && Connectivity::Local < Connectivity::Internet
    );
}

#[test]
fn the_adapter_type_decides_wired_or_wifi_and_whether_it_is_physical() {
    assert_eq!(classify(6), (Kind::Wired, true));
    assert_eq!(classify(71), (Kind::WiFi, true));
    assert_eq!(classify(243), (Kind::Wired, true));
    // PPP, a tunnel, loopback: not physical.
    for t in [23, 131, 24, 53, 0] {
        assert_eq!(classify(t), (Kind::Wired, false), "{t}");
    }
}

#[test]
fn the_shown_connection_reaches_farthest_then_is_physical_then_wired() {
    use Connectivity::{Internet, Local, None as Off};
    assert!(pick(&[]).is_none());
    assert!(
        pick(&[candidate(Off, Kind::Wired, true, "x")]).is_none(),
        "nothing connected"
    );
    let wifi_net = candidate(Internet, Kind::WiFi, true, "home");
    let wired = candidate(Internet, Kind::Wired, true, "Network");
    let vpn = candidate(Internet, Kind::Wired, false, "vpn");
    let local = candidate(Local, Kind::Wired, true, "lab");
    assert_eq!(
        pick(&[wifi_net.clone(), wired.clone()]),
        Some(&wired),
        "wired over Wi-Fi"
    );
    assert_eq!(pick(&[wired.clone(), wifi_net.clone()]), Some(&wired));
    assert_eq!(
        pick(&[vpn.clone(), wifi_net.clone()]),
        Some(&wifi_net),
        "a virtual adapter loses"
    );
    assert_eq!(
        pick(&[local.clone(), wifi_net.clone()]),
        Some(&wifi_net),
        "internet over local"
    );
    assert_eq!(pick(std::slice::from_ref(&local)), Some(&local));
}

#[test]
fn the_list_is_strongest_first_one_per_name_and_limited() {
    let list = vec![
        wifi("b", 40),
        wifi("a", 40),
        wifi("far", 5),
        wifi("near", 90),
        wifi("", 99),
        wifi("a", 10),
    ];
    let names: Vec<_> = arrange(list).into_iter().map(|n| n.ssid).collect();
    assert_eq!(
        names,
        ["near", "a", "b", "far"],
        "ties by name; the hidden network is out; one entry per name"
    );

    let many: Vec<_> = (0..25)
        .map(|i| wifi(&format!("net{i:02}"), 100 - i))
        .collect();
    let out = arrange(many);
    assert_eq!(out.len(), MAX_NETWORKS);
    assert_eq!(
        (out[0].ssid.as_str(), out[9].ssid.as_str()),
        ("net00", "net09")
    );
}

#[test]
fn the_connected_network_survives_the_limit_and_duplicates_keep_the_best() {
    let mut many: Vec<_> = (0..25)
        .map(|i| wifi(&format!("net{i:02}"), 100 - i))
        .collect();
    many[24].connected = true;
    let out = arrange(many);
    assert_eq!(out.len(), MAX_NETWORKS);
    assert_eq!(out[MAX_NETWORKS - 1].ssid, "net24");
    assert!(out[MAX_NETWORKS - 1].connected);

    // Two entries of one name: the connected one wins over a stronger one.
    let mut a = wifi("home", 30);
    a.connected = true;
    let b = wifi("home", 80);
    let out = arrange(vec![b, a]);
    assert_eq!(out.len(), 1);
    assert!(out[0].connected);
    // Then the one with a profile.
    let mut known = wifi("cafe", 20);
    known.profile = Some("cafe".into());
    let out = arrange(vec![wifi("cafe", 60), known]);
    assert_eq!(out[0].profile.as_deref(), Some("cafe"));
}

#[test]
fn a_guid_prints_as_the_adapter_name_does() {
    let g = GUID::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
    assert_eq!(guid_string(&g), "{01234567-89AB-CDEF-0123-456789ABCDEF}");
}

#[test]
fn an_ssid_is_cut_at_its_length() {
    let mut bytes = [0u8; 32];
    bytes[..4].copy_from_slice(b"home");
    bytes[4..8].copy_from_slice(b"JUNK");
    assert_eq!(ssid_text(4, &bytes), "home");
    assert_eq!(ssid_text(0, &bytes), "");
    assert_eq!(
        ssid_text(99, &[b'a'; 32]).len(),
        32,
        "a length past the buffer is cut"
    );
    bytes[..2].copy_from_slice(&[0xff, 0xfe]);
    assert!(
        !ssid_text(2, &bytes).is_empty(),
        "invalid UTF-8 is replaced, not dropped"
    );
}

#[test]
fn the_notifications_that_matter_wake_the_worker() {
    let acm = WLAN_NOTIFICATION_SOURCE_ACM.0;
    let msm = WLAN_NOTIFICATION_SOURCE_MSM.0;
    for code in [21, 13, 14] {
        assert_eq!(wake_for(acm, code), Wake::Link, "acm {code}");
    }
    assert_eq!(
        (wake_for(acm, 10), wake_for(acm, 11)),
        (Wake::Done, Wake::Failed)
    );
    for code in [7, 8, 18, 19] {
        assert_eq!(wake_for(acm, code), Wake::List, "acm {code}");
    }
    for code in [4, 7, 10] {
        assert_eq!(wake_for(msm, code), Wake::Link, "msm {code}");
    }
    assert_eq!(wake_for(msm, 8), Wake::Signal);
    // Profile changes, connection start, other sources: nothing the item shows.
    assert_eq!(wake_for(acm, 15), Wake::No);
    assert_eq!(wake_for(acm, 9), Wake::No);
    assert_eq!(wake_for(msm, 1), Wake::No);
    assert_eq!(wake_for(0x4, 10), Wake::No);
}

#[test]
fn nothing_is_sent_while_the_service_does_not_run() {
    let _one = lock(&ONE_AT_A_TIME);
    stop();
    scan();
    scan_done();
    assert!(!connect(&WifiNetwork {
        profile: Some("p".into()),
        ..wifi("x", 50)
    }));
    assert!(
        !connect(&wifi("x", 50)),
        "no profile: nothing to connect with"
    );
    assert_eq!(state(), State::default());
    assert!(!running());
}

/// Opens the list as the popover does (a scan request, then the list; nothing is connected) and prints it. Run by
/// hand: `cargo test -p dbb-win lists_the_wifi_networks -- --ignored --nocapture`.
#[test]
#[ignore = "asks the Wi-Fi adapter for a scan"]
fn lists_the_wifi_networks_like_the_popover() {
    let _one = lock(&ONE_AT_A_TIME);
    let count = Arc::new(AtomicU32::new(0));
    let seen = count.clone();
    start(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    })
    .expect("the worker starts");
    scan();
    let begun = Instant::now();
    while !state().listed && begun.elapsed() < Duration::from_millis(5000) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = state();
    println!(
        "network state: {s:?}\nwoke the UI {} times",
        count.load(Ordering::SeqCst)
    );
    assert!(s.networks.len() <= MAX_NETWORKS);
    if s.wifi_adapter {
        assert!(s.listed, "the list was read");
    } else {
        assert!(s.networks.is_empty());
    }
    scan_done();
    assert!(state().networks.is_empty() && !state().listed);
    stop();
}

/// Starts the real service (read only: nothing is connected or scanned), waits for its first read and stops it.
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
    while count.load(Ordering::SeqCst) == 0 && begun.elapsed() < Duration::from_millis(3000) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = state();
    println!("network state: {s:?}");
    if !s.available {
        // No network list manager here (a stripped system, a container): the worker waits, hidden, and stops.
        eprintln!("skipped: the network list manager does not answer on this machine");
        assert_eq!(s, State::default());
        stop();
        assert!(!running());
        return;
    }
    assert!(
        s.networks.is_empty() && !s.listed,
        "no list before a scan was asked for"
    );
    assert!(s.bars <= 3);
    if s.connectivity == Connectivity::None {
        assert_eq!(s.kind, None);
    }
    stop();
    assert!(!running());
    assert_eq!(state(), State::default());
}

// --- the state logic, without the system -------------------------------------------------------------------

#[test]
fn a_signal_change_wakes_only_when_the_bars_change() {
    // Quality 50 is 2 bars; 60 is still 2.
    assert_eq!(resolve(Wake::Signal, Some(60), 2), Wake::No);
    assert_eq!(resolve(Wake::Signal, Some(80), 2), Wake::Link);
    assert_eq!(resolve(Wake::Signal, Some(10), 2), Wake::Link);
    assert_eq!(
        resolve(Wake::Signal, Some(60), u8::MAX),
        Wake::Link,
        "nothing shown yet"
    );
    assert_eq!(
        resolve(Wake::Signal, None, 2),
        Wake::Link,
        "no data: read to be safe"
    );
}

#[test]
fn a_completion_with_a_reason_code_is_a_failure() {
    assert_eq!(resolve(Wake::Done, Some(0), 0), Wake::Done);
    assert_eq!(resolve(Wake::Done, None, 0), Wake::Done);
    assert_eq!(resolve(Wake::Done, Some(0x0002_8001), 0), Wake::Failed);
    assert_eq!(resolve(Wake::Failed, None, 0), Wake::Failed);
    assert_eq!(resolve(Wake::Link, Some(5), 0), Wake::Link);
}

#[test]
fn an_attempt_only_follows_what_was_asked_for_here() {
    use Attempt::{Connecting, Failed, None as Idle};
    assert_eq!(
        (
            attempt_done(Connecting),
            attempt_done(Idle),
            attempt_done(Failed)
        ),
        (Idle, Idle, Failed)
    );
    assert_eq!(
        (
            attempt_failed(Connecting),
            attempt_failed(Idle),
            attempt_failed(Failed)
        ),
        (Failed, Idle, Failed)
    );
}

fn up(bars: u8) -> State {
    State {
        available: true,
        connectivity: Connectivity::Internet,
        kind: Some(Kind::WiFi),
        wifi_adapter: true,
        bars,
        ..State::default()
    }
}

fn listed(bars: u8) -> State {
    State {
        listed: true,
        networks: vec![wifi("a", 50)],
        ..up(bars)
    }
}

/// The loop's system: scripted answers, and the jobs it sends itself after each read (so every job is a batch of
/// its own).
struct Fake {
    jobs: Sender<Job>,
    /// Sent one per read.
    script: std::collections::VecDeque<Job>,
    reads: std::collections::VecDeque<Option<State>>,
    binds: std::collections::VecDeque<bool>,
    connect_ok: bool,
    log: Vec<&'static str>,
}

impl Backend for Fake {
    fn bind(&mut self) -> bool {
        self.log.push("bind");
        self.binds.pop_front().unwrap_or(true)
    }
    fn read(&mut self, _: bool) -> Option<State> {
        self.log.push("read");
        if let Some(job) = self.script.pop_front() {
            self.jobs.send(job).unwrap();
        }
        self.reads.pop_front().unwrap_or_else(|| Some(up(3)))
    }
    fn scan(&mut self) {
        self.log.push("scan");
    }
    fn connect(&mut self, _: &GUID, _: &str) -> bool {
        self.log.push("connect");
        self.connect_ok
    }
}

/// Runs the loop on a fake as generation `generation` (`None`: the current one); returns the fake and the states
/// that the loop announced (as the shared state read at each `notify`).
fn run_fake(
    script: Vec<Job>,
    reads: Vec<Option<State>>,
    binds: Vec<bool>,
    connect_ok: bool,
    generation: Option<u64>,
) -> (Fake, Vec<State>) {
    let (jobs, queue) = channel();
    let mut fake = Fake {
        jobs,
        script: script.into(),
        reads: reads.into(),
        binds: binds.into(),
        connect_ok,
        log: Vec::new(),
    };
    let announced = std::cell::RefCell::new(Vec::new());
    let generation = generation.unwrap_or_else(|| GENERATION.load(Ordering::Acquire));
    run(generation, &queue, &mut fake, &|| {
        announced.borrow_mut().push(state())
    });
    (fake, announced.into_inner())
}

/// Resets the globals the loop writes (the tests run one at a time).
fn fresh() {
    stop();
    set_wanted(false);
}

#[test]
fn a_burst_of_jobs_is_one_read() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (jobs, queue) = channel();
    for _ in 0..5 {
        jobs.send(Job::Refresh).unwrap();
    }
    jobs.send(Job::Backup).unwrap();
    drop(jobs);
    let (keep, _) = channel();
    let mut fake = Fake {
        jobs: keep,
        script: Default::default(),
        reads: Default::default(),
        binds: Default::default(),
        connect_ok: true,
        log: Vec::new(),
    };
    run(
        GENERATION.load(Ordering::Acquire),
        &queue,
        &mut fake,
        &|| {},
    );
    assert_eq!(
        fake.log,
        ["bind", "read"],
        "one bind for the backup wake, one read for all"
    );
}

#[test]
fn a_failed_read_binds_again_once_and_a_failed_bind_keeps_the_worker_waiting() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    // The first read answers; the backup wake finds the list manager gone and the bind fails: hidden, still alive;
    // the next wake binds again and shows the item.
    let script = vec![Job::Backup, Job::Refresh, Job::Stop];
    let reads = vec![Some(up(3)), None, None, Some(up(2))];
    let (fake, announced) = run_fake(script, reads, vec![false, true], true, None);
    assert_eq!(fake.log, ["read", "bind", "read", "read", "bind", "read"]);
    let shown: Vec<_> = announced.iter().map(|s| (s.available, s.bars)).collect();
    assert_eq!(
        shown,
        [(true, 3), (false, 0), (true, 2)],
        "visible, hidden, visible again"
    );
    assert_eq!(announced[1], State::default());
}

#[test]
fn a_read_that_fails_gets_one_bind_and_one_new_read() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let (fake, announced) = run_fake(
        vec![Job::Stop],
        vec![None, Some(up(1))],
        vec![true],
        true,
        None,
    );
    assert_eq!(fake.log, ["read", "bind", "read"]);
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].bars, 1);
}

#[test]
fn a_scan_request_scans_once_and_reads_the_list() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    set_wanted(true);
    let reads = vec![Some(up(3)), Some(listed(3)), Some(up(3))];
    let (fake, announced) = run_fake(
        vec![Job::Scan, Job::ScanDone, Job::Stop],
        reads,
        vec![],
        true,
        None,
    );
    assert_eq!(
        fake.log,
        ["read", "scan", "read", "read"],
        "one scan, and the close does not scan"
    );
    // The close drops the list without a wake: the read without it equals what was kept.
    assert_eq!(announced.len(), 2);
    assert!(announced[1].listed);
    set_wanted(false);
}

#[test]
fn a_connect_shows_connecting_then_the_result_and_the_close_drops_it() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    set_wanted(true);
    let connect = || Job::Connect {
        interface: GUID::zeroed(),
        profile: "p".into(),
    };
    let script = vec![
        Job::Scan,
        connect(),
        Job::Failed,
        connect(),
        Job::Done,
        connect(),
        Job::Failed,
        Job::Stop,
    ];
    let (_, announced) = run_fake(script, vec![Some(listed(3)); 8], vec![], true, None);
    let seen: Vec<_> = announced.iter().map(|s| s.attempt).collect();
    assert_eq!(
        seen,
        [
            Attempt::None,
            Attempt::Connecting,
            Attempt::Failed,
            Attempt::Connecting,
            Attempt::None,
            Attempt::Connecting,
            Attempt::Failed
        ]
    );
    set_wanted(false);
}

#[test]
fn a_refused_connect_fails_at_once() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    set_wanted(true);
    let connect = Job::Connect {
        interface: GUID::zeroed(),
        profile: "p".into(),
    };
    let (_, announced) = run_fake(
        vec![Job::Scan, connect, Job::Stop],
        vec![Some(listed(3)); 3],
        vec![],
        false,
        None,
    );
    assert_eq!(announced.last().map(|s| s.attempt), Some(Attempt::Failed));
    set_wanted(false);
}

#[test]
fn a_stopped_worker_publishes_and_announces_nothing() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let old = GENERATION.load(Ordering::Acquire);
    stop();
    let (fake, announced) = run_fake(
        vec![Job::Refresh],
        vec![Some(up(3))],
        vec![],
        true,
        Some(old),
    );
    assert_eq!(
        fake.log,
        ["read"],
        "it read once, found itself stopped and left"
    );
    assert!(announced.is_empty());
    assert_eq!(state(), State::default());
}

#[test]
fn the_list_flag_is_read_under_the_lock_so_a_late_publish_cannot_bring_the_list_back() {
    let _one = lock(&ONE_AT_A_TIME);
    fresh();
    let generation = GENERATION.load(Ordering::Acquire);
    set_wanted(true);
    let shown = publish(
        generation,
        State {
            attempt: Attempt::Connecting,
            ..listed(2)
        },
    )
    .unwrap();
    assert!(shown.listed && shown.attempt == Attempt::Connecting);
    assert_eq!(SHOWN_BARS.load(Ordering::Acquire), 2);
    assert_eq!(state(), shown);
    // The popover closes: the shared copy loses the list and the attempt at once ...
    set_wanted(false);
    assert!(state().networks.is_empty() && !state().listed && state().attempt == Attempt::None);
    assert!(state().available, "the rest of the state stays");
    // ... and a read that began before it cannot write them back.
    let late = publish(
        generation,
        State {
            attempt: Attempt::Connecting,
            ..listed(2)
        },
    )
    .unwrap();
    assert!(late.networks.is_empty() && !late.listed && late.attempt == Attempt::None);
    assert_eq!(state(), late);
    // A worker of an older generation writes nothing.
    assert!(publish(generation.wrapping_sub(1), up(0)).is_none());
    assert_eq!(state(), late);
}
