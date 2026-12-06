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
fn the_restore_point_is_the_middle_of_the_rectangle_moved_by_the_work_area_offset() {
    let rect = Rect {
        left: 100,
        top: 50,
        right: 500,
        bottom: 250,
    };
    assert_eq!(restore_point(rect, (0, 0)), (300, 150));
    // A taskbar of 48 px at the top and 60 at the left of the primary monitor.
    assert_eq!(restore_point(rect, (60, 48)), (360, 198));
}
