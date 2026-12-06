use super::*;
use std::time::Duration;

#[test]
fn the_due_time_is_relative_in_100_ns_ticks() {
    let t0 = Instant::now();
    assert_eq!(relative_due(t0, t0 + Duration::from_millis(16)), -160_000);
    assert_eq!(relative_due(t0, t0 + Duration::from_secs(2)), -20_000_000);
}

#[test]
fn a_deadline_in_the_past_is_due_at_once() {
    let t0 = Instant::now();
    assert_eq!(relative_due(t0 + Duration::from_secs(1), t0), -1);
    assert_eq!(relative_due(t0, t0), -1);
}

#[test]
fn the_timer_is_armed_only_while_a_deadline_is_set() {
    let Ok(mut t) = OneShot::new() else { return };
    assert_eq!(
        t.armed(),
        None,
        "a new timer is not armed: it wakes nothing"
    );
    let d = Instant::now() + Duration::from_secs(60);
    t.set(Some(d));
    assert_eq!(t.armed(), Some(d));
    t.set(Some(d));
    assert_eq!(t.armed(), Some(d), "the same deadline again is no call");
    t.set(None);
    assert_eq!(t.armed(), None);
}

#[test]
fn a_timer_that_fires_wakes_a_wait_once() {
    use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
    let Ok(mut t) = OneShot::new() else { return };
    t.set(Some(Instant::now() + Duration::from_millis(5)));
    // SAFETY: the handle is ours and alive.
    let r = unsafe { WaitForSingleObject(t.handle(), 2000) };
    assert_eq!(r, WAIT_OBJECT_0, "fired");
    t.fired();
    // One-shot: it does not fire again.
    // SAFETY: as above.
    let again = unsafe { WaitForSingleObject(t.handle(), 30) };
    assert_ne!(again, WAIT_OBJECT_0);
}
