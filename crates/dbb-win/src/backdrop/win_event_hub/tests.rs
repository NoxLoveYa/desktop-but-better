use super::*;
use crate::backdrop::{
    geometry::Region,
    mirror_window::create_hidden_window,
    win_events::{Event, Scope, WinEventWatcher},
};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

/// A subscriber with a queue of its own that nobody counts.
fn add(registry: &mut Registry, thread: u32, skip_process: Option<u32>) -> u64 {
    registry.add(thread, skip_process, Arc::new(Intake::new(Arc::default())))
}

fn routed(registry: &Registry, hwnd: isize, process_of: &dyn Fn(isize) -> u32) -> Vec<u32> {
    let mut threads = Vec::new();
    registry.route(hwnd, process_of, |s| threads.push(s.thread));
    threads
}

#[test]
fn the_hooks_are_wanted_while_any_subscriber_is_active() {
    let mut r = Registry::default();
    assert!(!r.hooks_wanted());
    let a = add(&mut r, 10, None);
    assert!(r.hooks_wanted());
    let b = add(&mut r, 11, None);
    assert!(r.set_active(a, false));
    assert!(r.hooks_wanted(), "b is still active");
    assert!(r.set_active(b, false));
    assert!(!r.hooks_wanted(), "all suspended");
    assert!(r.set_active(a, true));
    assert!(r.hooks_wanted());
    r.remove(a);
    assert!(!r.hooks_wanted(), "only a suspended one is left");
    r.remove(b);
    assert!(
        !r.set_active(b, true),
        "a subscriber that left cannot come back"
    );
    assert!(!r.hooks_wanted());
}

#[test]
fn an_event_goes_to_the_active_subscribers_that_hear_the_window() {
    let mut r = Registry::default();
    let a = add(&mut r, 10, None);
    let b = add(&mut r, 11, Some(7));
    let _c = add(&mut r, 12, Some(8));
    let process_of = |h: isize| if h == 100 { 7 } else { 9 };
    // Window 100 is of process 7: b leaves it out; c skips process 8 only.
    assert_eq!(routed(&r, 100, &process_of), vec![10, 12]);
    assert_eq!(routed(&r, 200, &process_of), vec![10, 11, 12]);
    r.set_active(a, false);
    assert_eq!(
        routed(&r, 200, &process_of),
        vec![11, 12],
        "a suspended subscriber hears nothing"
    );
    r.remove(b);
    assert_eq!(routed(&r, 200, &process_of), vec![12]);
}

#[test]
fn the_process_of_a_window_is_asked_once_and_only_when_a_subscriber_skips_one() {
    let asked = std::cell::Cell::new(0);
    let process_of = |_: isize| {
        asked.set(asked.get() + 1);
        1
    };
    let mut r = Registry::default();
    add(&mut r, 10, None);
    routed(&r, 5, &process_of);
    assert_eq!(asked.get(), 0, "nobody skips a process");
    add(&mut r, 11, Some(2));
    add(&mut r, 12, Some(3));
    assert_eq!(routed(&r, 5, &process_of), vec![10, 11, 12]);
    assert_eq!(asked.get(), 1, "once for both");
}

#[test]
fn a_window_that_is_gone_is_not_of_a_skipped_process() {
    let mut r = Registry::default();
    add(&mut r, 10, Some(7));
    assert_eq!(routed(&r, 5, &|_| 0), vec![10]);
}

#[test]
fn a_kind_is_carried_by_its_message_and_back() {
    for kind in Kind::ALL {
        assert_eq!(Kind::from_message(kind.message()), Some(kind));
    }
    assert_eq!(Kind::from_message(Kind::ALL[0].message() - 1), None);
    assert_eq!(Kind::from_message(Kind::Uncloaked.message() + 1), None);
    assert_eq!(Kind::from_message(0), None);
}

/// A watcher in the shared hearing of `hub` that sends the hwnd of every window event to the channel.
fn listener(
    hub: &Arc<EventHub>,
    skip_process: Option<u32>,
) -> (WinEventWatcher, mpsc::Receiver<(Kind, isize)>) {
    let (tx, rx) = mpsc::channel();
    let watcher = WinEventWatcher::start_in(
        Scope::Shared { skip_process },
        Some(hub.clone()),
        move || {
            Ok(move |event: Event| {
                if let Event::Window { kind, hwnd, .. } = event {
                    let _ = tx.send((kind, hwnd));
                }
            })
        },
    )
    .expect("shared watcher");
    (watcher, rx)
}

/// Makes a window (shown: a `Show` event) and returns it; the caller destroys it.
fn make_window() -> isize {
    create_hidden_window(Region {
        x: 0,
        y: 0,
        w: 32,
        h: 32,
    })
    .expect("a window")
    .0 as isize
}

fn destroy(h: isize) {
    // SAFETY: the window was made by the test, on this thread.
    let _ = unsafe { DestroyWindow(crate::backdrop::fidelity::hwnd(h)) };
}

/// Waits for an event of `kind` for window `h`; false after the time.
fn hears(rx: &mpsc::Receiver<(Kind, isize)>, kind: Kind, h: isize, wait: Duration) -> bool {
    let until = std::time::Instant::now() + wait;
    while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok((k, w)) if k == kind && w == h => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn the_hooks_are_on_with_the_first_active_subscriber_and_off_with_the_last() {
    let hub = EventHub::start().expect("hub");
    assert!(!hub.hooks_on(), "nobody listens yet");
    let (mut a, _ra) = listener(&hub, None);
    assert!(hub.hooks_on(), "the first subscriber waited for the hooks");
    let (mut b, _rb) = listener(&hub, None);
    assert!(hub.hooks_on());
    a.set_hooks(false);
    hub.settle();
    assert!(hub.hooks_on(), "b still listens");
    b.set_hooks(false);
    hub.settle();
    assert!(!hub.hooks_on(), "both suspended");
    a.set_hooks(true);
    hub.settle();
    assert!(hub.hooks_on(), "a resumed");
    a.stop();
    hub.settle();
    assert!(
        !hub.hooks_on(),
        "the last active one ended; b is only suspended"
    );
    b.stop();
}

#[test]
fn every_active_subscriber_hears_a_window_event_and_a_suspended_one_does_not() {
    let hub = EventHub::start().expect("hub");
    let (mut a, ra) = listener(&hub, None);
    let (mut b, rb) = listener(&hub, None);
    let (mut c, rc) = listener(&hub, None);
    c.set_hooks(false);
    let h = make_window();
    assert!(hears(&ra, Kind::Show, h, WAIT), "a hears the show");
    assert!(hears(&rb, Kind::Show, h, WAIT), "b hears the show");
    // The same event reached both: wait for the window to go as well.
    destroy(h);
    assert!(hears(&ra, Kind::Destroy, h, WAIT));
    assert!(hears(&rb, Kind::Destroy, h, WAIT));
    assert!(
        !hears(&rc, Kind::Show, h, Duration::from_millis(200)),
        "c is suspended"
    );
    // A resumed subscriber hears again.
    c.set_hooks(true);
    let h2 = make_window();
    assert!(hears(&rc, Kind::Show, h2, WAIT), "c resumed");
    destroy(h2);
    a.stop();
    b.stop();
    c.stop();
}

#[test]
fn a_subscriber_that_leaves_our_process_out_does_not_hear_our_windows() {
    let hub = EventHub::start().expect("hub");
    let (mut skipping, rs) = listener(&hub, Some(std::process::id()));
    let (mut plain, rp) = listener(&hub, None);
    let h = make_window();
    assert!(hears(&rp, Kind::Show, h, WAIT));
    destroy(h);
    assert!(hears(&rp, Kind::Destroy, h, WAIT));
    // Everything the skipping one heard was posted before what `plain` heard last; nothing of the window came.
    let mut ours = false;
    while let Ok((_, w)) = rs.try_recv() {
        ours |= w == h;
    }
    assert!(
        !ours,
        "a window of our process reached a subscriber that skips it"
    );
    skipping.stop();
    plain.stop();
}

#[test]
fn a_subscriber_that_ends_during_delivery_costs_the_others_nothing() {
    let hub = EventHub::start().expect("hub");
    let (mut keep, rk) = listener(&hub, None);
    let leavers: Vec<_> = (0..4).map(|_| listener(&hub, None)).collect();
    let stopper = thread::spawn(move || {
        for (mut w, _rx) in leavers {
            w.stop();
        }
    });
    // Windows come and go while the subscribers leave.
    let mut windows = Vec::new();
    for _ in 0..6 {
        windows.push(make_window());
    }
    for h in &windows {
        destroy(*h);
    }
    stopper.join().expect("the leavers ended");
    let last = make_window();
    assert!(
        hears(&rk, Kind::Show, last, WAIT),
        "the one that stayed hears on"
    );
    destroy(last);
    keep.stop();
    hub.settle();
    assert!(!hub.hooks_on());
}

#[test]
fn a_handler_that_fails_to_build_leaves_no_subscriber_and_no_hooks() {
    let hub = EventHub::start().expect("hub");
    let failed = WinEventWatcher::start_in(
        Scope::Shared { skip_process: None },
        Some(hub.clone()),
        || -> Result<fn(Event)> { Err(BackdropError::Unsupported("test")) },
    );
    assert!(matches!(failed, Err(BackdropError::Unsupported("test"))));
    hub.settle();
    assert!(!hub.hooks_on());
    assert!(!lock(&hub.shared.registry).hooks_wanted());
}

#[test]
fn commands_reach_a_shared_watcher_and_it_stops() {
    let hub = EventHub::start().expect("hub");
    let (tx, rx) = mpsc::channel();
    let mut watcher = WinEventWatcher::start_in(
        Scope::Shared { skip_process: None },
        Some(hub.clone()),
        move || {
            Ok(move |event: Event| {
                if let Event::Command(c) = event {
                    let _ = tx.send(c);
                }
            })
        },
    )
    .expect("shared watcher");
    watcher.post(7);
    assert_eq!(rx.recv_timeout(WAIT), Ok(7));
    watcher.stop();
    watcher.stop();
}

#[test]
fn a_full_queue_drops_location_events_only_and_asks_for_one_resync_when_it_has_drained() {
    let stats = Arc::new(EventStats::default());
    let intake = Intake::new(stats.clone());
    for _ in 0..QUEUE_CAP {
        assert!(intake.admit(Some(Kind::Location)));
    }
    // Full: a location event is dropped and counted; everything that is not one still goes in.
    assert!(!intake.admit(Some(Kind::Location)));
    assert!(!intake.admit(Some(Kind::Location)));
    assert_eq!(stats.dropped.load(Ordering::Relaxed), 2);
    assert!(
        intake.admit(Some(Kind::Show)),
        "a structural event is never dropped"
    );
    assert!(intake.admit(None), "neither is a resync");
    // The subscriber takes messages: no resync while more than `RESYNC_BELOW` wait, then exactly one.
    let mut resyncs = 0;
    let waiting = QUEUE_CAP + 2;
    for taken in 1..=waiting {
        if intake.received() {
            resyncs += 1;
            assert!(
                waiting - taken < RESYNC_BELOW,
                "not before the queue has drained"
            );
        }
    }
    assert_eq!(resyncs, 1);
    assert!(!intake.resync_due(), "owed once");
    // Nothing was lost since: no resync owed.
    assert!(intake.admit(Some(Kind::Location)));
    assert!(!intake.received());
}

#[test]
fn a_failed_post_is_counted_gives_its_place_back_and_owes_a_resync() {
    let stats = Arc::new(EventStats::default());
    let intake = Intake::new(stats.clone());
    assert!(intake.admit(Some(Kind::Hide)));
    intake.post_failed();
    intake.post_failed();
    assert_eq!(stats.failed_posts.load(Ordering::Relaxed), 2);
    assert_eq!(
        intake.in_flight.load(Ordering::Relaxed),
        0,
        "the count does not underflow"
    );
    assert!(intake.resync_due(), "a lost event is made up for");
    assert!(!intake.resync_due());
}

#[test]
fn the_first_install_gets_longer_to_finish_and_a_failed_one_is_tried_again_by_the_next_change() {
    assert!(sync_timeout(false) > sync_timeout(true));
    assert!(needs_sync(true, true, true), "the hooks became wanted");
    assert!(needs_sync(true, false, true), "the hooks became unwanted");
    assert!(
        !needs_sync(false, true, true),
        "nothing changed and the hooks are as wanted"
    );
    assert!(
        !needs_sync(false, false, false),
        "unwanted hooks need no retry"
    );
    assert!(
        needs_sync(false, true, false),
        "wanted, and the last pass failed to make them"
    );
}

/// Waits for `what` to hold, for at most `WAIT`.
fn eventually(what: impl Fn() -> bool) -> bool {
    let until = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < until {
        if what() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    what()
}

#[test]
fn hooks_that_failed_are_made_again_when_a_subscriber_asks_for_them_once_more() {
    let fail = Arc::new(AtomicBool::new(false));
    let installer_fail = fail.clone();
    let hub = EventHub::start_with(Box::new(move || {
        if installer_fail.load(Ordering::SeqCst) {
            Vec::new()
        } else {
            install_hooks()
        }
    }))
    .expect("hub");
    // A subscriber without a thread of its own (the posts to it fail: nothing here reads them).
    let sub = hub.subscribe(0, None, Arc::default()).expect("subscribed");
    let control = sub.control();
    assert!(hub.hooks_on());
    control.set_active(false);
    hub.settle();
    assert!(!hub.hooks_on());
    // The system refuses the hooks when the subscriber resumes: nothing is on, and the hub says so.
    fail.store(true, Ordering::SeqCst);
    control.set_active(true);
    assert!(eventually(|| {
        let sync = lock(&hub.shared.sync);
        sync.done >= sync.requested
    }));
    assert!(!hub.hooks_on());
    assert!(!lock(&hub.shared.sync).hooks_ok);
    // The next resume asks again, though the subscriber was active already (nothing flipped).
    fail.store(false, Ordering::SeqCst);
    control.set_active(true);
    assert!(
        eventually(|| hub.hooks_on()),
        "the retry installed the hooks"
    );
    assert!(lock(&hub.shared.sync).hooks_ok);
}

#[test]
fn the_hooks_coming_back_make_every_active_subscriber_list_the_windows_again() {
    let hub = EventHub::start().expect("hub");
    let (resyncs_tx, resyncs) = mpsc::channel();
    let make = |tx: mpsc::Sender<&'static str>, name: &'static str| {
        WinEventWatcher::start_in(
            Scope::Shared { skip_process: None },
            Some(hub.clone()),
            move || {
                Ok(move |event: Event| {
                    if matches!(event, Event::Resync) {
                        let _ = tx.send(name);
                    }
                })
            },
        )
        .expect("shared watcher")
    };
    let mut a = make(resyncs_tx.clone(), "a");
    let mut b = make(resyncs_tx.clone(), "b");
    // The first subscription installed the hooks, and `a` was told; `b` found them in.
    assert_eq!(resyncs.recv_timeout(WAIT), Ok("a"));
    a.set_hooks(false);
    b.set_hooks(false);
    hub.settle();
    assert!(!hub.hooks_on());
    while resyncs.try_recv().is_ok() {}
    // `a` comes back: the hooks go in and `a` is told; `b` is suspended and is not.
    a.set_hooks(true);
    assert_eq!(resyncs.recv_timeout(WAIT), Ok("a"));
    assert!(
        resyncs.recv_timeout(Duration::from_millis(200)).is_err(),
        "b is suspended"
    );
    // `b` comes back while the hooks are in: nothing was lost for `a`, so only a hub that installs resyncs.
    b.set_hooks(true);
    assert!(resyncs.recv_timeout(Duration::from_millis(200)).is_err());
    a.stop();
    b.stop();
}

#[test]
fn a_hub_shuts_down_with_subscribers_gone_and_its_hooks_off() {
    let hub = EventHub::start().expect("hub");
    let (mut a, _ra) = listener(&hub, None);
    a.stop();
    // The watcher holds the hub too (its control).
    drop(a);
    let shared = hub.shared.clone();
    drop(hub);
    assert!(!shared.hooks_on.load(Ordering::SeqCst));
    assert_eq!(
        Arc::strong_count(&shared),
        1,
        "the hub thread let go of the state"
    );
}
