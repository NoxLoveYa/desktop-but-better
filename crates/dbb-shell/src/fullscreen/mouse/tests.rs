use super::*;

const MONITOR_A: Rect = Rect {
    left: 0,
    top: 0,
    right: 2560,
    bottom: 1440,
};
const MONITOR_B: Rect = Rect {
    left: 2560,
    top: -200,
    right: 5120,
    bottom: 1240,
};

#[test]
fn the_hook_is_wanted_only_while_the_panel_is_open_a_summon_is_active_or_a_game_is_not_in_front() {
    // Nothing: no fullscreen app, or the game has the focus and the panel is closed.
    assert!(!wanted(false, false, false));
    assert!(wanted(true, false, false));
    assert!(wanted(false, true, false));
    assert!(wanted(false, false, true), "a game behind another app");
    assert!(wanted(true, true, true));
}

#[test]
fn a_point_is_in_a_rectangle_by_its_left_and_top_edges_not_its_right_and_bottom() {
    assert!(contains(MONITOR_A, (0, 0)));
    assert!(contains(MONITOR_A, (2559, 1439)));
    assert!(!contains(MONITOR_A, (2560, 100)));
    assert!(!contains(MONITOR_A, (100, 1440)));
    assert!(!contains(MONITOR_A, (-1, 0)));
    assert!(contains(MONITOR_B, (2560, -200)), "above the origin");
}

#[test]
fn a_press_survives_packing_wherever_it_landed() {
    for (x, y) in [(0, 0), (100, 200), (-1920, 30), (5119, -200), (-5, -7)] {
        assert_eq!(unpack(pack(x, y)), (x, y));
    }
}

// The hook's state is process wide: everything that touches it is one test.
#[test]
fn the_hook_wakes_the_ui_once_when_the_cursor_crosses_out_and_for_every_press() {
    aim_at(MONITOR_A);
    // Moves on the aimed monitor say nothing.
    assert_eq!(note(WM_MOUSEMOVE, 100, 100), Note::Nothing);
    assert_eq!(note(WM_MOUSEMOVE, 2559, 1439), Note::Nothing);
    // The first move out wakes the UI; the rest of the crossing is quiet.
    assert_eq!(note(WM_MOUSEMOVE, 2560, 600), Note::Wake);
    assert_eq!(note(WM_MOUSEMOVE, 2700, 600), Note::Nothing);
    assert_eq!(note(WM_MOUSEMOVE, 3000, 600), Note::Nothing);
    // The UI aimed it at the monitor the cursor reached: moves there are quiet, leaving it wakes again.
    aim_at(MONITOR_B);
    assert_eq!(note(WM_MOUSEMOVE, 3100, 600), Note::Nothing);
    assert_eq!(note(WM_MOUSEMOVE, 2000, 600), Note::Wake);
    // A message that is not a move or a press (a wheel, a release) changes nothing.
    assert_eq!(note(WM_USER, 0, 0), Note::Nothing);
    // A press records its place and wakes the UI, on any monitor, and is taken once.
    assert_eq!(take_press(), None);
    assert_eq!(note(WM_LBUTTONDOWN, 2000, 300), Note::Wake);
    assert_eq!(note(WM_RBUTTONDOWN, 10, 20), Note::Wake);
    assert_eq!(take_press(), Some((10, 20)), "the last one");
    assert_eq!(take_press(), None);
    // The place of a crossing is kept with its time, taken once, and cleared with the hook.
    assert_eq!(take_crossing(), None);
    // SAFETY: a plain call.
    record_crossing(2561, 100, unsafe { GetTickCount() });
    let (at, age) = take_crossing().expect("the cursor crossed");
    assert_eq!(at, (2561, 100));
    assert!(age < 1000, "{age} ms");
    assert_eq!(take_crossing(), None);
    record_crossing(5, 6, 0);
    sync(None);
    assert_eq!(take_crossing(), None, "the hook ended");
    assert!(!failed());
}

#[test]
fn the_thread_and_the_ui_never_both_win_the_start() {
    // The thread was first: the UI that gave up too late finds it running and keeps it.
    let state = AtomicU8::new(PENDING);
    assert!(claim(&state));
    assert!(!abandon(&state));
    // The UI gave up first: the thread finds that and takes its hook off instead of running.
    let state = AtomicU8::new(PENDING);
    assert!(abandon(&state));
    assert!(!claim(&state));
    // Neither can win twice.
    assert!(!abandon(&state));
    assert!(!claim(&state));
}
