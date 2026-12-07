//! The ring of our own forwards (`observe::own`), pure: a `Ring` and an explicit clock.

use std::time::{Duration, Instant};

use super::super::own::{push_forward, reported_is_ours, Ring, MAX_AGE, RING};

fn add(uid: u8) -> Vec<u8> {
    vec![1, uid, 0xAA]
}

#[test]
fn a_report_equal_to_a_remembered_forward_is_ours_and_consumes_it() {
    let now = Instant::now();
    let mut ring = Ring::new();
    ring.push(vec![1, 2, 3], now);
    ring.push(vec![9; 40], now);
    assert!(!ring.take_match(&[1, 2], now), "a prefix is another call");
    assert!(!ring.take_match(&[1, 2, 3, 4], now));
    assert!(!ring.take_match(&[], now));
    assert!(ring.take_match(&[9; 40], now), "the nested one too");
    assert!(ring.take_match(&[1, 2, 3], now));
    assert!(
        !ring.take_match(&[1, 2, 3], now),
        "one forward, one dropped report"
    );
    assert_eq!(ring.len(), 0);
    assert!(
        !Ring::new().take_match(&[1, 2, 3], now),
        "nothing forwarded"
    );
}

#[test]
fn two_forwards_of_the_same_bytes_drop_two_reports_and_no_more() {
    let now = Instant::now();
    let mut ring = Ring::new();
    ring.push(add(1), now);
    ring.push(add(1), now);
    assert!(ring.take_match(&add(1), now));
    assert!(ring.take_match(&add(1), now));
    assert!(!ring.take_match(&add(1), now));
}

#[test]
fn an_answered_forward_is_forgotten_and_one_that_timed_out_stays_until_its_report() {
    let now = Instant::now();
    let mut ring = Ring::new();
    let answered = ring.push(add(1), now);
    ring.push(add(2), now);
    // The hook reports a call before the sender gets its answer: after an answer, no report is still to come.
    ring.settle(answered);
    assert!(
        !ring.take_match(&add(1), now),
        "the app's own identical call later is the app's"
    );
    // A send that timed out is not settled by the caller: its late report is still ours.
    assert!(ring.take_match(&add(2), now));
}

/// The sequence the stack could not handle: the ADD forwarded to explorer times out; the app's own DELETE reaches us while
/// explorer is still busy with the ADD; explorer reports the late ADD. Applied as the app's call, it would bring back an icon
/// the app deleted.
#[test]
fn a_forward_that_timed_out_is_still_recognised_when_explorer_reports_it_late() {
    let t0 = Instant::now();
    let mut ring = Ring::new();
    let (add_bytes, delete_bytes) = (add(7), vec![2, 7, 0xAA]);

    // 1. ADD arrives, is applied, forwarded; the send returns 0 after its timeout: not settled.
    ring.push(add_bytes.clone(), t0);
    // 2. The app deletes the icon: the DELETE reaches us directly (it is not in the ring) and is forwarded; explorer
    //    answers it at once, so it is settled and forgotten. (Its own report is dropped when it comes, before the answer.)
    let delete_id = ring.push(delete_bytes.clone(), t0 + Duration::from_millis(2100));
    assert!(ring.take_match(&delete_bytes, t0 + Duration::from_millis(2100)));
    ring.settle(delete_id);
    // 3. Explorer reports the late ADD: ours, dropped. The icon stays deleted.
    assert!(
        ring.take_match(&add_bytes, t0 + Duration::from_millis(2200)),
        "the late ADD is our own forward"
    );
    // 4. A real app ADD with the same bytes afterwards is the app's.
    assert!(!ring.take_match(&add_bytes, t0 + Duration::from_millis(2300)));
}

#[test]
fn the_ring_holds_eight_and_forgets_the_oldest_first() {
    let now = Instant::now();
    let mut ring = Ring::new();
    for uid in 0..RING as u8 + 2 {
        ring.push(add(uid), now);
    }
    assert_eq!(ring.len(), RING);
    assert!(!ring.take_match(&add(0), now), "the oldest went");
    assert!(!ring.take_match(&add(1), now));
    assert!(ring.take_match(&add(2), now));
    assert!(
        ring.take_match(&add(RING as u8 + 1), now),
        "the newest is kept"
    );
}

#[test]
fn a_forward_whose_report_never_came_is_forgotten_after_its_age() {
    let t0 = Instant::now();
    let mut ring = Ring::new();
    ring.push(add(1), t0);
    assert!(
        ring.take_match(&add(1), t0 + MAX_AGE - Duration::from_millis(1)),
        "still there just before its age"
    );
    ring.push(add(2), t0);
    assert!(
        !ring.take_match(&add(2), t0 + MAX_AGE),
        "explorer did not take it, or its hook did not report it"
    );
    assert_eq!(ring.len(), 0, "expired entries are dropped");
    // Time that goes backwards (a clock read on another thread) never panics and expires nothing.
    ring.push(add(3), t0 + Duration::from_secs(5));
    assert!(ring.take_match(&add(3), t0));
}

#[test]
fn a_forward_is_in_the_ring_from_the_push_and_only_for_a_tray_call() {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    // Bytes no other test sends (the ring is shared by every host of the process).
    let bytes = [0xD0u8, 0x0D, 0xF0, 0x0D, 0x42, 0x17];
    let cds = |dw: usize, data: &[u8]| COPYDATASTRUCT {
        dwData: dw,
        cbData: data.len() as u32,
        lpData: data.as_ptr() as *mut _,
    };
    let call = cds(1, &bytes);
    let forward = push_forward(LPARAM(&call as *const _ as isize));
    assert!(forward.is_some());
    forward.unwrap().settle(true);
    assert!(
        !reported_is_ours(&bytes),
        "answered: forgotten, nothing is left for a later report"
    );
    let forward = push_forward(LPARAM(&call as *const _ as isize)).unwrap();
    forward.settle(false);
    assert!(
        reported_is_ours(&bytes),
        "timed out: the late report is ours"
    );
    assert!(!reported_is_ours(&bytes), "and only once");
    for refused in [cds(0, &bytes), cds(3, &bytes), cds(1, &[])] {
        assert!(
            push_forward(LPARAM(&refused as *const _ as isize)).is_none(),
            "dwData {} size {}",
            refused.dwData,
            refused.cbData
        );
    }
    assert!(push_forward(LPARAM(0)).is_none());
}
