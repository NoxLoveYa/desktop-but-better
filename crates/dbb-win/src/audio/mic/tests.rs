use super::*;

fn session(device: &str, pid: u32, image: &str, activity: Activity) -> Session {
    Session {
        device_id: device.into(),
        pid,
        system: false,
        activity,
        image: Some(image.into()),
        aumid: None,
    }
}

fn ignore(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn only_active_sessions_are_users() {
    let sessions = [
        session("c1", 10, r"C:\Apps\Discord.exe", Activity::Active),
        session("c1", 11, r"C:\Apps\Steam.exe", Activity::Inactive),
        session("c1", 12, r"C:\Apps\Old.exe", Activity::Expired),
    ];
    let users = users_of(&sessions, &[]);
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].pid, 10);
    assert!(!users[0].ignored);
}

#[test]
fn the_system_session_is_skipped() {
    let mut system = session("c1", 0, "", Activity::Active);
    system.system = true;
    system.image = None;
    assert!(users_of(&[system], &[]).is_empty());
}

#[test]
fn processes_of_one_app_on_one_device_are_one_user() {
    let sessions = [
        session("c1", 10, r"C:\Apps\Discord.exe", Activity::Active),
        session("c1", 11, r"c:\apps\discord.exe", Activity::Active),
        session("c2", 12, r"C:\Apps\Discord.exe", Activity::Active),
    ];
    let users = users_of(&sessions, &[]);
    let seen: Vec<(&str, u32)> = users
        .iter()
        .map(|u| (u.device_id.as_str(), u.pid))
        .collect();
    assert_eq!(seen, [("c1", 10), ("c2", 12)]);
    assert_eq!(users[0].group, r"path:c:\apps\discord.exe");
}

#[test]
fn the_group_is_the_aumid_then_the_path_then_the_pid() {
    let mut packaged = session("c1", 10, r"C:\X\Teams.exe", Activity::Active);
    packaged.aumid = Some("MSTeams_8wekyb3d8bbwe!MSTeams".into());
    let mut anonymous = session("c1", 11, "", Activity::Active);
    anonymous.image = None;
    let users = users_of(&[packaged, anonymous], &[]);
    assert_eq!(users[0].group, "aumid:MSTeams_8wekyb3d8bbwe!MSTeams");
    assert_eq!(users[1].group, "pid:11");
}

#[test]
fn ignored_images_are_flagged_by_name_without_case_and_come_last() {
    let sessions = [
        session(
            "c1",
            10,
            r"C:\Windows\System32\nvcontainer.exe",
            Activity::Active,
        ),
        session("c1", 11, r"C:\Apps\Discord.exe", Activity::Active),
        session("c1", 12, r"C:\Apps\OBS.exe", Activity::Active),
    ];
    let users = users_of(&sessions, &ignore(&["NVContainer.EXE"]));
    let order: Vec<(u32, bool)> = users.iter().map(|u| (u.pid, u.ignored)).collect();
    assert_eq!(order, [(11, false), (12, false), (10, true)]);
}

#[test]
fn a_session_without_an_image_is_never_ignored() {
    let mut s = session("c1", 10, "", Activity::Active);
    s.image = None;
    assert!(!users_of(&[s], &ignore(&["nvcontainer.exe"]))[0].ignored);
}

#[test]
fn the_ignore_list_is_normalised() {
    let list = normalise_ignore(ignore(&[
        "  NVContainer.exe ",
        "",
        r"C:\Apps\Discord.exe",
        "nvcontainer.exe",
    ]));
    assert_eq!(list, ["nvcontainer.exe", "discord.exe"]);
}

#[test]
fn the_default_ignore_list_is_nvcontainer() {
    assert_eq!(DEFAULT_IGNORE, ["nvcontainer.exe"]);
}

fn user(ignored: bool) -> MicUser {
    MicUser {
        ignored,
        ..MicUser::default()
    }
}

fn with_users(users: Vec<MicUser>) -> MicState {
    MicState {
        users,
        ..MicState::default()
    }
}

#[test]
fn in_use_counts_users_that_are_not_ignored() {
    assert!(!in_use(&with_users(vec![])));
    assert!(!in_use(&with_users(vec![user(true), user(true)])));
    assert!(in_use(&with_users(vec![user(true), user(false)])));
}

#[test]
fn a_mute_reaches_console_and_a_different_communications_device() {
    assert_eq!(mute_targets(Some("a"), Some("a")), ["a"]);
    assert_eq!(mute_targets(Some("a"), Some("b")), ["a", "b"]);
    assert_eq!(mute_targets(Some("a"), None), ["a"]);
    assert_eq!(mute_targets(None, Some("b")), ["b"]);
    assert!(mute_targets(None, None).is_empty());
}

#[test]
fn muted_means_every_target_is_muted() {
    assert!(muted_of(&[true]));
    assert!(muted_of(&[true, true]));
    assert!(!muted_of(&[true, false]));
    assert!(!muted_of(&[false]));
    assert!(!muted_of(&[]));
}

#[test]
fn a_click_mutes_all_unless_all_are_muted() {
    assert!(toggle_of(&[false, false]));
    assert!(toggle_of(&[true, false]), "mixed: mute all");
    assert!(toggle_of(&[false, true]), "mixed: mute all");
    assert!(!toggle_of(&[true, true]), "all muted: unmute all");
    assert!(toggle_of(&[]));
}

fn read(volume: f32, muted: bool) -> MicState {
    MicState {
        available: true,
        volume,
        muted,
        devices: vec![Device::default()],
        ..MicState::default()
    }
}

#[test]
fn the_level_is_not_published_while_nobody_wants_it() {
    let mut shared = Shared::default();
    assert!(shared.publish(read(0.5, false), false), "the first read");
    // An app's AGC moves the level: nothing changes for the UI.
    assert!(!shared.publish(read(0.62, false), false));
    assert_eq!(shared.state.volume, 0.5);
    // The mute still comes through.
    assert!(shared.publish(read(0.7, true), false));
    assert!(shared.state.muted);
    assert_eq!(shared.state.volume, 0.5);
}

#[test]
fn the_level_is_published_while_the_popover_wants_it() {
    let mut shared = Shared::default();
    shared.publish(read(0.5, false), true);
    assert!(shared.publish(read(0.62, false), true));
    assert_eq!(shared.state.volume, 0.62);
}

#[test]
fn the_level_is_taken_again_when_the_popover_opens() {
    let mut shared = Shared::default();
    shared.publish(read(0.5, false), false);
    shared.publish(read(0.9, false), false);
    assert!(shared.publish(read(0.9, false), true));
    assert_eq!(shared.state.volume, 0.9);
}

#[test]
fn a_set_that_is_pending_holds_the_mute_and_the_level() {
    let mut shared = Shared::default();
    shared.publish(read(0.5, false), true);
    shared.muted_set(true);
    shared.volume_set(0.8);
    shared.publish(read(0.5, false), true);
    assert!(shared.state.muted);
    assert_eq!(shared.state.volume, 0.8);
    shared.applied(2);
    shared.publish(read(0.8, true), true);
    assert!(shared.state.muted);
    shared.publish(read(0.8, false), true);
    assert!(!shared.state.muted);
}

#[test]
fn nothing_is_held_when_the_microphone_goes_away() {
    let mut shared = Shared::default();
    shared.publish(read(0.5, true), true);
    shared.publish(MicState::default(), false);
    assert_eq!(shared.state, MicState::default());
    shared.publish(read(0.3, false), false);
    assert_eq!(shared.state.volume, 0.3);
}

#[test]
fn the_percent_is_rounded_and_clamped() {
    let at = |volume: f32| read(volume, false).percent();
    assert_eq!((at(0.0), at(0.426), at(1.0), at(7.0)), (0, 43, 100, 100));
}

#[test]
fn a_burst_of_changed_jobs_is_one_read() {
    let (tx, rx) = channel();
    for _ in 0..5 {
        tx.send(Job::Changed).unwrap();
    }
    let mut next = None;
    assert_eq!(worker::drain_changed(&rx, &mut next), 5);
    assert!(next.is_none());
    assert!(rx.try_recv().is_err(), "the queue is empty");
}

#[test]
fn the_drain_stops_at_a_job_of_another_kind_and_keeps_it() {
    let (tx, rx) = channel();
    tx.send(Job::Changed).unwrap();
    tx.send(Job::Changed).unwrap();
    tx.send(Job::SetMuted(true)).unwrap();
    tx.send(Job::Changed).unwrap();
    let mut next = None;
    assert_eq!(worker::drain_changed(&rx, &mut next), 2);
    assert!(matches!(next, Some(Job::SetMuted(true))));
    assert!(
        matches!(rx.try_recv(), Ok(Job::Changed)),
        "what is behind it stays queued"
    );
}

#[test]
fn the_drain_of_an_empty_queue_takes_nothing() {
    let (_tx, rx) = channel::<Job>();
    let mut next = None;
    assert_eq!(worker::drain_changed(&rx, &mut next), 0);
    assert!(next.is_none());
}

/// Reads this PC's capture users and mute state once (no write): `cargo test -p dbb-win audio::mic::tests::machine --
/// --ignored --nocapture`.
#[test]
#[ignore = "reads the real capture endpoints of this PC"]
fn machine_capture_users_and_mute() {
    let (tx, rx) = std::sync::mpsc::channel();
    start(move || {
        let _ = tx.send(());
    })
    .unwrap();
    // The audio service watch reports its current state once at start and the worker builds again: wait until the
    // publishes stop.
    let first = rx.recv_timeout(std::time::Duration::from_secs(10));
    while rx.recv_timeout(std::time::Duration::from_secs(1)).is_ok() {}
    let s = state();
    stop();
    println!("published: {}", first.is_ok());
    println!(
        "available={} muted={} volume={:.0}% in_use={} can_switch={}",
        s.available,
        s.muted,
        s.volume * 100.0,
        in_use(&s),
        s.can_switch
    );
    for d in &s.devices {
        println!(
            "device {:?} [{}] default={} comms={}",
            d.name, d.id, d.is_default, d.is_comms
        );
    }
    for u in &s.users {
        println!(
            "user {} on {} pid={} image={:?} ignored={}",
            u.group, u.device_id, u.pid, u.image, u.ignored
        );
    }
}
