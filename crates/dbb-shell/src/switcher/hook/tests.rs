use super::decide::Outcome;
use super::*;
use crate::switcher::keys::{UiState, Verdict};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

type Events = mpsc::Receiver<(u64, u32)>;

/// Lifecycle events into a channel instead of the app window; no hook is installed.
fn hookless() -> (Options, Events) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let notify: Notify = Arc::new(move |gen, ev| {
        let _ = tx.lock().expect("sender").send((gen, ev));
    });
    (
        Options {
            hook: false,
            notify: Some(notify),
        },
        rx,
    )
}

/// Everything the thread posts until (and including) its `EV_ENDED`.
fn until_ended(rx: &Events) -> Vec<(u64, u32)> {
    let until = Instant::now() + Duration::from_secs(5);
    let mut got = Vec::new();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let ev = rx.recv_timeout(left).expect("the thread ended");
        got.push(ev);
        if ev.1 == EV_ENDED {
            return got;
        }
    }
}

fn quiet(rx: &Events) {
    assert!(
        rx.recv_timeout(Duration::from_millis(150)).is_err(),
        "an event came after EV_ENDED"
    );
}

fn count(events: &[(u64, u32)], ev: u32) -> usize {
    events.iter().filter(|e| e.1 == ev).count()
}

#[test]
fn start_ready_quit_gives_ready_then_one_ended() {
    let (opts, rx) = hookless();
    let h = spawn(3, opts, false).expect("a thread");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok((3, EV_READY)));
    h.quit();
    assert_eq!(until_ended(&rx), vec![(3, EV_ENDED)]);
    quiet(&rx);
}

#[test]
fn a_stop_before_ready_is_carried_out_with_one_ended() {
    // The stop may come before the thread has its queue, between the queue and its first look, or after: always one end.
    for _ in 0..20 {
        let (opts, rx) = hookless();
        let h = spawn(1, opts, false).expect("a thread");
        h.quit();
        let got = until_ended(&rx);
        assert_eq!(count(&got, EV_ENDED), 1, "{got:?}");
        assert!(count(&got, EV_READY) <= 1, "{got:?}");
        quiet(&rx);
    }
}

#[test]
fn a_stop_after_ready_is_one_ended_however_many_times_it_is_asked() {
    let (opts, rx) = hookless();
    let h = spawn(1, opts, true).expect("a thread");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok((1, EV_READY)));
    // The wish and the nudges of a thread without a hook are harmless.
    h.set_hook(false);
    h.set_hook(true);
    h.reinstall();
    h.quit();
    h.quit();
    assert_eq!(count(&until_ended(&rx), EV_ENDED), 1);
    // Asking after the end does nothing.
    h.quit();
    h.reinstall();
    quiet(&rx);
}

#[test]
fn a_dropped_handle_ends_its_thread() {
    let (opts, rx) = hookless();
    let h = spawn(2, opts, false).expect("a thread");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok((2, EV_READY)));
    drop(h);
    assert_eq!(until_ended(&rx), vec![(2, EV_ENDED)]);
}

#[test]
fn the_handle_sees_that_the_thread_is_finished() {
    let (opts, rx) = hookless();
    let h = spawn(1, opts, false).expect("a thread");
    h.quit();
    until_ended(&rx);
    let until = Instant::now() + Duration::from_secs(5);
    while !h.finished() {
        assert!(Instant::now() < until, "the thread never finished");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_ui_numbers_are_read_back_by_the_hook() {
    ack(7);
    end(6);
    assert_eq!(ui_state(), UiState { acked: 7, ended: 6 });
    ack(0);
    end(0);
}

/// The verdict of a real machine for the first Alt+Tab (swallowed, an `Open`, the mask key asked for).
fn opening_verdict() -> Verdict {
    let key = Key {
        vk: crate::switcher::keys::VK_TAB,
        alt: true,
        now: 1000,
        ..Key::default()
    };
    let v = Machine::new(0).step(key, UiState::default());
    assert!(v.swallow && v.mask && matches!(v.post.map(|p| p.cmd), Some(Cmd::Open { .. })));
    v
}

#[test]
fn the_first_alt_tab_is_swallowed_and_masked_when_no_fullscreen_app_is_in_front() {
    for allowed in [false, true] {
        let out = settle(opening_verdict(), Some(true), false, allowed);
        assert_eq!(
            out,
            Outcome {
                swallow: true,
                reset: false,
                mask: true
            },
            "the setting only matters over a fullscreen app"
        );
    }
}

#[test]
fn a_fullscreen_app_in_front_gets_no_mask_key_but_the_tab_is_still_swallowed() {
    let out = settle(opening_verdict(), Some(true), true, false);
    assert!(out.swallow, "the switcher still opens");
    assert!(!out.mask, "nothing is injected over a fullscreen app");
}

#[test]
fn the_mask_key_goes_over_a_fullscreen_app_only_when_the_setting_allows_it() {
    let out = settle(opening_verdict(), Some(true), true, true);
    assert_eq!(
        out,
        Outcome {
            swallow: true,
            reset: false,
            mask: true
        }
    );
}

#[test]
fn in_fullscreen_with_the_switcher_off_sends_no_mask_key_from_the_hook() {
    use crate::switcher::keys_allowed;
    let off = keys_allowed(false, true);
    assert!(!off, "in_fullscreen counts only with the switcher on");
    assert!(keys_allowed(true, true));
    assert!(!keys_allowed(true, false) && !keys_allowed(false, false));
    // The hook: no mask key over a fullscreen app.
    assert!(!settle(opening_verdict(), Some(true), true, off).mask);
}

#[test]
fn an_open_that_could_not_be_posted_is_not_swallowed_and_sends_no_mask() {
    for (fullscreen, allowed) in [(false, false), (true, false), (true, true)] {
        let out = settle(opening_verdict(), Some(false), fullscreen, allowed);
        assert_eq!(
            out,
            Outcome {
                swallow: false,
                reset: true,
                mask: false
            }
        );
    }
}

#[test]
fn the_session_of_a_mask_key_over_a_fullscreen_app_is_remembered() {
    note_fullscreen_mask(41);
    assert!(fullscreen_mask_in(41));
    assert!(!fullscreen_mask_in(42), "another session");
    assert!(!fullscreen_mask_in(0), "no session is never a match");
    note_fullscreen_mask(0);
}

#[test]
fn a_failed_post_of_a_later_key_changes_nothing() {
    let next = Verdict {
        swallow: true,
        post: Some(Post {
            cmd: Cmd::Next,
            session: 1,
            tick: 1100,
        }),
        mask: false,
    };
    let out = settle(next, Some(false), false, false);
    assert!(out.swallow && !out.reset && !out.mask);
}

#[test]
fn the_mask_key_follows_a_swallow_only() {
    // A verdict that asks for the mask without a swallow (no machine makes one) sends nothing.
    let v = Verdict {
        swallow: false,
        post: None,
        mask: true,
    };
    assert!(!settle(v, None, false, true).mask);
}

#[test]
fn a_session_left_in_the_switcher_machine_is_forgotten_when_its_flag_turns_on_again() {
    // Thread-local state: this test's thread starts with its own idle machine and an unseen flag.
    let mut m = Machine::new(0);
    let alt_tab = Key {
        vk: 0x09,
        alt: true,
        now: 100,
        ..Key::default()
    };
    assert!(m.step(alt_tab, UiState { acked: 0, ended: 0 }).swallow);
    MACHINE.set(m);
    note_switcher_flag(false);
    assert!(
        MACHINE.get().is_open(),
        "turning off leaves it (it does not run)"
    );
    note_switcher_flag(true);
    assert!(!MACHINE.get().is_open(), "turning on starts from idle");
    // The numbering goes on: the next session is not a number the UI already saw.
    assert_eq!(MACHINE.get().session(), 1);
    // A flag that stays on changes nothing.
    MACHINE.set(m);
    note_switcher_flag(true);
    assert!(MACHINE.get().is_open());
}

#[test]
fn a_session_open_when_the_flag_is_read_again_is_not_reset() {
    // Thread-local state: this test's thread starts with its own idle machine and an unseen flag.
    note_switcher_flag(true);
    let mut m = MACHINE.get();
    let alt_tab = Key {
        vk: 0x09,
        alt: true,
        now: 100,
        ..Key::default()
    };
    assert!(m.step(alt_tab, UiState { acked: 0, ended: 0 }).swallow);
    MACHINE.set(m);
    // Every event of the procedure reads the flag: still on, the open session stays.
    note_switcher_flag(true);
    note_switcher_flag(true);
    assert!(MACHINE.get().is_open());
}

#[test]
fn the_default_options_install_the_hook_and_post_to_the_app() {
    let o = Options::default();
    assert!(o.hook);
    assert!(o.notify.is_none());
}
