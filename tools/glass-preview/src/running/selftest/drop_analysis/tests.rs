use super::*;

fn wf(ms: i64, seen: bool) -> WatchFrame {
    WatchFrame {
        time: ms * 10_000,
        seen,
    }
}

#[test]
fn gap_is_zero_when_the_bubble_is_always_there() {
    let frames = [wf(0, true), wf(8, true), wf(16, true)];
    let g = analyse_gap(&frames, 0, 100 * 10_000);
    assert_eq!((g.missing, g.returned), (0, true));
}

#[test]
fn gap_runs_from_first_missing_frame_to_the_first_return() {
    let frames = [
        wf(0, true),
        wf(10, false),
        wf(17, false),
        wf(30, true),
        wf(40, true),
    ];
    let g = analyse_gap(&frames, 0, 100 * 10_000);
    assert_eq!((g.missing, g.returned), (2, true));
    assert!((g.ms - 20.0).abs() < 1e-9);
    // Frames outside the window are ignored.
    let g = analyse_gap(&frames, 25 * 10_000, 100 * 10_000);
    assert_eq!(g.missing, 0);
}

#[test]
fn gap_reports_a_bubble_that_never_came_back() {
    let frames = [wf(0, true), wf(10, false), wf(20, false)];
    let g = analyse_gap(&frames, 0, 50 * 10_000);
    assert!(!g.returned);
    assert_eq!(g.missing, 2);
}
