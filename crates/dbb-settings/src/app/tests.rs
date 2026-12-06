use std::time::{Duration, Instant};

use super::actions::write_is_due;
use super::WRITE_DELAY;

#[test]
fn a_reload_with_edits_waiting_writes_only_when_no_write_is_planned_or_it_is_due() {
    let now = Instant::now();
    assert!(
        write_is_due(None, now),
        "nothing planned: do not wait for ever"
    );
    assert!(write_is_due(Some(now), now));
    assert!(write_is_due(Some(now - Duration::from_secs(1)), now));
    // The slider throttle and a failed write's back-off stay with their timer.
    assert!(!write_is_due(Some(now + WRITE_DELAY), now));
    assert!(!write_is_due(Some(now + Duration::from_secs(8)), now));
}

#[test]
fn a_moving_slider_is_written_a_few_times_a_second_at_most() {
    assert!(WRITE_DELAY >= Duration::from_millis(250));
}
