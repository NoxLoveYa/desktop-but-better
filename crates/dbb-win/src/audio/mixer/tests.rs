use std::sync::mpsc::channel;

use super::group::{
    diff_ids, group_key, keep, recovery, rows_of, Candidate, Recovery, SessionFacts, SessionState,
    SYSTEM_GROUP,
};
use super::worker::coalesce;
use super::*;
use crate::audio::app::{Process, Reading};

fn process(pid: u32, image: Option<&str>, aumid: Option<&str>) -> Process {
    Process {
        pid,
        image: image.map(str::to_string),
        aumid: aumid.map(str::to_string),
    }
}

fn key(device: &str, group: &str) -> RowKey {
    RowKey {
        device_id: device.to_string(),
        group: group.to_string(),
    }
}

fn row(k: &RowKey, volume: f32, muted: bool) -> Row {
    Row {
        key: k.clone(),
        pid: 1,
        image: None,
        aumid: None,
        display_name: None,
        system: false,
        active: true,
        volume,
        muted,
    }
}

fn facts(device: &str, p: Process, active: bool, volume: f32, muted: bool) -> SessionFacts {
    SessionFacts {
        device_id: device.to_string(),
        group: group_key(false, &p),
        system: false,
        active,
        process: p,
        display_name: None,
        reading: Reading { volume, muted },
    }
}

fn system_facts(device: &str) -> SessionFacts {
    SessionFacts {
        device_id: device.to_string(),
        group: group_key(true, &Process::default()),
        system: true,
        active: false,
        process: Process::default(),
        display_name: None,
        reading: Reading {
            volume: 1.0,
            muted: false,
        },
    }
}

// --- group keys -----------------------------------------------------------------------------------------------------

#[test]
fn the_group_key_is_the_aumid_in_lower_case_whatever_the_image() {
    let a = process(
        1,
        Some("C:\\a\\x.exe"),
        Some("SpotifyAB.SpotifyMusic!Spotify"),
    );
    let b = process(
        2,
        Some("C:\\b\\y.exe"),
        Some(" spotifyab.spotifymusic!spotify "),
    );
    assert_eq!(group_key(false, &a), "aumid:spotifyab.spotifymusic!spotify");
    assert_eq!(group_key(false, &a), group_key(false, &b));
}

#[test]
fn the_group_key_is_the_image_path_without_case_or_slash_kind() {
    let a = process(1, Some("C:\\Program Files\\Discord\\Discord.exe"), None);
    let b = process(2, Some(" c:/program files/DISCORD/discord.exe"), None);
    assert_eq!(
        group_key(false, &a),
        "path:c:\\program files\\discord\\discord.exe"
    );
    assert_eq!(
        group_key(false, &a),
        group_key(false, &b),
        "two processes, one row"
    );
    let other = process(3, Some("C:\\Program Files\\Discord\\Update.exe"), None);
    assert_ne!(group_key(false, &a), group_key(false, &other));
}

#[test]
fn the_group_key_falls_back_to_the_pid_and_an_empty_text_is_none() {
    assert_eq!(group_key(false, &process(42, None, None)), "pid:42");
    assert_eq!(
        group_key(false, &process(42, Some("  "), Some(""))),
        "pid:42"
    );
    assert_eq!(
        group_key(false, &process(42, Some("C:\\a.exe"), Some(" "))),
        "path:c:\\a.exe"
    );
}

#[test]
fn the_system_sounds_session_has_its_own_group_whatever_its_process() {
    assert_eq!(group_key(true, &Process::default()), SYSTEM_GROUP);
    assert_eq!(
        group_key(true, &process(5, Some("C:\\a.exe"), Some("A!B"))),
        SYSTEM_GROUP
    );
}

#[test]
fn the_state_comes_from_the_raw_value() {
    assert_eq!(SessionState::from_raw(0), SessionState::Inactive);
    assert_eq!(SessionState::from_raw(1), SessionState::Active);
    assert_eq!(SessionState::from_raw(2), SessionState::Expired);
    assert_eq!(SessionState::from_raw(9), SessionState::Inactive);
}

// --- filtering ------------------------------------------------------------------------------------------------------

fn shows(pid: u32, state: SessionState, system: bool, p: &Process, own: u32) -> bool {
    keep(
        &Candidate {
            pid,
            state,
            system,
            process: p,
        },
        own,
    )
}

#[test]
fn an_expired_session_never_shows() {
    let p = process(7, Some("C:\\a.exe"), None);
    assert!(!shows(7, SessionState::Expired, false, &p, 1));
    assert!(!shows(
        0,
        SessionState::Expired,
        true,
        &Process::default(),
        1
    ));
}

#[test]
fn our_own_sessions_do_not_show() {
    let own = process(100, Some("C:\\dbb.exe"), None);
    assert!(!shows(100, SessionState::Active, false, &own, 100));
    assert!(!shows(100, SessionState::Inactive, false, &own, 100));
    // A WebView2 helper of ours answers with our process.
    let helper = process(100, Some("C:\\dbb.exe"), None);
    assert!(!shows(555, SessionState::Active, false, &helper, 100));
    assert!(shows(
        7,
        SessionState::Active,
        false,
        &process(7, Some("C:\\a.exe"), None),
        100
    ));
}

#[test]
fn an_inactive_session_of_a_process_that_is_gone_does_not_show() {
    let gone = process(7, None, None);
    assert!(!shows(7, SessionState::Inactive, false, &gone, 1));
    let alive = process(7, Some("C:\\a.exe"), None);
    assert!(shows(7, SessionState::Inactive, false, &alive, 1));
}

#[test]
fn an_active_session_shows_even_when_its_process_cannot_be_opened() {
    let closed = process(7, None, None);
    assert!(shows(7, SessionState::Active, false, &closed, 1));
}

#[test]
fn the_system_sounds_session_shows_with_pid_zero_and_no_process() {
    assert!(shows(
        0,
        SessionState::Inactive,
        true,
        &Process::default(),
        1
    ));
    assert!(shows(0, SessionState::Active, true, &Process::default(), 1));
}

// --- rows -----------------------------------------------------------------------------------------------------------

#[test]
fn the_level_of_a_row_is_its_loudest_session_muted_only_when_all_are() {
    let p = |pid| process(pid, Some("C:\\d\\discord.exe"), None);
    let rows = rows_of(&[
        facts("dev", p(1), true, 0.3, true),
        facts("dev", p(2), false, 0.8, false),
        facts("dev", p(3), false, 0.5, true),
    ]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].volume, 0.8);
    assert!(!rows[0].muted, "one session is not muted");

    let all_muted = rows_of(&[
        facts("dev", p(1), true, 0.3, true),
        facts("dev", p(2), false, 0.8, true),
    ]);
    assert!(all_muted[0].muted);
    assert_eq!(all_muted[0].volume, 0.8);
}

#[test]
fn several_processes_of_one_image_are_one_row_led_by_the_active_one() {
    let image = Some("C:\\Discord\\Discord.exe");
    let rows = rows_of(&[
        facts("dev", process(10, image, None), false, 1.0, false),
        facts("dev", process(20, image, None), true, 1.0, false),
    ]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].pid, 20, "the active session's process");
    assert!(rows[0].active);
    assert_eq!(rows[0].key, key("dev", "path:c:\\discord\\discord.exe"));
}

#[test]
fn the_same_app_on_two_devices_is_two_rows() {
    let p = process(10, Some("C:\\a.exe"), None);
    let rows = rows_of(&[
        facts("dev1", p.clone(), true, 0.5, false),
        facts("dev2", p, true, 0.9, false),
    ]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].key.device_id, "dev1");
    assert_eq!(rows[1].key.device_id, "dev2");
    assert_eq!((rows[0].volume, rows[1].volume), (0.5, 0.9));
}

#[test]
fn rows_come_active_first_then_inactive_and_the_system_sounds_last() {
    let rows = rows_of(&[
        system_facts("dev"),
        facts(
            "dev",
            process(1, Some("C:\\idle.exe"), None),
            false,
            1.0,
            false,
        ),
        facts(
            "dev",
            process(2, Some("C:\\play.exe"), None),
            true,
            1.0,
            false,
        ),
        facts(
            "dev",
            process(3, Some("C:\\idle2.exe"), None),
            false,
            1.0,
            false,
        ),
    ]);
    let groups: Vec<&str> = rows.iter().map(|r| r.key.group.as_str()).collect();
    assert_eq!(
        groups,
        [
            "path:c:\\play.exe",
            "path:c:\\idle.exe",
            "path:c:\\idle2.exe",
            "system"
        ]
    );
    assert!(rows[3].system);
}

#[test]
fn a_row_takes_the_first_display_name_that_is_not_empty() {
    let image = Some("C:\\s.exe");
    let mut a = facts("dev", process(1, image, None), false, 1.0, false);
    let mut b = facts("dev", process(2, image, None), false, 1.0, false);
    a.display_name = None;
    b.display_name = Some("Spotify".to_string());
    assert_eq!(rows_of(&[a, b])[0].display_name.as_deref(), Some("Spotify"));
}

#[test]
fn no_session_is_no_row() {
    assert!(rows_of(&[]).is_empty());
}

// --- the endpoint set and failures ----------------------------------------------------------------------------------

#[test]
fn the_endpoint_set_diff_lists_what_came_and_what_went() {
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (added, removed) = diff_ids(&s(&["a", "b"]), &s(&["b", "c"]));
    assert_eq!(added, s(&["c"]));
    assert_eq!(removed, s(&["a"]));
    let (added, removed) = diff_ids(&s(&["a"]), &s(&["a"]));
    assert!(added.is_empty() && removed.is_empty());
}

#[test]
fn a_failed_set_asks_for_the_fitting_recovery() {
    assert_eq!(recovery(0x8889_0010_u32 as i32), Recovery::Rebuild); // service not running
    assert_eq!(recovery(0x8007_06BA_u32 as i32), Recovery::Rebuild); // RPC server unavailable
    assert_eq!(recovery(0x8889_0004_u32 as i32), Recovery::Rescan); // device invalidated
    assert_eq!(recovery(0x8007_0057_u32 as i32), Recovery::Nothing); // invalid argument
}

// --- coalesce -------------------------------------------------------------------------------------------------------

#[test]
fn queued_volume_sets_of_one_row_are_applied_as_the_last_one() {
    let k = key("dev", "g");
    let (tx, rx) = channel();
    for v in [0.2, 0.3, 0.4] {
        tx.send(Job::SetVolume(k.clone(), v)).unwrap();
    }
    let mut next = None;
    assert_eq!(coalesce(&rx, &k, 0.1, &mut next), (0.4, 4));
    assert!(next.is_none());
}

#[test]
fn a_set_of_another_row_ends_the_coalescing_and_stays_queued() {
    let (k, other) = (key("dev", "g"), key("dev", "h"));
    let (tx, rx) = channel();
    tx.send(Job::SetVolume(k.clone(), 0.5)).unwrap();
    tx.send(Job::SetVolume(other.clone(), 0.9)).unwrap();
    tx.send(Job::SetVolume(k.clone(), 0.6)).unwrap();
    let mut next = None;
    assert_eq!(coalesce(&rx, &k, 0.1, &mut next), (0.5, 2));
    assert!(matches!(next, Some(Job::SetVolume(ref o, v)) if *o == other && v == 0.9));
    assert!(
        matches!(rx.try_recv(), Ok(Job::SetVolume(..))),
        "the later set is still queued"
    );
}

#[test]
fn a_mute_or_a_row_on_another_device_ends_the_coalescing() {
    let k = key("dev", "g");
    let (tx, rx) = channel();
    tx.send(Job::SetMuted(k.clone(), true)).unwrap();
    let mut next = None;
    assert_eq!(coalesce(&rx, &k, 0.1, &mut next), (0.1, 1));
    assert!(matches!(next, Some(Job::SetMuted(_, true))));

    let (tx, rx) = channel();
    tx.send(Job::SetVolume(key("dev2", "g"), 0.7)).unwrap();
    let mut next = None;
    assert_eq!(coalesce(&rx, &k, 0.1, &mut next), (0.1, 1));
    assert!(matches!(next, Some(Job::SetVolume(..))));
}

#[test]
fn an_empty_queue_leaves_the_set_alone() {
    let k = key("dev", "g");
    let (_tx, rx) = channel::<Job>();
    let mut next = None;
    assert_eq!(coalesce(&rx, &k, 0.25, &mut next), (0.25, 1));
    assert!(next.is_none());
}

// --- pending holds --------------------------------------------------------------------------------------------------

#[test]
fn a_read_changes_the_rows_and_says_so_only_when_they_differ() {
    let k = key("dev", "g");
    let mut s = Shared::default();
    assert!(s.publish(vec![row(&k, 0.5, false)]));
    assert!(!s.publish(vec![row(&k, 0.5, false)]));
    assert!(s.publish(vec![row(&k, 0.6, false)]));
    assert!(s.publish(vec![]), "a row that went");
}

#[test]
fn a_read_does_not_overwrite_a_row_with_a_set_pending() {
    let k = key("dev", "g");
    let mut s = Shared::default();
    s.publish(vec![row(&k, 0.5, false)]);
    assert!(s.volume_set(&k, 0.2));
    s.publish(vec![row(&k, 0.5, false)]); // older than the set
    assert_eq!(s.rows[0].volume, 0.2);
    s.applied(&k, 1);
    s.publish(vec![row(&k, 0.2, false)]);
    s.publish(vec![row(&k, 0.9, false)]); // changed from outside
    assert_eq!(s.rows[0].volume, 0.9, "nothing pending: the system's value");
}

#[test]
fn the_hold_is_per_row() {
    let (a, b) = (key("dev", "a"), key("dev", "b"));
    let mut s = Shared::default();
    s.publish(vec![row(&a, 0.5, false), row(&b, 0.5, false)]);
    s.volume_set(&a, 0.1);
    s.publish(vec![row(&a, 0.5, false), row(&b, 0.8, true)]);
    assert_eq!(s.rows[0].volume, 0.1, "held");
    assert_eq!((s.rows[1].volume, s.rows[1].muted), (0.8, true), "free");
}

#[test]
fn the_hold_lasts_until_every_set_of_the_row_is_applied() {
    let k = key("dev", "g");
    let mut s = Shared::default();
    s.publish(vec![row(&k, 0.5, false)]);
    s.volume_set(&k, 0.4);
    s.volume_set(&k, 0.3);
    s.muted_set(&k, true);
    s.applied(&k, 2);
    assert!(s.is_pending(&k), "one set is still queued");
    s.publish(vec![row(&k, 0.5, false)]);
    assert_eq!((s.rows[0].volume, s.rows[0].muted), (0.3, true));
    s.applied(&k, 1);
    assert!(!s.is_pending(&k));
    s.applied(&k, 5);
    assert!(s.pending.is_empty(), "too many applied is harmless");
}

#[test]
fn a_hold_keeps_the_mute_the_ui_set_too() {
    let k = key("dev", "g");
    let mut s = Shared::default();
    s.publish(vec![row(&k, 0.5, false)]);
    assert!(s.muted_set(&k, true));
    s.publish(vec![row(&k, 0.5, false)]);
    assert!(s.rows[0].muted);
}

#[test]
fn raising_the_volume_above_zero_unmutes_and_zero_does_not() {
    let k = key("dev", "g");
    let mut s = Shared::default();
    s.publish(vec![row(&k, 0.5, true)]);
    s.volume_set(&k, 0.0);
    assert!(s.rows[0].muted);
    s.volume_set(&k, 0.1);
    assert!(!s.rows[0].muted);
}

#[test]
fn a_set_for_a_row_that_is_not_there_does_nothing() {
    let mut s = Shared::default();
    s.publish(vec![row(&key("dev", "a"), 0.5, false)]);
    assert!(!s.volume_set(&key("dev", "zz"), 0.1));
    assert!(!s.muted_set(&key("other", "a"), true));
    assert!(s.pending.is_empty());
}

#[test]
fn a_held_row_that_went_and_came_back_is_not_held_to_a_stale_value() {
    let k = key("dev", "g");
    let mut s = Shared::default();
    s.publish(vec![row(&k, 0.5, false)]);
    s.volume_set(&k, 0.2);
    s.publish(vec![]); // the row went
    s.publish(vec![row(&k, 0.7, false)]); // no held row to copy: the read stands
    assert_eq!(s.rows[0].volume, 0.7);
}

// --- the machine ----------------------------------------------------------------------------------------------------

/// Reads this PC: every active output, its apps, grouped. Read-only (no volume or mute call). Run with
/// `cargo test -p dbb-win mixer_machine -- --ignored --nocapture`.
#[test]
#[ignore = "reads the audio devices of this PC"]
fn mixer_machine_lists_the_groups_of_this_pc() {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    // SAFETY: balanced by the `CoUninitialize` below, after every COM object of the test is gone.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let (tx, _rx) = channel();
    let rows = {
        let mut core = super::worker::Core::new(tx).expect("Core Audio");
        core.sync();
        core.read()
    };
    for r in &rows {
        let short = |s: &str| s.rsplit(['\\', '.']).next().unwrap_or(s).to_string();
        let image = r
            .image
            .as_deref()
            .map(|i| i.rsplit('\\').next().unwrap_or(i));
        println!(
            "device ..{} | {:<9} | pid {:>6} | {:<22} | active {:<5} | vol {:.2} | muted {:<5} | group {}",
            short(&r.key.device_id).trim_start_matches('{').chars().take(8).collect::<String>(),
            if r.system { "system" } else { "app" },
            r.pid,
            image.unwrap_or("-"),
            r.active,
            r.volume,
            r.muted,
            r.key.group,
        );
    }
    println!("{} rows", rows.len());
    if com {
        // SAFETY: balances the successful `CoInitializeEx`.
        unsafe { CoUninitialize() };
    }
}
