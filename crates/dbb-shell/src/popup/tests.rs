use super::dispatch::{
    dispatch, holds_capture, pump, release_capture_of, restore_foreground, take_handover,
};
use super::window::{rounded_spans, Gone};
use super::*;
use windows::Win32::UI::{Input::KeyboardAndMouse::SetCapture, WindowsAndMessaging::WM_TIMER};

#[test]
fn the_window_is_the_glass_and_its_film() {
    let p = Plan {
        glass: Rect {
            left: 100,
            top: 200,
            right: 300,
            bottom: 450,
        },
        radius: 14,
        margin: 12,
    };
    assert_eq!(
        p.outer(),
        Rect {
            left: 88,
            top: 188,
            right: 312,
            bottom: 462
        }
    );
    let g = p.glass_in_window();
    assert_eq!((g.x, g.y, g.w, g.h), (12.0, 12.0, 200.0, 250.0));
}

/// A message-only window of a system class: it can own a timer and be asked for its `WM_TIMER`s.
fn timer_window() -> HWND {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WS_OVERLAPPED,
    };
    // SAFETY: plain calls with static strings; a message-only window needs no parent procedure of ours.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("dbb-timer-test"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }
    .expect("a message-only window")
}

/// `WM_TIMER` for `TIMER_ID` is due on `window` (taken off its queue).
fn timer_due(window: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE};
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local; the window belongs to this thread.
    unsafe { PeekMessageW(&mut msg, Some(window), WM_TIMER, WM_TIMER, PM_REMOVE) }.as_bool()
        && msg.wParam.0 == TIMER_ID
}

#[test]
fn a_timer_that_fired_is_killed_and_does_not_tick_again() {
    let window = timer_window();
    let mut timer = Timer::default();
    timer.arm(window, 1);
    assert!(timer.armed);
    let start = Instant::now();
    while !timer_due(window) {
        assert!(start.elapsed().as_secs() < 5, "the timer never fired");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // What the host does when the tick reaches it: the content has not armed it again.
    timer.fired(window);
    assert!(!timer.armed);
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert!(
        !timer_due(window),
        "a repeating timer was left running: KillTimer never ran"
    );
    // Armed again by the content: it ticks again.
    timer.arm(window, 1);
    let start = Instant::now();
    while !timer_due(window) {
        assert!(start.elapsed().as_secs() < 5, "the timer did not restart");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    timer.kill(window);
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert!(!timer_due(window));
    // SAFETY: our window.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
}

#[test]
fn a_handed_over_foreground_is_used_once_and_only_while_it_is_fresh() {
    // No window of that handle exists: nothing to give back.
    HANDOVER.with(|h| h.set(Some((0x7fff_fff0, Instant::now()))));
    assert_eq!(take_handover(), None);
    assert_eq!(take_handover(), None, "taken either way");
    // A real window, but too old.
    let window = timer_window();
    HANDOVER.with(|h| h.set(Some((window.0 as isize, Instant::now()))));
    assert_eq!(take_handover(), Some(window.0 as isize));
    assert_eq!(take_handover(), None, "once");
    let stale =
        Instant::now().checked_sub(std::time::Duration::from_millis(HANDOVER_MS as u64 + 50));
    if let Some(stale) = stale {
        HANDOVER.with(|h| h.set(Some((window.0 as isize, stale))));
        assert_eq!(take_handover(), None);
    }
    // SAFETY: our window.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
}

#[test]
fn returning_the_handover_consumes_it_so_a_later_open_does_not_reuse_a_stale_one() {
    let window = timer_window();
    // A failed open (About could not open) returns it; the next popup then finds nothing to take over.
    HANDOVER.with(|h| h.set(Some((window.0 as isize, Instant::now()))));
    return_handover();
    assert_eq!(take_handover(), None);
    // Nothing owed: nothing happens (and nothing panics).
    return_handover();
    // A handover of a gone window is dropped without a foreground call.
    HANDOVER.with(|h| h.set(Some((0x7fff_fff0, Instant::now()))));
    return_handover();
    assert_eq!(take_handover(), None);
    restore_foreground(0);
    // SAFETY: our window.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(window) };
}

#[test]
fn a_message_that_arrives_while_the_host_list_is_borrowed_waits_and_is_not_dropped() {
    assert!(QUEUE.with(|q| q.borrow().is_empty()));
    HOSTS.with(|h| {
        let _borrowed = h.borrow_mut();
        dispatch(Raw::Redraw);
        assert_eq!(
            QUEUE.with(|q| q.borrow().len()),
            1,
            "dropped instead of kept for the next pump"
        );
    });
    assert!(
        !PUMPING.get(),
        "a stopped pump must not stay marked as running"
    );
    // The borrow is over: the next pump takes it.
    pump();
    assert!(QUEUE.with(|q| q.borrow().is_empty()));
}

#[test]
fn a_dismissal_by_widget_while_the_host_list_is_borrowed_waits_for_the_borrow_to_end() {
    assert!(QUEUE.with(|q| q.borrow().is_empty()));
    HOSTS.with(|h| {
        let _borrowed = h.borrow_mut();
        // A handler is on the stack: `is_open` says "yes, being handled", so the message is queued, not dropped.
        dismiss_widget("display-confirm");
        assert_eq!(
            QUEUE.with(|q| q.borrow().len()),
            1,
            "the close was lost instead of queued"
        );
    });
    assert!(!PUMPING.get());
    // The borrow is over: the next pump takes it (no popup of that widget is open here, so nothing closes).
    pump();
    assert!(QUEUE.with(|q| q.borrow().is_empty()));
    // With nothing open, nothing is queued.
    dismiss_widget("display-confirm");
    assert!(QUEUE.with(|q| q.borrow().is_empty()));
}

#[test]
fn a_capture_another_window_took_is_not_released_by_a_popup_that_lost_it() {
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
    let (a, b) = (timer_window(), timer_window());
    let (ha, hb) = (a.0 as isize, b.0 as isize);
    // SAFETY: our windows, on this thread.
    unsafe { SetCapture(a) };
    assert!(holds_capture(ha) && !holds_capture(hb));
    // `b` never had it (or lost it): releasing for `b` leaves `a`'s capture.
    release_capture_of(hb);
    assert!(holds_capture(ha), "released a capture that was not its own");
    release_capture_of(ha);
    assert!(!holds_capture(ha));
    assert!(!holds_capture(0));
    // SAFETY: our windows.
    unsafe {
        let _ = DestroyWindow(a);
        let _ = DestroyWindow(b);
    }
}

#[test]
fn a_new_look_without_an_open_popup_is_dropped_and_not_queued() {
    assert!(!is_open());
    set_look(Look {
        scheme: 0.0,
        ..Look::default()
    });
    assert!(
        QUEUE.with(|q| q.borrow().is_empty()),
        "nobody would ever take it off the queue"
    );
}

#[test]
fn a_key_sent_without_an_open_popup_is_dropped_and_not_queued() {
    assert!(!is_open());
    send_key(0x09);
    assert!(
        QUEUE.with(|q| q.borrow().is_empty()),
        "nobody would ever take it off the queue"
    );
}

#[test]
fn the_defaults_of_the_new_options_are_todays_behaviour() {
    let content = Gone;
    assert!(content.refracts());
    assert!(!content.glass_hidden());
    assert!(!content.wants_alt_keys());
    assert!(!content.wants_middle());
}

#[test]
fn the_input_region_is_the_rounded_glass_inside_the_film() {
    let spans = rounded_spans(200, 100, 14, 12);
    let hit = |x: i32, y: i32| {
        spans
            .iter()
            .any(|s| x >= s.0 && x < s.2 && y >= s.1 && y < s.3)
    };
    assert!(hit(12 + 100, 12 + 50), "the middle of the glass");
    assert!(!hit(5, 50), "the film on the left takes no input");
    assert!(!hit(100, 3), "the film above takes no input");
    assert!(!hit(12, 12), "the rounded corner is cut away");
    assert!(hit(12 + 14, 12), "the top edge past the corner");
    for s in &spans {
        assert!(s.0 >= 12 && s.1 >= 12 && s.2 <= 212 && s.3 <= 112, "{s:?}");
    }
    assert!(rounded_spans(0, 10, 4, 12).is_empty());
}

#[test]
fn a_press_away_closes_an_active_popup_as_away_and_a_pinned_one_stays() {
    use super::handle::dismissal;
    // The launcher's panel over a game, a press on another monitor's window: it closes as `Away`, which never restores.
    assert_eq!(
        dismissal(Raw::DismissAway, false),
        Some(Outcome::Close(CloseReason::Away))
    );
    assert_eq!(dismissal(Raw::DismissAway, true), Some(Outcome::Stay));
    // The other requests keep their reasons (Esc is the content's own close, not one of these).
    assert_eq!(
        dismissal(Raw::DismissActive, false),
        Some(Outcome::Close(CloseReason::Dismissed))
    );
    assert_eq!(dismissal(Raw::DismissActive, true), Some(Outcome::Stay));
    assert_eq!(
        dismissal(Raw::Dismiss, true),
        Some(Outcome::Close(CloseReason::Dismissed))
    );
    assert!(dismissal(Raw::Lost, false).is_none());
}
