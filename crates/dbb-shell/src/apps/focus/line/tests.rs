use super::*;
use crate::apps::focus::Way;

#[test]
fn the_line_carries_who_asked_the_window_the_way_the_delays_and_the_steps() {
    let a = Activated {
        way: Way::Attached,
        detail: "front before 0x1 pid 4 (other); plain refused (error 5); attach front thread 7: taken; front after 0x2a pid 9 (other)".into(),
    };
    assert_eq!(
        activated("dock click", 0x2a, &a, Some(7), 1, Some(9)),
        "dock click: activate 0x2a: Attached; 7 ms after the click; call took 1 ms, ladder thread took 9 ms; \
         front before 0x1 pid 4 (other); plain refused (error 5); attach front thread 7: taken; front after 0x2a pid 9 (other)"
    );
}

#[test]
fn an_activation_done_on_the_ui_thread_has_no_ladder_time() {
    let a = Activated {
        way: Way::Plain,
        detail: "front before 0x1; plain ok; front after 0x2a".into(),
    };
    assert_eq!(
        activated("menu", 0x2a, &a, None, 3, None),
        "menu: activate 0x2a: Plain; click time unknown; call took 3 ms; front before 0x1; plain ok; front after 0x2a"
    );
}

#[test]
fn the_line_names_each_way_a_ladder_can_end() {
    for (way, name) in [
        (Way::Injected, "Injected"),
        (Way::Raised, "Raised"),
        (Way::Delegated, "Delegated"),
        (Way::Failed, "Failed"),
    ] {
        let line = activated("switcher", 1, &Activated::of(way), None, 0, None);
        assert!(
            line.starts_with(&format!("switcher: activate 0x1: {name};")),
            "{line}"
        );
    }
}

#[test]
fn an_activation_that_called_nothing_says_so() {
    let line = activated(
        "dock click",
        0x2a,
        &Activated::of(Way::Plain),
        None,
        0,
        None,
    );
    assert!(line.contains("Plain; click time unknown; call took 0 ms; nothing called"));
}
