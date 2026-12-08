use std::cell::Cell;
use std::rc::Rc;

use dbb_launcher::intent::Power;
use dbb_launcher::usage::Usage;
use dbb_launcher::view::Focus;

use super::*;
use crate::launcher::panel::testutil::{calls, data, ports, tile, DPI, WORK};
use crate::launcher::power::{Refusal as Held, RefusalKind};

fn source<'a>(usage: &'a Usage, refusal: Option<Held>) -> Source<'a> {
    Source {
        data: data(vec![tile("a")], crate::launcher::panel::testutil::facts()),
        usage,
        dock_keys: vec!["app:notepad".to_owned()],
        refusal,
        work: WORK,
        dpi: DPI,
    }
}

fn held(kind: RefusalKind, text: &str) -> Held {
    Held {
        action: Power::Restart,
        kind,
        text: text.to_owned(),
    }
}

#[test]
fn a_refusal_for_other_users_builds_the_session_through_with_refusal_and_arms_nothing() {
    let usage = Usage::default();
    let clock = Rc::new(Cell::new(0));
    let src = source(
        &usage,
        Some(held(
            RefusalKind::OthersSignedIn,
            "Someone else is still signed in to this PC.",
        )),
    );
    let session = session_for(&src, &ports(&clock, None));
    let v = session.view();
    assert_eq!(v.rows[0].key, "act:restart-anyway", "the anyway row, first");
    assert_eq!(v.focus, Some(Focus::Row(0)), "selected");
    assert!(
        !v.rows[0].armed,
        "but not armed: forcing takes two fresh actions"
    );
    assert_eq!(
        v.rows[0].detail,
        "Someone else is still signed in to this PC."
    );
}

#[test]
fn a_scheduled_shutdown_offers_no_row_and_is_only_logged() {
    let usage = Usage::default();
    let clock = Rc::new(Cell::new(0));
    let src = source(
        &usage,
        Some(held(
            RefusalKind::Scheduled,
            "A shutdown is already scheduled.",
        )),
    );
    let session = session_for(&src, &ports(&clock, None));
    assert!(
        session.view().rows.is_empty(),
        "the session has no place for a notice"
    );
    assert_eq!(session.view().focus, Some(Focus::Field));
}

#[test]
fn no_refusal_is_the_plain_empty_state_with_the_pins() {
    let usage = Usage::default();
    let clock = Rc::new(Cell::new(0));
    let session = session_for(&source(&usage, None), &ports(&clock, None));
    assert_eq!(session.view().tiles.len(), 1);
    assert_eq!(session.view().user, "Ada Lovelace");
}

#[test]
fn the_double_click_time_is_asked_at_every_open() {
    let usage = Usage::default();
    let clock = Rc::new(Cell::new(0));
    session_for(&source(&usage, None), &ports(&clock, None));
    assert_eq!(calls(|c| c.double_click), 1);
    session_for(&source(&usage, None), &ports(&clock, None));
    assert_eq!(calls(|c| c.double_click), 2);
}

#[test]
fn the_dock_keys_come_from_the_settings_pins() {
    let mut settings = Settings::default();
    settings.dock.pinned = vec![
        dbb_config::Pin {
            aumid: Some("Microsoft.Notepad".into()),
            path: None,
            args: None,
            name: None,
        },
        dbb_config::Pin {
            aumid: None,
            path: None,
            args: None,
            name: None,
        },
    ];
    assert_eq!(
        dock_keys(&settings),
        vec!["app:Microsoft.Notepad".to_owned()]
    );
}

#[test]
fn the_open_is_on_the_centre_of_the_monitor_given_else_the_cursor() {
    let monitor = Rect {
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1080,
    };
    assert_eq!(
        point(Some(monitor), || panic!("no cursor needed")),
        (2880, 540)
    );
    assert_eq!(point(None, || (10, 20)), (10, 20));
}
