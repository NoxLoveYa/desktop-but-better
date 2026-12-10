use super::super::input::Focus;
use super::*;

#[test]
fn the_same_listing_changes_nothing() {
    let mut s = stack_of(listed(7, Some(9)), 96);
    assert_eq!(s.apply(listed(7, Some(9))), Reply::IDLE);
}

#[test]
fn a_new_listing_resizes_the_popover_above_its_icon() {
    let mut s = stack_of(Contents::Pending, 96);
    let (h0, bottom) = (s.layout.h, s.glass.bottom);
    assert!(s.apply(listed(20, Some(25))).redraw);
    assert_eq!(s.entries().len(), 20);
    assert!(s.layout.h > h0);
    assert_eq!(s.glass.bottom, bottom, "grows upwards from the icon");
    assert_eq!(s.glass.height(), s.layout.h);
    assert_eq!(s.names.len(), 20);
}

#[test]
fn the_pending_state_shows_no_text_and_an_empty_listing_does() {
    let s = stack_of(Contents::Pending, 96);
    assert!(s.entries().is_empty() && s.layout.has_footer);
    let mut s = s;
    s.apply(listed(0, None));
    assert!(matches!(&s.contents, Contents::Listed(l) if l.entries.is_empty()));
}

#[test]
fn a_failed_listing_takes_the_footer_and_the_selection_away() {
    let mut s = stack(3);
    s.event(Event::Key(crate::popover::VK_END));
    s.event(Event::Key(crate::popover::VK_DOWN));
    assert_eq!(s.lit(), Some(Focus::Footer));
    assert!(s.apply(Contents::Unavailable).redraw);
    assert!(!s.layout.has_footer);
    assert_eq!(s.lit(), None);
    assert!(s.entries().is_empty());
}

#[test]
fn the_lit_item_and_the_hovered_one_are_followed_by_their_paths() {
    let mut s = stack(6);
    let (x, y) = at(&s, 3);
    s.event(Event::MouseMove { x, y });
    assert_eq!(s.lit(), Some(Focus::Item(3)));
    // file3 is now second: two new files came before it.
    let mut entries: Vec<Entry> = vec![entry(10), entry(3), entry(11)];
    entries.extend((0..3).map(entry));
    s.apply(Contents::Listed(Listing {
        entries,
        total: None,
    }));
    assert_eq!(s.lit(), Some(Focus::Item(1)));
    // The keyboard's item goes the same way, and goes away with its file.
    let mut s = stack(6);
    s.event(Event::Key(crate::popover::VK_END));
    assert_eq!(s.lit(), Some(Focus::Item(5)));
    s.apply(listed(3, None));
    assert_eq!(s.lit(), None);
}

#[test]
fn the_footer_selection_stays_while_the_footer_does() {
    let mut s = stack(3);
    s.event(Event::Key(crate::popover::VK_END));
    s.event(Event::Key(crate::popover::VK_DOWN));
    s.apply(listed(4, None));
    assert_eq!(s.lit(), Some(Focus::Footer));
}

#[test]
fn a_press_does_not_survive_a_new_listing() {
    let mut s = stack(3);
    let (x, y) = at(&s, 1);
    s.event(Event::MouseDown {
        x,
        y,
        primary: true,
    });
    s.apply(listed(4, None));
    assert!(
        !s.event(Event::MouseUp {
            x,
            y,
            primary: true
        })
        .close
    );
}

#[test]
fn at_most_sixty_items_are_kept() {
    let s = stack_of(listed(100, Some(100)), 96);
    assert_eq!(s.entries().len(), MAX_ITEMS);
    assert_eq!(s.layout.cells.len(), MAX_ITEMS);
}

#[test]
fn an_update_reaches_the_open_popover_only() {
    let mut s = stack(3);
    update(listed(5, None));
    let r = s.external_changed();
    assert!(r.redraw);
    assert_eq!(s.entries().len(), 5);
    // Nothing waiting: nothing to draw.
    assert_eq!(s.external_changed(), Reply::IDLE);
    s.closed(CloseReason::Dismissed);
    update(listed(7, None));
    assert_eq!(s.external_changed(), Reply::IDLE);
    assert_eq!(s.entries().len(), 5);
}

#[test]
fn a_listing_that_was_waiting_at_close_is_not_kept_for_the_next_popover() {
    let mut s = stack(3);
    update(listed(5, None));
    s.closed(CloseReason::Dismissed);
    let mut next = stack(3);
    assert_eq!(next.external_changed(), Reply::IDLE);
}

#[test]
fn the_pick_of_the_closed_popover_is_queued_for_the_app() {
    let mut s = stack(3);
    s.hooks.deliver = deliver;
    let p = at(&s, 1);
    assert!(take_pick().is_none());
    click(&mut s, p, true);
    let pick = take_pick().expect("a pick");
    assert_eq!(pick.action, Action::Open(1));
    assert_eq!(pick.path, PathBuf::from("C:\\dl\\file1.txt"));
    assert!(take_pick().is_none());
}

#[test]
fn the_picks_come_out_oldest_first() {
    let first = Pick {
        action: Action::OpenFolder,
        path: PathBuf::from("C:\\a"),
    };
    let second = Pick {
        action: Action::Trash(0),
        path: PathBuf::from("C:\\b"),
    };
    deliver(first.clone());
    deliver(second.clone());
    assert_eq!(take_pick(), Some(first));
    assert_eq!(take_pick(), Some(second));
}

#[test]
fn an_item_that_went_before_the_close_is_not_picked() {
    let mut s = stack(3);
    s.picked = Some(Action::Open(2));
    s.apply(listed(1, None));
    s.closed(CloseReason::Content);
    assert!(sent().is_empty());
}
