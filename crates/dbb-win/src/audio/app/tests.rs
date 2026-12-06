use super::*;

/// The service is one per process: the tests that start or stop it run one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn process(pid: u32, image: Option<&str>, aumid: Option<&str>) -> Process {
    Process {
        pid,
        image: image.map(str::to_string),
        aumid: aumid.map(str::to_string),
    }
}

fn target(aumid: &str, image: Option<&str>, pid: Option<u32>) -> Target {
    Target {
        aumid: aumid.to_string(),
        image: image.map(str::to_string),
        pid,
    }
}

#[test]
fn a_session_matches_by_pid() {
    let t = target("", None, Some(42));
    assert!(matches(&t, &process(42, None, None)));
    assert!(!matches(&t, &process(43, Some("c:\\a.exe"), Some("x"))));
}

#[test]
fn a_packaged_app_matches_by_the_aumid_of_its_process_ignoring_case() {
    let t = target("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", None, None);
    let p = process(
        7,
        Some("c:\\program files\\windowsapps\\spotify.exe"),
        Some("spotifyab.spotifymusic_zpdnekdrzrea0!spotify"),
    );
    assert!(matches(&t, &p));
    assert!(!matches(
        &t,
        &process(8, Some("c:\\x\\y.exe"), Some("Other!App"))
    ));
    assert!(!matches(&t, &process(9, Some("c:\\x\\y.exe"), None)));
}

#[test]
fn an_app_matches_by_the_image_path_of_its_window_with_either_slash_and_any_case() {
    let t = target("", Some("c:/Program Files/Arc/Arc.exe"), None);
    assert!(matches(
        &t,
        &process(1, Some("C:\\program files\\arc\\ARC.EXE"), None)
    ));
    assert!(!matches(
        &t,
        &process(2, Some("C:\\program files\\arc\\other.exe"), None)
    ));
    assert!(!matches(&t, &process(3, None, None)), "no image, no match");
    assert!(
        !matches(&target("", Some(""), None), &process(4, Some(""), None)),
        "an empty path is no path"
    );
}

#[test]
fn an_aumid_that_is_an_image_name_matches_the_file_name() {
    let t = target("chrome.exe", None, None);
    assert!(matches(
        &t,
        &process(
            1,
            Some("C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"),
            None
        )
    ));
    assert!(!matches(
        &t,
        &process(2, Some("C:\\x\\notchrome.exe"), None)
    ));
    assert!(
        !matches(
            &target(".exe", None, None),
            &process(3, Some("C:\\x\\.exe"), None)
        ),
        "a bare extension is no name"
    );
}

#[test]
fn a_browser_with_several_processes_matches_every_one_of_its_image() {
    let t = target("", Some("c:\\arc\\arc.exe"), None);
    let all = [
        process(10, Some("c:\\arc\\arc.exe"), None),
        process(11, Some("C:\\Arc\\Arc.exe"), None),
        process(12, Some("c:\\other\\app.exe"), None),
    ];
    let hit: Vec<u32> = all
        .iter()
        .filter(|p| matches(&t, p))
        .map(|p| p.pid)
        .collect();
    assert_eq!(hit, [10, 11]);
}

#[test]
fn several_sessions_show_the_loudest_and_are_muted_only_when_all_are() {
    let r = |volume, muted| Reading { volume, muted };
    assert_eq!(combine(&[]), None);
    assert_eq!(combine(&[r(0.3, true)]), Some(r(0.3, true)));
    assert_eq!(
        combine(&[r(0.2, true), r(0.7, false), r(0.5, true)]),
        Some(r(0.7, false))
    );
    assert_eq!(combine(&[r(0.2, true), r(0.5, true)]), Some(r(0.5, true)));
    assert_eq!(combine(&[r(3.0, false)]).unwrap().volume, 1.0, "clamped");
}

#[test]
fn an_app_without_sessions_falls_back_to_the_system_volume() {
    let r = |volume, muted| Reading { volume, muted };
    let app = level_of(&[r(0.4, false)], Some(r(0.9, true))).unwrap();
    assert_eq!((app.volume, app.muted, app.scope), (0.4, false, Scope::App));
    let system = level_of(&[], Some(r(0.9, true))).unwrap();
    assert_eq!(
        (system.volume, system.muted, system.scope),
        (0.9, true, Scope::System)
    );
    assert_eq!(
        level_of(&[], None),
        None,
        "no session and no device: nothing"
    );
}

fn level(volume: f32, muted: bool) -> Level {
    Level {
        volume,
        muted,
        scope: Scope::App,
    }
}

#[test]
fn a_read_does_not_rewind_a_change_the_worker_has_not_applied_yet() {
    let mut s = Shared::default();
    assert!(!s.volume_set(0.5), "nothing to set before the first read");
    assert_eq!(s.pending, 0);
    assert!(s.publish(Some(level(0.5, false))));
    assert!(s.volume_set(0.6));
    assert!(s.volume_set(0.7));
    assert_eq!(s.pending, 2);
    // An older read arrives while the sets are pending: the UI's volume holds.
    assert!(!s.publish(Some(level(0.5, false))));
    assert_eq!(s.level.unwrap().volume, 0.7);
    s.applied(2);
    assert!(!s.publish(Some(level(0.7, false))), "the system agrees now");
    assert!(
        s.publish(Some(level(0.2, false))),
        "a change from outside shows"
    );
}

#[test]
fn raising_the_volume_unmutes_and_a_mute_keeps_the_volume() {
    let mut s = Shared::default();
    s.publish(Some(level(0.0, true)));
    s.volume_set(0.3);
    assert!(!s.level.unwrap().muted);
    s.muted_set(true);
    let l = s.level.unwrap();
    assert_eq!((l.volume, l.muted), (0.3, true));
    s.volume_set(0.0);
    assert!(s.level.unwrap().muted, "zero does not unmute");
}

#[test]
fn the_scope_follows_the_read_even_while_a_set_is_pending() {
    let mut s = Shared::default();
    s.publish(Some(level(0.5, false)));
    s.volume_set(0.6);
    let system = Level {
        scope: Scope::System,
        ..level(0.5, false)
    };
    assert!(s.publish(Some(system)));
    let l = s.level.unwrap();
    assert_eq!((l.scope, l.volume), (Scope::System, 0.6));
}

/// Runs `f` with a queue standing in for the worker's (no thread, no COM) and `level` as what the UI sees.
fn with_queue(level: Level, f: impl FnOnce(&Receiver<Job>)) {
    let _one = lock(&ONE_AT_A_TIME);
    let (jobs, queue) = channel();
    let (_finished, done) = channel();
    *lock(&SERVICE) = Some(Service { jobs, done });
    *lock(&SHARED) = Shared {
        level: Some(level),
        pending: 0,
    };
    f(&queue);
    *lock(&SERVICE) = None;
    *lock(&SHARED) = Shared::default();
}

fn system(volume: f32) -> Level {
    Level {
        scope: Scope::System,
        ..level(volume, false)
    }
}

#[test]
fn a_set_is_aimed_at_the_scope_the_ui_saw_when_it_asked() {
    with_queue(level(0.5, false), |queue| {
        set_volume(0.6);
        set_muted(true);
        // A rescan emptied the watched sessions after those two were queued; the next read says System.
        lock(&SHARED).publish(Some(system(0.5)));
        set_volume(0.7);
        set_muted(false);
        let sent: Vec<Job> = queue.try_iter().collect();
        assert!(matches!(
            sent[..],
            [
                Job::SetVolume(a, Scope::App),
                Job::SetMuted(true, Scope::App),
                Job::SetVolume(b, Scope::System),
                Job::SetMuted(false, Scope::System),
            ] if a == 0.6 && b == 0.7
        ));
    });
}

#[test]
fn a_job_reaches_the_target_it_was_aimed_at_and_none_other() {
    assert_eq!(worker::scope_of(true), Scope::System);
    assert_eq!(worker::scope_of(false), Scope::App);
    // The worker applies a job when its scope is the one it watches now: App with sessions, System without.
    for (scope, watched_empty, applies) in [
        (Scope::App, false, true),
        (Scope::App, true, false),
        (Scope::System, true, true),
        (Scope::System, false, false),
    ] {
        assert_eq!(scope == worker::scope_of(watched_empty), applies);
    }
}

#[test]
fn queued_volumes_merge_only_within_one_scope() {
    let (jobs, queue) = channel();
    jobs.send(Job::SetVolume(0.3, Scope::App)).unwrap();
    jobs.send(Job::SetVolume(0.4, Scope::System)).unwrap();
    jobs.send(Job::SetVolume(0.5, Scope::System)).unwrap();
    let mut next = None;
    assert_eq!(
        worker::coalesce(&queue, 0.2, Scope::App, &mut next),
        (0.3, 2)
    );
    assert!(matches!(next, Some(Job::SetVolume(v, Scope::System)) if v == 0.4));
    // The rest of the queue is still the other scope's.
    let mut next = None;
    assert_eq!(
        worker::coalesce(&queue, 0.4, Scope::System, &mut next),
        (0.5, 2)
    );
    assert!(next.is_none());
}

#[test]
fn a_retarget_forgets_the_old_apps_level_until_the_new_one_is_read() {
    with_queue(level(0.5, false), |queue| {
        assert!(state().is_some());
        start(target("other", None, None), || {}).unwrap();
        assert_eq!(state(), None, "the old app's level is not shown");
        assert!(matches!(queue.try_recv(), Ok(Job::Target(_))));
        // The worker's read of the new app comes in through `publish`.
        assert!(lock(&SHARED).publish(Some(level(0.5, false))));
        assert_eq!(state(), Some(level(0.5, false)));
    });
}

#[test]
fn nothing_runs_before_start_or_after_stop() {
    let _one = lock(&ONE_AT_A_TIME);
    stop();
    assert!(!running(), "closed: no worker");
    assert_eq!(state(), None);
    // Without a worker the calls do nothing.
    set_volume(0.5);
    set_muted(true);
    assert!(!running());
    assert_eq!(state(), None);
    start(target("x", None, None), || {}).unwrap();
    assert!(running(), "open: the worker runs");
    start(target("y", None, None), || {}).unwrap();
    assert!(
        running(),
        "a second start retargets, it does not add a worker"
    );
    stop();
    assert!(!running(), "closed again: the worker is gone");
    assert_eq!(state(), None, "and its level is forgotten");
}
