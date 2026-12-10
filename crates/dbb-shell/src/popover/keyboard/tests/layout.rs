use super::super::layout::{order, split, step_focus};
use super::*;
use crate::popover::pin_box;

fn scaled(r: IRect, k: i32) -> IRect {
    IRect {
        x: r.x * k,
        y: r.y * k,
        w: r.w * k,
        h: r.h * k,
    }
}

#[test]
fn the_layout_stacks_title_separator_rows_separator_and_settings() {
    let l = Layout::new(96, 0, 3);
    assert_eq!(l.w, 260);
    assert_eq!(l.title.y, 6);
    let mut stack = vec![l.title, l.separators[0]];
    stack.extend(l.rows.iter().copied());
    stack.extend([l.separators[1], l.settings]);
    for pair in stack.windows(2) {
        assert_eq!(pair[0].y + pair[0].h, pair[1].y, "no gap, no overlap");
    }
    assert!(stack.iter().all(|r| r.x == 6 && r.w == l.w - 12));
    assert_eq!(l.rows.len(), 3);
    assert!(l.more.is_none());
    assert_eq!(l.h, l.settings.y + l.settings.h + 6);
    assert_eq!(l.title.h, style::ROW_H);
    assert!(l.rows.iter().all(|r| r.h == style::ROW_H));
    // The pin button ends the title row.
    assert_eq!(l.pin, pin_box(l.title, 96));
    assert_eq!(l.pin.x + l.pin.w, l.title.x + l.title.w);
}

#[test]
fn every_box_doubles_at_192_dpi() {
    let (a, b) = (Layout::new(96, 0, 4), Layout::new(192, 0, 4));
    assert_eq!((b.w, b.h), (a.w * 2, a.h * 2));
    assert_eq!(b.title, scaled(a.title, 2));
    assert_eq!(b.settings, scaled(a.settings, 2));
    assert_eq!(b.separators[0], scaled(a.separators[0], 2));
    for (x, y) in a.rows.iter().zip(&b.rows) {
        assert_eq!(*y, scaled(*x, 2));
    }
    assert_eq!(b.pin.w, 48);
    assert_eq!(b.columns.code_w, a.columns.code_w * 2);
    assert_eq!(b.columns.text, a.columns.text * 2);
}

#[test]
fn the_columns_follow_the_check_the_code_and_the_names() {
    let l = Layout::new(96, 0, 2);
    let c = l.columns;
    assert_eq!(c.check, 10);
    assert_eq!(c.code, 10 + style::ICON + style::ICON_GAP);
    assert_eq!(c.code_w, 34, "the code column is 34 px at 100 %");
    assert_eq!(c.text, c.code + 34 + style::ICON_GAP);
    // A longer code widens the column, never narrows it.
    assert_eq!(Layout::new(96, 40, 2).columns.code_w, 40);
    assert_eq!(Layout::new(96, 20, 2).columns.code_w, 34);
}

#[test]
fn twelve_rows_fit_and_a_thirteenth_adds_more_in_settings() {
    let twelve = Layout::new(96, 0, MAX_ROWS);
    assert_eq!((twelve.rows.len(), twelve.more), (12, None));
    let over = Layout::new(96, 0, MAX_ROWS + 1);
    assert_eq!(over.rows.len(), 12);
    let more = over.more.expect("a row for the rest");
    assert_eq!(more.y, over.rows[11].y + over.rows[11].h);
    assert_eq!(over.separators[1].y, more.y + more.h);
    assert_eq!(over.h, twelve.h + style::ROW_H);
    assert_eq!(Layout::new(96, 0, 40).rows.len(), 12);
}

#[test]
fn a_hit_test_finds_a_row_the_more_row_and_the_settings_row() {
    let l = Layout::new(96, 0, 14);
    for (i, r) in l.rows.iter().enumerate() {
        let [x, y] = r.centre();
        assert_eq!(l.target_at(x as i32, y as i32), Some(Target::Entry(i)));
    }
    let [x, y] = l.more.unwrap().centre();
    assert_eq!(l.target_at(x as i32, y as i32), Some(Target::More));
    let [x, y] = l.settings.centre();
    assert_eq!(l.target_at(x as i32, y as i32), Some(Target::Settings));
    // The title and the separators are not controls; nor is anything outside the glass.
    let [x, y] = l.title.centre();
    assert_eq!(l.target_at(x as i32, y as i32), None);
    assert_eq!(l.target_at(x as i32, l.separators[0].y + 1), None);
    assert_eq!(l.target_at(-5, -5), None);
}

#[test]
fn the_room_is_shared_between_the_language_and_the_layout_name() {
    // Both fit: whole.
    assert_eq!(split(200, 80, 60, 8), (80, 60));
    // Too much: the language keeps three fifths at most, the layout name the rest.
    assert_eq!(split(160, 100, 100, 8), (96, 56));
    assert_eq!(split(160, 50, 120, 8), (50, 102));
    // No room left for a name.
    assert_eq!(split(40, 100, 30, 8), (24, 8));
    assert_eq!(split(10, 100, 30, 8), (6, 0));
}

#[test]
fn the_focus_walks_the_rows_then_more_then_settings_round() {
    let walk = order(14);
    assert_eq!(walk.len(), 14);
    assert_eq!(walk[0], Target::Entry(0));
    assert_eq!(walk[11], Target::Entry(11));
    assert_eq!(walk[12..], [Target::More, Target::Settings]);
    assert_eq!(
        order(2),
        [Target::Entry(0), Target::Entry(1), Target::Settings]
    );
    assert_eq!(order(0), [Target::Settings]);
    assert_eq!(step_focus(&walk, None, 1), Some(Target::Entry(0)));
    assert_eq!(step_focus(&walk, None, -1), Some(Target::Settings));
    assert_eq!(
        step_focus(&walk, Some(Target::Settings), 1),
        Some(Target::Entry(0))
    );
    assert_eq!(
        step_focus(&walk, Some(Target::Entry(0)), -1),
        Some(Target::Settings)
    );
    assert_eq!(step_focus(&[], None, 1), None);
}

#[test]
fn it_opens_under_its_anchor_with_the_size_of_its_layout() {
    let mut v = popover(three(), Some(US));
    assert_eq!(v.max_levels(), 1);
    let plans = v.plan();
    assert_eq!((plans.len(), plans[0].glass), (1, v.glass));
    assert_eq!(
        (v.glass.width(), v.glass.height()),
        (v.layout.w, v.layout.h)
    );
    assert!(
        v.glass.right <= work().right,
        "pulled in from the right edge"
    );
    assert_eq!(v.glass.top, 32 + style::ANCHOR_GAP);
    assert_eq!(v.layout.rows.len(), 3);
}

#[test]
fn the_check_is_on_the_entry_the_front_app_uses() {
    assert_eq!(popover(three(), Some(FR)).current, Some(0));
    assert_eq!(popover(three(), Some(US)).current, Some(1));
    assert_eq!(popover(three(), Some(DE)).current, Some(2));
}

#[test]
fn a_layout_that_is_not_listed_or_cannot_be_read_has_no_check() {
    // A layout an app loaded that is not in the user's list.
    assert_eq!(popover(three(), Some(0x0411_0411)).current, None);
    assert_eq!(popover(three(), None).current, None);
}

#[test]
fn the_check_follows_a_layout_switch_and_asks_for_a_redraw() {
    let mut v = popover(three(), Some(FR));
    assert_eq!(v.external_changed(), Reply::IDLE, "nothing changed");
    set_state(three(), Some(DE));
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(v.current, Some(2));
}

#[test]
fn a_list_of_more_than_twelve_shows_twelve_rows_and_the_more_row_opens_the_settings() {
    let mut v = popover(many(15), Some(0x1000));
    assert_eq!(v.layout.rows.len(), 12);
    assert!(v.layout.more.is_some());
    let more = v.layout.more.unwrap();
    let at = screen(&v, more);
    assert!(click(&mut v, at).close);
    assert_eq!(calls(), [format!("open {SETTINGS_PAGE}")]);
}

#[test]
fn a_list_that_grows_resizes_the_popover_and_keeps_the_focus_on_its_entry() {
    let mut v = popover(three(), Some(FR));
    v.event(Event::Key(VK_DOWN));
    v.event(Event::Key(VK_DOWN));
    assert_eq!(v.focus, Some(Target::Entry(1)));
    let before = v.glass.height();
    // A new layout comes first in the list: the focused one moves down a row.
    let mut grown = three();
    grown.entries.insert(0, entry(0x0410_0410, "IT", "Italian"));
    set_state(grown, Some(FR));
    let r = v.external_changed();
    assert!(r.redraw && !r.close);
    assert_eq!(v.layout.rows.len(), 4);
    assert!(v.glass.height() > before);
    assert_eq!(v.focus, Some(Target::Entry(2)));
    assert_eq!(v.current, Some(1));
}

#[test]
fn a_list_that_drops_to_one_entry_closes_the_popover() {
    let mut v = popover(three(), Some(FR));
    set_state(state(vec![entry(FR, "FR", "French")]), Some(FR));
    assert!(v.external_changed().close);
}

#[test]
fn a_popover_made_without_a_list_stays_until_it_gets_one() {
    let mut v = popover(State::default(), None);
    assert_eq!(v.layout.rows.len(), 0);
    assert_eq!(v.external_changed(), Reply::IDLE);
    set_state(three(), Some(FR));
    assert!(v.external_changed().redraw);
    assert_eq!(v.layout.rows.len(), 3);
}

#[test]
fn opening_reads_the_list_again() {
    let mut v = popover(three(), Some(FR));
    assert!(calls().is_empty(), "making the popover asks for nothing");
    assert_eq!(v.opened(), TimerRequest::Keep);
    assert_eq!(calls(), ["refresh"]);
}

#[test]
fn the_pin_button_sits_in_the_first_row() {
    let v = popover(three(), Some(FR));
    let (pin, title) = (v.pin_rect(), v.layout.title);
    assert!(pin.x >= title.x && pin.x + pin.w <= title.x + title.w);
    assert!(pin.y >= title.y && pin.y + pin.h <= title.y + title.h);
    assert_eq!(Pinnable::id(&v), "keyboard");
}
