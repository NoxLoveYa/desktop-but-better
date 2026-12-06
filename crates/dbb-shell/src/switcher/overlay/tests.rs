use std::cell::{Cell, RefCell};

use super::*;
use crate::apps::{focus::Way, icons::Notify, AppId};
use crate::switcher::keys::{VK_DELETE, VK_ESCAPE, VK_RETURN, VK_TAB};

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SHIFT: Cell<bool> = const { Cell::new(false) };
    static NEW_LIST: RefCell<Option<Vec<SwitchEntry>>> = const { RefCell::new(None) };
    /// `switcher.in_fullscreen`, whether the open's key is sent, what the commit's raise did with its key.
    static ALLOWED: Cell<bool> = const { Cell::new(false) };
    static OPEN_SENDS: Cell<bool> = const { Cell::new(true) };
    static COMMIT_KEYS: Cell<u8> = const { Cell::new(0) };
    static COMMIT_TAKEN: Cell<bool> = const { Cell::new(true) };
    /// The pairs left the overlay offered to each activation.
    static LEFT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn note(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}

fn log() -> Vec<String> {
    LOG.with(|l| l.borrow().clone())
}

fn hooks() -> Hooks {
    Hooks {
        activate: |h, e, left| {
            note(format!("activate {h} {e:?}"));
            LEFT.with(|l| l.borrow_mut().push(left));
            Activated {
                mask_keys: COMMIT_KEYS.with(Cell::get),
                after_mask: (COMMIT_KEYS.with(Cell::get) > 0)
                    .then_some(COMMIT_TAKEN.with(Cell::get)),
                ..Activated::of(Way::Plain)
            }
        },
        keys_allowed: || ALLOWED.with(Cell::get),
        open_key: |left| {
            note(format!("open key, {left} left"));
            left > 0 && OPEN_SENDS.with(Cell::get)
        },
        close: |h| note(format!("close {h}")),
        end: |id| note(format!("end {id}")),
        shift_down: || SHIFT.with(Cell::get),
        take_list: || NEW_LIST.with(|l| l.borrow_mut().take()),
    }
}

fn entry(hwnd: Hwnd, minimized: bool) -> SwitchEntry {
    SwitchEntry {
        hwnd,
        app: AppId::Process(hwnd as u32),
        title: format!("window {hwnd}"),
        monitor: String::new(),
        minimized,
    }
}

fn entries(n: isize) -> Vec<SwitchEntry> {
    (1..=n).map(|i| entry(i * 10, false)).collect()
}

fn overlay_with(list: Vec<SwitchEntry>, front: Hwnd, reverse: bool) -> Overlay {
    let icons = Rc::new(RefCell::new(IconCache::new(Notify { hwnd: 0, msg: 0 })));
    Overlay::new(
        Params {
            entries: list,
            front,
            reverse,
            id: 7,
            work: Rect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            dpi: 96,
            cursor: (-1, -1),
            open_tick: 1000,
            age_ms: 3,
        },
        icons,
        hooks(),
    )
    .expect("an overlay")
}

fn overlay(n: isize) -> Overlay {
    overlay_with(entries(n), 10, false)
}

/// A screen point in the middle of card `i`.
fn centre_of(o: &Overlay, i: usize) -> (i32, i32) {
    let r = o.layout.rects(i).expect("card in view").card;
    (o.glass.left + r.x + r.w / 2, o.glass.top + r.y + r.h / 2)
}

#[test]
fn the_hooks_commands_have_their_own_key_codes() {
    assert_eq!(key_of(Cmd::Next), Some(KEY_NEXT));
    assert_eq!(key_of(Cmd::Prev), Some(KEY_PREV));
    assert_eq!(key_of(Cmd::Commit), Some(KEY_COMMIT));
    assert_eq!(key_of(Cmd::Key(0x1B)), Some(0x1B));
    assert_eq!(key_of(Cmd::Open { reverse: false }), None);
    // No virtual key of a window can be mistaken for them.
    assert!([KEY_NEXT, KEY_PREV, KEY_COMMIT].iter().all(|k| *k > 0xFF));
}

#[test]
fn a_switch_is_made_unless_the_window_is_in_front_already() {
    assert_eq!(activation(2, 1, false, true), Activation::Held);
    assert_eq!(activation(2, 1, true, true), Activation::Held);
    assert_eq!(activation(2, 1, false, false), Activation::Click);
    assert_eq!(activation(1, 1, false, true), Activation::Nothing);
    assert_eq!(activation(1, 1, false, false), Activation::Nothing);
    assert_eq!(
        activation(1, 1, true, true),
        Activation::Held,
        "minimised: restore it"
    );
    assert_eq!(activation(2, 0, false, true), Activation::Held);
}

#[test]
fn the_glass_is_hidden_until_the_timer_and_the_timer_is_armed_at_open() {
    let mut o = overlay(3);
    assert!(o.glass_hidden());
    assert_eq!(o.opened(), TimerRequest::Arm(SHOW_DELAY_MS));
    assert_eq!(active_session(), Some(7));
    let r = o.event(Event::Timer);
    assert!(r.redraw && !r.close);
    assert!(!o.glass_hidden());
    // A second timer changes nothing.
    assert_eq!(o.event(Event::Timer), Reply::IDLE);
}

#[test]
fn a_quick_tap_switches_to_the_second_window_without_showing_the_glass() {
    let mut o = overlay(3);
    o.opened();
    let r = o.event(Event::Key(KEY_COMMIT));
    assert!(r.close, "the popup closes");
    assert!(
        o.gives_foreground(),
        "the foreground stays with the window we switched to"
    );
    assert!(o.glass_hidden(), "the glass never showed");
    assert_eq!(
        log(),
        vec!["activate 20 Switch { commit: None }".to_string()]
    );
}

#[test]
fn the_hook_and_the_window_both_ending_the_session_switch_once() {
    let mut o = overlay(3);
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    assert_eq!(o.event(Event::AltUp), Reply::IDLE);
    assert_eq!(log().len(), 1);
}

#[test]
fn tab_walks_and_alt_up_from_the_window_commits() {
    let mut o = overlay(4);
    o.event(Event::Key(KEY_NEXT));
    o.event(Event::Key(KEY_NEXT));
    o.event(Event::Key(KEY_PREV));
    assert_eq!(o.session.selected(), 2);
    assert!(o.event(Event::AltUp).close);
    assert_eq!(
        log(),
        vec!["activate 30 Switch { commit: None }".to_string()]
    );
}

#[test]
fn a_tab_from_the_window_takes_its_way_from_shift() {
    let mut o = overlay(4);
    o.event(Event::Key(VK_TAB));
    assert_eq!(o.session.selected(), 2);
    SHIFT.with(|s| s.set(true));
    o.event(Event::Key(VK_TAB));
    assert_eq!(o.session.selected(), 1);
}

#[test]
fn escape_closes_without_switching_and_the_foreground_goes_back() {
    let mut o = overlay(3);
    assert!(o.event(Event::Key(VK_ESCAPE)).close);
    assert!(!o.gives_foreground());
    assert!(log().is_empty());
}

#[test]
fn committing_on_the_window_in_front_closes_and_lets_the_host_give_the_foreground_back() {
    // One window: it is the front one and the selection.
    let mut o = overlay_with(entries(1), 10, false);
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    assert!(!o.gives_foreground());
    assert!(log().is_empty(), "nothing to bring forward");
}

#[test]
fn a_minimised_window_in_front_order_is_still_brought_forward() {
    let mut o = overlay_with(vec![entry(10, false), entry(20, true)], 10, false);
    assert!(o.event(Event::Key(VK_RETURN)).close);
    assert_eq!(
        log(),
        vec!["activate 20 Switch { commit: None }".to_string()]
    );
}

#[test]
fn the_commit_tick_of_the_hook_goes_with_the_switch_for_the_retry() {
    let mut o = overlay(3);
    note_commit(4_321);
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    assert_eq!(
        log(),
        vec!["activate 20 Switch { commit: Some(4321) }".to_string()]
    );
}

#[test]
fn without_the_foreground_the_switch_is_made_as_a_click() {
    let mut o = overlay(3);
    o.foreground_result(false);
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    let entries = log();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].starts_with("activate 20 Click"), "{entries:?}");
    assert!(o.gives_foreground());
}

#[test]
fn delete_and_w_ask_the_selected_window_to_close_and_the_session_goes_on() {
    let mut o = overlay(3);
    let r = o.event(Event::Key(VK_DELETE));
    assert!(!r.close);
    assert_eq!(o.event(Event::Key(0x57)), Reply::IDLE);
    assert_eq!(log(), vec!["close 20".to_string(), "close 20".to_string()]);
}

#[test]
fn hovering_a_card_selects_it_and_a_click_switches() {
    let mut o = overlay(5);
    let (x, y) = centre_of(&o, 3);
    let r = o.event(Event::MouseMove { x, y });
    assert!(r.redraw);
    assert_eq!(o.session.selected(), 3);
    assert!(
        !o.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .close
    );
    let r = o.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(r.close);
    assert_eq!(
        log(),
        vec!["activate 40 Switch { commit: None }".to_string()]
    );
}

#[test]
fn the_move_a_window_causes_under_a_still_cursor_selects_nothing() {
    // A quick Alt+Tab with the pointer resting over the panel: the card under it must not be picked.
    let mut o = overlay(5);
    let (x, y) = centre_of(&o, 3);
    o.rest = Some((x, y));
    assert_eq!(o.event(Event::MouseMove { x, y }), Reply::IDLE);
    assert_eq!(
        o.session.selected(),
        1,
        "the selection stays on the first Tab's"
    );
    assert_eq!(
        o.event(Event::MouseMove { x, y }),
        Reply::IDLE,
        "still the same point"
    );
    // The first real move ends the rule, even a move to the same card.
    assert!(o.event(Event::MouseMove { x: x + 1, y }).redraw);
    assert_eq!(o.session.selected(), 3);
    assert_eq!(o.rest, None);
}

#[test]
fn a_press_on_one_card_and_a_release_on_another_is_no_click() {
    let mut o = overlay(5);
    let (x1, y1) = centre_of(&o, 1);
    let (x2, y2) = centre_of(&o, 2);
    o.event(Event::MouseDown {
        x: x1,
        y: y1,
        primary: true,
    });
    let r = o.event(Event::MouseUp {
        x: x2,
        y: y2,
        primary: true,
    });
    assert!(!r.close);
    assert!(log().is_empty());
}

#[test]
fn the_close_glyph_and_a_middle_click_close_the_window_under_them() {
    let mut o = overlay(5);
    let close = o.layout.rects(2).expect("in view").close;
    let (x, y) = (
        o.glass.left + close.x + close.w / 2,
        o.glass.top + close.y + close.h / 2,
    );
    o.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    let r = o.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(!r.close);
    let (x, y) = centre_of(&o, 4);
    o.event(Event::MiddleDown { x, y });
    o.event(Event::MiddleUp { x, y });
    assert_eq!(log(), vec!["close 30".to_string(), "close 50".to_string()]);
}

#[test]
fn a_press_outside_every_card_does_nothing() {
    let mut o = overlay(3);
    let r = o.event(Event::MouseDown {
        x: o.glass.left + 1,
        y: o.glass.top + 1,
        primary: true,
    });
    assert_eq!(r, Reply::IDLE);
    assert!(
        o.event(Event::MouseUp {
            x: o.glass.left + 1,
            y: o.glass.top + 1,
            primary: true,
        }) == Reply::IDLE
    );
}

#[test]
fn a_closed_window_takes_its_card_away_and_the_selection_stays_on_its_window() {
    let mut o = overlay_with(entries(4), 999, false);
    o.event(Event::Key(KEY_NEXT));
    o.event(Event::Key(KEY_NEXT));
    assert_eq!(o.session.selected_hwnd(), 30);
    // Window 10 closed.
    NEW_LIST.with(|l| *l.borrow_mut() = Some(entries(4).split_off(1)));
    let r = o.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(o.entries.len(), 3);
    assert_eq!(o.session.selected_hwnd(), 30);
    assert_eq!(o.layout.count, 3);
}

#[test]
fn an_empty_list_closes_the_overlay() {
    let mut o = overlay(3);
    NEW_LIST.with(|l| *l.borrow_mut() = Some(Vec::new()));
    assert!(o.external_changed().close);
    assert!(!o.gives_foreground());
}

#[test]
fn nothing_pushed_is_nothing_to_do() {
    let mut o = overlay(3);
    assert_eq!(o.external_changed(), Reply::IDLE);
}

#[test]
fn the_overlay_is_always_plain_glass_and_takes_the_alt_keys() {
    let o = overlay(2);
    assert!(!o.refracts());
    assert!(o.wants_alt_keys());
    assert!(o.wants_middle());
}

#[test]
fn closing_ends_the_session_for_whatever_reason() {
    for reason in [CloseReason::Content, CloseReason::Dismissed] {
        LOG.with(|l| l.borrow_mut().clear());
        let mut o = overlay(2);
        o.opened();
        o.closed(reason);
        assert_eq!(active_session(), None);
        assert_eq!(log(), vec!["end 7".to_string()]);
    }
}

#[test]
fn the_plan_is_the_panel_in_the_middle_of_the_work_area() {
    let mut o = overlay(3);
    let plan = o.plan();
    assert_eq!(plan.len(), 1);
    let g = plan[0].glass;
    assert_eq!(
        (g.width(), g.height()),
        (o.layout.panel.w, o.layout.panel.h)
    );
    assert_eq!(g.left, (1920 - g.width()) / 2);
    assert_eq!(g.top, (1040 - g.height()) / 2);
}

#[test]
fn the_wheel_scrolls_whole_rows_when_the_cards_do_not_all_fit() {
    // 200 windows at the smallest size do not fit one screen.
    let mut o = overlay_with(entries(200), 999, false);
    assert!(o.layout.max_first_row() > 0);
    let r = o.event(Event::Wheel {
        x: 0,
        y: 0,
        delta: -120,
    });
    assert!(r.redraw);
    assert_eq!(o.layout.first_row, 1);
    let r = o.event(Event::Wheel {
        x: 0,
        y: 0,
        delta: 120,
    });
    assert!(r.redraw);
    assert_eq!(o.layout.first_row, 0);
    // Less than a notch is kept, not lost.
    assert_eq!(
        o.event(Event::Wheel {
            x: 0,
            y: 0,
            delta: -60
        }),
        Reply::IDLE
    );
    assert!(
        o.event(Event::Wheel {
            x: 0,
            y: 0,
            delta: -60
        })
        .redraw
    );
}

fn left_offered() -> Vec<u8> {
    LEFT.with(|l| l.borrow().clone())
}

#[test]
fn with_the_setting_off_no_key_is_sent_at_open_or_offered_at_the_commit() {
    let mut o = overlay(3);
    assert!(!o.retry_foreground());
    o.foreground_result(false);
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    assert_eq!(left_offered(), [0]);
    assert!(
        log().contains(&"open key, 0 left".to_string()),
        "{:?}",
        log()
    );
    assert_eq!(o.ui_keys, 0);
}

#[test]
fn with_the_setting_on_the_open_sends_one_pair_and_the_commit_gets_the_other() {
    ALLOWED.with(|a| a.set(true));
    let mut o = overlay(3);
    assert!(o.retry_foreground(), "the key went");
    o.foreground_result(false);
    COMMIT_KEYS.with(|k| k.set(1));
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    assert_eq!(left_offered(), [1], "one pair is spent");
    assert_eq!(o.ui_keys, 2);
    o.closed(CloseReason::Content);
    assert_eq!(o.trace.masks.ui, 2);
    assert_eq!(
        o.trace.masks.after,
        Some(true),
        "the commit's answer is the last"
    );
}

#[test]
fn the_pairs_run_out_after_two_and_a_key_that_did_not_go_is_not_counted() {
    ALLOWED.with(|a| a.set(true));
    let mut o = overlay(3);
    OPEN_SENDS.with(|s| s.set(false));
    assert!(!o.retry_foreground());
    assert_eq!(
        o.ui_keys, 0,
        "SendInput refused or no fullscreen app in front"
    );
    OPEN_SENDS.with(|s| s.set(true));
    assert!(o.retry_foreground());
    assert!(o.retry_foreground());
    assert!(!o.retry_foreground(), "a third pair is never sent");
    assert_eq!(o.ui_keys, 2);
}

#[test]
fn a_key_at_open_that_lets_the_foreground_through_is_reported_taken() {
    ALLOWED.with(|a| a.set(true));
    let mut o = overlay(3);
    assert!(o.retry_foreground());
    o.foreground_result(true);
    assert_eq!(o.after_mask, Some(true));
    assert!(o.fg_taken);
    // The overlay holds the foreground: the commit is a held switch, with the second pair offered.
    assert!(o.event(Event::Key(KEY_COMMIT)).close);
    assert_eq!(left_offered(), [1]);
    assert_eq!(
        log().last().map(String::as_str),
        Some("activate 20 Switch { commit: None }")
    );
}

#[test]
fn a_refusal_of_the_foreground_is_counted() {
    let before = REFUSED.load(Ordering::Relaxed);
    let mut o = overlay(2);
    o.foreground_result(false);
    o.foreground_result(true);
    assert_eq!(REFUSED.load(Ordering::Relaxed), before + 1);
}
