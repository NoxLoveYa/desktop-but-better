use std::cell::Cell;

use super::*;

thread_local! {
    static RENDERED: Cell<usize> = const { Cell::new(0) };
}

fn counting(s: &str, _: TextStyle) -> Option<Raster> {
    RENDERED.set(RENDERED.get() + 1);
    Some(Raster {
        rgba: vec![1, 2, 3, 4],
        size: [s.len() as u32, 1],
    })
}

fn refusing(_: &str, _: TextStyle) -> Option<Raster> {
    None
}

#[test]
fn a_text_that_stays_is_not_rendered_again() {
    let mut t = Texts::with(counting);
    let style = TextStyle::regular(14);
    let a = t.get("Notepad", style).unwrap();
    let b = t.get("Notepad", style).unwrap();
    assert_eq!(RENDERED.get(), 1);
    assert!(Arc::ptr_eq(&a, &b), "the same pixels");
    // A keystroke that keeps a row: the same titles again.
    for title in ["Notepad", "Paint"] {
        t.get(title, style);
    }
    assert_eq!(RENDERED.get(), 2, "only Paint is new");
}

#[test]
fn style_and_width_limit_make_another_raster() {
    let mut t = Texts::with(counting);
    t.get("Paint", TextStyle::regular(14));
    t.get("Paint", TextStyle::semibold(14));
    t.get("Paint", TextStyle::regular(15));
    t.get("Paint", TextStyle::regular(14).with_max_width(100));
    assert_eq!(RENDERED.get(), 4);
}

#[test]
fn the_cache_keeps_at_most_256_and_drops_the_least_recently_used() {
    let mut t = Texts::with(counting);
    let style = TextStyle::regular(12);
    for i in 0..CAP {
        t.get(&format!("text {i}"), style);
    }
    assert_eq!(t.len(), CAP);
    // Use the oldest again, then add one more: the second oldest goes.
    t.get("text 0", style);
    t.get("one more", style);
    assert_eq!(t.len(), CAP);
    let before = RENDERED.get();
    t.get("text 0", style);
    assert_eq!(RENDERED.get(), before, "recently used: kept");
    t.get("text 1", style);
    assert_eq!(RENDERED.get(), before + 1, "least recently used: dropped");
}

#[test]
fn an_empty_text_and_a_refusing_renderer_show_nothing() {
    let mut t = Texts::with(counting);
    assert!(t.get("", TextStyle::regular(12)).is_none());
    assert_eq!(RENDERED.get(), 0);
    let mut t = Texts::with(refusing);
    assert!(t.get("x", TextStyle::regular(12)).is_none());
    assert_eq!(t.len(), 0, "a failure is not kept");
}
