use std::time::{Duration, Instant};

use super::plan::{
    decode, dedupe, is_file_path, is_news, timeout_ms, Debounce, Wake, DEBOUNCE, RETRY_DELAYS,
};
use super::AppEntry;

fn app(id: &str, name: &str, target: Option<&str>) -> AppEntry {
    AppEntry {
        id: id.into(),
        name: name.into(),
        target: target.map(Into::into),
    }
}

#[test]
fn dedupe_keeps_the_first_of_an_id_in_place() {
    let list = vec![
        app("a", "A", None),
        app("b", "B", None),
        app("a", "A again", None),
        app("c", "C", None),
    ];
    let out = dedupe(list);
    let ids: Vec<_> = out.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
    assert_eq!(out[0].name, "A");
}

#[test]
fn dedupe_takes_a_target_the_first_lacks() {
    let out = dedupe(vec![app("a", "A", None), app("a", "A", Some(r"C:\a.exe"))]);
    assert_eq!(out, vec![app("a", "A", Some(r"C:\a.exe"))]);
    let out = dedupe(vec![
        app("a", "A", Some(r"C:\first.exe")),
        app("a", "A", Some(r"C:\second.exe")),
    ]);
    assert_eq!(out[0].target.as_deref(), Some(r"C:\first.exe"));
}

#[test]
fn dedupe_drops_entries_with_no_id_or_no_name() {
    let out = dedupe(vec![
        app("", "No id", None),
        app("x", "", None),
        app("y", "Y", None),
    ]);
    assert_eq!(out, vec![app("y", "Y", None)]);
    assert!(dedupe(Vec::new()).is_empty());
}

#[test]
fn a_list_equal_to_the_last_is_no_news() {
    let a = vec![app("a", "A", None)];
    assert!(is_news(None, &a));
    assert!(!is_news(Some(&a), &a.clone()));
    assert!(is_news(Some(&a), &[app("a", "A2", None)]));
    assert!(is_news(Some(&a), &[]));
}

#[test]
fn a_clean_debounce_waits_forever() {
    let d = Debounce::default();
    let now = Instant::now();
    assert_eq!(d.timeout(now), None);
    assert!(!d.due(now));
    assert_eq!(timeout_ms(d.timeout(now)), u32::MAX);
}

#[test]
fn the_deadline_is_two_seconds_after_the_last_change() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    d.mark(t0);
    assert_eq!(d.timeout(t0), Some(DEBOUNCE));
    assert!(!d.due(t0 + Duration::from_millis(1_999)));
    // A second change 1.5 s later moves the deadline: the first 2 s are no longer enough.
    d.mark(t0 + Duration::from_millis(1_500));
    assert!(!d.due(t0 + Duration::from_millis(2_000)));
    assert_eq!(
        d.timeout(t0 + Duration::from_millis(2_000)),
        Some(Duration::from_millis(1_500))
    );
    assert!(d.due(t0 + Duration::from_millis(3_500)));
    assert_eq!(
        d.timeout(t0 + Duration::from_secs(60)),
        Some(Duration::ZERO)
    );
}

#[test]
fn many_changes_in_one_wake_make_one_read() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    for _ in 0..50 {
        d.mark(t0);
    }
    assert!(d.due(t0 + DEBOUNCE));
    d.clear();
    // After the read it is clean: no second read without a new change.
    assert!(!d.due(t0 + DEBOUNCE * 10));
    assert_eq!(d.timeout(t0 + DEBOUNCE), None);
}

#[test]
fn failed_reads_retry_after_2_10_and_60_seconds_then_stop() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    for secs in [2, 10, 60] {
        assert!(d.retry_after_failure(t0));
        assert_eq!(d.timeout(t0), Some(Duration::from_secs(secs)));
        assert!(d.due(t0 + Duration::from_secs(secs)));
    }
    // The fourth failure schedules nothing: the worker waits for a change notification.
    assert!(!d.retry_after_failure(t0));
    assert_eq!(d.timeout(t0), None);
}

#[test]
fn a_change_or_a_success_resets_the_retry_count() {
    let t0 = Instant::now();
    let mut d = Debounce::default();
    assert!(d.retry_after_failure(t0));
    assert!(d.retry_after_failure(t0));
    d.mark(t0);
    assert!(d.retry_after_failure(t0));
    assert_eq!(d.timeout(t0), Some(RETRY_DELAYS[0]));
    assert!(d.retry_after_failure(t0));
    d.succeeded();
    assert!(d.retry_after_failure(t0));
    assert_eq!(d.timeout(t0), Some(RETRY_DELAYS[0]));
}

#[test]
fn only_local_and_unc_file_paths_are_targets() {
    assert!(is_file_path(r"C:\Program Files\App\app.exe"));
    assert!(is_file_path(r"d:\a.exe"));
    assert!(is_file_path(r"\\server\share\a.exe"));
    assert!(!is_file_path(""));
    assert!(!is_file_path("https://example.com/game"));
    assert!(!is_file_path("steam://rungameid/12345"));
    assert!(!is_file_path(r"C:"));
    assert!(!is_file_path("C:/a.exe"));
    assert!(!is_file_path(r"app.exe"));
    assert!(!is_file_path(r"\single\slash"));
    assert!(!is_file_path(
        "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
    ));
}

#[test]
fn wait_results_decode_by_handle_count() {
    assert_eq!(decode(0, 4), Wake::Signal(0));
    assert_eq!(decode(3, 4), Wake::Signal(3));
    assert_eq!(decode(4, 4), Wake::Messages);
    assert_eq!(decode(258, 4), Wake::Timeout);
    assert_eq!(decode(0xFFFF_FFFF, 4), Wake::Failed);
    assert_eq!(decode(0x80, 4), Wake::Failed);
    // With only the two fixed handles (no folder could be watched) the message index moves down.
    assert_eq!(decode(2, 2), Wake::Messages);
}

#[test]
fn timeout_rounds_up_and_never_means_infinite() {
    assert_eq!(timeout_ms(Some(Duration::ZERO)), 0);
    assert_eq!(timeout_ms(Some(Duration::from_micros(1))), 1);
    assert_eq!(timeout_ms(Some(Duration::from_millis(1_500))), 1_500);
    assert_eq!(
        timeout_ms(Some(Duration::from_secs(10_000_000))),
        u32::MAX - 1
    );
}

/// Reads the real apps folder; prints what the launcher design wants measured (start-launcher.md §3: count, id shapes,
/// cold and warm milliseconds), then starts and stops the worker. Opens no window and launches nothing.
/// `cargo test -p dbb-win apps_folder::tests::live -- --ignored --nocapture`
#[test]
#[ignore = "reads the real apps folder"]
fn live_apps_folder() {
    use super::enumerate::{enumerate, Sta};
    use super::watch::{Event, PackageWatch};

    let _sta = Sta::enter();
    let t = Instant::now();
    let cold = enumerate().expect("cold enumeration");
    let cold_ms = t.elapsed().as_millis();
    let t = Instant::now();
    let warm = enumerate().expect("warm enumeration");
    let warm_ms = t.elapsed().as_millis();
    println!(
        "apps: {} entries ({} with a target); cold {cold_ms} ms, warm {warm_ms} ms",
        cold.len(),
        cold.iter().filter(|e| e.target.is_some()).count()
    );
    assert_eq!(cold, warm, "two reads one after the other agree");
    let step = (cold.len() / 10).max(1);
    for e in cold.iter().step_by(step).take(10) {
        println!("  id={:?} name={:?} target={:?}", e.id, e.name, e.target);
    }
    assert!(!cold.is_empty());

    let event = std::sync::Arc::new(Event::new(false).unwrap());
    match PackageWatch::register(&event) {
        Ok(_) => println!("package catalog events: registered and removed"),
        Err(e) => println!("package catalog events: unavailable: {e}"),
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let t = Instant::now();
    let watcher = super::start(move |ev| {
        let _ = tx.send(ev);
    });
    match rx
        .recv_timeout(Duration::from_secs(20))
        .expect("first event")
    {
        super::AppsEvent::List(l) => println!(
            "worker: first list of {} after {} ms",
            l.len(),
            t.elapsed().as_millis()
        ),
        super::AppsEvent::Failed(e) => panic!("worker failed: {e}"),
    }
    let t = Instant::now();
    drop(watcher);
    println!(
        "worker: stopped and joined in {} ms",
        t.elapsed().as_millis()
    );
}
