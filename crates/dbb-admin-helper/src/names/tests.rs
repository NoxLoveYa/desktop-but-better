use super::*;

#[test]
fn a_sid_text_is_s_dash_digits() {
    for ok in ["S-1-5-21-1004336348-1177238915-682003330-512", "S-1-5-18"] {
        assert!(is_sid_text(ok), "{ok}");
    }
    for bad in [
        "",
        "S-1-",
        "S-1-5-",
        "S-1--5",
        "S-1-5-S",
        "S-2-5-18",
        "S-1-5-18\\..\\x",
        "S-1-5-18 ",
        "s-1-5-18",
        "S-1-5-1é",
        r"\\.\pipe\x",
    ] {
        assert!(!is_sid_text(bad), "{bad:?}");
    }
    assert!(!is_sid_text(&format!("S-1-{}", "1".repeat(200))));
}

#[test]
fn the_pipe_of_a_user_carries_the_sid_and_a_bad_sid_has_none() {
    assert_eq!(
        pipe_name("S-1-5-21-1-2-3-1001").as_deref(),
        Some(r"\\.\pipe\dbb-admin-helper-S-1-5-21-1-2-3-1001")
    );
    assert_eq!(pipe_name("..\\evil"), None);
}
