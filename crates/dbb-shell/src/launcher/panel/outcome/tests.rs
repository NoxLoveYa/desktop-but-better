use dbb_launcher::catalog::Tile;
use dbb_launcher::intent::{PinList, Power, Target};
use dbb_launcher::session::Timer;

use super::*;
use crate::launcher::panel::link::{self, Work};
use crate::launcher::panel::testutil::{Fixture, Spec};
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
    ] {
        assert!(launches(std::slice::from_ref(&intent)), "{intent:?}");
    }
    for intent in [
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
