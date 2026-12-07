//! The observer's window procedure on a thread of its own: what a report must be to be taken, what is done with it, and what
//! is counted when it cannot be. Each test runs on its own thread, so each has its own `STATE`.

use std::sync::atomic::AtomicIsize;
use std::sync::mpsc::{sync_channel, Receiver};

use dbb_trayhook::SEND_TIMEOUT_MS;
use dbb_win::tray::payload::synth::{build, Spec};

use super::*;

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        hwnd: AtomicIsize::new(0),
        tid: AtomicU32::new(0),
        close: AtomicBool::new(false),
        counters: Default::default(),
    })
}

/// A state with a queue of `room` reports and the counters of the returned `Shared`.
fn state(room: usize) -> (Arc<Shared>, Receiver<Observed>) {
    let shared = shared();
    let (tx, rx) = sync_channel(room);
    STATE.with(|s| {
        *s.borrow_mut() = Some(ThreadState {
            tx,
            shared: shared.clone(),
            target: Target::Thread(Arc::new(AtomicU32::new(0))),
            dll: None,
            cache: None,
            hook: None,
            hooked: (0, 0),
            lib: None,
            verified: None,
            stopping: false,
        });
    });
    (shared, rx)
}

/// The `wParam` of a report the hook read `age_ms` ago: explorer's answer `held` and the tick of the call.
fn wp_of(held: bool, age_ms: u32) -> usize {
    // SAFETY: a plain call.
    let now = unsafe { GetTickCount64() };
    filter::pack_report(now.saturating_sub(u64::from(age_ms)), held)
}

/// One report as the hook sends it just now: `dw` is its `dwData`, `held` explorer's answer. The answer of the window
/// procedure.
fn report(dw: usize, bytes: &[u8], held: bool) -> isize {
    report_aged(dw, bytes, held, 0)
}

/// [`report`], read by the hook `age_ms` ago.
fn report_aged(dw: usize, bytes: &[u8], held: bool, age_ms: u32) -> isize {
    let cds = COPYDATASTRUCT {
        dwData: dw,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    on_report(
        WPARAM(wp_of(held, age_ms)),
        LPARAM(&cds as *const _ as isize),
    )
    .0
}

fn call(uid: u32, tip: &str) -> Vec<u8> {
    build(&Spec {
        uid,
        hicon: 0,
        tip: tip.to_owned(),
        ..Spec::default()
    })
}

fn lost(shared: &Shared) -> u32 {
    shared.counters.observed_lost.load(Ordering::SeqCst)
}

#[test]
fn only_a_report_with_the_hooks_magic_a_sane_size_and_data_is_taken() {
    let (shared, rx) = state(8);
    let good = call(1, "x");
    let bigger = vec![0u8; MAX_PAYLOAD + 1];
    for (what, answer) in [
        ("wrong magic", report(1, &good, true)),
        ("dwData 0", report(0, &good, true)),
        ("no bytes", report(OBSERVED_TRAY_CALL, &[], true)),
        ("over the bound", report(OBSERVED_TRAY_CALL, &bigger, true)),
    ] {
        assert_eq!(answer, 0, "{what}");
    }
    let no_data = COPYDATASTRUCT {
        dwData: OBSERVED_TRAY_CALL,
        cbData: 8,
        lpData: std::ptr::null_mut(),
    };
    assert_eq!(
        on_report(WPARAM(1), LPARAM(&no_data as *const _ as isize)).0,
        0,
        "a null data pointer"
    );
    assert_eq!(on_report(WPARAM(1), LPARAM(0)).0, 0, "no struct at all");
    assert!(rx.try_recv().is_err(), "nothing was queued");
    assert_eq!(shared.counters.own_dropped.load(Ordering::SeqCst), 0);
    assert_eq!(lost(&shared), 0, "refusing a report is not losing one");
}

#[test]
fn a_taken_report_is_queued_with_explorers_answer_and_a_later_stamp_each() {
    let (shared, rx) = state(8);
    let bytes = call(2, "seen");
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, true), 1);
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, false), 1);
    let take = |o: Observed| match o {
        Observed::Call {
            stamp,
            packet,
            explorer_held,
            ..
        } => (stamp, packet.nid.uid, explorer_held),
        Observed::Bad { .. } => panic!("a call was expected"),
    };
    let (first, second) = (take(rx.try_recv().unwrap()), take(rx.try_recv().unwrap()));
    assert_eq!((first.1, first.2), (2, true), "explorer answered non-zero");
    assert_eq!((second.1, second.2), (2, false), "explorer answered 0");
    assert!(first.0 < second.0, "stamps in the order of arrival");
    assert_eq!(lost(&shared), 0);
}

#[test]
fn a_payload_that_does_not_parse_is_queued_as_bad() {
    let (_shared, rx) = state(8);
    assert_eq!(report(OBSERVED_TRAY_CALL, &[1, 2, 3], true), 1);
    match rx.try_recv().unwrap() {
        Observed::Bad { size, .. } => assert_eq!(size, 3),
        Observed::Call { .. } => panic!("three bytes are no call"),
    }
}

#[test]
fn a_report_that_is_one_of_our_forwards_is_dropped_once() {
    let (shared, rx) = state(8);
    // Bytes no other test forwards (the ring is the process's).
    let bytes = call(0x0BAD_F00D, "own forward of the thread test");
    let cds = COPYDATASTRUCT {
        dwData: 1,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    let forward = own::push_forward(LPARAM(&cds as *const _ as isize)).expect("a tray call");
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, true), 1);
    assert_eq!(shared.counters.own_dropped.load(Ordering::SeqCst), 1);
    assert!(rx.try_recv().is_err(), "ours is not an app's call");
    // The forward timed out: its entry stays, and was consumed by its report. The same bytes again are the app's.
    forward.settle(false);
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, true), 1);
    assert!(rx.try_recv().is_ok(), "one forward, one dropped report");
}

#[test]
fn a_report_that_finds_the_queue_full_is_counted_as_lost() {
    let (shared, rx) = state(1);
    let bytes = call(3, "x");
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, true), 1);
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, true), 1);
    assert_eq!(lost(&shared), 1);
    assert_eq!(rx.try_iter().count(), 1);
}

#[test]
fn a_report_that_finds_the_state_borrowed_is_counted_and_added_to_the_counter_later() {
    let (shared, rx) = state(8);
    let bytes = call(4, "x");
    // A message sent to the window while `follow` runs: the state is in use.
    let busy = STATE.with(|s| {
        let _in_use = s.borrow_mut();
        report(OBSERVED_TRAY_CALL, &bytes, true)
    });
    assert_eq!(busy, 0);
    assert_eq!(
        lost(&shared),
        0,
        "not added yet: no state to reach the counter"
    );
    assert_eq!(LOST_BUSY.with(Cell::get), 1);
    assert_eq!(report(OBSERVED_TRAY_CALL, &bytes, true), 1);
    assert_eq!(lost(&shared), 1, "the next report added it");
    assert_eq!(LOST_BUSY.with(Cell::get), 0);
    assert_eq!(
        rx.try_iter().count(),
        1,
        "only the second report was queued"
    );
}

#[test]
fn a_report_that_finds_no_state_is_counted_and_added_when_the_state_ends() {
    let shared = shared();
    // No state: the thread is ending.
    assert_eq!(report(OBSERVED_TRAY_CALL, &call(5, "x"), true), 0);
    assert_eq!(LOST_BUSY.with(Cell::get), 1);
    // The state's drop adds what was counted.
    let (tx, _rx) = sync_channel(1);
    let state = ThreadState {
        tx,
        shared: shared.clone(),
        target: Target::Thread(Arc::new(AtomicU32::new(0))),
        dll: None,
        cache: None,
        hook: None,
        hooked: (0, 0),
        lib: None,
        verified: None,
        stopping: false,
    };
    drop(state);
    assert_eq!(lost(&shared), 1);
}

fn late_count(shared: &Shared) -> u32 {
    shared.counters.observed_late.load(Ordering::SeqCst)
}

#[test]
fn a_report_that_comes_after_the_hook_stopped_waiting_is_counted_and_never_applied() {
    let (shared, rx) = state(8);
    let bytes = call(6, "late");
    let timeout = SEND_TIMEOUT_MS;
    // Just inside the hook's wait: a fresh call.
    assert_eq!(
        report_aged(OBSERVED_TRAY_CALL, &bytes, true, timeout / 2),
        1
    );
    assert!(rx.try_recv().is_ok(), "within the wait: applied");
    assert_eq!(late_count(&shared), 0);
    // Past it (the sender may be answered, its icon handle freed; a loaded observer thread): dropped, even though explorer
    // held the icon.
    assert_eq!(
        report_aged(OBSERVED_TRAY_CALL, &bytes, true, timeout + 1_000),
        1
    );
    assert!(rx.try_recv().is_err(), "late: not applied");
    assert_eq!(late_count(&shared), 1);
    // A tick from the future (a forged or garbled word) wraps to a huge age and is late as well.
    // SAFETY: a plain call.
    let ahead = filter::pack_report(unsafe { GetTickCount64() } + 60_000, true);
    let cds = COPYDATASTRUCT {
        dwData: OBSERVED_TRAY_CALL,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    assert_eq!(
        on_report(WPARAM(ahead), LPARAM(&cds as *const _ as isize)).0,
        1
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(late_count(&shared), 2);
    assert_eq!(lost(&shared), 0, "late is not lost");
}

#[test]
fn a_late_report_that_is_one_of_our_forwards_is_dropped_as_ours_not_as_late() {
    let (shared, rx) = state(8);
    // Bytes no other test forwards (the ring is the process's).
    let bytes = call(0x0BAD_F11D, "own forward, reported late");
    let cds = COPYDATASTRUCT {
        dwData: 1,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    own::push_forward(LPARAM(&cds as *const _ as isize))
        .expect("a tray call")
        .settle(false);
    assert_eq!(
        report_aged(OBSERVED_TRAY_CALL, &bytes, true, SEND_TIMEOUT_MS + 1_000),
        1
    );
    assert_eq!(shared.counters.own_dropped.load(Ordering::SeqCst), 1);
    assert_eq!(late_count(&shared), 0);
    assert!(rx.try_recv().is_err());
}

#[test]
fn after_the_stop_message_the_hook_is_gone_and_a_follow_installs_none() {
    let (shared, _rx) = state(8);
    with_free_state(ThreadState::stop);
    // `follow` would look explorer up: with a state that is stopping it does nothing at all.
    with_free_state(ThreadState::follow);
    assert_eq!(shared.counters.hook_installs.load(Ordering::SeqCst), 0);
    let stopping = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|st| (st.stopping, st.hook.is_none()))
    });
    assert_eq!(stopping, Some((true, true)));
}
