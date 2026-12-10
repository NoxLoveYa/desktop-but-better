use super::jump::{with_answer, Budget, Flow, Release};
use super::*;
use crate::dock::jump::{worker::Answer, JumpList};

fn answer(ticket: u64) -> Answer {
    Answer {
        ticket,
        app_id: Some("Co.App".into()),
        list: JumpList::default(),
    }
}

#[test]
fn a_menu_whose_answer_is_ready_opens_at_once_with_it() {
    let mut f: Flow<&str> = Flow::default();
    let t = f.ask(1_000);
    assert_eq!(t, 1);
    let r = f.release("menu", Some(t), |x| Some(answer(x)), 1_010);
    assert_eq!(r, Release::Open("menu", Some(answer(1))));
}

#[test]
fn a_menu_without_a_ticket_opens_without_a_list() {
    let mut f: Flow<&str> = Flow::default();
    let r = f.release("menu", None, |_| panic!("no ticket, nobody asked"), 0);
    assert_eq!(r, Release::Open("menu", None));
}

#[test]
fn the_answer_first_opens_the_waiting_menu_with_it_and_the_timer_then_does_nothing() {
    let mut f: Flow<&str> = Flow::default();
    let t = f.ask(1_000);
    // Released 40 ms after the click (the Start gate held it): 110 ms are left.
    assert_eq!(
        f.release("menu", Some(t), |_| None, 1_040),
        Release::Wait(110)
    );
    assert_eq!(
        f.answered(t, |x| Some(answer(x))),
        Some(("menu", Some(answer(t))))
    );
    assert_eq!(f.timer(1_150), Budget::Idle);
    assert_eq!(f.answered(t, |x| Some(answer(x))), None, "only once");
}

#[test]
fn the_timer_first_opens_the_menu_without_the_list_and_a_late_answer_changes_nothing() {
    let mut f: Flow<&str> = Flow::default();
    let t = f.ask(1_000);
    assert_eq!(
        f.release("menu", Some(t), |_| None, 1_000),
        Release::Wait(150)
    );
    assert_eq!(
        f.timer(1_100),
        Budget::Rearm(50),
        "fired early: wait the rest"
    );
    assert_eq!(f.timer(1_150), Budget::Open("menu"));
    assert_eq!(
        f.answered(t, |x| Some(answer(x))),
        None,
        "it fills the cache only"
    );
    assert_eq!(f.timer(1_200), Budget::Idle);
}

#[test]
fn a_release_past_the_budget_opens_without_waiting() {
    let mut f: Flow<&str> = Flow::default();
    let t = f.ask(1_000);
    // The Start gate held the menu for 300 ms: the budget is spent.
    assert_eq!(
        f.release("menu", Some(t), |_| None, 1_300),
        Release::Open("menu", None)
    );
    assert_eq!(f.timer(1_300), Budget::Idle);
}

#[test]
fn a_newer_click_replaces_the_waiting_menu_and_a_stale_ticket_is_ignored() {
    let mut f: Flow<&str> = Flow::default();
    let first = f.ask(1_000);
    assert_eq!(
        f.release("old", Some(first), |_| None, 1_010),
        Release::Wait(140)
    );
    let second = f.ask(1_050);
    assert_eq!(f.answered(first, |x| Some(answer(x))), None);
    assert_eq!(f.timer(1_200), Budget::Idle, "the old menu is gone");
    // The old menu released late (the Start gate): the click it belongs to was replaced.
    assert_eq!(
        f.release("older", Some(first), |_| None, 1_060),
        Release::Open("older", None)
    );
    assert_eq!(
        f.release("new", Some(second), |_| None, 1_060),
        Release::Wait(140)
    );
    f.cancel();
    assert_eq!(f.timer(1_300), Budget::Idle);
}

#[test]
fn only_an_icon_menu_takes_an_answer() {
    let at = Anchor { x: 1, y: 2 };
    let a = popup_anchor(&Request::Empty { anchor: at });
    let icon = Pending::DockIcon {
        anchor: a,
        app: None,
        name: "Notes".into(),
        target: None,
        jump: None,
    };
    let with = with_answer(icon, Some(answer(3)));
    assert!(matches!(&with, Pending::DockIcon { jump: Some(j), .. } if j.ticket == 3));
    let empty = Pending::DockEmpty { anchor: a };
    assert!(matches!(
        with_answer(empty, Some(answer(3))),
        Pending::DockEmpty { .. }
    ));
}

#[test]
fn the_stack_and_bin_menus_open_above_their_icons() {
    let at = Anchor { x: 400, y: 1300 };
    let above = popup::Anchor::Above(Rect {
        left: 400,
        top: 1300,
        right: 401,
        bottom: 1301,
    });
    let stack = Request::Stack {
        index: 0,
        name: "Downloads".into(),
        anchor: at,
    };
    let bin = Request::Bin {
        items: 2,
        anchor: at,
    };
    assert_eq!(popup_anchor(&stack), above);
    assert_eq!(popup_anchor(&bin), above);
}

#[test]
fn an_icon_menu_opens_above_the_icon_top_and_the_empty_dock_menu_at_the_cursor() {
    let at = Anchor { x: 400, y: 1300 };
    let item = Request::Item {
        app: None,
        pinned: true,
        name: "Notes".into(),
        target: None,
        anchor: at,
    };
    assert_eq!(
        popup_anchor(&item),
        popup::Anchor::Above(Rect {
            left: 400,
            top: 1300,
            right: 401,
            bottom: 1301
        })
    );
    assert_eq!(
        popup_anchor(&Request::Empty { anchor: at }),
        popup::Anchor::Point { x: 400, y: 1300 }
    );
}
