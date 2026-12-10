use dbb_launcher::catalog::Tile;
use dbb_launcher::catalog::{Facts, WinItem};
use dbb_launcher::intent::{PinList, Power, ProcRef, Target};
use dbb_launcher::session::Timer;

use super::*;
use crate::launcher::panel::link::{self, Work};
use crate::launcher::panel::testutil::{calls, facts, Fixture, Spec};
use crate::popup::{Content, Event, TimerRequest};

fn tile() -> Tile {
    Tile {
        key: "app:x".into(),
        name: "x".into(),
        launch: Target::AppsFolder("x".into()),
        admin_path: None,
    }
}

#[test]
fn only_a_pick_that_starts_something_leaves_it_the_foreground() {
    let open = Intent::Open {
        key: "app:x".into(),
        launch: Target::AppsFolder("x".into()),
    };
    for intent in [
        open,
        Intent::Locate {
            path: "C:\\a.txt".into(),
        },
        Intent::RunAsAdmin {
            path: "C:\\a.exe".into(),
        },
        Intent::AccountSettings,
        Intent::WindowsStart,
        Intent::Run {
            line: "cmd".into(),
            admin: false,
        },
        Intent::OpenUrl {
            url: "https://duckduckgo.com/?q=a".into(),
        },
        Intent::EndElevated {
            procs: vec![ProcRef { pid: 1, created: 2 }],
        },
    ] {
        assert!(launches(std::slice::from_ref(&intent)), "{intent:?}");
    }
    for intent in [
        Intent::CloseWindow { hwnd: 5 },
        Intent::ForgetRun { line: "cmd".into() },
        Intent::EndProcesses {
            procs: vec![ProcRef { pid: 1, created: 2 }],
            force: false,
        },
        Intent::Need(dbb_launcher::intent::Need::Processes),
        Intent::Copy { text: "4".into() },
        Intent::Power(Power::Restart),
        Intent::SetPin {
            list: PinList::Launcher,
            tile: tile(),
            on: true,
        },
        Intent::MovePin { from: 0, to: 1 },
        Intent::Picked {
            query: "x".into(),
            key: "app:x".into(),
        },
        Intent::FileQuery {
            generation: 1,
            sql: "s".into(),
        },
    ] {
        assert!(!launches(std::slice::from_ref(&intent)), "{intent:?}");
    }
    assert!(launches(&[
        Intent::Picked {
            query: "n".into(),
            key: "app:n".into()
        },
        Intent::AccountSettings
    ]));
}

#[test]
fn outcomes_merge_in_order() {
    let a = Outcome {
        redraw: false,
        intents: vec![Intent::MovePin { from: 0, to: 1 }],
        timer_ms: Timer::Start(100),
        ..Outcome::default()
    };
    let b = Outcome {
        redraw: true,
        close: true,
        intents: vec![Intent::AccountSettings],
        timer_ms: Timer::Keep,
        forced_power: Some(Power::Restart),
    };
    let m = merge(a, b);
    assert!(m.redraw && m.close);
    assert_eq!(
        m.intents,
        vec![Intent::MovePin { from: 0, to: 1 }, Intent::AccountSettings]
    );
    assert_eq!(
        m.timer_ms,
        Timer::Start(100),
        "a Keep does not undo a Start"
    );
    assert_eq!(m.forced_power, Some(Power::Restart));
    let c = merge(
        Outcome::default(),
        Outcome {
            timer_ms: Timer::Stop,
            ..Outcome::default()
        },
    );
    assert_eq!(c.timer_ms, Timer::Stop);
}

#[test]
fn a_pick_with_the_close_motion_keeps_the_panel_until_the_last_frame() {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    // The open run ends.
    f.panel.on_event(Event::Frame { now: i64::MAX });
    assert!(!f.panel.animating());
    for c in "notepad".chars() {
        f.panel.on_event(Event::Char(c));
    }
    let r = f.panel.on_event(Event::Key(0x0D));
    assert!(!r.close && r.redraw, "the panel fades first");
    assert!(
        f.panel.animating(),
        "the host holds the frame clock for the close run"
    );
    assert!(f.panel.gives_foreground());
    assert_eq!(link::take_work().len(), 1, "the pick is already on its way");
    // Input is not taken while it closes.
    assert_eq!(f.panel.on_event(Event::Char('x')), Reply::IDLE);
    assert!(link::take_work().is_empty());
    let ms = |n: i64| n * 10_000;
    assert!(!f.panel.on_event(Event::Frame { now: ms(1_000) }).close);
    assert!(!f.panel.on_event(Event::Frame { now: ms(1_045) }).close);
    let last = f.panel.on_event(Event::Frame { now: ms(1_090) });
    assert!(last.close, "the last frame closes it");
    assert!(!f.panel.animating());
}

#[test]
fn the_close_run_cancels_the_timer_and_ignores_a_press_or_a_drag() {
    let mut f = Fixture::new(Spec {
        animate: true,
        pins: vec![crate::launcher::panel::testutil::tile("a")],
        ..Spec::default()
    });
    f.panel.on_event(Event::Frame { now: i64::MAX });
    let r = f.panel.on_event(Event::Key(0x1B));
    assert!(!r.close, "Esc on an empty query closes, by the motion");
    assert_eq!(f.panel.on_event(Event::Timer).timer, TimerRequest::Cancel);
    assert_eq!(
        f.panel.on_event(Event::MouseDown {
            x: 1,
            y: 1,
            primary: true
        }),
        Reply::IDLE
    );
    assert!(link::take_work().is_empty());
}

#[test]
fn without_a_motion_a_close_is_at_once() {
    let mut f = Fixture::new(Spec::default());
    assert!(!f.panel.animating());
    assert!(f.panel.on_event(Event::Key(0x1B)).close);
}

#[test]
fn the_host_finishing_the_motion_at_once_leaves_the_panel_at_rest() {
    let mut f = Fixture::new(Spec {
        animate: true,
        ..Spec::default()
    });
    assert!(f.panel.animating(), "the open run");
    let r = f.panel.on_event(Event::Frame { now: i64::MAX });
    assert!(r.redraw && !r.close);
    assert!(!f.panel.animating());
}

#[test]
fn the_caret_blinks_with_the_systems_rate_and_rests_after_ten_idle_seconds() {
    let mut f = Fixture::new(Spec {
        blink: Some(500),
        ..Spec::default()
    });
    assert_eq!(f.panel.opened(), TimerRequest::Arm(500));
    assert!(f.panel.caret_on);
    f.at(500);
    let r = f.panel.on_event(Event::Timer);
    assert!(!f.panel.caret_on && r.redraw, "off");
    assert_eq!(r.timer, TimerRequest::Arm(500));
    f.at(1_000);
    let r = f.panel.on_event(Event::Timer);
    assert!(f.panel.caret_on && r.redraw, "on again");
    // Input restarts the idle time: ten seconds from the key, not from the open.
    f.at(9_000);
    f.panel.on_event(Event::Char('a'));
    f.at(10_500);
    assert_eq!(
        f.panel.on_event(Event::Timer).timer,
        TimerRequest::Arm(500),
        "still blinking"
    );
    f.at(19_000);
    let r = f.panel.on_event(Event::Timer);
    assert!(f.panel.caret_on, "solid");
    assert_eq!(
        r.timer,
        TimerRequest::Cancel,
        "an idle, open panel costs nothing"
    );
}

#[test]
fn a_key_while_the_caret_is_off_brings_it_back_and_the_blink_restarts() {
    let mut f = Fixture::new(Spec {
        blink: Some(500),
        ..Spec::default()
    });
    f.panel.opened();
    f.at(500);
    f.panel.on_event(Event::Timer);
    assert!(!f.panel.caret_on);
    f.at(600);
    let r = f.panel.on_event(Event::Char('a'));
    assert!(f.panel.caret_on && r.redraw);
}

#[test]
fn a_caret_that_does_not_blink_has_no_timer_at_all() {
    let mut f = Fixture::new(Spec::default());
    assert_eq!(f.panel.opened(), TimerRequest::Keep);
    assert!(f.panel.caret_on);
    let r = f.panel.on_event(Event::Char('a'));
    assert_eq!(r.timer, TimerRequest::Keep);
    assert!(link::take_work().is_empty());
}

#[test]
fn closing_the_panel_leaves_the_close_for_the_launcher_after_the_intents() {
    let mut f = Fixture::new(Spec::default());
    for c in "notepad".chars() {
        f.panel.on_event(Event::Char(c));
    }
    assert!(f.panel.on_event(Event::Key(0x0D)).close);
    f.panel.closed(crate::popup::CloseReason::Content);
    let work = link::take_work();
    assert!(
        matches!(&work[..], [Work::Intents(_), Work::Closed]),
        "{work:?}"
    );
}

fn window(hwnd: i64, title: &str) -> WinItem {
    WinItem {
        hwnd,
        title: title.to_owned(),
        app: "Notes".to_owned(),
        app_key: None,
        icon: None,
        place: String::new(),
        minimized: false,
        elevated: false,
    }
}

fn windows_panel() -> Fixture {
    let mut f = Fixture::new(Spec {
        facts: Facts {
            windows: true,
            commands: true,
            ..facts()
        },
        ..Spec::default()
    });
    f.panel
        .session
        .set_windows(vec![window(11, "Todo list"), window(12, "Todo later")]);
    f
}

#[test]
fn the_switches_are_taken_out_of_the_intents_in_order() {
    let mut intents = vec![
        Intent::Switch { hwnd: 5 },
        Intent::Copy { text: "x".into() },
        Intent::Switch { hwnd: 6 },
    ];
    assert_eq!(take_switches(&mut intents), [5, 6]);
    assert_eq!(intents, vec![Intent::Copy { text: "x".into() }]);
    assert!(take_switches(&mut intents).is_empty());
}

#[test]
fn a_switch_brings_the_window_up_in_the_handler_gives_the_foreground_and_never_reaches_the_link() {
    let mut f = windows_panel();
    for c in "todo list".chars() {
        f.panel.on_event(Event::Char(c));
    }
    link::take_work();
    let r = f.panel.on_event(Event::Key(0x0D));
    assert_eq!(calls(|c| c.switched.clone()), [11], "before the close");
    assert!(r.close, "and the panel closes");
    assert!(f.panel.gives_foreground());
    assert!(
        link::take_work().is_empty(),
        "the link never gets a switch (a title match records no pick either)"
    );
    assert_eq!(calls(|c| c.allowed), 0, "the plain call needs no allowance");
}

#[test]
fn a_switch_keeps_the_rest_of_the_pick_for_the_launcher() {
    // A window found by its app's name: the pick is recorded under the app's key, the switch is not.
    let mut f = windows_panel();
    f.panel.session.set_windows(vec![WinItem {
        app_key: Some("app:notepad".into()),
        ..window(21, "Todo list")
    }]);
    for c in "notepad".chars() {
        f.panel.on_event(Event::Char(c));
    }
    link::take_work();
    f.panel.on_event(Event::Key(0x0D));
    let work = link::take_work();
    assert_eq!(calls(|c| c.switched.clone()), [21]);
    assert!(
        matches!(&work[..], [Work::Intents(i)] if i.iter().all(|x| !matches!(x, Intent::Switch { .. }))),
        "{work:?}"
    );
}

#[test]
fn a_ladder_that_failed_gives_the_foreground_to_nobody() {
    let mut f = windows_panel();
    calls(|c| c.switch_failed = true);
    for c in "todo list".chars() {
        f.panel.on_event(Event::Char(c));
    }
    let r = f.panel.on_event(Event::Key(0x0D));
    assert_eq!(calls(|c| c.switched.clone()), [11]);
    assert!(r.close && !f.panel.gives_foreground());
}

#[test]
fn a_run_and_an_address_allow_the_foreground_first() {
    for query in [">cmd", "?cats"] {
        let mut f = windows_panel();
        for c in query.chars() {
            f.panel.on_event(Event::Char(c));
        }
        link::take_work();
        let before = calls(|c| c.allowed);
        let r = f.panel.on_event(Event::Key(0x0D));
        assert!(r.close, "{query}");
        assert_eq!(calls(|c| c.allowed), before + 1, "{query}");
        assert!(f.panel.gives_foreground(), "{query}");
    }
}

#[test]
fn the_elevated_end_of_a_program_allows_the_foreground_for_its_prompt() {
    let mut f = windows_panel();
    for c in "kill note".chars() {
        f.panel.on_event(Event::Char(c));
    }
    f.panel
        .session
        .set_procs(vec![dbb_launcher::catalog::ProcItem {
            key: "proc:c:\\p\\notepad.exe".into(),
            name: "Notepad".into(),
            image: "notepad.exe".into(),
            path: None,
            procs: vec![ProcRef { pid: 9, created: 3 }],
            memory: Some(1 << 20),
            windows: 0,
            admin: vec![ProcRef { pid: 9, created: 3 }],
        }]);
    link::take_work();
    calls(|c| {
        c.ctrl = true;
        c.shift = true;
    });
    let r = f.panel.on_event(Event::Key(0x0D));
    assert!(r.close && f.panel.gives_foreground());
    assert_eq!(calls(|c| c.allowed), 1);
    let work = link::take_work();
    assert!(
        matches!(&work[..], [Work::Intents(i)] if matches!(&i[..], [Intent::EndElevated { procs }] if procs.len() == 1)),
        "{work:?}"
    );
}

#[test]
fn a_close_of_a_window_keeps_the_panel_and_the_foreground() {
    let mut f = windows_panel();
    for c in "todo list".chars() {
        f.panel.on_event(Event::Char(c));
    }
    link::take_work();
    f.at(1);
    let o = f.panel.session.key(0x57, true, false, false, 1);
    let r = f.panel.settle(o);
    assert!(!r.close && !f.panel.gives_foreground());
    assert_eq!(calls(|c| c.allowed), 0);
    assert_eq!(
        link::take_work(),
        vec![Work::Intents(vec![Intent::CloseWindow { hwnd: 11 }])]
    );
}
