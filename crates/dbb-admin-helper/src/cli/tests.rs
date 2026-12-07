use super::*;

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_three_modes_parse() {
    assert_eq!(parse(&args(&["--serve"])), Some(Mode::Serve));
    assert_eq!(parse(&args(&["--uninstall"])), Some(Mode::Uninstall));
    assert_eq!(
        parse(&args(&["--install", "--sid", "S-1-5-21-1-2-3-1001"])),
        Some(Mode::Install {
            sid: "S-1-5-21-1-2-3-1001".into()
        })
    );
}

#[test]
fn anything_else_is_refused() {
    for bad in [
        &[][..],
        &["--serve", "--sid", "S-1-5-18"],
        &["--install"],
        &["--install", "--sid"],
        &["--install", "--sid", "evil"],
        &["--install", "--sid", "S-1-5-18", "extra"],
        &["--uninstall", "now"],
        &["serve"],
        &["--SERVE"],
        &["--run", "C:\\Windows\\notepad.exe"],
    ] {
        assert_eq!(parse(&args(bad)), None, "{bad:?}");
    }
}
