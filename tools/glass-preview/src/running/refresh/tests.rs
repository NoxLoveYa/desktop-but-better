use super::*;

#[test]
fn rect_history_unites_a_bucket_and_keeps_the_newest_rect() {
    let mut h = RectHistory::default();
    // Three rects in the same instant (one bucket) become one box covering all three.
    h.record((0, 0, 10, 10));
    h.record((5, 5, 20, 20));
    h.record((30, 0, 40, 10));
    assert_eq!(h.recent(), vec![(0, 0, 40, 20)]);
    // An old rect drops out of the window, the newest stays whatever its age.
    let old = Instant::now() - Duration::from_secs(1);
    h.entries.clear();
    h.entries.push_back((old, (1, 1, 2, 2)));
    h.entries.push_back((old, (3, 3, 4, 4)));
    assert_eq!(h.recent(), vec![(3, 3, 4, 4)]);
}
