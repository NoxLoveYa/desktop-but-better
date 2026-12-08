//! The launcher's half of the hook thread without a hook: the thread's lifecycle, its thread messages and the state it
//! keeps. No hook is installed, nothing is injected, no window is made.

use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use dbb_launcher::winkey::KeyIn;

use super::super::{spawn, Notify, Options, EV_ENDED, EV_READY};
use super::*;

type Events = mpsc::Receiver<(u64, u32)>;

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

#[test]
fn start_flush_stop_gives_ready_then_one_ended_and_the_flush_is_handled() {
    let (opts, rx) = hookless();
    let before = COUNTERS.flushes.load(Ordering::Relaxed);
    let h = spawn(5, opts, false).expect("a thread");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok((5, EV_READY)));
    h.flush(3);
    // The loop took the message: it counts the flush (no other test posts one).
    let until = Instant::now() + Duration::from_secs(5);
    while COUNTERS.flushes.load(Ordering::Relaxed) == before {
        assert!(Instant::now() < until, "the FLUSH was never handled");
        std::thread::sleep(Duration::from_millis(2));
    }
    h.quit();
    assert_eq!(until_ended(&rx), vec![(5, EV_ENDED)]);
    assert!(
        rx.recv_timeout(Duration::from_millis(150)).is_err(),
        "an event came after EV_ENDED"
    );
}

#[test]
fn a_flush_for_a_machine_that_holds_nothing_sends_nothing_and_survives() {
    // The thread has no hook, so its machine is idle: the flush is `Keep`.
    let (opts, rx) = hookless();
    let h = spawn(6, opts, true).expect("a thread");
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok((6, EV_READY)));
    h.flush(1);
    h.flush(u32::MAX);
    h.reinstall();
    h.set_hook(false);
    h.quit();
    assert_eq!(until_ended(&rx), vec![(6, EV_ENDED)]);
}

#[test]
fn the_flush_api_without_a_thread_is_harmless() {
    // No hook thread runs for this id (0): the post is refused and nothing else happens.
    assert!(!post_thread_of(0));
}

fn post_thread_of(tid: u32) -> bool {
    super::super::post_thread(tid, super::super::MSG_FLUSH, 1)
}

#[test]
fn a_reset_machine_is_idle_and_a_stray_timer_does_nothing() {
    reset();
    assert_eq!(with_state(|s| s.is_opening()), Some(false));
    // A timer that is not ours, or none, does nothing.
    on_timer(0);
    on_timer(12345);
    on_sync();
}

#[test]
fn sticky_keys_can_be_read_without_side_effects() {
    // A system read only: whatever the answer on this PC, it is a plain bool and no input is touched.
    let first = crate::switcher::hook::sticky_keys_on();
    assert_eq!(first, crate::switcher::hook::sticky_keys_on());
}

#[test]
fn lost_keys_are_logged_at_most_once_a_minute_and_none_are_forgotten() {
    let t0 = Instant::now();
    let mut log = LostLog::default();
    assert_eq!(log.note(2, t0), Some(2), "the first line is at once");
    assert_eq!(log.note(3, t0 + Duration::from_secs(1)), None);
    assert_eq!(log.note(1, t0 + Duration::from_secs(59)), None);
    assert_eq!(
        log.note(0, t0 + Duration::from_secs(60)),
        Some(4),
        "a line after a minute holds all that waited"
    );
    assert_eq!(
        log.note(0, t0 + Duration::from_secs(200)),
        None,
        "nothing pending"
    );
    assert_eq!(log.note(5, t0 + Duration::from_secs(230)), Some(5));
    assert_eq!(log.note(1, t0 + Duration::from_secs(231)), None);
}

fn held_keys(count: usize, lost: usize) -> Held {
    let key = KeyIn {
        vk: 0x41,
        scan: 0,
        flags: 0,
        up: false,
        repeat: false,
        own: false,
        alt: false,
        ctrl: false,
        shift: false,
        wins_down: 0,
        time: 0,
    };
    Held {
        replay: Some(Batch::of(&vec![key; count])),
        lost,
    }
}

#[test]
fn a_replay_over_a_fullscreen_app_is_dropped_and_every_event_of_it_is_lost() {
    let (replay, lost) = plan_replay(held_keys(3, 1), true);
    assert!(replay.is_none(), "nothing is injected into a game");
    assert_eq!(lost, 4, "the three of the batch and the one lost before");
}

#[test]
fn a_replay_with_no_fullscreen_app_in_front_is_sent_whole() {
    let (replay, lost) = plan_replay(held_keys(3, 1), false);
    assert_eq!(replay.expect("a batch").inputs().len(), 3);
    assert_eq!(lost, 1);
}

#[test]
fn over_a_fullscreen_app_only_the_flush_replays_and_only_with_the_setting_on() {
    // (fullscreen, after_flush, launcher.in_fullscreen) -> dropped
    for (fullscreen, after_flush, in_fullscreen, want) in [
        (false, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, true, true, false),
        // A launcher that is inactive over a game never holds keys; a replay that still comes is dropped.
        (true, true, false, true),
        (true, false, false, true),
        // The setting is on: the FLUSH comes after the panel took the foreground, so the keys reach it. The timer, a
        // full buffer and a give-back may reach the game, so they are dropped.
        (true, true, true, false),
        (true, false, true, true),
    ] {
        assert_eq!(
            replay_drops(fullscreen, after_flush, in_fullscreen),
            want,
            "fullscreen {fullscreen}, after_flush {after_flush}, in_fullscreen {in_fullscreen}"
        );
    }
}

/// `key_part` runs the Win machine, and so sends its mask key and the replacement of a Win up (`send_win_mask`), only
/// while `WinState::runs(active)`, with `active` the flag `active_flags` writes from the gate.
#[test]
fn the_win_mask_goes_over_a_fullscreen_app_only_with_the_launcher_setting_on() {
    use crate::switcher::life::active_flags;
    use crate::switcher::{Gate, LauncherGate};
    for (fullscreen, in_fullscreen) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let gate = LauncherGate {
            on: true,
            fullscreen,
            in_fullscreen,
            sticky: false,
        };
        let active = active_flags(&Gate::default(), &gate).launcher;
        assert_eq!(
            WinState::new(0).runs(active),
            !fullscreen || in_fullscreen,
            "fullscreen {fullscreen}, launcher.in_fullscreen {in_fullscreen}"
        );
    }
}

#[test]
fn the_type_ahead_reaches_the_panel_over_a_fullscreen_app_with_the_setting_on() {
    let drop = replay_drops(true, true, true);
    let (replay, lost) = plan_replay(held_keys(3, 0), drop);
    assert_eq!(replay.expect("a batch").inputs().len(), 3);
    assert_eq!(lost, 0);
}

#[test]
fn the_type_ahead_timer_drops_the_keys_over_a_fullscreen_app_even_with_the_setting_on() {
    // The timer is not a FLUSH: the panel may not have the foreground, so the keys would land in the game.
    let drop = replay_drops(true, false, true);
    let (replay, lost) = plan_replay(held_keys(3, 0), drop);
    assert!(replay.is_none());
    assert_eq!(lost, 3);
}

#[test]
fn nothing_held_loses_nothing_over_a_fullscreen_app() {
    let (replay, lost) = plan_replay(
        Held {
            replay: None,
            lost: 2,
        },
        true,
    );
    assert!(replay.is_none());
    assert_eq!(lost, 2);
}

#[test]
fn giving_back_with_nothing_held_is_a_no_op() {
    reset();
    give_back();
    give_back();
    assert_eq!(with_state(|s| s.engaged()), Some(false));
}
