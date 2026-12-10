use super::*;
use crate::launcher::panel::testutil::{data, facts, tile, FakeCore};

fn open_work() -> Vec<Work> {
    vec![
        Work::Intents(vec![
            Intent::Picked {
                query: "note".into(),
                key: "app:notepad".into(),
            },
            Intent::WindowsStart,
        ]),
        Work::Forced(Power::Restart),
        Work::Closed,
    ]
}

#[test]
fn the_work_runs_in_the_order_the_panel_left_it() {
    let mut core = FakeCore {
        answer: Some(AppRequest::WindowsStart),
        ..FakeCore::default()
    };
    let requests = drain(&mut core, open_work());
    assert_eq!(
        core.log,
        [
            r#"execute Picked { query: "note", key: "app:notepad" }"#,
            "execute WindowsStart",
            "anyway Restart",
            "closed",
        ],
        "the intents of a pick, the forced action, and `panel_closed` last"
    );
    assert_eq!(requests, vec![AppRequest::WindowsStart]);
}

#[test]
fn a_forced_power_action_is_executed_anyway_exactly_once() {
    let mut core = FakeCore::default();
    drain(&mut core, vec![Work::Forced(Power::ShutDown), Work::Closed]);
    assert_eq!(core.forced, vec![Power::ShutDown]);
    assert!(
        core.executed.is_empty(),
        "never as a plain intent: a plain action can never force"
    );
    assert_eq!(core.closed, 1);
}

#[test]
fn the_windows_start_request_comes_back_after_the_close_work_ran_in_order() {
    let mut core = FakeCore {
        answer: Some(AppRequest::WindowsStart),
        ..FakeCore::default()
    };
    let work = vec![Work::Intents(vec![Intent::WindowsStart]), Work::Closed];
    let requests = drain(&mut core, work);
    assert_eq!(requests, vec![AppRequest::WindowsStart]);
    assert_eq!(core.log.last().map(String::as_str), Some("closed"));
}

#[test]
fn pushed_work_waits_for_the_app_and_is_taken_once() {
    push(Work::Closed);
    push(Work::Forced(Power::Restart));
    assert_eq!(
        take_work(),
        vec![Work::Closed, Work::Forced(Power::Restart)]
    );
    assert!(take_work().is_empty());
}

#[test]
fn the_open_flag_follows_set_open() {
    assert!(!is_open());
    set_open(true);
    assert!(is_open());
    set_open(false);
    assert!(!is_open());
}

#[test]
fn data_is_handed_to_the_panel_only_when_it_differs() {
    let d = data(vec![tile("a")], facts());
    baseline(d.clone());
    assert!(!publish(d.clone()), "the same data: nothing to pass on");
    assert!(take_data().is_none());
    let mut changed = d.clone();
    changed.pins.push(tile("b"));
    assert!(publish(changed.clone()));
    assert!(!publish(changed.clone()), "already given");
    let got = take_data().expect("left for the panel");
    assert_eq!(got.pins.len(), 2);
    assert!(take_data().is_none(), "taken once");
}

#[test]
fn a_rebuilt_catalog_counts_as_a_change() {
    let d = data(Vec::new(), facts());
    baseline(d.clone());
    let mut rebuilt = d.clone();
    rebuilt.catalog = Arc::new((*d.catalog).clone());
    assert!(
        publish(rebuilt),
        "same entries, new Arc: the catalog was rebuilt"
    );
}

#[test]
fn the_paste_slot_hands_its_text_over_once() {
    assert_eq!(take_paste(), None);
    paste_slot().finish(Some("hello".to_owned()));
    assert!(paste_ready());
    assert_eq!(take_paste().as_deref(), Some("hello"));
    assert!(!paste_ready());
    assert_eq!(take_paste(), None);
}

#[test]
fn a_new_open_never_sees_the_paste_of_an_open_before() {
    let d = data(Vec::new(), facts());
    baseline(d.clone());
    // The worker of the first open holds its slot while the panel closes and opens again.
    let worker = paste_slot();
    worker.finish(Some("late".to_owned()));
    baseline(d);
    assert!(!paste_ready(), "the slot was cleared at the open");
    worker.finish(Some("later".to_owned()));
    assert!(
        !paste_ready(),
        "and the old worker fills a slot nobody reads"
    );
    assert_eq!(take_paste(), None);
}

#[test]
fn the_windows_the_programs_and_the_run_words_are_part_of_what_the_panel_shows() {
    let d = data(Vec::new(), facts());
    baseline(d.clone());
    let mut with_windows = d.clone();
    with_windows.windows = vec![dbb_launcher::catalog::WinItem {
        hwnd: 1,
        title: "Todo".into(),
        app: "Notes".into(),
        app_key: None,
        icon: None,
        place: String::new(),
        minimized: false,
        elevated: false,
    }];
    assert!(publish(with_windows.clone()), "a window came");
    assert!(!publish(with_windows.clone()), "already given");
    let mut with_procs = with_windows.clone();
    with_procs.procs = Some(Vec::new());
    assert!(publish(with_procs.clone()), "the listing came, empty");
    let mut with_words = with_procs.clone();
    with_words.run_words = Some(Arc::default());
    assert!(publish(with_words.clone()), "the names came");
    // The names by identity: an equal list in another `Arc` is a new read.
    let mut again = with_words.clone();
    again.run_words = Some(Arc::default());
    assert!(publish(again), "read again");
}

#[test]
fn the_failures_of_the_kill_mode_wait_for_the_panel_and_go_with_the_open() {
    set_open(true);
    push_failures(vec![("proc:x".into(), "Windows refused to end X.".into())]);
    push_failures(vec![(String::new(), "Could not read.".into())]);
    assert!(failures_ready());
    assert_eq!(
        take_failures(),
        vec![
            ("proc:x".to_owned(), "Windows refused to end X.".to_owned()),
            (String::new(), "Could not read.".to_owned()),
        ]
    );
    assert!(!failures_ready(), "taken once");
    push_failures(vec![("k".into(), "t".into())]);
    set_open(false);
    assert!(
        take_failures().is_empty(),
        "closed: nothing stays for the next open"
    );
}
