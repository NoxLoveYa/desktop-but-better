use super::state::{arrange, classify, guid_string, pick, ssid_text, wake_for, Candidate, Wake};
use super::*;
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_NOTIFICATION_SOURCE_ACM, WLAN_NOTIFICATION_SOURCE_MSM,
};

mod worker;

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
