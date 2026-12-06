use super::*;

#[test]
fn events_map_to_kinds() {
    assert_eq!(Kind::from_event(EVENT_OBJECT_SHOW), Some(Kind::Show));
    assert_eq!(
        Kind::from_event(EVENT_OBJECT_LOCATIONCHANGE),
        Some(Kind::Location)
    );
    assert_eq!(Kind::from_event(EVENT_OBJECT_REORDER), Some(Kind::Reorder));
    assert_eq!(Kind::from_event(0x8005), None);
}

#[test]
fn only_a_location_change_or_a_move_size_event_leaves_the_window_list_alone() {
    assert!(Kind::Reorder.is_structural());
    assert!(Kind::Show.is_structural());
    assert!(Kind::Foreground.is_structural());
    assert!(!Kind::Location.is_structural());
    assert!(!Kind::MoveSizeStart.is_structural());
    assert!(!Kind::MoveSizeEnd.is_structural());
}

#[test]
fn the_hook_thread_starts_takes_a_command_and_stops() {
    let (tx, rx) = mpsc::channel();
    let mut watcher = WinEventWatcher::start(move || {
        Ok(move |event: Event| {
            if let Event::Command(c) = event {
                let _ = tx.send(c);
            }
        })
    })
    .expect("hook thread");
    watcher.post(7);
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(7));
    watcher.stop();
    watcher.stop();
}

#[test]
fn the_hooks_can_go_off_and_on_again_between_commands_and_the_thread_still_stops() {
    let (tx, rx) = mpsc::channel();
    let mut watcher = WinEventWatcher::start(move || {
        Ok(move |event: Event| {
            if let Event::Command(c) = event {
                let _ = tx.send(c);
            }
        })
    })
    .expect("hook thread");
    // Commands and hook switches arrive in the order they were posted.
    watcher.post(1);
    watcher.set_hooks(false);
    watcher.set_hooks(false);
    watcher.post(2);
    watcher.set_hooks(true);
    watcher.set_hooks(true);
    watcher.post(3);
    let wait = std::time::Duration::from_secs(5);
    assert_eq!(
        (
            rx.recv_timeout(wait),
            rx.recv_timeout(wait),
            rx.recv_timeout(wait)
        ),
        (Ok(1), Ok(2), Ok(3))
    );
    // Off at the end: the thread still ends.
    watcher.set_hooks(false);
    watcher.stop();
}

#[test]
fn a_foreground_scoped_watcher_starts_takes_a_command_and_stops() {
    let (tx, rx) = mpsc::channel();
    let mut watcher = WinEventWatcher::start_scoped(Scope::Foreground, move || {
        Ok(move |event: Event| {
            if let Event::Command(c) = event {
                let _ = tx.send(c);
            }
        })
    })
    .expect("hook thread");
    watcher.post(9);
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(9));
    watcher.stop();
}

/// `cargo test -p dbb-win --lib -- --ignored --nocapture what_idle_hook_threads_cost`: what the WinEvent threads of
/// N sources cost while nothing of ours happens, N = 1, 2, 3, 8 s each, with a handler that only counts. Two
/// designs, one after the other: a hook thread of its own per source (`Scope::All`, the design before the hub) and
/// the shared hub (`Scope::Shared`: one hook thread, the sources only hear the top-level window events it posts).
/// The total is every thread of the run (the hub's too). The desktop is whatever it is (other programs' window
/// events are what wakes them), so it is a reading, not a gate. Needs no window, no GPU and no input. The real
/// tracker's handler costs more per event than this counter (a structural event is an `EnumWindows` and a diff)
/// and is paid by every tracker in both designs.
#[test]
#[ignore = "measurement; reads the window events of the desktop it runs on for about a minute"]
fn what_idle_hook_threads_cost() {
    use std::sync::atomic::AtomicU64;
    use windows::Win32::{
        Foundation::CloseHandle,
        System::{
            Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION},
            WindowsProgramming::QueryThreadCycleTime,
        },
    };
    let cycles_of = |thread_id: u32| -> u64 {
        let mut cycles = 0u64;
        // SAFETY: plain calls; the handle is closed again, the out pointer is a live local.
        unsafe {
            if let Ok(h) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread_id) {
                let _ = QueryThreadCycleTime(h, &mut cycles);
                let _ = CloseHandle(h);
            }
        }
        cycles
    };
    let seconds = std::env::var("DBB_IDLE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8u64);
    // `DBB_SYNTH_EVENTS=<per second>`: a window of ours that moves that many times a second (a location change of a
    // top-level window each, and a hide and a show every tenth), for a desktop that happens to be quiet. The same
    // load for every run, so the designs can be compared; not the load of a real busy desktop (no pointer or caret
    // events).
    // `DBB_SYNTH_NOISE=<per second>` adds events that the hub's filter drops (a child window that moves: the stand-in
    // for the pointer and caret events, which are most of a real desktop's callbacks).
    let synth = std::env::var("DBB_SYNTH_EVENTS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok());
    let noise = std::env::var("DBB_SYNTH_NOISE")
        .ok()
        .and_then(|s| s.parse::<u64>().ok());
    let stop_synth = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let synth_thread = synth.map(|rate| {
        let stop = stop_synth.clone();
        let tick_rate = noise.unwrap_or(rate).max(rate).max(1);
        std::thread::spawn(move || {
            use windows::{
                core::w,
                Win32::UI::WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE,
                    SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
                    WS_CHILD, WS_VISIBLE,
                },
            };
            let region = crate::backdrop::geometry::Region {
                x: 0,
                y: 0,
                w: 64,
                h: 32,
            };
            let window =
                crate::backdrop::mirror_window::create_hidden_window(region).expect("a window");
            // SAFETY: a plain call; the parent is the window made above.
            let child = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!(""),
                    WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    8,
                    8,
                    Some(window),
                    None,
                    None,
                    None,
                )
            }
            .expect("a child window");
            let every = (tick_rate / rate.max(1)).max(1);
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                // SAFETY: plain calls on the windows made above, on this thread.
                unsafe {
                    if n.is_multiple_of(every) {
                        let _ = SetWindowPos(
                            window,
                            None,
                            -30000 + (n % 50) as i32,
                            -30000,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                        if (n / every) % 10 == 9 {
                            let _ = ShowWindow(window, SW_HIDE);
                            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                        }
                    } else {
                        let _ = SetWindowPos(
                            child,
                            None,
                            (n % 20) as i32,
                            0,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                n += 1;
                std::thread::sleep(std::time::Duration::from_micros(1_000_000 / tick_rate));
            }
            // SAFETY: made above on this thread.
            let _ = unsafe { DestroyWindow(window) };
        })
    });
    for shared in [false, true] {
        for count in [1usize, 2, 3] {
            // A private hub per run, so that its thread is the only one and is counted.
            let hub = shared.then(|| EventHub::start().expect("hub"));
            let scope = if shared {
                Scope::Shared { skip_process: None }
            } else {
                Scope::All
            };
            let counters: Vec<Arc<AtomicU64>> =
                (0..count).map(|_| Arc::new(AtomicU64::new(0))).collect();
            let mut watchers = Vec::new();
            for c in &counters {
                let c = c.clone();
                watchers.push(
                    WinEventWatcher::start_in(scope, hub.clone(), move || {
                        Ok(move |event: Event| {
                            if matches!(event, Event::Window { .. }) {
                                c.fetch_add(1, Ordering::Relaxed);
                            }
                        })
                    })
                    .expect("hook thread"),
                );
            }
            let mut threads: Vec<u32> = watchers.iter().map(|w| w.thread_id).collect();
            threads.extend(hub.as_ref().map(|h| h.thread_id()));
            // Let the hooks settle (the first thread of a process loads the accessibility DLLs), then read.
            std::thread::sleep(std::time::Duration::from_secs(2));
            let before: Vec<u64> = threads.iter().map(|&t| cycles_of(t)).collect();
            let events_before: Vec<u64> =
                counters.iter().map(|c| c.load(Ordering::Relaxed)).collect();
            let callbacks_before: Vec<u64> = watchers
                .iter()
                .map(|w| w.stats.callbacks.load(Ordering::Relaxed))
                .collect();
            let all_callbacks = || callback_counts().iter().map(|c| c.1).sum::<u64>();
            let all_before = all_callbacks();
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            let after: Vec<u64> = threads.iter().map(|&t| cycles_of(t)).collect();
            let per_second = |n: u64| n as f64 / seconds as f64;
            let mut total = 0.0;
            for (i, &thread) in threads.iter().enumerate() {
                let mcycles = (after[i] - before[i]) as f64 / 1e6 / seconds as f64;
                total += mcycles;
                let name = if i < count {
                    format!("source {i}")
                } else {
                    "hub".into()
                };
                let (events, callbacks) = match counters.get(i) {
                    Some(c) => (
                        per_second(c.load(Ordering::Relaxed) - events_before[i]),
                        per_second(
                            watchers[i].stats.callbacks.load(Ordering::Relaxed)
                                - callbacks_before[i],
                        ),
                    ),
                    // The hub's callbacks are the process's (nothing else has hooks in this run).
                    None => (0.0, per_second(all_callbacks() - all_before)),
                };
                eprintln!(
                    "  {} {count}: {name} (thread {thread}): {callbacks:.0} wake-ups/s, {events:.1} window events/s, {mcycles:.2} Mcycles/s",
                    if shared { "shared hub," } else { "own hooks," }
                );
            }
            eprintln!(
                "{} x{count}: total {total:.2} Mcycles/s",
                if shared { "shared hub" } else { "own hooks" }
            );
            for w in &mut watchers {
                w.stop();
            }
        }
    }
    stop_synth.store(true, Ordering::Relaxed);
    if let Some(t) = synth_thread {
        let _ = t.join();
    }
}

#[test]
fn a_quit_is_posted_again_only_while_it_can_still_come_through() {
    assert!(!quit_retry_wanted(true, 1), "posted: done");
    assert!(
        quit_retry_wanted(false, 1),
        "a full queue: the thread drains it, try again"
    );
    assert!(!quit_retry_wanted(false, QUIT_TRIES), "never for ever");
}

/// A watcher of `scope` whose handler blocks on its first command until `release` is sent; `entered` says it did.
fn stuck_watcher(
    scope: Scope,
    hub: Option<Arc<EventHub>>,
) -> (WinEventWatcher, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let watcher = WinEventWatcher::start_in(scope, hub, move || {
        Ok(move |event: Event| {
            if let Event::Command(1) = event {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
            }
        })
    })
    .expect("watcher");
    (watcher, entered, release)
}

/// A handler that does not return (and a thread queue that the UI thread has filled) must not make `stop` wait for
/// ever: `WM_QUIT` cannot be posted, the failures are counted, `stop_within` gives up after its time, and the thread
/// ends by itself (the stop flag) as soon as the handler returns.
fn stop_with_a_stuck_handler_and_a_full_queue(scope: Scope, hub: Option<Arc<EventHub>>) {
    let (mut watcher, entered, release) = stuck_watcher(scope, hub);
    assert!(watcher.post(1));
    entered
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the handler is stuck in the command");
    // The queue limit of a thread is 10,000 messages.
    let mut posted = 0;
    while posted < 20_000 && watcher.post(2) {
        posted += 1;
    }
    assert!(
        posted < 20_000,
        "the queue of a thread that does not read is limited"
    );
    assert!(
        watcher.stats.failed_posts.load(Ordering::Relaxed) >= 1,
        "the failed post is counted"
    );
    let started = std::time::Instant::now();
    assert!(
        !watcher.stop_within(Duration::from_millis(100)),
        "the thread cannot end while its handler is stuck"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "and stop did not wait for it"
    );
    // The handler returns: the thread sees the flag at its next message, though the queue is still full.
    release.send(()).expect("release");
    assert!(
        watcher.stop_within(Duration::from_secs(5)),
        "the thread ended by itself"
    );
}

#[test]
fn stop_does_not_wait_for_ever_on_a_stuck_hook_thread_with_a_full_queue() {
    stop_with_a_stuck_handler_and_a_full_queue(Scope::All, None);
}

#[test]
fn stop_does_not_wait_for_ever_on_a_stuck_shared_thread_with_a_full_queue() {
    let hub = EventHub::start().expect("hub");
    stop_with_a_stuck_handler_and_a_full_queue(Scope::Shared { skip_process: None }, Some(hub));
}

#[test]
fn a_stop_that_gave_up_can_be_finished_by_a_later_one() {
    let (mut watcher, entered, release) = stuck_watcher(Scope::All, None);
    watcher.post(1);
    entered.recv_timeout(Duration::from_secs(5)).expect("stuck");
    assert!(!watcher.stop_within(Duration::from_millis(50)));
    // A second call can still join it once it ends.
    release.send(()).expect("release");
    assert!(watcher.stop_within(Duration::from_secs(5)));
    assert!(watcher.stop_within(Duration::ZERO), "nothing left to stop");
}

#[test]
fn callback_slots_keep_system_and_object_events_apart() {
    assert_ne!(
        callback_slot(EVENT_SYSTEM_FOREGROUND),
        callback_slot(0x8003)
    );
    assert_eq!(callback_slot(EVENT_OBJECT_LOCATIONCHANGE), 32 + 0x0B);
    assert!(callback_slot(EVENT_OBJECT_UNCLOAKED) < 64);
}

#[test]
fn a_handler_that_fails_to_build_is_an_error() {
    let result =
        WinEventWatcher::start(|| -> Result<fn(Event)> { Err(BackdropError::Unsupported("test")) });
    assert!(matches!(result, Err(BackdropError::Unsupported("test"))));
}
