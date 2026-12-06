use std::time::{Duration, Instant};

use super::browsers::is_tab_browser;
use super::plan::{
    is_name_signal, is_structure_signal, pick_target, plan, shown_document, title_for_bar, Bounds,
    Coalescer, DocFacts, Step, CHILD_ADDED,
};
use super::worker::{Msg, Worker};
use super::TabTitles;
use crate::apps::{AppId, Front};
use crate::top_bar::compose::left_text;

const ARC: &str = "c:\\program files\\windowsapps\\thebrowsercompany.arc_1.2.3.0_x64__abc\\arc.exe";

fn never() -> Option<String> {
    panic!("the image is not asked")
}

// --- the browser table -----------------------------------------------------------------------------------------------

#[test]
fn arc_and_dia_are_found_by_their_image_in_any_case_and_folder() {
    assert!(is_tab_browser(&AppId::Path(ARC.into()), never));
    assert!(is_tab_browser(
        &AppId::from_path(
            "C:\\Program Files\\WindowsApps\\TheBrowserCompany.Dia_1.0_x64__x\\Dia.exe"
        )
        .unwrap(),
        never
    ));
    // A forward slash and an unpackaged folder count too: the table is by image name.
    assert!(is_tab_browser(
        &AppId::from_path("D:/apps/Arc/ARC.EXE").unwrap(),
        never
    ));
}

#[test]
fn other_browsers_and_look_alikes_are_not_in_the_table() {
    for path in [
        "c:\\program files\\google\\chrome\\application\\chrome.exe",
        "c:\\program files (x86)\\microsoft\\edge\\application\\msedge.exe",
        "c:\\program files\\mozilla firefox\\firefox.exe",
        "c:\\tools\\arc.exe.bak",
        "c:\\tools\\march.exe",
        "c:\\tools\\media.exe",
    ] {
        assert!(!is_tab_browser(&AppId::Path(path.into()), never), "{path}");
    }
}

#[test]
fn a_packaged_id_matches_by_its_family_without_reading_the_image() {
    for aumid in [
        "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
        "thebrowsercompany.dia_ttt1ap7aakyb4!app",
    ] {
        assert!(is_tab_browser(&AppId::from_aumid(aumid).unwrap(), never));
    }
}

#[test]
fn another_aumid_or_no_identity_is_judged_by_the_image() {
    let other = AppId::from_aumid("Contoso.App_123!App").unwrap();
    assert!(!is_tab_browser(&other, || Some("c:\\x\\app.exe".into())));
    assert!(!is_tab_browser(&other, || None));
    assert!(is_tab_browser(&other, || Some(ARC.into())));
    assert!(is_tab_browser(&AppId::Process(7), || Some(ARC.into())));
    assert!(!is_tab_browser(&AppId::Process(7), || None));
}

// --- when the watcher runs -------------------------------------------------------------------------------------------

#[test]
fn the_watcher_starts_when_a_front_browser_window_appears_and_stops_when_it_goes() {
    assert_eq!(plan(true, &[], 0, None), Step::Keep);
    assert_eq!(plan(true, &[5], 5, None), Step::Start(5));
    assert_eq!(plan(true, &[5], 5, Some(5)), Step::Keep);
    assert_eq!(plan(true, &[], 9, Some(5)), Step::Stop);
    // Another window of the same app came to the front: the watch moves.
    assert_eq!(plan(true, &[6], 6, Some(5)), Step::Start(6));
}

#[test]
fn with_the_window_title_off_nothing_starts_and_a_running_watch_stops() {
    assert_eq!(plan(false, &[5], 5, None), Step::Keep);
    assert_eq!(plan(false, &[5], 5, Some(5)), Step::Stop);
}

#[test]
fn the_foreground_browser_window_is_watched_before_one_on_another_monitor() {
    assert_eq!(pick_target(&[3, 4], 4), Some(4));
    assert_eq!(pick_target(&[3, 4], 99), Some(3));
    assert_eq!(pick_target(&[], 4), None);
}

// --- the shown tab -----------------------------------------------------------------------------------------------------

fn doc(offscreen: bool, l: i32, t: i32, r: i32, b: i32) -> DocFacts {
    DocFacts {
        offscreen,
        bounds: Bounds {
            left: l,
            top: t,
            right: r,
            bottom: b,
        },
    }
}

const CLIENT: Bounds = Bounds {
    left: 0,
    top: 0,
    right: 1000,
    bottom: 800,
};

#[test]
fn the_shown_document_is_the_visible_one_with_the_largest_area_in_the_client() {
    let docs = [
        doc(true, 0, 0, 1000, 800),     // offscreen: a hidden tab
        doc(false, 200, 50, 1000, 800), // 800 x 750 shown
        doc(false, 0, 0, 100, 100),     // a small one
        doc(false, 2000, 0, 3000, 800), // outside the client
    ];
    assert_eq!(shown_document(&docs, CLIENT), Some(1));
}

#[test]
fn a_document_is_cut_to_the_client_before_its_area_counts() {
    // The first reaches far outside the window: 100 x 100 inside; the second has 200 x 200 inside.
    let docs = [
        doc(false, 900, 700, 5000, 5000),
        doc(false, 100, 100, 300, 300),
    ];
    assert_eq!(shown_document(&docs, CLIENT), Some(1));
}

#[test]
fn no_document_on_screen_gives_none() {
    assert_eq!(shown_document(&[], CLIENT), None);
    assert_eq!(
        shown_document(
            &[doc(true, 0, 0, 10, 10), doc(false, 5000, 0, 6000, 10)],
            CLIENT
        ),
        None
    );
}

// --- the coalescing rule -----------------------------------------------------------------------------------------------

fn co() -> (Coalescer, Instant) {
    (
        Coalescer::new(Duration::from_millis(60), Duration::from_millis(200)),
        Instant::now(),
    )
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn nothing_waits_without_a_signal() {
    let (c, t0) = co();
    assert_eq!(c.wait(t0), None);
    assert!(!c.is_due(t0 + ms(10_000)));
}

#[test]
fn a_burst_gives_one_read_window_after_its_first_signal() {
    let (mut c, t0) = co();
    c.signal(t0);
    c.signal(t0 + ms(20));
    c.signal(t0 + ms(50));
    assert_eq!(c.wait(t0 + ms(50)), Some(ms(10)));
    assert!(!c.is_due(t0 + ms(59)));
    assert!(c.is_due(t0 + ms(60)));
    c.read_done(t0 + ms(80));
    assert_eq!(c.wait(t0 + ms(80)), None);
}

#[test]
fn a_read_is_never_closer_than_the_gap_to_the_one_before() {
    let (mut c, t0) = co();
    c.read_done(t0);
    // A signal 10 ms after a read: the window would end at 70 ms, the gap at 200 ms.
    c.signal(t0 + ms(10));
    assert_eq!(c.wait(t0 + ms(10)), Some(ms(190)));
    c.read_done(t0 + ms(200));
    // A signal long after the last read waits the window only.
    c.signal(t0 + ms(1_000));
    assert_eq!(c.wait(t0 + ms(1_000)), Some(ms(60)));
}

#[test]
fn a_reset_forgets_the_pending_read_and_the_gap() {
    let (mut c, t0) = co();
    c.read_done(t0);
    c.signal(t0 + ms(5));
    c.reset();
    assert_eq!(c.wait(t0 + ms(6)), None);
    c.signal(t0 + ms(7));
    assert_eq!(c.wait(t0 + ms(7)), Some(ms(60)));
}

// --- which UIA events raise the worker --------------------------------------------------------------------------------

#[test]
fn only_arcs_shell_layer_name_changes_raise_the_worker() {
    assert!(is_name_signal("TextBlock"));
    assert!(is_name_signal("ScrollViewer"));
    // The page's own elements have no class or a web one; a look-alike is not a match.
    for class in [
        "",
        "Chrome_RenderWidgetHostHWND",
        "textblock",
        "TextBlock2",
        "Pane",
    ] {
        assert!(!is_name_signal(class), "{class:?}");
    }
}

#[test]
fn only_child_added_from_the_web_contents_peer_raises_the_worker() {
    let peer = "WindowlessContentsControlAutomationPeer";
    assert_eq!(CHILD_ADDED, 0);
    assert!(is_structure_signal(CHILD_ADDED, peer));
    // Removed (1), invalidated (2), bulk (3, 4) and reordered (5) changes are noise.
    for change in 1..=5 {
        assert!(!is_structure_signal(change, peer), "{change}");
    }
    assert!(!is_structure_signal(CHILD_ADDED, ""));
    assert!(!is_structure_signal(CHILD_ADDED, "TextBlock"));
}

// --- the UI side ---------------------------------------------------------------------------------------------------------

fn titles() -> TabTitles {
    let mut t = TabTitles::default();
    // The table's answer is known: the image of window 5 is never asked.
    t.kinds.insert(AppId::Path(ARC.into()), true);
    t
}

fn arc_front(hwnd: isize) -> Vec<Front> {
    vec![Front {
        app: AppId::Path(ARC.into()),
        hwnd,
        title: "Arc".into(),
    }]
}

fn no_worker() -> Option<Worker> {
    panic!("no worker is started")
}

#[test]
fn a_failed_send_leaves_nothing_watched_and_the_next_sync_tries_again() {
    let mut t = titles();
    t.worker = Some(Worker::dead());
    t.sync_with(true, &arc_front(5), 5, &mut no_worker);
    assert_eq!(t.watching, None);
    assert!(t.worker.is_none());
    // The next front change starts a new worker and tells it.
    let (worker, rx) = Worker::channel();
    let mut spare = Some(worker);
    t.sync_with(true, &arc_front(5), 5, &mut || spare.take());
    assert_eq!(t.watching, Some(5));
    assert!(matches!(rx.try_recv(), Ok(Msg::Watch(5))));
}

#[test]
fn a_worker_that_cannot_start_leaves_nothing_watched() {
    let mut t = titles();
    t.sync_with(true, &arc_front(5), 5, &mut || None);
    assert_eq!(t.watching, None);
    assert_eq!(t.title_of(5), None);
}

#[test]
fn a_title_of_a_window_that_is_not_watched_any_more_is_dropped() {
    let mut t = titles();
    let (worker, _rx) = Worker::channel();
    let mut spare = Some(worker);
    t.sync_with(true, &arc_front(5), 5, &mut || spare.take());
    // A late result of another window, then the right one.
    assert!(!t.accept(vec![(6, "Other".into())]));
    assert!(t.accept(vec![(6, "Other".into()), (5, "Page".into())]));
    assert_eq!(t.title_of(5), Some("Page"));
    assert!(!t.accept(vec![(5, "Page".into())]));
    // The watch ends while a read is in flight: its result is dropped and the bar shows the window's own title.
    t.sync_with(true, &[], 0, &mut no_worker);
    assert_eq!(t.watching, None);
    assert!(!t.accept(vec![(5, "Late".into())]));
    assert_eq!(t.title_of(5), None);
}

#[test]
fn stop_then_start_on_the_same_window_forgets_the_old_title() {
    let mut t = titles();
    let (worker, rx) = Worker::channel();
    let mut spare = Some(worker);
    t.sync_with(true, &arc_front(5), 5, &mut || spare.take());
    assert!(t.accept(vec![(5, "Page".into())]));
    t.sync_with(true, &[], 0, &mut no_worker);
    t.sync_with(true, &arc_front(5), 5, &mut no_worker);
    assert_eq!(t.watching, Some(5));
    // Nothing is shown until the worker reads again, and the same title then counts as a change.
    assert_eq!(t.title_of(5), None);
    assert!(t.accept(vec![(5, "Page".into())]));
    let sent: Vec<_> = rx.try_iter().collect();
    assert!(matches!(
        sent[..],
        [Msg::Watch(5), Msg::Stop, Msg::Watch(5)]
    ));
}

#[test]
fn a_stop_without_a_worker_starts_none() {
    let mut t = titles();
    t.sync_with(true, &[], 0, &mut no_worker);
    assert!(t.worker.is_none());
}

#[test]
fn a_process_id_answer_is_not_remembered() {
    let mut t = TabTitles::default();
    // Window 0 has no process: the image is none, so the answer is "no"; a process id may be another app next time.
    assert!(!t.is_browser(&AppId::Process(7), 0));
    assert!(t.kinds.is_empty());
    assert!(!t.is_browser(&AppId::Path("c:\\x\\app.exe".into()), 0));
    assert_eq!(t.kinds.len(), 1);
}

// --- what the bar shows ------------------------------------------------------------------------------------------------

#[test]
fn the_tab_title_replaces_the_window_title_only_when_there_is_one() {
    assert_eq!(title_for_bar("Arc", Some("A page")), "A page");
    assert_eq!(title_for_bar("Arc", None), "Arc");
    // A watch that found no document says "": the app name only.
    assert_eq!(title_for_bar("Arc", Some("")), "");
}

#[test]
fn an_empty_or_name_equal_tab_title_shows_nothing_after_the_app_name() {
    let shown = |tab: &str| left_text(Some("Arc"), Some(title_for_bar("Arc", Some(tab))), true).1;
    assert_eq!(shown("A page - Site").as_deref(), Some("A page - Site"));
    assert_eq!(shown(""), None);
    assert_eq!(shown("  arc "), None);
    // Same text style and cleaning as a window title: blanks and control characters collapse.
    assert_eq!(shown("A\u{0}  page\n").as_deref(), Some("A page"));
    // With the window title off the bar shows no title, whatever the watcher read.
    assert_eq!(left_text(Some("Arc"), Some("A page"), false).1, None);
}
