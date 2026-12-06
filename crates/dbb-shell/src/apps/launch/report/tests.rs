use super::*;
use crate::apps::focus::Way;

#[test]
fn the_activation_line_carries_the_window_the_way_the_delay_and_the_steps() {
    let a = Activated {
        way: Way::AttachedTarget,
        detail: "front before 0x1 pid 4 (other); plain refused (error 5)".into(),
        ..Activated::of(Way::Plain)
    };
    let line = activated(Source::DockClick, 0x2a, &a, Some(7), 3);
    assert_eq!(
        line,
        "dock click: activate 0x2a: AttachedTarget; 7 ms after the click; call took 3 ms; \
         front before 0x1 pid 4 (other); plain refused (error 5)"
    );
}

#[test]
fn the_line_names_who_asked() {
    let a = Activated::of(Way::Plain);
    assert!(activated(Source::DockClick, 1, &a, None, 0).starts_with("dock click: activate "));
    assert!(activated(Source::Menu, 1, &a, None, 0).starts_with("menu: activate "));
    assert!(activated(Source::Media, 1, &a, None, 0).starts_with("media: activate "));
}

#[test]
fn a_note_is_the_source_and_what_was_done() {
    assert_eq!(
        noted(Source::Media, "open Spotify: launch"),
        "media: open Spotify: launch"
    );
}

#[test]
fn an_activation_that_called_nothing_says_so() {
    let line = activated(Source::DockClick, 0x2a, &Activated::of(Way::Plain), None, 0);
    assert!(line.contains("Plain; click time unknown; call took 0 ms; nothing called"));
}

#[test]
fn a_z_order_fallback_is_named_in_the_activation_line() {
    let a = Activated {
        way: Way::Raised,
        detail: "plain refused (error 0); retry in 25 ms; z-order raise without activation (Top): queued".into(),
        ..Activated::of(Way::Plain)
    };
    let line = activated(Source::DockClick, 0x2a, &a, Some(7), 3);
    assert!(line.starts_with("dock click: activate 0x2a: Raised; 7 ms after the click"));
    assert!(line.contains("z-order raise without activation (Top): queued"));
}

#[test]
fn the_minimise_line_counts_the_queued_and_the_refused_windows() {
    let line = minimized(&[0x10, 0x20, 0x30], &[true, false, true], Some(2), 1);
    assert_eq!(
        line,
        "dock click: minimize 0x10, 0x20, 0x30: 2 queued, 1 refused; 2 ms after the click; call took 1 ms"
    );
}
