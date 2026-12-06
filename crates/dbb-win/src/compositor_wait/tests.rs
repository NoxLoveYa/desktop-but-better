use super::*;

use windows::Win32::{
    Foundation::CloseHandle,
    System::Threading::{CreateEventW, SetEvent},
};

#[test]
fn a_delay_elapses_on_the_timer_and_a_signalled_event_ends_it_early() {
    let timer = high_resolution_timer();
    assert_ne!(timer, 0, "a high-resolution timer");
    // SAFETY: plain calls creating an unnamed event.
    let event = unsafe { CreateEventW(None, false, false, None) }.expect("an event");
    let timer_handle = HANDLE(timer as *mut _);
    let started = std::time::Instant::now();
    assert!(wait_delay(event, timer_handle, 100_000), "10 ms elapse");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // The event is set before the wait: the long delay does not run.
    // SAFETY: the event is live.
    unsafe { SetEvent(event) }.expect("set");
    let started = std::time::Instant::now();
    assert!(
        !wait_delay(event, timer_handle, 600_000_000),
        "a 60 s delay is cut short by the event"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // SAFETY: both handles were made above and are closed once.
    unsafe {
        let _ = CloseHandle(event);
        let _ = CloseHandle(timer_handle);
    }
}

#[test]
fn a_delay_of_zero_or_less_is_one_unit_not_an_absolute_time() {
    let timer = high_resolution_timer();
    // SAFETY: plain calls creating an unnamed event.
    let event = unsafe { CreateEventW(None, false, false, None) }.expect("an event");
    let timer_handle = HANDLE(timer as *mut _);
    assert!(wait_delay(event, timer_handle, 0));
    assert!(wait_delay(event, timer_handle, -5));
    // SAFETY: both handles were made above and are closed once.
    unsafe {
        let _ = CloseHandle(event);
        let _ = CloseHandle(timer_handle);
    }
}
