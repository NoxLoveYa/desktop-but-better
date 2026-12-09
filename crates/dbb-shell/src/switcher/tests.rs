use super::*;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

type Events = mpsc::Receiver<(u64, u32)>;

fn hookless() -> (Switcher, Events) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let notify: hook::Notify = Arc::new(move |gen, ev| {
        let _ = tx.lock().expect("sender").send((gen, ev));
    });
    let s = Switcher::with_options(Options {
        hook: false,
        notify: Some(notify),
    });
    (s, rx)
}

/// The next thread event, passed on to the switcher as the app would.
fn pump(s: &mut Switcher, rx: &Events) -> (u64, u32) {
    let (gen, ev) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the thread said something");
    s.on_thread_event(gen, ev);
    (gen, ev)
}

/// Pumps until the thread's end.
fn pump_to_end(s: &mut Switcher, rx: &Events) -> Vec<(u64, u32)> {
    let mut got = Vec::new();
    loop {
        let e = pump(s, rx);
        got.push(e);
        if e.1 == EV_ENDED {
            return got;
        }
    }
}

#[test]
fn the_ids_are_the_ones_of_the_spec() {
    assert_eq!(WM_APP_SWITCH, WM_APP + 0x80);
    assert_eq!(WM_APP_SWITCH_HOOK, WM_APP + 0x81);
}

#[test]
fn nothing_runs_while_the_switcher_is_not_wanted() {
    let (mut s, rx) = hookless();
    s.set_fullscreen(true);
    s.set_fullscreen(false);
    s.set_in_fullscreen(true);
    s.reinstall();
    assert!(!s.running());
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn wanted_starts_one_thread_and_unwanted_ends_it_with_one_ended() {
    let (mut s, rx) = hookless();
    s.set_wanted(true);
    assert!(s.running());
    // Wishing again changes nothing.
    s.set_wanted(true);
    assert_eq!(pump(&mut s, &rx), (1, EV_READY));
    s.set_wanted(false);
    assert_eq!(pump_to_end(&mut s, &rx), vec![(1, EV_ENDED)]);
    assert!(!s.running());
    assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
}

#[test]
fn a_stop_before_ready_ends_once() {
    let (mut s, rx) = hookless();
    s.set_wanted(true);
    s.set_wanted(false);
    let got = pump_to_end(&mut s, &rx);
    assert_eq!(got.iter().filter(|e| e.1 == EV_ENDED).count(), 1, "{got:?}");
    assert!(!s.running());
}

#[test]
fn wanted_again_before_the_old_thread_ended_starts_the_next_one_after_it() {
    let (mut s, rx) = hookless();
    s.set_wanted(true);
    s.set_wanted(false);
    s.set_wanted(true);
    // The first thread ends; the second one starts then and not before.
    loop {
        let (gen, ev) = pump(&mut s, &rx);
        if (gen, ev) == (1, EV_ENDED) {
            break;
        }
    }
    assert!(s.running());
    assert_eq!(pump(&mut s, &rx), (2, EV_READY));
    s.stop();
    assert_eq!(pump_to_end(&mut s, &rx), vec![(2, EV_ENDED)]);
    assert!(!s.running());
}

#[test]
fn the_fullscreen_gate_is_kept_while_the_thread_runs() {
    let (mut s, rx) = hookless();
    s.set_wanted(true);
    assert!(s.gate().hook());
    s.set_fullscreen(true);
    assert!(s.running());
    assert!(!s.gate().hook());
    s.set_in_fullscreen(true);
    assert!(s.gate().hook());
    s.set_in_fullscreen(false);
    s.set_fullscreen(false);
    assert!(s.gate().hook());
    s.reinstall();
    s.stop();
    pump_to_end(&mut s, &rx);
}

#[test]
fn the_log_words_name_the_reason() {
    let g = |wanted, fullscreen, in_fullscreen| Gate {
        wanted,
        fullscreen,
        in_fullscreen,
    };
    assert_eq!(describe(&g(true, false, false)), "installed");
    assert_eq!(describe(&g(true, true, true)), "installed");
    assert_eq!(
        describe(&g(true, true, false)),
        "uninstalled (fullscreen front)"
    );
    assert_eq!(describe(&g(false, true, false)), "uninstalled (not wanted)");
}

#[test]
fn events_of_an_unknown_kind_or_an_old_generation_do_nothing() {
    let (mut s, rx) = hookless();
    s.set_wanted(true);
    s.on_thread_event(9, EV_ENDED);
    s.on_thread_event(1, 77);
    assert!(s.running());
    s.stop();
    pump_to_end(&mut s, &rx);
}

#[test]
fn the_log_words_name_the_launcher_too() {
    let g = |wanted, fullscreen, in_fullscreen| Gate {
        wanted,
        fullscreen,
        in_fullscreen,
    };
    let l = |on| LauncherGate { on, sticky: false };
    assert_eq!(
        describe_hook(&g(false, false, false), &l(true)),
        "installed (launcher only)"
    );
    assert_eq!(
        describe_hook(&g(true, false, false), &l(true)),
        "installed (switcher and launcher)"
    );
    // The launcher stays in the hook over a fullscreen app, the switcher does not.
    assert_eq!(
        describe_hook(&g(true, true, false), &l(true)),
        "installed (launcher only)"
    );
    // Without the launcher in it, the switcher's words.
    assert_eq!(
        describe_hook(&g(true, true, false), &l(false)),
        "uninstalled (fullscreen front)"
    );
    assert_eq!(
        describe_hook(&g(true, false, false), &l(false)),
        "installed"
    );
}

#[test]
fn the_launcher_command_id_is_the_one_of_the_spec() {
    assert_eq!(WM_APP_LAUNCHER, WM_APP + 0x82);
}

#[test]
fn the_launcher_alone_starts_one_thread_and_ends_it_with_one_ended() {
    let (mut s, rx) = hookless();
    s.set_launcher(true);
    assert!(s.running());
    assert_eq!(pump(&mut s, &rx), (1, EV_READY));
    s.set_launcher(false);
    assert_eq!(pump_to_end(&mut s, &rx), vec![(1, EV_ENDED)]);
    assert!(!s.running());
}

#[test]
fn the_thread_stays_while_either_feature_wants_it() {
    let (mut s, rx) = hookless();
    s.set_wanted(true);
    s.set_launcher(true);
    s.set_wanted(false);
    assert!(s.running(), "the launcher still wants it");
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_ok(), "ready");
    s.set_launcher(false);
    assert_eq!(pump_to_end(&mut s, &rx).last(), Some(&(1, EV_ENDED)));
}
