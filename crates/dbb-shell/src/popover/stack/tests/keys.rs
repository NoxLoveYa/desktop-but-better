use super::super::input::{walk, Focus, Walk};
use super::*;
use crate::popover::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
};

const VK_DELETE: u32 = 0x2E;
const VK_APPS: u32 = 0x5D;
const VK_F10: u32 = 0x79;

fn item(i: usize) -> Option<Focus> {
    Some(Focus::Item(i))
}

#[test]
fn left_and_right_wrap_along_the_items() {
    assert_eq!(walk(item(6), Walk::Next, 7, true), item(0));
    assert_eq!(walk(item(0), Walk::Prev, 7, true), item(6));
    assert_eq!(walk(item(2), Walk::Next, 7, true), item(3));
    assert_eq!(walk(item(2), Walk::Prev, 7, true), item(1));
    assert_eq!(walk(item(0), Walk::Next, 1, true), item(0));
}

#[test]
fn up_and_down_keep_the_column_and_wrap_through_the_footer() {
    // Seven items: rows of 5 and 2.
    assert_eq!(walk(item(1), Walk::Down, 7, true), item(6));
    assert_eq!(walk(item(6), Walk::Up, 7, true), item(1));
    // Under item 3 there is nothing: the footer comes, then the first item.
    assert_eq!(walk(item(3), Walk::Down, 7, true), Some(Focus::Footer));
    assert_eq!(walk(item(6), Walk::Down, 7, true), Some(Focus::Footer));
    assert_eq!(walk(Some(Focus::Footer), Walk::Down, 7, true), item(0));
    assert_eq!(walk(item(0), Walk::Up, 7, true), Some(Focus::Footer));
    assert_eq!(walk(Some(Focus::Footer), Walk::Up, 7, true), item(6));
}

#[test]
fn without_a_footer_up_and_down_wrap_inside_the_column() {
    assert_eq!(walk(item(6), Walk::Down, 7, false), item(1));
    assert_eq!(walk(item(3), Walk::Down, 7, false), item(3));
    assert_eq!(walk(item(1), Walk::Up, 7, false), item(6));
    // Column 3 ends on the first row.
    assert_eq!(walk(item(3), Walk::Up, 7, false), item(3));
    assert_eq!(walk(item(4), Walk::Up, 12, false), item(9));
}

#[test]
fn tab_walks_the_items_then_the_footer_and_round() {
    assert_eq!(walk(item(5), Walk::Tab, 7, true), item(6));
    assert_eq!(walk(item(6), Walk::Tab, 7, true), Some(Focus::Footer));
    assert_eq!(walk(Some(Focus::Footer), Walk::Tab, 7, true), item(0));
    assert_eq!(walk(item(0), Walk::BackTab, 7, true), Some(Focus::Footer));
    assert_eq!(walk(Some(Focus::Footer), Walk::BackTab, 7, true), item(6));
    assert_eq!(walk(item(3), Walk::BackTab, 7, true), item(2));
    assert_eq!(walk(item(6), Walk::Tab, 7, false), item(0));
    assert_eq!(walk(item(0), Walk::BackTab, 7, false), item(6));
}

#[test]
fn home_and_end_and_the_first_key() {
    assert_eq!(walk(item(3), Walk::First, 7, true), item(0));
    assert_eq!(walk(item(3), Walk::Last, 7, true), item(6));
    for step in [Walk::Next, Walk::Down, Walk::Tab, Walk::First] {
        assert_eq!(walk(None, step, 7, true), item(0), "{step:?}");
    }
    for step in [Walk::Prev, Walk::Up, Walk::BackTab, Walk::Last] {
        assert_eq!(walk(None, step, 7, true), item(6), "{step:?}");
    }
}

#[test]
fn an_empty_folder_only_has_the_footer() {
    assert_eq!(walk(None, Walk::Next, 0, true), Some(Focus::Footer));
    assert_eq!(
        walk(Some(Focus::Footer), Walk::Tab, 0, true),
        Some(Focus::Footer)
    );
    assert_eq!(walk(None, Walk::Next, 0, false), None);
}

#[test]
fn arrow_keys_move_the_lit_item() {
    let mut s = stack(7);
    assert!(key(&mut s, VK_RIGHT).redraw);
    assert_eq!(s.lit(), item(0));
    key(&mut s, VK_RIGHT);
    key(&mut s, VK_DOWN);
    assert_eq!(s.lit(), item(6));
    key(&mut s, VK_LEFT);
    assert_eq!(s.lit(), item(5));
    key(&mut s, VK_HOME);
    assert_eq!(s.lit(), item(0));
    key(&mut s, VK_END);
    assert_eq!(s.lit(), item(6));
    key(&mut s, VK_DOWN);
    assert_eq!(s.lit(), Some(Focus::Footer));
    key(&mut s, VK_UP);
    assert_eq!(s.lit(), item(6));
    // A key that does not move the selection draws nothing.
    key(&mut s, VK_END);
    assert!(!key(&mut s, VK_END).redraw);
}

#[test]
fn tab_with_shift_goes_back() {
    let mut s = stack(3);
    key(&mut s, VK_TAB);
    assert_eq!(s.lit(), item(0));
    SHIFT.with(|v| v.set(true));
    key(&mut s, VK_TAB);
    assert_eq!(s.lit(), Some(Focus::Footer));
}

#[test]
fn a_key_takes_the_lit_item_from_the_pointer() {
    let mut s = stack(7);
    let (x, y) = at(&s, 4);
    s.event(Event::MouseMove { x, y });
    assert_eq!(s.lit(), item(4));
    key(&mut s, VK_RIGHT);
    // The first walking key from the item under the pointer moves on from there.
    assert_eq!(s.lit(), item(5));
}

#[test]
fn enter_opens_the_lit_item_and_the_footer_opens_the_folder() {
    let mut s = stack(7);
    assert!(!key(&mut s, VK_RETURN).close, "nothing lit");
    key(&mut s, VK_RIGHT);
    key(&mut s, VK_RIGHT);
    let r = key(&mut s, VK_RETURN);
    assert!(r.close);
    assert_eq!(
        sent(),
        vec![Pick {
            action: Action::Open(1),
            path: PathBuf::from("C:\\dl\\file1.txt")
        }]
    );
    let mut s = stack(7);
    key(&mut s, VK_END);
    key(&mut s, VK_DOWN);
    assert_eq!(s.lit(), Some(Focus::Footer));
    assert!(key(&mut s, VK_RETURN).close);
    assert_eq!(
        sent(),
        vec![Pick {
            action: Action::OpenFolder,
            path: PathBuf::from("C:\\dl")
        }]
    );
}

#[test]
fn delete_trashes_the_lit_item_only() {
    let mut s = stack(3);
    assert!(!key(&mut s, VK_DELETE).close, "nothing lit");
    key(&mut s, VK_END);
    assert!(key(&mut s, VK_DELETE).close);
    assert_eq!(sent()[0].action, Action::Trash(2));
    // Not on the footer link.
    let mut s = stack(3);
    key(&mut s, VK_TAB);
    key(&mut s, VK_END);
    key(&mut s, VK_DOWN);
    assert_eq!(s.lit(), Some(Focus::Footer));
    assert!(!key(&mut s, VK_DELETE).close);
}

#[test]
fn the_menu_key_and_shift_f10_ask_for_our_menu_at_the_cell() {
    let mut s = stack(3);
    assert!(!key(&mut s, VK_APPS).close, "nothing lit");
    key(&mut s, VK_END);
    let centre = at(&s, 2);
    assert!(key(&mut s, VK_APPS).close);
    assert_eq!(
        sent()[0].action,
        Action::Menu {
            item: 2,
            at: centre,
            shell: false
        }
    );
    // F10 alone is nothing; with Shift it is the menu key.
    let mut s = stack(3);
    key(&mut s, VK_END);
    assert!(!key(&mut s, VK_F10).close);
    SHIFT.with(|v| v.set(true));
    assert!(key(&mut s, VK_F10).close);
    assert!(matches!(
        sent()[0].action,
        Action::Menu {
            item: 2,
            shell: false,
            ..
        }
    ));
}

#[test]
fn a_menu_pick_hands_the_foreground_over() {
    let mut s = stack(3);
    key(&mut s, VK_END);
    s.event(Event::Key(VK_APPS));
    assert!(s.hands_over());
    let mut s = stack(3);
    key(&mut s, VK_END);
    s.event(Event::Key(VK_RETURN));
    assert!(!s.hands_over());
}

#[test]
fn escape_closes_without_a_pick() {
    let mut s = stack(3);
    key(&mut s, VK_RIGHT);
    assert!(key(&mut s, VK_ESCAPE).close);
    assert!(sent().is_empty());
}

#[test]
fn an_empty_folder_still_takes_the_footer_by_keyboard() {
    let mut s = stack_of(listed(0, None), 96);
    key(&mut s, VK_DOWN);
    assert_eq!(s.lit(), Some(Focus::Footer));
    assert!(key(&mut s, VK_RETURN).close);
    assert_eq!(sent()[0].action, Action::OpenFolder);
}

#[test]
fn a_missing_folder_takes_no_selection() {
    let mut s = stack_of(Contents::Unavailable, 96);
    key(&mut s, VK_DOWN);
    assert_eq!(s.lit(), None);
    assert!(!key(&mut s, VK_RETURN).close);
}
