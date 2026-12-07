use super::*;

fn expected() -> Expected {
    Expected {
        session: 1,
        client_image: r"C:\Apps\dbb\dbb-shell.exe".into(),
    }
}

fn client(session: Option<u32>, image: Option<&str>) -> Client {
    Client {
        session,
        image: image.map(str::to_string),
    }
}

#[test]
fn the_registered_program_in_the_same_session_is_accepted() {
    let c = client(Some(1), Some(r"C:\Apps\dbb\dbb-shell.exe"));
    assert_eq!(check(&c, &expected()), Ok(()));
}

#[test]
fn the_path_match_ignores_case_separators_prefix_and_a_trailing_slash() {
    for image in [
        r"c:\apps\DBB\dbb-shell.EXE",
        r"\\?\C:\Apps\dbb\dbb-shell.exe",
        "C:/Apps/dbb/dbb-shell.exe",
        r"C:\Apps\dbb\dbb-shell.exe\",
    ] {
        let c = client(Some(1), Some(image));
        assert_eq!(check(&c, &expected()), Ok(()), "{image}");
    }
}

#[test]
fn another_session_is_refused() {
    let c = client(Some(3), Some(r"C:\Apps\dbb\dbb-shell.exe"));
    assert_eq!(
        check(&c, &expected()),
        Err(Reject::OtherSession { client: 3, ours: 1 })
    );
}

#[test]
fn an_unreadable_session_or_image_is_refused() {
    let shell = Some(r"C:\Apps\dbb\dbb-shell.exe");
    assert_eq!(
        check(&client(None, shell), &expected()),
        Err(Reject::SessionUnknown)
    );
    assert_eq!(
        check(&client(Some(1), None), &expected()),
        Err(Reject::ImageUnknown)
    );
}

#[test]
fn another_program_is_refused_even_in_the_same_folder_or_with_the_same_name() {
    for image in [
        r"C:\Apps\dbb\other.exe",
        r"C:\Temp\dbb-shell.exe",
        r"C:\Apps\dbb\dbb-shell.exe.bak",
        r"C:\Apps\dbb\sub\dbb-shell.exe",
        "",
    ] {
        let c = client(Some(1), Some(image));
        assert!(
            matches!(check(&c, &expected()), Err(Reject::OtherImage { .. })),
            "{image:?}"
        );
    }
}

#[test]
fn an_empty_registration_matches_nothing() {
    assert!(!same_path("", ""));
    let e = Expected {
        session: 1,
        client_image: String::new(),
    };
    assert!(check(&client(Some(1), Some("")), &e).is_err());
}

#[test]
fn a_mismatch_says_what_to_do() {
    let text = Reject::OtherImage {
        client: "a".into(),
        registered: "b".into(),
    }
    .to_string();
    assert!(text.contains("register it again"), "{text}");
}

#[test]
fn a_server_token_must_be_elevated_and_high_when_the_level_is_known() {
    assert!(server_token_ok(true, Some(0x3000)));
    assert!(server_token_ok(true, Some(0x4000)), "system");
    assert!(server_token_ok(true, None), "level unreadable, flag set");
    assert!(!server_token_ok(false, Some(0x3000)));
    assert!(!server_token_ok(false, Some(0x2000)), "a medium stand-in");
    assert!(!server_token_ok(false, None));
    assert!(!server_token_ok(true, Some(0x2000)));
}

#[test]
fn the_caller_chooses_how_the_image_is_compared() {
    let c = client(Some(1), Some(r"C:\renamed\whatever.exe"));
    assert!(check(&c, &expected()).is_err());
    assert_eq!(check_with(&c, &expected(), |_, _| true), Ok(()));
    assert!(matches!(
        check_with(&c, &expected(), |_, _| false),
        Err(Reject::OtherImage { .. })
    ));
}

#[test]
fn a_tidy_path_keeps_its_case() {
    assert_eq!(tidy_path(r"\\?\C:\Apps/dbb\"), r"C:\Apps\dbb");
}
