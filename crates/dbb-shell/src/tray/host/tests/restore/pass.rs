//! The restore pass as steps with a budget, and what it keeps in the saved file (`host::restore`).

use super::*;
use crate::tray::host::messages::WM_APP_TEST_RESTORE_FIRST;
use crate::tray::host::restore::{Next, Pass, TEST_BUDGET_MS};

#[test]
fn the_plan_of_a_pass_stops_probing_at_its_deadline() {
    let t0 = Instant::now();
    let icons = (1..=3).map(|u| saved(0x10, u)).collect();
    let mut p = Pass::new(SavedSet { icons }, t0, Duration::from_secs(3));
    assert!(matches!(p.next(t0), Next::Probe(i, true) if i.uid == 1));
    assert!(matches!(
        p.next(t0 + Duration::from_millis(2999)),
        Next::Probe(i, true) if i.uid == 2
    ));
    assert_eq!(p.next(t0 + Duration::from_secs(3)), Next::OutOfTime);
    assert_eq!(
        p.next(t0 + Duration::from_secs(9)),
        Next::OutOfTime,
        "and it stays so: the third icon is never looked at"
    );
    let mut none = Pass::new(SavedSet::default(), t0, Duration::from_secs(3));
    assert_eq!(
        none.next(t0 + Duration::from_secs(9)),
        Next::Done,
        "nothing left is done, not out of time"
    );
}

#[test]
fn a_slow_explorer_ends_the_pass_at_its_budget_and_the_rest_waits_for_the_next_start() {
    let _one = one_host();
    let rig = rig("slow", None, |h| (1..=4).map(|u| saved(h, u)).collect());
    fake_explorer::DELAY_MS.store(200, Ordering::SeqCst);
    TEST_BUDGET_MS.store(300, Ordering::SeqCst);
    let asked = fake_explorer::COPYDATA.load(Ordering::SeqCst);

    rig.end_of_the_window();

    assert_eq!(held_uids(), [1, 2], "two probes fit in the budget");
    assert_eq!(
        fake_explorer::COPYDATA.load(Ordering::SeqCst) - asked,
        2,
        "the others were not asked at all"
    );
    assert_eq!(
        saved_uids(),
        [1, 2, 3, 4],
        "the two not looked at stay in the file for the next start"
    );
}

#[test]
fn the_pass_looks_at_one_icon_per_step_and_the_timer_brings_the_rest() {
    let _one = one_host();
    let rig = rig("steps", None, |h| (1..=3).map(|u| saved(h, u)).collect());
    let asked = fake_explorer::COPYDATA.load(Ordering::SeqCst);

    // SAFETY: a plain send to a window of another thread; it returns after the first step.
    unsafe { SendMessageW(rig.ours, WM_APP_TEST_RESTORE_FIRST, None, None) };
    assert_eq!(
        fake_explorer::COPYDATA.load(Ordering::SeqCst) - asked,
        1,
        "one probe in the first step"
    );
    assert_eq!(held_uids(), [1]);

    let until = Instant::now() + Duration::from_secs(5);
    while held_uids().len() < 3 {
        assert!(Instant::now() < until, "the timer did not bring the rest");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fake_explorer::COPYDATA.load(Ordering::SeqCst) - asked, 3);
    assert_eq!(saved_uids(), [1, 2, 3]);
}

#[test]
fn a_host_that_ends_before_the_pass_keeps_the_entries_in_what_it_writes() {
    let _one = one_host();
    let rig = rig("quit", None, |h| vec![saved(h, 1), saved(h, 2)]);
    assert_eq!(saved_uids(), [1, 2], "carried from the start");
    // An icon of an app that did answer comes first: the file written by the timer has it and the two not decided.
    assert_eq!(rig.call(NIM_ADD, 7, "new"), 1);
    assert_eq!(saved_uids(), [7, 1, 2]);
    // What the last write of a host that ends would take (`save_snapshot(true)`): all three.
    let text = crate::tray::lock(&crate::tray::MODEL)
        .take_saved(true)
        .expect("a change was not written yet")
        .into_text();
    let uids: Vec<u32> = SavedSet::from_json(&text)
        .unwrap()
        .icons
        .iter()
        .map(|i| i.uid)
        .collect();
    assert_eq!(uids, [7, 1, 2]);
}
