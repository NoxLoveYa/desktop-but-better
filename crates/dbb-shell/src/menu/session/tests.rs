use super::*;
use crate::menu::model::Row;

fn work() -> Rect {
    Rect {
        left: 0,
        top: 37,
        right: 1920,
        bottom: 1080 - 85,
    }
}

/// Half an em per character: no GDI.
fn fixed_measure(s: &str, style: &text::TextStyle) -> (i32, i32) {
    (
        s.chars().count() as i32 * style.px as i32 / 2 + 4,
        style.px as i32 + 5,
    )
}

fn menu() -> Menu {
    let model = MenuModel::new(vec![
        Row::header("Finder"),
        Row::item(1, "New window").with_shortcut("Ctrl+N"),
        Row::item(2, "Minimise"),
        Row::Separator,
        Row::submenu("More", vec![Row::item(10, "Alpha"), Row::item(11, "Beta")]),
        Row::item(3, "Quit app"),
    ])
    .with_access_keys();
    let mut m = Menu::new(
        model,
        Anchor::Below(Rect {
            left: 100,
            top: 5,
            right: 180,
            bottom: 32,
        }),
        work(),
        96,
        0,
    );
    m.measure = fixed_measure;
    m.plan();
    m
}

/// The centre of row `row` of level `level` on the screen.
fn centre(m: &Menu, level: usize, row: usize) -> (i32, i32) {
    let r = m.layouts[level].row(row).unwrap().rect;
    let g = m.places[level];
    (g.left + r.x + r.w / 2, g.top + r.y + r.h / 2)
}

#[test]
fn only_the_pick_of_the_handing_over_row_keeps_the_foreground_for_the_next_popup() {
    let handing = || menu().with_hands_over(Some(2));
    let mut m = handing();
    assert!(!m.hands_over(), "nothing is picked yet");
    m.picked = Some(1);
    assert!(!m.hands_over(), "another row");
    m.picked = Some(2);
    assert!(m.hands_over());
    let mut plain = menu();
    plain.picked = Some(2);
    assert!(
        !plain.hands_over(),
        "no row hands over unless the menu was opened that way"
    );
}

#[test]
fn keys_map_to_menu_keys() {
    assert_eq!(key_of(0x26), Some(Key::Up));
    assert_eq!(key_of(0x28), Some(Key::Down));
    assert_eq!(key_of(0x09), Some(Key::Down), "Tab");
    assert_eq!(key_of(0x0D), Some(Key::Enter));
    assert_eq!(key_of(0x1B), Some(Key::Escape));
    assert_eq!(key_of(0x41), None, "letters arrive as characters");
}

#[test]
fn the_first_level_opens_below_its_anchor() {
    let m = menu();
    let g = m.places[0];
    assert_eq!((g.left, g.top), (100, 32 + style::ANCHOR_GAP));
    assert_eq!((g.width(), g.height()), (m.layouts[0].w, m.layouts[0].h));
    assert_eq!(m.max_levels(), 2);
}

#[test]
fn the_plan_has_one_glass_per_open_level() {
    let mut m = menu();
    let plans = m.plan();
    assert_eq!(plans.len(), 1);
    assert_eq!(
        (plans[0].radius, plans[0].margin),
        (style::RADIUS, style::MARGIN)
    );
    let r = m.event(Event::Key(0x28)); // Down
    assert!(r.redraw && !r.close);
    m.event(Event::Key(0x23)); // End
    m.event(Event::Key(0x26)); // Up: "More"
    assert!(m.event(Event::Key(0x27)).redraw, "Right opens the submenu");
    let plans = m.plan();
    assert_eq!(plans.len(), 2);
    let (a, b) = (plans[0].glass, plans[1].glass);
    assert_eq!(
        b.left,
        a.right - style::SUBMENU_OVERLAP,
        "to the right of the first level"
    );
    assert!(b.top >= a.top, "lined up with its row, not above the menu");
}

#[test]
fn hovering_selects_and_leaving_clears() {
    let mut m = menu();
    let (x, y) = centre(&m, 0, 2);
    assert!(m.event(Event::MouseMove { x, y }).redraw);
    assert_eq!(m.nav.selected(0), Some(2));
    assert!(
        !m.event(Event::MouseMove { x, y }).redraw,
        "the same row again"
    );
    assert!(m.event(Event::MouseMove { x: 5, y: 5 }).redraw);
    assert_eq!(m.nav.selected(0), None);
}

#[test]
fn a_click_picks_on_release_over_the_row_it_started_on() {
    let mut m = menu();
    let (x, y) = centre(&m, 0, 1);
    assert!(
        !m.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .close,
        "nothing happens on the press"
    );
    let r = m.event(Event::MouseUp {
        x,
        y,
        primary: true,
    });
    assert!(r.close);
    assert_eq!(m.picked, Some(1));
}

#[test]
fn a_press_asks_for_the_pressed_plate_and_a_release_elsewhere_for_the_hover_one() {
    let mut m = menu();
    let (x, y) = centre(&m, 0, 1);
    m.event(Event::MouseMove { x, y });
    assert!(
        m.event(Event::MouseDown {
            x,
            y,
            primary: true
        })
        .redraw,
        "the hover did not change, the plate colour does"
    );
    assert!(m.pressed.is_some());
    let (x2, y2) = centre(&m, 0, 2);
    let r = m.event(Event::MouseUp {
        x: x2,
        y: y2,
        primary: true,
    });
    assert!(r.redraw && !r.close);
    assert!(m.pressed.is_none());
}

#[test]
fn a_lost_capture_lets_a_press_go() {
    let mut m = menu();
    let (x, y) = centre(&m, 0, 1);
    m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(m.pressed.is_some());
    let r = m.event(Event::CaptureLost);
    assert!(r.redraw && !r.close);
    assert!(m.pressed.is_none() && m.picked.is_none());
    assert!(
        !m.event(Event::CaptureLost).redraw,
        "nothing pressed, nothing to draw"
    );
}

#[test]
fn releasing_on_another_row_or_without_a_press_picks_nothing() {
    let mut m = menu();
    let (x1, y1) = centre(&m, 0, 1);
    let (x2, y2) = centre(&m, 0, 2);
    m.event(Event::MouseDown {
        x: x1,
        y: y1,
        primary: true,
    });
    assert!(
        !m.event(Event::MouseUp {
            x: x2,
            y: y2,
            primary: true
        })
        .close
    );
    assert!(
        !m.event(Event::MouseUp {
            x: x1,
            y: y1,
            primary: true
        })
        .close,
        "no press, no pick"
    );
    m.event(Event::MouseDown {
        x: x1,
        y: y1,
        primary: false,
    });
    assert!(
        !m.event(Event::MouseUp {
            x: x1,
            y: y1,
            primary: false
        })
        .close,
        "only the primary button picks"
    );
    assert_eq!(m.picked, None);
}

#[test]
fn a_press_on_a_submenu_row_opens_it_at_once() {
    let mut m = menu();
    let (x, y) = centre(&m, 0, 4);
    let r = m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(r.redraw && !r.close);
    assert_eq!(m.nav.depth(), 2);
    // The release that follows does not pick or close anything.
    assert!(
        !m.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
}

#[test]
fn resting_on_a_submenu_row_arms_the_timer_and_the_timer_opens_it() {
    let mut m = menu();
    let (x, y) = centre(&m, 0, 4);
    let r = m.event(Event::MouseMove { x, y });
    assert_eq!(r.timer, TimerRequest::Arm(style::SUBMENU_DELAY_MS));
    assert_eq!(m.nav.depth(), 1);
    let r = m.event(Event::Timer);
    assert!(r.redraw);
    assert_eq!(m.nav.depth(), 2);
    // Now the submenu's row can be hovered and clicked.
    m.plan();
    let (x, y) = centre(&m, 1, 1);
    m.event(Event::MouseMove { x, y });
    assert_eq!(m.nav.selected(1), Some(1));
    m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(
        m.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
    assert_eq!(m.picked, Some(11));
}

#[test]
fn hits_go_to_the_deepest_level_where_levels_overlap() {
    let mut m = menu();
    m.event(Event::Key(0x23));
    m.event(Event::Key(0x26));
    m.event(Event::Key(0x27));
    m.plan();
    let overlap_x = m.places[1].left + 1;
    let y = m.places[1].top + style::PAD + 5;
    let (level, _) = m.hit(overlap_x, y).expect("inside");
    assert_eq!(level, 1);
    assert!(m
        .hit(m.places[0].left + 3, m.places[0].top + 3)
        .is_some_and(|(l, _)| l == 0));
    assert_eq!(m.hit(0, 0), None);
}

#[test]
fn keys_and_access_keys_work_and_escape_closes() {
    let mut m = menu();
    assert!(m.event(Event::Char('q')).close, "Quit app's access key");
    assert_eq!(m.picked, Some(3));
    let mut m = menu();
    assert!(!m.event(Event::Char('?')).close);
    assert!(!m.event(Event::Char('z')).redraw, "no such key");
    assert!(m.event(Event::Key(0x1B)).close);
    assert_eq!(m.picked, None);
}

#[test]
fn only_a_content_close_reports_a_pick() {
    let mut m = menu();
    m.picked = Some(5);
    // Owner 0: nothing is posted, nothing panics; the pick is consumed either way.
    m.closed(CloseReason::Dismissed);
    assert_eq!(m.picked, None, "a dismissed menu forgets the pick");
    m.picked = Some(5);
    m.closed(CloseReason::Content);
    assert_eq!(m.picked, None);
}

/// 0 "Report.docx" (context: 30 "Open", 31 "Remove"; delete 40) | 1 "Plain".
fn ctx_menu() -> Menu {
    let model = MenuModel::new(vec![
        Row::item(1, "Report.docx")
            .with_context(vec![Row::item(30, "Open"), Row::item(31, "Remove")])
            .with_delete_id(40),
        Row::item(2, "Plain"),
    ])
    .with_access_keys();
    let mut m = Menu::new(
        model,
        Anchor::Below(Rect {
            left: 100,
            top: 5,
            right: 180,
            bottom: 32,
        }),
        work(),
        96,
        0,
    );
    m.measure = fixed_measure;
    m.plan();
    m
}

fn right_press(m: &mut Menu, level: usize, row: usize) -> Reply {
    let (x, y) = centre(m, level, row);
    m.event(Event::MouseDown {
        x,
        y,
        primary: false,
    })
}

#[test]
fn a_right_press_opens_the_context_level_beside_its_row() {
    let mut m = ctx_menu();
    assert_eq!(m.max_levels(), 2);
    let r = right_press(&mut m, 0, 0);
    assert!(r.redraw && !r.close);
    let plans = m.plan();
    assert_eq!(plans.len(), 2);
    assert_eq!(m.layouts[1].rows.len(), 2);
    assert!(m.places[1].left >= m.places[0].right - style::SUBMENU_OVERLAP);
    // Its rows work like any menu's: a click picks.
    let (x, y) = centre(&m, 1, 1);
    m.event(Event::MouseMove { x, y });
    m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(
        m.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
    assert_eq!(m.picked, Some(31));
}

#[test]
fn the_right_release_picks_nothing_and_a_row_without_context_ignores_the_right_press() {
    let mut m = ctx_menu();
    assert_eq!(
        right_press(&mut m, 0, 1),
        Reply {
            redraw: false,
            close: false,
            timer: TimerRequest::Keep
        }
    );
    assert_eq!(m.nav.depth(), 1);
    right_press(&mut m, 0, 0);
    let (x, y) = centre(&m, 0, 0);
    let r = m.event(Event::MouseUp {
        x,
        y,
        primary: false,
    });
    assert!(!r.close && !r.redraw);
    assert_eq!(m.picked, None);
    assert_eq!(m.nav.depth(), 2);
}

#[test]
fn the_middle_button_does_nothing_and_the_menu_asks_to_hear_it_apart() {
    let mut m = ctx_menu();
    assert!(m.wants_middle());
    let (x, y) = centre(&m, 0, 0);
    assert_eq!(
        m.event(Event::MiddleDown { x, y }),
        Reply {
            redraw: false,
            close: false,
            timer: TimerRequest::Keep
        }
    );
    assert_eq!(m.nav.depth(), 1);
    assert!(!m.event(Event::MiddleUp { x, y }).redraw);
    // Like a non-primary release before: a press in progress goes back to the hover plate.
    m.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    assert!(m.event(Event::MiddleUp { x, y }).redraw);
    assert!(m.pressed.is_none());
}

#[test]
fn delete_emits_the_delete_id() {
    let mut m = ctx_menu();
    assert_eq!(key_of(0x2E), Some(Key::Delete));
    assert!(!m.event(Event::Key(0x2E)).close, "nothing selected");
    let (x, y) = centre(&m, 0, 0);
    m.event(Event::MouseMove { x, y });
    let r = m.event(Event::Key(0x2E));
    assert!(r.close);
    assert_eq!(m.picked, Some(40));
    let mut m = ctx_menu();
    let (x, y) = centre(&m, 0, 1);
    m.event(Event::MouseMove { x, y });
    assert!(!m.event(Event::Key(0x2E)).close, "no delete id on this row");
}
