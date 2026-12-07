use super::*;

#[test]
fn every_source_names_itself_for_the_activation_line() {
    assert_eq!(Source::DockClick.label(), "dock click");
    assert_eq!(Source::Menu.label(), "menu");
    assert_eq!(Source::Media.label(), "media");
}

#[test]
fn a_note_is_the_source_and_what_was_done() {
    assert_eq!(
        noted(Source::Media, "open Spotify: launch"),
        "media: open Spotify: launch"
    );
}

#[test]
fn the_minimise_line_counts_the_queued_and_the_refused_windows() {
    let line = minimized(&[0x10, 0x20, 0x30], &[true, false, true], Some(2), 1);
    assert_eq!(
        line,
        "dock click: minimize 0x10, 0x20, 0x30: 2 queued, 1 refused; 2 ms after the click; call took 1 ms"
    );
}
