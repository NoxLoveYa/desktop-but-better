use super::*;
use crate::apps::{AppId, Hwnd};

const LEFT: Monitor = 11;
const RIGHT: Monitor = 22;

fn entry(hwnd: Hwnd, minimized: bool) -> SwitchEntry {
    SwitchEntry {
        hwnd,
        app: AppId::Process(hwnd as u32),
        title: format!("window {hwnd}"),
        monitor: String::new(),
        minimized,
    }
}

fn hwnds(list: &[SwitchEntry]) -> Vec<Hwnd> {
    list.iter().map(|e| e.hwnd).collect()
}

/// Two monitors side by side: windows 1, 3 on the left; 2, 4 on the right; 5 is minimised and its restore rectangle is
/// on the right.
fn home(e: &SwitchEntry) -> Option<Monitor> {
    match e.hwnd {
        1 | 3 => Some(LEFT),
        2 | 4 | 5 => Some(RIGHT),
        _ => None,
    }
}

#[test]
fn only_the_windows_on_the_monitor_stay_in_their_order() {
    let list: Vec<SwitchEntry> = (1..=5).map(|h| entry(h, h == 5)).collect();
    assert_eq!(hwnds(&keep_on(list.clone(), LEFT, home)), [1, 3]);
    assert_eq!(hwnds(&keep_on(list, RIGHT, home)), [2, 4, 5]);
}

#[test]
fn a_minimised_window_counts_where_it_comes_back() {
    // The monitor of the minimised window is its restore rectangle's: it is listed on the right, not on the left.
    let list = vec![entry(5, true), entry(1, false)];
    assert_eq!(hwnds(&keep_on(list.clone(), RIGHT, home)), [5]);
    assert_eq!(hwnds(&keep_on(list, LEFT, home)), [1]);
}

#[test]
fn no_window_on_the_monitor_gives_an_empty_list() {
    let list = vec![entry(1, false), entry(2, false)];
    assert!(keep_on(list, 99, home).is_empty());
    assert!(keep_on(Vec::new(), LEFT, home).is_empty());
}

#[test]
fn a_window_whose_monitor_is_unknown_is_kept() {
    let list = vec![entry(9, false), entry(2, false)];
    assert_eq!(hwnds(&keep_on(list, LEFT, home)), [9]);
}

#[test]
fn the_monitor_of_a_window_decides_for_every_window_minimised_or_not() {
    // `home` is `MonitorFromWindow`: for the minimised window 5 it answers where the window was before (the right).
    let list: Vec<SwitchEntry> = (1..=5).map(|h| entry(h, h == 5)).collect();
    let mut asked = Vec::new();
    let kept = keep_on(list, RIGHT, |e| {
        asked.push(e.hwnd);
        home(e)
    });
    assert_eq!(hwnds(&kept), [2, 4, 5]);
    assert_eq!(
        asked,
        [1, 2, 3, 4, 5],
        "one answer per window, no other rule"
    );
}

#[test]
fn a_monitor_with_no_windows_gives_an_empty_list_and_no_other_monitor_is_tried() {
    // Owner decision (docs/window-switching.md 3.6): nothing opens, whatever the other monitors hold.
    let list = vec![entry(1, false), entry(2, false), entry(5, true)];
    let on_third = keep_on(list, 33, home);
    assert!(on_third.is_empty());
}
