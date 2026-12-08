use windows::core::HSTRING;

use super::*;

#[test]
fn a_second_run_waits_for_the_first_and_gives_up_when_it_lasts() {
    // Its own name: a real setup running while the tests do must not matter.
    let name = HSTRING::from(format!(
        "Local\\desktop-but-better.test-setup-{}",
        std::process::id()
    ));
    let name = &name;
    let first = acquire_named(PCWSTR(name.as_ptr()), 1000).expect("the first run takes it");
    // A mutex is recursive for the thread that owns it, so the second run is another thread, as another process would be.
    let other = |wait_ms| {
        std::thread::scope(|s| {
            s.spawn(move || acquire_named(PCWSTR(name.as_ptr()), wait_ms).is_some())
                .join()
                .unwrap()
        })
    };
    assert!(!other(100), "held: the wait ends without the lock");
    drop(first);
    assert!(other(1000), "free again once the first run ended");
}
