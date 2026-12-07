use super::*;

fn reg() -> Registration {
    Registration {
        client_image: r"C:\Program Files\dbb\dbb-shell.exe".into(),
        sid: "S-1-5-21-1-2-3-1001".into(),
    }
}

#[test]
fn a_registration_round_trips() {
    let text = reg().to_text().unwrap();
    assert_eq!(
        text,
        "client=C:\\Program Files\\dbb\\dbb-shell.exe\nsid=S-1-5-21-1-2-3-1001\n"
    );
    assert_eq!(Registration::parse(&text), Some(reg()));
}

#[test]
fn the_keys_may_come_in_either_order_and_blank_lines_are_fine() {
    let text = "\nsid=S-1-5-18\n\nclient=C:\\x\\dbb-shell.exe\r\n";
    let r = Registration::parse(text).unwrap();
    assert_eq!(r.sid, "S-1-5-18");
    assert_eq!(r.client_image, r"C:\x\dbb-shell.exe");
}

#[test]
fn a_missing_duplicate_or_unknown_key_is_refused() {
    for bad in [
        "",
        "client=C:\\a.exe\n",
        "sid=S-1-5-18\n",
        "client=C:\\a.exe\nclient=C:\\b.exe\nsid=S-1-5-18\n",
        "client=C:\\a.exe\nsid=S-1-5-18\nextra=1\n",
        "client=C:\\a.exe\nsid=S-1-5-18\nnonsense\n",
    ] {
        assert_eq!(Registration::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn a_bad_sid_or_an_empty_path_is_refused() {
    assert_eq!(Registration::parse("client=C:\\a.exe\nsid=evil\n"), None);
    assert_eq!(Registration::parse("client=\nsid=S-1-5-18\n"), None);
}

#[test]
fn a_file_that_is_too_long_is_refused() {
    let text = format!("client=C:\\{}\nsid=S-1-5-18\n", "a".repeat(MAX_LEN));
    assert_eq!(Registration::parse(&text), None);
}

#[test]
fn a_path_with_a_control_character_is_not_written() {
    let mut r = reg();
    r.client_image = "C:\\a\n[evil]".into();
    assert_eq!(r.to_text(), None);
    r.client_image = "C:\\a\u{7}".into();
    assert_eq!(r.to_text(), None);
}
