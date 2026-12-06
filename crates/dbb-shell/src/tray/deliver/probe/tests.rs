use super::*;

fn window(class: &str, visible: bool, ex_style: u32) -> Window {
    Window {
        class: class.into(),
        rect: (-5, 0, 300, 200),
        visible,
        ex_style,
    }
}

#[test]
fn a_window_is_described_with_what_makes_a_menu_visible_or_not() {
    let menu = window("SlateMenu", true, WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0);
    assert_eq!(
        describe_window(&menu),
        "\"SlateMenu\" (-5, 0, 300, 200) visible topmost noactivate"
    );
    assert_eq!(
        describe_window(&window("Hidden", false, 0)),
        "\"Hidden\" (-5, 0, 300, 200) hidden"
    );
}

#[test]
fn visible_windows_come_first_and_the_list_is_capped() {
    let mut all: Vec<Window> = (0..20)
        .map(|i| window(&format!("W{i}"), false, 0))
        .collect();
    all.push(window("Menu", true, 0));
    let text = describe_windows(all);
    assert!(text.starts_with("\"Menu\""), "{text}");
    assert!(text.ends_with("and 9 more"), "{text}");
    assert_eq!(text.matches(';').count(), MAX_WINDOWS);
    assert_eq!(describe_windows(Vec::new()), "no window");
}

#[test]
fn a_process_that_does_not_exist_has_no_windows() {
    assert!(windows_of(u32::MAX - 1).is_empty());
    assert!(!foreground(std::process::id()).is_empty());
}
