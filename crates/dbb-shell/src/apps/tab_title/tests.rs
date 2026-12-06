use std::time::{Duration, Instant};

use super::browsers::is_tab_browser;
use super::plan::{
    pick_target, plan, shown_document, title_for_bar, Bounds, Coalescer, DocFacts, Step,
};
use crate::apps::AppId;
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
