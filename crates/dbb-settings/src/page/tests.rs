use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn every_page_round_trips_through_its_arg_and_its_index() {
    for (i, p) in Page::ALL.into_iter().enumerate() {
        assert_eq!(Page::from_arg(p.arg()), Some(p));
        assert_eq!(p.index(), i);
        assert_eq!(Page::from_index(i), Some(p));
    }
    assert_eq!(Page::from_index(Page::ALL.len()), None);
}

#[test]
fn page_names_ignore_case_and_accept_short_forms() {
    assert_eq!(Page::from_arg("Top_Bar"), Some(Page::TopBar));
    assert_eq!(Page::from_arg(" DOCK "), Some(Page::Dock));
    assert_eq!(Page::from_arg("pins"), Some(Page::Pinned));
    assert_eq!(Page::from_arg("nope"), None);
}

#[test]
fn the_presets_page_follows_appearance_and_has_short_forms() {
    assert_eq!(Page::Presets.title(), "Presets");
    assert_eq!(Page::Presets.arg(), "presets");
    assert_eq!(Page::from_arg("preset"), Some(Page::Presets));
    assert_eq!(Page::from_arg("Presets"), Some(Page::Presets));
    assert_eq!(Page::Presets.index(), Page::Appearance.index() + 1);
    assert_eq!(
        parse_args(&args(&["--page", "presets"])).unwrap().page,
        Some(Page::Presets)
    );
}

#[test]
fn the_launcher_page_takes_page_launcher() {
    for form in ["--page=launcher", "--page=Launcher", "--page=start"] {
        assert_eq!(
            parse_args(&args(&[form])).unwrap().page,
            Some(Page::Launcher)
        );
    }
    assert_eq!(
        parse_args(&args(&["--page", "launcher"])).unwrap().page,
        Some(Page::Launcher)
    );
}

#[test]
fn page_argument_forms() {
    assert_eq!(parse_args(&[]).unwrap(), Args::default());
    assert_eq!(
        parse_args(&args(&["--open-dropdown", "dock.hover_effect"]))
            .unwrap()
            .open_dropdown
            .as_deref(),
        Some("dock.hover_effect")
    );
    assert!(parse_args(&args(&["--open-dropdown"])).is_err());
    assert_eq!(
        parse_args(&args(&["--scroll-to", "300"]))
            .unwrap()
            .scroll_to,
        Some(300)
    );
    assert_eq!(
        parse_args(&args(&["--scroll-to=0"])).unwrap().scroll_to,
        Some(0)
    );
    assert!(parse_args(&args(&["--scroll-to"])).is_err());
    assert!(parse_args(&args(&["--scroll-to", "far"])).is_err());
    let both = parse_args(&args(&["--monitor", "secondary", "--page=dock"])).unwrap();
    assert_eq!(
        (both.page, both.secondary_monitor),
        (Some(Page::Dock), true)
    );
    assert!(parse_args(&args(&["--monitor=primary"])).is_err());
    assert!(parse_args(&args(&["--monitor"])).is_err());
    assert_eq!(
        parse_args(&args(&["--page", "dock"])).unwrap().page,
        Some(Page::Dock)
    );
    assert_eq!(
        parse_args(&args(&["--page=about"])).unwrap().page,
        Some(Page::About)
    );
    assert!(parse_args(&args(&["--page"])).is_err());
    assert!(parse_args(&args(&["--page", "x"])).is_err());
    assert!(parse_args(&args(&["--wat"])).is_err());
}
