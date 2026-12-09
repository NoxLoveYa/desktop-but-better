use super::*;

const MS: i64 = 10_000;

#[test]
fn the_open_run_grows_the_glass_and_fades_the_content_in_and_ends_at_rest() {
    let mut m = Motion::new(true);
    assert!(m.running());
    // Before the first tick: the start of the run.
    assert_eq!(m.pose().fade, 0.0);
    assert_eq!(m.pose().scale, OPEN_FROM_SCALE);
    m.tick(1_000 * MS);
    let mut last = m.pose();
    for ms in [20, 60, 100, 139] {
        m.tick((1_000 + ms) * MS);
        let p = m.pose();
        assert!(p.fade >= last.fade && p.scale >= last.scale, "{ms} ms");
        // The ease-out is within a hair of the end by 139 ms; before that it is clearly short of it.
        assert!(
            ms == 139 || (p.fade < 1.0 && p.scale < 1.0),
            "{ms} ms: {p:?}"
        );
        last = p;
    }
    assert!(m.running());
    // The tick that ends the run is the last one, and it is at rest.
    assert!(m.tick((1_000 + 140) * MS));
    assert!(!m.running());
    assert_eq!(m.pose(), Pose::REST);
}

#[test]
fn the_run_starts_at_the_first_tick_not_at_the_open() {
    let mut m = Motion::new(true);
    // The clock's first tick is long after the open (a cold start): the run still begins there.
    m.tick(9_999 * MS);
    assert_eq!(m.pose().fade, 0.0);
    m.tick((9_999 + 70) * MS);
    let mid = m.pose();
    assert!(mid.fade > 0.5 && mid.fade < 1.0, "{mid:?}");
}

#[test]
fn finish_now_jumps_to_the_end_state_of_either_run() {
    let mut open = Motion::new(true);
    assert!(open.tick(i64::MAX));
    assert!(!open.running());
    assert_eq!(open.pose(), Pose::REST);

    let mut close = Motion::new(true);
    close.tick(i64::MAX);
    assert!(close.close());
    assert!(close.running() && close.closing() && !close.gone());
    assert!(close.tick(i64::MAX));
    assert!(close.gone() && !close.running());
    assert_eq!(close.pose().fade, 0.0);
}

#[test]
fn the_close_run_fades_out_in_ninety_milliseconds_and_ends_gone() {
    let mut m = Motion::new(true);
    m.tick(i64::MAX);
    assert!(m.close());
    m.tick(500 * MS);
    m.tick(545 * MS);
    let half = m.pose();
    assert!((half.fade - 0.5).abs() < 0.01, "{half:?}");
    assert!(half.scale < 1.0 && half.scale > 0.97);
    assert!(!m.gone());
    m.tick(590 * MS);
    assert!(m.gone(), "the last frame ends it");
    assert_eq!(m.pose().fade, 0.0);
}

#[test]
fn without_animations_the_panel_is_there_at_once_and_closes_at_once() {
    let mut m = Motion::new(false);
    assert!(!m.running());
    assert_eq!(m.pose(), Pose::REST);
    assert!(!m.tick(5), "no run, nothing moves");
    assert!(!m.close(), "no run to play: close now");
    assert!(m.gone());
}

#[test]
fn closing_again_while_closing_keeps_the_run() {
    let mut m = Motion::new(true);
    m.tick(i64::MAX);
    m.close();
    m.tick(10 * MS);
    m.tick(40 * MS);
    let before = m.pose();
    assert!(m.close());
    assert_eq!(m.pose(), before, "a second close does not restart the run");
}

#[test]
fn a_close_while_leaving_goes_on_from_where_the_run_is() {
    let mut m = Motion::new(true);
    m.tick(i64::MAX);
    assert!(m.leave());
    m.tick(500 * MS);
    m.tick(545 * MS);
    let half = m.pose();
    assert!((half.fade - 0.5).abs() < 0.01, "{half:?}");
    // The close takes over: no jump back to full, and the rest of the 90 ms is left.
    assert!(m.close());
    assert_eq!(m.pose(), half);
    m.tick(600 * MS);
    m.tick(644 * MS);
    assert!(!m.gone(), "44 ms of the other 45");
    m.tick(645 * MS);
    assert!(m.gone());
    // A close from a rest or an open run still starts from the top.
    let mut m = Motion::new(true);
    m.tick(i64::MAX);
    assert!(m.close());
    assert_eq!(m.pose(), Pose::REST);
}
