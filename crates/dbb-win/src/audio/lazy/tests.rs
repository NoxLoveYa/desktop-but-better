use std::cell::Cell;

use super::*;

#[test]
fn nothing_is_made_before_the_first_use() {
    let l: Lazy<u32> = Lazy::new(true);
    assert!(l.offered(), "offered before it is looked for");
    assert!(!Lazy::<u32>::new(false).offered());
}

#[test]
fn the_first_use_makes_it_once() {
    let made = Cell::new(0);
    let make = || {
        made.set(made.get() + 1);
        Some(7u32)
    };
    let mut l = Lazy::new(true);
    assert_eq!(l.get(make), Some(&7));
    assert_eq!(l.get(make), Some(&7));
    assert_eq!(made.get(), 1);
    assert!(l.offered());
}

#[test]
fn a_missing_object_ends_the_offer_and_is_not_looked_for_again() {
    let made = Cell::new(0);
    let make = || {
        made.set(made.get() + 1);
        None::<u32>
    };
    let mut l = Lazy::new(true);
    assert_eq!(l.get(make), None);
    assert!(!l.offered(), "switching goes off");
    assert_eq!(l.get(make), None);
    assert_eq!(made.get(), 1);
}

#[test]
fn an_off_kill_switch_makes_nothing() {
    let mut l: Lazy<u32> = Lazy::new(false);
    assert_eq!(l.get(|| panic!("made while off")), None);
}

#[test]
fn turning_it_on_again_looks_again_and_asks_for_a_fresh_start() {
    let mut l: Lazy<u32> = Lazy::new(false);
    assert!(l.set(true), "off to on is a fresh start");
    assert!(l.offered());
    assert!(!l.set(true), "already on");
    assert_eq!(l.get(|| None), None);
    assert!(l.set(true), "after a missing object it is looked for again");
    assert_eq!(l.get(|| Some(1)), Some(&1));
    assert!(!l.set(true), "a ready object stays");
    assert_eq!(l.get(|| panic!("made twice")), Some(&1));
}

#[test]
fn turning_it_off_lets_the_object_go() {
    let mut l = Lazy::new(true);
    l.get(|| Some(1u32));
    assert!(!l.set(false));
    assert!(!l.offered());
    assert_eq!(l.get(|| Some(2)), None);
}
