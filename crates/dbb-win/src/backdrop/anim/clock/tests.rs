use super::*;
use std::time::{Duration, Instant};

#[test]
fn ticks_are_thinned_to_the_cap() {
    let interval = min_interval(60);
    assert_eq!(interval, 166_666);
    assert_eq!(min_interval(0), 0);
    let ms = |n: i64| n * 10_000;
    // The first tick is always due; then one per interval, give or take the half millisecond.
    assert!(tick_due(ms(5), None, interval));
    assert!(!tick_due(ms(5) + ms(4), Some(ms(5)), interval));
    assert!(!tick_due(ms(5) + ms(15), Some(ms(5)), interval));
    assert!(tick_due(ms(5) + 166_000, Some(ms(5)), interval));
    assert!(tick_due(ms(5) + ms(17), Some(ms(5)), interval));
    // Uncapped: every tick.
    assert!(tick_due(ms(5) + 1, Some(ms(5)), 0));
    // A 280 Hz clock with a 60 fps cap gives about 60 ticks over a second.
    let mut last = None;
    let mut due = 0;
    let mut now = 0i64;
    while now < ms(1000) {
        if tick_due(now, last, interval) {
            due += 1;
            last = Some(now);
        }
        now += 35_714; // 3.5714 ms
    }
    assert!((55..=62).contains(&due), "{due}");
}

#[test]
fn a_parked_clock_makes_no_wakeups_and_a_running_one_ticks_the_target_thread() {
    // The target is this test thread: it only needs a thread id that can receive messages, so
    // the "tracker" is a thread that blocks in GetMessage.
    let (tx, rx) = std::sync::mpsc::channel();
    let target = thread::spawn(move || {
        use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};
        tx.send(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() })
            .unwrap();
        let mut msg = MSG::default();
        let mut ticks = 0u32;
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            if msg.wParam.0 == 9 {
                ticks += 1;
            }
            if msg.wParam.0 == 99 {
                break;
            }
        }
        ticks
    });
    let tid = rx.recv().unwrap();
    let mut clock = AnimClock::start(tid, 9, 0, 3.6).expect("clock");
    let shared = clock.shared();
    // Parked: nothing for 150 ms.
    thread::sleep(Duration::from_millis(150));
    assert_eq!(shared.wakeups.load(Ordering::Relaxed), 0);
    assert!(!clock.is_running());
    // Running: ticks arrive (compositor ticks or the timeout fallback), and the pending flag
    // holds the next one back until the tracker has taken this one.
    clock.set_running(true);
    let started = Instant::now();
    while shared.ticks.load(Ordering::Relaxed) == 0 && started.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(shared.ticks.load(Ordering::Relaxed) >= 1);
    let first = shared.ticks.load(Ordering::Relaxed);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        shared.ticks.load(Ordering::Relaxed),
        first,
        "no second tick while one is pending"
    );
    shared.pending.store(false, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(100));
    assert!(shared.ticks.load(Ordering::Relaxed) > first);
    // Parked again: the wake-ups stop.
    clock.set_running(false);
    thread::sleep(Duration::from_millis(60));
    let parked_at = shared.wakeups.load(Ordering::Relaxed);
    thread::sleep(Duration::from_millis(150));
    assert_eq!(shared.wakeups.load(Ordering::Relaxed), parked_at);
    clock.stop();
    clock.stop();
    post_command(tid, 99);
    let ticks = target.join().unwrap();
    assert!(ticks >= 2, "{ticks}");
}
